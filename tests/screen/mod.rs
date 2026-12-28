use crate::common::*;
use eframe::egui;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, wgpu::WgpuTestRenderer};
use kasaneiro::app::PaintApp;
use kasaneiro::app::file_dialog::{Answer, AskFile, FileQuestion};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::task::Poll;

pub(crate) const YELLOW_SLOT: &str = "塗る色 1:";
pub(crate) const BLUE_SLOT: &str = "塗る色 2:";
pub(crate) const A6: &str = "A6 縦(768×1088 → 1152×1632)";

#[derive(Clone, Default)]
pub(crate) struct FakeDialog {
    questions: Rc<RefCell<Vec<FileQuestion>>>,
    answers: Rc<RefCell<VecDeque<PathBuf>>>,
    pub(crate) stays_open: Rc<Cell<bool>>,
}

impl FakeDialog {
    pub(crate) fn will_pick(&self, path: &Path) {
        self.answers.borrow_mut().push_back(path.to_owned());
    }

    pub(crate) fn take_question(&self) -> FileQuestion {
        assert!(self.was_asked(), "ファイル選択を開いていない");
        self.questions.borrow_mut().pop().unwrap()
    }

    pub(crate) fn was_asked(&self) -> bool {
        !self.questions.borrow().is_empty()
    }
}

impl AskFile for FakeDialog {
    fn ask(&mut self, question: &FileQuestion, _window: &eframe::Frame) -> Answer {
        self.questions.borrow_mut().push(question.clone());
        let dialog = self.clone();
        Box::pin(std::future::poll_fn(move |_| {
            if dialog.stays_open.get() {
                return Poll::Pending;
            }
            Poll::Ready(dialog.answers.borrow_mut().pop_front())
        }))
    }
}

pub(crate) fn app() -> Harness<'static, PaintApp> {
    app_with_dialog().0
}

pub(crate) fn app_with_dialog() -> (Harness<'static, PaintApp>, FakeDialog) {
    let dialog = FakeDialog::default();
    let system = Box::new(dialog.clone());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1100.0, 780.0))
        // 既定の 0.25 秒/フレームでは、ダブルクリックの判定(0.3 秒)を超える
        .with_step_dt(1.0 / 60.0)
        .renderer(WgpuTestRenderer::from_render_state(render_state_on(
            crate::gpu(),
        )))
        .build_eframe(|cc| PaintApp::new(cc).with_file_dialog(system));
    frames(&mut harness, 3);
    (harness, dialog)
}

pub(crate) fn frame(harness: &mut Harness<'_, PaintApp>) {
    harness.step();
    wait_for(crate::gpu());
}

/// 常時再描画するアプリなので、収束を待つ run() は使えない
pub(crate) fn frames(harness: &mut Harness<'_, PaintApp>, n: usize) {
    for _ in 0..n {
        frame(harness);
    }
    harness.render().expect("描画");
}

pub(crate) fn canvas_rect(harness: &Harness<'_, PaintApp>) -> egui::Rect {
    harness.get_by_label("キャンバス").rect()
}

pub(crate) fn click_in_panel(harness: &mut Harness<'_, PaintApp>, name: &str) {
    harness.get_by_label(name).scroll_to_me();
    // スクロールは次のフレームで効くので、進めてから位置を引き直す
    frames(harness, 30);
    harness.get_by_label(name).click();
}

pub(crate) fn mixpad_rect(harness: &Harness<'_, PaintApp>) -> egui::Rect {
    harness.get_by_label("混色皿の紙").rect()
}

pub(crate) fn mouse_drag(harness: &mut Harness<'_, PaintApp>, u0: f32, u1: f32, v: f32) {
    let rect = canvas_rect(harness);
    mouse_drag_in(harness, rect, u0, u1, v);
}

pub(crate) fn mouse_drag_in(
    harness: &mut Harness<'_, PaintApp>,
    rect: egui::Rect,
    u0: f32,
    u1: f32,
    v: f32,
) {
    let at = |u: f32| rect.lerp_inside(egui::vec2(u, v));
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    harness.event(egui::Event::PointerMoved(at(u0)));
    harness.event(button(at(u0), true));
    frame(harness);
    for i in 1..=20 {
        let u = u0 + (u1 - u0) * i as f32 / 20.0;
        harness.event(egui::Event::PointerMoved(at(u)));
        frame(harness);
    }
    harness.event(button(at(u1), false));
    frame(harness);
}

pub(crate) fn pen_path(harness: &mut Harness<'_, PaintApp>, path: &[(f32, f32)], force: f32) {
    let rect = canvas_rect(harness);
    let touch = |(u, v): (f32, f32), phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos: rect.lerp_inside(egui::vec2(u, v)),
        force: Some(force),
    };
    harness.event(touch(path[0], egui::TouchPhase::Start));
    frame(harness);
    for pair in path.windows(2) {
        for i in 1..=10 {
            let t = i as f32 / 10.0;
            let (a, b) = (pair[0], pair[1]);
            let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            harness.event(touch(p, egui::TouchPhase::Move));
            frame(harness);
        }
    }
    harness.event(touch(*path.last().unwrap(), egui::TouchPhase::End));
    frame(harness);
}

