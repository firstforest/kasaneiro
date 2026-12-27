mod common;

use common::*;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, wgpu::WgpuTestRenderer};
use kasaneiro::app::PaintApp;
use kasaneiro::app::file_dialog::{Answer, AskFile, FileKind, FileQuestion, Purpose};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::Poll;

const HANSA_YELLOW: &str = "塗る色 1:";
const PHTHALO_BLUE: &str = "塗る色 2:";

#[derive(Clone, Default)]
struct FakeDialog {
    questions: Rc<RefCell<Vec<FileQuestion>>>,
    answers: Rc<RefCell<VecDeque<PathBuf>>>,
    stays_open: Rc<Cell<bool>>,
}

impl FakeDialog {
    fn will_pick(&self, path: &Path) {
        self.answers.borrow_mut().push_back(path.to_owned());
    }

    fn take_question(&self) -> FileQuestion {
        let question = self.questions.borrow_mut().pop();
        question.expect("ファイル選択を開いていない")
    }

    fn was_asked(&self) -> bool {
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

fn app() -> Harness<'static, PaintApp> {
    app_with_dialog().0
}

fn app_with_dialog() -> (Harness<'static, PaintApp>, FakeDialog) {
    let dialog = FakeDialog::default();
    let system = Box::new(dialog.clone());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1100.0, 780.0))
        // 既定の 0.25 秒/フレームでは、ダブルクリックの判定(0.3 秒)を超える
        .with_step_dt(1.0 / 60.0)
        .renderer(WgpuTestRenderer::from_render_state(render_state()))
        .build_eframe(|cc| PaintApp::new(cc).with_file_dialog(system));
    frames(&mut harness, 3);
    (harness, dialog)
}

fn frame(harness: &mut Harness<'_, PaintApp>) {
    harness.step();
    wait_for_gpu();
}

/// 常時再描画するアプリなので、収束を待つ run() は使えない
fn frames(harness: &mut Harness<'_, PaintApp>, n: usize) {
    for _ in 0..n {
        frame(harness);
    }
    harness.render().expect("描画");
}

fn canvas_rect(harness: &Harness<'_, PaintApp>) -> egui::Rect {
    harness.get_by_label("キャンバス").rect()
}

fn click_in_panel(harness: &mut Harness<'_, PaintApp>, name: &str) {
    harness.get_by_label(name).scroll_to_me();
    // スクロールは次のフレームで効くので、進めてから位置を引き直す
    frames(harness, 30);
    harness.get_by_label(name).click();
}

fn mixpad_rect(harness: &Harness<'_, PaintApp>) -> egui::Rect {
    harness.get_by_label("混色皿の紙").rect()
}

fn canvas_color(
    harness: &mut Harness<'_, PaintApp>,
    name: &str,
    at: &[(f32, f32)],
) -> Vec<[f32; 3]> {
    let rect = canvas_rect(harness);
    rect_color(harness, rect, name, at)
}

fn rect_color(
    harness: &mut Harness<'_, PaintApp>,
    rect: egui::Rect,
    name: &str,
    at: &[(f32, f32)],
) -> Vec<[f32; 3]> {
    let ppp = harness.ctx.pixels_per_point();
    let shot = harness.render().expect("描画");
    let png = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("e2e")
        .join(format!("ui-{name}.png"));
    std::fs::create_dir_all(png.parent().unwrap()).unwrap();
    shot.save(&png).unwrap();
    at.iter()
        .map(|&(u, v)| {
            let p = rect.lerp_inside(egui::vec2(u, v)) * ppp;
            let px = shot.get_pixel(p.x as u32, p.y as u32);
            [0, 1, 2].map(|c| px[c] as f32 / 255.0)
        })
        .collect()
}

fn mouse_drag(harness: &mut Harness<'_, PaintApp>, u0: f32, u1: f32, v: f32) {
    let rect = canvas_rect(harness);
    mouse_drag_in(harness, rect, u0, u1, v);
}

fn mouse_drag_in(harness: &mut Harness<'_, PaintApp>, rect: egui::Rect, u0: f32, u1: f32, v: f32) {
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

fn pen_stroke(harness: &mut Harness<'_, PaintApp>, u0: f32, u1: f32, v: f32, force: f32) {
    let rect = canvas_rect(harness);
    let touch = |u: f32, phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos: rect.lerp_inside(egui::vec2(u, v)),
        force: Some(force),
    };
    harness.event(touch(u0, egui::TouchPhase::Start));
    frame(harness);
    for i in 1..=20 {
        let u = u0 + (u1 - u0) * i as f32 / 20.0;
        harness.event(touch(u, egui::TouchPhase::Move));
        frame(harness);
    }
    harness.event(touch(u1, egui::TouchPhase::End));
    frame(harness);
}

#[test]
fn painting_sends_cues() {
    use cue::{Cue, CueTool, DryAction};
    let Ok(receiver) = cue_link::Receiver::bind(
        cue_link::DEFAULT_PORT,
        std::time::Duration::from_millis(100),
    ) else {
        eprintln!("ポートが使用中なので飛ばします");
        return;
    };
    let received = || -> Vec<Cue> {
        std::iter::from_fn(|| receiver.recv())
            .map(|c| c.expect("読める合図"))
            .collect()
    };
    let mut harness = app();
    harness.get_by_label("🎵 かさねおとへ送る").click();
    frames(&mut harness, 2);
    harness.get_by_label_contains("塗る色 1").click();
    frames(&mut harness, 10);
    pen_stroke(&mut harness, 0.25, 0.75, 0.5, 0.6);
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 3);

    let cues = received();
    let find = |f: &dyn Fn(&Cue) -> bool| {
        cues.iter()
            .position(f)
            .unwrap_or_else(|| panic!("届いていない: {cues:?}"))
    };
    let color = find(&|c| matches!(c, Cue::Brush(t) if t.color.is_some()));
    let begin = find(&|c| {
        matches!(c, Cue::StrokeBegin { tool: CueTool::Paint, x, y, .. }
            if (x - 0.25).abs() < 0.02 && (y - 0.5).abs() < 0.02)
    });
    let moving = find(&|c| {
        matches!(c, Cue::StrokeMove { speed, pressure, .. }
            if *speed > 0.1 && (pressure - 0.6).abs() < 0.01)
    });
    let end =
        find(&|c| matches!(c, Cue::StrokeEnd { distance, .. } if (distance - 0.5).abs() < 0.03));
    let dry = find(&|c| {
        *c == Cue::Dry {
            action: DryAction::Bake,
        }
    });
    assert!(color < begin && begin < moving && moving < end && end < dry);
    let Cue::Brush(tone) = cues[color] else {
        unreachable!()
    };
    let layer = |cues: &[Cue]| {
        cues.iter().rev().find_map(|c| {
            if let Cue::Layer {
                index: 0,
                color,
                strength,
            } = c
            {
                Some((color.unwrap().h, *strength))
            } else {
                None
            }
        })
    };
    let (hue, strength) = layer(&cues).expect("乾いた層が届く");
    assert!((hue - tone.color.unwrap().h).abs() < 0.05 && strength == 1.0);

    harness.get_by_label("🎵 かさねおとへ送る").click();
    frames(&mut harness, 2);
    received();
    pen_stroke(&mut harness, 0.25, 0.75, 0.3, 0.6);
    assert_eq!(received(), []);
}

#[test]
fn shortcuts_help_opens_from_menu_and_f1() {
    let mut harness = app();
    let open = |h: &Harness<'_, PaintApp>| h.query_by_label("操作説明").is_some();
    assert!(!open(&harness));

    harness.get_by_label("ヘルプ").click();
    frames(&mut harness, 2);
    harness.get_by_label_contains("操作説明…").click();
    // 表の列幅が決まってモーダルの大きさが落ち着くまで待つ(待たないと「閉じる」の位置が古い)
    frames(&mut harness, 10);
    assert!(open(&harness), "メニューから開かない");
    for section in keymap::SECTIONS {
        assert!(
            harness.query_all_by_label(section.title).count() > 0,
            "{} が出ていない",
            section.title
        );
    }
    std::fs::create_dir_all("target/tmp/e2e").unwrap();
    harness
        .render()
        .unwrap()
        .save("target/tmp/e2e/ui-shortcuts.png")
        .unwrap();
    harness.get_by_label("閉じる").click();
    frames(&mut harness, 30);
    assert!(!open(&harness), "閉じない");

    harness.key_press(egui::Key::F1);
    frames(&mut harness, 2);
    assert!(open(&harness), "F1 で開かない");
    harness.key_press(egui::Key::F1);
    frames(&mut harness, 30);
    assert!(!open(&harness), "F1 で閉じない");
}

#[test]
fn mouse_drag_paints_on_canvas() {
    let mut harness = app();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    let colors = canvas_color(&mut harness, "mouse", &[(0.5, 0.5), (0.5, 0.15)]);
    let (stroke, away) = (colors[0], colors[1]);
    let (h, s, _) = hsv(stroke);
    assert!(
        (170.0..260.0).contains(&h) && s > 0.15,
        "線の上が青くない: {stroke:?} {:?}",
        hsv(stroke)
    );
    assert!(
        lightness(away) > 0.9,
        "線から離れた場所まで色が付いた: {away:?}"
    );
}

#[test]
fn brush_load_controls_density() {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.2);
    harness.get_by_label("水").click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.5);
    harness.get_by_label("洗う").click();
    harness.get_by_label("水").click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.8);
    frames(&mut harness, 60);
    let colors = canvas_color(
        &mut harness,
        "density",
        &[(0.5, 0.2), (0.5, 0.5), (0.5, 0.8)],
    );
    let ink = |c: [f32; 3]| 1.0 - lightness(c);
    let ctx = format!(
        "濃 {:?} / 薄 {:?} / 水 {:?}",
        colors[0], colors[1], colors[2]
    );
    assert!(
        ink(colors[0]) > ink(colors[1]) + 0.03,
        "水で薄まっていない: {ctx}"
    );
    assert!(
        ink(colors[1]) > ink(colors[2]) + 0.03,
        "薄めた線が水の線と変わらない: {ctx}"
    );
    assert!(
        hsv(colors[2]).1 < 0.1,
        "洗って水だけにした筆で色が乗った: {ctx}"
    );
}

#[test]
fn swatch_mixes_and_shift_switches() {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(HANSA_YELLOW).click();
    harness
        .get_by_label_contains(PHTHALO_BLUE)
        .click_modifiers(egui::Modifiers::SHIFT);
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.3);
    harness.get_by_label_contains(HANSA_YELLOW).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.7);
    frames(&mut harness, 60);
    let colors = canvas_color(&mut harness, "switch-mix", &[(0.5, 0.3), (0.5, 0.7)]);
    let (switched, mixed) = (hsv(colors[0]), hsv(colors[1]));
    let ctx = format!(
        "持ち替え {:?} {switched:?} / 足す {:?} {mixed:?}",
        colors[0], colors[1]
    );
    assert!(
        (190.0..260.0).contains(&switched.0) && switched.1 > 0.15,
        "持ち替えた筆に前の黄が残っている: {ctx}"
    );
    assert!(
        mixed.0 < switched.0 - 15.0 && mixed.1 > 0.15,
        "足した黄が混ざっていない: {ctx}"
    );
}

#[test]
fn eyedropper_copies_pigment_to_brush() {
    let mut harness = app();
    harness.get_by_label_contains(HANSA_YELLOW).click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.2);
    frames(&mut harness, 30);

    harness.get_by_label("洗う").click();
    let rect = canvas_rect(&harness);
    eyedropper_click(&mut harness, rect, (0.5, 0.2), egui::Modifiers::NONE);
    mouse_drag(&mut harness, 0.2, 0.8, 0.5);

    harness
        .get_by_label_contains(HANSA_YELLOW)
        .click_modifiers(egui::Modifiers::SHIFT);
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.8);
    frames(&mut harness, 60);

    let colors = canvas_color(
        &mut harness,
        "eyedropper",
        &[(0.5, 0.2), (0.5, 0.5), (0.5, 0.8)],
    );
    let (source, picked, yellow) = (hsv(colors[0]), hsv(colors[1]), hsv(colors[2]));
    let ctx = format!(
        "元 {:?} {source:?} / 拾った筆 {:?} {picked:?} / 黄 {:?} {yellow:?}",
        colors[0], colors[1], colors[2]
    );
    assert!(picked.1 > 0.15, "スポイトの筆で色が乗らない: {ctx}");
    assert!(
        (picked.0 - source.0).abs() < 20.0,
        "拾った筆の色相が元の所と違う: {ctx}"
    );
    assert!(
        (30.0..75.0).contains(&yellow.0) && yellow.1 > 0.15,
        "スポイトの後に黄スウォッチが黄で塗れない(パレットが変わった?): {ctx}"
    );
}

fn eyedropper_click(
    harness: &mut Harness<'_, PaintApp>,
    rect: egui::Rect,
    uv: (f32, f32),
    modifiers: egui::Modifiers,
) {
    harness.get_by_label("💧 スポイト").click();
    frames(harness, 2);
    let at = rect.lerp_inside(egui::vec2(uv.0, uv.1));
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    harness.event(egui::Event::PointerMoved(at));
    harness.event_modifiers(button(true), modifiers);
    frame(harness);
    harness.event(button(false));
    frames(harness, 2);
}

#[test]
fn eyedropper_adds_and_shift_switches() {
    let mut harness = app();
    harness
        .get_by_label_contains(PHTHALO_BLUE)
        .click_modifiers(egui::Modifiers::SHIFT);
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.2);
    frames(&mut harness, 30);
    let rect = canvas_rect(&harness);

    harness
        .get_by_label_contains(HANSA_YELLOW)
        .click_modifiers(egui::Modifiers::SHIFT);
    eyedropper_click(&mut harness, rect, (0.5, 0.2), egui::Modifiers::NONE);
    mouse_drag(&mut harness, 0.2, 0.8, 0.5);

    harness
        .get_by_label_contains(HANSA_YELLOW)
        .click_modifiers(egui::Modifiers::SHIFT);
    eyedropper_click(&mut harness, rect, (0.5, 0.2), egui::Modifiers::SHIFT);
    mouse_drag(&mut harness, 0.2, 0.8, 0.8);
    frames(&mut harness, 60);

    let colors = canvas_color(
        &mut harness,
        "eyedropper-add",
        &[(0.5, 0.2), (0.5, 0.5), (0.5, 0.8)],
    );
    let (source, added, switched) = (hsv(colors[0]), hsv(colors[1]), hsv(colors[2]));
    let ctx = format!(
        "元の青 {:?} {source:?} / 足した筆 {:?} {added:?} / 持ち替えた筆 {:?} {switched:?}",
        colors[0], colors[1], colors[2]
    );
    assert!(
        added.1 > 0.15 && switched.1 > 0.15,
        "スポイトの筆で色が乗らない: {ctx}"
    );
    assert!(
        (switched.0 - source.0).abs() < 20.0,
        "持ち替えた筆の色相が元の青と違う(黄が残った?): {ctx}"
    );
    assert!(
        (60.0..source.0 - 20.0).contains(&added.0),
        "足した筆が黄と青の混ざった色になっていない: {ctx}"
    );
}

