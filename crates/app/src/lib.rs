mod callback;
pub mod capture;
#[cfg(not(target_arch = "wasm32"))]
pub mod file_dialog;
mod input;
mod lasso;
#[cfg(not(target_arch = "wasm32"))]
mod native_files;
mod shot_request;
#[cfg(target_os = "macos")]
pub use input::mac_pen;
#[cfg(target_arch = "wasm32")]
pub use input::{web_pen, web_press};
mod keys;
mod lineselect;
mod mixpad_store;
mod quick_input;
mod ui;
mod usage_log;
#[cfg(target_arch = "wasm32")]
mod web_awake;
#[cfg(target_arch = "wasm32")]
mod web_codecs;
#[cfg(target_arch = "wasm32")]
mod web_draft;
#[cfg(target_arch = "wasm32")]
mod web_files;
#[cfg(target_arch = "wasm32")]
mod web_storage;
#[cfg(target_arch = "wasm32")]
mod web_video;

/// 保存先のフォルダ名にもなる
pub const APP_ID: &str = "kasaneiro";

use crate::capture::{Capture, Closing};
use crate::input::{MouseSource, PenSource, PointerEvent, PointerPhase};
use crate::mixpad_store::MixpadState;
use ::brush::Splat;
use ::brush::WetStroke;
use ::brush::load::{BrushClock, BrushFrame, BrushLoad};
use ::clock::water_level::WaterLevel;
use ::clock::{FAST_FORWARD_SPEED, SimClock};
use ::replay::{Player, Recording};
use ::timer::Countdown;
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
use std::path::{Path, PathBuf};
use store::backup::{self, BackupInfo};
use studio::{Event, GpuHandles, Settings, Studio, Surface};
use ui::{Eyedropper, NamedStore, PaletteUi, PresetUi, ReplayUi};

fn screen_uv(pos: egui::Pos2, rect: egui::Rect) -> egui::Vec2 {
    (pos - rect.min) / rect.size().max(egui::vec2(1.0, 1.0))
}

fn geom_vec(v: egui::Vec2) -> geom::Vec2 {
    geom::vec2(v.x, v.y)
}

/// egui のデフォルトフォントは日本語グリフを含まないため、埋め込んだ M PLUS 1p を最優先に据える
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

