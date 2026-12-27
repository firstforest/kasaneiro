use crate::common::*;
use eframe::egui;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, wgpu::WgpuTestRenderer};
use kasaneiro::app::PaintApp;
use std::path::PathBuf;

pub(crate) const HANSA_YELLOW: &str = "塗る色 1:";
pub(crate) const PHTHALO_BLUE: &str = "塗る色 2:";
pub(crate) const A6: &str = "A6 縦(768×1088 → 1152×1632)";

pub(crate) fn app() -> Harness<'static, PaintApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1100.0, 780.0))
        // 既定の 0.25 秒/フレームでは、ダブルクリックの判定(0.3 秒)を超える
        .with_step_dt(1.0 / 60.0)
        .renderer(WgpuTestRenderer::from_render_state(render_state_on(
            crate::gpu(),
        )))
        .build_eframe(|cc| PaintApp::new(cc));
    frames(&mut harness, 3);
    harness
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

/// 何も描かれていない紙の明度は 0.94
pub(crate) fn is_thin_track(c: [f32; 3]) -> bool {
    is_colorless(c) && lightness(c) < 0.9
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

/// 上から時計回りに `turns` 周した所の、筆の輪の外側の帯の位置
pub(crate) fn band_points(
    rect: egui::Rect,
    at: (f32, f32),
    brush_radius: f32,
    turns: &[f32],
) -> Vec<(f32, f32)> {
    let radius = (brush_radius + 6.0).max(15.0);
    turns
        .iter()
        .map(|t| {
            let d = radius * egui::Vec2::angled((t - 0.25) * std::f32::consts::TAU) / rect.size();
            (at.0 + d.x, at.1 + d.y)
        })
        .collect()
}

/// 右下はマウスの矢印に隠れる
pub(crate) const AROUND: [f32; 4] = [0.125, 0.5, 0.625, 0.875];

/// ゲージの左端から右端までを20等分した所
pub(crate) fn gauge_points() -> Vec<(f32, f32)> {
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