#[test]
fn mixpad_mixes_and_eyedropper_picks() {
    let mut harness = app();
    let pad = mixpad_rect(&harness);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(HANSA_YELLOW).click();
    frames(&mut harness, 2);
    mouse_drag_in(&mut harness, pad, 0.2, 0.8, 0.5);
    harness.get_by_label("水").click();
    harness
        .get_by_label_contains(PHTHALO_BLUE)
        .click_modifiers(egui::Modifiers::SHIFT);
    frames(&mut harness, 2);
    mouse_drag_in(&mut harness, pad, 0.2, 0.8, 0.5);
    frames(&mut harness, 30);
    let blank = canvas_color(&mut harness, "mixpad-canvas-blank", &[(0.5, 0.5)]);
    assert!(
        hsv(blank[0]).1 < 0.1,
        "皿に塗った色がキャンバスに乗った: {:?}",
        blank[0]
    );
    let dish = rect_color(&mut harness, pad, "mixpad", &[(0.5, 0.5)]);

    harness.get_by_label("洗う").click();
    let pad = mixpad_rect(&harness);
    eyedropper_click(&mut harness, pad, (0.5, 0.5), egui::Modifiers::NONE);
    mouse_drag(&mut harness, 0.2, 0.8, 0.5);
    frames(&mut harness, 60);

    let colors = canvas_color(&mut harness, "mixpad-picked", &[(0.5, 0.5)]);
    let (dish_hsv, picked) = (hsv(dish[0]), hsv(colors[0]));
    let ctx = format!(
        "皿 {:?} {dish_hsv:?} / 拾った筆 {:?} {picked:?}",
        dish[0], colors[0]
    );
    assert!(
        (55.0..190.0).contains(&dish_hsv.0) && dish_hsv.1 > 0.15,
        "皿の中で黄と青が緑に混ざっていない: {ctx}"
    );
    assert!(picked.1 > 0.15, "皿から拾った筆で色が乗らない: {ctx}");
    assert!(
        (picked.0 - dish_hsv.0).abs() < 25.0,
        "皿から拾った筆の色相が皿と違う: {ctx}"
    );
}

#[test]
fn pen_pressure_changes_line_width() {
    let mut harness = app();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    pen_stroke(&mut harness, 0.2, 0.8, 0.3, 1.0);
    frames(&mut harness, 5);
    pen_stroke(&mut harness, 0.2, 0.8, 0.7, 0.15);
    frames(&mut harness, 60);
    // 強い線の幅の内側で、弱い線の外側。中心の濃さは混ざりムラ(mix_mottle)で揺れるので比べない
    let colors = canvas_color(&mut harness, "pen", &[(0.5, 0.33), (0.5, 0.73)]);
    let ink = |c: [f32; 3]| 1.0 - lightness(c);
    assert!(
        ink(colors[0]) > ink(colors[1]) + 0.1,
        "筆圧の差が線の太さに出ていない: 強={:?} 弱={:?}",
        colors[0],
        colors[1]
    );
}

/// winit は、ペンが離れる直前にまとめて届いた位置を筆圧 0(`force: None`)で送る
#[test]
fn pen_lift_without_force_does_not_fatten_tail() {
    let mut harness = app();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    let rect = canvas_rect(&harness);
    let touch = |u: f32, phase, force| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos: rect.lerp_inside(egui::vec2(u, 0.5)),
        force,
    };
    harness.event(touch(0.2, egui::TouchPhase::Start, Some(0.15)));
    frame(&mut harness);
    for i in 1..=10 {
        let u = 0.2 + 0.04 * i as f32;
        harness.event(touch(u, egui::TouchPhase::Move, Some(0.15)));
        frame(&mut harness);
    }
    for u in [0.65, 0.7, 0.75, 0.8] {
        harness.event(touch(u, egui::TouchPhase::Move, None));
        frame(&mut harness);
    }
    harness.event(touch(0.8, egui::TouchPhase::End, None));
    frame(&mut harness);
    frames(&mut harness, 60);
    let colors = canvas_color(&mut harness, "pen-lift", &[(0.4, 0.53), (0.72, 0.53)]);
    let ink = |c: [f32; 3]| 1.0 - lightness(c);
    assert!(
        ink(colors[1]) < ink(colors[0]) + 0.05,
        "ペンを離した所が太くなっている: 胴={:?} 末尾={:?}",
        colors[0],
        colors[1]
    );
}

#[test]
fn tool_button_switches_tool() {
    let mut harness = app();
    let shown = |h: &Harness<'_, PaintApp>, name| h.query_all_by_label(name).count() > 0;
    harness.get_by_label("🔧 開発モード").click();
    frames(&mut harness, 2);
    assert!(shown(&harness, "筆の含み") && !shown(&harness, "削りの強さ"));
    harness.get_by_label("削り").click();
    frames(&mut harness, 2);
    assert!(shown(&harness, "削りの強さ") && !shown(&harness, "筆の含み"));
}

const GLAZE: &str = "グレーズ(内側から光る)";
const MULTIPLY: &str = "乗算(重ねて暗く)";

#[test]
fn watercolor_panel_shows_only_size_outside_dev_mode() {
    let mut harness = app();
    let shown = |h: &Harness<'_, PaintApp>, name| h.query_all_by_label(name).count() > 0;
    let tuning = [
        ("塗る", "水量"),
        ("塗る", "筆の勢い"),
        ("塗る", "筆を下ろすたびに含み直す"),
        ("塗る", "筆の含み"),
        ("塗る", "太さと含み"),
        ("塗る", "穂先の大きさ"),
        ("塗る", "下の色を溶かす"),
        ("削り", "削りの強さ"),
        ("削り", "押さえて吸う"),
        ("吸い取り", "吸い取りの強さ"),
    ];
    for dev_mode in [false, true] {
        for tool in ["塗る", "削り", "吸い取り"] {
            match tool {
                "塗る" => harness.get_by_label("水").click(),
                other => harness.get_by_label(other).click(),
            }
            frames(&mut harness, 2);
            assert!(shown(&harness, "太さ"), "{tool}");
            for (_, name) in tuning.iter().filter(|(t, _)| *t == tool) {
                assert_eq!(shown(&harness, name), dev_mode, "{tool}: {name}");
            }
        }
        for name in ["筆の状態", "穂先の水", "腹の顔料"] {
            assert!(!shown(&harness, name), "{name}");
        }
        for name in [GLAZE, MULTIPLY] {
            assert_eq!(shown(&harness, name), dev_mode, "{name}");
        }
        harness.get_by_label("🔧 開発モード").click();
        frames(&mut harness, 3);
    }
}

#[test]
fn new_picture_outside_dev_mode_returns_to_glaze() {
    let is_glaze = |h: &Harness<'_, PaintApp>| {
        h.get_by_label(GLAZE).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    let toggle_dev_mode = |h: &mut Harness<'_, PaintApp>| {
        h.get_by_label("🔧 開発モード").click();
        frames(h, 3);
    };
    for (menu, button) in [("新規キャンバス…", "作成する"), ("全部消す…", "全部消す")]
    {
        for dev_mode in [false, true] {
            let mut harness = app();
            toggle_dev_mode(&mut harness);
            assert!(is_glaze(&harness), "既定がグレーズでない");
            harness.get_by_label(MULTIPLY).click();
            frames(&mut harness, 2);
            assert!(!is_glaze(&harness));
            if !dev_mode {
                toggle_dev_mode(&mut harness);
            }
            harness.get_by_label("ファイル").click();
            frames(&mut harness, 2);
            harness.get_by_label(menu).click();
            frames(&mut harness, 2);
            harness
                .get_by_role_and_label(egui::accesskit::Role::Button, button)
                .click();
            frames(&mut harness, 5);
            if !dev_mode {
                toggle_dev_mode(&mut harness);
            }
            assert_eq!(
                is_glaze(&harness),
                !dev_mode,
                "{menu} 開発モード={dev_mode}"
            );
        }
    }
}

#[test]
fn palette_list_opens_from_heading() {
    let mut harness = app();
    let shown = |h: &Harness<'_, PaintApp>| {
        ["パレット名", "読込: default", "既定のパレットに戻す"]
            .map(|name| h.query_by_label(name).is_some())
    };
    let canvas = canvas_rect(&harness);
    assert_eq!(shown(&harness), [false; 3]);
    assert!(harness.query_by_label("前の4色に戻す").is_some());
    click_in_panel(&mut harness, PALETTE_LIST);
    frames(&mut harness, 60);
    assert_eq!(shown(&harness), [true; 3]);
    assert_eq!(canvas_rect(&harness), canvas, "開くとキャンバスが動く");
    let ppp = harness.ctx.pixels_per_point();
    let view_panel = harness.get_by_label("全体表示に戻す").rect().top();
    let first = harness.get_by_label("読込: default").rect();
    assert!(
        first.bottom() < view_panel,
        "開いた中身が見えない: {:?}",
        first / ppp
    );
    click_in_panel(&mut harness, PALETTE_LIST);
    frames(&mut harness, 30);
    assert_eq!(shown(&harness), [false; 3]);
    assert_eq!(canvas_rect(&harness), canvas, "畳むとキャンバスが動く");
}

#[test]
fn palette_list_shows_state_only_while_open() {
    let mut harness = app();
    click_in_panel(&mut harness, PALETTE_LIST);
    frames(&mut harness, 30);
    let canvas = canvas_rect(&harness);
    click_in_panel(&mut harness, "読込: favorite-vivid");
    frames(&mut harness, 3);
    assert!(harness.query_by_label("保存済み").is_some());
    click_in_panel(&mut harness, "ライブラリの色: カドミウムレッド");
    frames(&mut harness, 3);
    assert!(harness.query_by_label("変更あり").is_some());
    assert_eq!(canvas_rect(&harness), canvas);
    click_in_panel(&mut harness, PALETTE_LIST);
    frames(&mut harness, 30);
    assert!(harness.query_by_label("変更あり").is_none());
}

#[test]
fn long_palette_name_does_not_widen_panel() {
    let name = "とても長い名前のパレット".repeat(4);
    let palettes = PathBuf::from("assets/palettes");
    let file = palettes.join(format!("{name}.json"));
    std::fs::copy(palettes.join("favorite-vivid.json"), &file).unwrap();
    let mut harness = app();
    std::fs::remove_file(&file).unwrap();
    let canvas = canvas_rect(&harness);
    click_in_panel(&mut harness, PALETTE_LIST);
    frames(&mut harness, 30);
    let load = harness.get_by_label(&format!("読込: {name}")).rect();
    let menu = harness.get_by_label(&format!("操作: {name}")).rect();
    assert!(load.right() < menu.left() && (load.center().y - menu.center().y).abs() < 2.0);
    assert_eq!(canvas_rect(&harness), canvas);
}

const PALETTE_LIST: &str = "パレット(4色一式)";

#[test]
fn color_edit_button_opens_modal_for_selected_slot() {
    let mut harness = app();
    let swatch = harness.get_by_label_contains("塗る色 3:").rect().center();
    harness.event(egui::Event::PointerMoved(swatch));
    frame(&mut harness);
    for pressed in [true, false, true, false] {
        harness.event(egui::Event::PointerButton {
            pos: swatch,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        frame(&mut harness);
    }
    frames(&mut harness, 2);
    assert!(
        harness.query_by_label("色をつくる").is_none(),
        "スウォッチの連打でモーダルが開いた"
    );

    harness.get_by_label("色をつくる(#3)…").click();
    frames(&mut harness, 2);
    assert!(
        harness.query_by_label("色をつくる").is_some(),
        "モーダルが開かない"
    );
    assert!(
        harness.query_by_label("#3").is_some(),
        "編集対象が #3 でない"
    );

    harness.get_by_label("閉じる").click();
    frames(&mut harness, 3);
    assert!(harness.query_by_label("色をつくる").is_none(), "閉じない");
}

#[test]
fn swatch_context_menu_opens_color_modal() {
    let mut harness = app();
    harness.get_by_label_contains("塗る色 4:").click_secondary();
    frames(&mut harness, 2);
    harness.get_by_label("この色をつくる…").click();
    frames(&mut harness, 2);
    assert!(
        harness.query_by_label("色をつくる").is_some(),
        "モーダルが開かない"
    );
    assert!(
        harness.query_by_label("#4").is_some(),
        "編集対象が #4 でない"
    );
}

#[test]
fn dry_keeps_painted_color() {
    let mut harness = app();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    let before = canvas_color(&mut harness, "dry-before", &[(0.5, 0.5)])[0];
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 5);
    let after = canvas_color(&mut harness, "dry-after", &[(0.5, 0.5)])[0];
    let ctx = format!(
        "前={before:?} {:?} 後={after:?} {:?}",
        hsv(before),
        hsv(after)
    );
    assert!(lightness(before) < 0.9, "そもそも描けていない: {ctx}");
    assert!(
        (hsv(before).0 - hsv(after).0).abs() < 10.0,
        "乾かしたら色相が変わった: {ctx}"
    );
    assert!(hsv(after).1 > 0.3, "乾かしたら色が抜けた: {ctx}");
    assert!(
        lightness(after) >= lightness(before) && lightness(after) < lightness(before) / 0.88 + 0.02,
        "乾いて明るくなる幅が濡れ色の分を超えている: {ctx}"
    );
}

#[test]
fn portrait_canvas_paints_where_dragged() {
    let mut harness = app();
    harness.get_by_label("ファイル").click();
    frames(&mut harness, 2);
    harness.get_by_label("新規キャンバス…").click();
    frames(&mut harness, 2);
    harness.get_by_value("正方形 512(512×512)").click();
    frames(&mut harness, 2);
    harness.get_by_label("A4 縦(1664×2352 → 2496×3528)").click();
    frames(&mut harness, 2);
    harness.get_by_label("作成する").click();
    frames(&mut harness, 3);
    let rect = canvas_rect(&harness);
    let aspect = rect.width() / rect.height();
    assert!(
        (aspect - 1664.0 / 2352.0).abs() < 0.01,
        "キャンバス枠が A4 縦の比でない: {rect:?}"
    );

    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.3);
    frames(&mut harness, 30);
    let colors = canvas_color(&mut harness, "portrait", &[(0.5, 0.3), (0.5, 0.7)]);
    let (stroke, away) = (colors[0], colors[1]);
    assert!(
        (170.0..260.0).contains(&hsv(stroke).0) && hsv(stroke).1 > 0.15,
        "ドラッグした位置が青くない: {stroke:?} {:?}",
        hsv(stroke)
    );
    assert!(lightness(away) > 0.9, "離れた位置に色が付いた: {away:?}");

    click_in_panel(&mut harness, "回転");
    frames(&mut harness, 2);
    for _ in 0..6 {
        harness.get_by_label("+15°").click_accesskit();
        frames(&mut harness, 2);
    }
    frames(&mut harness, 2);
    click_in_panel(&mut harness, "水");
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    let colors = canvas_color(
        &mut harness,
        "portrait-rotated",
        &[(0.4, 0.5), (0.5, 0.5), (0.6, 0.5), (0.5, 0.62)],
    );
    for c in &colors[..3] {
        assert!(
            (170.0..260.0).contains(&hsv(*c).0) && hsv(*c).1 > 0.15,
            "回転後にドラッグした位置が青くない: {colors:?}"
        );
    }
    assert!(
        lightness(colors[3]) > 0.9,
        "回転後に線から離れた位置に色が付いた: {colors:?}"
    );
}

