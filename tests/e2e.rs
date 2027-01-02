mod common;
mod screen;

use common::*;
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use kasaneiro::app::PaintApp;
use screen::*;
use std::path::PathBuf;

fn gpu() -> &'static TestGpu {
    test_gpu()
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

fn band_colors(
    harness: &mut Harness<'_, PaintApp>,
    rect: egui::Rect,
    name: &str,
    at: (f32, f32),
    brush_radius: f32,
    turns: &[f32],
) -> Vec<[f32; 3]> {
    rect_color(
        harness,
        rect,
        name,
        &cursor_band_points(rect, at, brush_radius, turns),
    )
}

fn brush_sample(harness: &mut Harness<'_, PaintApp>, name: &str) -> [f32; 3] {
    let rect = harness.get_by_label("筆の中身").rect();
    rect_color(harness, rect, name, &[(0.5, 0.5)])[0]
}

fn eyedropper_click(
    harness: &mut Harness<'_, PaintApp>,
    rect: egui::Rect,
    uv: (f32, f32),
    modifiers: egui::Modifiers,
) {
    eyedropper_hold(harness, rect, uv, modifiers, 1);
}

fn eyedropper_hold(
    harness: &mut Harness<'_, PaintApp>,
    rect: egui::Rect,
    uv: (f32, f32),
    modifiers: egui::Modifiers,
    held_frames: usize,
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
    frames(harness, held_frames);
    harness.event(button(false));
    frames(harness, 2);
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
fn mouse_drag_paints_on_canvas() {
    let mut harness = app();
    harness.get_by_label_contains(BLUE_SLOT).click();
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
fn rotated_canvas_shows_paint_where_dragged() {
    let mut harness = app();
    replace_default_canvas(&mut harness, A6);
    click_in_panel(&mut harness, "回転");
    frames(&mut harness, 2);
    for _ in 0..6 {
        harness.get_by_label("+15°").click_accesskit();
        frames(&mut harness, 2);
    }
    click_in_panel(&mut harness, "水");
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 5);
    let colors = canvas_color(
        &mut harness,
        "rotated",
        &[(0.4, 0.5), (0.5, 0.5), (0.6, 0.5), (0.5, 0.62)],
    );
    assert!(
        colors[..3].iter().all(|c| {
            let (hue, saturation, _) = hsv(*c);
            (170.0..260.0).contains(&hue) && saturation > 0.15
        }),
        "ドラッグした位置が青くない: {colors:?}"
    );
    assert!(
        lightness(colors[3]) > 0.9,
        "線から離れた位置に色が付いた: {colors:?}"
    );
}

#[test]
fn dried_paint_and_every_line_layer_show_on_canvas() {
    let mut harness = app();
    let paper = canvas_color(&mut harness, "layers-paper", &[(0.5, 0.5)])[0];
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 5);
    let on_paint = (0.5, 0.5);
    let dried = canvas_color(&mut harness, "layers-dried", &[on_paint])[0];
    assert!(is_blue(dried), "乾かした色が見えない: {dried:?}");

    for (layer, u) in [("下書き(鉛筆)", 0.2), ("清書(ペン)", 0.8)] {
        click_in_panel(&mut harness, layer);
        frames(&mut harness, 2);
        pen_path(&mut harness, &[(u, 0.3), (u, 0.7)], 1.0);
        frames(&mut harness, 2);
        let line = canvas_color(&mut harness, "layers-line", &[(u, 0.6)])[0];
        assert!(
            lightness(line) < lightness(paper) - 0.1,
            "{layer} の線が見えない: {line:?} / 紙 {paper:?}"
        );
    }
    click_in_panel(&mut harness, "ハイライト(白)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.5, 0.3), (0.5, 0.7)], 1.0);
    frames(&mut harness, 2);
    let highlight = canvas_color(&mut harness, "layers-highlight", &[on_paint])[0];
    assert!(
        lightness(highlight) > lightness(dried) + 0.1,
        "ハイライトが見えない: {highlight:?} / 下の色 {dried:?}"
    );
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
fn eyedropper_adds_and_shift_switches() {
    let mut harness = app();
    harness
        .get_by_label_contains(BLUE_SLOT)
        .click_modifiers(egui::Modifiers::SHIFT);
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.2);
    frames(&mut harness, 30);
    let rect = canvas_rect(&harness);

    harness
        .get_by_label_contains(YELLOW_SLOT)
        .click_modifiers(egui::Modifiers::SHIFT);
    eyedropper_click(&mut harness, rect, (0.5, 0.2), egui::Modifiers::NONE);
    mouse_drag(&mut harness, 0.2, 0.8, 0.5);

    harness
        .get_by_label_contains(YELLOW_SLOT)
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
fn holding_eyedropper_takes_denser_mix() {
    let mut harness = app();
    harness.get_by_label_contains(YELLOW_SLOT).click();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.2);
    frames(&mut harness, 30);
    let rect = canvas_rect(&harness);
    for (held_frames, y) in [(1, 0.4), (10, 0.6), (240, 0.8)] {
        harness.get_by_label("洗う").click();
        eyedropper_hold(
            &mut harness,
            rect,
            (0.5, 0.2),
            egui::Modifiers::NONE,
            held_frames,
        );
        mouse_drag(&mut harness, 0.2, 0.8, y);
    }
    frames(&mut harness, 60);
    let colors = canvas_color(
        &mut harness,
        "eyedropper-hold",
        &[(0.5, 0.4), (0.5, 0.6), (0.5, 0.8)],
    );
    let (clicked, slow_click, held) = (hsv(colors[0]), hsv(colors[1]), hsv(colors[2]));
    assert!(
        (slow_click.2 - clicked.2).abs() < 0.03,
        "ゆっくりクリックしただけで濃さが変わった: {clicked:?} / {slow_click:?}"
    );
    assert!(
        held.2 < clicked.2 - 0.15,
        "押し続けて取った色が濃くない: 1回 {clicked:?} / 押し続け {held:?}"
    );
}

#[test]
fn mixpad_mixes_and_eyedropper_picks() {
    let mut harness = app();
    let pad = mixpad_rect(&harness);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(YELLOW_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag_in(&mut harness, pad, 0.2, 0.8, 0.5);
    harness.get_by_label("水").click();
    harness
        .get_by_label_contains(BLUE_SLOT)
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
fn brush_band_shows_color_and_shrinks_while_painting() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    let r = canvas_brush_radius(rect);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(BLUE_SLOT).click();
    hover_at(&mut harness, rect, 0.5, 0.8);
    let full = band_colors(&mut harness, rect, "band-full", (0.5, 0.8), r, &AROUND);
    assert!(full.iter().all(|c| is_blue(*c)), "満タンの青: {full:?}");

    let gauges = |h: &mut Harness<'_, PaintApp>, name: &str| {
        ["筆の色", "筆の水"].map(|label| {
            let rect = h.get_by_label(label).rect();
            filled(&rect_color(h, rect, name, &gauge_points_left_to_right()))
        })
    };
    let [full_pigment, full_water] = gauges(&mut harness, "gauge-full");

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
    let [pigment, water] = gauges(&mut harness, "gauge-used");
    assert!(
        pigment < full_pigment && water < full_water,
        "塗ってもゲージが減らない: 色 {full_pigment} → {pigment} / 水 {full_water} → {water}"
    );
    let painted = canvas_color(&mut harness, "band-painted", &[(0.11, 0.1)])[0];
    assert!(
        (hsv(painted).0 - hsv(full[0]).0).abs() < 15.0
            && (lightness(painted) - lightness(full[0])).abs() < 0.12,
        "帯の色が塗った色と違う: 帯 {:?} / 紙 {painted:?}",
        full[0]
    );
}

#[test]
fn brush_band_and_sample_match_next_stroke_after_quick_stroke() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    let r = canvas_brush_radius(rect);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(BLUE_SLOT).click();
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
    harness.get_by_label_contains(BLUE_SLOT).click();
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
    unused.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut unused, 2);
    for button in ["水", YELLOW_SLOT] {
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
    let gauge = harness.get_by_label("筆の水").rect();
    let water = rect_color(
        &mut harness,
        gauge,
        "band-refill-wiped",
        &gauge_points_left_to_right(),
    );
    assert_eq!(
        filled(&water),
        10,
        "拭うが、見えている満タンの筆ではなく減った筆に効いた"
    );
}

