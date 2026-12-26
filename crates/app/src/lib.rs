//! [`PaintApp`] の状態・ライフサイクルと eframe::App の描画エントリ。パネルの描画は [`ui`] 配下。

mod callback;
pub mod capture;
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
use ::brush::WetStroke;
use ::brush::load::{BrushClock, BrushFrame, BrushLoad};
use ::clock::{FAST_FORWARD_SPEED, SimClock};
use ::replay::{Player, Recording};
use ::tool::{ActiveLayer, Tool, WetTool};
use canvas::CanvasSpec;
use canvas::DEFAULT_CANVAS;
use cue::DryAction;
use eframe::egui;
use eframe::egui_wgpu;
use gpu::{MIX_CANVAS_SIZE, ViewUniform};
use journal::Journal;
use keymap::Action;
use lineart::{LineLayer, LineStroke};

use shot_request::{ScreenshotWatcher, screenshots_dir};
use std::path::PathBuf;
use store::backup::{self, BackupInfo};
use studio::{Event, GpuHandles, JOURNALING, Settings, Studio, Surface};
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

#[expect(clippy::struct_excessive_bools)]
pub struct PaintApp {
    render_state: egui_wgpu::RenderState,
    studio: Studio,
    /// 使い方のログ。None = 取らない
    usage: Option<usage_log::UsageLog>,
    /// I キーを押している間 true(UI のトグルとは独立に動く)
    eyedropper_hold: bool,
    wet_stroke: WetStroke,
    line_stroke: Option<LineStroke>,
    /// キャンバスのコールバックを組むときに取り出す
    brush_frame: BrushFrame,
    /// 再生は記録した中身で塗るので、止めたらこれへ戻す
    replay_saved_brush: Option<BrushLoad>,
    brush_clock: BrushClock,
    /// 押している色・水・拭う(番号は ui/tools.rs の swatch_press)
    swatch_held: Option<usize>,
    /// キーで取っている色・水・拭う(番号は同じ)
    swatch_key: Option<usize>,
    /// 接地中はマウスより優先される
    pen: PenSource,
    mouse: MouseSource,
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
    palette_ui: PaletteUi,
    view: canvas::View,
    pending_canvas: CanvasSpec,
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
    /// 自動バックアップを取るか(eframe の保存先があるときだけ。e2e では false)
    auto_backup: bool,
    /// 裏スレッドで書いている最中のバックアップ
    backup_job: Option<std::thread::JoinHandle<Result<PathBuf, String>>>,
    /// 復元の確認モーダルに出しているバックアップ
    backup_found: Option<BackupInfo>,
    /// 最後にウィンドウへ送ったタイトル
    window_title: String,
    /// 制作過程の記録の起点の作品ファイル(記録が白紙から始まっていれば None)
    journal_base: Option<PathBuf>,
    /// 制作過程の動画の長さ(秒)。書き出しのモーダルで選ぶ
    timelapse_secs: u32,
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
    stroke: WetStroke,
    painting: bool,
    pen: PenSource,
    mouse: MouseSource,
}

/// egui は1フレームの中で UI を組み直すことがある。入力と時間は1回目だけで受け取る
/// (組み直しの回にはイベントが届かず、捨てられた回の描画も実行されない)
fn takes_input(ctx: &egui::Context) -> bool {
    ctx.current_pass_index() == 0
}