#[test]
fn clearing_wet_layer_twice_still_undoes() {
    let mut harness = app();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    let painted = canvas_color(&mut harness, "wet-clear-before", &[(0.5, 0.5)])[0];
    assert!(
        lightness(painted) < 0.9,
        "そもそも描けていない: {painted:?}"
    );

    click_in_panel(&mut harness, "このレイヤーをクリア");
    frames(&mut harness, 3);
    click_in_panel(&mut harness, "このレイヤーをクリア");
    frames(&mut harness, 3);
    let cleared = canvas_color(&mut harness, "wet-clear-after", &[(0.5, 0.5)])[0];
    assert!(
        lightness(cleared) > 0.9,
        "クリアしても色が残った: {cleared:?}"
    );

    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    let undone = canvas_color(&mut harness, "wet-clear-undo", &[(0.5, 0.5)])[0];
    assert!(
        lightness(undone) < 0.9,
        "元に戻しても色が戻らない: {undone:?}"
    );
}

#[test]
fn failed_backup_write_is_retried() {
    let mut harness = app();
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    let app = harness.state_mut();
    assert!(!app.debug_needs_backup_after(|| Ok("backup.kasane".into())));
    assert!(app.debug_needs_backup_after(|| Err("書けない".to_owned())));
    assert!(app.debug_needs_backup_after(|| panic!("書き出しの異常終了")));
}

#[test]
fn dry_click_during_stroke_is_ignored() {
    assert_click_waits_for_stroke_end("乾かす(固定)");
}

#[test]
fn stop_click_during_stroke_is_ignored() {
    assert_click_waits_for_stroke_end("にじみを止める");
}

fn floating_pigment(harness: &Harness<'_, PaintApp>) -> f32 {
    let state = harness.state().debug_journal().expect("記録").textures;
    state.wet[1].iter().sum()
}

fn assert_click_waits_for_stroke_end(button: &str) {
    let mut harness = app();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    pen_stroke(&mut harness, 0.2, 0.8, 0.3, 1.0);
    let rect = canvas_rect(&harness);
    let touch = |u: f32, phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos: rect.lerp_inside(egui::vec2(u, 0.5)),
        force: Some(1.0),
    };
    harness.event(touch(0.2, egui::TouchPhase::Start));
    frames(&mut harness, 2);
    let before = floating_pigment(&harness);
    harness.get_by_label(button).click();
    frames(&mut harness, 2);
    let during = floating_pigment(&harness);
    assert!(
        during > before * 0.5,
        "描いている途中で乾いた: {before} → {during}"
    );
    harness.event(touch(0.8, egui::TouchPhase::End));
    frames(&mut harness, 2);
    harness.get_by_label(button).click();
    frames(&mut harness, 2);
    assert_eq!(floating_pigment(&harness), 0.0, "描き終えても乾かない");
}

#[test]
fn layer_click_during_stroke_is_ignored() {
    let mut harness = app();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    click_in_panel(&mut harness, "清書(ペン)");
    click_in_panel(&mut harness, "水彩(乾く前)");
    frames(&mut harness, 2);
    let rect = canvas_rect(&harness);
    let touch = |u: f32, phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos: rect.lerp_inside(egui::vec2(u, 0.5)),
        force: Some(1.0),
    };
    harness.event(touch(0.2, egui::TouchPhase::Start));
    frame(&mut harness);
    for i in 1..=30 {
        if i == 15 {
            harness.get_by_label("清書(ペン)").click();
            frames(&mut harness, 2);
        }
        harness.event(touch(0.2 + 0.02 * i as f32, egui::TouchPhase::Move));
        frame(&mut harness);
    }
    harness.event(touch(0.8, egui::TouchPhase::End));
    frames(&mut harness, 10);
    let ends = [(0.35, 0.5), (0.7, 0.5)];
    let drawn = canvas_color(&mut harness, "layer-click-stroke", &ends);
    assert!(
        drawn.iter().all(|&c| lightness(c) < 0.9),
        "描けていない: {drawn:?}"
    );

    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    let undone = canvas_color(&mut harness, "layer-click-undo", &ends);
    assert!(
        undone.iter().all(|&c| lightness(c) > 0.9),
        "1回で戻らない: {undone:?}"
    );

    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_stroke(&mut harness, 0.2, 0.8, 0.5, 1.0);
    frames(&mut harness, 2);
    let pen = canvas_color(&mut harness, "layer-click-pen", &[(0.5, 0.5), (0.5, 0.2)]);
    assert!(
        luma(pen[1]) - luma(pen[0]) > 0.05,
        "離した後に切り替わらない: {pen:?}"
    );
}

#[test]
fn releasing_erase_key_during_stroke_does_not_block_layers() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    harness.get_by_label("範囲選択").click();
    frames(&mut harness, 2);
    harness.key_down(egui::Key::E);
    frames(&mut harness, 2);
    harness.get_by_label("描く").click();
    frames(&mut harness, 2);
    let rect = canvas_rect(&harness);
    let touch = |u: f32, phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos: rect.lerp_inside(egui::vec2(u, 0.5)),
        force: Some(1.0),
    };
    harness.event(touch(0.2, egui::TouchPhase::Start));
    frames(&mut harness, 2);
    harness.key_up(egui::Key::E);
    frames(&mut harness, 2);
    harness.event(touch(0.6, egui::TouchPhase::Move));
    frame(&mut harness);
    harness.event(touch(0.8, egui::TouchPhase::End));
    frames(&mut harness, 3);
    click_in_panel(&mut harness, "水彩(乾く前)");
    frames(&mut harness, 2);
    assert!(harness.query_by_label("範囲選択").is_none());
}

#[test]
fn select_click_during_stroke_is_ignored() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    let rect = canvas_rect(&harness);
    let touch = |u: f32, phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos: rect.lerp_inside(egui::vec2(u, 0.5)),
        force: Some(1.0),
    };
    harness.event(touch(0.2, egui::TouchPhase::Start));
    frame(&mut harness);
    for i in 1..=30 {
        if i == 15 {
            harness.get_by_label("範囲選択").click();
            frames(&mut harness, 2);
        }
        harness.event(touch(0.2 + 0.02 * i as f32, egui::TouchPhase::Move));
        frame(&mut harness);
    }
    harness.event(touch(0.8, egui::TouchPhase::End));
    frames(&mut harness, 3);
    let at = [(0.35, 0.5), (0.7, 0.5), (0.5, 0.2)];
    let inked = |c: &[[f32; 3]], i: usize| luma(c[2]) - luma(c[i]) > 0.05;
    let drawn = canvas_color(&mut harness, "select-click-stroke", &at);
    assert!(
        inked(&drawn, 0) && inked(&drawn, 1),
        "線が途切れた: {drawn:?}"
    );

    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    let undone = canvas_color(&mut harness, "select-click-undo", &at);
    assert!(
        !inked(&undone, 0) && !inked(&undone, 1),
        "1回で戻らない: {undone:?}"
    );

    click_in_panel(&mut harness, "水彩(乾く前)");
    frames(&mut harness, 2);
    assert!(
        harness.query_by_label("範囲選択").is_none(),
        "離した後にレイヤーが切り替わらない"
    );
}

#[test]
fn dried_layer_delete() {
    let mut harness = app();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 5);
    let dried = canvas_color(&mut harness, "dried-delete-before", &[(0.5, 0.5)])[0];
    assert!(lightness(dried) < 0.9, "乾いた層に色がない: {dried:?}");

    click_in_panel(&mut harness, "乾いた層 1");
    frames(&mut harness, 2);
    harness.get_by_label("この層を削除…").scroll_to_me();
    frames(&mut harness, 30);
    harness.get_by_label("この層を削除…").click();
    frames(&mut harness, 2);
    harness.get_by_label("削除する").click();
    frames(&mut harness, 3);
    let deleted = canvas_color(&mut harness, "dried-delete-after", &[(0.5, 0.5)])[0];
    assert!(
        lightness(deleted) > 0.9,
        "削除しても色が残った: {deleted:?}"
    );
    assert_eq!(harness.query_all_by_label("乾いた層 1").count(), 0);
}

#[test]
fn painting_keys_take_color_dry_and_hide_panels() {
    let mut harness = app();
    harness.key_down(egui::Key::W);
    frames(&mut harness, 5);
    harness.key_up(egui::Key::W);
    harness.key_down(egui::Key::Num2);
    frames(&mut harness, 5);
    harness.key_up(egui::Key::Num2);
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 10);
    let painted = canvas_color(&mut harness, "keys-painted", &[(0.5, 0.5)])[0];
    assert!(
        (170.0..260.0).contains(&hsv(painted).0) && hsv(painted).1 > 0.15,
        "キーで取った青で塗れていない: {painted:?}"
    );

    // 離さずに続けて届いた「押した」は egui がキーリピートとして扱う
    for _ in 0..3 {
        harness.key_down_modifiers(egui::Modifiers::SHIFT, egui::Key::D);
        frames(&mut harness, 2);
    }
    harness.key_up(egui::Key::D);
    frames(&mut harness, 2);
    assert!(
        harness.query_by_label("乾いた層 1").is_some(),
        "乾いていない"
    );
    assert!(
        harness.query_by_label("乾いた層 2").is_none(),
        "キーリピートで層が増えた"
    );

    let narrow = canvas_rect(&harness);
    harness.key_press(egui::Key::P);
    frames(&mut harness, 3);
    assert!(harness.query_by_label("乾かす(固定)").is_none());
    assert!(canvas_rect(&harness).width() > narrow.width() + 100.0);
    harness.key_press(egui::Key::Q);
    frames(&mut harness, 2);
    for (key, n) in [(egui::Key::W, 5), (egui::Key::Num1, 5)] {
        harness.key_down(key);
        frames(&mut harness, n);
        harness.key_up(key);
        frames(&mut harness, 2);
    }
    mouse_drag(&mut harness, 0.3, 0.7, 0.2);
    frames(&mut harness, 10);
    let painted = canvas_color(&mut harness, "keys-hidden-panels", &[(0.5, 0.2)])[0];
    let wide = canvas_rect(&harness);
    let at = wide.lerp_inside(egui::vec2(0.5, 0.9));
    harness.key_down(egui::Key::I);
    harness.event(egui::Event::PointerMoved(at));
    frame(&mut harness);
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        frames(&mut harness, 2);
    }
    harness.key_up(egui::Key::I);
    frames(&mut harness, 2);
    assert!(harness.query_by_label_contains("スポイト: ").is_some());
    assert_eq!(canvas_rect(&harness), wide);
    assert!(
        (30.0..75.0).contains(&hsv(painted).0) && hsv(painted).1 > 0.15,
        "パネルを隠すと色のキーが効かない: {painted:?}"
    );
    harness.key_press(egui::Key::P);
    frames(&mut harness, 3);
    assert_eq!(canvas_rect(&harness), narrow);
}

#[test]
fn empty_wet_layer_cannot_be_dried() {
    let mut harness = app();
    let disabled = |h: &Harness<'_, PaintApp>| {
        h.get_by_label("乾かす(固定)")
            .accesskit_node()
            .is_disabled()
    };
    assert!(disabled(&harness));
    harness.key_down_modifiers(egui::Modifiers::SHIFT, egui::Key::D);
    harness.key_up(egui::Key::D);
    frames(&mut harness, 3);
    assert!(harness.query_by_label("乾いた層 1").is_none());

    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 2);
    assert!(!disabled(&harness));
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 5);
    assert!(harness.query_by_label("乾いた層 1").is_some());
    assert!(disabled(&harness), "続けて乾かすと空の層が増える");
}

#[test]
fn drawing_on_hidden_line_layer_shows_it() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    let shown = |h: &Harness<'_, PaintApp>| {
        h.get_by_label("表示: 清書(ペン)")
            .accesskit_node()
            .toggled()
            == Some(egui::accesskit::Toggled::True)
    };
    harness.get_by_label("表示: 清書(ペン)").click();
    frames(&mut harness, 2);
    assert!(!shown(&harness));
    pen_stroke(&mut harness, 0.3, 0.7, 0.5, 0.8);
    frames(&mut harness, 2);
    assert!(shown(&harness));
}

#[test]
fn replay_asks_before_discarding_painting() {
    let mut harness = app();
    harness.get_by_label("🔧 開発モード").click();
    frames(&mut harness, 3);
    let play = "再生: two-color-adjacent";
    let ask = "破棄して再生する";
    click_in_panel(&mut harness, play);
    frames(&mut harness, 3);
    assert!(harness.query_by_label(ask).is_none(), "白紙なのに聞いた");
    assert!(harness.query_by_label("再生中…").is_some());
    click_in_panel(&mut harness, "■ 再生停止");
    frames(&mut harness, 2);

    mouse_drag(&mut harness, 0.3, 0.7, 0.8);
    click_in_panel(&mut harness, play);
    frames(&mut harness, 3);
    assert!(
        harness.query_by_label("再生中…").is_none(),
        "確認なしに消した"
    );
    harness.get_by_label("キャンセル").click();
    frames(&mut harness, 3);
    assert!(harness.query_by_label("再生中…").is_none());
    click_in_panel(&mut harness, play);
    frames(&mut harness, 3);
    harness.get_by_label(ask).click();
    frames(&mut harness, 3);
    assert!(harness.query_by_label("再生中…").is_some());
}