pub(crate) fn hover_at(harness: &mut Harness<'_, PaintApp>, rect: egui::Rect, u: f32, v: f32) {
    let pos = rect.lerp_inside(egui::vec2(u, v));
    harness.event(egui::Event::PointerMoved(pos));
    frames(harness, 2);
}

pub(crate) fn canvas_brush_radius(rect: egui::Rect) -> f32 {
    16.0 * rect.width() / 512.0
}

pub(crate) fn is_blue(c: [f32; 3]) -> bool {
    (190.0..260.0).contains(&hsv(c).0) && hsv(c).1 > 0.25
}

pub(crate) fn is_colorless(c: [f32; 3]) -> bool {
    hsv(c).1 < 0.12
}

const DARKER_THAN_BLANK_PAPER: f32 = 0.9;

pub(crate) fn is_thin_track(c: [f32; 3]) -> bool {
    is_colorless(c) && lightness(c) < DARKER_THAN_BLANK_PAPER
}

pub(crate) fn work_files(name: &str) -> [PathBuf; 3] {
    let works = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("works");
    [
        works.join(format!("{name}.kasane")),
        works.join("rec").join(format!("{name}.rec")),
        works.join("rec").join(format!("{name}.base")),
    ]
}

pub(crate) fn remove_work_files(name: &str) {
    for path in work_files(name) {
        let _ = std::fs::remove_file(path);
    }
}

pub(crate) fn temp_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

pub(crate) fn click_menu(harness: &mut Harness<'_, PaintApp>, item: &str) {
    harness.get_by_label("ファイル").click();
    frames(harness, 3);
    harness.get_by_label_contains(item).click();
    frames(harness, 3);
}

pub(crate) fn press_ctrl_s(harness: &mut Harness<'_, PaintApp>) {
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    frames(harness, 3);
}

pub(crate) fn save_work_as(harness: &mut Harness<'_, PaintApp>, dialog: &FakeDialog, path: &Path) {
    dialog.will_pick(path);
    click_menu(harness, "名前を付けて保存…");
    dialog.take_question();
}

pub(crate) fn open_work(harness: &mut Harness<'_, PaintApp>, dialog: &FakeDialog, path: &Path) {
    dialog.will_pick(path);
    click_menu(harness, "開く…");
    dialog.take_question();
    if let Some(confirm) = harness.query_by_label("破棄して開く") {
        confirm.click();
        frames(harness, 3);
    }
}

pub(crate) fn outside_records(name: &str) -> Vec<PathBuf> {
    let rec = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("works/rec");
    let prefix = format!("{name}@");
    std::fs::read_dir(rec)
        .map(|files| files.filter_map(|f| Some(f.ok()?.path())).collect())
        .unwrap_or_else(|_| Vec::new())
        .into_iter()
        .filter(|f| {
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with(&prefix)
        })
        .collect()
}

pub(crate) fn remove_outside_records(name: &str) {
    for path in outside_records(name) {
        let _ = std::fs::remove_file(path);
    }
}

pub(crate) fn cursor_band_points(
    rect: egui::Rect,
    at: (f32, f32),
    brush_radius: f32,
    turns_clockwise_from_top: &[f32],
) -> Vec<(f32, f32)> {
    let radius = (brush_radius + 6.0).max(15.0);
    turns_clockwise_from_top
        .iter()
        .map(|t| {
            let d = radius * egui::Vec2::angled((t - 0.25) * std::f32::consts::TAU) / rect.size();
            (at.0 + d.x, at.1 + d.y)
        })
        .collect()
}

/// 右下はマウスの矢印に隠れる
pub(crate) const AROUND: [f32; 4] = [0.125, 0.5, 0.625, 0.875];

pub(crate) fn gauge_points_left_to_right() -> Vec<(f32, f32)> {
    (0..20).map(|i| ((i as f32 + 0.5) / 20.0, 0.5)).collect()
}

pub(crate) fn filled(colors: &[[f32; 3]]) -> usize {
    colors.iter().filter(|c| hsv(**c).1 > 0.25).count()
}

pub(crate) fn replace_default_canvas(harness: &mut Harness<'_, PaintApp>, preset: &str) {
    harness.get_by_label("ファイル").click();
    frames(harness, 2);
    harness.get_by_label("新規キャンバス…").click();
    frames(harness, 2);
    harness.get_by_value("正方形 512(512×512)").click();
    frames(harness, 2);
    harness.get_by_label(preset).click();
    frames(harness, 2);
    harness.get_by_label("作成する").click();
    frames(harness, 3);
}
