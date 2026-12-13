//! [`PaintApp`] の状態・ライフサイクルと eframe::App の描画エントリ。パネルの描画は [`ui`] 配下。

mod linehist;
mod lineselect;
mod ui;

use crate::capture::{self, Capture, Closing};
use crate::gpu::DriedLayer;
use crate::gpu::LineTarget;
use crate::gpu::hot_reload::{ScreenshotWatcher, ShaderWatcher, screenshots_dir, shader_dir};
use crate::gpu::{GpuCanvas, MIX_CANVAS, MIX_CANVAS_SIZE, MixCanvas, ViewUniform};
use crate::input::{MouseSource, PenSource, PointerEvent, PointerPhase};
use crate::mixpad_store::{self, MixpadState};
use crate::palette_store;
use crate::pigment_store;
use crate::preset;
use crate::replay::{self, Player, Recording};
use crate::work;
use eframe::egui;
use eframe::egui_wgpu;
use linehist::{LineHistory, LineOp, line_smoother, stroke_splats};
use lineselect::LineSelect;
use paint_core::brush::{LineSmoother, StrokeState};
use paint_core::clock::{FAST_FORWARD_SPEED, SimClock};
use paint_core::load::{BrushClock, BrushFrame, BrushLoad};
use paint_core::sim::{CanvasSpec, DEFAULT_CANVAS, SimParams, Splat};
use paint_core::tool::{RasterTool, Tool, WetTool};
use std::path::PathBuf;
use ui::{Eyedropper, NamedStore, PaletteUi, PresetUi, ReplayUi, WorkUi};

/// uv は 0..1 で、縦横それぞれ枠の幅・高さで割る
fn screen_uv(pos: egui::Pos2, rect: egui::Rect) -> egui::Vec2 {
    (pos - rect.min) / rect.size().max(egui::vec2(1.0, 1.0))
}

/// uv の差分 `d` を角度 `angle` だけ回す(S⁻¹·R(θ)·S、S = diag(aspect, 1))。uv は縦横で尺度が違う
/// (aspect = 横 ÷ 縦)ので、縦横同じ尺度の空間で回して戻す。display.wgsl の fs_main と同じ式
fn rotate_uv(d: egui::Vec2, angle: f32, aspect: f32) -> egui::Vec2 {
    let (s, c) = angle.sin_cos();
    let x = d.x * aspect;
    egui::vec2((x * c - d.y * s) / aspect, x * s + d.y * c)
}

/// egui のデフォルトフォントは日本語グリフを含まないため、埋め込んだ M PLUS 1p を最優先に据え、
/// それが持たないグリフ用に Windows のシステム日本語フォントがあれば後ろに足す
fn install_japanese_font(ctx: &egui::Context) {
    const CANDIDATES: &[&str] = &[
        r"C:\Windows\Fonts\YuGothM.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
        r"C:\Windows\Fonts\msgothic.ttc",
    ];
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "mplus1p".to_owned(),
        egui::FontData::from_static(include_bytes!("../../assets/fonts/MPLUS1p-Regular.ttf"))
            .into(),
    );

    let system_fallback = CANDIDATES.iter().find_map(|path| {
        let bytes = std::fs::read(path).ok()?;
        fonts.font_data.insert(
            "japanese_fallback".to_owned(),
            egui::FontData::from_owned(bytes).into(),
        );
        Some(())
    });

    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        let list = fonts.families.entry(family).or_default();
        list.insert(0, "mplus1p".to_owned());
        if system_fallback.is_some() {
            list.push("japanese_fallback".to_owned());
        }
    }
    ctx.set_fonts(fonts);
}

/// 統一 Undo 履歴の1操作の種別。Ctrl+Z を最後の操作の種別で振り分けるため、操作順だけを持つ。
/// - `Line`: 実データと Redo は `LineHistory` 側が多段で持つ
/// - `Wet`: 退避は GPU テクスチャ1組だけなので**最新の1本のみ**戻せる
///   (新しい水彩ストロークで退避が上書きされ、古い `Wet` マーカーは無効化される)
#[derive(Clone, Copy, PartialEq, Eq)]
enum UndoKind {
    Line,
    Wet,
}

/// レイヤーごとに使えるツールが決まっているため、選択がそのまま描画先と左パネルのツール群を決める。
/// 並びは合成順(上=手前)。乾燥レイヤーは選択できるが描画はブロックし、案内を出す
#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveLayer {
    Highlight,
    /// 水の境界にもなる
    Pen,
    Pencil,
    Wet,
    /// `GpuCanvas::layers` のインデックス
    Dried(usize),
}

/// 破壊操作(新規キャンバス・全部消す)はモーダル内の明示ボタンで確認する
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum FileModal {
    Work,
    /// 対象名は WorkUi::pending
    WorkOverwrite,
    /// 対象名は WorkUi::pending
    WorkLoad,
    Preset,
    NewCanvas,
    Clear,
    About,
}

pub struct PaintApp {
    render_state: egui_wgpu::RenderState,
    params: SimParams,
    /// wet ツールは `WetTool::gpu_id()` を `params.tool` へ同期して GPU の splat 分岐に渡す。
    /// ラスタツールは流体経路に流れない
    tool: Tool,
    /// ツールとの同期は `select_layer` が担う
    active_layer: ActiveLayer,
    /// 別レイヤーへ移って戻ったときに復元する
    last_wet_tool: WetTool,
    /// I キーを押している間 true(UI のトグルとは独立に動く)
    eyedropper_hold: bool,
    /// E キーを押している間の、離したとき戻す元ツール
    erase_hold: Option<Tool>,
    stroke: StrokeState,
    /// 清書ペンのときだけ Some
    line_smoother: Option<LineSmoother>,
    /// 正典は GPU の筆バッファで、ここはフレーム頭に読み戻した値(描いている間は数フレーム遅れる)。
    /// ツールバーの色・水・洗うは edit_brush で最新の値を待ってから変え、GPU へその場で書き戻す
    brush_load: BrushLoad,
    /// キャンバスのコールバックを組むときに取り出す
    brush_frame: BrushFrame,
    /// 再生は記録した中身で塗るので、止めたらこれへ戻す
    replay_saved_brush: Option<BrushLoad>,
    brush_clock: BrushClock,
    /// 最後に色・水・洗うで作った時点の中身。eframe storage に永続化
    brush_refill: BrushLoad,
    /// off(既定)なら前のストロークの残りから続き、乾きかけの筆で濡れた色を吸える。eframe storage に永続化
    auto_refill: bool,
    /// 0〜3 = 色、4 = 水
    swatch_held: Option<usize>,
    /// テクセル座標と筆圧。置いたまま動かないフレームの splat をここに積む。Up でクリア
    feed_pos: Option<([f32; 2], f32)>,
    /// 接地中はマウスより優先される
    pen: PenSource,
    mouse: MouseSource,
    /// キャンバス外で Down したときは立たない
    painting: bool,
    watcher: ShaderWatcher,
    shader_error: Option<String>,
    /// 一時停止中もシミュレーションステップを回さないだけで、splat は反映される
    paused: bool,
    step_once: bool,
    /// 1刻み(1/60 秒)あたりのシミュレーションステップ数
    steps_per_tick: u32,
    sim_clock: SimClock,
    fast_forward: bool,
    preset_ui: PresetUi,
    work_ui: WorkUi,
    replay_ui: ReplayUi,
    status_msg: Option<String>,
    file_modal: Option<FileModal>,
    /// 湿レイヤーは対象外
    line_history: LineHistory,
    /// 動かした分は線画テクスチャへプレビューとして書いてあり、確定で line_history に載る
    line_select: Option<LineSelect>,
    /// 湿レイヤーの退避実体は GpuCanvas::wet_backup
    undo_stack: Vec<UndoKind>,
    /// 「このレイヤーをクリア」で水彩を空にしてから、水彩に何も載っていない間 true。
    /// 続けてクリアすると空の状態で1段の退避を上書きし、元に戻すで消した絵が戻らなくなるので、
    /// この間は水彩のクリアを押せなくする。水彩の筆跡・全体を濡らす・水彩の undo・作品読込・再生で下ろす
    wet_cleared: bool,
    /// 編集したら apply_palette() で GPU へ。乾かすと現行パレットの色がそのレイヤー専用スロットへ
    /// 記録される(遡って変色しない)
    palette: pigment::Palette,
    palette_ui: PaletteUi,
    /// 1.0=キャンバス全体がキャンバス枠に収まる。[1.0, MAX_ZOOM] にクランプ
    view_zoom: f32,
    /// 画面中心に来るキャンバス uv(0..1)。回転が絡むので左上でなく中心を保持する。
    /// 回転なしのときは窓をキャンバス内に収め、回転時は中心のみ [0,1] に留める(隅は背景)
    view_center: egui::Vec2,
    /// ラジアン、画面中心まわり
    view_angle: f32,
    /// GpuCanvas::spec の写し。座標変換・保存が毎フレーム使うため renderer ロックなしで読めるよう
    /// app 側にも持つ。変更は recreate_canvas 経由のみ
    canvas: CanvasSpec,
    pending_canvas: CanvasSpec,
    shader_dir: PathBuf,
    /// Screenshot コマンドを送った後、次フレーム以降に届く `Event::Screenshot` を待っている間 true
    screenshot_pending: bool,
    /// screenshots/request-shot の作成/変更を監視し、外部からの撮影指示を拾う
    shot_watcher: ScreenshotWatcher,
    /// `--capture` で起動したときだけ Some
    capture: Option<Capture>,
    /// 開発機能は削除でなくこのトグルの裏へ退避する。eframe storage に永続化
    dev_mode: bool,
    mixpad: MixPad,
    /// eframe の保存先があるときだけ true(e2e では false)
    mixpad_persist: bool,
    /// フレーム頭に一度だけ時計を進める。本体と混色皿で共有
    frame_ticks: u32,
    /// 一時停止・1ステップ込み。本体と混色皿で共有
    frame_sim_steps: u32,
    /// まだ一度も描いていない間だけ空キャンバスにヒントを出す。最初の一筆・作品の読込・再生開始で true
    has_painted: bool,
}