#[test]
fn saving_over_another_palette_asks_first() {
    let mut harness = app();
    let file = PathBuf::from("assets/palettes/favorite-vivid.json");
    let before = std::fs::read(&file).expect("既定のパレット");
    click_in_panel(&mut harness, PALETTE_LIST);
    frames(&mut harness, 30);
    click_in_panel(&mut harness, "パレット名");
    frames(&mut harness, 2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.event(egui::Event::Text("favorite-vivid".to_owned()));
    frames(&mut harness, 2);
    click_in_panel(&mut harness, "パレットを保存");
    frames(&mut harness, 3);
    assert!(harness.query_by_label("上書きする").is_some());
    harness.get_by_label("キャンセル").click();
    frames(&mut harness, 3);
    assert!(harness.query_by_label("上書きする").is_none());
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

#[test]
fn eyedropper_can_be_cancelled() {
    let mut harness = app();
    let armed = |h: &Harness<'_, PaintApp>| {
        h.get_by_label("💧 スポイト").accesskit_node().toggled()
            == Some(egui::accesskit::Toggled::True)
    };
    for by_key in [true, false] {
        harness.get_by_label("💧 スポイト").click();
        frames(&mut harness, 2);
        assert!(armed(&harness));
        if by_key {
            harness.key_press(egui::Key::Escape);
        } else {
            harness.get_by_label("💧 スポイト").click();
        }
        frames(&mut harness, 2);
        assert!(!armed(&harness), "やめられない(Esc: {by_key})");
    }
}

#[test]
fn merge_into_base_asks_first() {
    let mut harness = app();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 5);
    harness.get_by_label("統合…: 乾いた層 1").click();
    frames(&mut harness, 3);
    assert!(harness.query_by_label("乾いた層 1").is_some());
    harness.get_by_label("ここから下を下地に統合する").click();
    frames(&mut harness, 5);
    assert!(harness.query_by_label("乾いた層 1").is_none());
    assert!(harness.query_by_label("下地(統合した層+紙)").is_some());
}

#[test]
fn replaced_palette_can_be_swapped_back() {
    let mut harness = app();
    let first = |h: &Harness<'_, PaintApp>| {
        h.get_by_label_contains(HANSA_YELLOW)
            .accesskit_node()
            .label()
            .unwrap()
    };
    let before = first(&harness);
    harness
        .get_by_label("ライブラリの色: カドミウムレッド")
        .click();
    frames(&mut harness, 3);
    let after = first(&harness);
    assert_ne!(before, after);
    for expected in [&before, &after] {
        click_in_panel(&mut harness, "前の4色に戻す");
        frames(&mut harness, 3);
        assert_eq!(&first(&harness), expected);
    }
}

#[test]
fn picked_color_can_be_reverted_after_renaming() {
    let mut harness = app();
    let first = |h: &Harness<'_, PaintApp>| {
        h.get_by_label_contains(HANSA_YELLOW)
            .accesskit_node()
            .label()
            .unwrap()
    };
    let before = first(&harness);
    harness.get_by_label("色をつくる(#1)…").click();
    frames(&mut harness, 2);
    harness.get_by_label("キャンバスから拾う").click();
    frames(&mut harness, 2);
    let at = canvas_rect(&harness).center();
    harness.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        frames(&mut harness, 2);
    }
    harness.get_by_label("色の名前").click();
    frames(&mut harness, 2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.event(egui::Event::Text("拾った色".to_owned()));
    frames(&mut harness, 2);
    harness.get_by_label("閉じる").click();
    frames(&mut harness, 3);
    assert!(first(&harness).contains("拾った色"));
    click_in_panel(&mut harness, "前の4色に戻す");
    frames(&mut harness, 3);
    assert_eq!(first(&harness), before);
}

#[test]
fn keys_do_not_reach_canvas_behind_modal() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    pen_stroke(&mut harness, 0.3, 0.7, 0.5, 0.8);
    frames(&mut harness, 2);
    click_in_panel(&mut harness, "水彩(乾く前)");
    frames(&mut harness, 2);
    harness.get_by_label("色をつくる(#1)…").click();
    frames(&mut harness, 2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.key_press(egui::Key::F1);
    frames(&mut harness, 2);
    assert!(harness.query_by_label("操作説明").is_none());
    harness.get_by_label("閉じる").click();
    frames(&mut harness, 3);
    let can_undo =
        |h: &Harness<'_, PaintApp>| !h.get_by_label("元に戻す").accesskit_node().is_disabled();
    assert!(can_undo(&harness), "モーダルの裏で元に戻した");
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    frames(&mut harness, 2);
    assert!(!can_undo(&harness));
}

#[test]
fn replay_keeps_previous_palette_and_can_be_dried_midway() {
    let mut harness = app();
    let first = |h: &Harness<'_, PaintApp>| {
        h.get_by_label_contains(HANSA_YELLOW)
            .accesskit_node()
            .label()
            .unwrap()
    };
    harness
        .get_by_label("ライブラリの色: カドミウムレッド")
        .click();
    harness.get_by_label("🔧 開発モード").click();
    frames(&mut harness, 3);
    let mine = first(&harness);
    click_in_panel(&mut harness, "再生: two-color-adjacent");
    frames(&mut harness, 2);
    assert_ne!(first(&harness), mine);
    let can_dry = |h: &Harness<'_, PaintApp>| {
        !h.get_by_label("乾かす(固定)")
            .accesskit_node()
            .is_disabled()
    };
    for layer in ["乾いた層 1", "乾いた層 2"] {
        for _ in 0..200 {
            if can_dry(&harness) {
                break;
            }
            frame(&mut harness);
        }
        assert!(can_dry(&harness), "再生で色が載ったのに乾かせない");
        harness.get_by_label("乾かす(固定)").click();
        frames(&mut harness, 2);
        assert!(harness.query_by_label(layer).is_some());
    }
    click_in_panel(&mut harness, "前の4色に戻す");
    frames(&mut harness, 2);
    assert_eq!(first(&harness), mine);
}

#[test]
fn replay_stops_when_canvas_or_layer_changes() {
    let mut harness = app();
    harness.get_by_label("🔧 開発モード").click();
    frames(&mut harness, 3);
    for by_layer in [true, false] {
        click_in_panel(&mut harness, "再生: two-color-adjacent");
        frames(&mut harness, 3);
        assert!(harness.query_by_label("再生中…").is_some());
        if by_layer {
            click_in_panel(&mut harness, "清書(ペン)");
        } else {
            harness.get_by_label("ファイル").click();
            frames(&mut harness, 2);
            harness.get_by_label("全部消す…").click();
            frames(&mut harness, 2);
            harness
                .get_by_role_and_label(egui::accesskit::Role::Button, "全部消す")
                .click();
        }
        frames(&mut harness, 3);
        assert!(
            harness.query_by_label("再生中…").is_none(),
            "止まらない(レイヤーの切り替え: {by_layer})"
        );
    }
}

fn app_with_usage_log(dir: &std::path::Path) -> Harness<'static, PaintApp> {
    let _ = std::fs::remove_dir_all(dir);
    let dir = dir.to_owned();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1100.0, 780.0))
        .with_step_dt(1.0 / 60.0)
        .renderer(WgpuTestRenderer::from_render_state(render_state()))
        .build_eframe(move |cc| PaintApp::new(cc).with_usage_log(dir.clone(), "test".to_owned()));
    frames(&mut harness, 3);
    harness
}

fn usage_lines(dir: &std::path::Path) -> Vec<serde_json::Value> {
    let file = std::fs::read_dir(dir)
        .unwrap()
        .map(|f| f.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .expect("ログのファイル");
    let text = std::fs::read_to_string(file).unwrap();
    text.lines()
        .map(|l| serde_json::from_str(l).expect("1行 = 1つの JSON"))
        .collect()
}

#[test]
fn usage_log_keeps_operations_once() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("e2e-usage");
    let mut harness = app_with_usage_log(&dir);
    harness.ctx.on_end_pass(
        "discard",
        std::sync::Arc::new(|ui: &mut egui::Ui| {
            if ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("テスト");
            }
        }),
    );
    harness.key_press(egui::Key::W);
    harness.key_down_modifiers(egui::Modifiers::SHIFT, egui::Key::D);
    harness.key_up(egui::Key::D);
    frames(&mut harness, 3);
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 3);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 2);
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 3);
    harness
        .get_by_label("ライブラリの色: カドミウムレッド")
        .click();
    frames(&mut harness, 3);
    harness.key_press(egui::Key::F1);
    frames(&mut harness, 3);
    harness.get_by_label("閉じる").click();
    frames(&mut harness, 3);
    harness.key_press(egui::Key::F2);
    frames(&mut harness, 10);
    assert!(harness.query_by_label("印を付けました").is_some());

    let lines = usage_lines(&dir);
    let count = |pairs: &[(&str, &str)]| {
        lines
            .iter()
            .filter(|l| pairs.iter().all(|(k, v)| l[*k] == *v))
            .count()
    };
    let text = format!("{lines:#?}");
    assert_eq!(lines[0]["e"], "start", "{text}");
    for once in [
        &[("e", "use"), ("op", "TakeWater"), ("by", "key")][..],
        &[("e", "use"), ("op", "TakeColor"), ("by", "pointer")],
        &[("e", "use"), ("op", "Dry"), ("by", "key")],
        &[("e", "use"), ("op", "Dry"), ("by", "pointer")],
        &[("e", "use"), ("op", "ライブラリの色")],
        &[("e", "refused"), ("why", "empty_wet")],
        &[("e", "stroke"), ("tool", "Wet(Paint)")],
        &[("e", "modal"), ("id", "Shortcuts"), ("by", "閉じる")],
    ] {
        assert_eq!(count(once), 1, "{once:?} が1回でない: {text}");
    }
    assert!(
        lines
            .iter()
            .any(|l| l["e"] == "stroke" && l["pen"] == false),
        "マウスで描いたと残っていない: {text}"
    );
    assert!(!text.contains("カドミウムレッド"), "名前が残った: {text}");
    let marks: Vec<_> = lines.iter().filter(|l| l["e"] == "mark").collect();
    assert_eq!(marks.len(), 1, "{text}");
    let shot = dir.join("shots").join(marks[0]["shot"].as_str().unwrap());
    let written = (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        shot.is_file()
    });
    assert!(written, "印の画像がない: {}", shot.display());
}

#[test]
fn usage_log_button_names_match_screen() {
    let mut harness = app();
    let mut unseen: Vec<&str> = usage::BUTTONS.iter().map(|(name, _)| *name).collect();
    let mut look = |h: &Harness<'_, PaintApp>| {
        unseen.retain(|name| h.query_all_by_label_contains(name).next().is_none());
    };
    look(&harness);
    for menu in ["ファイル", "表示", "ヘルプ"] {
        harness.get_by_label(menu).click();
        frames(&mut harness, 3);
        look(&harness);
        harness.key_press(egui::Key::Escape);
        frames(&mut harness, 3);
    }
    harness.key_press(egui::Key::P);
    frames(&mut harness, 3);
    harness.get_by_label("表示").click();
    frames(&mut harness, 3);
    look(&harness);
    harness.key_press(egui::Key::Escape);
    harness.key_press(egui::Key::P);
    frames(&mut harness, 3);
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 3);
    harness.get_by_label("範囲選択").click();
    frames(&mut harness, 3);
    pen_path(&mut harness, &[(0.2, 0.2), (0.6, 0.4)], 1.0);
    frames(&mut harness, 3);
    look(&harness);
    assert!(unseen.is_empty(), "画面にない名前: {unseen:?}");
}

#[test]
fn capture_writes_session_on_close() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("e2e-capture");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let capture_dir = dir.clone();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1100.0, 780.0))
        .with_step_dt(1.0 / 60.0)
        .renderer(WgpuTestRenderer::from_render_state(render_state()))
        .build_eframe(move |cc| PaintApp::with_capture(cc, Some(capture_dir.clone())));
    frames(&mut harness, 3);
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 10);

    harness
        .input_mut()
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    frame(&mut harness);
    let closes = |h: &Harness<'_, PaintApp>| {
        h.output()
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|v| v.commands.contains(&egui::ViewportCommand::Close))
    };
    let cancelled = harness
        .output()
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .is_some_and(|v| v.commands.contains(&egui::ViewportCommand::CancelClose));
    assert!(cancelled, "閉じる要求を止めずにそのまま閉じた");
    let mut closed = false;
    for _ in 0..90 {
        frame(&mut harness);
        if closes(&harness) {
            closed = true;
            break;
        }
    }
    assert!(closed, "書き出しの後に閉じていない");

    for name in [
        "params_start.json",
        "params_end.json",
        "session.json",
        "strokes.json",
        "canvas.png",
        "work.kasane",
    ] {
        assert!(dir.join(name).is_file(), "{name} が書き出されていない");
    }
    let stored: replay::StoredRecording =
        serde_json::from_slice(&std::fs::read(dir.join("strokes.json")).unwrap()).unwrap();
    assert_eq!(
        stored.recording.strokes.len(),
        1,
        "描いた1本が記録されていない"
    );
    assert!(
        stored.recording.strokes[0].load.is_some(),
        "筆の中身が記録されていない"
    );
}

fn pen_path(harness: &mut Harness<'_, PaintApp>, path: &[(f32, f32)], force: f32) {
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

fn luma(c: [f32; 3]) -> f32 {
    (c[0] + c[1] + c[2]) / 3.0
}

fn app_with_canvas(preset: &str) -> Harness<'static, PaintApp> {
    let mut harness = app();
    replace_default_canvas(&mut harness, preset);
    harness
}