#[test]
fn brush_band_takes_color_soaked_up_from_paper() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    let r = canvas_brush_radius(rect);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(YELLOW_SLOT).click();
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

fn assert_journal_reproduces_canvas(harness: &Harness<'_, PaintApp>, name: &str) {
    let kasaneiro::app::JournalDebug {
        textures: actual,
        journal,
        base,
    } = harness.state().debug_journal().expect("記録");
    let state = render_state_on(gpu());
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
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 20);
    let pad = mixpad_rect(&harness);
    harness.get_by_label_contains(YELLOW_SLOT).click();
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

#[test]
fn journal_continues_across_save_and_load() {
    let name = "e2e-journal-resume";
    remove_outside_records(name);
    let work = temp_dir("journal-resume").join(format!("{name}.kasane"));
    let (mut harness, dialog) = app_with_dialog();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(BLUE_SLOT).click();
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
    assert!(records.is_empty(), "記録は作品に入るはず: {records:?}");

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
}

#[test]
fn journal_starts_from_opened_work_without_record() {
    let name = "e2e-journal-base";
    remove_work_files(name);
    let [work, rec, base] = work_files(name);
    let (mut harness, dialog) = app_with_dialog();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 10);
    save_work_as(&mut harness, &dialog, &work);
    let mut without_record = ::work::decode(&std::fs::read(&work).unwrap()).unwrap();
    assert!(without_record.journal.take().is_some());
    std::fs::write(&work, ::work::encode(&without_record).unwrap()).unwrap();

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

/// コマ1つにつき1行出る形式へ流して数える
fn video_frames(path: &std::path::Path) -> u64 {
    let out = std::process::Command::new(kasaneiro::video::ffmpeg_path())
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "framecrc", "-"])
        .output()
        .unwrap();
    let lines = String::from_utf8(out.stdout).unwrap();
    lines.lines().filter(|l| !l.starts_with('#')).count() as u64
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
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    click_menu(&mut harness, "制作過程の動画を書き出す (MP4)…");
    let steps = journal::outline(&harness.state().debug_journal().unwrap().journal)
        .unwrap()
        .steps();
    harness.get_by_label("10倍速").click();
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
    let hold = u64::from(timelapse::HOLD_SECS * timelapse::FPS);
    let shots = video_frames(&path) - hold;
    assert!(
        shots < steps / 10,
        "10倍速になっていない: {steps} ステップで {shots} コマ"
    );
    let files = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
    assert_eq!(files, 1, "書きかけの動画が残っている");
}
