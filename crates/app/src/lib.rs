//! [`PaintApp`] の状態・ライフサイクルと eframe::App の描画エントリ。パネルの描画は [`ui`] 配下。

mod callback;
pub mod capture;
mod cues;
mod input;
mod shot_request;
#[cfg(target_os = "macos")]
pub use input::mac_pen;
#[cfg(target_arch = "wasm32")]
pub use input::web_pen;
mod keys;
mod lineselect;
mod mixpad_store;
mod ui;
mod usage_log;
#[cfg(target_arch = "wasm32")]
mod web_files;

/// eframe のアプリ ID(保存先のフォルダ名にもなる)
pub const APP_ID: &str = "kasaneiro";

use crate::capture::{Capture, Closing};
use crate::input::{MouseSource, PenSource, PointerEvent, PointerPhase};
use crate::mixpad_store::MixpadState;
use ::brush::Splat;
use ::brush::load::{BrushClock, BrushFrame, BrushLoad};
use ::brush::{LineSmoother, StrokeState};
use ::clock::{FAST_FORWARD_SPEED, SimClock};
use ::replay::{Player, Recording};
use ::tool::{ActiveLayer, Tool, ToolState, WetTool};
use callback::MixCanvas;
use canvas::CanvasSpec;
use canvas::DEFAULT_CANVAS;
use eframe::egui;
use eframe::egui_wgpu;
use gpu::hot_reload::ShaderWatcher;
use gpu::{GpuCanvas, MIX_CANVAS, MIX_CANVAS_SIZE, ViewUniform};
use history::{History, UndoKind};
use journal::Journal;
use keymap::Action;
use lineart::{LineLayer, LineOp, line_smoother, stroke_splats};

use ::usage::{Refusal, Undone};
use params::SimParams;
use shot_request::{ScreenshotWatcher, screenshots_dir};
use std::path::PathBuf;
use store::backup::{self, BackupInfo};
use ui::{Eyedropper, NamedStore, PaletteUi, PresetUi, ReplayUi, WorkUi};

/// uv は 0..1 で、縦横それぞれ枠の幅・高さで割る
fn screen_uv(pos: egui::Pos2, rect: egui::Rect) -> egui::Vec2 {
    (pos - rect.min) / rect.size().max(egui::vec2(1.0, 1.0))
}

fn geom_vec(v: egui::Vec2) -> geom::Vec2 {
    geom::vec2(v.x, v.y)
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
        egui::FontData::from_static(include_bytes!("../../../assets/fonts/MPLUS1p-Regular.ttf"))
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

/// 文字色を、どちらのテーマでも背景(パネル・キー表記の地)との比が 4.5:1 以上になるように決める。
/// 弱い文字は egui の既定だと 3:1 を切る
fn install_colors(ctx: &egui::Context) {
    use egui::Color32;
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        let v = &mut style.visuals;
        v.widgets.noninteractive.fg_stroke.color = Color32::from_gray(190);
        v.weak_text_color = Some(Color32::from_gray(145));
        // チェックボックスの箱・スライダーの溝の塗り。背景との比が 3:1 以上
        v.widgets.inactive.bg_fill = Color32::from_gray(104);
        v.widgets.inactive.fg_stroke.color = Color32::from_gray(235);
        v.error_fg_color = Color32::from_rgb(255, 110, 110);
    });
    ctx.style_mut_of(egui::Theme::Light, |style| {
        let v = &mut style.visuals;
        v.weak_text_color = Some(Color32::from_gray(105));
        v.widgets.inactive.bg_fill = Color32::from_gray(140);
        v.widgets.inactive.fg_stroke.color = Color32::from_gray(20);
        v.hyperlink_color = Color32::from_rgb(0, 90, 180);
        v.warn_fg_color = Color32::from_rgb(160, 75, 0);
        v.error_fg_color = Color32::from_rgb(190, 0, 0);
    });
}

/// 押すだけのキー割り当てを受け付けてよいか。文字の入力中・モーダルを開いている間は受けない
fn keys_free(app: &PaintApp, ctx: &egui::Context) -> bool {
    !ctx.egui_wants_keyboard_input() && !app.modal_open()
}

/// 破壊操作(新規キャンバス・全部消す)はモーダル内の明示ボタンで確認する
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileModal {
    Work,
    /// 対象名は WorkUi::pending
    WorkOverwrite,
    /// 対象名は WorkUi::pending
    WorkLoad,
    Preset,
    /// 対象は PaletteUi::overwrite
    PaletteOverwrite,
    /// 絵を消して記録を再生する確認。対象は ReplayUi::pending_replay
    Replay,
    /// 対象名は PresetUi::pending
    PresetOverwrite,
    /// 対象名は ReplayUi::pending_name
    StrokeOverwrite,
    NewCanvas,
    Clear,
    Shortcuts,
    About,
    /// 対象は PaintApp::backup_found
    BackupRestore,
    /// 長さを選んで制作過程の動画の書き出しを始める
    Timelapse,
}

/// 制作過程を記録するか。Web 版は起点の筆の中身を GPU から同期で読み戻せず、動画にも書き出せないので取らない
const JOURNALING: bool = cfg!(not(target_arch = "wasm32"));

#[expect(clippy::struct_excessive_bools)]
pub struct PaintApp {
    render_state: egui_wgpu::RenderState,
    params: SimParams,
    /// 描画先のレイヤーとツール。splat の分岐に要る値は `sync_tool_params` で params へ写す
    tools: ToolState,
    /// 使い方のログ。None = 取らない
    usage: Option<usage_log::UsageLog>,
    /// I キーを押している間 true(UI のトグルとは独立に動く)
    eyedropper_hold: bool,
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
    /// 押している色・水・拭う(番号は ui/tools.rs の swatch_press)
    swatch_held: Option<usize>,
    /// キーで取っている色・水・拭う(番号は同じ)
    swatch_key: Option<usize>,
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
    /// 右パネルの早送りボタンを押している
    fast_forward_button: bool,
    preset_ui: PresetUi,
    work_ui: WorkUi,
    replay_ui: ReplayUi,
    status_msg: Option<String>,
    file_modal: Option<FileModal>,
    /// 水彩の退避の実体は GpuCanvas::wet_backup
    history: History,
    /// 動かした分は線画テクスチャへプレビューとして書いてあり、確定で履歴に載る
    line_select: Option<lineart::Selection>,
    /// 編集したら apply_palette() で GPU へ。乾かすと現行パレットの色がそのレイヤー専用スロットへ
    /// 記録される(遡って変色しない)
    palette: pigment::Palette,
    palette_ui: PaletteUi,
    view: canvas::View,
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
    /// 左右のパネルを隠してキャンバスを広げている
    panels_hidden: bool,
    mixpad: MixPad,
    /// eframe の保存先があるときだけ true(e2e では false)
    mixpad_persist: bool,
    /// フレーム頭に一度だけ時計を進める。本体と混色皿で共有
    frame_ticks: u32,
    /// 一時停止・1ステップ込み。本体と混色皿で共有
    frame_sim_steps: u32,
    /// ウィジェットが組み立てた1フレーム分の入力。step_canvases が GPU へ流す
    main_frame: Option<gpu::Frame>,
    /// 皿を折りたたんでいる間は None
    mixpad_frame: Option<gpu::Frame>,
    /// いまのキャンバスに描いたか(絵を破棄する操作の確認を出す条件)。最初の一筆・作品の読込で true。
    /// 記録の再生だけでできた絵は、もう一度再生すれば出るので数えない
    has_painted: bool,
    /// いま開いている作品の名前(最後に保存・読込した作品)。Some なら Ctrl+S で確認なしに上書き保存する。
    /// 新規キャンバス・全部消す・バックアップからの復元で None に戻る
    current_work: Option<String>,
    /// 最後の保存・読込から絵を変えたか(ウィンドウタイトルの印)
    unsaved: bool,
    /// 最後のバックアップ・保存・読込から絵を変えたか(自動バックアップを取る条件)
    backup_stale: bool,
    /// 自動バックアップを取るか(eframe の保存先があるときだけ。e2e では false)
    auto_backup: bool,
    /// 最後のバックアップ・保存・読込からの経過秒(次の自動バックアップまでの間隔を数える)
    since_backup: f32,
    /// 裏スレッドで書いている最中のバックアップ
    backup_job: Option<std::thread::JoinHandle<Result<PathBuf, String>>>,
    /// 復元の確認モーダルに出しているバックアップ
    backup_found: Option<BackupInfo>,
    /// 最後にウィンドウへ送ったタイトル
    window_title: String,
    /// 混色皿で塗って、GPU の筆の中身が本体のキャンバスの命令の外で変わった。次に本体へ筆を
    /// 下ろすとき、筆の中身を読み戻して書き直す(制作過程の記録に、そのときの筆の中身を残す)
    brush_external: bool,
    /// 制作過程の記録の起点の作品ファイル(記録が白紙から始まっていれば None)
    journal_base: Option<PathBuf>,
    /// 制作過程の動画の長さ(秒)。書き出しのモーダルで選ぶ
    timelapse_secs: u32,
    /// かさねおと(音を鳴らす別のツール)へ送る合図
    cues: cues::CueOut,
    #[cfg(target_arch = "wasm32")]
    web_files: web_files::WebFiles,
}