fn replace_default_canvas(harness: &mut Harness<'_, PaintApp>, preset: &str) {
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

#[test]
fn new_canvas_reuses_compiled_shaders() {
    let started = app().state().debug_display_pipelines();
    assert!(started[0].is_some(), "シェーダーが未ビルド");
    assert_eq!(started[0], started[1], "混色皿が別にコンパイルした");

    let mut harness = app();
    let before = harness.state().debug_display_pipelines();
    assert_ne!(started, before, "別々にコンパイルしたものを見分けられない");
    replace_default_canvas(&mut harness, A6);
    let rect = canvas_rect(&harness);
    assert!(rect.height() > rect.width(), "A6 縦になっていない");
    assert_eq!(before, harness.state().debug_display_pipelines());
}

const A6: &str = "A6 縦(768×1088 → 1152×1632)";

fn check_pen_overlapping_strokes_darken(mut harness: Harness<'_, PaintApp>, name: &str) {
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.5), (0.8, 0.5)], 1.0);
    pen_path(&mut harness, &[(0.5, 0.3), (0.5, 0.7)], 1.0);
    pen_path(&mut harness, &[(0.2, 0.25), (0.8, 0.25), (0.2, 0.25)], 1.0);
    frames(&mut harness, 2);
    let c = canvas_color(
        &mut harness,
        name,
        &[(0.3, 0.5), (0.5, 0.5), (0.4, 0.25), (0.05, 0.05)],
    );
    let (single, cross, back_and_forth, paper) = (luma(c[0]), luma(c[1]), luma(c[2]), luma(c[3]));
    assert!(
        single < paper - 0.3,
        "{name}: 線が描けていない: {single} vs 紙 {paper}"
    );
    assert!(
        cross < single - 0.05,
        "{name}: 重ねても濃くならない: {cross} vs {single}"
    );
    assert!(
        (back_and_forth - single).abs() < 0.05,
        "{name}: 1本の往復で濃さが変わった: {back_and_forth} vs {single}"
    );
}

#[test]
fn pen_overlapping_strokes_darken() {
    check_pen_overlapping_strokes_darken(app(), "pen-overlap");
}

#[test]
fn pen_overlapping_strokes_darken_a6() {
    check_pen_overlapping_strokes_darken(app_with_canvas(A6), "pen-overlap-a6");
}

#[test]
fn pen_light_pressure_line_is_continuous() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.5), (0.8, 0.5)], 0.15);
    frames(&mut harness, 2);
    let at: Vec<(f32, f32)> = (0..20).map(|i| (0.3 + 0.02 * i as f32, 0.5)).collect();
    let mut probe = at.clone();
    probe.push((0.05, 0.05));
    let c = canvas_color(&mut harness, "pen-light", &probe);
    let paper = luma(*c.last().unwrap());
    let along: Vec<f32> = c[..at.len()].iter().map(|&x| luma(x)).collect();
    let (min, max) = along
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    assert!(max < paper - 0.03, "途切れた所がある: {along:?} 紙 {paper}");
    assert!(max - min < 0.1, "濃さがまだらに揺れる: {along:?}");
}

#[test]
fn pen_undo_redo_restores_same_lines() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.5), (0.8, 0.5)], 1.0);
    pen_path(
        &mut harness,
        &[(0.5, 0.3), (0.52, 0.45), (0.48, 0.55), (0.5, 0.7)],
        0.6,
    );
    frames(&mut harness, 2);
    let at: Vec<(f32, f32)> = (0..41)
        .flat_map(|i| {
            let t = 0.3 + 0.01 * i as f32;
            [(0.5, t), (0.49, t), (0.51, t), (t + 0.2, 0.5)]
        })
        .collect();
    let before = canvas_color(&mut harness, "pen-undo-before", &at);
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 2);
    harness.get_by_label("やり直し").click();
    frames(&mut harness, 2);
    let after = canvas_color(&mut harness, "pen-undo-after", &at);
    for (i, (b, a)) in before.iter().zip(&after).enumerate() {
        let d = (0..3).map(|c| (b[c] - a[c]).abs()).fold(0.0, f32::max);
        assert!(d < 0.02, "{:?} で違う: {b:?} → {a:?}", at[i]);
    }
}

#[test]
fn undo_redo_restores_line_erased_midway() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.7, 0.2), (0.7, 0.8)], 1.0);
    let rect = canvas_rect(&harness);
    let touch = |u: f32, phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos: rect.lerp_inside(egui::vec2(u, 0.5)),
        force: Some(0.6),
    };
    let drag = |h: &mut Harness<'_, PaintApp>, from: f32, to: f32| {
        for i in 1..=12 {
            let u = from + (to - from) * i as f32 / 12.0;
            h.event(touch(u, egui::TouchPhase::Move));
            frame(h);
        }
    };
    harness.event(touch(0.2, egui::TouchPhase::Start));
    frame(&mut harness);
    drag(&mut harness, 0.2, 0.6);
    harness.key_down(egui::Key::E);
    frame(&mut harness);
    drag(&mut harness, 0.6, 0.85);
    harness.key_up(egui::Key::E);
    frame(&mut harness);
    drag(&mut harness, 0.85, 0.3);
    harness.key_down(egui::Key::E);
    frame(&mut harness);
    drag(&mut harness, 0.3, 0.4);
    harness.event(touch(0.4, egui::TouchPhase::End));
    frame(&mut harness);
    harness.key_up(egui::Key::E);
    frames(&mut harness, 3);

    let at: Vec<(f32, f32)> = (0..80)
        .flat_map(|i| (0..30).map(move |j| (0.1 + 0.01 * i as f32, 0.45 + 0.004 * j as f32)))
        .collect();
    let before = canvas_color(&mut harness, "erase-midway-before", &at);
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    let undone = canvas_color(&mut harness, "erase-midway-undone", &at);
    harness.get_by_label("やり直し").click();
    frames(&mut harness, 3);
    let after = canvas_color(&mut harness, "erase-midway-after", &at);
    let differs = |a: &[[f32; 3]], b: &[[f32; 3]]| -> usize {
        a.iter()
            .zip(b)
            .filter(|(a, b)| (luma(**a) - luma(**b)).abs() > 0.02)
            .count()
    };
    assert!(differs(&before, &undone) > 100, "元に戻っていない");
    assert_eq!(differs(&before, &after), 0, "やり直すと線が変わる");
    assert_journal_reproduces_canvas(&harness, "erase-midway");
}

fn resize_drag(harness: &mut Harness<'_, PaintApp>, du: f32) {
    let rect = canvas_rect(harness);
    let modifiers = egui::Modifiers::CTRL | egui::Modifiers::ALT | egui::Modifiers::COMMAND;
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    let from = rect.lerp_inside(egui::vec2(0.5, 0.5));
    let to = rect.lerp_inside(egui::vec2(0.5 + du, 0.5));
    harness.input_mut().modifiers = modifiers;
    harness.event(egui::Event::PointerMoved(from));
    harness.event(button(from, true));
    frame(harness);
    harness.input_mut().modifiers = modifiers;
    harness.event(egui::Event::PointerMoved(to));
    frame(harness);
    harness.input_mut().modifiers = modifiers;
    harness.event(button(to, false));
    frame(harness);
    harness.input_mut().modifiers = egui::Modifiers::NONE;
    frames(harness, 3);
}

#[test]
fn slow_resize_drag_changes_line_radius() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    let radius = |h: &Harness<'_, PaintApp>| -> f64 {
        h.get_all_by_label("太さ")
            .find_map(|n| n.accesskit_node().numeric_value())
            .expect("太さの値")
    };
    let before = radius(&harness);
    // 1回の増分を、表示の丸め(小数1桁)より小さくする
    for _ in 0..20 {
        resize_drag(&mut harness, 0.00006);
    }
    let after = radius(&harness);
    assert!(
        (after - before - 20.0 * 0.00006 * 512.0).abs() < 0.1,
        "{before} → {after}"
    );
    let shown: Vec<String> = harness
        .get_all_by_label("太さ")
        .filter_map(|n| n.accesskit_node().value())
        .collect();
    assert!(shown.contains(&format!("{after:.1} px")), "{shown:?}");
}

#[test]
fn canvas_stays_put_when_tools_change() {
    let mut harness = app();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 5);
    let start = canvas_rect(&harness);
    assert!(start.left() >= 300.0, "左パネルが狭い: {start:?}");
    let mut moved = Vec::new();
    let mut check = |h: &Harness<'_, PaintApp>, state: String| {
        let rect = canvas_rect(h);
        if rect != start {
            moved.push(format!("{state}: {start:?} → {rect:?}"));
        }
    };
    for layer in [
        "ハイライト(白)",
        "清書(ペン)",
        "下書き(鉛筆)",
        "水彩(乾く前)",
        "乾いた層 1",
    ] {
        click_in_panel(&mut harness, layer);
        frames(&mut harness, 3);
        check(&harness, layer.to_owned());
        harness.key_down(egui::Key::E);
        frames(&mut harness, 3);
        check(&harness, format!("{layer} + E"));
        resize_drag(&mut harness, 0.0137);
        check(&harness, format!("{layer} + E で太さを変える"));
        harness.key_up(egui::Key::E);
        frames(&mut harness, 3);
        check(&harness, format!("{layer} E を離す"));
        resize_drag(&mut harness, 0.0137);
        check(&harness, format!("{layer} で太さを変える"));
        if harness.query_by_label("範囲選択").is_some() {
            harness.get_by_label("範囲選択").click();
            frames(&mut harness, 3);
            check(&harness, format!("{layer} 範囲選択"));
        }
    }
    click_in_panel(&mut harness, "水彩(乾く前)");
    frames(&mut harness, 3);
    for tool in ["削り", "消す", "吸い取り"] {
        harness.get_by_label(tool).click();
        frames(&mut harness, 3);
        check(&harness, tool.to_owned());
    }
    assert!(
        moved.is_empty(),
        "キャンバスが動いた:\n{}",
        moved.join("\n")
    );
}

fn hover_at(harness: &mut Harness<'_, PaintApp>, rect: egui::Rect, u: f32, v: f32) {
    let pos = rect.lerp_inside(egui::vec2(u, v));
    harness.event(egui::Event::PointerMoved(pos));
    frames(harness, 2);
}

/// 上から時計回りに `turns` 周した所の、筆の輪の外側の帯の色
fn band_colors(
    harness: &mut Harness<'_, PaintApp>,
    rect: egui::Rect,
    name: &str,
    at: (f32, f32),
    brush_radius: f32,
    turns: &[f32],
) -> Vec<[f32; 3]> {
    let radius = (brush_radius + 6.0).max(15.0);
    let points: Vec<_> = turns
        .iter()
        .map(|t| {
            let d = radius * egui::Vec2::angled((t - 0.25) * std::f32::consts::TAU) / rect.size();
            (at.0 + d.x, at.1 + d.y)
        })
        .collect();
    rect_color(harness, rect, name, &points)
}

fn canvas_brush_radius(rect: egui::Rect) -> f32 {
    16.0 * rect.width() / 512.0
}

fn is_blue(c: [f32; 3]) -> bool {
    (190.0..260.0).contains(&hsv(c).0) && hsv(c).1 > 0.25
}

fn is_colorless(c: [f32; 3]) -> bool {
    hsv(c).1 < 0.12
}

/// 何も描かれていない紙の明度は 0.94
fn is_thin_track(c: [f32; 3]) -> bool {
    is_colorless(c) && lightness(c) < 0.9
}

/// 右下はマウスの矢印に隠れる
const AROUND: [f32; 4] = [0.125, 0.5, 0.625, 0.875];

#[test]
fn brush_band_shows_color_and_shrinks_while_painting() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    let r = canvas_brush_radius(rect);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    hover_at(&mut harness, rect, 0.5, 0.8);
    let full = band_colors(&mut harness, rect, "band-full", (0.5, 0.8), r, &AROUND);
    assert!(full.iter().all(|c| is_blue(*c)), "満タンの青: {full:?}");

    for v in [0.1, 0.25] {
        mouse_drag(&mut harness, 0.1, 0.9, v);
    }
    hover_at(&mut harness, rect, 0.5, 0.8);
    let used = band_colors(
        &mut harness,
        rect,
        "band-used",
        (0.5, 0.8),
        r,
        &[0.06, 0.875],
    );
    assert!(
        hsv(used[0]).1 > 0.15 && is_thin_track(used[1]),
        "塗っても帯が短くならない: {used:?}"
    );
    let painted = canvas_color(&mut harness, "band-painted", &[(0.11, 0.1)])[0];
    assert!(
        (hsv(painted).0 - hsv(full[0]).0).abs() < 15.0
            && (lightness(painted) - lightness(full[0])).abs() < 0.12,
        "帯の色が塗った色と違う: 帯 {:?} / 紙 {painted:?}",
        full[0]
    );
}

fn brush_sample(harness: &mut Harness<'_, PaintApp>, name: &str) -> [f32; 3] {
    let rect = harness.get_by_label("筆の中身").rect();
    rect_color(harness, rect, name, &[(0.5, 0.5)])[0]
}

/// 帯の左端から右端までの、20等分した所の色
fn gauge_colors(harness: &mut Harness<'_, PaintApp>, label: &str, name: &str) -> Vec<[f32; 3]> {
    let rect = harness.get_by_label(label).rect();
    let at: Vec<_> = (0..20).map(|i| ((i as f32 + 0.5) / 20.0, 0.5)).collect();
    rect_color(harness, rect, name, &at)
}

fn filled(colors: &[[f32; 3]]) -> usize {
    colors.iter().filter(|c| hsv(**c).1 > 0.25).count()
}

#[test]
fn brush_gauge_sits_right_above_color_buttons() {
    let mut harness = app();
    let canvas = canvas_rect(&harness);
    let buttons = |h: &Harness<'_, PaintApp>| {
        let color = h.get_by_label_contains("塗る色 1:").rect();
        [
            color,
            h.get_by_label("水").rect(),
            h.get_by_label("拭う").rect(),
        ]
    };
    let first = harness.get_by_label_contains("塗る色 1:").rect();
    for part in ["筆の中身", "筆の色", "筆の水"] {
        let rect = harness.get_by_label(part).rect();
        assert!(
            rect.left() > canvas.right() && rect.bottom() <= first.top(),
            "{part} が色ボタンの上にない: {rect:?}"
        );
        assert!(first.top() - rect.bottom() < 24.0, "{part}: {rect:?}");
    }
    let before = buttons(&harness);
    for tool in ["削り", "消す", "吸い取り"] {
        harness.get_by_label(tool).click();
        frames(&mut harness, 3);
        assert_eq!(buttons(&harness), before, "{tool} でボタンが動く");
    }
}