/// egui の既定だと弱い文字の比が 3:1 を切るので、背景との比が 4.5:1 以上になるようにする
fn install_colors(ctx: &egui::Context) {
    use egui::Color32;
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        let v = &mut style.visuals;
        v.widgets.noninteractive.fg_stroke.color = Color32::from_gray(190);
        v.weak_text_color = Some(Color32::from_gray(145));
        // 背景との比が 3:1 以上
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

fn usually_without_keyboard() -> bool {
    #[cfg(target_arch = "wasm32")]
    return web_files::on_iphone_or_ipad();
    #[cfg(not(target_arch = "wasm32"))]
    false
}

fn keys_free(app: &PaintApp, ctx: &egui::Context) -> bool {
    !ctx.egui_wants_keyboard_input() && !app.modal_open()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileModal {
    #[cfg(target_arch = "wasm32")]
    WorkName,
    #[cfg(not(target_arch = "wasm32"))]
    FileOverwrite,
    FileError,
    WorkLoad,
    Preset,
    PaletteOverwrite,
    Replay,
    PresetOverwrite,
    StrokeOverwrite,
    NewCanvas,
    Clear,
    Shortcuts,
    About,
    BackupRestore,
    Timelapse,
    #[cfg(target_arch = "wasm32")]
    Filming,
    #[cfg(target_arch = "wasm32")]
    DraftOpening,
    #[cfg(target_arch = "wasm32")]
    DraftStuck,
}

#[expect(clippy::struct_excessive_bools)]
pub struct PaintApp {
    render_state: egui_wgpu::RenderState,
    studio: Studio,
    usage: Option<usage_log::UsageLog>,
    eyedropper_hold: bool,
    picked_mix: Option<[f32; 4]>,
    wet_stroke: WetStroke,
    line_stroke: Option<LineStroke>,
    brush_frame: BrushFrame,
    replay_saved_brush: Option<BrushLoad>,
    brush_clock: BrushClock,
    /// 番号は ui/tools.rs の take_from_swatch
    swatch_held: Option<usize>,
    swatch_key: Option<usize>,
    pen: PenSource,
    mouse: MouseSource,
    paused: bool,
    step_once: bool,
    steps_per_tick: u32,
    sim_clock: SimClock,
    fast_forward: bool,
    fast_forward_button: bool,
    water_level: WaterLevel,
    preset_ui: PresetUi,
    opening: Option<PathBuf>,
    file_error: String,
    #[cfg(not(target_arch = "wasm32"))]
    file_dialog: file_dialog::FileDialog,
    #[cfg(not(target_arch = "wasm32"))]
    overwriting: Option<(file_dialog::FileKind, PathBuf)>,
    #[cfg(target_arch = "wasm32")]
    work_name: NamedStore,
    replay_ui: ReplayUi,
    status_msg: Option<String>,
    file_modal: Option<FileModal>,
    palette_ui: PaletteUi,
    view: canvas::View,
    zoom_held_at_fit: bool,
    outside_paper: Option<PointerEvent>,
    pending_canvas: CanvasSpec,
    /// 次フレーム以降に届く `Event::Screenshot` を待っている
    screenshot_pending: bool,
    shot_watcher: ScreenshotWatcher,
    capture: Option<Capture>,
    dev_mode: bool,
    panels_hidden: bool,
    quick_bar_shown: bool,
    mixpad: MixPad,
    mixpad_persist: bool,
    /// フレーム頭に一度だけ時計を進め、本体と混色皿で共有する
    frame_ticks: u32,
    frame_sim_steps: u32,
    main_frame: Option<gpu::Frame>,
    /// 1フレームで終わるタップでは、キャンバスより先に描くパネルがポップアップを閉じてしまうので、フレーム頭で見ておく
    popup_was_open: bool,
    mixpad_frame: Option<gpu::Frame>,
    auto_backup: bool,
    backup_job: Option<std::thread::JoinHandle<Result<PathBuf, String>>>,
    backup_found: Option<BackupInfo>,
    window_title: String,
    /// 記録が白紙から始まっていれば None
    journal_base: Option<PathBuf>,
    timelapse: ui::timelapse::TimelapseUi,
    timer: Countdown,
    #[cfg(target_arch = "wasm32")]
    web_files: web_files::WebFiles,
    #[cfg(target_arch = "wasm32")]
    web_draft: web_draft::WebDraft,
    #[cfg(target_arch = "wasm32")]
    web_video: Option<web_video::WebVideo>,
}

#[doc(hidden)]
pub struct JournalDebug {
    pub textures: gpu::WorkTextures,
    pub journal: Vec<u8>,
    /// 白紙から始まっていれば None
    pub base: Option<Vec<u8>>,
}

#[derive(Default)]
struct MixPad {
    stroke: WetStroke,
    painting: bool,
    pen: PenSource,
    mouse: MouseSource,
}

/// egui は1フレームの中で UI を組み直すことがあり、組み直しの回にはイベントが届かず、捨てられた回の描画も実行されない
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
        cc.egui_ctx.add_plugin(quick_input::QuickInput::default());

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
        let water_level = cc
            .storage
            .and_then(|s| s.get_string("water_level"))
            .and_then(|s| s.parse().ok())
            .map_or_else(WaterLevel::default, WaterLevel::from_percent);
        let quick_bar_shown = cc
            .storage
            .and_then(|s| s.get_string("quick_bar"))
            .map_or_else(usually_without_keyboard, |v| v == "true");
        let timer_minutes = cc
            .storage
            .and_then(|s| s.get_string("timer_minutes"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(::timer::DEFAULT_MINUTES);
        #[cfg(not(target_arch = "wasm32"))]
        store::journals::clean_sessions();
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
        // Web 版は GPU の読み戻しを同期で待てない(待つとタブが固まる)ので保存しない
        let mixpad_persist = cc.storage.is_some() && cfg!(not(target_arch = "wasm32"));
        if mixpad_persist {
            restore_mixpad(&mut studio);
        }

        let mut app = Self {
            render_state,
            studio,
            usage: None,
            eyedropper_hold: false,
            picked_mix: None,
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
            water_level,
            preset_ui: PresetUi {
                store: NamedStore::new(store::presets::list()),
                pending: None,
                previous: None,
            },
            opening: None,
            file_error: String::new(),
            #[cfg(not(target_arch = "wasm32"))]
            file_dialog: file_dialog::FileDialog::new(cc.storage),
            #[cfg(not(target_arch = "wasm32"))]
            overwriting: None,
            #[cfg(target_arch = "wasm32")]
            work_name: NamedStore::new(Vec::new()),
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
            zoom_held_at_fit: false,
            outside_paper: None,
            pending_canvas: DEFAULT_CANVAS,
            screenshot_pending: false,
            shot_watcher: ScreenshotWatcher::new(&screenshots_dir()),
            capture: None,
            dev_mode,
            panels_hidden: false,
            quick_bar_shown,
            mixpad: MixPad::default(),
            mixpad_persist,
            frame_ticks: 0,
            frame_sim_steps: 0,
            main_frame: None,
            popup_was_open: false,
            mixpad_frame: None,
            auto_backup: mixpad_persist,
            backup_job: None,
            backup_found: None,
            window_title: String::new(),
            journal_base: None,
            timelapse: ui::timelapse::TimelapseUi::default(),
            timer: Countdown::new(timer_minutes),
            #[cfg(target_arch = "wasm32")]
            web_files: web_files::WebFiles::default(),
            #[cfg(target_arch = "wasm32")]
            web_draft: web_draft::WebDraft::look(),
            #[cfg(target_arch = "wasm32")]
            web_video: None,
        };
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

    fn recreate_canvas(&mut self, spec: CanvasSpec) {
        self.stop_replay();
        self.studio.recreate_canvas(spec);
        self.abort_stroke();
        self.show_whole_canvas();
        self.reset_hidden_compose_mode();
        self.begin_journal(None);
    }

    /// 乗算で保存した作品を開いた後、選び直せない画面のまま次の絵まで乗算になるのを防ぐ
    fn reset_hidden_compose_mode(&mut self) {
        if !self.dev_mode {
            self.studio.params_mut().compose_mode = params::SimParams::default().compose_mode;
        }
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
        let view = ViewUniform::from(&self.view);
        if self.studio.shows_water() {
            view.with_water_shown(self.water_level.wetness())
        } else {
            view
        }
    }

    fn screen_to_texel(&self, pos: egui::Pos2, rect: egui::Rect) -> egui::Vec2 {
        let t = self.view.screen_to_texel(geom_vec(screen_uv(pos, rect)));
        egui::vec2(t.x, t.y)
    }

    fn texels_off_paper(&self, pos: egui::Pos2, rect: egui::Rect) -> f32 {
        self.view.texels_off_paper(geom_vec(screen_uv(pos, rect)))
    }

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
        self.reset_hidden_compose_mode();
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

    fn handle_help_shortcut(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input()
            || self.palette_ui.color_modal
            || !ctx.input(|i| keys::pressed(i, Action::ToggleHelp))
        {
            return;
        }
        match self.file_modal {
            None if self.modal_open() => {}
            None => self.file_modal = Some(FileModal::Shortcuts),
            Some(FileModal::Shortcuts) => self.file_modal = None,
            Some(_) => {}
        }
    }

    pub(crate) fn modal_open(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.file_dialog.is_open() {
            return true;
        }
        #[cfg(target_arch = "wasm32")]
        if self.web_draft.is_looking() {
            return true;
        }
        self.file_modal.is_some() || self.palette_ui.color_modal
    }

    fn handle_panel_shortcuts(&mut self, ctx: &egui::Context) {
        if !keys_free(self, ctx) || self.studio.is_painting() {
            return;
        }
        let once = |action| ctx.input(|i| keys::pressed_once(i, action));
        if once(Action::Cancel) {
            self.palette_ui.eyedropper = None;
            self.studio.cancel_lasso();
        }
        if once(Action::Dry) {
            self.studio.dry(DryAction::Bake);
        }
        if once(Action::FastForwardToLevel) {
            self.toggle_fast_forward_to_level();
        }
        if once(Action::ShowWater) {
            self.studio.show_water(!self.studio.shows_water());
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
            self.palette_ui.eyedropper = None;
            self.status_msg = None;
        }
    }

    /// `ui()` のパネル描画前に呼ぶ(切り替えが同じフレームで反映されるように)
    fn handle_tool_shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let (i_down, e_down) = ctx.input(|i| {
            (
                !typing && keys::held(i, Action::HoldEyedropper),
                !typing && keys::held(i, Action::HoldErase),
            )
        });

        // キャンバスのクリックで canvas.rs が待機を落とすが、押しっぱなしなら次フレームでここが立て直すので連続で拾える
        if i_down && self.studio.tools().active() == ActiveLayer::Wet {
            self.palette_ui.eyedropper = Some(Eyedropper::Brush);
            self.eyedropper_hold = true;
        } else if self.eyedropper_hold {
            self.palette_ui.eyedropper = None;
            self.eyedropper_hold = false;
        }

        let switched = self.studio.tools().switched_while_erasing();
        if switched {
            ctx.with_plugin(quick_input::QuickInput::unlock_eraser);
        }
        self.studio
            .edit_tools(|t| t.hold_erase(e_down && !switched));
    }

    /// 同一入力での A/B 比較のため、必ず白紙から再生する
    fn start_replay(&mut self, recording: Recording, palette: pigment::Palette) {
        self.clear_canvas();
        self.abort_stroke();
        self.studio.release_cues();
        // 線画レイヤー選択中だと line_target が立ち、splat が線画へ流れる
        if self.studio.tools().active() != ActiveLayer::Wet {
            self.select_layer(ActiveLayer::Wet);
        }
        // 同じ4色の再生で、残してある前の4色を潰さない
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

    /// Player::advance が params.brush_channel を記録値で上書きするため、戻さないと選択顔料が最後のストロークの色へ飛ぶ。
    /// 絵や描画先を替えるときも呼ばないと、記録の続きが新しい絵や線画へ描かれる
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
        for ev in events {
            let waiting = self
                .outside_paper
                .take()
                .filter(|_| ev.phase == PointerPhase::Move);
            match ev.phase {
                PointerPhase::Up => {
                    self.finish_stroke(splats);
                    continue;
                }
                PointerPhase::Down if !rect.contains(ev.pos) => continue,
                PointerPhase::Move if waiting.is_none() => {}
                PointerPhase::Down | PointerPhase::Move => {
                    let start = waiting.unwrap_or(*ev);
                    if !self.touches_paper(&start, ev, rect) {
                        self.outside_paper = Some(*ev);
                        continue;
                    }
                    self.start_stroke(&start, rect);
                    if waiting.is_some() {
                        self.extend_stroke(&start, rect, splats);
                    }
                }
            }
            if self.studio.is_painting() {
                self.extend_stroke(ev, rect, splats);
            }
        }
    }

    fn touches_paper(&self, from: &PointerEvent, to: &PointerEvent, rect: egui::Rect) -> bool {
        const STEP_TEXELS: f32 = 0.5;
        let length = self
            .screen_to_texel(from.pos, rect)
            .to_pos2()
            .distance(self.screen_to_texel(to.pos, rect).to_pos2());
        let steps = (length / STEP_TEXELS).ceil().max(1.0) as u32;
        let base = self.active_base_radius();
        (0..=steps).any(|i| {
            let t = i as f32 / steps as f32;
            let pressure = egui::lerp(from.pressure..=to.pressure, t);
            let radius = self.studio.params().radius_at_base(base, pressure);
            self.texels_off_paper(from.pos.lerp(to.pos, t), rect) <= radius
        })
    }

    /// 記録は params.tool = WetTool の gpu_id を前提に再生するため、流体ストロークだけを対象にする
    fn recordable(&self) -> bool {
        self.studio.tools().tool().wet().is_some()
    }

    fn start_stroke(&mut self, ev: &PointerEvent, rect: egui::Rect) {
        self.dismiss_status_overlay();
        let px = self.screen_to_texel(ev.pos, rect);
        self.studio.begin_stroke([px.x, px.y], ev.pressure);
        self.wet_stroke.begin();
        // 自動補充しないときは前のストロークの残りから始まるので、GPU の最新の値を待つ
        if (self.replay_ui.recorder.is_some() || self.capture.is_some()) && self.recordable() {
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
        self.line_stroke = self
            .line_target()
            .map(|t| LineStroke::new(t, self.studio.params()));
    }

    fn finish_stroke(&mut self, splats: &mut Vec<Splat>) {
        if !self.studio.is_painting() {
            return;
        }
        if let Some(line) = self.line_stroke.take() {
            line.finish(self.studio.params(), splats);
        }
        self.wet_stroke.end();
        if self.recordable() {
            for recorder in self.recorders() {
                recorder.end_stroke();
            }
            if let Some(c) = &self.capture {
                c.stroke_end(&self.studio.brush());
            }
        }
        self.studio.end_stroke();
    }

    fn extend_stroke(&mut self, ev: &PointerEvent, rect: egui::Rect, splats: &mut Vec<Splat>) {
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
        // ブラシ半径や筆圧マッピングを変えても同じストロークを引けるよう、補間前の生の点を記録する
        if self.recordable() {
            for recorder in self.recorders() {
                recorder.add_point(pos, ev.pressure);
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

    fn active_base_radius(&self) -> f32 {
        match self.studio.tools().tool() {
            Tool::Raster { kind, eraser } => {
                self.studio.params().line_radius(kind.line_mode(), eraser)
            }
            Tool::Wet(_) | Tool::Select { .. } | Tool::Flood => self.studio.params().brush_radius,
        }
    }

    fn adjust_active_radius(&mut self, delta: f32) {
        let (r, range) = self.active_radius_mut();
        *r = (*r + delta).clamp(*range.start(), *range.end());
    }

    fn active_radius_mut(&mut self) -> (&mut f32, std::ops::RangeInclusive<f32>) {
        match self.studio.tools().tool() {
            Tool::Raster { kind, eraser } => (
                self.studio
                    .params_mut()
                    .line_radius_mut(kind.line_mode(), eraser),
                params::SimParams::line_radius_range(kind.line_mode(), eraser),
            ),
            Tool::Wet(_) | Tool::Select { .. } | Tool::Flood => (
                &mut self.studio.params_mut().brush_radius,
                1.0..=params::BRUSH_RADIUS_MAX,
            ),
        }
    }

    fn line_target(&self) -> Option<LineLayer> {
        self.studio.tools().line_target()
    }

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
                self.picked_mix = self
                    .studio
                    .pick_to_brush(surface, [texel.x, texel.y], switch);
            }
            Eyedropper::Slot => {
                let view = match surface {
                    Surface::Canvas => self.view_uniform(),
                    Surface::MixPad => ViewUniform::default(),
                };
                let at = screen_uv(pos, rect);
                let on_paper =
                    surface == Surface::MixPad || self.texels_off_paper(pos, rect) == 0.0;
                if on_paper && self.studio.pick_to_slot(surface, &view, [at.x, at.y]) {
                    self.keep_palette_before_edit();
                }
                // 「色をつくる」モーダルから来たので、拾った色を見られるよう開き直す
                self.palette_ui.color_modal = true;
            }
        }
    }

    fn snapshot_name(&self) -> String {
        let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let preset = self.preset_ui.store.name.trim();
        if preset.is_empty() {
            format!("{stamp}.png")
        } else {
            format!("{stamp}_{preset}.png")
        }
    }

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

    /// egui は次フレーム以降に `Event::Screenshot` で結果を返すので、保存は `poll_ui_screenshot` が受け取ってから行う
    fn request_ui_screenshot(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        self.screenshot_pending = true;
        self.status_msg = Some("UI スクショを撮影中…".to_owned());
    }

    /// 外部から「最新の UI」を常に同じパスで読めるよう、上書き保存にする
    fn poll_ui_screenshot(&mut self, ctx: &egui::Context) {
        if !self.screenshot_pending {
            return;
        }
        let Some(image) = usage_log::arrived_screenshot(ctx, false) else {
            return;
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

    fn show_file_error(&mut self, error: String) {
        self.file_error = error;
        self.file_modal = Some(FileModal::FileError);
    }

    fn begin_journal(&mut self, base: Option<PathBuf>) {
        self.studio.start_journal(base.is_some());
        self.set_journal_base(base);
    }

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

    /// 起点の作品を取っておく場所が無いので、記録の無い作品は記録しない
    #[cfg(target_arch = "wasm32")]
    fn begin_journal_from(&mut self, _work_file: &Path) {
        self.stop_journal();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn begin_journal_from(&mut self, work_file: &Path) {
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

    fn resume_journal(&mut self, work_file: &Path, in_work: Option<Vec<u8>>) {
        let canvas = self.studio.canvas_spec();
        let found = in_work
            .map(|bytes| (bytes, None))
            .or_else(|| store::journals::load(work_file));
        let loaded = found.and_then(|(bytes, base)| {
            let (header, _) = journal::read(&bytes).ok()?;
            (header.canvas == canvas).then_some(())?;
            Journal::resume(bytes).ok().map(|j| (j, base))
        });
        match loaded {
            Some((journal, base)) => {
                self.studio.resume_journal(journal);
                self.set_journal_base(base);
            }
            None => self.begin_journal_from(work_file),
        }
    }

    #[doc(hidden)]
    pub fn debug_view(&self) -> ViewUniform {
        self.view_uniform()
    }

    #[doc(hidden)]
    pub fn debug_badge(&self) -> Option<String> {
        self.time_and_water_badge()
    }

    #[doc(hidden)]
    pub fn debug_fast_forward_percent(&self) -> Option<u32> {
        self.studio.fast_forward_to().map(WaterLevel::percent)
    }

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

    pub(crate) fn save_current(&mut self) {
        match self.studio.document().work_file().map(Path::to_owned) {
            Some(file) => self.save_work(&file),
            None => self.ask_save_work(),
        }
    }

    fn handle_file_shortcuts(&mut self, ctx: &egui::Context) {
        if self.modal_open() || self.studio.is_painting() {
            return;
        }
        let pressed = |action| ctx.input(|i| keys::pressed(i, action));
        if pressed(Action::Open) {
            self.ask_open_work();
        } else if pressed(Action::Save) {
            self.save_current();
        } else if pressed(Action::SaveAs) {
            self.ask_save_work();
        }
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
        let file = self.studio.document().work_file().map(Path::to_owned);
        let work = self.export_work_for_backup();
        self.backup_job = Some(std::thread::spawn(move || {
            work.and_then(|work| backup::write(file.as_deref(), &work))
        }));
    }

    fn picture_name(&self) -> String {
        let name = self.studio.document().work_name();
        name.unwrap_or_else(|| backup::UNTITLED.to_owned())
    }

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

    fn backup_on_exit(&mut self) {
        self.finish_backup();
        if !self.auto_backup || !self.studio.document().needs_backup() || !self.studio.has_picture()
        {
            return;
        }
        let file = self.studio.document().work_file();
        match self
            .export_work_for_backup()
            .and_then(|w| backup::write(file, &w))
        {
            Ok(path) => log::info!("終了時のバックアップ: {}", path.display()),
            Err(e) => log::warn!("終了時のバックアップに失敗: {e}"),
        }
    }

    /// 保存済みの作品を黙って上書きしないよう、開いている作品にはせず保存先の候補にだけする
    pub(crate) fn restore_backup(&mut self, info: &BackupInfo) {
        let file = match backup::read(info) {
            Ok(f) => f,
            Err(e) => {
                self.show_file_error(e);
                return;
            }
        };
        if !self.apply_work(file) {
            self.stop_journal();
            return;
        }
        self.begin_journal_from(&info.path);
        self.studio
            .document_mut()
            .restored_from_backup(info.work_file.clone());
        self.status_msg = Some(format!(
            "バックアップから復元:「{}」({})",
            info.name,
            info.time_label()
        ));
    }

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

    fn export_work(&self) -> Result<work::WorkFile, String> {
        self.studio.begin_export_work().wait()
    }

    /// バックアップから戻した絵は、戻した時点から記録し直す
    fn export_work_for_backup(&self) -> Result<work::WorkFile, String> {
        let work = self.export_work()?;
        Ok(work::WorkFile {
            journal: None,
            ..work
        })
    }

    fn show_work(&mut self, path: &Path, file: work::WorkFile) {
        if self.place_work(path, file) {
            self.studio.document_mut().opened(path);
            self.status_msg = Some(format!("読込: {}", self.picture_name()));
        }
    }

    fn place_work(&mut self, path: &Path, mut file: work::WorkFile) -> bool {
        let journal = file.journal.take();
        if !self.apply_work(file) {
            self.stop_journal();
            return false;
        }
        self.resume_journal(path, journal);
        true
    }

    fn apply_work(&mut self, file: work::WorkFile) -> bool {
        self.stop_replay();
        let previous_canvas = self.studio.canvas_spec();
        if let Err(e) = self.studio.import_work(file) {
            self.show_file_error(e);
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

    fn advance_clock(&mut self, ctx: &egui::Context) {
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        if minimized || !takes_input(ctx) {
            self.frame_ticks = 0;
            self.frame_sim_steps = 0;
            return;
        }
        let dt = ctx.input(|i| i.stable_dt);
        // 時計そのものを速めるので、記録も刻み単位のまま残る(再生すると等速で同じ結果になる)
        let fast_forward = self.fast_forward_button
            || self.studio.fast_forward_to().is_some()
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
        let rush = if self.replay_ui.player.is_none() {
            let now = ctx.input(|i| i.time);
            self.studio.rush_ticks(self.steps_per_tick, now)
        } else {
            None
        };
        let ticks = rush.unwrap_or_else(|| self.sim_clock.advance(dt * speed));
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
        #[cfg(target_arch = "wasm32")]
        if self.is_filming() {
            self.poll_web_video();
            return;
        }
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
    fn drop(&mut self) {
        self.set_journal_base(None);
    }
}

impl eframe::App for PaintApp {
    /// eframe 0.35 の Web 版は、タブが隠れている間のテクスチャ更新を捨てる。裏のタブで開くとフォントのテクスチャが
    /// 確保されないまま部分更新が来て panic するので、常に見えている扱いにする(emilk/egui#8228)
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
        storage.set_string("water_level", self.water_level.percent().to_string());
        storage.set_string("quick_bar", self.quick_bar_shown.to_string());
        storage.set_string("timer_minutes", self.timer.minutes().to_string());
        #[cfg(not(target_arch = "wasm32"))]
        self.file_dialog.save_folders(storage);
        if self.mixpad_persist {
            self.save_mixpad();
        }
    }

    fn on_exit(&mut self) {
        self.flush_capture();
        self.usage_end();
        self.backup_on_exit();
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.studio.reload_changed_shaders();
        self.poll_video_export();
        self.studio.pull_brush();
        self.popup_was_open = egui::Popup::is_any_open(ui.ctx());
        self.advance_clock(ui.ctx());

        self.usage_keys(ui.ctx());
        self.handle_undo_shortcuts(ui.ctx());
        self.handle_help_shortcut(ui.ctx());
        self.handle_file_shortcuts(ui.ctx());
        self.poll_backup(ui.ctx());
        self.update_window_title(ui.ctx());

        self.handle_tool_shortcuts(ui.ctx());
        self.handle_panel_shortcuts(ui.ctx());
        self.handle_brush_keys(ui.ctx());
        self.keep_taking_picked_color(ui.ctx());
        self.studio.apply_tools();
        self.show_studio_events();

        if self.shot_watcher.take_request() {
            self.request_ui_screenshot(ui.ctx());
        }
        self.capture_frame(ui.ctx());
        self.poll_ui_screenshot(ui.ctx());
        self.poll_files(frame);

        // 左右・中央パネルより先に show して上端の帯を確保する
        egui::Panel::top("menu_bar").show(ui, |ui| self.menu_bar(ui));

        self.quick_bar(ui);
        if !self.panels_hidden {
            self.side_panels(ui);
        }

        self.error_overlay(ui);

        egui::CentralPanel::default().show(ui, |ui| self.canvas_ui(ui));

        // &mut self を捕捉する closure と ui.ctx() の同時借用を避ける
        let ctx = ui.ctx().clone();
        self.show_studio_events();
        if self.panels_hidden {
            self.status_overlay(&ctx);
        }
        self.file_modals(&ctx);
        #[cfg(target_arch = "wasm32")]
        self.draft_looking_cover(&ctx);
        #[cfg(target_arch = "wasm32")]
        self.poll_draft(&ctx);
        self.color_edit_modal(&ctx);

        self.step_canvases();
        self.show_studio_events();
        self.usage_frame(&ctx);

        ui.ctx().request_repaint();
    }
}

impl PaintApp {
    fn side_panels(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("tools")
            // 足りないとレイヤーを替えたときにパネルが広がり、キャンバスがずれる
            .min_size(300.0)
            .show(ui, |ui| {
                // スクロール域より先に確保しないと、スクロール域が残りの高さを取り切って下端の帯に重なる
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
                egui::Panel::bottom("view").show(ui, |ui| self.view_panel(ui));
                self.dry_controls(ui);
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| self.wet_palette_panel(ui));
            });
    }
}