/// テスト用: [`PaintApp::debug_journal`] の返す、キャンバスの状態と制作過程の記録
#[doc(hidden)]
pub struct JournalDebug {
    /// いまのキャンバスの全テクスチャ
    pub textures: gpu::WorkTextures,
    /// ここまでの制作過程の記録
    pub journal: Vec<u8>,
    /// 記録の起点の作品ファイル(白紙から始まっていれば None)
    pub base: Option<Vec<u8>>,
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
pub(crate) enum Surface {
    Canvas,
    MixPad,
}

/// テクセル単位。紙の斑・粒状感で1テクセルの比が揺れるのをならす
const EYEDROPPER_RADIUS: u32 = 3;
/// 1テクセルあたりの顔料の合計。被覆率 1−exp(−総濃度) で 0.5% 程度
const EYEDROPPER_MIN_PIGMENT: f32 = 0.005;
/// これ未満の割合の色は落とす
const EYEDROPPER_MIN_SHARE: f32 = 0.02;

/// egui は1フレームの中で UI を組み直すことがある。入力と時間は1回目だけで受け取る
/// (組み直しの回にはイベントが届かず、捨てられた回の描画も実行されない)
fn takes_input(ctx: &egui::Context) -> bool {
    ctx.current_pass_index() == 0
}

fn surface_canvas(
    resources: &egui_wgpu::CallbackResources,
    surface: Surface,
) -> Option<&GpuCanvas> {
    match surface {
        Surface::Canvas => resources.get::<GpuCanvas>(),
        Surface::MixPad => resources.get::<MixCanvas>().map(|m| &m.0),
    }
}

fn restore_mixpad(mix: &mut GpuCanvas) {
    match mixpad_store::load() {
        Ok(Some(state)) if state.size == MIX_CANVAS_SIZE => {
            if let Err(e) = mix.import_wet(&state.wet) {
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
pub(crate) fn mixpad_texel(pos: egui::Pos2, rect: egui::Rect) -> egui::Vec2 {
    (pos - rect.min) / rect.width().max(1.0) * MIX_CANVAS_SIZE as f32
}

impl PaintApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::with_capture(cc, None)
    }

    #[expect(clippy::too_many_lines)]
    pub fn with_capture(cc: &eframe::CreationContext<'_>, capture_dir: Option<PathBuf>) -> Self {
        install_japanese_font(&cc.egui_ctx);
        install_colors(&cc.egui_ctx);

        let render_state = cc
            .wgpu_render_state
            .clone()
            .expect("wgpu レンダラーが必要です(NativeOptions.renderer を確認)");

        let dir = store::assets::shader_dir();
        let mut canvas = GpuCanvas::new(
            render_state.device.clone(),
            render_state.queue.clone(),
            render_state.target_format,
            dir.clone(),
            DEFAULT_CANVAS,
        );
        let shader_error = canvas.rebuild_pipelines().err();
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
        let cue_send = cc
            .storage
            .and_then(|s| s.get_string("cue_send"))
            .is_some_and(|v| v == "true");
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
        canvas.set_palette(&palette);
        canvas.set_brush(brush_refill);
        // 制作過程の記録は起動した白紙から始める。前回までの起動が残した未保存の起点は消す
        if JOURNALING {
            store::journals::clean_sessions();
            canvas.start_journal(&palette, brush_refill, false);
        }
        // 混色皿は本体と同じ筆のバッファを使う
        let mut mix = GpuCanvas::with_brush(
            render_state.device.clone(),
            render_state.queue.clone(),
            render_state.target_format,
            dir.clone(),
            MIX_CANVAS,
            Some(canvas.brush_buffer()),
            false,
        );
        mix.share_pipelines(&canvas);
        mix.set_palette(&palette);
        // 保存先を持たない起動(e2e の egui_kittest)では読まず、書きもしない。Web 版は GPU の
        // 読み戻しを同期で待てない(待つとタブが固まる)ので保存しない
        let mixpad_persist = cc.storage.is_some() && cfg!(not(target_arch = "wasm32"));
        if mixpad_persist {
            restore_mixpad(&mut mix);
        }
        {
            let resources = &mut render_state.renderer.write().callback_resources;
            resources.insert(canvas);
            resources.insert(MixCanvas(mix));
        }

        let mut app = Self {
            render_state,
            params: SimParams::default(),
            tools: ToolState::default(),
            usage: None,
            eyedropper_hold: false,
            stroke: StrokeState::default(),
            line_smoother: None,
            brush_load: brush_refill,
            brush_frame: BrushFrame::default(),
            replay_saved_brush: None,
            brush_clock: BrushClock::default(),
            brush_refill,
            auto_refill,
            swatch_held: None,
            swatch_key: None,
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
            fast_forward_button: false,
            preset_ui: PresetUi {
                store: NamedStore::new(store::presets::list()),
                pending: None,
                previous: None,
            },
            work_ui: WorkUi {
                store: NamedStore::new(store::works::list()),
                pending: None,
            },
            replay_ui: ReplayUi {
                pending_replay: None,
                pending_name: None,
                store: NamedStore::new(store::strokes::list()),
                recorder: None,
                pending_recording: None,
                player: None,
                saved_channel: None,
                video: None,
            },
            status_msg: None,
            file_modal: None,
            history: History::default(),
            line_select: None,
            palette,
            palette_ui: PaletteUi {
                store: {
                    let mut store = NamedStore::new(store::palettes::list());
                    store.name = palette_name;
                    store
                },
                eyedropper: None,
                pigment_cache: store::pigments::load_all(),
                palette_cache: store::palettes::load_all(),
                color_modal: false,
                previous: None,
                before_edit: None,
                loaded: String::new(),
                overwrite: None,
                reopen_color_modal: false,
            },
            view: canvas::View::new(&DEFAULT_CANVAS),
            canvas: DEFAULT_CANVAS,
            pending_canvas: DEFAULT_CANVAS,
            shader_dir: dir,
            screenshot_pending: false,
            shot_watcher: ScreenshotWatcher::new(&screenshots_dir()),
            capture: None,
            dev_mode,
            panels_hidden: false,
            mixpad: MixPad::default(),
            mixpad_persist,
            frame_ticks: 0,
            frame_sim_steps: 0,
            main_frame: None,
            mixpad_frame: None,
            has_painted: false,
            current_work: None,
            unsaved: false,
            backup_stale: false,
            auto_backup: mixpad_persist,
            since_backup: 0.0,
            backup_job: None,
            backup_found: None,
            window_title: String::new(),
            brush_external: false,
            journal_base: None,
            timelapse_secs: 60,
            cues: cues::CueOut::new(DEFAULT_CANVAS, cue_send),
            #[cfg(target_arch = "wasm32")]
            web_files: web_files::WebFiles::default(),
        };
        // 保存していない描き足しを含むバックアップが残っていれば、起動時に知らせる
        if app.auto_backup
            && let Some(info) = backup::latest().filter(BackupInfo::newer_than_saved)
        {
            app.status_msg = Some(format!(
                "保存していない作品のバックアップがあります:「{}」({})。ファイル → バックアップから復元…",
                info.name,
                info.time_label()
            ));
        }
        if let Some(dir) = capture_dir {
            app.status_msg = Some(format!("解析用に記録中: {}", dir.display()));
            app.capture = Some(Capture::new(dir, &app.params));
        }
        app
    }

    /// 現在の絵・履歴・ビューは破棄する。テクスチャ・タイルバッファ・bind group が全て寸法依存のため、
    /// GpuCanvas を丸ごと生成し直して callback_resources を差し替える
    fn recreate_canvas(&mut self, spec: CanvasSpec) {
        self.stop_replay();
        // 筆の中身は旧キャンバスの GPU にあるので、確定させてから新キャンバスへ書き直す。
        // 筆のバッファは混色皿と共有しているので、新キャンバスも同じバッファを使う
        self.sync_brush();
        {
            let resources = &mut self.render_state.renderer.write().callback_resources;
            let old = resources.get::<GpuCanvas>();
            let mut canvas = GpuCanvas::with_brush(
                self.render_state.device.clone(),
                self.render_state.queue.clone(),
                self.render_state.target_format,
                self.shader_dir.clone(),
                spec,
                old.map(GpuCanvas::brush_buffer),
                true,
            );
            // シェーダーのコンパイルは画面を数秒止めうるので、旧キャンバスのものを引き継ぐ
            // (shader_error もそのまま。コンパイルし直すのは起動時とホットリロードだけ)
            if let Some(old) = old {
                canvas.share_pipelines(old);
            }
            // 新キャンバスは既定パレットで生成される
            canvas.set_palette(&self.palette);
            canvas.set_brush(self.brush_load);
            resources.insert(canvas);
        }
        self.canvas = spec;
        self.has_painted = false;
        self.cues.set_canvas(spec);
        self.pending_canvas = spec;
        self.history.clear();
        self.drop_line_select();
        self.stroke.end();
        self.painting = false;
        self.view = canvas::View::new(&spec);
        if self.tools.drawing_locked() {
            self.select_layer(ActiveLayer::Wet);
        }
        self.forget_work();
    }

    fn view_uniform(&self) -> ViewUniform {
        ViewUniform::from(&self.view)
    }

    fn screen_to_texel(&self, pos: egui::Pos2, rect: egui::Rect) -> egui::Vec2 {
        let t = self.view.screen_to_texel(geom_vec(screen_uv(pos, rect)));
        egui::vec2(t.x, t.y)
    }

    /// screen_to_texel の逆
    fn texel_to_screen(&self, texel: egui::Pos2, rect: egui::Rect) -> egui::Pos2 {
        let uv = self.view.texel_to_screen(geom::vec2(texel.x, texel.y));
        rect.min + egui::vec2(uv.x, uv.y) * rect.size()
    }

    fn select_layer(&mut self, layer: ActiveLayer) {
        // 待機の表示とスポイトのボタンは水彩レイヤーにしか出ないので、離れたら待機を解く
        if layer != ActiveLayer::Wet {
            self.stop_replay();
            self.palette_ui.eyedropper = None;
        }
        self.edit_tools(|t| t.select_layer(layer));
    }

    /// ツールを変えたら、splat の分岐に要る値を同じフレームのうちに params へ写す
    fn edit_tools(&mut self, edit: impl FnOnce(&mut ToolState)) {
        edit(&mut self.tools);
        self.sync_tool_params();
    }

    /// 再生中は Player がストロークの記録値で上書きする
    fn sync_tool_params(&mut self) {
        self.tools.write_params(&mut self.params);
    }

    fn drawing_locked(&self) -> bool {
        self.tools.drawing_locked()
    }

    /// 色は live パレット枠だけ更新され、乾燥済みは変わらない。混色皿はパレットを替えると色も替わる
    fn apply_palette(&mut self) {
        let mut renderer = self.render_state.renderer.write();
        let resources = &mut renderer.callback_resources;
        if let Some(canvas) = resources.get_mut::<GpuCanvas>() {
            canvas.set_palette(&self.palette);
        }
        if let Some(MixCanvas(mix)) = resources.get_mut::<MixCanvas>() {
            mix.set_palette(&self.palette);
        }
    }

    fn rebuild_shaders(&mut self) {
        let mut renderer = self.render_state.renderer.write();
        let resources = &mut renderer.callback_resources;
        if let Some(canvas) = resources.get_mut::<GpuCanvas>() {
            self.shader_error = canvas.rebuild_pipelines().err();
        }
        let Some(MixCanvas(mut mix)) = resources.remove::<MixCanvas>() else {
            return;
        };
        if let Some(canvas) = resources.get::<GpuCanvas>() {
            mix.share_pipelines(canvas);
        }
        resources.insert(MixCanvas(mix));
    }

    fn save_mixpad(&self) {
        let wet = {
            let renderer = self.render_state.renderer.read();
            match renderer.callback_resources.get::<MixCanvas>() {
                Some(MixCanvas(mix)) => mix.export_wet(),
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
            mix.clear();
        }
    }

    fn clear_canvas(&mut self) {
        self.stop_replay();
        {
            let mut renderer = self.render_state.renderer.write();
            if let Some(canvas) = renderer.callback_resources.get_mut::<GpuCanvas>() {
                canvas.clear();
            }
        }
        self.has_painted = false;
        // 退避テクスチャは次の水彩ストロークで上書きされるので消さなくてよい
        self.history.clear();
        self.drop_line_select();
        self.forget_work();
    }

    /// 乾いた層はクリアせず [`Self::delete_dried_layer`] で層ごと消す
    fn clear_active_layer(&mut self) {
        if self.painting {
            return;
        }
        self.commit_line_select();
        let (target, name) = match self.tools.active() {
            ActiveLayer::Pencil => (LineLayer::Pencil, "下書き(鉛筆)"),
            ActiveLayer::Pen => (LineLayer::Pen, "清書(ペン)"),
            ActiveLayer::Highlight => (LineLayer::Highlight, "ハイライト(白)"),
            ActiveLayer::Wet => {
                if !self.history.wet_filled() {
                    return;
                }
                self.backup_wet_layer();
                if self.run_canvas_action(|c| {
                    c.clear_wet();
                    Ok(())
                }) {
                    log::info!("水彩(乾く前)をクリア");
                    self.cues.ink().clear_wet();
                    self.history.wet_layer_cleared();
                    self.status_msg = Some("水彩(乾く前)をクリアしました".to_owned());
                }
                return;
            }
            ActiveLayer::Dried(_) => return,
        };
        if self.run_canvas_action(move |c| {
            c.clear_line(target);
            Ok(())
        }) {
            log::info!("{name}をクリア");
            self.history.line_cleared(target);
            self.status_msg = Some(format!("{name}をクリアしました"));
        }
    }

    /// 元に戻せない。水彩の 1 段 undo には触れない
    fn delete_dried_layer(&mut self, index: usize) {
        let mut kept = Vec::new();
        if self.run_canvas_action(|c| {
            let layers = c.layers().layers();
            kept = layers.iter().map(|l| l.slot as usize).collect();
            c.delete_dried_layer(index)
        }) {
            kept.remove(index);
            self.cues.ink().keep(&kept);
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
            self.usage_undone(Undone::Selection);
            return;
        }
        match self.history.next_undo() {
            Some(UndoKind::Wet) => {
                self.wet_undo();
                self.usage_undone(Undone::Wet);
            }
            Some(UndoKind::Line) => {
                self.line_undo();
                self.usage_undone(Undone::Line);
            }
            None => self.usage_refused(Refusal::NothingToUndo),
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
        self.run_canvas_action(|c| {
            c.restore_wet();
            Ok(())
        });
        self.history.wet_undone();
    }

    /// CPU で中身を変える前・記録に残す前に呼ぶ
    fn sync_brush(&mut self) {
        let mut synced = None;
        self.with_canvas(|c| {
            synced = Some(c.sync_brush()?);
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
        self.with_canvas(|c| {
            c.set_brush(load);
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
        self.with_canvas(|c| {
            c.backup_wet();
            Ok(())
        });
    }

    /// 末尾の操作を Redo へ移し、その target テクスチャを履歴の起点の絵(無ければゼロ)へ戻して、
    /// 残りの操作を保存済みパラメータで引き直す(他の線種は無傷)
    fn line_undo(&mut self) -> bool {
        let Some(target) = self.history.undo_line() else {
            return false;
        };
        let base = self.history.redraw_base(target);
        let ops: Vec<(LineOp, SimParams, Vec<Splat>)> = self
            .history
            .live_strokes(target)
            .map(|s| (s.op, s.params, stroke_splats(s)))
            .collect();
        self.run_canvas_action(move |c| {
            match &base {
                Some(lines) => c.write_line(target, lines)?,
                None => c.clear_line(target),
            }
            for (op, params, splats) in &ops {
                match op {
                    LineOp::Stroke => c.rasterize_line(target, params, splats)?,
                    LineOp::Transform(transform) => c.transform_line(target, transform)?,
                    // live_strokes は最後のクリアより後だけを返す
                    LineOp::Clear => {}
                }
            }
            Ok(())
        });
        true
    }

    fn line_redo(&mut self) -> bool {
        let Some(stroke) = self.history.redo_line().cloned() else {
            return false;
        };
        let target = stroke.target;
        match stroke.op {
            LineOp::Clear => {
                self.run_canvas_action(move |c| {
                    c.clear_line(target);
                    Ok(())
                });
            }
            LineOp::Transform(transform) => {
                self.run_canvas_action(move |c| c.transform_line(target, &transform));
            }
            LineOp::Stroke => {
                let params = stroke.params;
                let splats = stroke_splats(&stroke);
                self.run_canvas_action(move |c| c.rasterize_line(target, &params, &splats));
            }
        }
        true
    }

    fn handle_undo_shortcuts(&mut self, ctx: &egui::Context) {
        if !keys_free(self, ctx) {
            return;
        }
        let (undo, redo) = ctx.input(|i| {
            (
                keys::pressed(i, Action::Undo),
                keys::pressed(i, Action::Redo),
            )
        });
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
    }

    /// 他のモーダルを開いている間は奪わない
    fn handle_help_shortcut(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input()
            || self.palette_ui.color_modal
            || !ctx.input(|i| keys::pressed(i, Action::ToggleHelp))
        {
            return;
        }
        match self.file_modal {
            None => self.file_modal = Some(FileModal::Shortcuts),
            Some(FileModal::Shortcuts) => self.file_modal = None,
            Some(_) => {}
        }
    }

    /// 隠したまま描くと、見えない線が残ることになる
    pub(crate) fn show_line_layer(&mut self, target: LineLayer) {
        match target {
            LineLayer::Pencil => self.params.show_pencil = 1,
            LineLayer::Pen => self.params.show_pen = 1,
            LineLayer::Highlight => self.params.show_highlight = 1,
        }
    }

    pub(crate) fn modal_open(&self) -> bool {
        self.file_modal.is_some() || self.palette_ui.color_modal
    }

    fn handle_panel_shortcuts(&mut self, ctx: &egui::Context) {
        if !keys_free(self, ctx) || self.painting {
            return;
        }
        let once = |action| ctx.input(|i| keys::pressed_once(i, action));
        if once(Action::Cancel) {
            self.palette_ui.eyedropper = None;
        }
        if once(Action::Dry) {
            self.bake_dry();
        }
        if once(Action::ResetView) {
            self.view.reset();
        }
        if once(Action::TogglePanels) {
            self.set_panels_hidden(!self.panels_hidden);
        }
    }

    /// 隠している間、右パネルの混色皿は描かれないので皿のストロークを終える
    pub(crate) fn set_panels_hidden(&mut self, hidden: bool) {
        self.panels_hidden = hidden;
        if hidden {
            self.end_mixpad_stroke();
            self.swatch_held = None;
            self.fast_forward_button = false;
            // 待機の表示も一緒に隠れる
            self.palette_ui.eyedropper = None;
            // 隠している間は新しい知らせだけをキャンバスに重ねて出す
            self.status_msg = None;
        }
    }

    /// ペンタブレットのキー割当を想定した spring-loaded ショートカット。押している間だけ切り替え、
    /// 離すと元へ戻す(I = 筆へのスポイト、水彩レイヤーだけ / E = いまのレイヤーの消しゴム)。
    /// `ui()` 冒頭(パネル描画前)で呼ぶので、設定した self.tool / 待機フラグは同フレームで反映される
    fn handle_tool_shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let (i_down, e_down) = ctx.input(|i| {
            (
                !typing && keys::held(i, Action::HoldEyedropper),
                !typing && keys::held(i, Action::HoldErase),
            )
        });

        // 待機中にキャンバスをクリックすると canvas.rs が拾って一旦待機を落とすが、
        // 押しっぱなしなら次フレームでここが再び立てるので連続で拾える
        if i_down && self.tools.active() == ActiveLayer::Wet {
            self.palette_ui.eyedropper = Some(Eyedropper::Brush);
            self.eyedropper_hold = true;
        } else if self.eyedropper_hold {
            self.palette_ui.eyedropper = None;
            self.eyedropper_hold = false;
        }

        self.edit_tools(|t| t.hold_erase(e_down));
    }

    /// 絵を変える操作を GpuCanvas 上で実行し、絵が変わった印を付ける。失敗はステータス表示に流す。成功したら true
    fn run_canvas_action(
        &mut self,
        action: impl FnOnce(&mut GpuCanvas) -> Result<(), String>,
    ) -> bool {
        let ok = self.with_canvas(action);
        if ok {
            self.mark_changed();
        }
        ok
    }

    /// 絵を変えない操作(筆の中身の読み書き・退避)用。失敗はステータス表示に流す
    fn with_canvas(&mut self, action: impl FnOnce(&mut GpuCanvas) -> Result<(), String>) -> bool {
        let result = {
            let mut renderer = self.render_state.renderer.write();
            match renderer.callback_resources.get_mut::<GpuCanvas>() {
                Some(canvas) => action(canvas),
                None => Err("キャンバスが初期化されていません".to_owned()),
            }
        };
        match result {
            Ok(()) => true,
            Err(e) => {
                self.usage_refused(Refusal::Failed);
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
        self.cues.release();
        // 線画レイヤー選択中だと line_target が立ち、splat が線画へ流れる
        if self.tools.active() != ActiveLayer::Wet {
            self.select_layer(ActiveLayer::Wet);
        }
        // 同じ4色の再生(試し再生など)で、残してある前の4色を潰さない
        if self.palette != palette {
            self.keep_previous_palette();
            self.palette = palette;
            self.palette_ui.store.name.clear();
            self.palette_ui.loaded.clear();
        }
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
    }

    /// Player::advance が params.brush_channel を記録値で上書きするため、戻さないと
    /// 再生後に選択顔料が最後のストロークの色へ飛ぶ(params.tool は毎フレーム
    /// self.tool から再同期されるので復元不要)
    ///
    /// 絵や描画先を替えるときも呼ぶ。続けると、記録の続きが新しい絵や線画へ描かれる
    fn stop_replay(&mut self) {
        if self.replay_ui.player.take().is_none() {
            return;
        }
        self.cues.release();
        if let Some(load) = self.replay_saved_brush.take() {
            self.set_brush(load);
        }
        if let Some(channel) = self.replay_ui.saved_channel.take() {
            self.params.brush_channel = channel;
        }
    }

    /// マウスとペンの共通経路。座標はウィンドウ論理ピクセル → キャンバステクセルに変換。
    /// 線画の点 → splat の変換は `lineart::stroke_splats`(Undo の引き直し)と揃える
    #[expect(clippy::too_many_lines)]
    fn apply_pointer_events(
        &mut self,
        events: &[PointerEvent],
        rect: egui::Rect,
        splats: &mut Vec<Splat>,
    ) {
        // 記録は params.tool = WetTool の gpu_id を前提に再生するため、流体ストロークだけを対象にする
        let recordable = self.tools.tool().wet().is_some();
        let line_target = self.line_target();
        for ev in events {
            match ev.phase {
                PointerPhase::Down => {
                    if !rect.contains(ev.pos) {
                        continue;
                    }
                    self.painting = true;
                    self.has_painted = true;
                    self.dismiss_status_overlay();
                    self.mark_changed();
                    // 混色皿で変わった筆の中身を、本体の命令として書き直す(自動補充はこの後で書く)
                    if std::mem::take(&mut self.brush_external) && JOURNALING && !self.auto_refill {
                        self.sync_brush();
                        self.set_brush(self.brush_load);
                    }
                    self.stroke.begin();
                    if self.auto_refill {
                        self.set_brush(self.brush_refill);
                    }
                    let px = self.screen_to_texel(ev.pos, rect);
                    self.cues.tone(&self.brush_load, &self.palette);
                    self.cues
                        .press(self.tools.tool(), [px.x, px.y], ev.pressure);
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
                        let name = format!("{:?}", self.tools.tool());
                        if let Some(c) = &mut self.capture {
                            c.stroke_begin(&name, channel, Some(&load));
                        }
                    }
                    self.line_smoother = line_target.and_then(|t| line_smoother(t, &self.params));
                    if let Some(target) = line_target {
                        self.show_line_layer(target);
                        self.history.line_stroke_started(target, self.params);
                        if target == LineLayer::Pen {
                            self.run_canvas_action(|c| {
                                c.snapshot_pen_base();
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
                        self.cues.release();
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
                            self.history.line_stroke_finished();
                        } else {
                            self.history.wet_stroke_finished();
                        }
                    }
                    continue;
                }
            }
            if !self.painting {
                continue;
            }
            let px = self.screen_to_texel(ev.pos, rect);
            self.cues.moved([px.x, px.y], ev.pressure);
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
            if self.tools.tool() == Tool::Wet(WetTool::Paint) {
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
                self.history.push_line_point([px.x, px.y], ev.pressure);
            }
        }
    }

    /// 塗る筆を置いたまま動かさないフレームでも splat を1つ積む(`Splat.feed` = 1。初速なし)。
    /// 筆と紙の受け渡しは動いているときと同じ式なので、紙と釣り合うまで色水が出続ける
    pub(crate) fn hold_still(&mut self, splats: &mut Vec<Splat>) {
        if !self.painting || self.tools.tool() != Tool::Wet(WetTool::Paint) || !splats.is_empty() {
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
        match self.tools.tool() {
            Tool::Raster { kind, eraser } => self.params.line_radius(kind.line_mode(), eraser),
            Tool::Wet(_) | Tool::Select { .. } => self.params.brush_radius,
        }
    }

    /// 上限は各スライダーと揃える。書き込み先は active_base_radius と同じ対応で選ぶ
    fn adjust_active_radius(&mut self, delta: f32) {
        let (r, max) = match self.tools.tool() {
            Tool::Raster { kind, eraser } => (
                self.params.line_radius_mut(kind.line_mode(), eraser),
                params::LINE_RADIUS_MAX,
            ),
            Tool::Wet(_) | Tool::Select { .. } => {
                (&mut self.params.brush_radius, params::BRUSH_RADIUS_MAX)
            }
        };
        *r = (*r + delta).clamp(1.0, max);
    }

    /// Some なら splat を linesplat.wgsl へ流す
    fn line_target(&self) -> Option<LineLayer> {
        self.tools.line_target()
    }

    /// `switch` は筆へ取るときだけ効く(Shift+クリック = 持ち替え、スウォッチと同じ割り当て)
    fn pick(
        &mut self,
        target: Eyedropper,
        surface: Surface,
        pos: egui::Pos2,
        rect: egui::Rect,
        switch: bool,
    ) {
        match target {
            Eyedropper::Brush => self.pick_to_brush(surface, pos, rect, switch),
            Eyedropper::Slot => {
                self.pick_to_slot(surface, pos, rect);
                // 「色をつくる」モーダルから来たので、拾った色を見られるよう開き直す
                self.palette_ui.color_modal = true;
            }
        }
    }

    /// カーソル下の湿レイヤーの顔料比で合計1回分を筆に足す(`switch` なら筆の顔料を捨ててから取る)。
    /// 水は紙の濡れ具合まで増やす(減らさない)。乾いた層は乾かした時点のパレットで記録されていて
    /// 今の4スロットへ写せないので拾わない
    fn pick_to_brush(&mut self, surface: Surface, pos: egui::Pos2, rect: egui::Rect, switch: bool) {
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
                Some(canvas) => canvas.read_wet_sample(t.x as u32, t.y as u32, EYEDROPPER_RADIUS),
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
            self.usage_refused(Refusal::NothingToPick);
            self.status_msg = Some("スポイト: 濡れた絵の具がありません".to_owned());
            return;
        }
        // 筆の色見本に余計な色が出ないように
        for a in &mut amounts {
            if *a < total * EYEDROPPER_MIN_SHARE {
                *a = 0.0;
            }
        }
        self.edit_brush(|b| {
            if switch {
                b.clear_pigment();
            }
            b.take_mix(amounts, ::brush::load::TAKE_DOSE);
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
        let verb = if switch { "持ち替え" } else { "足す" };
        self.status_msg = Some(format!("スポイト: 筆に{verb} ← {}", parts.join(" / ")));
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
                Some(canvas) => canvas.snapshot(&view),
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
        self.keep_palette_before_edit();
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

    /// ビュー変換なし・レンダ格子の解像度で書く
    fn save_snapshot(&mut self) {
        let result = self.write_snapshot(self.snapshot_name());
        self.status_msg = Some(result.unwrap_or_else(|e| e));
    }

    /// プリセット名は「どの設定の絵か」を残すため
    fn snapshot_name(&self) -> String {
        let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let preset = self.preset_ui.store.name.trim();
        if preset.is_empty() {
            format!("{stamp}.png")
        } else {
            format!("{stamp}_{preset}.png")
        }
    }

    fn begin_export_image(&self) -> Result<gpu::Readback<Vec<u8>>, String> {
        let renderer = self.render_state.renderer.read();
        let canvas = renderer
            .callback_resources
            .get::<GpuCanvas>()
            .ok_or("キャンバスが初期化されていません")?;
        canvas.begin_export_image(&gpu::ViewUniform::default())
    }

    /// 戻り値はステータスに出す文
    #[cfg(not(target_arch = "wasm32"))]
    fn write_snapshot(&mut self, file_name: String) -> Result<String, String> {
        let data = self.begin_export_image()?.wait()?;
        let dir = store::assets::base_dir().join("snapshots");
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
        let path = dir.join(file_name);
        store::export::save_png(
            &path,
            self.canvas.render_width,
            self.canvas.render_height,
            &data,
            canvas::print_pixels_per_meter(&self.canvas),
        )
        .map_err(|e| format!("PNG の書き出しに失敗: {e}"))?;
        Ok(format!("保存: {}", path.display()))
    }

    #[cfg(target_arch = "wasm32")]
    fn write_snapshot(&mut self, file_name: String) -> Result<String, String> {
        if self.web_files.exporting_image() {
            return Err("前の書き出しがまだ終わっていません".to_owned());
        }
        let image = self.begin_export_image()?;
        let status = format!("書き出し中: {file_name}");
        self.web_files.start_image(file_name, self.canvas, image);
        Ok(status)
    }

    /// 閉じる要求が来たら一度止めて書き出し、UI スクショが届いてから(待ちきれなければそのまま)閉じる
    fn capture_frame(&mut self, ctx: &egui::Context) {
        let Some(c) = &mut self.capture else {
            return;
        };
        c.observe(
            &format!("{:?}", self.tools.tool()),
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
                match usage_log::arrived_screenshot(ctx, false) {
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

    fn recorders(&mut self) -> impl Iterator<Item = &mut ::replay::Recorder> {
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
        canvas.snapshot(&gpu::ViewUniform::default())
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
        let Some(image) = usage_log::arrived_screenshot(ctx, false) else {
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

    /// 戻り値はステータスに出す文
    #[cfg(not(target_arch = "wasm32"))]
    fn save_work(&mut self, name: &str) -> Result<String, String> {
        let work = self.export_work()?;
        let journal = self.journal_bytes();
        // 記録の起点は、作品ファイルを上書きする前に取っておく(起点が上書き前の作品そのもののことがある)
        let base_kept = match self.journal_base.clone() {
            // keep_base が未保存の起点を作品の名前の起点へ置き換える(前の起点はそこで片付く)
            Some(base) => store::journals::keep_base(name, &base)
                .map(|kept| self.journal_base = Some(kept))
                .map_err(|e| log::warn!("制作過程の記録の起点を残せません: {e}"))
                .is_ok(),
            None => true,
        };
        let path = store::works::save(name, &work)?;
        if let Some(journal) = journal.filter(|_| base_kept)
            && let Err(e) = store::journals::save(name, &journal)
        {
            log::warn!("制作過程の記録を保存できません: {e}");
        }
        self.current_work = Some(name.to_owned());
        self.mark_saved();
        Ok(format!("保存: {}", path.display()))
    }

    /// ここまでの制作過程の記録(ファイルへ書く形)。記録していなければ None
    fn journal_bytes(&self) -> Option<Vec<u8>> {
        let renderer = self.render_state.renderer.read();
        renderer
            .callback_resources
            .get::<GpuCanvas>()
            .and_then(GpuCanvas::journal_bytes)
    }

    /// 記録したシミュレーションのステップ数の合計(1 ステップ = 1/60 秒)。記録していなければ None
    pub(crate) fn journal_steps(&self) -> Option<u64> {
        let renderer = self.render_state.renderer.read();
        renderer
            .callback_resources
            .get::<GpuCanvas>()
            .and_then(GpuCanvas::journal_steps)
    }

    /// いまのキャンバスの状態を起点に、制作過程の記録を始める。`base` は起点の作品ファイル
    /// (白紙から始めるなら None)
    fn begin_journal(&mut self, base: Option<PathBuf>) {
        if !JOURNALING {
            return;
        }
        self.sync_brush();
        let (palette, brush, has_base) = (self.palette.clone(), self.brush_load, base.is_some());
        self.with_canvas(|c| {
            c.start_journal(&palette, brush, has_base);
            Ok(())
        });
        self.set_journal_base(base);
        self.brush_external = false;
    }

    /// 記録の起点を差し替える。前の起点が未保存のものなら消す
    fn set_journal_base(&mut self, base: Option<PathBuf>) {
        if let Some(old) = self
            .journal_base
            .take()
            .filter(|old| Some(old) != base.as_ref())
        {
            store::journals::release_base(&old);
        }
        self.journal_base = base;
    }

    /// 開いた作品ファイル `work_file` の状態を起点に記録を始める。起点を取っておけなければ記録しない
    fn begin_journal_from(&mut self, work_file: &std::path::Path) {
        match store::journals::keep_session_base(work_file) {
            Ok(base) => self.begin_journal(Some(base)),
            Err(e) => {
                log::warn!("制作過程の記録の起点を残せないので、記録しません: {e}");
                self.stop_journal();
            }
        }
    }

    fn stop_journal(&mut self) {
        self.with_canvas(|c| {
            c.set_journal(None);
            Ok(())
        });
        self.set_journal_base(None);
    }

    /// 作品 `name` を開いた直後: 一緒に保存した記録があればその続きへ追記し、無ければ
    /// 開いた作品を起点に新しく記録を始める
    fn resume_journal(&mut self, name: &str) {
        if !JOURNALING {
            return;
        }
        let canvas = self.canvas;
        let loaded = store::journals::load(name).and_then(|(bytes, base)| {
            let (header, _) = journal::read(&bytes).ok()?;
            (header.canvas == canvas).then_some(())?;
            Journal::resume(bytes).ok().map(|j| (j, base))
        });
        match loaded {
            Some((journal, base)) => {
                self.with_canvas(|c| {
                    c.set_journal(Some(journal));
                    Ok(())
                });
                self.set_journal_base(base);
                self.brush_external = false;
                // 記録の続きは、いまのパレットと筆の中身から(保存したときとは違いうる)
                self.apply_palette();
                self.sync_brush();
                self.set_brush(self.brush_load);
            }
            None => {
                let file = store::works::works_dir().join(format!("{name}.{}", work::EXT));
                self.begin_journal_from(&file);
            }
        }
    }

    /// 制作過程の動画の書き出しを始める。記録を別のキャンバスへ流し直すので、いまの絵は変えない
    pub(crate) fn start_timelapse_export(&mut self) {
        let Some(journal) = self.journal_bytes() else {
            self.status_msg = Some("制作過程の記録がありません".to_owned());
            return;
        };
        let name = self
            .current_work
            .clone()
            .unwrap_or_else(|| backup::UNTITLED.to_owned());
        let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let path = video::videos_dir().join(format!("{stamp}_{name}_制作過程.mp4"));
        self.replay_ui.video = Some(video::VideoJob::spawn_journal(
            self.render_state.device.clone(),
            self.render_state.queue.clone(),
            self.render_state.target_format,
            format!("制作過程「{name}」"),
            journal,
            self.journal_base.clone(),
            self.timelapse_secs,
            path,
        ));
    }

    /// テスト用: いまのキャンバスの全テクスチャと、制作過程の記録(とその起点の作品ファイル)
    #[doc(hidden)]
    pub fn debug_journal(&self) -> Result<JournalDebug, String> {
        let textures = self.export_work()?.textures;
        let journal = self.journal_bytes().ok_or("記録していません")?;
        let base = match &self.journal_base {
            Some(p) => Some(std::fs::read(p).map_err(|e| e.to_string())?),
            None => None,
        };
        Ok(JournalDebug {
            textures,
            journal,
            base,
        })
    }

    /// テスト用: 本体のキャンバスと混色皿の表示のパイプライン
    #[doc(hidden)]
    pub fn debug_display_pipelines(&self) -> [Option<egui_wgpu::wgpu::RenderPipeline>; 2] {
        let renderer = self.render_state.renderer.read();
        [Surface::Canvas, Surface::MixPad].map(|surface| {
            surface_canvas(&renderer.callback_resources, surface)
                .and_then(GpuCanvas::debug_display_pipeline)
        })
    }

    /// 絵が変わった(保存・バックアップの対象ができた)
    pub(crate) fn mark_changed(&mut self) {
        self.unsaved = true;
        self.backup_stale = true;
    }

    /// いまの絵がファイルにある状態になった(保存・読込の直後)。次の自動バックアップはここから数える
    fn mark_saved(&mut self) {
        self.unsaved = false;
        self.backup_stale = false;
        self.since_backup = 0.0;
    }

    /// 開いている作品との結び付きを外す(キャンバスを作り直した・全部消した)
    fn forget_work(&mut self) {
        self.current_work = None;
        self.mark_saved();
        self.begin_journal(None);
    }

    /// 上書き保存(Ctrl+S・メニュー): 開いている作品があれば確認なしで上書きし、
    /// まだ名前がなければ作品モーダルを開いて名前を付けてもらう
    pub(crate) fn save_current(&mut self) {
        match self.current_work.clone() {
            Some(name) => {
                self.save_work_with_status(&name);
            }
            None => self.open_work_modal(),
        }
    }

    /// モーダルを開いている間・ストローク中は受け付けない
    fn handle_save_shortcut(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| keys::pressed(i, Action::Save)) {
            return;
        }
        if self.modal_open() || self.painting {
            return;
        }
        self.save_current();
    }

    /// 自動バックアップ(毎フレーム呼ぶ): 書き終えたバックアップの結果を拾い、前回から
    /// [`backup::INTERVAL`] 経っていて描き足しがあれば、手を止めている間に次を取る
    fn poll_backup(&mut self, ctx: &egui::Context) {
        if self.backup_job.as_ref().is_some_and(|j| j.is_finished()) {
            self.finish_backup();
        }
        self.since_backup += ctx.input(|i| i.unstable_dt);
        if !self.auto_backup
            || !self.backup_stale
            || self.backup_job.is_some()
            || self.since_backup < backup::INTERVAL.as_secs_f32()
        {
            return;
        }
        // GPU からの読み戻しで一瞬止まるので、描いている・何かを押している・再生している間は待つ
        let busy = self.painting
            || self.mixpad.painting
            || self.replay_ui.player.is_some()
            || ctx.input(|i| i.pointer.any_down() || i.any_touches());
        if busy {
            return;
        }
        self.backup_stale = false;
        self.since_backup = 0.0;
        match self.export_work() {
            Ok(work) => {
                let name = self.backup_name();
                self.backup_job = Some(std::thread::spawn(move || backup::write(&name, &work)));
            }
            Err(e) => log::warn!("自動バックアップを取れません: {e}"),
        }
    }

    /// バックアップに付ける名前(開いている作品の名前。まだなければ「無題」)
    fn backup_name(&self) -> String {
        self.current_work
            .clone()
            .unwrap_or_else(|| backup::UNTITLED.to_owned())
    }

    /// 裏で書いていたバックアップの終わりを待って結果を残す。失敗だけステータスに出す
    fn finish_backup(&mut self) {
        let Some(job) = self.backup_job.take() else {
            return;
        };
        match job.join() {
            Ok(Ok(path)) => log::info!("自動バックアップ: {}", path.display()),
            Ok(Err(e)) => {
                log::warn!("自動バックアップに失敗: {e}");
                self.status_msg = Some(format!("自動バックアップに失敗: {e}"));
            }
            Err(_) => log::warn!("自動バックアップのスレッドが異常終了しました"),
        }
    }

    /// 終了時: 書いている途中のバックアップを待ち、保存もバックアップもしていない描き足しがあれば
    /// 最後にもう一度取る(保存し忘れて閉じても次の起動で戻せる)
    fn backup_on_exit(&mut self) {
        self.finish_backup();
        if !self.auto_backup || !self.backup_stale || !self.canvas_has_content() {
            return;
        }
        let name = self.backup_name();
        match self.export_work().and_then(|w| backup::write(&name, &w)) {
            Ok(path) => log::info!("終了時のバックアップ: {}", path.display()),
            Err(e) => log::warn!("終了時のバックアップに失敗: {e}"),
        }
    }

    /// 自動バックアップをキャンバスへ読み込む。作品名欄はバックアップ元の名前にするが、
    /// 開いている作品にはしない(Ctrl+S は名前の確認から。保存済みの作品を黙って上書きしない)
    pub(crate) fn restore_backup(&mut self, info: &BackupInfo) {
        let file = match backup::read(info) {
            Ok(f) => f,
            Err(e) => {
                self.status_msg = Some(e);
                return;
            }
        };
        if !self.apply_work(file) {
            self.stop_journal();
            return;
        }
        self.begin_journal_from(&info.path);
        self.current_work = None;
        if info.is_untitled() {
            self.work_ui.store.name.clear();
        } else {
            self.work_ui.store.name = info.name.clone();
        }
        // 復元した絵はまだ作品として保存されていない(バックアップにはあるので取り直しはしない)
        self.unsaved = true;
        self.status_msg = Some(format!(
            "バックアップから復元:「{}」({})",
            info.name,
            info.time_label()
        ));
    }

    /// ウィンドウのタイトルに開いている作品名と未保存の印(*)を出す
    fn update_window_title(&mut self, ctx: &egui::Context) {
        let mark = if self.unsaved { " *" } else { "" };
        let title = match &self.current_work {
            Some(name) => format!("かさねいろ — {name}{mark}"),
            None => format!("かさねいろ{mark}"),
        };
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    /// GPU 完了を同期で待つ
    fn export_work(&self) -> Result<work::WorkFile, String> {
        self.begin_export_work()?.wait()
    }

    fn begin_export_work(&self) -> Result<gpu::Readback<work::WorkFile>, String> {
        let renderer = self.render_state.renderer.read();
        let canvas = renderer
            .callback_resources
            .get::<GpuCanvas>()
            .ok_or("キャンバスが初期化されていません")?;
        // app 側の写し self.canvas との取り違え防止
        let spec = canvas.spec();
        let (params, palette) = (self.params, self.palette.clone());
        let layers = canvas.layers().clone();
        Ok(canvas
            .begin_export_state()
            .map(move |textures| work::WorkFile {
                canvas: spec,
                params,
                palette,
                layers,
                textures,
            }))
    }

    fn load_work(&mut self, name: &str) {
        #[cfg(not(target_arch = "wasm32"))]
        let file = store::works::load(name);
        #[cfg(target_arch = "wasm32")]
        let file = self.web_files.take_opened();
        let file = match file {
            Ok(f) => f,
            Err(e) => {
                self.status_msg = Some(e);
                return;
            }
        };
        if !self.apply_work(file) {
            self.stop_journal();
            return;
        }
        self.resume_journal(name);
        self.work_ui.store.name = name.to_owned();
        self.current_work = Some(name.to_owned());
        self.status_msg = Some(format!("読込: {name}"));
    }

    /// 作品の中身でキャンバス全体を差し替える。失敗したらステータスに出して false
    fn apply_work(&mut self, file: work::WorkFile) -> bool {
        self.stop_replay();
        // テクスチャ寸法が一致しないと書き戻せない(仕様は decode で validate 済み)
        if file.canvas != self.canvas {
            self.recreate_canvas(file.canvas);
        }
        let result: Result<(), String> = {
            let mut renderer = self.render_state.renderer.write();
            match renderer.callback_resources.get_mut::<GpuCanvas>() {
                Some(canvas) => {
                    canvas
                        .import_state(&file.textures, file.layers.clone())
                        .map(|()| {
                            // 乾いた層の色は import_state が整えるので、ここは physics と live 枠を整える
                            canvas.set_palette(&file.palette);
                        })
                }
                None => Err("キャンバスが初期化されていません".to_owned()),
            }
        };
        if let Err(e) = result {
            self.status_msg = Some(e);
            return false;
        }
        self.cues.ink().forget();
        self.params = file.params;
        self.palette = file.palette;
        self.apply_palette();
        // 作品のパレットは保存済みパレットとは別物なので、残すと「変更あり」表示が誤誘導する
        self.palette_ui.store.name.clear();
        self.palette_ui.loaded.clear();
        self.palette_ui.previous = None;
        self.palette_ui.before_edit = None;
        self.palette_ui.eyedropper = None;
        self.preset_ui.previous = None;
        // このあと引いた線を元に戻しても、読み込んだ線は残る
        self.history.reset_with_base(file.textures.lines);
        self.drop_line_select();
        self.stroke.end();
        self.painting = false;
        self.has_painted = true;
        self.mark_saved();
        true
    }

    fn canvas_has_content(&self) -> bool {
        if self.has_painted {
            return true;
        }
        let renderer = self.render_state.renderer.read();
        renderer
            .callback_resources
            .get::<GpuCanvas>()
            .is_some_and(|c| !c.layers().is_empty())
    }

    /// 本体のキャンバスと混色皿は同じ時間を進む
    fn advance_clock(&mut self, ctx: &egui::Context) {
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        if minimized || !takes_input(ctx) {
            self.frame_ticks = 0;
            self.frame_sim_steps = 0;
            return;
        }
        // 時間は固定刻み(1/60 秒)で数える。リフレッシュレートに依らず同じ実時間で同じだけ乾き、
        // 記録再生も刻み単位なので別のモニタで再生しても同じテンポになる
        let dt = ctx.input(|i| i.stable_dt);
        // 早送りは時計そのものを速めるので、乾燥・にじみ・筆の補充がそろって速まり、
        // 記録も刻み単位のまま残る(再生すると等速で同じ結果になる)
        let fast_forward = self.fast_forward_button
            || !ctx.egui_wants_keyboard_input()
                && ctx.input(|i| keys::held(i, Action::FastForward));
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

    /// 絵の具の時間が進むのはここだけ。筆の中身を共有しているので、混色皿 → 本体の順に進める
    fn step_canvases(&mut self) {
        let resources = &mut self.render_state.renderer.write().callback_resources;
        let mixpad_used_brush = self.mixpad_frame.take().is_some_and(|frame| {
            resources
                .get_mut::<MixCanvas>()
                .is_some_and(|mix| mix.0.step(&frame))
        });
        if let Some(canvas) = resources.get_mut::<GpuCanvas>() {
            if mixpad_used_brush {
                canvas.brush_touched_elsewhere();
            }
            if let Some(frame) = self.main_frame.take() {
                canvas.step(&frame);
            }
        }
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

impl Drop for PaintApp {
    /// 保存しなかった記録の起点(未保存の間だけ置くファイル)を片付ける
    fn drop(&mut self) {
        self.set_journal_base(None);
    }
}

impl eframe::App for PaintApp {
    /// eframe 0.35 の Web 版は、タブが隠れている間のフレームのテクスチャ更新を捨てる。裏のタブで開くと
    /// フォントのテクスチャが確保されないまま部分更新が来て panic するので、常に見えている扱いにする
    /// (emilk/egui#8228)
    #[cfg(target_arch = "wasm32")]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(viewport) = raw_input.viewports.get_mut(&egui::ViewportId::ROOT) {
            viewport.occluded = Some(false);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string("dev_mode", self.dev_mode.to_string());
        storage.set_string("cue_send", self.cues.on().to_string());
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
        self.usage_end();
        self.backup_on_exit();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.watcher.take_dirty() {
            self.rebuild_shaders();
        }
        self.poll_video_export();
        self.pull_brush();
        self.advance_clock(ui.ctx());

        self.usage_keys(ui.ctx());
        self.handle_undo_shortcuts(ui.ctx());
        self.handle_help_shortcut(ui.ctx());
        self.handle_save_shortcut(ui.ctx());
        self.poll_backup(ui.ctx());
        self.update_window_title(ui.ctx());

        self.handle_tool_shortcuts(ui.ctx());
        self.handle_panel_shortcuts(ui.ctx());
        self.handle_brush_keys(ui.ctx());
        self.sync_tool_params();

        if self.shot_watcher.take_request() {
            self.request_ui_screenshot(ui.ctx());
        }
        self.capture_frame(ui.ctx());
        self.poll_ui_screenshot(ui.ctx());
        #[cfg(target_arch = "wasm32")]
        self.poll_web_files();

        // 左右・中央パネルより先に show して上端の帯を確保する
        egui::Panel::top("menu_bar").show(ui, |ui| self.menu_bar(ui));

        if !self.panels_hidden {
            self.side_panels(ui);
        }

        self.error_overlay(ui);

        egui::CentralPanel::default().show(ui, |ui| self.canvas_ui(ui));

        // ctx を先に clone して、&mut self を捕捉する closure と ui.ctx() の同時借用を回避する
        let ctx = ui.ctx().clone();
        if self.panels_hidden {
            self.status_overlay(&ctx);
        }
        self.file_modals(&ctx);
        self.color_edit_modal(&ctx);

        self.step_canvases();
        self.usage_frame(&ctx);

        // 常時シミュレーションが走るため連続再描画
        ui.ctx().request_repaint();
    }
}

impl PaintApp {
    fn side_panels(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("tools")
            // どのレイヤーのツール欄も収まる幅。足りないとレイヤーを替えたときにパネルが広がり、キャンバスがずれる
            .default_size(280.0)
            .show(ui, |ui| {
                // 下端の帯はスクロール域より先に確保しないと、スクロール域が残りの高さを
                // 取り切って下端の帯に重なる
                egui::Panel::bottom("dev_toggle").show(ui, |ui| self.dev_mode_toggle(ui));
                if self.status_msg.is_some() || self.replay_ui.video.is_some() {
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
                egui::Panel::bottom("view").show(ui, |ui| self.view_panel(ui));
                self.dry_controls(ui);
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| self.wet_palette_panel(ui));
            });
    }
}