#[test]
fn brush_gauge_follows_colors_and_water() {
    let mut harness = app();
    let pigment = gauge_colors(&mut harness, "筆の色", "gauge-empty");
    let water = gauge_colors(&mut harness, "筆の水", "gauge-empty");
    assert_eq!((filled(&pigment), filled(&water)), (0, 0), "空の筆");

    harness.get_by_label("水").click();
    harness.get_by_label_contains("塗る色 1:").click();
    harness.get_by_label_contains("塗る色 3:").click();
    frames(&mut harness, 3);
    let pigment = gauge_colors(&mut harness, "筆の色", "gauge-mixed");
    let water = gauge_colors(&mut harness, "筆の水", "gauge-mixed");
    let yellow = pigment
        .iter()
        .filter(|c| hsv(**c).1 > 0.5 && (35.0..70.0).contains(&hsv(**c).0))
        .count();
    let magenta = pigment
        .iter()
        .filter(|c| hsv(**c).1 > 0.5 && (300.0..360.0).contains(&hsv(**c).0))
        .count();
    assert!(yellow >= 4 && magenta >= 4, "2色が並ばない: {pigment:?}");
    assert_eq!(filled(&water), 20, "満タンの水: {water:?}");

    for v in [0.1, 0.25] {
        mouse_drag(&mut harness, 0.1, 0.9, v);
    }
    frames(&mut harness, 3);
    let used_pigment = gauge_colors(&mut harness, "筆の色", "gauge-used");
    let used_water = gauge_colors(&mut harness, "筆の水", "gauge-used");
    assert!(
        filled(&used_pigment) < filled(&pigment) && filled(&used_water) < 20,
        "塗っても減らない: 色 {used_pigment:?} / 水 {used_water:?}"
    );
}

fn quick_drag(harness: &mut Harness<'_, PaintApp>, u0: f32, u1: f32, v: f32) {
    let rect = canvas_rect(harness);
    let at = |t: f32| rect.lerp_inside(egui::vec2(u0 + (u1 - u0) * t, v));
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    harness.event(egui::Event::PointerMoved(at(0.0)));
    harness.event(button(at(0.0), true));
    frame(harness);
    for i in 1..=4 {
        harness.event(egui::Event::PointerMoved(at(i as f32 / 4.0)));
        frame(harness);
    }
    harness.event(button(at(1.0), false));
    frame(harness);
}

#[test]
fn brush_band_and_sample_match_next_stroke_after_quick_stroke() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    let r = canvas_brush_radius(rect);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    quick_drag(&mut harness, 0.1, 0.9, 0.2);
    hover_at(&mut harness, rect, 0.5, 0.8);
    let band = band_colors(&mut harness, rect, "band-quick", (0.5, 0.8), r, &[0.125])[0];
    let sample = brush_sample(&mut harness, "band-quick");
    mouse_drag(&mut harness, 0.1, 0.9, 0.5);
    let next = canvas_color(&mut harness, "band-quick-next", &[(0.11, 0.5)])[0];
    let ctx = format!("帯 {band:?} / 見本 {sample:?} / 次の線 {next:?}");
    assert!(
        (0..3).all(|c| (band[c] - sample[c]).abs() < 0.02),
        "見本が帯と違う: {ctx}"
    );
    assert!(
        (hsv(band).0 - hsv(next).0).abs() < 15.0 && (lightness(band) - lightness(next)).abs() < 0.1,
        "帯の色が次の線と違う: {ctx}"
    );
}

#[test]
fn brush_band_shows_refilled_brush_when_auto_refill_is_on() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    let r = canvas_brush_radius(rect);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    harness.get_by_label("🔧 開発モード").click();
    frames(&mut harness, 2);
    click_in_panel(&mut harness, "筆を下ろすたびに含み直す");
    frames(&mut harness, 2);
    hover_at(&mut harness, rect, 0.5, 0.9);
    let full = band_colors(&mut harness, rect, "band-refill", (0.5, 0.9), r, &AROUND);
    let sample_full = brush_sample(&mut harness, "band-refill");
    for v in [0.1, 0.3] {
        mouse_drag(&mut harness, 0.1, 0.9, v);
    }
    hover_at(&mut harness, rect, 0.5, 0.9);
    let refilled = band_colors(&mut harness, rect, "band-refilled", (0.5, 0.9), r, &AROUND);
    assert!(is_blue(full[0]), "{full:?}");
    assert_eq!(refilled, full, "離した後の帯が、含み直した筆になっていない");
    assert_eq!(
        brush_sample(&mut harness, "band-refilled"),
        sample_full,
        "離した後の見本が、含み直した筆になっていない"
    );
    let mut unused = app();
    unused.get_by_label("水").click();
    unused.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut unused, 2);
    for button in ["水", HANSA_YELLOW] {
        let [got, expected] = [&mut harness, &mut unused].map(|h| {
            match button {
                "水" => h.get_by_label("水").click(),
                color => h.get_by_label_contains(color).click(),
            }
            frames(h, 2);
            brush_sample(h, "band-refill-edited")
        });
        assert!(
            (0..3).all(|c| (got[c] - expected[c]).abs() < 0.02),
            "{button} が、見えている筆ではなく減った筆に効いた: {got:?} / {expected:?}"
        );
    }
    harness.get_by_label("拭う").click();
    frames(&mut harness, 2);
    let water = gauge_colors(&mut harness, "筆の水", "band-refill-wiped");
    assert_eq!(
        filled(&water),
        10,
        "拭うが、見えている満タンの筆ではなく減った筆に効いた"
    );
}

#[test]
fn eyedropper_adds_to_refilled_brush_when_auto_refill_is_on() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    harness.get_by_label("🔧 開発モード").click();
    frames(&mut harness, 2);
    click_in_panel(&mut harness, "筆を下ろすたびに含み直す");
    frames(&mut harness, 2);
    for v in [0.1, 0.3] {
        mouse_drag(&mut harness, 0.1, 0.9, v);
    }
    eyedropper_click(&mut harness, rect, (0.5, 0.3), egui::Modifiers::NONE);
    frames(&mut harness, 2);
    let water = gauge_colors(&mut harness, "筆の水", "eyedropper-refill");
    assert_eq!(
        filled(&water),
        20,
        "拾った色が、見えている満タンの筆ではなく減った筆に足された"
    );
}

#[test]
fn brush_band_tells_water_only_from_empty() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    let r = canvas_brush_radius(rect);
    let at = (0.5, 0.5);
    harness.get_by_label("水").click();
    hover_at(&mut harness, rect, at.0, at.1);
    let water = band_colors(&mut harness, rect, "band-water", at, r, &AROUND);
    let edge = band_colors(&mut harness, rect, "band-water", at, r + 2.2, &AROUND);
    harness.get_by_label("洗う").click();
    hover_at(&mut harness, rect, at.0, at.1);
    let empty = band_colors(&mut harness, rect, "band-empty", at, r, &AROUND);
    assert!(
        water.iter().all(|c| is_blue(*c)) && edge.iter().all(|c| is_colorless(*c)),
        "水だけの筆が、色のない帯と青い線で出ていない: 中央 {water:?} / 縁 {edge:?}"
    );
    assert!(
        empty.iter().all(|c| is_thin_track(*c)),
        "空の筆に色が出ているか、帯の跡がない: {empty:?}"
    );
}

#[test]
fn brush_band_takes_color_soaked_up_from_paper() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    let r = canvas_brush_radius(rect);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(HANSA_YELLOW).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.3);
    harness.get_by_label("洗う").click();
    mouse_drag(&mut harness, 0.3, 0.7, 0.3);
    hover_at(&mut harness, rect, 0.5, 0.8);
    let band = band_colors(&mut harness, rect, "band-soaked", (0.5, 0.8), r, &[0.06]);
    assert!(
        (40.0..75.0).contains(&hsv(band[0]).0) && hsv(band[0]).1 > 0.15,
        "吸った色が帯に出ない: {band:?}"
    );
}

#[test]
fn brush_band_stays_readable_on_thin_brush() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    resize_drag(&mut harness, -0.2);
    hover_at(&mut harness, rect, 0.5, 0.5);
    let band = band_colors(&mut harness, rect, "band-thin", (0.5, 0.5), 1.5, &AROUND);
    assert!(band.iter().all(|c| is_blue(*c)), "細い筆の帯: {band:?}");
}

#[test]
fn brush_band_appears_on_mixpad() {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    let pad = mixpad_rect(&harness);
    let r = 16.0 * pad.width() / 256.0;
    hover_at(&mut harness, pad, 0.5, 0.5);
    let band = band_colors(&mut harness, pad, "band-mixpad", (0.5, 0.5), r, &AROUND);
    assert!(band.iter().all(|c| is_blue(*c)), "混色皿の帯: {band:?}");
}

#[test]
fn brush_band_of_huge_brush_fits_in_mixpad() {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    resize_drag(&mut harness, 0.45);
    let pad = mixpad_rect(&harness);
    hover_at(&mut harness, pad, 0.5, 0.5);
    let band = band_colors(&mut harness, pad, "band-huge", (0.5, 0.5), 94.0, &AROUND);
    assert!(band.iter().all(|c| is_blue(*c)), "太い筆の帯: {band:?}");
}

#[test]
fn brush_band_is_only_for_painting_tool() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    let r = canvas_brush_radius(rect);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    let check = |harness: &mut Harness<'_, PaintApp>, shown: bool, name: &str| {
        hover_at(harness, rect, 0.5, 0.5);
        let band = band_colors(harness, rect, name, (0.5, 0.5), r, &AROUND);
        assert!(
            band.iter().all(|c| is_blue(*c) == shown),
            "{name}: {band:?}"
        );
    };
    check(&mut harness, true, "band-paint");
    for tool in ["削り", "消す", "吸い取り"] {
        harness.get_by_label(tool).click();
        check(&mut harness, false, &format!("band-{tool}"));
    }
    click_in_panel(&mut harness, "清書(ペン)");
    check(&mut harness, false, "band-pen");
}

#[test]
fn undo_redo_keys_follow_keymap() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.5), (0.8, 0.5)], 1.0);
    frames(&mut harness, 2);
    let inked = |h: &mut Harness<'_, PaintApp>, name: &str| -> bool {
        let c = canvas_color(h, name, &[(0.5, 0.5), (0.1, 0.1)]);
        luma(c[1]) - luma(c[0]) > 0.05
    };
    let ctrl_shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    let press = |h: &mut Harness<'_, PaintApp>, mods: egui::Modifiers, key: egui::Key| {
        h.key_press_modifiers(mods, key);
        frames(h, 2);
    };
    assert!(inked(&mut harness, "undo-keys-0"));

    press(&mut harness, egui::Modifiers::NONE, egui::Key::Z);
    assert!(inked(&mut harness, "undo-keys-1"), "Z だけで元に戻った");
    press(&mut harness, egui::Modifiers::COMMAND, egui::Key::Z);
    assert!(!inked(&mut harness, "undo-keys-2"), "Ctrl+Z で戻らない");
    press(&mut harness, ctrl_shift, egui::Key::Z);
    assert!(
        inked(&mut harness, "undo-keys-3"),
        "Ctrl+Shift+Z でやり直さない"
    );
    press(&mut harness, egui::Modifiers::COMMAND, egui::Key::Z);
    press(&mut harness, egui::Modifiers::COMMAND, egui::Key::Y);
    assert!(inked(&mut harness, "undo-keys-4"), "Ctrl+Y でやり直さない");
}

#[test]
fn line_layer_clear_undo_redo() {
    let mut harness = app();
    click_in_panel(&mut harness, "下書き(鉛筆)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.7), (0.8, 0.7)], 1.0);
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.5), (0.8, 0.5)], 1.0);
    frames(&mut harness, 2);

    let pen_line = (0.5, 0.5);
    let pencil_line = (0.5, 0.7);
    let later_pen_line = (0.5, 0.3);
    let paper = (0.1, 0.1);
    let at = [pen_line, pencil_line, later_pen_line, paper];
    let ink = |h: &mut Harness<'_, PaintApp>, name: &str| -> Vec<bool> {
        let c = canvas_color(h, name, &at);
        let paper = luma(c[3]);
        c[..3].iter().map(|&x| paper - luma(x) > 0.05).collect()
    };
    assert_eq!(ink(&mut harness, "line-clear-0"), [true, true, false]);

    click_in_panel(&mut harness, "このレイヤーをクリア");
    frames(&mut harness, 2);
    assert_eq!(
        ink(&mut harness, "line-clear-1"),
        [false, true, false],
        "ペンだけが消えていない"
    );

    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 2);
    assert_eq!(ink(&mut harness, "line-clear-2"), [true, true, false]);
    harness.get_by_label("やり直し").click();
    frames(&mut harness, 2);
    assert_eq!(ink(&mut harness, "line-clear-3"), [false, true, false]);

    pen_path(&mut harness, &[(0.2, 0.3), (0.8, 0.3)], 1.0);
    frames(&mut harness, 2);
    assert_eq!(ink(&mut harness, "line-clear-4"), [false, true, true]);
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 2);
    assert_eq!(
        ink(&mut harness, "line-clear-5"),
        [false, true, false],
        "クリア後の線を戻したらクリア前の線まで戻った"
    );
}

#[test]
fn pen_eraser_keeps_own_radius() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    let eraser_slider =
        |h: &Harness<'_, PaintApp>| h.query_all_by_label("消しゴムの太さ").count() > 0;
    assert!(!eraser_slider(&harness));
    pen_path(&mut harness, &[(0.2, 0.5), (0.8, 0.5)], 1.0);

    harness.get_by_label("消しゴム").click();
    frames(&mut harness, 2);
    assert!(
        eraser_slider(&harness),
        "消しゴム中に消しゴムの太さのスライダーが出ていない"
    );
    pen_path(&mut harness, &[(0.5, 0.3), (0.5, 0.7)], 1.0);
    harness.get_by_label("描く").click();
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.7), (0.8, 0.7)], 1.0);
    frames(&mut harness, 2);

    let between_pen_and_eraser_radius = 7.0 / 512.0;
    let outside_eraser_radius = 20.0 / 512.0;
    let at = [
        (0.5 + between_pen_and_eraser_radius, 0.5),
        (0.5 - between_pen_and_eraser_radius, 0.5),
        (0.5 + outside_eraser_radius, 0.5),
        (0.4, 0.7 + between_pen_and_eraser_radius),
        (0.1, 0.1),
    ];
    let before = canvas_color(&mut harness, "pen-eraser", &at);
    let ink = |c: [f32; 3]| luma(before[4]) - luma(c);
    assert!(
        ink(before[0]) < 0.03 && ink(before[1]) < 0.03,
        "消しゴムがペン幅より外まで消していない: {before:?}"
    );
    assert!(
        ink(before[2]) > 0.3,
        "消しゴムの外の線まで消えている: {before:?}"
    );
    assert!(
        ink(before[3]) < 0.03,
        "消しゴムを外したペンが太い: {before:?}"
    );

    for label in ["元に戻す", "元に戻す", "やり直し", "やり直し"] {
        harness.get_by_label(label).click();
        frames(&mut harness, 2);
    }
    let after = canvas_color(&mut harness, "pen-eraser-redo", &at);
    for (i, (b, a)) in before.iter().zip(&after).enumerate() {
        let d = (0..3).map(|c| (b[c] - a[c]).abs()).fold(0.0, f32::max);
        assert!(d < 0.02, "{:?} で引き直しが違う: {b:?} → {a:?}", at[i]);
    }
}