/// 本体のキャンバスとは別に持つ(記録・Undo・線画は通さない)
#[derive(Default)]
struct MixPad {
    stroke: StrokeState,
    painting: bool,
    feed_pos: Option<([f32; 2], f32)>,
    pen: PenSource,
    mouse: MouseSource,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Surface {
    Canvas,
    MixPad,
}

/// テクセルが潰れない範囲の実用上限
const MAX_ZOOM: f32 = 32.0;

const VIEW_ROTATE_STEP: f32 = std::f32::consts::PI / 12.0;

/// テクセル単位。紙の斑・粒状感で1テクセルの比が揺れるのをならす
const EYEDROPPER_RADIUS: u32 = 3;
/// 1テクセルあたりの顔料の合計。被覆率 1−exp(−総濃度) で 0.5% 程度
const EYEDROPPER_MIN_PIGMENT: f32 = 0.005;
/// これ未満の割合の色は落とす
const EYEDROPPER_MIN_SHARE: f32 = 0.02;

fn surface_canvas(
    resources: &egui_wgpu::CallbackResources,
    surface: Surface,
) -> Option<&GpuCanvas> {
    match surface {
        Surface::Canvas => resources.get::<GpuCanvas>(),
        Surface::MixPad => resources.get::<MixCanvas>().map(|m| &m.0),
    }
}

fn restore_mixpad(mix: &mut GpuCanvas, queue: &egui_wgpu::wgpu::Queue) {
    match mixpad_store::load() {
        Ok(Some(state)) if state.size == MIX_CANVAS_SIZE => {
            if let Err(e) = mix.import_wet(queue, &state.wet) {
                log::warn!("混色皿を戻せません: {e}");
            }
        }
        Ok(Some(state)) => log::warn!(
            "保存した混色皿の大きさ {} が今の皿 {MIX_CANVAS_SIZE} と違うので、白い皿で始めます",
            state.size
        ),
        Ok(None) => {}
        Err(e) => log::warn!("混色皿を読めません: {e}"),
    }
}

/// 皿は回転・拡大しない
pub(in crate::app) fn mixpad_texel(pos: egui::Pos2, rect: egui::Rect) -> egui::Vec2 {
    (pos - rect.min) / rect.width().max(1.0) * MIX_CANVAS_SIZE as f32
}

impl PaintApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::with_capture(cc, None)
    }

    pub fn with_capture(cc: &eframe::CreationContext<'_>, capture_dir: Option<PathBuf>) -> Self {
        install_japanese_font(&cc.egui_ctx);

        let render_state = cc
            .wgpu_render_state
            .clone()
            .expect("wgpu レンダラーが必要です(NativeOptions.renderer を確認)");

        let dir = shader_dir();
        let mut canvas = GpuCanvas::new(
            &render_state.device,
            &render_state.queue,
            render_state.target_format,
            dir.clone(),
            DEFAULT_CANVAS,
        );
        let shader_error = canvas.rebuild_pipelines(&render_state.device).err();
        if let Some(e) = &shader_error {
            log::error!("WGSL の初回ビルドに失敗: {e}");
        }

        let dev_mode = cc
            .storage
            .and_then(|s| s.get_string("dev_mode"))
            .map(|v| v == "true")
            .unwrap_or(false);
        let palette = cc
            .storage
            .and_then(|s| s.get_string("palette"))
            .and_then(|json| serde_json::from_str::<pigment::Palette>(&json).ok())
            .unwrap_or_else(pigment::Palette::default_palette);
        let palette_name = cc
            .storage
            .and_then(|s| s.get_string("palette_name"))
            .unwrap_or_default();
        let auto_refill = cc
            .storage
            .and_then(|s| s.get_string("auto_refill"))
            .map(|v| v == "true")
            .unwrap_or(false);
        let brush_refill = cc
            .storage
            .and_then(|s| s.get_string("brush_load"))
            .and_then(|json| serde_json::from_str::<BrushLoad>(&json).ok())
            .unwrap_or_default();
        // GpuCanvas::new は既定パレットと空の筆で初期化する
        canvas.set_palette(&render_state.queue, &palette);
        canvas.set_brush(&render_state.queue, brush_refill);
        // 混色皿は本体と同じ筆のバッファを使う
        let mut mix = GpuCanvas::with_brush(
            &render_state.device,
            &render_state.queue,
            render_state.target_format,
            dir.clone(),
            MIX_CANVAS,
            Some(canvas.brush_buffer()),
            false,
        );
        if let Err(e) = mix.rebuild_pipelines(&render_state.device) {
            log::error!("混色皿の WGSL の初回ビルドに失敗: {e}");
        }
        mix.set_palette(&render_state.queue, &palette);
        // 保存先を持たない起動(e2e の egui_kittest)では読まず、書きもしない
        let mixpad_persist = cc.storage.is_some();
        if mixpad_persist {
            restore_mixpad(&mut mix, &render_state.queue);
        }
        {
            let resources = &mut render_state.renderer.write().callback_resources;
            resources.insert(canvas);
            resources.insert(MixCanvas(mix));
        }

        let mut app = Self {
            render_state,
            params: SimParams::default(),
            tool: Tool::Wet(WetTool::Paint),
            active_layer: ActiveLayer::Wet,
            last_wet_tool: WetTool::Paint,
            eyedropper_hold: false,
            erase_hold: None,
            stroke: StrokeState::default(),
            line_smoother: None,
            brush_load: brush_refill,
            brush_frame: BrushFrame::default(),
            replay_saved_brush: None,
            brush_clock: BrushClock::default(),
            brush_refill,
            auto_refill,
            swatch_held: None,
            feed_pos: None,
            pen: PenSource::default(),
            mouse: MouseSource,
            painting: false,
            watcher: ShaderWatcher::new(&dir),
            shader_error,
            paused: false,
            step_once: false,
            steps_per_tick: 1,
            sim_clock: SimClock::default(),
            fast_forward: false,
            preset_ui: PresetUi {
                store: NamedStore::new(preset::list()),
            },
            work_ui: WorkUi {
                store: NamedStore::new(work::list()),
                pending: None,
            },
            replay_ui: ReplayUi {
                store: NamedStore::new(replay::list()),
                recorder: None,
                pending_recording: None,
                player: None,
                saved_channel: None,
                video: None,
            },
            status_msg: None,
            file_modal: None,
            line_history: LineHistory::default(),
            line_select: None,
            undo_stack: Vec::new(),
            wet_cleared: false,
            palette,
            palette_ui: PaletteUi {
                store: {
                    let mut store = NamedStore::new(palette_store::list());
                    store.name = palette_name;
                    store
                },
                eyedropper: None,
                pigment_cache: pigment_store::load_all(),
                palette_cache: palette_store::load_all(),
                color_modal: false,
            },
            view_zoom: 1.0,
            view_center: egui::vec2(0.5, 0.5),
            view_angle: 0.0,
            canvas: DEFAULT_CANVAS,
            pending_canvas: DEFAULT_CANVAS,
            shader_dir: dir,
            screenshot_pending: false,
            shot_watcher: ScreenshotWatcher::new(&screenshots_dir()),
            capture: None,
            dev_mode,
            mixpad: MixPad::default(),
            mixpad_persist,
            frame_ticks: 0,
            frame_sim_steps: 0,
            has_painted: false,
        };
        if let Some(dir) = capture_dir {
            app.status_msg = Some(format!("解析用に記録中: {}", dir.display()));
            app.capture = Some(Capture::new(dir, &app.params));
        }
        app
    }

    /// 現在の絵・履歴・ビューは破棄する。テクスチャ・タイルバッファ・bind group が全て寸法依存のため、
    /// GpuCanvas を丸ごと生成し直して callback_resources を差し替える
    fn recreate_canvas(&mut self, spec: CanvasSpec) {
        // 筆の中身は旧キャンバスの GPU にあるので、確定させてから新キャンバスへ書き直す。
        // 筆のバッファは混色皿と共有しているので、新キャンバスも同じバッファを使う
        self.sync_brush();
        let brush_buffer = self
            .render_state
            .renderer
            .read()
            .callback_resources
            .get::<GpuCanvas>()
            .map(GpuCanvas::brush_buffer);
        let mut canvas = GpuCanvas::with_brush(
            &self.render_state.device,
            &self.render_state.queue,
            self.render_state.target_format,
            self.shader_dir.clone(),
            spec,
            brush_buffer,
            true,
        );
        self.shader_error = canvas.rebuild_pipelines(&self.render_state.device).err();
        // 新キャンバスは既定パレットで生成される
        canvas.set_palette(&self.render_state.queue, &self.palette);
        canvas.set_brush(&self.render_state.queue, self.brush_load);
        self.render_state
            .renderer
            .write()
            .callback_resources
            .insert(canvas);
        self.canvas = spec;
        self.pending_canvas = spec;
        self.line_history.clear();
        self.drop_line_select();
        self.undo_stack.clear();
        self.wet_cleared = false;
        self.stroke.end();
        self.painting = false;
        self.reset_view();
        if matches!(self.active_layer, ActiveLayer::Dried(_)) {
            self.select_layer(ActiveLayer::Wet);
        }
    }

    /// canvas_uv = center + S⁻¹·R(θ)·S·(画面uv − 0.5)·span、span = 1/zoom、S = diag(横÷縦, 1)
    fn view_uniform(&self) -> crate::gpu::ViewUniform {
        let (sin_t, cos_t) = self.view_angle.sin_cos();
        crate::gpu::ViewUniform {
            center: [self.view_center.x, self.view_center.y],
            span: 1.0 / self.view_zoom,
            cos_t,
            sin_t,
            aspect: self.canvas_aspect(),
            _pad: [0.0; 2],
        }
    }

    /// キャンバス枠も同じ縦横比で置く
    fn canvas_aspect(&self) -> f32 {
        self.canvas.width as f32 / self.canvas.height as f32
    }

    fn view_rotate(&self, d: egui::Vec2) -> egui::Vec2 {
        rotate_uv(d, self.view_angle, self.canvas_aspect())
    }

    /// 回転時は隅がはみ出す前提で中心のみ [0,1] に留める(はみ出しは display が背景色)
    fn clamp_view(&mut self) {
        self.view_zoom = self.view_zoom.clamp(1.0, MAX_ZOOM);
        let half = 0.5 / self.view_zoom; // 窓の半幅(キャンバス uv 単位)
        let (lo, hi) = if self.view_angle == 0.0 {
            (half.min(0.5), (1.0 - half).max(0.5))
        } else {
            (0.0, 1.0)
        };
        self.view_center.x = self.view_center.x.clamp(lo, hi);
        self.view_center.y = self.view_center.y.clamp(lo, hi);
    }

    fn reset_view(&mut self) {
        self.view_zoom = 1.0;
        self.view_center = egui::vec2(0.5, 0.5);
        self.view_angle = 0.0;
    }

    /// カーソル下のキャンバス uv を固定して zoom を変え、center を解き直す(回転込み)
    fn zoom_at(&mut self, cursor: egui::Pos2, rect: egui::Rect, factor: f32) {
        let d = screen_uv(cursor, rect) - egui::vec2(0.5, 0.5);
        let dr = self.view_rotate(d);
        let old_span = 1.0 / self.view_zoom;
        let anchor = self.view_center + dr * old_span;
        self.view_zoom = (self.view_zoom * factor).clamp(1.0, MAX_ZOOM);
        let new_span = 1.0 / self.view_zoom;
        self.view_center = anchor - dr * new_span;
        self.clamp_view();
    }

    fn rotate_view(&mut self, delta: f32) {
        // [-π, π] に正規化(スライダー表示と往復のため)
        let mut a = self.view_angle + delta;
        let two_pi = std::f32::consts::TAU;
        a = (a + std::f32::consts::PI).rem_euclid(two_pi) - std::f32::consts::PI;
        self.view_angle = a;
        self.clamp_view();
    }

    /// texel = (center + S⁻¹·R(θ)·S·(画面uv − 0.5)·span) × (幅, 高さ)
    fn screen_to_texel(&self, pos: egui::Pos2, rect: egui::Rect) -> egui::Vec2 {
        let d = screen_uv(pos, rect) - egui::vec2(0.5, 0.5);
        let cuv = self.view_center + self.view_rotate(d) * (1.0 / self.view_zoom);
        cuv * egui::vec2(self.canvas.width as f32, self.canvas.height as f32)
    }

    /// screen_to_texel の逆
    fn texel_to_screen(&self, texel: egui::Pos2, rect: egui::Rect) -> egui::Pos2 {
        let cuv = texel.to_vec2() / egui::vec2(self.canvas.width as f32, self.canvas.height as f32);
        let d = rotate_uv(
            (cuv - self.view_center) * self.view_zoom,
            -self.view_angle,
            self.canvas_aspect(),
        );
        rect.min + (d + egui::vec2(0.5, 0.5)) * rect.size()
    }

    /// 水彩は最後に使っていたツールへ戻し、消しゴム状態は線画レイヤー間で引き継ぐ
    fn select_layer(&mut self, layer: ActiveLayer) {
        self.active_layer = layer;
        // 筆へのスポイトは筆の中身を変えて塗るツールにするので、水彩レイヤー以外では待機を解く
        if layer != ActiveLayer::Wet && self.palette_ui.eyedropper == Some(Eyedropper::Brush) {
            self.palette_ui.eyedropper = None;
        }
        // E キー保持中の一時消しゴムは元ツールへ戻してから切り替える(保持中の元ツールは
        // 前のレイヤーのものなので、そのまま残すとキーを離したとき別レイヤーのツールが復元される)
        if let Some(prev) = self.erase_hold.take() {
            self.tool = prev;
        }
        let eraser = matches!(self.tool, Tool::Raster { eraser: true, .. });
        match layer {
            ActiveLayer::Wet => self.tool = Tool::Wet(self.last_wet_tool),
            ActiveLayer::Pencil => {
                self.tool = Tool::Raster {
                    kind: RasterTool::Pencil,
                    eraser,
                };
            }
            ActiveLayer::Pen => {
                self.tool = Tool::Raster {
                    kind: RasterTool::Pen,
                    eraser,
                };
            }
            ActiveLayer::Highlight => {
                self.tool = Tool::Raster {
                    kind: RasterTool::Highlight,
                    eraser,
                };
            }
            ActiveLayer::Dried(_) => {} // canvas 側で描画をブロックする
        }
    }

    fn drawing_locked(&self) -> bool {
        matches!(self.active_layer, ActiveLayer::Dried(_))
    }

    /// 色は live パレット枠だけ更新され、乾燥済みは変わらない。混色皿はパレットを替えると色も替わる
    fn apply_palette(&mut self) {
        let mut renderer = self.render_state.renderer.write();
        let resources = &mut renderer.callback_resources;
        if let Some(canvas) = resources.get_mut::<GpuCanvas>() {
            canvas.set_palette(&self.render_state.queue, &self.palette);
        }
        if let Some(MixCanvas(mix)) = resources.get_mut::<MixCanvas>() {
            mix.set_palette(&self.render_state.queue, &self.palette);
        }
    }

    fn rebuild_shaders(&mut self) {
        let mut renderer = self.render_state.renderer.write();
        let resources = &mut renderer.callback_resources;
        if let Some(canvas) = resources.get_mut::<GpuCanvas>() {
            self.shader_error = canvas.rebuild_pipelines(&self.render_state.device).err();
        }
        // エラーは本体と同じ内容になるので、表示は本体のものだけにする
        if let Some(MixCanvas(mix)) = resources.get_mut::<MixCanvas>()
            && let Err(e) = mix.rebuild_pipelines(&self.render_state.device)
        {
            log::warn!("混色皿のシェーダーの再ビルドに失敗: {e}");
        }
    }

    fn save_mixpad(&self) {
        let wet = {
            let renderer = self.render_state.renderer.read();
            match renderer.callback_resources.get::<MixCanvas>() {
                Some(MixCanvas(mix)) => {
                    mix.export_wet(&self.render_state.device, &self.render_state.queue)
                }
                None => return,
            }
        };
        let result = wet.and_then(|wet| {
            mixpad_store::save(&MixpadState {
                size: MIX_CANVAS_SIZE,
                wet,
            })
        });
        match result {
            Ok(path) => log::debug!("混色皿を保存: {}", path.display()),
            Err(e) => log::warn!("混色皿を保存できません: {e}"),
        }
    }

    fn clear_mixpad(&mut self) {
        let mut renderer = self.render_state.renderer.write();
        if let Some(MixCanvas(mix)) = renderer.callback_resources.get_mut::<MixCanvas>() {
            mix.clear(&self.render_state.device, &self.render_state.queue);
        }
    }

    fn clear_canvas(&mut self) {
        {
            let mut renderer = self.render_state.renderer.write();
            if let Some(canvas) = renderer.callback_resources.get_mut::<GpuCanvas>() {
                canvas.clear(&self.render_state.device, &self.render_state.queue);
            }
        }
        self.line_history.clear();
        self.drop_line_select();
        // 退避テクスチャは次の水彩ストロークで上書きされるので消さなくてよい
        self.undo_stack.clear();
        self.wet_cleared = false;
    }

    /// 乾いた層はクリアせず [`Self::delete_dried_layer`] で層ごと消す
    fn clear_active_layer(&mut self) {
        if self.painting {
            return;
        }
        self.commit_line_select();
        let (target, name) = match self.active_layer {
            ActiveLayer::Pencil => (LineTarget::Pencil, "下書き(鉛筆)"),
            ActiveLayer::Pen => (LineTarget::Pen, "清書(ペン)"),
            ActiveLayer::Highlight => (LineTarget::Highlight, "ハイライト(白)"),
            ActiveLayer::Wet => {
                if self.wet_cleared {
                    return;
                }
                self.backup_wet_layer();
                if self.run_canvas_action(|c, d, q| {
                    c.clear_wet(d, q);
                    Ok(())
                }) {
                    log::info!("水彩(乾く前)をクリア");
                    self.invalidate_wet_undo();
                    self.undo_stack.push(UndoKind::Wet);
                    self.line_history.redo.clear();
                    self.wet_cleared = true;
                    self.status_msg = Some("水彩(乾く前)をクリアしました".to_owned());
                }
                return;
            }
            ActiveLayer::Dried(_) => return,
        };
        if self.run_canvas_action(move |c, d, q| {
            c.clear_line(d, q, target);
            Ok(())
        }) {
            log::info!("{name}をクリア");
            self.line_history.push_clear(target);
            self.undo_stack.push(UndoKind::Line);
            self.status_msg = Some(format!("{name}をクリアしました"));
        }
    }

    /// 元に戻せない。水彩の 1 段 undo には触れない
    fn delete_dried_layer(&mut self, index: usize) {
        if self.run_canvas_action(|c, d, q| c.delete_dried_layer(d, q, index)) {
            log::info!("乾いた層 {index} を削除");
            self.select_layer(ActiveLayer::Wet);
            self.status_msg = Some("乾いた層を削除しました".to_owned());
        }
    }

    /// ストローク中は履歴とテクスチャが食い違うので何もしない。範囲選択で動かしている途中なら、
    /// その変形を取り消す(まだ履歴に載っていない最後の操作なので)
    fn undo(&mut self) {
        if self.painting {
            return;
        }
        if self.cancel_line_select() {
            return;
        }
        match self.undo_stack.last().copied() {
            Some(UndoKind::Wet) => self.wet_undo(),
            Some(UndoKind::Line) => {
                self.line_undo();
            }
            None => {}
        }
    }

    /// 湿レイヤーは Redo を持たないため線画のみ(新しいストロークで線画 Redo は破棄済み=順序は破綻しない)
    fn redo(&mut self) {
        if self.painting {
            return;
        }
        self.commit_line_select();
        self.line_redo();
    }

    fn wet_undo(&mut self) {
        self.run_canvas_action(|c, d, q| {
            c.restore_wet(d, q);
            Ok(())
        });
        self.wet_cleared = false;
        if let Some(pos) = self.undo_stack.iter().rposition(|k| *k == UndoKind::Wet) {
            self.undo_stack.remove(pos);
        }
    }

    /// CPU で中身を変える前・記録に残す前に呼ぶ
    fn sync_brush(&mut self) {
        let mut synced = None;
        self.run_canvas_action(|c, d, q| {
            synced = Some(c.sync_brush(d, q)?);
            Ok(())
        });
        if let Some(load) = synced {
            self.brush_load = load;
        }
    }

    /// GPU のバッファへその場で書く。フレームのコールバックに載せると、egui が UI を組み直して
    /// 捨てたパスの分が届かないため
    fn set_brush(&mut self, load: BrushLoad) {
        self.brush_load = load;
        self.run_canvas_action(|c, _, q| {
            c.set_brush(q, load);
            Ok(())
        });
    }

    fn edit_brush(&mut self, edit: impl FnOnce(&mut BrushLoad)) {
        self.sync_brush();
        let mut load = self.brush_load;
        edit(&mut load);
        self.set_brush(load);
    }

    fn pull_brush(&mut self) {
        let renderer = self.render_state.renderer.read();
        if let Some(canvas) = renderer.callback_resources.get::<GpuCanvas>() {
            self.brush_load = canvas.brush_mirror();
        }
    }

    fn backup_wet_layer(&mut self) {
        self.run_canvas_action(|c, d, q| {
            c.backup_wet(d, q);
            Ok(())
        });
    }

    /// 乾かす / Fast Dry / 再湿潤 は湿レイヤーを別経路で書き替えるので、退避との整合が崩れる
    fn invalidate_wet_undo(&mut self) {
        self.undo_stack.retain(|k| *k != UndoKind::Wet);
    }

    /// 末尾の操作を Redo へ移し、その target テクスチャを履歴の起点の絵(無ければゼロ)へ戻して、
    /// 残りの操作を保存済みパラメータで引き直す(他の線種は無傷)
    fn line_undo(&mut self) -> bool {
        let Some(stroke) = self.line_history.done.pop() else {
            return false;
        };
        let target = stroke.target;
        self.line_history.redo.push(stroke);
        let base = self.line_history.redraw_base(target);
        let ops: Vec<(LineOp, SimParams, Vec<Splat>)> = self
            .line_history
            .live_strokes(target)
            .map(|s| (s.op, s.params, stroke_splats(s)))
            .collect();
        self.run_canvas_action(move |c, d, q| {
            match &base {
                Some(lines) => c.write_line(q, target, lines)?,
                None => c.clear_line(d, q, target),
            }
            for (op, params, splats) in &ops {
                match op {
                    LineOp::Stroke => c.rasterize_line(d, q, target, params, splats)?,
                    LineOp::Transform(transform) => c.transform_line(d, q, target, transform)?,
                    // live_strokes は最後のクリアより後だけを返す
                    LineOp::Clear => {}
                }
            }
            Ok(())
        });
        if let Some(pos) = self.undo_stack.iter().rposition(|k| *k == UndoKind::Line) {
            self.undo_stack.remove(pos);
        }
        true
    }

    fn line_redo(&mut self) -> bool {
        let Some(stroke) = self.line_history.redo.pop() else {
            return false;
        };
        let target = stroke.target;
        match stroke.op {
            LineOp::Clear => {
                self.run_canvas_action(move |c, d, q| {
                    c.clear_line(d, q, target);
                    Ok(())
                });
            }
            LineOp::Transform(transform) => {
                self.run_canvas_action(move |c, d, q| c.transform_line(d, q, target, &transform));
            }
            LineOp::Stroke => {
                let params = stroke.params;
                let splats = stroke_splats(&stroke);
                self.run_canvas_action(move |c, d, q| {
                    c.rasterize_line(d, q, target, &params, &splats)
                });
            }
        }
        self.line_history.done.push(stroke);
        self.undo_stack.push(UndoKind::Line);
        true
    }

    /// テキスト入力中は横取りしない
    fn handle_undo_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (undo, redo) = ctx.input(|i| {
            let cmd = i.modifiers.command;
            let z = i.key_pressed(egui::Key::Z);
            let undo = cmd && !i.modifiers.shift && z;
            let redo = cmd && ((i.modifiers.shift && z) || i.key_pressed(egui::Key::Y));
            (undo, redo)
        });
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
    }

    /// ペンタブレットのキー割当を想定した spring-loaded ショートカット。押している間だけ切り替え、
    /// 離すと元へ戻す(I = 筆へのスポイト、水彩レイヤーだけ / E = いまのレイヤーの消しゴム)。
    /// `ui()` 冒頭(パネル描画前)で呼ぶので、設定した self.tool / 待機フラグは同フレームで反映される
    fn handle_tool_shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let (i_down, e_down) = ctx.input(|i| {
            (
                !typing && i.key_down(egui::Key::I),
                !typing && i.key_down(egui::Key::E),
            )
        });

        // 待機中にキャンバスをクリックすると canvas.rs が拾って一旦待機を落とすが、
        // 押しっぱなしなら次フレームでここが再び立てるので連続で拾える
        if i_down && self.active_layer == ActiveLayer::Wet {
            self.palette_ui.eyedropper = Some(Eyedropper::Brush);
            self.eyedropper_hold = true;
        } else if self.eyedropper_hold {
            self.palette_ui.eyedropper = None;
            self.eyedropper_hold = false;
        }

        let erasing = e_down
            && match self.active_layer {
                ActiveLayer::Wet => {
                    // params.tool も直接同期し、パネル非表示でも効くようにする
                    self.erase_hold.get_or_insert(self.tool);
                    self.tool = Tool::Wet(WetTool::Erase);
                    self.params.tool = WetTool::Erase.gpu_id();
                    true
                }
                ActiveLayer::Pencil | ActiveLayer::Pen | ActiveLayer::Highlight => {
                    // raster_tool_header が self.tool から eraser を読み直して line_eraser を
                    // 同期するので、ここは self.tool を立てるだけ
                    self.erase_hold.get_or_insert(self.tool);
                    if let Tool::Raster { kind, .. } = self.tool {
                        self.tool = Tool::Raster { kind, eraser: true };
                    }
                    true
                }
                ActiveLayer::Dried(_) => false,
            };
        if !erasing && let Some(prev) = self.erase_hold.take() {
            self.tool = prev;
            if let Some(wt) = self.tool.wet() {
                self.params.tool = wt.gpu_id();
            }
        }
    }

    /// 失敗はステータス表示に流す。成功したら true
    fn run_canvas_action(
        &mut self,
        action: impl FnOnce(
            &mut GpuCanvas,
            &egui_wgpu::wgpu::Device,
            &egui_wgpu::wgpu::Queue,
        ) -> Result<(), String>,
    ) -> bool {
        let result = {
            let mut renderer = self.render_state.renderer.write();
            match renderer.callback_resources.get_mut::<GpuCanvas>() {
                Some(canvas) => action(canvas, &self.render_state.device, &self.render_state.queue),
                None => Err("キャンバスが初期化されていません".to_owned()),
            }
        };
        match result {
            Ok(()) => true,
            Err(e) => {
                self.status_msg = Some(e);
                false
            }
        }
    }

    /// 同一入力での A/B 比較のため、必ず白紙から再生する。パレットは記録時のものへ切り替える
    fn start_replay(&mut self, recording: Recording, palette: pigment::Palette) {
        self.clear_canvas();
        self.stroke.end();
        self.painting = false;
        // 線画レイヤー選択中だと line_target が立ち、splat が線画へ流れる
        if self.active_layer != ActiveLayer::Wet {
            self.select_layer(ActiveLayer::Wet);
        }
        self.palette = palette;
        self.apply_palette();
        // 再生中の再開でも最初の値を保つよう、既に退避済みなら上書きしない
        self.replay_ui
            .saved_channel
            .get_or_insert(self.params.brush_channel);
        if self.replay_saved_brush.is_none() {
            self.sync_brush();
            self.replay_saved_brush = Some(self.brush_load);
        }
        self.replay_ui.player = Some(Player::new(recording));
        self.has_painted = true;
    }

    /// Player::advance が params.brush_channel を記録値で上書きするため、戻さないと
    /// 再生後に選択顔料が最後のストロークの色へ飛ぶ(params.tool は毎フレーム
    /// self.tool から再同期されるので復元不要)
    fn stop_replay(&mut self) {
        self.replay_ui.player = None;
        if let Some(load) = self.replay_saved_brush.take() {
            self.set_brush(load);
        }
        if let Some(channel) = self.replay_ui.saved_channel.take() {
            self.params.brush_channel = channel;
        }
    }

    /// マウスとペンの共通経路。座標はウィンドウ論理ピクセル → キャンバステクセルに変換。
    /// 線画の点 → splat の変換は `linehist::stroke_splats`(Undo の引き直し)と揃える
    fn apply_pointer_events(
        &mut self,
        events: &[PointerEvent],
        rect: egui::Rect,
        splats: &mut Vec<Splat>,
    ) {
        // 記録は params.tool = WetTool の gpu_id を前提に再生するため、流体ストロークだけを対象にする
        let recordable = self.tool.wet().is_some();
        let line_target = self.line_target();
        for ev in events {
            match ev.phase {
                PointerPhase::Down => {
                    if !rect.contains(ev.pos) {
                        continue;
                    }
                    self.painting = true;
                    self.has_painted = true;
                    self.stroke.begin();
                    if self.auto_refill {
                        self.set_brush(self.brush_refill);
                    }
                    // 自動補充しないときは前のストロークの残りから始まるので、GPU の最新の値を待つ
                    if (self.replay_ui.recorder.is_some() || self.capture.is_some()) && recordable {
                        if !self.auto_refill {
                            self.sync_brush();
                        }
                        let load = self.brush_load;
                        let (channel, tool) = (self.params.brush_channel, self.params.tool);
                        for recorder in self.recorders() {
                            recorder.begin_stroke(channel, tool, Some(load));
                        }
                        let name = format!("{:?}", self.tool);
                        if let Some(c) = &mut self.capture {
                            c.stroke_begin(&name, channel, Some(&load));
                        }
                    }
                    self.line_smoother = line_target.and_then(|t| line_smoother(t, &self.params));
                    if let Some(target) = line_target {
                        self.line_history.begin(target, self.params);
                        if target == LineTarget::Pen {
                            self.run_canvas_action(|c, d, q| {
                                c.snapshot_pen_base(d, q);
                                Ok(())
                            });
                        }
                    } else {
                        // このフレームの splat + シミュより前=ストローク直前の状態を捉える
                        self.backup_wet_layer();
                    }
                }
                PointerPhase::Move => {}
                PointerPhase::Up => {
                    if self.painting {
                        self.painting = false;
                        // 手ぶれ補正で遅れているペン先を終点まで描き切る
                        if let Some(mut smoother) = self.line_smoother.take() {
                            let mut points = Vec::new();
                            smoother.finish(&mut points);
                            let base = self.active_base_radius();
                            let params = &self.params;
                            for (pos, pressure) in points {
                                self.stroke.add_motion(
                                    pos,
                                    pressure,
                                    |p| params.splat_spacing(base, p),
                                    splats,
                                );
                            }
                        }
                        self.stroke.end();
                        self.feed_pos = None;
                        if recordable {
                            for recorder in self.recorders() {
                                recorder.end_stroke();
                            }
                            if let Some(c) = &self.capture {
                                c.stroke_end(&self.brush_load);
                            }
                        }
                        if line_target.is_some() {
                            if self.line_history.finish() {
                                self.undo_stack.push(UndoKind::Line);
                            }
                        } else {
                            // 退避は最新1本ぶんだけなので、古い Wet マーカーを外して積み直す。
                            // 新ストロークは線画 Redo も無効化する
                            self.invalidate_wet_undo();
                            self.undo_stack.push(UndoKind::Wet);
                            self.line_history.redo.clear();
                            self.wet_cleared = false;
                        }
                    }
                    continue;
                }
            }
            if !self.painting {
                continue;
            }
            let px = self.screen_to_texel(ev.pos, rect);
            // サンプル間隔は筆圧を反映した実効半径から(細い筆入れでも隙間を作らない)
            let base = self.active_base_radius();
            let params = &self.params;
            let start = splats.len();
            let spacing = |p| params.splat_spacing(base, p);
            if let Some(smoother) = &mut self.line_smoother {
                let mut points = Vec::new();
                smoother.push([px.x, px.y], ev.pressure, &mut points);
                for (pos, pressure) in points {
                    self.stroke.add_motion(pos, pressure, spacing, splats);
                }
            } else {
                self.stroke
                    .add_motion([px.x, px.y], ev.pressure, spacing, splats);
            }
            if self.tool == Tool::Wet(WetTool::Paint) {
                self.brush_frame.drag(&mut splats[start..], &self.params);
            }
            self.feed_pos = Some(([px.x, px.y], ev.pressure));
            // 補間前の生の点を記録する(再生時に補間し直すため、ブラシ半径や筆圧マッピングを
            // 変えても同じストロークを引ける)
            if recordable {
                for recorder in self.recorders() {
                    recorder.add_point([px.x, px.y], ev.pressure);
                }
            }
            if line_target.is_some() {
                self.line_history.push_point([px.x, px.y], ev.pressure);
            }
        }
    }

    /// 塗る筆を置いたまま動かさないフレームでも splat を1つ積む(`Splat.feed` = 1。初速なし)。
    /// 筆と紙の受け渡しは動いているときと同じ式なので、紙と釣り合うまで色水が出続ける
    pub(in crate::app) fn hold_still(&mut self, splats: &mut Vec<Splat>) {
        if !self.painting || self.tool != Tool::Wet(WetTool::Paint) || !splats.is_empty() {
            return;
        }
        let Some((pos, pressure)) = self.feed_pos else {
            return;
        };
        let start = splats.len();
        splats.push(Splat::feed_at(pos, pressure));
        self.brush_frame.drag(&mut splats[start..], &self.params);
    }

    /// 筆圧前の基準値(テクセル)
    fn active_base_radius(&self) -> f32 {
        match self.tool {
            Tool::Raster { kind, eraser } => self.params.line_radius(kind.line_mode(), eraser),
            _ => self.params.brush_radius,
        }
    }

    /// 上限は各スライダーと揃える。書き込み先は active_base_radius と同じ対応で選ぶ
    fn adjust_active_radius(&mut self, delta: f32) {
        let (r, max) = match self.tool {
            Tool::Raster { kind, eraser } => (
                self.params.line_radius_mut(kind.line_mode(), eraser),
                paint_core::sim::LINE_RADIUS_MAX,
            ),
            _ => (
                &mut self.params.brush_radius,
                paint_core::sim::BRUSH_RADIUS_MAX,
            ),
        };
        *r = (*r + delta).clamp(1.0, max);
    }

    /// Some なら splat を linesplat.wgsl へ流す
    fn line_target(&self) -> Option<LineTarget> {
        match self.tool {
            Tool::Raster {
                kind: RasterTool::Pencil,
                ..
            } => Some(LineTarget::Pencil),
            Tool::Raster {
                kind: RasterTool::Pen,
                ..
            } => Some(LineTarget::Pen),
            Tool::Raster {
                kind: RasterTool::Highlight,
                ..
            } => Some(LineTarget::Highlight),
            _ => None,
        }
    }

    fn pick(&mut self, target: Eyedropper, surface: Surface, pos: egui::Pos2, rect: egui::Rect) {
        match target {
            Eyedropper::Brush => self.pick_to_brush(surface, pos, rect),
            Eyedropper::Slot => {
                self.pick_to_slot(surface, pos, rect);
                // 「色をつくる」モーダルから来たので、拾った色を見られるよう開き直す
                self.palette_ui.color_modal = true;
            }
        }
    }

    /// 筆の顔料を捨てて、カーソル下の湿レイヤーの顔料比で合計1回分を取る。水は紙の濡れ具合まで
    /// 増やす(減らさない)。乾いた層は乾かした時点のパレットで記録されていて今の4スロットへ
    /// 写せないので拾わない
    fn pick_to_brush(&mut self, surface: Surface, pos: egui::Pos2, rect: egui::Rect) {
        let (t, spec) = match surface {
            Surface::Canvas => (self.screen_to_texel(pos, rect), self.canvas),
            Surface::MixPad => (mixpad_texel(pos, rect), MIX_CANVAS),
        };
        if !(0.0..spec.width as f32).contains(&t.x) || !(0.0..spec.height as f32).contains(&t.y) {
            return;
        }
        let read = {
            let renderer = self.render_state.renderer.read();
            match surface_canvas(&renderer.callback_resources, surface) {
                Some(canvas) => canvas.read_wet_sample(
                    &self.render_state.device,
                    &self.render_state.queue,
                    t.x as u32,
                    t.y as u32,
                    EYEDROPPER_RADIUS,
                ),
                None => Err("キャンバスが初期化されていません".to_owned()),
            }
        };
        let sample = match read {
            Ok(a) => a,
            Err(e) => {
                self.status_msg = Some(e);
                return;
            }
        };
        let mut amounts = sample.pigment;
        let wetness = self.params.paper_wetness(sample.water);
        let total: f32 = amounts.iter().sum();
        if total < EYEDROPPER_MIN_PIGMENT {
            self.status_msg = Some(
                "スポイト: ここには水彩レイヤーの絵の具がありません(乾いた層の色は拾えません)"
                    .to_owned(),
            );
            return;
        }
        // 筆の色見本に余計な色が出ないように
        for a in &mut amounts {
            if *a < total * EYEDROPPER_MIN_SHARE {
                *a = 0.0;
            }
        }
        self.edit_brush(|b| {
            b.clear_pigment();
            b.take_mix(amounts, paint_core::load::TAKE_DOSE);
            b.fill_water_to(wetness);
        });
        self.after_brush_take();
        let main = (0..4)
            .max_by(|&a, &b| amounts[a].total_cmp(&amounts[b]))
            .unwrap_or(0);
        self.params.brush_channel = main as u32;
        let sum: f32 = amounts.iter().sum();
        let parts: Vec<String> = (0..4)
            .filter(|&i| amounts[i] > 0.0)
            .map(|i| {
                format!(
                    "{} {:.0}%",
                    self.palette.pigments[i].name,
                    amounts[i] / sum * 100.0
                )
            })
            .collect();
        self.status_msg = Some(format!("スポイト: 筆 ← {}", parts.join(" / ")));
    }

    /// 表示色を拾うので、混ざってできた見た目の色や乾いた層の色がそのまま顔料の基本色になる
    fn pick_to_slot(&mut self, surface: Surface, pos: egui::Pos2, rect: egui::Rect) {
        // snapshot を画面と同じビュー変換で焼くので、画面 uv でそのまま索引する。screen_to_texel は
        // キャンバステクセルなので拡大・回転時にはズレる
        let (spec, view) = match surface {
            Surface::Canvas => (self.canvas, self.view_uniform()),
            Surface::MixPad => (MIX_CANVAS, ViewUniform::default()),
        };
        let (width, height) = (spec.width, spec.height);
        let su = screen_uv(pos, rect);
        let x = ((su.x * width as f32) as i32).clamp(0, width as i32 - 1) as u32;
        let y = ((su.y * height as f32) as i32).clamp(0, height as i32 - 1) as u32;
        let data = {
            let renderer = self.render_state.renderer.read();
            match surface_canvas(&renderer.callback_resources, surface) {
                Some(canvas) => {
                    canvas.snapshot(&self.render_state.device, &self.render_state.queue, &view)
                }
                None => Err("キャンバスが初期化されていません".to_owned()),
            }
        };
        let data = match data {
            Ok(d) => d,
            Err(e) => {
                self.status_msg = Some(e);
                return;
            }
        };
        // snapshot は RGBA8 の行連続(bytes_per_row = 幅×4、パディングなし)
        let idx = ((y * width + x) * 4) as usize;
        let rgb = [data[idx], data[idx + 1], data[idx + 2]];
        let slot = self.params.brush_channel.min(3) as usize;
        self.palette.pigments[slot].rgb = rgb;
        self.apply_palette();
        self.status_msg = Some(format!(
            "スポイト: スロット #{} ← #{:02X}{:02X}{:02X}",
            slot + 1,
            rgb[0],
            rgb[1],
            rgb[2]
        ));
    }

    /// ビュー変換なし・レンダ格子の解像度で書く。ファイル名のプリセット名は「どの設定の絵か」を残すため
    fn save_snapshot(&mut self) {
        let result = (|| -> Result<PathBuf, String> {
            let data = {
                let renderer = self.render_state.renderer.read();
                let canvas = renderer
                    .callback_resources
                    .get::<GpuCanvas>()
                    .ok_or("キャンバスが初期化されていません")?;
                canvas.export_image(
                    &self.render_state.device,
                    &self.render_state.queue,
                    &crate::gpu::ViewUniform::default(),
                )?
            };
            let dir = crate::assets::base_dir().join("snapshots");
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
            let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
            let preset = self.preset_ui.store.name.trim();
            let name = if preset.is_empty() {
                format!("{stamp}.png")
            } else {
                format!("{stamp}_{preset}.png")
            };
            let path = dir.join(name);
            crate::export::save_png(
                &path,
                self.canvas.render_width,
                self.canvas.render_height,
                &data,
                paint_core::sim::print_pixels_per_meter(&self.canvas),
            )
            .map_err(|e| format!("PNG の書き出しに失敗: {e}"))?;
            Ok(path)
        })();
        self.status_msg = Some(match result {
            Ok(path) => format!("保存: {}", path.display()),
            Err(e) => e,
        });
    }

    /// 閉じる要求が来たら一度止めて書き出し、UI スクショが届いてから(待ちきれなければそのまま)閉じる
    fn capture_frame(&mut self, ctx: &egui::Context) {
        let Some(c) = &mut self.capture else {
            return;
        };
        c.observe(
            &format!("{:?}", self.tool),
            &self.params,
            self.status_msg.as_ref(),
        );
        match c.closing {
            Closing::Running => {
                if ctx.input(|i| i.viewport().close_requested()) {
                    c.closing = Closing::WaitingShot(0);
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                        egui::UserData::default(),
                    ));
                    self.flush_capture();
                }
            }
            Closing::WaitingShot(waited) => {
                let image = ctx.input(|i| {
                    i.raw.events.iter().rev().find_map(|e| match e {
                        egui::Event::Screenshot { image, .. } => Some(image.clone()),
                        _ => None,
                    })
                });
                match image {
                    Some(image) => c.save_ui_shot(&image),
                    None if waited < capture::SHOT_TIMEOUT_FRAMES => {
                        c.closing = Closing::WaitingShot(waited + 1);
                        ctx.request_repaint();
                        return;
                    }
                    None => log::warn!("UI スクショが届かないまま閉じます"),
                }
                c.closing = Closing::Done;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Closing::Done => {}
        }
    }

    fn flush_capture(&mut self) {
        if self.capture.is_none() {
            return;
        }
        let png = self.canvas_rgba();
        let work = self.export_work().and_then(|w| work::encode(&w));
        if let Some(c) = &mut self.capture {
            c.flush(&self.params, &self.palette, self.canvas, png, work);
        }
    }

    fn recorders(&mut self) -> impl Iterator<Item = &mut crate::replay::Recorder> {
        self.replay_ui
            .recorder
            .iter_mut()
            .chain(self.capture.as_mut().map(|c| &mut c.recorder))
    }

    /// RGBA8 行連続、シミュ格子の幅×高さ。ビューに依らず全体を無回転で焼く
    fn canvas_rgba(&self) -> Result<Vec<u8>, String> {
        let renderer = self.render_state.renderer.read();
        let canvas = renderer
            .callback_resources
            .get::<GpuCanvas>()
            .ok_or("キャンバスが初期化されていません")?;
        canvas.snapshot(
            &self.render_state.device,
            &self.render_state.queue,
            &crate::gpu::ViewUniform::default(),
        )
    }

    /// egui は次フレーム以降に `Event::Screenshot` で結果を返すので、ここでは要求だけ立て、
    /// 保存は `poll_ui_screenshot` が受け取ってから行う
    fn request_ui_screenshot(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        self.screenshot_pending = true;
        self.status_msg = Some("UI スクショを撮影中…".to_owned());
    }

    /// 外部から「最新の UI」を常に同じパスで読めるよう、タイムスタンプでなく上書き保存にする
    fn poll_ui_screenshot(&mut self, ctx: &egui::Context) {
        if !self.screenshot_pending {
            return;
        }
        // 要求は自分だけが出すので、届いた Screenshot イベントは自分の要求への返答
        let image = ctx.input(|i| {
            i.raw.events.iter().rev().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        let Some(image) = image else {
            return; // 撮影は数フレーム遅れる
        };
        self.screenshot_pending = false;
        let result = (|| -> Result<PathBuf, String> {
            let dir = screenshots_dir();
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
            let path = dir.join("ui-latest.png");
            let [w, h] = image.size;
            image::save_buffer(
                &path,
                image.as_raw(),
                w as u32,
                h as u32,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("PNG の書き出しに失敗: {e}"))?;
            Ok(path)
        })();
        self.status_msg = Some(match result {
            Ok(path) => format!("UI スクショ保存(AI 用): {}", path.display()),
            Err(e) => e,
        });
    }

    fn save_work(&mut self, name: &str) -> Result<PathBuf, String> {
        work::save(name, &self.export_work()?)
    }

    fn export_work(&self) -> Result<work::WorkFile, String> {
        let renderer = self.render_state.renderer.read();
        let canvas = renderer
            .callback_resources
            .get::<GpuCanvas>()
            .ok_or("キャンバスが初期化されていません")?;
        let textures = canvas.export_state(&self.render_state.device, &self.render_state.queue)?;
        let layers = canvas
            .layers
            .iter()
            .map(|l| work::StoredLayer {
                slot: l.slot,
                visible: l.visible,
                density: l.density,
            })
            .collect();
        Ok(work::WorkFile {
            // app 側の写し self.canvas との取り違え防止
            canvas: canvas.spec(),
            params: self.params,
            palette: self.palette.clone(),
            layers,
            layer_palettes: canvas.layer_palettes.clone(),
            textures,
        })
    }

    fn load_work(&mut self, name: &str) {
        let file = match work::load(name) {
            Ok(f) => f,
            Err(e) => {
                self.status_msg = Some(e);
                return;
            }
        };
        // テクスチャ寸法が一致しないと書き戻せない(仕様は decode で validate 済み)
        if file.canvas != self.canvas {
            self.recreate_canvas(file.canvas);
        }
        let result: Result<(), String> = {
            let mut renderer = self.render_state.renderer.write();
            match renderer.callback_resources.get_mut::<GpuCanvas>() {
                Some(canvas) => {
                    canvas
                        .import_state(&self.render_state.queue, &file.textures)
                        .map(|()| {
                            canvas.layers = file
                                .layers
                                .iter()
                                .map(|l| DriedLayer {
                                    slot: l.slot,
                                    visible: l.visible,
                                    density: l.density,
                                })
                                .collect();
                            // decode が層数一致を検査済み
                            canvas.layer_palettes = file.layer_palettes.clone();
                            canvas.sync_layers(&self.render_state.queue);
                            // latent 本体は import_state が復元済みで、ここは physics と live 枠を整える
                            canvas.set_palette(&self.render_state.queue, &file.palette);
                        })
                }
                None => Err("キャンバスが初期化されていません".to_owned()),
            }
        };
        if let Err(e) = result {
            self.status_msg = Some(e);
            return;
        }
        self.params = file.params;
        self.palette = file.palette;
        self.apply_palette();
        // 作品のパレットは保存済みパレットとは別物なので、残すと「変更あり」表示が誤誘導する
        self.palette_ui.store.name.clear();
        // このあと引いた線を元に戻しても、読み込んだ線は残る
        self.line_history.reset_with_base(file.textures.lines);
        self.drop_line_select();
        self.undo_stack.clear();
        self.wet_cleared = false;
        self.stroke.end();
        self.painting = false;
        self.work_ui.store.name = name.to_owned();
        self.has_painted = true;
        self.status_msg = Some(format!("読込: {name}"));
    }

    fn canvas_has_content(&self) -> bool {
        if self.has_painted {
            return true;
        }
        let renderer = self.render_state.renderer.read();
        renderer
            .callback_resources
            .get::<GpuCanvas>()
            .is_some_and(|c| !c.layers.is_empty())
    }

    /// 本体のキャンバスと混色皿は同じ時間を進む
    fn advance_clock(&mut self, ctx: &egui::Context) {
        // 時間は固定刻み(1/60 秒)で数える。リフレッシュレートに依らず同じ実時間で同じだけ乾き、
        // 記録再生も刻み単位なので別のモニタで再生しても同じテンポになる
        let dt = ctx.input(|i| i.stable_dt);
        // 早送りは時計そのものを速めるので、乾燥・にじみ・筆の補充がそろって速まり、
        // 記録も刻み単位のまま残る(再生すると等速で同じ結果になる)
        let fast_forward =
            !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_down(egui::Key::F));
        if fast_forward != self.fast_forward {
            log::info!("早送り: {}", if fast_forward { "開始" } else { "終了" });
            self.fast_forward = fast_forward;
        }
        let speed = if fast_forward {
            FAST_FORWARD_SPEED
        } else {
            1.0
        };
        let ticks = self.sim_clock.advance(dt * speed);
        self.frame_ticks = ticks;
        self.brush_clock.tick(ticks);
        self.frame_sim_steps = if self.paused {
            u32::from(std::mem::take(&mut self.step_once))
        } else {
            ticks * self.steps_per_tick
        };
    }

    fn tool_panel(&mut self, ui: &mut egui::Ui) {
        self.active_tools_panel(ui);
        if self.dev_mode {
            self.tuning_dev_panel(ui);
            self.replay_panel(ui);
            self.shader_status(ui);
        }
    }
}

