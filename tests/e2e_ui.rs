//! UI 込みの e2e: アプリ全体(PaintApp)を egui_kittest でウィンドウなしに起動し、
//! 実際のポインタ入力・クリックで操作して画面(wgpu で描画した画像)と UI の状態を確かめる。
//! 要素は AccessKit の名前(ボタンの文字、キャンバス・色スウォッチに付けた名前)で引く。
//! 描いた結果の画像は target/tmp/e2e/ui-*.png に書き出す。

mod common;

use common::*;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, wgpu::WgpuTestRenderer};
use kasaneiro::app::PaintApp;
use std::path::PathBuf;

fn app() -> Harness<'static, PaintApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1100.0, 780.0))
        // 実機と同じ 60fps のテンポ(既定 0.25 秒/フレームではダブルクリック判定 0.3 秒を超え、
        // 筆の含み(stable_dt で減る)も実機と違う速さで尽きる)
        .with_step_dt(1.0 / 60.0)
        .renderer(WgpuTestRenderer::from_render_state(render_state()))
        .build_eframe(|cc| PaintApp::new(cc));
    frames(&mut harness, 3);
    harness
}

fn frame(harness: &mut Harness<'_, PaintApp>) {
    harness.step();
    wait_for_gpu();
}

/// `n` フレーム進める。常時再描画するアプリなので run()(収束待ち)は使わない
fn frames(harness: &mut Harness<'_, PaintApp>, n: usize) {
    for _ in 0..n {
        frame(harness);
    }
    harness.render().expect("描画");
}

fn canvas_rect(harness: &Harness<'_, PaintApp>) -> egui::Rect {
    harness.get_by_label("キャンバス").rect()
}

/// パネルの項目(レイヤー・折りたたみの見出し・ツール欄の末尾のボタン)を押す。スクロール域の下のほうの項目は窓の外に出うるので、
/// 見える所まで送ってから押す
fn click_in_panel(harness: &mut Harness<'_, PaintApp>, name: &str) {
    harness.get_by_label(name).scroll_to_me();
    // スクロールはアニメーションするので、止まってから位置を引き直して押す
    frames(harness, 30);
    harness.get_by_label(name).click();
}

fn mixpad_rect(harness: &Harness<'_, PaintApp>) -> egui::Rect {
    harness.get_by_label("混色皿の紙").rect()
}

/// 画面を描画して、キャンバス矩形内の点(0..1 の相対位置)の色を読む
fn canvas_color(
    harness: &mut Harness<'_, PaintApp>,
    name: &str,
    at: &[(f32, f32)],
) -> Vec<[f32; 3]> {
    let rect = canvas_rect(harness);
    rect_color(harness, rect, name, at)
}

/// 画面を描画して、矩形内の点(0..1 の相対位置)の色を読む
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

/// マウスでキャンバス上を (u0,v)→(u1,v) へドラッグする(相対位置)
fn mouse_drag(harness: &mut Harness<'_, PaintApp>, u0: f32, u1: f32, v: f32) {
    let rect = canvas_rect(harness);
    mouse_drag_in(harness, rect, u0, u1, v);
}

/// マウスで矩形内を (u0,v)→(u1,v) へドラッグする(相対位置)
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

/// ペン(筆圧付き Touch)でキャンバス上を (u0,v)→(u1,v) へ引く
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

/// 起動するとシェーダーが通り、白紙のキャンバスが表示される
#[test]
fn starts_with_blank_canvas() {
    let mut harness = app();
    let colors = canvas_color(&mut harness, "start", &[(0.5, 0.5), (0.2, 0.8)]);
    for c in &colors {
        assert!(
            lightness(*c) > 0.9 && hsv(*c).1 < 0.1,
            "紙の白でない: {colors:?}"
        );
    }
}

/// 「かさねおとへ送る」を入れて描くと、筆の色・ストローク・乾燥の合図がこの順に届く。
/// 切ると届かなくなる。かさねおとが動いていてポートを使えないときは飛ばす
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

/// ヘルプメニューと F1 で操作説明が開き、keymap の表がそのまま並ぶ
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
    // モーダルは閉じてもしばらくフェードアウトで残る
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