#[test]
fn line_select_moves_scales_and_undoes() {
    let mut harness = app();
    click_in_panel(&mut harness, "下書き(鉛筆)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.3, 0.3), (0.5, 0.3)], 1.0);
    pen_path(&mut harness, &[(0.3, 0.8), (0.5, 0.8)], 1.0);
    harness.get_by_label("範囲選択").click();
    frames(&mut harness, 2);

    let original_line = (0.4, 0.3);
    let moved_line = (0.45, 0.5);
    let shrunk_line = (0.3, 0.45);
    let original_line_left = (0.3, 0.3);
    let unselected_line = (0.4, 0.8);
    let paper = (0.9, 0.1);
    let at = [
        original_line,
        moved_line,
        shrunk_line,
        original_line_left,
        unselected_line,
        paper,
    ];
    let mut shot = 0;
    let mut ink = |h: &mut Harness<'_, PaintApp>| -> Vec<bool> {
        shot += 1;
        let c = canvas_color(h, &format!("line-select-{shot}"), &at);
        let paper = luma(c[5]);
        c[..5].iter().map(|&x| paper - luma(x) > 0.05).collect()
    };
    let original = [true, false, false, true, true];
    let moved = [false, true, false, false, true];
    let shrunk = [false, false, true, false, true];
    assert_eq!(ink(&mut harness), original);

    let select_and_move = |h: &mut Harness<'_, PaintApp>| {
        pen_path(h, &[(0.2, 0.2), (0.6, 0.4)], 1.0);
        pen_path(h, &[(0.4, 0.3), (0.4, 0.5)], 1.0);
        frames(h, 2);
    };
    select_and_move(&mut harness);
    assert_eq!(ink(&mut harness), moved, "囲んだ線だけが動いていない");

    harness.get_by_label("取り消し").click();
    frames(&mut harness, 2);
    assert_eq!(ink(&mut harness), original, "取り消しで戻っていない");

    select_and_move(&mut harness);
    harness.key_press(egui::Key::Enter);
    frames(&mut harness, 2);
    assert_eq!(ink(&mut harness), moved, "確定で絵が変わった");

    pen_path(&mut harness, &[(0.2, 0.4), (0.6, 0.6)], 1.0);
    pen_path(&mut harness, &[(0.6, 0.6), (0.4, 0.5)], 1.0);
    frames(&mut harness, 2);
    assert_eq!(ink(&mut harness), shrunk, "隅のドラッグで縮んでいない");
    harness.get_by_label("確定").click();
    frames(&mut harness, 2);
    assert_eq!(ink(&mut harness), shrunk);

    for (label, expect) in [
        ("元に戻す", moved),
        ("元に戻す", original),
        ("やり直し", moved),
        ("やり直し", shrunk),
    ] {
        harness.get_by_label(label).click();
        frames(&mut harness, 2);
        assert_eq!(ink(&mut harness), expect, "{label} で違う絵になった");
    }

    pen_path(&mut harness, &[(0.2, 0.4), (0.4, 0.5)], 1.0);
    pen_path(&mut harness, &[(0.3, 0.45), (0.4, 0.25)], 1.0);
    harness.get_by_label("描く").click();
    frames(&mut harness, 2);
    let c = canvas_color(
        &mut harness,
        "line-select-left",
        &[(0.4, 0.25), (0.3, 0.45), (0.9, 0.1)],
    );
    assert!(
        luma(c[2]) - luma(c[0]) > 0.05,
        "ツールを替えたら変形が消えた: {c:?}"
    );
    assert!(
        luma(c[2]) - luma(c[1]) < 0.05,
        "ツールを替えたら元の線が戻った: {c:?}"
    );
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 2);
    assert_eq!(
        ink(&mut harness),
        shrunk,
        "ツールを替えて確定した変形を元に戻せない"
    );
}

#[test]
fn line_select_rotates() {
    let mut harness = app_with_canvas(A6);
    click_in_panel(&mut harness, "下書き(鉛筆)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.3, 0.3), (0.5, 0.3)], 1.0);
    harness.get_by_label("範囲選択").click();
    frames(&mut harness, 2);

    let upright_top = (0.4, 0.24);
    let upright_bottom = (0.4, 0.36);
    let flat_left = (0.32, 0.3);
    let flat_right = (0.48, 0.3);
    let paper = (0.9, 0.1);
    let at = [upright_top, upright_bottom, flat_left, flat_right, paper];
    let mut shot = 0;
    let mut ink = |h: &mut Harness<'_, PaintApp>| -> Vec<bool> {
        shot += 1;
        let c = canvas_color(h, &format!("line-rotate-{shot}"), &at);
        let paper = luma(c[4]);
        c[..4].iter().map(|&x| paper - luma(x) > 0.05).collect()
    };
    let flat = [false, false, true, true];
    let upright = [true, true, false, false];
    assert_eq!(ink(&mut harness), flat);

    pen_path(&mut harness, &[(0.2, 0.2), (0.6, 0.4)], 1.0);
    // 「確定」のバーは出た最初のフレームだけ大きさが決まらず、ハンドルに重なる
    frames(&mut harness, 2);
    let knob_gap_px = 24.0;
    let knob = 0.2 - knob_gap_px / canvas_rect(&harness).height();
    pen_path(&mut harness, &[(0.4, knob), (0.5, 0.22), (0.58, 0.3)], 1.0);
    frames(&mut harness, 2);
    assert_eq!(ink(&mut harness), upright, "丸いハンドルで回っていない");

    harness.key_press(egui::Key::Enter);
    frames(&mut harness, 2);
    assert_eq!(ink(&mut harness), upright, "確定で絵が変わった");
    for (label, expect) in [("元に戻す", flat), ("やり直し", upright)] {
        harness.get_by_label(label).click();
        frames(&mut harness, 2);
        assert_eq!(ink(&mut harness), expect, "{label} で違う絵になった");
    }
}

#[test]
fn work_saved_with_multiply_opens_as_multiply() {
    let name = "e2e-multiply";
    remove_work_files(name);
    let [path, ..] = work_files(name);
    let (mut harness, dialog) = app_with_dialog();
    let toggle_dev_mode = |h: &mut Harness<'_, PaintApp>| {
        h.get_by_label("🔧 開発モード").click();
        frames(h, 3);
    };
    toggle_dev_mode(&mut harness);
    harness.get_by_label(MULTIPLY).click();
    frames(&mut harness, 2);
    toggle_dev_mode(&mut harness);
    save_work_as(&mut harness, &dialog, &path);

    let (mut reopened, dialog) = app_with_dialog();
    open_work(&mut reopened, &dialog, &path);
    remove_work_files(name);
    toggle_dev_mode(&mut reopened);
    assert_eq!(
        reopened.get_by_label(MULTIPLY).accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
}

#[test]
fn ctrl_s_overwrites_and_backup_restores() {
    let _alone = use_backup_dir_alone();
    let name = "e2e-ctrl-s";
    let [path, ..] = work_files(name);
    remove_work_files(name);

    let (mut harness, dialog) = app_with_dialog();
    paint_blue_line(&mut harness, 0.5);
    dialog.will_pick(&path);
    press_ctrl_s(&mut harness);
    let question = dialog.take_question();
    assert_eq!(
        (question.purpose, question.kind, question.file_name.as_str()),
        (Purpose::Save, FileKind::Work, "無題.kasane")
    );
    let works = path.parent().unwrap().canonicalize().unwrap();
    assert_eq!(question.folder, works);
    let first = std::fs::metadata(&path).expect("作品が保存されていない");

    std::thread::sleep(std::time::Duration::from_millis(50));
    mouse_drag(&mut harness, 0.3, 0.7, 0.3);
    press_ctrl_s(&mut harness);
    assert!(
        !dialog.was_asked(),
        "保存済みの作品で Ctrl+S がファイル選択を開いた"
    );
    let second = std::fs::metadata(&path).unwrap();
    assert!(
        second.modified().unwrap() > first.modified().unwrap(),
        "Ctrl+S で上書きされていない"
    );

    let backup = path
        .parent()
        .unwrap()
        .join("backup")
        .join("e2e-restore.kasane");
    std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(&backup);
    std::fs::copy(&path, &backup).unwrap();
    std::fs::remove_file(&path).unwrap();
    harness.get_by_label("ファイル").click();
    frames(&mut harness, 3);
    harness.get_by_label("全部消す…").click();
    frames(&mut harness, 3);
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "全部消す")
        .click();
    frames(&mut harness, 3);
    let blank = canvas_color(&mut harness, "restore-blank", &[(0.5, 0.5)])[0];
    assert!(lightness(blank) > 0.9, "全部消しても白くない: {blank:?}");
    harness.get_by_label("ファイル").click();
    frames(&mut harness, 3);
    harness.get_by_label("バックアップから復元…").click();
    frames(&mut harness, 3);
    harness.get_by_label("復元する").click();
    frames(&mut harness, 5);
    std::fs::remove_file(&backup).unwrap();
    remove_work_files(name);
    let restored = canvas_color(&mut harness, "restore", &[(0.5, 0.5)])[0];
    assert!(
        hsv(restored).1 > 0.15,
        "バックアップから絵が戻っていない: {restored:?}"
    );
    press_ctrl_s(&mut harness);
    assert_eq!(dialog.take_question().file_name, "e2e-restore.kasane");
}

fn use_backup_dir_alone() -> MutexGuard<'static, ()> {
    static BACKUP_DIR: Mutex<()> = Mutex::new(());
    BACKUP_DIR.lock().unwrap_or_else(PoisonError::into_inner)
}

fn paint_blue_line(harness: &mut Harness<'_, PaintApp>, v: f32) {
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(harness, 2);
    mouse_drag(harness, 0.3, 0.7, v);
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn click_menu(harness: &mut Harness<'_, PaintApp>, item: &str) {
    harness.get_by_label("ファイル").click();
    frames(harness, 3);
    harness.get_by_label_contains(item).click();
    frames(harness, 3);
}

#[test]
fn save_as_switches_to_the_chosen_file() {
    let dir = temp_dir("save-as");
    let [first, second] = ["一枚目.kasane", "二枚目.kasane"].map(|name| dir.join(name));
    let (mut harness, dialog) = app_with_dialog();
    paint_blue_line(&mut harness, 0.5);
    dialog.will_pick(&first);
    click_menu(&mut harness, "名前を付けて保存…");
    dialog.take_question();
    let saved = std::fs::read(&first).expect("選んだ場所に保存されていない");

    mouse_drag(&mut harness, 0.3, 0.7, 0.3);
    dialog.will_pick(&second);
    let ctrl_shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    harness.key_press_modifiers(ctrl_shift, egui::Key::S);
    frames(&mut harness, 3);
    let question = dialog.take_question();
    assert_eq!(question.file_name, "一枚目.kasane");
    assert_eq!(question.folder, dir);
    let copied = std::fs::read(&second).unwrap();

    mouse_drag(&mut harness, 0.3, 0.7, 0.7);
    press_ctrl_s(&mut harness);
    assert!(!dialog.was_asked());
    assert_eq!(std::fs::read(&first).unwrap(), saved, "元の作品が変わった");
    assert_ne!(
        std::fs::read(&second).unwrap(),
        copied,
        "上書き保存の先が切り替わっていない"
    );
    remove_outside_records("一枚目");
    remove_outside_records("二枚目");
}

#[test]
fn ctrl_o_opens_the_chosen_work_and_cancel_keeps_the_picture() {
    let dir = temp_dir("open");
    let path = dir.join("絵.kasane");
    let (mut harness, dialog) = app_with_dialog();
    paint_blue_line(&mut harness, 0.5);
    save_work_as(&mut harness, &dialog, &path);
    let ctrl_o = |harness: &mut Harness<'_, PaintApp>| {
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::O);
        frames(harness, 3);
    };

    ctrl_o(&mut harness);
    let question = dialog.take_question();
    assert_eq!(
        (question.purpose, question.kind, question.folder),
        (Purpose::Open, FileKind::Work, dir)
    );
    assert!(harness.query_by_label("破棄して開く").is_none());
    assert!(water(&harness) > 0.0, "やめたのに絵が消えた");

    let (mut other, dialog) = app_with_dialog();
    dialog.will_pick(&path);
    ctrl_o(&mut other);
    let opened = canvas_color(&mut other, "opened-work", &[(0.5, 0.5)])[0];
    assert!(hsv(opened).1 > 0.15, "絵が開かれていない: {opened:?}");
    remove_outside_records("絵");
}

#[test]
fn name_typed_without_extension_asks_before_overwriting() {
    let dir = temp_dir("no-extension");
    let existing = dir.join("夕焼け.v2.kasane");
    std::fs::write(&existing, b"old").unwrap();
    let (mut harness, dialog) = app_with_dialog();
    paint_blue_line(&mut harness, 0.5);
    save_work_as(&mut harness, &dialog, &dir.join("夕焼け.v2"));
    dialog.will_pick(&dir.join("夕焼け.v2"));
    harness.get_by_label("キャンセル").click();
    frames(&mut harness, 3);
    assert_eq!(dialog.take_question().file_name, "夕焼け.v2.kasane");
    assert_eq!(std::fs::read(&existing).unwrap(), b"old");
    harness.get_by_label("上書きする").click();
    frames(&mut harness, 3);
    assert_ne!(std::fs::read(&existing).unwrap(), b"old");
    remove_outside_records("夕焼け.v2");
}