fn restore_mixpad(studio: &mut Studio) {
    match mixpad_store::load() {
        Ok(Some(state)) if state.size == MIX_CANVAS_SIZE => {
            if let Err(e) = studio.import_mixpad(&state.wet) {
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
        if JOURNALING {
            store::journals::clean_sessions();
        }
        let mut studio = Studio::new(
            GpuHandles {
                device: render_state.device.clone(),
                queue: render_state.queue.clone(),
                target_format: render_state.target_format,
                shader_dir: store::assets::shader_dir(),
            },
            Settings {
                palette,
                brush_refill,
                auto_refill,
                send_cues: cue_send,
            },
        );
        // 保存先を持たない起動(e2e の egui_kittest)では読まず、書きもしない。Web 版は GPU の
        // 読み戻しを同期で待てない(待つとタブが固まる)ので保存しない
        let mixpad_persist = cc.storage.is_some() && cfg!(not(target_arch = "wasm32"));
        if mixpad_persist {
            restore_mixpad(&mut studio);
        }

        let mut app = Self {
            render_state,
            studio,
            usage: None,
            eyedropper_hold: false,
            wet_stroke: WetStroke::default(),
            line_stroke: None,
            brush_frame: BrushFrame::default(),
            replay_saved_brush: None,
            brush_clock: BrushClock::default(),
            swatch_held: None,
            swatch_key: None,
            pen: PenSource::default(),
            mouse: MouseSource,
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
            pending_canvas: DEFAULT_CANVAS,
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
            auto_backup: mixpad_persist,
            backup_job: None,
            backup_found: None,
            window_title: String::new(),
            journal_base: None,
            timelapse_secs: 60,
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
            app.capture = Some(Capture::new(dir, app.studio.params()));
        }
        app
    }

    /// 現在の絵・履歴・ビューは破棄する
    fn recreate_canvas(&mut self, spec: CanvasSpec) {
        self.stop_replay();
        self.studio.recreate_canvas(spec);
        self.abort_stroke();
        self.show_whole_canvas();
        self.begin_journal(None);
    }

    fn show_whole_canvas(&mut self) {
        let spec = self.studio.canvas_spec();
        self.pending_canvas = spec;
        self.view = canvas::View::new(&spec);
    }

    fn abort_stroke(&mut self) {
        self.studio.abort_stroke();
        self.wet_stroke.end();
        self.line_stroke = None;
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

    /// 待機の表示とスポイトのボタンは水彩レイヤーにしか出ないので、離れたら待機を解く
    fn select_layer(&mut self, layer: ActiveLayer) {
        if self.studio.select_layer(layer) && layer != ActiveLayer::Wet {
            self.stop_replay();
            self.palette_ui.eyedropper = None;
        }
    }

    fn show_studio_events(&mut self) {
        for event in self.studio.take_events() {
            match event {
                Event::Status(text) => self.status_msg = Some(text),
                Event::Refused(why) => self.usage_refused(why),
                Event::Undone(kind) => self.usage_undone(kind),
                // パネルが出ていれば、レイヤーの一覧に層が増えたのが見える
                Event::Dried(DryAction::Bake) if self.panels_hidden => {
                    self.status_msg = Some("乾かしました".to_owned());
                }
                Event::Dried(_) => {}
            }
        }
    }

    fn save_mixpad(&self) {
        let result = self.studio.export_mixpad().and_then(|wet| {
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

    fn clear_canvas(&mut self) {
        self.stop_replay();
        self.studio.clear();
        self.begin_journal(None);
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
            self.studio.undo();
        }
        if redo {
            self.studio.redo();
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

    pub(crate) fn modal_open(&self) -> bool {
        self.file_modal.is_some() || self.palette_ui.color_modal
    }

    fn handle_panel_shortcuts(&mut self, ctx: &egui::Context) {
        if !keys_free(self, ctx) || self.studio.is_painting() {
            return;
        }
        let once = |action| ctx.input(|i| keys::pressed_once(i, action));
        if once(Action::Cancel) {
            self.palette_ui.eyedropper = None;
        }
        if once(Action::Dry) {
            self.studio.dry(DryAction::Bake);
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
        if i_down && self.studio.tools().active() == ActiveLayer::Wet {
            self.palette_ui.eyedropper = Some(Eyedropper::Brush);
            self.eyedropper_hold = true;
        } else if self.eyedropper_hold {
            self.palette_ui.eyedropper = None;
            self.eyedropper_hold = false;
        }

        self.studio.edit_tools(|t| t.hold_erase(e_down));
    }

    /// 同一入力での A/B 比較のため、必ず白紙から再生する。パレットは記録時のものへ切り替える
    fn start_replay(&mut self, recording: Recording, palette: pigment::Palette) {
        self.clear_canvas();
        self.abort_stroke();
        self.studio.release_cues();
        // 線画レイヤー選択中だと line_target が立ち、splat が線画へ流れる
        if self.studio.tools().active() != ActiveLayer::Wet {
            self.select_layer(ActiveLayer::Wet);
        }
        // 同じ4色の再生(試し再生など)で、残してある前の4色を潰さない
        if *self.studio.palette() != palette {
            self.keep_previous_palette();
            self.palette_ui.store.name.clear();
            self.palette_ui.loaded.clear();
        }
        self.studio.set_palette(palette);
        // 再生中の再開でも最初の値を保つよう、既に退避済みなら上書きしない
        self.replay_ui
            .saved_channel
            .get_or_insert(self.studio.params().brush_channel);
        if self.replay_saved_brush.is_none() {
            self.replay_saved_brush = Some(self.studio.sync_brush());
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
        self.studio.release_cues();
        if let Some(load) = self.replay_saved_brush.take() {
            self.studio.set_brush(load);
        }
        if let Some(channel) = self.replay_ui.saved_channel.take() {
            self.studio.params_mut().brush_channel = channel;
        }
    }

    fn apply_pointer_events(
        &mut self,
        events: &[PointerEvent],
        rect: egui::Rect,
        splats: &mut Vec<Splat>,
    ) {
        // 記録は params.tool = WetTool の gpu_id を前提に再生するため、流体ストロークだけを対象にする
        let recordable = self.studio.tools().tool().wet().is_some();
        let line_target = self.line_target();
        for ev in events {
            match ev.phase {
                PointerPhase::Down => {
                    if !rect.contains(ev.pos) {
                        continue;
                    }
                    self.dismiss_status_overlay();
                    let px = self.screen_to_texel(ev.pos, rect);
                    self.studio.begin_stroke([px.x, px.y], ev.pressure);
                    self.wet_stroke.begin();
                    // 自動補充しないときは前のストロークの残りから始まるので、GPU の最新の値を待つ
                    if (self.replay_ui.recorder.is_some() || self.capture.is_some()) && recordable {
                        let load = if self.studio.auto_refill() {
                            self.studio.brush()
                        } else {
                            self.studio.sync_brush()
                        };
                        let params = self.studio.params();
                        let (channel, tool) = (params.brush_channel, params.tool);
                        for recorder in self.recorders() {
                            recorder.begin_stroke(channel, tool, Some(load));
                        }
                        let name = format!("{:?}", self.studio.tools().tool());
                        if let Some(c) = &mut self.capture {
                            c.stroke_begin(&name, channel, Some(&load));
                        }
                    }
                    self.line_stroke =
                        line_target.map(|t| LineStroke::new(t, self.studio.params()));
                }
                PointerPhase::Move => {}
                PointerPhase::Up => {
                    if self.studio.is_painting() {
                        if let Some(line) = self.line_stroke.take() {
                            line.finish(self.studio.params(), splats);
                        }
                        self.wet_stroke.end();
                        if recordable {
                            for recorder in self.recorders() {
                                recorder.end_stroke();
                            }
                            if let Some(c) = &self.capture {
                                c.stroke_end(&self.studio.brush());
                            }
                        }
                        self.studio.end_stroke();
                    }
                    continue;
                }
            }
            if !self.studio.is_painting() {
                continue;
            }
            let px = self.screen_to_texel(ev.pos, rect);
            let pos = [px.x, px.y];
            self.studio.move_stroke(pos, ev.pressure);
            if let Some(line) = &mut self.line_stroke {
                line.push(pos, ev.pressure, self.studio.params(), splats);
            } else {
                let paint = self.studio.tools().tool() == Tool::Wet(WetTool::Paint);
                let brush = paint.then_some(&mut self.brush_frame);
                self.wet_stroke
                    .push(pos, ev.pressure, self.studio.params(), brush, splats);
            }
            // 補間前の生の点を記録する(再生時に補間し直すため、ブラシ半径や筆圧マッピングを
            // 変えても同じストロークを引ける)
            if recordable {
                for recorder in self.recorders() {
                    recorder.add_point([px.x, px.y], ev.pressure);
                }
            }
        }
    }

    pub(crate) fn hold_still(&mut self, splats: &mut Vec<Splat>) {
        if !self.studio.is_painting()
            || self.studio.tools().tool() != Tool::Wet(WetTool::Paint)
            || !splats.is_empty()
        {
            return;
        }
        self.wet_stroke
            .hold_still(self.studio.params(), &mut self.brush_frame, splats);
    }

    /// 筆圧前の基準値(テクセル)
    fn active_base_radius(&self) -> f32 {
        match self.studio.tools().tool() {
            Tool::Raster { kind, eraser } => {
                self.studio.params().line_radius(kind.line_mode(), eraser)
            }
            Tool::Wet(_) | Tool::Select { .. } => self.studio.params().brush_radius,
        }
    }

    /// 上限は各スライダーと揃える。書き込み先は active_base_radius と同じ対応で選ぶ
    fn adjust_active_radius(&mut self, delta: f32) {
        let (r, max) = match self.studio.tools().tool() {
            Tool::Raster { kind, eraser } => (
                self.studio
                    .params_mut()
                    .line_radius_mut(kind.line_mode(), eraser),
                params::LINE_RADIUS_MAX,
            ),
            Tool::Wet(_) | Tool::Select { .. } => (
                &mut self.studio.params_mut().brush_radius,
                params::BRUSH_RADIUS_MAX,
            ),
        };
        *r = (*r + delta).clamp(1.0, max);
    }

    /// Some なら splat を linesplat.wgsl へ流す
    fn line_target(&self) -> Option<LineLayer> {
        self.studio.tools().line_target()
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
            Eyedropper::Brush => {
                let texel = match surface {
                    Surface::Canvas => self.screen_to_texel(pos, rect),
                    Surface::MixPad => mixpad_texel(pos, rect),
                };
                self.studio
                    .pick_to_brush(surface, [texel.x, texel.y], switch);
            }
            Eyedropper::Slot => {
                let view = match surface {
                    Surface::Canvas => self.view_uniform(),
                    Surface::MixPad => ViewUniform::default(),
                };
                let at = screen_uv(pos, rect);
                if self.studio.pick_to_slot(surface, &view, [at.x, at.y]) {
                    self.keep_palette_before_edit();
                }
                // 「色をつくる」モーダルから来たので、拾った色を見られるよう開き直す
                self.palette_ui.color_modal = true;
            }
        }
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

    /// 戻り値はステータスに出す文
    #[cfg(not(target_arch = "wasm32"))]
    fn write_snapshot(&mut self, file_name: String) -> Result<String, String> {
        let data = self.studio.begin_export_image()?.wait()?;
        let dir = store::assets::base_dir().join("snapshots");
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
        let path = dir.join(file_name);
        store::export::save_png(
            &path,
            self.studio.canvas_spec().render_width,
            self.studio.canvas_spec().render_height,
            &data,
            canvas::print_pixels_per_meter(&self.studio.canvas_spec()),
        )
        .map_err(|e| format!("PNG の書き出しに失敗: {e}"))?;
        Ok(format!("保存: {}", path.display()))
    }

    #[cfg(target_arch = "wasm32")]
    fn write_snapshot(&mut self, file_name: String) -> Result<String, String> {
        if self.web_files.exporting_image() {
            return Err("前の書き出しがまだ終わっていません".to_owned());
        }
        let image = self.studio.begin_export_image()?;
        let status = format!("書き出し中: {file_name}");
        self.web_files
            .start_image(file_name, self.studio.canvas_spec(), image);
        Ok(status)
    }

    /// 閉じる要求が来たら一度止めて書き出し、UI スクショが届いてから(待ちきれなければそのまま)閉じる
    fn capture_frame(&mut self, ctx: &egui::Context) {
        let Some(c) = &mut self.capture else {
            return;
        };
        c.observe(
            &format!("{:?}", self.studio.tools().tool()),
            self.studio.params(),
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
        let png = self.studio.snapshot();
        let work = self.export_work().and_then(|w| work::encode(&w));
        if let Some(c) = &mut self.capture {
            c.flush(
                self.studio.params(),
                self.studio.palette(),
                self.studio.canvas_spec(),
                png,
                work,
            );
        }
    }

    fn recorders(&mut self) -> impl Iterator<Item = &mut ::replay::Recorder> {
        self.replay_ui
            .recorder
            .iter_mut()
            .chain(self.capture.as_mut().map(|c| &mut c.recorder))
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
        let journal = self.studio.journal_bytes();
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
        self.studio.document_mut().saved_as(name);
        Ok(format!("保存: {}", path.display()))
    }

    /// いまのキャンバスの状態を起点に、制作過程の記録を始める。`base` は起点の作品ファイル
    /// (白紙から始めるなら None)
    fn begin_journal(&mut self, base: Option<PathBuf>) {
        if !JOURNALING {
            return;
        }
        self.studio.start_journal(base.is_some());
        self.set_journal_base(base);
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
        self.studio.stop_journal();
        self.set_journal_base(None);
    }

    /// 作品 `name` を開いた直後: 一緒に保存した記録があればその続きへ追記し、無ければ
    /// 開いた作品を起点に新しく記録を始める
    fn resume_journal(&mut self, name: &str) {
        if !JOURNALING {
            return;
        }
        let canvas = self.studio.canvas_spec();
        let loaded = store::journals::load(name).and_then(|(bytes, base)| {
            let (header, _) = journal::read(&bytes).ok()?;
            (header.canvas == canvas).then_some(())?;
            Journal::resume(bytes).ok().map(|j| (j, base))
        });
        match loaded {
            Some((journal, base)) => {
                self.studio.resume_journal(journal);
                self.set_journal_base(base);
            }
            None => {
                let file = store::works::works_dir().join(format!("{name}.{}", work::EXT));
                self.begin_journal_from(&file);
            }
        }
    }

    /// 制作過程の動画の書き出しを始める。記録を別のキャンバスへ流し直すので、いまの絵は変えない
    pub(crate) fn start_timelapse_export(&mut self) {
        let Some(journal) = self.studio.journal_bytes() else {
            self.status_msg = Some("制作過程の記録がありません".to_owned());
            return;
        };
        let name = self.backup_name();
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
        let journal = self.studio.journal_bytes().ok_or("記録していません")?;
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

    #[doc(hidden)]
    pub fn debug_needs_backup_after(&mut self, write: fn() -> Result<PathBuf, String>) -> bool {
        self.studio.document_mut().backup_started();
        self.backup_job = Some(std::thread::spawn(write));
        self.finish_backup();
        self.studio.document().needs_backup()
    }

    #[doc(hidden)]
    pub fn debug_display_pipelines(&self) -> [Option<egui_wgpu::wgpu::RenderPipeline>; 2] {
        [Surface::Canvas, Surface::MixPad].map(|surface| {
            let canvas = self.studio.surface(surface).read().unwrap();
            canvas.debug_display_pipeline()
        })
    }

    /// 上書き保存(Ctrl+S・メニュー): 開いている作品があれば確認なしで上書きし、
    /// まだ名前がなければ作品モーダルを開いて名前を付けてもらう
    pub(crate) fn save_current(&mut self) {
        match self.studio.document().work_name().map(str::to_owned) {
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
        if self.modal_open() || self.studio.is_painting() {
            return;
        }
        self.save_current();
    }

    fn poll_backup(&mut self, ctx: &egui::Context) {
        if self.backup_job.as_ref().is_some_and(|j| j.is_finished()) {
            self.finish_backup();
        }
        self.studio
            .document_mut()
            .tick(ctx.input(|i| i.unstable_dt));
        if !self.auto_backup || self.backup_job.is_some() || !self.studio.document().backup_due() {
            return;
        }
        // GPU からの読み戻しで一瞬止まるので、描いている・何かを押している・再生している間は待つ
        let busy = self.studio.is_painting()
            || self.mixpad.painting
            || self.replay_ui.player.is_some()
            || ctx.input(|i| i.pointer.any_down() || i.any_touches());
        if busy {
            return;
        }
        self.studio.document_mut().backup_started();
        let (name, work) = (self.backup_name(), self.export_work());
        self.backup_job = Some(std::thread::spawn(move || {
            work.and_then(|work| backup::write(&name, &work))
        }));
    }

    /// バックアップに付ける名前(開いている作品の名前。まだなければ「無題」)
    fn backup_name(&self) -> String {
        self.studio
            .document()
            .work_name()
            .unwrap_or(backup::UNTITLED)
            .to_owned()
    }

    /// 裏で書いていたバックアップの終わりを待って結果を残す。失敗だけステータスに出す
    fn finish_backup(&mut self) {
        let Some(job) = self.backup_job.take() else {
            return;
        };
        let written = job
            .join()
            .unwrap_or_else(|_| Err("書き出しが異常終了しました".to_owned()));
        match written {
            Ok(path) => log::info!("自動バックアップ: {}", path.display()),
            Err(e) => {
                log::warn!("自動バックアップに失敗: {e}");
                self.studio.document_mut().backup_failed();
                self.status_msg = Some(format!("自動バックアップに失敗: {e}"));
            }
        }
    }

    /// 終了時: 書いている途中のバックアップを待ち、保存もバックアップもしていない描き足しがあれば
    /// 最後にもう一度取る(保存し忘れて閉じても次の起動で戻せる)
    fn backup_on_exit(&mut self) {
        self.finish_backup();
        if !self.auto_backup || !self.studio.document().needs_backup() || !self.studio.has_picture()
        {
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
        self.studio.document_mut().restored_from_backup();
        if info.is_untitled() {
            self.work_ui.store.name.clear();
        } else {
            self.work_ui.store.name = info.name.clone();
        }
        self.status_msg = Some(format!(
            "バックアップから復元:「{}」({})",
            info.name,
            info.time_label()
        ));
    }

    /// ウィンドウのタイトルに開いている作品名と未保存の印(*)を出す
    fn update_window_title(&mut self, ctx: &egui::Context) {
        let mark = if self.studio.document().is_unsaved() {
            " *"
        } else {
            ""
        };
        let title = match self.studio.document().work_name() {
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
        self.studio.begin_export_work().wait()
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
        self.studio.document_mut().opened(name);
        self.status_msg = Some(format!("読込: {name}"));
    }

    fn apply_work(&mut self, file: work::WorkFile) -> bool {
        self.stop_replay();
        let previous_canvas = self.studio.canvas_spec();
        if let Err(e) = self.studio.import_work(file) {
            self.status_msg = Some(e);
            return false;
        }
        if self.studio.canvas_spec() != previous_canvas {
            self.show_whole_canvas();
        }
        // 作品のパレットは保存済みパレットとは別物なので、残すと「変更あり」表示が誤誘導する
        self.palette_ui.store.name.clear();
        self.palette_ui.loaded.clear();
        self.palette_ui.previous = None;
        self.palette_ui.before_edit = None;
        self.palette_ui.eyedropper = None;
        self.preset_ui.previous = None;
        self.abort_stroke();
        true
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

    fn step_canvases(&mut self) {
        let (canvas, mixpad) = (self.main_frame.take(), self.mixpad_frame.take());
        self.studio.step(canvas.as_ref(), mixpad.as_ref());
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
        storage.set_string("cue_send", self.studio.sends_cues().to_string());
        if let Ok(json) = serde_json::to_string(self.studio.palette()) {
            storage.set_string("palette", json);
        }
        storage.set_string("palette_name", self.palette_ui.store.name.clone());
        storage.set_string("auto_refill", self.studio.auto_refill().to_string());
        if let Ok(json) = serde_json::to_string(&self.studio.brush_refill()) {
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
        self.studio.reload_changed_shaders();
        self.poll_video_export();
        self.studio.pull_brush();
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
        self.studio.apply_tools();
        self.show_studio_events();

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
        self.show_studio_events();
        if self.panels_hidden {
            self.status_overlay(&ctx);
        }
        self.file_modals(&ctx);
        self.color_edit_modal(&ctx);

        self.step_canvases();
        self.show_studio_events();
        self.usage_frame(&ctx);

        // 常時シミュレーションが走るため連続再描画
        ui.ctx().request_repaint();
    }
}

impl PaintApp {
    fn side_panels(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("tools")
            // どのレイヤーのツール欄も収まる幅。足りないとレイヤーを替えたときにパネルが広がり、キャンバスがずれる
            .min_size(300.0)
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