impl eframe::App for PaintApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string("dev_mode", self.dev_mode.to_string());
        if let Ok(json) = serde_json::to_string(&self.palette) {
            storage.set_string("palette", json);
        }
        storage.set_string("palette_name", self.palette_ui.store.name.clone());
        storage.set_string("auto_refill", self.auto_refill.to_string());
        if let Ok(json) = serde_json::to_string(&self.brush_refill) {
            storage.set_string("brush_load", json);
        }
        if self.mixpad_persist {
            self.save_mixpad();
        }
    }

    /// ウィンドウの閉じる以外の経路で終わったときも、解析用キャプチャの記録は残す
    fn on_exit(&mut self) {
        self.flush_capture();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.watcher.take_dirty() {
            self.rebuild_shaders();
        }
        self.poll_video_export();
        self.pull_brush();
        self.advance_clock(ui.ctx());

        self.handle_undo_shortcuts(ui.ctx());

        self.handle_tool_shortcuts(ui.ctx());

        if self.shot_watcher.take_request() {
            self.request_ui_screenshot(ui.ctx());
        }
        self.capture_frame(ui.ctx());
        self.poll_ui_screenshot(ui.ctx());

        // 左右・中央パネルより先に show して上端の帯を確保する
        egui::Panel::top("menu_bar").show(ui, |ui| self.menu_bar(ui));

        egui::Panel::left("tools")
            .default_size(260.0)
            .show(ui, |ui| {
                // 下端の帯はスクロール域より先に確保しないと、スクロール域が残りの高さを
                // 取り切って下端の帯に重なる
                egui::Panel::bottom("dev_toggle").show(ui, |ui| self.dev_mode_toggle(ui));
                if self.status_msg.is_some() {
                    egui::Panel::bottom("status_bar").show(ui, |ui| self.status_bar(ui));
                }
                self.undo_controls(ui);
                ui.separator();
                self.layer_stack_panel(ui);
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| self.tool_panel(ui));
            });

        egui::Panel::right("layers")
            .default_size(290.0)
            .show(ui, |ui| {
                self.dry_controls(ui);
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.wet_palette_panel(ui);
                    ui.separator();
                    self.view_panel(ui);
                });
            });

        self.error_overlay(ui);

        egui::CentralPanel::default().show(ui, |ui| self.canvas_ui(ui));

        // ctx を先に clone して、&mut self を捕捉する closure と ui.ctx() の同時借用を回避する
        let ctx = ui.ctx().clone();
        self.file_modals(&ctx);
        self.color_edit_modal(&ctx);

        // 常時シミュレーションが走るため連続再描画
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 長方形のキャンバスでも、uv で回した差分はテクセル単位で見てただの回転(せん断にならない)
    #[test]
    fn rotate_uv_is_rotation_in_texels() {
        let (w, h) = (1664.0f32, 2352.0f32);
        let texel = |d: egui::Vec2| egui::vec2(d.x * w, d.y * h);
        for angle in [0.3f32, std::f32::consts::FRAC_PI_2, 2.5] {
            let (s, c) = angle.sin_cos();
            for d in [
                egui::vec2(0.1, 0.0),
                egui::vec2(0.0, 0.1),
                egui::vec2(0.07, -0.04),
            ] {
                let t = texel(d);
                let want = egui::vec2(t.x * c - t.y * s, t.x * s + t.y * c);
                let got = texel(rotate_uv(d, angle, w / h));
                assert!(
                    (got - want).length() < 1e-4 * t.length(),
                    "角度 {angle}: {t:?} → {got:?}(期待 {want:?})"
                );
            }
        }
    }
}