#[test]
fn app_ignores_input_while_choosing_a_file() {
    let (mut harness, dialog) = app_with_dialog();
    paint_blue_line(&mut harness, 0.5);
    frames(&mut harness, 5);
    harness.get_by_label("にじみを止める").click();
    frames(&mut harness, 5);
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.2), (0.8, 0.25)], 0.6);
    frames(&mut harness, 2);
    let picture = |h: &Harness<'_, PaintApp>| h.state().debug_journal().unwrap().textures;
    let before = picture(&harness);
    dialog.stays_open.set(true);
    press_ctrl_s(&mut harness);
    dialog.take_question();

    mouse_drag(&mut harness, 0.2, 0.8, 0.3);
    pen_stroke(&mut harness, 0.2, 0.8, 0.7, 0.8);
    assert!(before == picture(&harness), "選んでいる間に描けた");
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    assert!(before == picture(&harness), "ボタンで元に戻った");
    for (mods, key) in [
        (egui::Modifiers::COMMAND, egui::Key::Z),
        (egui::Modifiers::SHIFT, egui::Key::D),
        (egui::Modifiers::NONE, egui::Key::F1),
        (egui::Modifiers::COMMAND, egui::Key::S),
    ] {
        harness.key_press_modifiers(mods, key);
        frames(&mut harness, 3);
        assert!(before == picture(&harness), "{key:?} で絵が変わった");
    }
    assert!(!dialog.was_asked(), "二重に開いた");

    dialog.stays_open.set(false);
    frames(&mut harness, 3);
    assert!(harness.query_by_label("操作説明").is_none());
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    frames(&mut harness, 3);
    assert!(before != picture(&harness), "閉じた後も操作できない");
}

#[test]
fn image_is_written_to_the_chosen_file() {
    let dir = temp_dir("image");
    let path = dir.join("印刷用.png");
    let (mut harness, dialog) = app_with_dialog();
    paint_blue_line(&mut harness, 0.5);
    dialog.will_pick(&path);
    click_menu(&mut harness, "画像を書き出す (PNG)…");
    let question = dialog.take_question();
    assert_eq!(
        (question.purpose, question.kind),
        (Purpose::Save, FileKind::Image)
    );
    assert!(question.file_name.ends_with(".png"));
    let png = std::fs::read(&path).expect("画像が書き出されていない");
    assert!(png.starts_with(b"\x89PNG"));

    click_menu(&mut harness, "画像を書き出す (PNG)…");
    assert_eq!(dialog.take_question().folder, dir, "前に選んだ場所でない");
}

#[test]
fn backup_picked_as_a_work_is_restored_instead() {
    let _alone = use_backup_dir_alone();
    let name = "e2e-picked-backup";
    let [work, ..] = work_files(name);
    let backup = work
        .with_file_name("backup")
        .join(work.file_name().unwrap());
    let (mut harness, dialog) = app_with_dialog();
    paint_blue_line(&mut harness, 0.5);
    std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
    save_work_as(&mut harness, &dialog, &backup);
    assert!(!backup.exists(), "自動バックアップのフォルダへ保存した");
    harness.get_by_label_contains("保存に失敗");
    harness.get_by_label("閉じる").click();
    frames(&mut harness, 3);
    save_work_as(&mut harness, &dialog, &work);
    std::fs::rename(&work, &backup).unwrap();

    open_work(&mut harness, &dialog, &backup);
    std::fs::remove_file(&backup).unwrap();
    remove_work_files(name);
    press_ctrl_s(&mut harness);
    let question = dialog.take_question();
    assert_eq!(question.file_name, format!("{name}.kasane"));
    assert!(question.folder.ends_with("works"), "{:?}", question.folder);

    std::fs::write(&backup, b"broken").unwrap();
    open_work(&mut harness, &dialog, &backup);
    std::fs::remove_file(&backup).unwrap();
    harness.get_by_label_contains("バックアップの形式が不正です");
    harness.get_by_label("閉じる").click();
    frames(&mut harness, 3);
    assert!(water(&harness) > 0.0, "開けなかったのに絵が消えた");
}

fn assert_journal_reproduces_canvas(harness: &Harness<'_, PaintApp>, name: &str) {
    let kasaneiro::app::JournalDebug {
        textures: actual,
        journal,
        base,
    } = harness.state().debug_journal().expect("記録");
    let state = render_state();
    let (mut replay, mut canvas) = kasaneiro::gpu::journal_replay::Replay::start(
        &journal,
        state.device.clone(),
        state.queue.clone(),
        state.target_format,
        store::assets::shader_dir(),
        base.as_deref(),
    )
    .expect("再生の準備");
    replay.run(&mut canvas).expect("再生");
    save(&canvas.snapshot().unwrap(), &format!("journal-{name}"));
    let replayed = canvas.export_state().unwrap();
    let diff = |a: &[f32], b: &[f32]| {
        assert_eq!(a.len(), b.len());
        a.iter()
            .zip(b)
            .filter(|(x, y)| x.to_bits() != y.to_bits())
            .count()
    };
    for (kind, label) in ["水", "浮遊顔料", "沈着顔料"].iter().enumerate() {
        let n = diff(&actual.wet[kind], &replayed.wet[kind]);
        assert_eq!(n, 0, "{name}: 湿レイヤー({label})が {n} 個の値で違う");
    }
    assert_eq!(
        actual.dried.len(),
        replayed.dried.len(),
        "{name}: 乾いた層の枚数"
    );
    for (i, (a, b)) in actual.dried.iter().zip(&replayed.dried).enumerate() {
        assert_eq!(diff(a, b), 0, "{name}: 乾いた層 {i} が違う");
    }
    for (i, label) in ["鉛筆", "ペン", "ハイライト"].iter().enumerate() {
        let n = diff(&actual.lines[i], &replayed.lines[i]);
        assert_eq!(n, 0, "{name}: 線画({label})が {n} 個の値で違う");
    }
    assert!(actual.base == replayed.base, "{name}: 下地が違う");
}

#[test]
fn journal_replay_matches_canvas() {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 20);
    let pad = mixpad_rect(&harness);
    harness.get_by_label_contains(HANSA_YELLOW).click();
    frames(&mut harness, 2);
    mouse_drag_in(&mut harness, pad, 0.2, 0.8, 0.5);
    mouse_drag(&mut harness, 0.3, 0.7, 0.45);
    frames(&mut harness, 20);
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 5);
    harness
        .get_by_label_contains("塗る色 3:")
        .click_modifiers(egui::Modifiers::SHIFT);
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.4, 0.8, 0.55);
    frames(&mut harness, 5);
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    mouse_drag(&mut harness, 0.35, 0.75, 0.6);
    frames(&mut harness, 10);
    harness.get_by_label("にじみを止める").click();
    frames(&mut harness, 5);
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.3), (0.8, 0.35)], 0.6);
    pen_path(&mut harness, &[(0.2, 0.7), (0.8, 0.65)], 0.4);
    frames(&mut harness, 2);
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    click_in_panel(&mut harness, "下書き(鉛筆)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.3, 0.2), (0.6, 0.8)], 0.5);
    click_in_panel(&mut harness, "このレイヤーをクリア");
    frames(&mut harness, 3);
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    click_in_panel(&mut harness, "水彩(乾く前)");
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.25, 0.75, 0.4);
    frames(&mut harness, 40);

    let shot = canvas_color(&mut harness, "journal-app", &[(0.5, 0.5)])[0];
    assert!(lightness(shot) < 0.95, "そもそも描けていない: {shot:?}");
    assert_journal_reproduces_canvas(&harness, "mixed");
}

fn press_ctrl_s(harness: &mut Harness<'_, PaintApp>) {
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    frames(harness, 3);
}

fn save_work_as(harness: &mut Harness<'_, PaintApp>, dialog: &FakeDialog, path: &Path) {
    dialog.will_pick(path);
    click_menu(harness, "名前を付けて保存…");
    dialog.take_question();
}

fn open_work(harness: &mut Harness<'_, PaintApp>, dialog: &FakeDialog, path: &Path) {
    dialog.will_pick(path);
    click_menu(harness, "開く…");
    dialog.take_question();
    if let Some(confirm) = harness.query_by_label("破棄して開く") {
        confirm.click();
        frames(harness, 3);
    }
}

fn outside_records(name: &str) -> Vec<PathBuf> {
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

fn remove_outside_records(name: &str) {
    for path in outside_records(name) {
        let _ = std::fs::remove_file(path);
    }
}

fn work_files(name: &str) -> [PathBuf; 3] {
    let works = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("works");
    [
        works.join(format!("{name}.kasane")),
        works.join("rec").join(format!("{name}.rec")),
        works.join("rec").join(format!("{name}.base")),
    ]
}

fn remove_work_files(name: &str) {
    for path in work_files(name) {
        let _ = std::fs::remove_file(path);
    }
}

#[test]
fn journal_continues_across_save_and_load() {
    let name = "e2e-journal-resume";
    remove_outside_records(name);
    let work = temp_dir("journal-resume").join(format!("{name}.kasane"));
    let (mut harness, dialog) = app_with_dialog();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 10);
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 3);
    mouse_drag(&mut harness, 0.3, 0.7, 0.4);
    frames(&mut harness, 10);
    save_work_as(&mut harness, &dialog, &work);
    assert!(work.is_file(), "作品が保存されていない");
    let records = outside_records(name);
    assert_eq!(records.len(), 1, "記録だけが残るはず: {records:?}");
    assert!(records[0].extension().is_some_and(|x| x == "rec"));

    mouse_drag(&mut harness, 0.2, 0.8, 0.7);
    frames(&mut harness, 5);
    open_work(&mut harness, &dialog, &work);
    harness.get_by_label_contains("塗る色 3:").click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.6);
    frames(&mut harness, 20);
    let kasaneiro::app::JournalDebug {
        journal,
        base: base_bytes,
        ..
    } = harness.state().debug_journal().unwrap();
    assert!(base_bytes.is_none(), "記録の続きなのに起点がある");
    let (header, _) = ::journal::read(&journal).unwrap();
    assert!(!header.base);
    assert_journal_reproduces_canvas(&harness, "resume");
    remove_outside_records(name);
}

#[test]
fn journal_starts_from_opened_work_without_record() {
    let name = "e2e-journal-base";
    remove_work_files(name);
    let [work, rec, base] = work_files(name);
    let (mut harness, dialog) = app_with_dialog();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 10);
    save_work_as(&mut harness, &dialog, &work);
    std::fs::remove_file(&rec).unwrap();

    open_work(&mut harness, &dialog, &work);
    mouse_drag(&mut harness, 0.3, 0.7, 0.4);
    frames(&mut harness, 10);
    let kasaneiro::app::JournalDebug {
        journal,
        base: base_bytes,
        ..
    } = harness.state().debug_journal().unwrap();
    assert!(::journal::read(&journal).unwrap().0.base);
    assert_eq!(
        base_bytes.as_deref(),
        Some(std::fs::read(&work).unwrap().as_slice()),
        "起点が開いた作品と違う"
    );
    assert_journal_reproduces_canvas(&harness, "base");

    let before = std::fs::read(&work).unwrap();
    press_ctrl_s(&mut harness);
    assert!(rec.is_file(), "記録が保存されていない");
    assert_eq!(std::fs::read(&base).unwrap(), before, "起点が上書きされた");
    assert_ne!(
        std::fs::read(&work).unwrap(),
        before,
        "作品が上書きされていない"
    );

    open_work(&mut harness, &dialog, &work);
    mouse_drag(&mut harness, 0.3, 0.7, 0.6);
    frames(&mut harness, 10);
    assert_journal_reproduces_canvas(&harness, "base-resume");
    remove_work_files(name);
}

#[test]
fn journal_does_not_grow_while_idle() {
    let mut harness = app();
    frames(&mut harness, 10);
    let before = harness.state().debug_journal().unwrap().journal.len();
    frames(&mut harness, 300);
    let after = harness.state().debug_journal().unwrap().journal.len();
    assert!(
        after <= before + 64,
        "何もしていないのに記録が増えた: {before} → {after} バイト"
    );
}

#[test]
fn timelapse_export_from_menu() {
    let ffmpeg = std::process::Command::new(kasaneiro::video::ffmpeg_path())
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ffmpeg {
        eprintln!("ffmpeg が見つからないので動画書き出しのテストを飛ばします");
        return;
    }
    let path = temp_dir("timelapse").join("制作過程.mp4");
    std::fs::write(&path, b"old").unwrap();
    let (mut harness, dialog) = app_with_dialog();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    click_menu(&mut harness, "制作過程の動画を書き出す (MP4)…");
    harness.get_by_label("30秒").click();
    dialog.will_pick(&path);
    harness.get_by_label("書き出す…").click();
    let mut saved = false;
    for _ in 0..600 {
        frames(&mut harness, 2);
        if harness.query_by_label_contains("動画を保存").is_some() {
            saved = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(saved, "動画の書き出しが終わらない");
    let video = std::fs::read(&path).unwrap();
    assert!(video.len() > 1000, "選んだ動画に上書きされていない");
    let files = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
    assert_eq!(files, 1, "書きかけの動画が残っている");
}

fn app_with_wet_stroke(prepare: impl FnOnce(&Harness<'_, PaintApp>)) -> Harness<'static, PaintApp> {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(PHTHALO_BLUE).click();
    frames(&mut harness, 2);
    prepare(&harness);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    harness
}

fn water(harness: &Harness<'_, PaintApp>) -> f32 {
    let state = harness.state().debug_journal().unwrap().textures;
    state.wet[0].iter().step_by(4).sum()
}

#[test]
fn repaint_does_not_advance_canvas() {
    let mut harness = app_with_wet_stroke(|_| {});
    let before = water(&harness);
    for _ in 0..5 {
        harness.render().expect("描画");
    }
    assert!(before > 0.0, "線が引けていない");
    assert_eq!(before, water(&harness), "描き直しただけで絵の具が進んだ");
    frames(&mut harness, 5);
    assert_ne!(
        before,
        water(&harness),
        "フレームを進めても絵の具が進まない"
    );
}

#[test]
fn discarded_ui_pass_keeps_input_and_time() {
    let plain = app_with_wet_stroke(|_| {});
    let discarding = app_with_wet_stroke(|harness| {
        harness.ctx.on_end_pass(
            "discard",
            std::sync::Arc::new(|ui: &mut egui::Ui| {
                if ui.ctx().current_pass_index() == 0 {
                    ui.ctx().request_discard("テスト");
                }
            }),
        );
    });
    let [plain, discarding] = [plain, discarding].map(|h| h.state().debug_journal().unwrap());
    assert!(
        plain.journal == discarding.journal,
        "組み直すと、流した命令が変わる"
    );
    assert!(
        plain.textures == discarding.textures,
        "組み直すと、紙の状態が変わる"
    );
}

#[test]
fn minimized_window_stops_time() {
    let mut harness = app_with_wet_stroke(|_| {});
    let minimize = |harness: &mut Harness<'_, PaintApp>, on: bool| {
        harness
            .input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .minimized = Some(on);
    };
    let before = water(&harness);
    minimize(&mut harness, true);
    frames(&mut harness, 5);
    assert_eq!(before, water(&harness), "最小化中に絵の具が進んだ");
    minimize(&mut harness, false);
    frames(&mut harness, 5);
    assert_ne!(before, water(&harness), "元に戻しても絵の具が進まない");
}