/// マウスでドラッグすると、その線の上にだけ色が乗る(入力 → splat → シミュ → 表示の一周)
#[test]
fn mouse_drag_paints_on_canvas() {
    let mut harness = app();
    harness.get_by_label_contains("塗る色 2:").click(); // フタロブルー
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

/// 筆の中身で濃さを描き分けられる: 水に浸してから青を取った線 > 水に浸して薄めた線 > 洗って水だけにした筆の線(ほぼ紙の白)。
/// 色を取っても水は変わらないので、起動時の空の筆はまず水に浸す
#[test]
fn brush_load_controls_density() {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains("塗る色 2:").click();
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

/// 色スウォッチの押下は今の色に足す(筆の中で混ざる)、Shift+押下は持ち替え(筆の顔料を捨ててその色だけにする)。
/// 黄 → Shift+青と押した筆の線は青のまま、そこへ黄を足した筆の線は緑寄りになる
#[test]
fn swatch_mixes_and_shift_switches() {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains("塗る色 1:").click(); // ハンザイエロー
    harness
        .get_by_label_contains("塗る色 2:")
        .click_modifiers(egui::Modifiers::SHIFT); // フタロブルーに持ち替え
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.3);
    harness.get_by_label_contains("塗る色 1:").click(); // 黄を足す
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

/// スポイトは筆に顔料を取る: 黄+青で塗った緑の所を拾うと、洗った筆が同じ緑で塗れる。
/// パレットは変わらない(拾った後に Shift で持ち替えた黄スウォッチの線は黄のまま)
#[test]
fn eyedropper_copies_pigment_to_brush() {
    let mut harness = app();
    harness.get_by_label_contains("塗る色 1:").click(); // ハンザイエロー
    harness.get_by_label_contains("塗る色 2:").click(); // フタロブルーを足す
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.2);
    frames(&mut harness, 30);

    harness.get_by_label("洗う").click();
    let rect = canvas_rect(&harness);
    eyedropper_click(&mut harness, rect, (0.5, 0.2), egui::Modifiers::NONE);
    mouse_drag(&mut harness, 0.2, 0.8, 0.5);

    harness
        .get_by_label_contains("塗る色 1:")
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

/// ツールバーのスポイトを待機させ、`rect` の中の `uv` を `modifiers` を押しながらクリックする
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

/// スポイトのクリックは拾った配合を今の筆に足し、Shift+クリックは持ち替える(スウォッチと同じ割り当て)。
/// 青の所を黄の筆で拾うと、足した筆は黄と混ざって緑寄りに、持ち替えた筆は元の青のまま塗れる
#[test]
fn eyedropper_adds_and_shift_switches() {
    let mut harness = app();
    harness
        .get_by_label_contains("塗る色 2:")
        .click_modifiers(egui::Modifiers::SHIFT); // フタロブルー
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.2);
    frames(&mut harness, 30);
    let rect = canvas_rect(&harness);

    harness
        .get_by_label_contains("塗る色 1:")
        .click_modifiers(egui::Modifiers::SHIFT); // ハンザイエロー
    eyedropper_click(&mut harness, rect, (0.5, 0.2), egui::Modifiers::NONE);
    mouse_drag(&mut harness, 0.2, 0.8, 0.5);

    harness
        .get_by_label_contains("塗る色 1:")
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

/// 混色皿で混ぜた色をスポイトで拾ってキャンバスに塗れる。皿で黄を塗った上へ濡れているうちに青を重ねると
/// 皿の中で黄より緑寄りに混ざり、そこを拾った筆の線は皿と同じ色相になる。皿に塗ってもキャンバスには何も乗らない
#[test]
fn mixpad_mixes_and_eyedropper_picks() {
    let mut harness = app();
    let pad = mixpad_rect(&harness);
    harness.get_by_label("水").click();
    harness.get_by_label_contains("塗る色 1:").click(); // ハンザイエロー
    frames(&mut harness, 2);
    mouse_drag_in(&mut harness, pad, 0.2, 0.8, 0.5);
    harness.get_by_label("水").click();
    harness
        .get_by_label_contains("塗る色 2:")
        .click_modifiers(egui::Modifiers::SHIFT); // フタロブルーに持ち替え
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

/// ペンの筆圧が線の太さに効く(弱い筆圧の線は強い筆圧の線より細い)。濃さは筆圧でほぼ変わらず、
/// 線の中心の1点は混ざりムラ(mix_mottle)で揺れるので比べない
#[test]
fn pen_pressure_changes_stroke() {
    let mut harness = app();
    harness.get_by_label_contains("塗る色 2:").click();
    frames(&mut harness, 2);
    pen_stroke(&mut harness, 0.2, 0.8, 0.3, 1.0);
    frames(&mut harness, 5);
    pen_stroke(&mut harness, 0.2, 0.8, 0.7, 0.15);
    frames(&mut harness, 60);
    // 中心から少し外した位置: 強い線の幅の内側で、弱い線の幅の外側
    let colors = canvas_color(&mut harness, "pen", &[(0.5, 0.33), (0.5, 0.73)]);
    let ink = |c: [f32; 3]| 1.0 - lightness(c);
    assert!(
        ink(colors[0]) > ink(colors[1]) + 0.1,
        "筆圧の差が線の太さに出ていない: 強={:?} 弱={:?}",
        colors[0],
        colors[1]
    );
}

/// 勢いよく払ってペンが離れるとき、winit は離れる直前にまとめて届いた位置を筆圧 0 で送り、
/// 筆圧 0 は `force: None` になる。それを筆圧のない入力(1.0)と取り違えず、末尾が太く丸くならない
#[test]
fn pen_lift_without_force_does_not_fatten_tail() {
    let mut harness = app();
    harness.get_by_label_contains("塗る色 2:").click();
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
    // 離れる瞬間: 直前の位置が筆圧なしで届き、続けて End(実機では1フレームにまとめて届くが、
    // kittest は1フレームに積んだイベントを別々のパスで処理し、描かれないパスの splat が捨てられる)
    for u in [0.65, 0.7, 0.75, 0.8] {
        harness.event(touch(u, egui::TouchPhase::Move, None));
        frame(&mut harness);
    }
    harness.event(touch(0.8, egui::TouchPhase::End, None));
    frame(&mut harness);
    frames(&mut harness, 60);
    // 線の中心から外した位置: 筆圧 1.0 の太さなら塗られ、筆圧 0.15 の細さなら紙のまま
    let colors = canvas_color(&mut harness, "pen-lift", &[(0.4, 0.53), (0.72, 0.53)]);
    let ink = |c: [f32; 3]| 1.0 - lightness(c);
    assert!(
        ink(colors[1]) < ink(colors[0]) + 0.05,
        "ペンを離した所が太くなっている: 胴={:?} 末尾={:?}",
        colors[0],
        colors[1]
    );
}

/// ツールボタンを押すと選択中ツールが切り替わり、そのツールのスライダーが出る
#[test]
fn tool_button_switches_tool() {
    let mut harness = app();
    let shown = |h: &Harness<'_, PaintApp>, name| h.query_all_by_label(name).count() > 0;
    assert!(shown(&harness, "筆の含み") && !shown(&harness, "削りの強さ"));
    harness.get_by_label("削り").click();
    frames(&mut harness, 2);
    assert!(shown(&harness, "削りの強さ") && !shown(&harness, "筆の含み"));
}

/// 「色をつくる」ボタンで選択中スロット(最後に押した色スウォッチ)の編集モーダルが開き、
/// 閉じるで閉じる。色スウォッチを2回続けて押してもモーダルは開かない
#[test]
fn color_edit_button_opens_modal_for_selected_slot() {
    let mut harness = app();
    let swatch = harness.get_by_label_contains("塗る色 3:").rect().center();
    harness.event(egui::Event::PointerMoved(swatch));
    frame(&mut harness);
    // ダブルクリックの間隔で押す・離すを2回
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

/// 色スウォッチの右クリックメニュー「この色をつくる」で、その色の編集モーダルが開く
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

/// 「乾かす(固定)」で乾燥レイヤーに焼き込んでも色は残る。濡れ色(水量で最大 12% 暗く
/// 表示。display.wgsl)が抜けて少し明るくなるだけで、色相は変わらない
#[test]
fn dry_keeps_painted_color() {
    let mut harness = app();
    harness.get_by_label_contains("塗る色 2:").click();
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

/// 新規キャンバスで A4 縦を選ぶと、キャンバス枠が縦長(A4 の縦横比)になり、ドラッグした位置に色が出る。
/// 表示を 90° 回しても、画面でドラッグした線の上に色が出る(入力と表示が同じ写像を通る)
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
    harness.get_by_label_contains("塗る色 2:").click();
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

    // 表示を +90° 回してから画面の横方向へドラッグする(キャンバス上では縦の線になる)
    click_in_panel(&mut harness, "回転");
    frames(&mut harness, 2);
    for _ in 0..6 {
        harness.get_by_label("+15°").click_accesskit();
        frames(&mut harness, 2);
    }
    frames(&mut harness, 2);
    // 1本目で減った筆を水に浸して青を足す
    click_in_panel(&mut harness, "水");
    harness.get_by_label_contains("塗る色 2:").click();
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

/// 水彩(乾く前)の「このレイヤーをクリア」で紙の白に戻り、続けて押しても元に戻すで色が戻る
#[test]
fn wet_layer_clear_and_undo() {
    let mut harness = app();
    harness.get_by_label_contains("塗る色 2:").click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    let painted = canvas_color(&mut harness, "wet-clear-before", &[(0.5, 0.5)])[0];
    assert!(
        lightness(painted) < 0.9,
        "そもそも描けていない: {painted:?}"
    );

    // 続けて2回押しても、2回目は空の状態で退避を上書きしない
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
    harness.get_by_label_contains("塗る色 2:").click();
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
    harness.get_by_label_contains("塗る色 2:").click();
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

/// 乾いた層の「この層を削除…」→「削除する」で、その層が消えて紙の白に戻る
#[test]
fn dried_layer_delete() {
    let mut harness = app();
    harness.get_by_label_contains("塗る色 2:").click();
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

/// キーだけで塗って乾かせる: 2 を押している間に青を取り、Shift+D で乾いた層になる。
/// 押しっぱなしのキーリピートでは層が増えない。P で左右のパネルが隠れてキャンバスが広がり、もう一度で戻る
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
    // ツールバーを描いていなくても色のキーが効く(黄に持ち替えて塗る)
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
    // 知らせが出てもキャンバスの大きさは変わらない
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

/// 何も描いていない水彩は乾かせない(空の層が増えない)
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

    harness.get_by_label_contains("塗る色 2:").click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 2);
    assert!(!disabled(&harness));
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 5);
    assert!(harness.query_by_label("乾いた層 1").is_some());
    assert!(disabled(&harness), "続けて乾かすと空の層が増える");
}

/// 非表示の線画レイヤーに描くと、表示に戻る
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

/// 記録の再生は絵を消すので、描いてあるときだけ確認する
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

/// 読み込んでいない既存のパレットと同じ名前では、確認するまで保存しない
#[test]
fn saving_over_another_palette_asks_first() {
    let mut harness = app();
    let file = PathBuf::from("assets/palettes/favorite-vivid.json");
    let before = std::fs::read(&file).expect("既定のパレット");
    harness.get_by_label("パレット名").click();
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

/// スポイトの待機は Esc とボタンの再押下でやめられる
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

/// 下地への統合は、確認のボタンを押すまで実行されない
#[test]
fn merge_into_base_asks_first() {
    let mut harness = app();
    harness.get_by_label_contains("塗る色 2:").click();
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

/// 色を入れ替えても「前の4色に戻す」で戻り、もう一度押すと入れ替えた後の色になる
#[test]
fn replaced_palette_can_be_swapped_back() {
    let mut harness = app();
    let first = |h: &Harness<'_, PaintApp>| {
        h.get_by_label_contains("塗る色 1:")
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

/// キャンバスから拾った色に名前を付け直しても、「前の4色に戻す」で拾う前の4色へ戻る
#[test]
fn picked_color_can_be_reverted_after_renaming() {
    let mut harness = app();
    let first = |h: &Harness<'_, PaintApp>| {
        h.get_by_label_contains("塗る色 1:")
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

/// モーダルを開いている間のキーは、裏の絵にも別のモーダルにも効かない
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

/// 再生で4色が替わっても「前の4色に戻す」で戻り、再生の途中で乾かした後の色も乾かせる
#[test]
fn replay_keeps_previous_palette_and_can_be_dried_midway() {
    let mut harness = app();
    let first = |h: &Harness<'_, PaintApp>| {
        h.get_by_label_contains("塗る色 1:")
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

/// 再生中に絵を消す・線画レイヤーを選ぶと再生は止まる(続きが新しい絵や線画へ描かれない)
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

/// 使い方のログ: 描く・部品を押す・キーを押す・断られる・モーダルを閉じる・印を付けるが、1回ずつ残る。
/// UI を組み直すフレームがあっても二重に数えず、ユーザーの付けた名前は残らない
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
    // 空の水彩は乾かせない
    harness.key_down_modifiers(egui::Modifiers::SHIFT, egui::Key::D);
    harness.key_up(egui::Key::D);
    frames(&mut harness, 3);
    harness.get_by_label_contains("塗る色 2:").click();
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

/// ログでキーとボタンを同じ名前にそろえる表が、画面のボタンの名前とずれていない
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

/// 解析用キャプチャ: 描いてウィンドウを閉じようとすると、閉じる前に記録一式を書き出してから閉じる
/// (テストの描画では UI スクショが届かないので、待ちきれずに閉じる経路を通る。log.txt は main のログ初期化が作るので見ない)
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
    harness.get_by_label_contains("塗る色 2:").click();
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

/// ペン(筆圧付き Touch)でキャンバス上の点列(相対位置)を順に結んで引く。区間ごとに 10 フレームで進む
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

/// 新規キャンバスで `preset`(選択肢の表示名)を作った直後のアプリ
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

/// 線画をレンダ格子 1.5 倍で持つキャンバス(A6 縦)
const A6: &str = "A6 縦(768×1088 → 1152×1632)";

/// 清書ペン: 別のストロークを重ねた所は濃くなり、1本の中で往復した所は濃くならない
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

/// 清書ペン: 弱い筆圧の細い線が点線に欠けず、薄く連続して描ける
fn check_pen_light_pressure_line_is_continuous(mut harness: Harness<'_, PaintApp>, name: &str) {
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.5), (0.8, 0.5)], 0.15);
    frames(&mut harness, 2);
    let at: Vec<(f32, f32)> = (0..20).map(|i| (0.3 + 0.02 * i as f32, 0.5)).collect();
    let mut probe = at.clone();
    probe.push((0.05, 0.05));
    let c = canvas_color(&mut harness, name, &probe);
    let paper = luma(*c.last().unwrap());
    let along: Vec<f32> = c[..at.len()].iter().map(|&x| luma(x)).collect();
    let (min, max) = along
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    assert!(
        max < paper - 0.03,
        "{name}: 途切れた所がある: {along:?} 紙 {paper}"
    );
    assert!(max - min < 0.1, "{name}: 濃さがまだらに揺れる: {along:?}");
}

#[test]
fn pen_light_pressure_line_is_continuous() {
    check_pen_light_pressure_line_is_continuous(app(), "pen-light");
}

#[test]
fn pen_light_pressure_line_is_continuous_a6() {
    check_pen_light_pressure_line_is_continuous(app_with_canvas(A6), "pen-light-a6");
}

/// 清書ペン: 元に戻す → やり直しで、重なりの濃さも手ぶれ補正した線の形も描いたときと同じに戻る
fn check_pen_undo_redo_restores_same_lines(mut harness: Harness<'_, PaintApp>, name: &str) {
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
    let before = canvas_color(&mut harness, &format!("{name}-before"), &at);
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 2);
    harness.get_by_label("やり直し").click();
    frames(&mut harness, 2);
    let after = canvas_color(&mut harness, &format!("{name}-after"), &at);
    for (i, (b, a)) in before.iter().zip(&after).enumerate() {
        let d = (0..3).map(|c| (b[c] - a[c]).abs()).fold(0.0, f32::max);
        assert!(d < 0.02, "{name}: {:?} で違う: {b:?} → {a:?}", at[i]);
    }
}

#[test]
fn pen_undo_redo_restores_same_lines() {
    check_pen_undo_redo_restores_same_lines(app(), "pen-undo");
}

#[test]
fn pen_undo_redo_restores_same_lines_a6() {
    check_pen_undo_redo_restores_same_lines(app_with_canvas(A6), "pen-undo-a6");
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

/// Ctrl+Alt を押したまま、キャンバスの幅の `du` 倍だけ右へドラッグして太さを変える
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
    // 1回の増分は 0.05 テクセル未満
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
    harness.get_by_label_contains("塗る色 2:").click();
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

/// キーボードの元に戻す / やり直しは keymap の割り当てどおりに効き、修飾キーが違えば効かない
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

/// 線画の「このレイヤーをクリア」は選んだレイヤーだけを消し、元に戻す / やり直しで行き来できる。
/// クリアの後に描いた線を元に戻しても、クリア前の線は戻らない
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

    // [ペン線, 鉛筆線, 後で描くペン線, 紙]
    let at = [(0.5, 0.5), (0.5, 0.7), (0.5, 0.3), (0.1, 0.1)];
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

/// 清書ペンの消しゴムは描く太さとは別の太さを持つ: 細いペン線を既定の太い消しゴムで横切ると、
/// ペン幅より外まで消える。消しゴムを外すと細いペンに戻り、Undo → Redo でも消し跡の幅が変わらない
#[test]
fn pen_eraser_keeps_own_radius() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    // 太さはスライダーと数値欄の2ノードに同じ名前が付く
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

    // 512 テクセルのキャンバスで 7 テクセル = ペン(半径 4)の外・消しゴム(半径 10)の内、
    // 20 テクセル = 両方の外
    let near = 7.0 / 512.0;
    let far = 20.0 / 512.0;
    let at = [
        (0.5 + near, 0.5),
        (0.5 - near, 0.5),
        (0.5 + far, 0.5),
        (0.4, 0.7 + near),
        (0.1, 0.1),
    ];
    let before = canvas_color(&mut harness, "pen-eraser", &at);
    // 紙の地色(何も描いていない点)からの暗さ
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

/// 線画の範囲選択: 囲んだ線だけが、内側のドラッグで移動し、隅のドラッグで縦横比を保って縮む。
/// 取り消しは動かす前の絵へ戻し、確定した変形は元に戻す / やり直しで行き来できる
fn check_line_select_moves_scales_and_undoes(mut harness: Harness<'_, PaintApp>, name: &str) {
    click_in_panel(&mut harness, "下書き(鉛筆)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.3, 0.3), (0.5, 0.3)], 1.0);
    pen_path(&mut harness, &[(0.3, 0.8), (0.5, 0.8)], 1.0);
    harness.get_by_label("範囲選択").click();
    frames(&mut harness, 2);

    // [選ぶ線の元の位置, 移動先, 縮めた先, 縮めると線がなくなる所, 範囲の外の線, 紙]
    let at = [
        (0.4, 0.3),
        (0.45, 0.5),
        (0.3, 0.45),
        (0.3, 0.3),
        (0.4, 0.8),
        (0.9, 0.1),
    ];
    let mut shot = 0;
    let mut ink = |h: &mut Harness<'_, PaintApp>| -> Vec<bool> {
        shot += 1;
        let c = canvas_color(h, &format!("{name}-{shot}"), &at);
        let paper = luma(c[5]);
        c[..5].iter().map(|&x| paper - luma(x) > 0.05).collect()
    };
    let original = [true, false, false, true, true];
    let moved = [false, true, false, false, true];
    let shrunk = [false, false, true, false, true];
    assert_eq!(ink(&mut harness), original);

    // 選ぶ線を囲み、内側をつかんで下へ動かす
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

    // 動かした線を囲み直し、右下の隅をつかんで半分に縮める(左上が動かない)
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

    // 選択の途中で描くツールへ戻ると、動かした分はそのまま確定する
    pen_path(&mut harness, &[(0.2, 0.4), (0.4, 0.5)], 1.0);
    pen_path(&mut harness, &[(0.3, 0.45), (0.4, 0.25)], 1.0);
    harness.get_by_label("描く").click();
    frames(&mut harness, 2);
    let c = canvas_color(
        &mut harness,
        &format!("{name}-left"),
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
fn line_select_moves_scales_and_undoes() {
    check_line_select_moves_scales_and_undoes(app(), "line-select");
}

#[test]
fn line_select_moves_scales_and_undoes_a6() {
    check_line_select_moves_scales_and_undoes(app_with_canvas(A6), "line-select-a6");
}

/// 線画の範囲選択の回転: 枠の上の丸いハンドルを枠の右まで回すと、横の線が縦になる。
/// 確定した回転は元に戻す / やり直しで行き来できる
fn check_line_select_rotates(mut harness: Harness<'_, PaintApp>, name: &str) {
    click_in_panel(&mut harness, "下書き(鉛筆)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.3, 0.3), (0.5, 0.3)], 1.0);
    harness.get_by_label("範囲選択").click();
    frames(&mut harness, 2);

    // [縦になった線の上端寄り, 下端寄り, 横の線の左寄り, 右寄り, 紙]
    let at = [
        (0.4, 0.24),
        (0.4, 0.36),
        (0.32, 0.3),
        (0.48, 0.3),
        (0.9, 0.1),
    ];
    let mut shot = 0;
    let mut ink = |h: &mut Harness<'_, PaintApp>| -> Vec<bool> {
        shot += 1;
        let c = canvas_color(h, &format!("{name}-{shot}"), &at);
        let paper = luma(c[4]);
        c[..4].iter().map(|&x| paper - luma(x) > 0.05).collect()
    };
    let flat = [false, false, true, true];
    let upright = [true, true, false, false];
    assert_eq!(ink(&mut harness), flat);

    // 線を囲み、上辺の中点の 24px 上にある丸いハンドルを、枠の中心の真横まで回す(90°)
    pen_path(&mut harness, &[(0.2, 0.2), (0.6, 0.4)], 1.0);
    // 「確定」のバーは出た最初のフレームだけ大きさが決まらず、ハンドルに重なる
    frames(&mut harness, 2);
    let knob = 0.2 - 24.0 / canvas_rect(&harness).height();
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
fn line_select_rotates() {
    check_line_select_rotates(app(), "line-rotate");
}

#[test]
fn line_select_rotates_a6() {
    check_line_select_rotates(app_with_canvas(A6), "line-rotate-a6");
}

/// まだ名前を付けていない絵で Ctrl+S を押すと、名前を付けて保存する作品の画面が開く
#[test]
fn ctrl_s_opens_work_modal_for_untitled() {
    let mut harness = app();
    assert!(harness.query_by_label("保存済みの作品").is_none());
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    frames(&mut harness, 3);
    assert!(
        harness.query_by_label("保存済みの作品").is_some(),
        "Ctrl+S で作品の画面が開かない"
    );
}

/// 名前を付けて保存した後は、Ctrl+S が作品の画面を開かずにそのファイルへ上書き保存する。
/// バックアップに置いた作品は、メニューの「バックアップから復元…」でキャンバスへ戻る
#[test]
fn ctrl_s_overwrites_and_backup_restores() {
    let name = "e2e-ctrl-s";
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("works")
        .join(format!("{name}.kasane"));
    let _ = std::fs::remove_file(&path);
    let ctrl_s = |harness: &mut Harness<'_, PaintApp>| {
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
        frames(harness, 3);
    };

    let mut harness = app();
    harness.get_by_label_contains("塗る色 2:").click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    ctrl_s(&mut harness);
    let field = harness.get_by_label("作品名");
    field.focus();
    field.type_text(name);
    frames(&mut harness, 2);
    // 「保存」はパレットにもあるので、作品名欄と同じ行のものを押す
    let row = harness.get_by_label("作品名").rect().center().y;
    harness
        .get_all_by_label("保存")
        .min_by(|a, b| {
            let d = |n: &egui_kittest::Node<'_>| (n.rect().center().y - row).abs();
            d(a).total_cmp(&d(b))
        })
        .unwrap()
        .click();
    frames(&mut harness, 3);
    let first = std::fs::metadata(&path).expect("作品が保存されていない");
    harness.key_press(egui::Key::Escape);
    frames(&mut harness, 3);
    assert!(harness.query_by_label("保存済みの作品").is_none());

    std::thread::sleep(std::time::Duration::from_millis(50));
    mouse_drag(&mut harness, 0.3, 0.7, 0.3);
    ctrl_s(&mut harness);
    assert!(
        harness.query_by_label("保存済みの作品").is_none(),
        "保存済みの作品で Ctrl+S が作品の画面を開いた"
    );
    let second = std::fs::metadata(&path).unwrap();
    assert!(
        second.modified().unwrap() > first.modified().unwrap(),
        "Ctrl+S で上書きされていない"
    );

    // 保存した作品をバックアップとして置き、全部消してからメニューで復元すると絵が戻る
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
}

/// アプリのキャンバスの全テクスチャが、制作過程の記録を headless で流し直した結果とビット単位で一致する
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

/// 水彩・混色皿・乾燥・線画・元に戻す・レイヤーのクリアを混ぜて描いた絵を、制作過程の記録から
/// そのまま再現できる
#[test]
fn journal_replay_matches_canvas() {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains("塗る色 2:").click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 20);
    // 混色皿で筆の中身を変えてから本体へ(皿の操作は記録の外で筆を変える)
    let pad = mixpad_rect(&harness);
    harness.get_by_label_contains("塗る色 1:").click();
    frames(&mut harness, 2);
    mouse_drag_in(&mut harness, pad, 0.2, 0.8, 0.5);
    mouse_drag(&mut harness, 0.3, 0.7, 0.45);
    frames(&mut harness, 20);
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 5);
    // 乾いた層の上に重ね、元に戻してから塗り直し、にじみを止める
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
    // 線画: ペンで2本引いて1本を元に戻し、鉛筆を引いてクリアして元に戻す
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
    // 線が水を止める状態で、水彩へ戻ってもう一度塗る
    click_in_panel(&mut harness, "水彩(乾く前)");
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.25, 0.75, 0.4);
    frames(&mut harness, 40);

    let shot = canvas_color(&mut harness, "journal-app", &[(0.5, 0.5)])[0];
    assert!(lightness(shot) < 0.95, "そもそも描けていない: {shot:?}");
    assert_journal_reproduces_canvas(&harness, "mixed");
}

/// Ctrl+S を押す
fn press_ctrl_s(harness: &mut Harness<'_, PaintApp>) {
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    frames(harness, 3);
}

/// いまの絵を作品 `name` として保存する(Ctrl+S → 名前を入れて保存すると作品の画面が閉じる)
fn save_work_as(harness: &mut Harness<'_, PaintApp>, name: &str) {
    press_ctrl_s(harness);
    let field = harness.get_by_label("作品名");
    field.focus();
    field.type_text(name);
    frames(harness, 2);
    let row = harness.get_by_label("作品名").rect().center().y;
    harness
        .get_all_by_label("保存")
        .min_by(|a, b| {
            let d = |n: &egui_kittest::Node<'_>| (n.rect().center().y - row).abs();
            d(a).total_cmp(&d(b))
        })
        .unwrap()
        .click();
    frames(harness, 3);
    harness.key_press(egui::Key::Escape);
    frames(harness, 3);
}

/// 作品 `name` を開く(描きかけを破棄する確認が出たら進める)
fn open_work(harness: &mut Harness<'_, PaintApp>, name: &str) {
    harness.get_by_label("ファイル").click();
    frames(harness, 3);
    harness.get_by_label("作品…").click();
    frames(harness, 3);
    harness.get_by_label(&format!("開く: {name}")).click();
    frames(harness, 3);
    if let Some(confirm) = harness.query_by_label("破棄して開く") {
        confirm.click();
        frames(harness, 3);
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

/// 保存した作品を開き直して描き足しても、記録は白紙からの続きになり、流し直すと同じ絵になる
#[test]
fn journal_continues_across_save_and_load() {
    let name = "e2e-journal-resume";
    remove_work_files(name);
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains("塗る色 2:").click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 10);
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 3);
    mouse_drag(&mut harness, 0.3, 0.7, 0.4);
    frames(&mut harness, 10);
    save_work_as(&mut harness, name);
    let [work, rec, base] = work_files(name);
    assert!(
        work.is_file() && rec.is_file(),
        "作品か記録が保存されていない"
    );
    assert!(!base.exists(), "白紙から描いた絵に起点ができた");

    // 保存した後の描き足しは捨てて開き直し、別の描き足しをする
    mouse_drag(&mut harness, 0.2, 0.8, 0.7);
    frames(&mut harness, 5);
    open_work(&mut harness, name);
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
    remove_work_files(name);
}

/// 記録を持たない作品を開いて描き足すと、開いた作品を起点にした記録になる。上書き保存しても
/// 起点は上書き前の絵のまま残り、開き直した続きも同じ絵に流し直せる
#[test]
fn journal_starts_from_opened_work_without_record() {
    let name = "e2e-journal-base";
    remove_work_files(name);
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains("塗る色 2:").click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 10);
    save_work_as(&mut harness, name);
    let [work, rec, base] = work_files(name);
    // 記録を消して、記録のない作品にする
    std::fs::remove_file(&rec).unwrap();

    open_work(&mut harness, name);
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

    // 上書き保存: 起点は上書き前の絵のまま、作品の名前で残る
    let before = std::fs::read(&work).unwrap();
    press_ctrl_s(&mut harness);
    assert!(rec.is_file(), "記録が保存されていない");
    assert_eq!(std::fs::read(&base).unwrap(), before, "起点が上書きされた");
    assert_ne!(
        std::fs::read(&work).unwrap(),
        before,
        "作品が上書きされていない"
    );

    open_work(&mut harness, name);
    mouse_drag(&mut harness, 0.3, 0.7, 0.6);
    frames(&mut harness, 10);
    assert_journal_reproduces_canvas(&harness, "base-resume");
    remove_work_files(name);
}

/// 何もしていない間の記録は増えない(入力のないフレームは1つにまとまる)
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

/// 「ファイル → 制作過程の動画を書き出す」で、描いた絵の制作過程が MP4 になる。
/// ffmpeg が起動できない環境では何もせず通す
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
    let videos = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("videos");
    let list = || -> Vec<PathBuf> {
        std::fs::read_dir(&videos)
            .map(|d| d.filter_map(|e| Some(e.ok()?.path())).collect())
            .unwrap_or_default()
    };
    let before = list();

    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains("塗る色 2:").click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    harness.get_by_label("ファイル").click();
    frames(&mut harness, 3);
    harness
        .get_by_label("制作過程の動画を書き出す (MP4)…")
        .click();
    frames(&mut harness, 3);
    harness.get_by_label("30秒").click();
    harness.get_by_label("書き出す").click();
    // 書き出しは別スレッド。終わると進み具合の表示が消え、保存先がステータスに出る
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
    let made: Vec<PathBuf> = list().into_iter().filter(|p| !before.contains(p)).collect();
    assert_eq!(made.len(), 1, "動画が1本できていない: {made:?}");
    assert!(std::fs::metadata(&made[0]).unwrap().len() > 0);
    std::fs::remove_file(&made[0]).unwrap();
}

/// 筆に水と青を付けて線を1本引いたアプリ
fn app_with_wet_stroke(prepare: impl FnOnce(&Harness<'_, PaintApp>)) -> Harness<'static, PaintApp> {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains("塗る色 2:").click();
    frames(&mut harness, 2);
    prepare(&harness);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    harness
}

fn water(harness: &Harness<'_, PaintApp>) -> f32 {
    let state = harness.state().debug_journal().unwrap().textures;
    state.wet[0].iter().step_by(4).sum()
}

/// 絵の具の時間は描画では進まない: 同じフレームを描き直しても紙の状態は変わらない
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

/// egui が1フレームの中で UI を組み直しても、筆の入力が消えず、時間も二重に進まない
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

/// ウィンドウを最小化している間は乾かない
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
