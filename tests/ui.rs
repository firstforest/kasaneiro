mod common;
mod picture;
mod screen;
mod shapes;

use common::*;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, wgpu::WgpuTestRenderer};
use kasaneiro::app::PaintApp;
use kasaneiro::app::file_dialog::{FileKind, Purpose};
use kasaneiro::video::VideoJob;
use lineart::LineLayer;
use picture::Picture;
use screen::*;
use shapes::rect_colors;
use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

fn gpu() -> &'static TestGpu {
    dummy_gpu()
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
fn swatch_mixes_and_shift_switches() {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(YELLOW_SLOT).click();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.3);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(YELLOW_SLOT).click();
    harness
        .get_by_label_contains(BLUE_SLOT)
        .click_modifiers(egui::Modifiers::SHIFT);
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.7);
    let picture = Picture::sent_by(&harness);
    let [yellow, blue, ..] = picture.topmost_pigment((0.5, 0.3)).expect("足した筆の線");
    assert!(
        yellow > 0.1 && blue > 0.1,
        "混ざっていない: {yellow} {blue}"
    );
    let [yellow, blue, ..] = picture
        .topmost_pigment((0.5, 0.7))
        .expect("持ち替えた筆の線");
    assert!(
        yellow == 0.0 && blue > 0.1,
        "持ち替えた筆に前の黄が残っている: {yellow} {blue}"
    );
}

#[test]
fn pen_pressure_changes_line_width() {
    let mut harness = app();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    pen_stroke(&mut harness, 0.2, 0.8, 0.3, 1.0);
    frames(&mut harness, 5);
    pen_stroke(&mut harness, 0.2, 0.8, 0.7, 0.15);
    frames(&mut harness, 60);
    let picture = Picture::sent_by(&harness);
    let [strong, weak] = [0.3, 0.7].map(|v| {
        assert!(picture.topmost_pigment((0.5, v)).is_some(), "線がない: {v}");
        picture.topmost_pigment((0.5, v + 0.025)).is_some()
    });
    assert!(
        strong && !weak,
        "筆圧の差が太さに出ていない: {strong} {weak}"
    );
}

/// winit は、ペンが離れる直前にまとめて届いた位置を筆圧 0(`force: None`)で送る
#[test]
fn pen_lift_without_force_does_not_fatten_tail() {
    let mut harness = app();
    harness.get_by_label_contains(BLUE_SLOT).click();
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
    let picture = Picture::sent_by(&harness);
    for u in [0.4, 0.72] {
        assert!(picture.topmost_pigment((u, 0.5)).is_some(), "線がない: {u}");
        assert!(picture.topmost_pigment((u, 0.525)).is_none(), "太い: {u}");
    }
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

fn is_blue_paint(picture: &Picture, at: (f32, f32)) -> bool {
    picture
        .topmost_pigment(at)
        .is_some_and(|[yellow, blue, ..]| yellow == 0.0 && blue > 0.1)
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
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.3);
    frames(&mut harness, 30);
    let picture = Picture::sent_by(&harness);
    assert!(is_blue_paint(&picture, (0.5, 0.3)));
    assert_eq!(picture.topmost_pigment((0.5, 0.7)), None);

    click_in_panel(&mut harness, "回転");
    frames(&mut harness, 2);
    for _ in 0..6 {
        harness.get_by_label("+15°").click_accesskit();
        frames(&mut harness, 2);
    }
    frames(&mut harness, 2);
    click_in_panel(&mut harness, "水");
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    let picture = Picture::sent_by(&harness);
    let turned_quarter = |u: f32, v: f32| (v, 1.0 - u);
    for u in [0.4, 0.5, 0.6] {
        assert!(is_blue_paint(&picture, turned_quarter(u, 0.5)), "{u}");
    }
    assert_eq!(picture.topmost_pigment(turned_quarter(0.5, 0.62)), None);
}

#[test]
fn clearing_wet_layer_twice_still_undoes() {
    let mut harness = app();
    let painted =
        |h: &Harness<'_, PaintApp>| Picture::sent_by(h).topmost_pigment((0.5, 0.5)).is_some();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    assert!(painted(&harness), "そもそも描けていない");

    click_in_panel(&mut harness, "このレイヤーをクリア");
    frames(&mut harness, 3);
    click_in_panel(&mut harness, "このレイヤーをクリア");
    frames(&mut harness, 3);
    assert!(!painted(&harness), "クリアしても残った");

    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    assert!(painted(&harness), "元に戻しても戻らない");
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

fn assert_click_waits_for_stroke_end(button: &str) {
    let mut harness = app();
    harness.get_by_label_contains(BLUE_SLOT).click();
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
    harness.get_by_label(button).click();
    frames(&mut harness, 2);
    assert_eq!(
        Picture::sent_by(&harness).drying_commands(),
        0,
        "描いている途中で乾いた"
    );
    harness.event(touch(0.8, egui::TouchPhase::End));
    frames(&mut harness, 2);
    harness.get_by_label(button).click();
    frames(&mut harness, 2);
    assert_eq!(
        Picture::sent_by(&harness).drying_commands(),
        1,
        "描き終えても乾かない"
    );
}

#[test]
fn layer_click_during_stroke_is_ignored() {
    let mut harness = app();
    harness.get_by_label_contains(BLUE_SLOT).click();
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
    let picture = Picture::sent_by(&harness);
    assert!(ends.iter().all(|&at| picture.topmost_pigment(at).is_some()));

    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    let picture = Picture::sent_by(&harness);
    assert!(
        ends.iter().all(|&at| picture.topmost_pigment(at).is_none()),
        "1回で戻らない"
    );

    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_stroke(&mut harness, 0.2, 0.8, 0.5, 1.0);
    frames(&mut harness, 2);
    assert!(
        Picture::sent_by(&harness).has_line(LineLayer::Pen, (0.5, 0.5)),
        "離した後に切り替わらない"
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

const SQUARE: [(f32, f32); 4] = [(0.3, 0.3), (0.7, 0.3), (0.7, 0.7), (0.3, 0.7)];

#[test]
fn drawing_loop_with_flood_tool_floods_inside() {
    let mut harness = app();
    harness.get_by_label("水張り").click();
    frames(&mut harness, 2);
    pen_path(&mut harness, &SQUARE, 1.0);
    frames(&mut harness, 3);
    let picture = Picture::sent_by(&harness);
    let floods = picture.floods();
    let [(outline, water)] = floods.as_slice() else {
        panic!("水張りの回数: {}", floods.len());
    };
    for (u, v) in SQUARE {
        let near = |p: &&(f32, f32)| (p.0 - u).hypot(p.1 - v) < 0.02;
        assert!(outline.iter().find(near).is_some(), "角 {u}, {v} がない");
    }
    let params = *picture.params();
    assert_eq!(*water, params.water_at_wetness(1.0));
    assert!(picture.topmost_pigment((0.3, 0.5)).is_none(), "色が付いた");

    harness
        .get_by_role_and_label(egui::accesskit::Role::Slider, "張る水位")
        .focus();
    frame(&mut harness);
    harness.key_press(egui::Key::ArrowLeft);
    frames(&mut harness, 2);
    let lower = Picture::sent_by(&harness).params().flood_level;
    assert!(lower < 1.0);
    pen_path(&mut harness, &SQUARE, 1.0);
    frames(&mut harness, 3);
    let (_, water) = Picture::sent_by(&harness).floods().pop().unwrap();
    assert_eq!(water, params.water_at_wetness(lower));
}

#[test]
fn abandoned_loops_do_not_flood() {
    let mut harness = app();
    harness.get_by_label("水張り").click();
    frames(&mut harness, 2);
    let rect = canvas_rect(&harness);
    let touch = |(u, v): (f32, f32), phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos: rect.lerp_inside(egui::vec2(u, v)),
        force: Some(1.0),
    };
    let half_loop = |h: &mut Harness<'_, PaintApp>| {
        h.event(touch(SQUARE[0], egui::TouchPhase::Start));
        frame(h);
        for at in &SQUARE[1..] {
            h.event(touch(*at, egui::TouchPhase::Move));
            frame(h);
        }
    };
    let release = |h: &mut Harness<'_, PaintApp>| {
        h.event(touch(SQUARE[3], egui::TouchPhase::End));
        frames(h, 3);
    };
    half_loop(&mut harness);
    harness.key_press(egui::Key::Escape);
    frames(&mut harness, 2);
    release(&mut harness);
    assert!(Picture::sent_by(&harness).floods().is_empty(), "Esc");

    let undo = egui::Modifiers::COMMAND;
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.4, 0.5), (0.6, 0.5)], 1.0);
    harness.get_by_label("水張り").click();
    frames(&mut harness, 2);
    half_loop(&mut harness);
    harness.key_press_modifiers(undo, egui::Key::Z);
    frames(&mut harness, 2);
    release(&mut harness);
    let picture = Picture::sent_by(&harness);
    assert!(picture.floods().is_empty(), "元に戻す");
    let painted = picture.topmost_pigment((0.5, 0.5));
    assert!(painted.is_some(), "囲みでなく前の一筆が消えた");

    pen_path(&mut harness, &[(0.5, 0.5)], 1.0);
    frames(&mut harness, 3);
    assert!(Picture::sent_by(&harness).floods().is_empty(), "点");

    half_loop(&mut harness);
    release(&mut harness);
    assert_eq!(Picture::sent_by(&harness).floods().len(), 1, "囲み直し");
}

#[test]
fn flood_button_returns_to_painting() {
    let mut harness = app();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    let painted =
        |h: &Harness<'_, PaintApp>| Picture::sent_by(h).topmost_pigment((0.5, 0.5)).is_some();
    harness.get_by_label("水張り").click();
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.3, 0.5), (0.7, 0.5)], 1.0);
    frames(&mut harness, 3);
    assert!(!painted(&harness), "囲む線で塗れた");
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "水張り")
        .click();
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.3, 0.5), (0.7, 0.5)], 1.0);
    frames(&mut harness, 3);
    assert!(painted(&harness), "塗る筆に戻らない");
}

#[test]
fn pressing_selected_tool_again_paints_with_unchanged_brush() {
    let painted_after = |pressed: &[&str]| {
        let mut harness = app();
        harness.get_by_label("水").click();
        harness.get_by_label_contains(BLUE_SLOT).click();
        frames(&mut harness, 2);
        for tool in pressed {
            harness
                .get_by_role_and_label(egui::accesskit::Role::Button, tool)
                .click();
            frames(&mut harness, 2);
        }
        let water = gauge_colors(&harness, "筆の水")
            .iter()
            .filter(|[_, _, blue]| *blue > 0.5)
            .count();
        pen_path(&mut harness, &[(0.3, 0.5), (0.7, 0.5)], 1.0);
        frames(&mut harness, 3);
        let pigment = Picture::sent_by(&harness).topmost_pigment((0.5, 0.5));
        (pigment, water)
    };
    let untouched = painted_after(&[]);
    assert!(untouched.0.is_some() && untouched.1 > 0);
    for tool in ["削り", "消す", "吸い取り"] {
        assert_eq!(painted_after(&[tool]).0, None, "{tool}に切り替わらない");
        assert_eq!(
            painted_after(&[tool, tool]),
            untouched,
            "{tool}から戻らない"
        );
    }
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
    let inked = |h: &Harness<'_, PaintApp>| {
        let picture = Picture::sent_by(h);
        [0.35, 0.7].map(|u| picture.has_line(LineLayer::Pen, (u, 0.5)))
    };
    assert_eq!(inked(&harness), [true; 2], "線が途切れた");

    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    assert_eq!(inked(&harness), [false; 2], "1回で戻らない");

    click_in_panel(&mut harness, "水彩(乾く前)");
    frames(&mut harness, 2);
    assert!(
        harness.query_by_label("範囲選択").is_none(),
        "離した後にレイヤーが切り替わらない"
    );
}

#[test]
fn holding_e_erases_while_drawing_line() {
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
    drag(&mut harness, 0.2, 0.55);
    harness.key_down(egui::Key::E);
    frame(&mut harness);
    drag(&mut harness, 0.55, 0.85);
    harness.event(touch(0.85, egui::TouchPhase::End));
    frame(&mut harness);
    harness.key_up(egui::Key::E);
    frames(&mut harness, 3);

    let lines = |h: &Harness<'_, PaintApp>| {
        let picture = Picture::sent_by(h);
        [(0.4, 0.5), (0.7, 0.5), (0.7, 0.3)].map(|at| picture.has_line(LineLayer::Pen, at))
    };
    assert_eq!(lines(&harness), [true, false, true], "E を押しても消えない");
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 3);
    assert_eq!(lines(&harness), [false, true, true], "元に戻らない");
    harness.get_by_label("やり直し").click();
    frames(&mut harness, 3);
    assert_eq!(lines(&harness), [true, false, true], "やり直すと変わる");
}

#[test]
fn dried_layer_delete() {
    let mut harness = app();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    frames(&mut harness, 30);
    harness.get_by_label("乾かす(固定)").click();
    frames(&mut harness, 5);
    assert!(is_blue_paint(&Picture::sent_by(&harness), (0.5, 0.5)));

    click_in_panel(&mut harness, "乾いた層 1");
    frames(&mut harness, 2);
    harness.get_by_label("この層を削除…").scroll_to_me();
    frames(&mut harness, 30);
    harness.get_by_label("この層を削除…").click();
    frames(&mut harness, 2);
    harness.get_by_label("削除する").click();
    frames(&mut harness, 3);
    assert_eq!(Picture::sent_by(&harness).topmost_pigment((0.5, 0.5)), None);
    assert_eq!(harness.query_all_by_label("乾いた層 1").count(), 0);
}

#[test]
fn holding_colour_speeds_up_beyond_four_doses() {
    let mut harness = app();
    harness.key_down(egui::Key::Num2);
    frames(&mut harness, 240);
    harness.key_up(egui::Key::Num2);
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    let [_, blue, ..] = Picture::sent_by(&harness)
        .topmost_pigment((0.5, 0.5))
        .expect("塗った跡");
    assert!((7.0..9.0).contains(&blue), "4秒押して取った青: {blue}");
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
    assert!(
        is_blue_paint(&Picture::sent_by(&harness), (0.5, 0.5)),
        "キーで取った青で塗れていない"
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
    let painted = Picture::sent_by(&harness).topmost_pigment((0.5, 0.2));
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
        painted.is_some_and(|[yellow, blue, ..]| yellow > 0.1 && blue == 0.0),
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

    harness.get_by_label_contains(BLUE_SLOT).click();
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
fn press_that_closes_menu_does_not_pick_color() {
    let mut harness = app();
    let armed = |h: &Harness<'_, PaintApp>| {
        h.get_by_label("💧 スポイト").accesskit_node().toggled()
            == Some(egui::accesskit::Toggled::True)
    };
    harness.get_by_label("💧 スポイト").click();
    frames(&mut harness, 2);
    harness.get_by_label_contains(BLUE_SLOT).click_secondary();
    frames(&mut harness, 2);
    assert!(egui::Popup::is_any_open(&harness.ctx));

    let paper = canvas_rect(&harness).center();
    let mut press = || {
        for pressed in [true, false] {
            harness.event(egui::Event::PointerMoved(paper));
            harness.event(primary_button(paper, pressed));
            frame(&mut harness);
        }
        frames(&mut harness, 2);
        (egui::Popup::is_any_open(&harness.ctx), armed(&harness))
    };
    assert_eq!(press(), (false, true), "閉じる押下で色を拾った");
    assert_eq!(press(), (false, false), "閉じた後に拾えない");
}

#[test]
fn merge_into_base_asks_first() {
    let mut harness = app();
    harness.get_by_label_contains(BLUE_SLOT).click();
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
        h.get_by_label_contains(YELLOW_SLOT)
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
        h.get_by_label_contains(YELLOW_SLOT)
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
        h.get_by_label_contains(YELLOW_SLOT)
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
        .renderer(WgpuTestRenderer::from_render_state(render_state_on(gpu())))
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
    harness.get_by_label_contains(BLUE_SLOT).click();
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
        .renderer(WgpuTestRenderer::from_render_state(render_state_on(gpu())))
        .build_eframe(move |cc| PaintApp::with_capture(cc, Some(capture_dir.clone())));
    frames(&mut harness, 3);
    harness.get_by_label_contains(BLUE_SLOT).click();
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

fn app_with_canvas(preset: &str) -> Harness<'static, PaintApp> {
    let mut harness = app();
    replace_default_canvas(&mut harness, preset);
    harness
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

fn resize_drag(harness: &mut Harness<'_, PaintApp>, du: f32) -> Vec<String> {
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
    let during = shown_texts(harness);
    harness.input_mut().modifiers = modifiers;
    harness.event(button(to, false));
    frame(harness);
    harness.input_mut().modifiers = egui::Modifiers::NONE;
    frames(harness, 3);
    during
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
fn only_pen_can_be_thinner_than_one_pixel() {
    let mut harness = app();
    let thinnest = |h: &mut Harness<'_, PaintApp>, label: &str| -> f64 {
        resize_drag(h, -0.4);
        h.get_all_by_label(label)
            .find_map(|n| n.accesskit_node().numeric_value())
            .expect("太さの値")
    };
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    let pen = thinnest(&mut harness, "太さ");
    assert!((pen - 0.3).abs() < 1e-3, "清書ペンの最小の太さ: {pen}");
    harness.key_down(egui::Key::E);
    frames(&mut harness, 3);
    assert_eq!(thinnest(&mut harness, "消しゴムの太さ"), 1.0);
    harness.key_up(egui::Key::E);
    for layer in ["下書き(鉛筆)", "ハイライト(白)"] {
        click_in_panel(&mut harness, layer);
        frames(&mut harness, 3);
        assert_eq!(thinnest(&mut harness, "太さ"), 1.0, "{layer}");
    }
}

fn shown_texts(harness: &Harness<'_, PaintApp>) -> Vec<String> {
    let shapes = &harness.output().shapes;
    shapes
        .iter()
        .filter_map(|s| {
            let egui::Shape::Text(t) = &s.shape else {
                return None;
            };
            Some(t.galley.text().to_owned())
        })
        .collect()
}

#[test]
fn thin_pen_size_is_shown_beside_cursor_while_resizing() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    let during = resize_drag(&mut harness, -0.4);
    let count = |texts: &[String], size: &str| texts.iter().filter(|t| *t == size).count();
    let after = shown_texts(&harness);
    assert!(
        count(&during, "0.3 px") > count(&after, "0.3 px"),
        "{during:?}"
    );
    assert_eq!(count(&during, "0 px"), 0, "{during:?}");
}

fn wheel(harness: &mut Harness<'_, PaintApp>, at: (f32, f32), points: f32) {
    let pos = canvas_rect(harness).lerp_inside(egui::vec2(at.0, at.1));
    harness.event(egui::Event::PointerMoved(pos));
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, points),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    });
    frames(harness, 40);
}

#[test]
fn wheel_shrinks_canvas_and_paint_lands_under_cursor() {
    let mut harness = app();
    wheel(&mut harness, (0.7, 0.4), -100_000.0);
    assert!(harness.query_by_label("倍率 10%").is_some());

    harness.key_press(egui::Key::V);
    frames(&mut harness, 2);
    assert!(harness.query_by_label("倍率 100%").is_some());

    wheel(&mut harness, (0.7, 0.4), 0.5_f32.ln() / 0.0015);
    assert!(harness.query_by_label("倍率 50%").is_some());
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.3, 0.7, 0.4);
    frames(&mut harness, 5);
    let picture = Picture::sent_by(&harness);
    for u in [0.12, 0.5, 0.88] {
        assert!(picture.topmost_pigment((u, 0.3)).is_some(), "色がない: {u}");
    }
    assert!(picture.topmost_pigment((0.5, 0.4)).is_none());
}

#[test]
fn wheel_stops_at_full_view_before_passing_it() {
    let mut harness = app();
    for (away, back) in [(600.0, -5000.0), (-600.0, 5000.0)] {
        wheel(&mut harness, (0.5, 0.5), away);
        assert!(harness.query_by_label("倍率 100%").is_none());
        wheel(&mut harness, (0.5, 0.5), back);
        assert!(harness.query_by_label("倍率 100%").is_some());
        let reset = harness.get_by_label("全体表示に戻す");
        assert!(reset.accesskit_node().is_disabled());
        wheel(&mut harness, (0.5, 0.5), back / 10.0);
        assert!(harness.query_by_label("倍率 100%").is_none());
        harness.key_press(egui::Key::V);
        frames(&mut harness, 2);
    }
}

#[test]
fn stroke_outside_paper_keeps_previous_stroke_undoable() {
    let far_with_mouse: fn(&mut Harness<'_, PaintApp>) = |h| mouse_drag(h, 0.1, 0.9, 0.05);
    let along_edge_with_light_pen: fn(&mut Harness<'_, PaintApp>) =
        |h| pen_stroke(h, 0.3, 0.7, 0.25 - 4.0 / 512.0, 0.2);
    let leaving_edge_while_pressing_harder: fn(&mut Harness<'_, PaintApp>) = |h| {
        let rect = canvas_rect(h);
        let steps = [
            (4.0, 0.0, egui::TouchPhase::Start),
            (24.0, 0.5, egui::TouchPhase::Move),
            (40.0, 0.5, egui::TouchPhase::End),
        ];
        for (texels_outside, force, phase) in steps {
            let v = 0.25 - texels_outside / 1024.0;
            h.event(egui::Event::Touch {
                device_id: egui::TouchDeviceId(1),
                id: egui::TouchId(1),
                phase,
                pos: rect.lerp_inside(egui::vec2(0.5, v)),
                force: Some(force),
            });
            frame(h);
        }
    };
    for stroke_outside in [
        far_with_mouse,
        along_edge_with_light_pen,
        leaving_edge_while_pressing_harder,
    ] {
        let mut harness = app();
        harness.get_by_label_contains(BLUE_SLOT).click();
        frames(&mut harness, 2);
        mouse_drag(&mut harness, 0.3, 0.7, 0.5);
        wheel(&mut harness, (0.5, 0.5), 0.5_f32.ln() / 0.0015);
        stroke_outside(&mut harness);
        harness.get_by_label("元に戻す").click();
        frames(&mut harness, 3);
        let undone = Picture::sent_by(&harness);
        assert!(undone.topmost_pigment((0.5, 0.5)).is_none());
    }
}

fn drag_through(harness: &mut Harness<'_, PaintApp>, path: &[(f32, f32)]) {
    let rect = canvas_rect(harness);
    let at = |&(u, v): &(f32, f32)| rect.lerp_inside(egui::vec2(u, v));
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let (first, last) = (at(&path[0]), at(&path[path.len() - 1]));
    harness.event(egui::Event::PointerMoved(first));
    harness.event(button(first, true));
    frame(harness);
    for point in &path[1..] {
        harness.event(egui::Event::PointerMoved(at(point)));
        frame(harness);
    }
    harness.event(button(last, false));
    frames(harness, 3);
}

#[test]
fn quick_strokes_from_outside_paint_wherever_they_cross_the_paper() {
    type Points = &'static [(f32, f32)];
    let cases: [(f32, Points, Points); 3] = [
        (
            0.5,
            &[(0.1, 0.5), (0.18, 0.5), (0.4, 0.5), (0.5, 0.5)],
            &[(0.01, 0.5), (0.1, 0.5), (0.2, 0.5)],
        ),
        (
            0.1,
            &[(0.3, 0.5), (0.41, 0.5), (0.59, 0.5), (0.7, 0.5)],
            &[(0.5, 0.5)],
        ),
        (
            0.5,
            &[(0.16, 0.42), (0.21, 0.37), (0.37, 0.21), (0.42, 0.16)],
            &[(0.08, 0.08)],
        ),
    ];
    for (zoom, path, painted) in cases {
        let mut harness = app();
        wheel(&mut harness, (0.5, 0.5), zoom.ln() / 0.0015);
        harness.get_by_label_contains(BLUE_SLOT).click();
        frames(&mut harness, 2);
        drag_through(&mut harness, path);
        let picture = Picture::sent_by(&harness);
        for &at in painted {
            let pigment = picture.topmost_pigment(at);
            assert!(pigment.is_some(), "{path:?} で色がない: {at:?}");
        }
    }
}

#[test]
fn press_outside_paper_does_not_join_the_next_stroke() {
    let mut harness = app();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    wheel(&mut harness, (0.5, 0.5), 0.5_f32.ln() / 0.0015);
    let pos = canvas_rect(&harness).lerp_inside(egui::vec2(0.1, 0.5));
    let touch = |phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos,
        force: Some(1.0),
    };
    harness.event(touch(egui::TouchPhase::Start));
    frame(&mut harness);
    harness.get_by_label("範囲選択").click();
    frames(&mut harness, 3);
    harness.event(touch(egui::TouchPhase::End));
    frames(&mut harness, 2);
    harness.get_by_label("描く").click();
    frames(&mut harness, 3);
    pen_stroke(&mut harness, 0.6, 0.65, 0.5, 1.0);
    let picture = Picture::sent_by(&harness);
    assert!(picture.has_line(LineLayer::Pen, (0.75, 0.5)));
    assert!(!picture.has_line(LineLayer::Pen, (0.3, 0.5)));
}

#[test]
fn picking_outside_paper_keeps_slot_color() {
    let mut harness = app();
    wheel(&mut harness, (0.5, 0.5), 0.5_f32.ln() / 0.0015);
    for (at, changes) in [((0.05, 0.05), false), ((0.5, 0.5), true)] {
        harness.get_by_label("色をつくる(#1)…").click();
        frames(&mut harness, 2);
        harness.get_by_label("キャンバスから拾う").click();
        frames(&mut harness, 2);
        mouse_drag(&mut harness, at.0, at.0, at.1);
        frames(&mut harness, 2);
        harness.get_by_label("閉じる").click();
        frames(&mut harness, 3);
        let revert = harness.get_by_label("前の4色に戻す");
        let changed = !revert.accesskit_node().is_disabled();
        assert_eq!(changed, changes, "{at:?}");
    }
}

#[test]
fn canvas_stays_put_when_tools_change() {
    let mut harness = app();
    harness.get_by_label_contains(BLUE_SLOT).click();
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

fn band_colors(
    harness: &Harness<'_, PaintApp>,
    rect: egui::Rect,
    at: (f32, f32),
    brush_radius: f32,
    turns: &[f32],
) -> Vec<[f32; 3]> {
    rect_colors(
        harness,
        rect,
        &cursor_band_points(rect, at, brush_radius, turns),
    )
}

fn gauge_colors(harness: &Harness<'_, PaintApp>, label: &str) -> Vec<[f32; 3]> {
    let rect = harness.get_by_label(label).rect();
    rect_colors(harness, rect, &gauge_points_left_to_right())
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
    let pigment = gauge_colors(&harness, "筆の色");
    let water = gauge_colors(&harness, "筆の水");
    assert_eq!((filled(&pigment), filled(&water)), (0, 0), "空の筆");

    harness.get_by_label("水").click();
    harness.get_by_label_contains("塗る色 1:").click();
    harness.get_by_label_contains("塗る色 3:").click();
    frames(&mut harness, 3);
    let pigment = gauge_colors(&harness, "筆の色");
    let water = gauge_colors(&harness, "筆の水");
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
}

#[test]
fn brush_band_tells_water_only_from_empty() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    let r = canvas_brush_radius(rect);
    let at = (0.5, 0.5);
    harness.get_by_label("水").click();
    hover_at(&mut harness, rect, at.0, at.1);
    let water = band_colors(&harness, rect, at, r, &AROUND);
    let edge = band_colors(&harness, rect, at, r + 2.2, &AROUND);
    harness.get_by_label("洗う").click();
    hover_at(&mut harness, rect, at.0, at.1);
    let empty = band_colors(&harness, rect, at, r, &AROUND);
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
fn brush_band_stays_readable_on_thin_brush() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    resize_drag(&mut harness, -0.2);
    hover_at(&mut harness, rect, 0.5, 0.5);
    let band = band_colors(&harness, rect, (0.5, 0.5), 1.5, &AROUND);
    assert!(band.iter().all(|c| is_blue(*c)), "細い筆の帯: {band:?}");
}

#[test]
fn brush_band_appears_on_mixpad() {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    let pad = mixpad_rect(&harness);
    let r = 16.0 * pad.width() / 256.0;
    hover_at(&mut harness, pad, 0.5, 0.5);
    let band = band_colors(&harness, pad, (0.5, 0.5), r, &AROUND);
    assert!(band.iter().all(|c| is_blue(*c)), "混色皿の帯: {band:?}");
}

#[test]
fn brush_band_of_huge_brush_fits_in_mixpad() {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    resize_drag(&mut harness, 0.45);
    let pad = mixpad_rect(&harness);
    hover_at(&mut harness, pad, 0.5, 0.5);
    let band = band_colors(&harness, pad, (0.5, 0.5), 94.0, &AROUND);
    assert!(band.iter().all(|c| is_blue(*c)), "太い筆の帯: {band:?}");
}

#[test]
fn brush_band_is_only_for_painting_tool() {
    let mut harness = app();
    let rect = canvas_rect(&harness);
    let r = canvas_brush_radius(rect);
    harness.get_by_label("水").click();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    let check = |harness: &mut Harness<'_, PaintApp>, shown: bool, name: &str| {
        hover_at(harness, rect, 0.5, 0.5);
        let band = band_colors(harness, rect, (0.5, 0.5), r, &AROUND);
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
    let inked =
        |h: &Harness<'_, PaintApp>| Picture::sent_by(h).has_line(LineLayer::Pen, (0.5, 0.5));
    let ctrl_shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    let press = |h: &mut Harness<'_, PaintApp>, mods: egui::Modifiers, key: egui::Key| {
        h.key_press_modifiers(mods, key);
        frames(h, 2);
    };
    assert!(inked(&harness));

    press(&mut harness, egui::Modifiers::NONE, egui::Key::Z);
    assert!(inked(&harness), "Z だけで元に戻った");
    press(&mut harness, egui::Modifiers::COMMAND, egui::Key::Z);
    assert!(!inked(&harness), "Ctrl+Z で戻らない");
    press(&mut harness, ctrl_shift, egui::Key::Z);
    assert!(inked(&harness), "Ctrl+Shift+Z でやり直さない");
    press(&mut harness, egui::Modifiers::COMMAND, egui::Key::Z);
    press(&mut harness, egui::Modifiers::COMMAND, egui::Key::Y);
    assert!(inked(&harness), "Ctrl+Y でやり直さない");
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
    let ink = |h: &Harness<'_, PaintApp>| {
        let picture = Picture::sent_by(h);
        [
            (LineLayer::Pen, pen_line),
            (LineLayer::Pencil, pencil_line),
            (LineLayer::Pen, later_pen_line),
        ]
        .map(|(layer, at)| picture.has_line(layer, at))
    };
    assert_eq!(ink(&harness), [true, true, false]);

    click_in_panel(&mut harness, "このレイヤーをクリア");
    frames(&mut harness, 2);
    assert_eq!(
        ink(&harness),
        [false, true, false],
        "ペンだけが消えていない"
    );

    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 2);
    assert_eq!(ink(&harness), [true, true, false]);
    harness.get_by_label("やり直し").click();
    frames(&mut harness, 2);
    assert_eq!(ink(&harness), [false, true, false]);

    pen_path(&mut harness, &[(0.2, 0.3), (0.8, 0.3)], 1.0);
    frames(&mut harness, 2);
    assert_eq!(ink(&harness), [false, true, true]);
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 2);
    assert_eq!(
        ink(&harness),
        [false, true, false],
        "クリア後の線を戻したらクリア前の線まで戻った"
    );
}

fn drag_slider_to(harness: &mut Harness<'_, PaintApp>, name: &str, ratio: f32) {
    let rect = harness
        .get_all_by_label(name)
        .find(|n| n.accesskit_node().numeric_value().is_some())
        .expect("スライダー")
        .rect();
    let at = rect.lerp_inside(egui::vec2(ratio, 0.5));
    for pressed in [true, false] {
        harness.event(egui::Event::PointerMoved(at));
        harness.event(primary_button(at, pressed));
        frame(harness);
    }
    frames(harness, 2);
}

fn primary_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

const PENCIL_COLOR: &str = "下書きの色";
const BACK_TO_GRAY: &str = "グレーに戻す";

#[test]
fn pencil_color_and_opacity_change_drawn_lines() {
    let mut harness = app();
    click_in_panel(&mut harness, "下書き(鉛筆)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.5), (0.8, 0.5)], 1.0);
    let (gray, opaque) = Picture::sent_by(&harness).pencil_look();
    assert_eq!((gray, opaque), ([107, 107, 112], 1.0));

    drag_slider_to(&mut harness, "不透明度", 0.3);
    let faded = Picture::sent_by(&harness).pencil_look();
    assert_eq!(faded.0, gray);
    assert!((0.1..0.5).contains(&faded.1), "{}", faded.1);

    click_in_panel(&mut harness, PENCIL_COLOR);
    frames(&mut harness, 3);
    let button = harness.get_by_label(PENCIL_COLOR).rect();
    let in_picker = button.left_top() + egui::vec2(200.0, -150.0);
    for pressed in [true, false] {
        harness.event(egui::Event::PointerMoved(in_picker));
        harness.event(primary_button(in_picker, pressed));
        frames(&mut harness, 2);
    }
    let (picked, opacity) = Picture::sent_by(&harness).pencil_look();
    assert_ne!(picked, gray, "色が変わらない");
    assert_eq!(opacity, faded.1);

    harness.key_press(egui::Key::Escape);
    frames(&mut harness, 3);
    click_in_panel(&mut harness, BACK_TO_GRAY);
    frames(&mut harness, 2);
    let picture = Picture::sent_by(&harness);
    assert_eq!(picture.pencil_look(), (gray, faded.1));
    assert!(picture.has_line(LineLayer::Pencil, (0.5, 0.5)));
}

#[test]
fn preset_keeps_pencil_look() {
    let mut harness = app();
    click_in_panel(&mut harness, "下書き(鉛筆)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.2, 0.5), (0.8, 0.5)], 1.0);
    drag_slider_to(&mut harness, "不透明度", 0.3);
    let faded = Picture::sent_by(&harness).pencil_look();
    assert!(faded.1 < 0.5);

    let paper_streak = |h: &Harness<'_, PaintApp>| Picture::sent_by(h).paper_grain();
    let before = paper_streak(&harness);
    click_menu(&mut harness, "設定プリセット…");
    harness.get_by_label("読込: m1d-paper-streak-only").click();
    frames(&mut harness, 3);
    assert_ne!(paper_streak(&harness), before, "プリセットが読めていない");
    assert_eq!(Picture::sent_by(&harness).pencil_look(), faded);

    drag_slider_to(&mut harness, "不透明度", 0.8);
    let adjusted = Picture::sent_by(&harness).pencil_look();
    assert_ne!(adjusted, faded);
    click_menu(&mut harness, "設定プリセット…");
    harness.get_by_label("前の設定に戻す").click();
    frames(&mut harness, 3);
    assert_eq!(paper_streak(&harness), before, "前の設定に戻らない");
    assert_eq!(Picture::sent_by(&harness).pencil_look(), adjusted);
}

#[test]
fn press_outside_color_popup_only_closes_it() {
    for pen in [false, true] {
        let mut harness = app();
        click_in_panel(&mut harness, "下書き(鉛筆)");
        frames(&mut harness, 2);
        click_in_panel(&mut harness, PENCIL_COLOR);
        frames(&mut harness, 3);
        assert!(egui::Popup::is_any_open(&harness.ctx));

        let mut draw = |v: f32| {
            if pen {
                pen_path(&mut harness, &[(0.7, v), (0.9, v)], 1.0);
            } else {
                mouse_drag(&mut harness, 0.7, 0.9, v);
            }
            frames(&mut harness, 2);
            let open = egui::Popup::is_any_open(&harness.ctx);
            let drawn = Picture::sent_by(&harness).has_line(LineLayer::Pencil, (0.8, v));
            (open, drawn)
        };
        assert_eq!(draw(0.8), (false, false), "pen={pen}");
        assert_eq!(draw(0.9), (false, true), "pen={pen}");
    }
}

#[test]
fn pen_tap_within_one_frame_closes_popup_without_dot() {
    let mut harness = app();
    click_in_panel(&mut harness, "下書き(鉛筆)");
    frames(&mut harness, 2);
    click_in_panel(&mut harness, PENCIL_COLOR);
    frames(&mut harness, 3);
    assert!(egui::Popup::is_any_open(&harness.ctx));

    let at = (0.8, 0.8);
    let pos = canvas_rect(&harness).lerp_inside(egui::Vec2::from(at));
    let mut tap = || {
        let touch = |phase| egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase,
            pos,
            force: Some(1.0),
        };
        harness.input_mut().events.extend([
            touch(egui::TouchPhase::Start),
            egui::Event::PointerMoved(pos),
            primary_button(pos, true),
            touch(egui::TouchPhase::End),
            primary_button(pos, false),
        ]);
        frames(&mut harness, 3);
        let open = egui::Popup::is_any_open(&harness.ctx);
        let drawn = Picture::sent_by(&harness).has_line(LineLayer::Pencil, at);
        (open, drawn)
    };
    assert_eq!(tap(), (false, false));
    assert_eq!(tap(), (false, true));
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
    let ink = |h: &Harness<'_, PaintApp>| {
        let picture = Picture::sent_by(h);
        [
            (0.5 + between_pen_and_eraser_radius, 0.5),
            (0.5 - between_pen_and_eraser_radius, 0.5),
            (0.5 + outside_eraser_radius, 0.5),
            (0.4, 0.7),
            (0.4, 0.7 + between_pen_and_eraser_radius),
        ]
        .map(|at| picture.has_line(LineLayer::Pen, at))
    };
    let drawn = [false, false, true, true, false];
    assert_eq!(ink(&harness), drawn);
    for (label, expect) in [
        ("元に戻す", [false, false, true, false, false]),
        ("元に戻す", [true, true, true, false, false]),
        ("やり直し", [false, false, true, false, false]),
        ("やり直し", drawn),
    ] {
        harness.get_by_label(label).click();
        frames(&mut harness, 2);
        assert_eq!(ink(&harness), expect, "{label}");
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
    let at = [
        original_line,
        moved_line,
        shrunk_line,
        original_line_left,
        unselected_line,
    ];
    let ink = |h: &Harness<'_, PaintApp>| {
        let picture = Picture::sent_by(h);
        at.map(|at| picture.has_line(LineLayer::Pencil, at))
    };
    let original = [true, false, false, true, true];
    let moved = [false, true, false, false, true];
    let shrunk = [false, false, true, false, true];
    assert_eq!(ink(&harness), original);

    let select_and_move = |h: &mut Harness<'_, PaintApp>| {
        pen_path(h, &[(0.2, 0.2), (0.6, 0.4)], 1.0);
        pen_path(h, &[(0.4, 0.3), (0.4, 0.5)], 1.0);
        frames(h, 2);
    };
    select_and_move(&mut harness);
    assert_eq!(ink(&harness), moved, "囲んだ線だけが動いていない");

    harness.get_by_label("取り消し").click();
    frames(&mut harness, 2);
    assert_eq!(ink(&harness), original, "取り消しで戻っていない");

    select_and_move(&mut harness);
    harness.key_press(egui::Key::Enter);
    frames(&mut harness, 2);
    assert_eq!(ink(&harness), moved, "確定で絵が変わった");

    pen_path(&mut harness, &[(0.2, 0.4), (0.6, 0.6)], 1.0);
    pen_path(&mut harness, &[(0.6, 0.6), (0.4, 0.5)], 1.0);
    frames(&mut harness, 2);
    assert_eq!(ink(&harness), shrunk, "隅のドラッグで縮んでいない");
    harness.get_by_label("確定").click();
    frames(&mut harness, 2);
    assert_eq!(ink(&harness), shrunk);

    for (label, expect) in [
        ("元に戻す", moved),
        ("元に戻す", original),
        ("やり直し", moved),
        ("やり直し", shrunk),
    ] {
        harness.get_by_label(label).click();
        frames(&mut harness, 2);
        assert_eq!(ink(&harness), expect, "{label} で違う絵になった");
    }

    pen_path(&mut harness, &[(0.2, 0.4), (0.4, 0.5)], 1.0);
    pen_path(&mut harness, &[(0.3, 0.45), (0.4, 0.25)], 1.0);
    harness.get_by_label("描く").click();
    frames(&mut harness, 2);
    let picture = Picture::sent_by(&harness);
    assert!(
        picture.has_line(LineLayer::Pencil, (0.4, 0.25)),
        "ツールを替えたら変形が消えた"
    );
    assert!(
        !picture.has_line(LineLayer::Pencil, (0.3, 0.45)),
        "ツールを替えたら元の線が戻った"
    );
    harness.get_by_label("元に戻す").click();
    frames(&mut harness, 2);
    assert_eq!(
        ink(&harness),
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
    let at = [upright_top, upright_bottom, flat_left, flat_right];
    let ink = |h: &Harness<'_, PaintApp>| {
        let picture = Picture::sent_by(h);
        at.map(|at| picture.has_line(LineLayer::Pencil, at))
    };
    let flat = [false, false, true, true];
    let upright = [true, true, false, false];
    assert_eq!(ink(&harness), flat);

    pen_path(&mut harness, &[(0.2, 0.2), (0.6, 0.4)], 1.0);
    // 「確定」のバーは出た最初のフレームだけ大きさが決まらず、ハンドルに重なる
    frames(&mut harness, 2);
    let knob_gap_px = 24.0;
    let knob = 0.2 - knob_gap_px / canvas_rect(&harness).height();
    pen_path(&mut harness, &[(0.4, knob), (0.5, 0.22), (0.58, 0.3)], 1.0);
    frames(&mut harness, 2);
    assert_eq!(ink(&harness), upright, "丸いハンドルで回っていない");

    harness.key_press(egui::Key::Enter);
    frames(&mut harness, 2);
    assert_eq!(ink(&harness), upright, "確定で絵が変わった");
    for (label, expect) in [("元に戻す", flat), ("やり直し", upright)] {
        harness.get_by_label(label).click();
        frames(&mut harness, 2);
        assert_eq!(ink(&harness), expect, "{label} で違う絵になった");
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
    paint_and_dry(&mut harness, 0.5);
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
    let started_from = |h: &Harness<'_, PaintApp>| h.state().debug_journal().unwrap().base;
    assert_eq!(Picture::sent_by(&harness).topmost_pigment((0.5, 0.5)), None);
    assert_eq!(started_from(&harness), None);
    assert!(harness.query_by_label("乾いた層 1").is_none());
    harness.get_by_label("ファイル").click();
    frames(&mut harness, 3);
    harness.get_by_label("バックアップから復元…").click();
    frames(&mut harness, 3);
    harness.get_by_label("復元する").click();
    frames(&mut harness, 5);
    let restored = started_from(&harness);
    let saved = std::fs::read(&backup).unwrap();
    std::fs::remove_file(&backup).unwrap();
    remove_work_files(name);
    assert!(restored == Some(saved), "バックアップから戻っていない");
    assert!(
        harness.query_by_label("乾いた層 1").is_some(),
        "バックアップの層が戻っていない"
    );
    press_ctrl_s(&mut harness);
    assert_eq!(dialog.take_question().file_name, "e2e-restore.kasane");
}

fn use_backup_dir_alone() -> MutexGuard<'static, ()> {
    static BACKUP_DIR: Mutex<()> = Mutex::new(());
    BACKUP_DIR.lock().unwrap_or_else(PoisonError::into_inner)
}

fn paint_blue_line(harness: &mut Harness<'_, PaintApp>, v: f32) {
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(harness, 2);
    mouse_drag(harness, 0.3, 0.7, v);
}

fn paint_and_dry(harness: &mut Harness<'_, PaintApp>, v: f32) {
    paint_blue_line(harness, v);
    harness.get_by_label("乾かす(固定)").click();
    frames(harness, 3);
}

fn has_dried_line(harness: &Harness<'_, PaintApp>) -> bool {
    harness.query_by_label("乾いた層 1").is_some()
        && is_blue_paint(&Picture::sent_by(harness), (0.5, 0.5))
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

    paint_and_dry(&mut harness, 0.7);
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
    paint_and_dry(&mut harness, 0.5);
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
    assert!(has_dried_line(&harness), "やめたのに絵が消えた");

    let (mut other, dialog) = app_with_dialog();
    assert!(!has_dried_line(&other));
    dialog.will_pick(&path);
    ctrl_o(&mut other);
    assert!(has_dried_line(&other), "絵が開かれていない");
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
    let picture = |h: &Harness<'_, PaintApp>| {
        let picture = Picture::sent_by(h);
        let lines = [0.225, 0.3, 0.7].map(|v| picture.has_line(LineLayer::Pen, (0.5, v)));
        (lines, picture.drying_commands())
    };
    let before = picture(&harness);
    assert_eq!(before.0, [true, false, false]);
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
    paint_and_dry(&mut harness, 0.5);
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

    let restored = harness.state().debug_journal().unwrap().base;
    assert!(restored.is_some(), "バックアップから戻っていない");
    std::fs::write(&backup, b"broken").unwrap();
    open_work(&mut harness, &dialog, &backup);
    std::fs::remove_file(&backup).unwrap();
    harness.get_by_label_contains("バックアップの形式が不正です");
    harness.get_by_label("閉じる").click();
    frames(&mut harness, 3);
    let kept = harness.state().debug_journal().unwrap().base;
    assert!(kept == restored, "開けなかったのに絵が変わった");
    assert!(harness.query_by_label("乾いた層 1").is_some());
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

fn app_with_wet_stroke(prepare: impl FnOnce(&Harness<'_, PaintApp>)) -> Harness<'static, PaintApp> {
    let mut harness = app();
    harness.get_by_label("水").click();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    prepare(&harness);
    mouse_drag(&mut harness, 0.3, 0.7, 0.5);
    harness
}

fn sim_steps(harness: &Harness<'_, PaintApp>) -> u64 {
    journal::outline(&harness.state().debug_journal().unwrap().journal)
        .unwrap()
        .steps()
}

#[test]
fn repaint_does_not_advance_canvas() {
    let mut harness = app_with_wet_stroke(|_| {});
    let before = sim_steps(&harness);
    for _ in 0..5 {
        harness.render().expect("描画");
    }
    assert!(before > 0, "時間が進んでいない");
    assert_eq!(
        before,
        sim_steps(&harness),
        "描き直しただけで絵の具が進んだ"
    );
    frames(&mut harness, 5);
    assert_ne!(
        before,
        sim_steps(&harness),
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
    let before = sim_steps(&harness);
    minimize(&mut harness, true);
    frames(&mut harness, 5);
    assert_eq!(before, sim_steps(&harness), "最小化中に絵の具が進んだ");
    minimize(&mut harness, false);
    frames(&mut harness, 5);
    assert_ne!(before, sim_steps(&harness), "元に戻しても絵の具が進まない");
}

const CANCEL_EXPORT: &str = "動画の書き出しを取り消し";

struct FakeExport {
    steps: std::sync::mpsc::Sender<u32>,
}

impl FakeExport {
    const TOTAL: u32 = 100;

    fn start(harness: &mut Harness<'_, PaintApp>) -> Self {
        use std::sync::atomic::Ordering::Relaxed;
        let (steps, received) = std::sync::mpsc::channel();
        harness.state_mut().watch_video_export(VideoJob::run(
            "絵.mp4".into(),
            Self::TOTAL,
            move |_, p| {
                loop {
                    if p.cancel.load(Relaxed) {
                        return Err("動画の書き出しを取り消しました".to_owned());
                    }
                    match received.recv_timeout(Duration::from_millis(1)) {
                        Ok(steps) => p.done.fetch_add(steps, Relaxed),
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => return Ok(()),
                    };
                }
            },
        ));
        frames(harness, 2);
        Self { steps }
    }

    fn advance(&self, steps: u32) {
        self.steps.send(steps).unwrap();
    }
}

fn wait_for_text(harness: &mut Harness<'_, PaintApp>, text: &str) {
    for _ in 0..200 {
        frame(harness);
        if shown_texts(harness).iter().any(|t| t.contains(text)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("「{text}」が出ない: {:?}", shown_texts(harness));
}

#[test]
fn video_export_shows_progress_until_saved_even_with_panels_hidden() {
    let mut bar_place = None;
    for hidden in [false, true] {
        let mut harness = app();
        if hidden {
            harness.key_press(egui::Key::P);
            frames(&mut harness, 5);
        }
        let canvas = canvas_rect(&harness);
        let export = FakeExport::start(&mut harness);
        wait_for_text(&mut harness, "動画 0%");
        let cancel = harness.get_by_label(CANCEL_EXPORT).rect();
        let bar = harness.get_by_label("動画 0%").rect();
        let timer = harness.get_by_label("タイマー").rect();
        assert!(cancel.right() < bar.left() && bar.right() < timer.left());
        assert_eq!(*bar_place.get_or_insert(bar), bar, "パネルを隠すと帯が動く");
        assert_eq!(canvas_rect(&harness), canvas, "キャンバスが動く");

        export.advance(25);
        wait_for_text(&mut harness, "動画 25%");
        pass_secs(&mut harness, 50.0);
        wait_for_text(&mut harness, "残り約3分");

        export.advance(75);
        wait_for_text(&mut harness, "動画 仕上げ中…");
        let cancel = harness.get_by_label(CANCEL_EXPORT);
        assert!(cancel.accesskit_node().is_disabled());

        drop(export);
        wait_for_text(&mut harness, "動画を保存: 絵.mp4");
        assert!(!shown_texts(&harness).iter().any(|t| t.contains("仕上げ中")));
    }
}

#[test]
fn video_export_can_be_cancelled_from_the_menu_bar() {
    let mut harness = app();
    let _export = FakeExport::start(&mut harness);
    harness.get_by_label(CANCEL_EXPORT).click();
    wait_for_text(&mut harness, "動画の書き出しを取り消しました");
    assert!(harness.query_by_label(CANCEL_EXPORT).is_none());
}

#[test]
fn timelapse_modal_offers_speeds_and_shorter_waits() {
    let mut harness = app();
    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.5);
    frames(&mut harness, 1200);
    click_menu(&mut harness, "制作過程の動画を書き出す (MP4)…");
    frames(&mut harness, 5);
    for speed in ["2倍速", "4倍速", "6倍速", "8倍速", "10倍速"] {
        assert!(harness.query_by_label(speed).is_some(), "{speed} が無い");
    }
    harness.get_by_label("2倍速").click();
    wait_for_text(&mut harness, "できあがり: 約0分03秒");
    harness
        .get_by_label("何も描いていない時間を短くする")
        .click();
    wait_for_text(&mut harness, "できあがり: 約0分13秒");
    harness.get_by_label("10倍速").click();
    wait_for_text(&mut harness, "できあがり: 約0分05秒");
}

fn open_timer(harness: &mut Harness<'_, PaintApp>) {
    harness.get_by_label_contains("タイマー").click();
    frames(harness, 3);
}

fn choose_in_timer(harness: &mut Harness<'_, PaintApp>, item: &str) {
    harness.get_by_label(item).click();
    frames(harness, 3);
}

fn pass_secs(harness: &mut Harness<'_, PaintApp>, secs: f64) {
    let now = harness.ctx.input(|i| i.time);
    harness.input_mut().time = Some(now + secs);
    frame(harness);
    harness.input_mut().time = None;
    frames(harness, 2);
}

fn timer_shows(harness: &Harness<'_, PaintApp>, time: &str) -> bool {
    harness
        .query_by_label(&format!("タイマー {time}"))
        .is_some()
}

#[test]
fn timer_counts_down_while_painting_and_panels_hidden() {
    let mut harness = app();
    let canvas = canvas_rect(&harness);
    open_timer(&mut harness);
    choose_in_timer(&mut harness, "スタート");
    assert!(timer_shows(&harness, "15:00"));
    assert_eq!(
        canvas_rect(&harness),
        canvas,
        "数え始めるとキャンバスが動く"
    );

    harness.get_by_label_contains(BLUE_SLOT).click();
    frames(&mut harness, 2);
    mouse_drag(&mut harness, 0.2, 0.8, 0.5);
    let picture = Picture::sent_by(&harness);
    assert!(picture.topmost_pigment((0.5, 0.5)).is_some());

    harness.key_press(egui::Key::P);
    pass_secs(&mut harness, 61.0);
    assert!(harness.query_by_label("元に戻す").is_none());
    assert!(timer_shows(&harness, "13:59"));
    pass_secs(&mut harness, 14.0 * 60.0);
    assert!(timer_shows(&harness, "+0:01"));
    pass_secs(&mut harness, 60.0);
    assert!(timer_shows(&harness, "+1:01"));
    mouse_drag(&mut harness, 0.2, 0.8, 0.3);
    let picture = Picture::sent_by(&harness);
    assert!(picture.topmost_pigment((0.5, 0.3)).is_some());
}

#[test]
fn timer_pauses_resumes_and_resets() {
    let mut harness = app();
    open_timer(&mut harness);
    choose_in_timer(&mut harness, "5分");
    choose_in_timer(&mut harness, "スタート");
    pass_secs(&mut harness, 61.0);
    open_timer(&mut harness);
    choose_in_timer(&mut harness, "一時停止");
    assert!(timer_shows(&harness, "3:59"));
    pass_secs(&mut harness, 100.0);
    assert!(timer_shows(&harness, "3:59"));
    open_timer(&mut harness);
    choose_in_timer(&mut harness, "再開");
    pass_secs(&mut harness, 60.0);
    assert!(timer_shows(&harness, "2:59"));
    open_timer(&mut harness);
    choose_in_timer(&mut harness, "リセット");
    assert!(harness.query_by_label("タイマー").is_some());
}

#[derive(Default)]
struct MemoryStorage(std::collections::HashMap<String, String>);

impl eframe::Storage for MemoryStorage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }

    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.to_owned(), value);
    }

    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }

    fn flush(&mut self) {}
}

fn app_restarted_with(storage: MemoryStorage) -> Harness<'static, PaintApp> {
    let storage: &'static MemoryStorage = Box::leak(Box::new(storage));
    let mut restarted = Harness::builder()
        .with_size(egui::vec2(1100.0, 780.0))
        .with_step_dt(1.0 / 60.0)
        .renderer(WgpuTestRenderer::from_render_state(render_state_on(gpu())))
        .build_eframe(|cc| {
            cc.storage = Some(storage);
            PaintApp::new(cc)
        });
    frames(&mut restarted, 3);
    restarted
}

#[test]
fn timer_minutes_survive_restart() {
    let mut harness = app();
    open_timer(&mut harness);
    choose_in_timer(&mut harness, "30分");
    let mut storage = MemoryStorage::default();
    eframe::App::save(harness.state_mut(), &mut storage);

    let mut restarted = app_restarted_with(storage);
    open_timer(&mut restarted);
    choose_in_timer(&mut restarted, "スタート");
    assert!(timer_shows(&restarted, "30:00"));
}

const TO_LEVEL: &str = "⏩ この水位まで";
const STOP_FAST_FORWARD: &str = "⏹ 早送りを止める";
const LEVEL_REACHED: &str = "水位はもう 40% 以下です";

fn goal(harness: &Harness<'_, PaintApp>) -> Option<u32> {
    harness.state().debug_fast_forward_percent()
}

/// ダミーの GPU は水位 0 を返し、早送りは始めた次のフレームで着くので、1フレームずつ送る
fn one_frame_with(harness: &mut Harness<'_, PaintApp>, events: Vec<egui::Event>) {
    let held = events.iter().find_map(|e| {
        if let egui::Event::Key { modifiers, .. } = e {
            Some(*modifiers)
        } else {
            None
        }
    });
    harness.input_mut().modifiers = held.unwrap_or_default();
    harness.input_mut().events = events;
    harness.step();
    harness.input_mut().modifiers = egui::Modifiers::NONE;
}

fn shift_f() -> Vec<egui::Event> {
    [true, false]
        .map(|pressed| egui::Event::Key {
            key: egui::Key::F,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        })
        .to_vec()
}

fn press_level_button(harness: &mut Harness<'_, PaintApp>) {
    let at = harness.get_by_label(TO_LEVEL).rect().center();
    one_frame_with(harness, vec![egui::Event::PointerMoved(at)]);
    one_frame_with(harness, vec![primary_button(at, true)]);
    one_frame_with(harness, vec![primary_button(at, false)]);
}

#[test]
fn fast_forward_to_level_starts_from_button_and_key() {
    let starts: [fn(&mut Harness<'_, PaintApp>); 2] =
        [press_level_button, |h| one_frame_with(h, shift_f())];
    for start in starts {
        let mut harness = app_with_wet_stroke(|_| {});
        let steps_in_one_frame = |h: &mut Harness<'_, PaintApp>| {
            let before = sim_steps(h);
            one_frame_with(h, Vec::new());
            sim_steps(h) - before
        };
        let usual = steps_in_one_frame(&mut harness);
        start(&mut harness);
        assert_eq!(goal(&harness), Some(40));
        assert_eq!(steps_in_one_frame(&mut harness), usual * 4);
        assert!(harness.query_by_label(STOP_FAST_FORWARD).is_some());

        frames(&mut harness, 2);
        assert_eq!(goal(&harness), None);
        assert!(harness.query_by_label(LEVEL_REACHED).is_some());
        assert!(harness.query_by_label(TO_LEVEL).is_some());
        assert_eq!(
            steps_in_one_frame(&mut harness),
            usual,
            "着いた後も早送りのまま"
        );
    }
}

#[test]
fn starting_again_stops_fast_forward_to_level() {
    let mut harness = app_with_wet_stroke(|_| {});
    one_frame_with(&mut harness, shift_f());
    assert_eq!(goal(&harness), Some(40));
    one_frame_with(&mut harness, shift_f());
    assert_eq!(goal(&harness), None);
    frames(&mut harness, 5);
    assert!(harness.query_by_label(LEVEL_REACHED).is_none());
}

#[test]
fn badge_tells_goal_while_waiting_and_highest_water_while_looking() {
    let mut harness = app_with_wet_stroke(|_| {});
    let badge = |h: &Harness<'_, PaintApp>| h.state().debug_badge();
    assert_eq!(badge(&harness), None);
    one_frame_with(&mut harness, shift_f());
    assert_eq!(badge(&harness).as_deref(), Some("水位 → 40%"));
    frames(&mut harness, 3);
    assert_eq!(badge(&harness), None);
    harness.key_press(egui::Key::L);
    frames(&mut harness, 3);
    assert_eq!(badge(&harness).as_deref(), Some("水位 最高 0%"));
}

#[test]
fn moving_level_while_fast_forwarding_moves_the_goal() {
    let mut harness = app_with_wet_stroke(|_| {});
    let slider = harness
        .get_all_by_label("水位")
        .find(|n| n.accesskit_node().numeric_value().is_some())
        .expect("スライダー")
        .rect();
    let at = slider.lerp_inside(egui::vec2(0.8, 0.5));
    one_frame_with(&mut harness, vec![egui::Event::PointerMoved(at)]);
    let mut events = shift_f();
    events.push(primary_button(at, true));
    one_frame_with(&mut harness, events);
    let moved = goal(&harness);
    assert!(
        moved.is_some_and(|p| p > 60),
        "目標が動いていない: {moved:?}"
    );
}

#[test]
fn water_view_toggles_from_checkbox_and_key() {
    use egui::accesskit::Toggled;
    let mut harness = app();
    let shown = |h: &Harness<'_, PaintApp>| {
        let checked =
            h.get_by_label("水位を見る").accesskit_node().toggled() == Some(Toggled::True);
        let view = h.state().debug_view();
        assert_eq!(view.show_water == 1.0, checked, "画面に届いていない");
        assert!(!checked || view.water_mark == 0.4, "{}", view.water_mark);
        checked
    };
    assert!(!shown(&harness));
    harness.get_by_label("水位を見る").click();
    frames(&mut harness, 3);
    assert!(shown(&harness));
    harness.key_press(egui::Key::L);
    frames(&mut harness, 3);
    assert!(!shown(&harness));
}

#[test]
fn target_water_level_survives_restart() {
    let level = |h: &Harness<'_, PaintApp>| {
        h.get_all_by_label("水位")
            .find_map(|n| n.accesskit_node().numeric_value())
    };
    let mut harness = app();
    assert_eq!(level(&harness), Some(40.0));
    drag_slider_to(&mut harness, "水位", 0.8);
    let chosen = level(&harness);
    assert!(chosen.is_some_and(|p| p > 60.0), "{chosen:?}");
    let mut storage = MemoryStorage::default();
    eframe::App::save(harness.state_mut(), &mut storage);
    let restarted = app_restarted_with(storage);
    assert_eq!(level(&restarted), chosen);
}

const SHIFT_BUTTON: &str = "ショートカット: Shift";
const ERASER_BUTTON: &str = "ショートカット: 消しゴム";
const UNDO_BUTTON: &str = "ショートカット: 元に戻す";
const REDO_BUTTON: &str = "ショートカット: やり直し";
const PANELS_BUTTON: &str = "ショートカット: パネル";
const SIZE_SLIDER: &str = "ショートカット: 太さ";

const FINGER: u64 = 1;
const PEN: u64 = 2;

/// iPad の Safari で開いた Web 版と同じ順で入力を送る。eframe は、最初に触れた指の位置をポインタにする
#[derive(Default)]
struct Ipad {
    touching: Vec<(u64, egui::Pos2)>,
}

impl Ipad {
    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        primary_button(pos, pressed)
    }

    fn touch(id: u64, phase: egui::TouchPhase, pos: egui::Pos2) -> egui::Event {
        egui::Event::Touch {
            device_id: egui::TouchDeviceId(0),
            id: egui::TouchId(id),
            phase,
            pos,
            force: Some(1.0),
        }
    }

    fn down(&mut self, harness: &mut Harness<'_, PaintApp>, id: u64, pos: egui::Pos2) {
        harness.event(Self::button(pos, true));
        frame(harness);
        self.touching.push((id, pos));
        harness.event(Self::button(self.touching[0].1, true));
        harness.event(Self::touch(id, egui::TouchPhase::Start, pos));
        frame(harness);
    }

    fn slide(&mut self, harness: &mut Harness<'_, PaintApp>, id: u64, to: egui::Pos2) {
        let at = self.touching.iter().position(|t| t.0 == id).unwrap();
        let from = self.touching[at].1;
        for i in 1..=12 {
            let pos = from.lerp(to, i as f32 / 12.0);
            self.touching[at].1 = pos;
            harness.event(egui::Event::PointerMoved(self.touching[0].1));
            harness.event(Self::touch(id, egui::TouchPhase::Move, pos));
            frame(harness);
        }
    }

    fn up(&mut self, harness: &mut Harness<'_, PaintApp>, id: u64) {
        let at = self.touching.iter().position(|t| t.0 == id).unwrap();
        let pos = self.touching[at].1;
        harness.event(Self::button(pos, false));
        frame(harness);
        harness.event(Self::button(self.touching[0].1, false));
        harness.event(egui::Event::PointerGone);
        harness.event(Self::touch(id, egui::TouchPhase::End, pos));
        self.touching.remove(at);
        frames(harness, 2);
    }

    fn tap(&mut self, harness: &mut Harness<'_, PaintApp>, id: u64, pos: egui::Pos2) {
        self.down(harness, id, pos);
        self.up(harness, id);
    }
}

fn toggle_quick_bar(harness: &mut Harness<'_, PaintApp>) {
    harness.get_by_label("表示").click();
    frames(harness, 3);
    harness.get_by_label("左端のショートカット").click();
    frames(harness, 3);
    harness.key_press(egui::Key::Escape);
    frames(harness, 3);
}

fn app_with_quick_bar() -> Harness<'static, PaintApp> {
    let mut harness = app();
    toggle_quick_bar(&mut harness);
    harness
}

fn center_of(harness: &Harness<'_, PaintApp>, name: &str) -> egui::Pos2 {
    harness.get_by_label_contains(name).rect().center()
}

fn on_canvas(harness: &Harness<'_, PaintApp>, (u, v): (f32, f32)) -> egui::Pos2 {
    canvas_rect(harness).lerp_inside(egui::vec2(u, v))
}

fn radius_in_panel(harness: &Harness<'_, PaintApp>) -> f64 {
    harness
        .get_all_by_label("太さ")
        .find_map(|n| n.accesskit_node().numeric_value())
        .expect("太さの値")
}

#[test]
fn quick_bar_is_chosen_in_view_menu_and_survives_restart() {
    let shown = |h: &Harness<'_, PaintApp>| h.query_by_label(SHIFT_BUTTON).is_some();
    let mut harness = app();
    assert!(!shown(&harness), "キーボードのある端末で最初から出ている");
    toggle_quick_bar(&mut harness);
    assert!(shown(&harness));
    let mut storage = MemoryStorage::default();
    eframe::App::save(harness.state_mut(), &mut storage);

    let mut restarted = app_restarted_with(storage);
    assert!(shown(&restarted), "開き直すと消えている");
    toggle_quick_bar(&mut restarted);
    assert!(!shown(&restarted));
}

#[test]
fn pen_switches_color_while_finger_holds_shift_button() {
    let mut harness = app_with_quick_bar();
    let mut ipad = Ipad::default();
    let yellow = center_of(&harness, YELLOW_SLOT);
    let blue = center_of(&harness, BLUE_SLOT);
    let pigment_after = |h: &mut Harness<'_, PaintApp>, ipad: &mut Ipad, v: f32| {
        let (from, to) = (on_canvas(h, (0.3, v)), on_canvas(h, (0.7, v)));
        ipad.down(h, PEN, from);
        ipad.slide(h, PEN, to);
        ipad.up(h, PEN);
        Picture::sent_by(h)
            .topmost_pigment((0.5, v))
            .expect("ペンの線")
    };

    ipad.tap(&mut harness, PEN, yellow);
    ipad.tap(&mut harness, PEN, blue);
    let [y, b, ..] = pigment_after(&mut harness, &mut ipad, 0.3);
    assert!(y > 0.0 && b > 0.0, "足して混ざらない: {y} {b}");

    ipad.tap(&mut harness, PEN, yellow);
    let shift = center_of(&harness, SHIFT_BUTTON);
    ipad.down(&mut harness, FINGER, shift);
    ipad.tap(&mut harness, PEN, blue);
    ipad.up(&mut harness, FINGER);
    let [y, b, ..] = pigment_after(&mut harness, &mut ipad, 0.5);
    assert!(y == 0.0 && b > 0.0, "持ち替えていない: {y} {b}");

    ipad.tap(&mut harness, PEN, yellow);
    let [y, b, ..] = pigment_after(&mut harness, &mut ipad, 0.7);
    assert!(y > 0.0 && b > 0.0, "離しても Shift が残っている: {y} {b}");
}

fn is_on(harness: &Harness<'_, PaintApp>, name: &str) -> bool {
    use egui::accesskit::Toggled;
    harness.get_by_label(name).accesskit_node().toggled() == Some(Toggled::True)
}

#[test]
fn shift_button_stays_on_until_tapped_again() {
    let mut harness = app_with_quick_bar();
    let mut ipad = Ipad::default();
    let yellow = center_of(&harness, YELLOW_SLOT);
    let blue = center_of(&harness, BLUE_SLOT);
    let shift = center_of(&harness, SHIFT_BUTTON);
    let pigment_after = |h: &mut Harness<'_, PaintApp>, ipad: &mut Ipad, v: f32| {
        let (from, to) = (on_canvas(h, (0.3, v)), on_canvas(h, (0.7, v)));
        ipad.down(h, PEN, from);
        ipad.slide(h, PEN, to);
        ipad.up(h, PEN);
        Picture::sent_by(h)
            .topmost_pigment((0.5, v))
            .expect("ペンの線")
    };

    ipad.tap(&mut harness, PEN, yellow);
    ipad.tap(&mut harness, FINGER, shift);
    assert!(is_on(&harness, SHIFT_BUTTON), "指を離すと切れている");
    ipad.tap(&mut harness, PEN, blue);
    let [y, b, ..] = pigment_after(&mut harness, &mut ipad, 0.3);
    assert!(y == 0.0 && b > 0.0, "持ち替えていない: {y} {b}");
    assert!(is_on(&harness, SHIFT_BUTTON), "一筆で切れている");

    ipad.tap(&mut harness, FINGER, shift);
    assert!(!is_on(&harness, SHIFT_BUTTON), "もう一度押しても切れない");
    ipad.tap(&mut harness, PEN, yellow);
    let [y, b, ..] = pigment_after(&mut harness, &mut ipad, 0.6);
    assert!(y > 0.0 && b > 0.0, "切っても Shift が残っている: {y} {b}");
}

#[test]
fn eraser_button_stays_on_after_a_long_press_and_a_lost_focus() {
    let mut harness = app_with_quick_bar();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    for v in [0.3, 0.5, 0.7] {
        pen_path(&mut harness, &[(0.3, v), (0.7, v)], 1.0);
    }
    let mut ipad = Ipad::default();
    let eraser = center_of(&harness, ERASER_BUTTON);
    let stroke_across = |h: &mut Harness<'_, PaintApp>, ipad: &mut Ipad, v: f32| {
        let (from, to) = (on_canvas(h, (0.5, v - 0.08)), on_canvas(h, (0.5, v + 0.08)));
        ipad.down(h, PEN, from);
        ipad.slide(h, PEN, to);
        ipad.up(h, PEN);
    };
    let lines = |h: &Harness<'_, PaintApp>| {
        let picture = Picture::sent_by(h);
        [0.3, 0.5, 0.7].map(|v| picture.has_line(LineLayer::Pen, (0.5, v)))
    };
    assert_eq!(lines(&harness), [true; 3]);

    ipad.down(&mut harness, FINGER, eraser);
    frames(&mut harness, 60);
    ipad.up(&mut harness, FINGER);
    stroke_across(&mut harness, &mut ipad, 0.3);
    assert_eq!(lines(&harness), [false, true, true]);

    harness.event(egui::Event::WindowFocused(false));
    harness.event(egui::Event::WindowFocused(true));
    frame(&mut harness);
    assert!(is_on(&harness, ERASER_BUTTON));
    stroke_across(&mut harness, &mut ipad, 0.5);
    assert_eq!(
        lines(&harness),
        [false, false, true],
        "点いているのに消えない"
    );

    ipad.tap(&mut harness, FINGER, eraser);
    assert!(!is_on(&harness, ERASER_BUTTON));
    stroke_across(&mut harness, &mut ipad, 0.7);
    assert_eq!(
        lines(&harness),
        [false, false, true],
        "切っても消しゴムのまま"
    );
}

#[test]
fn choosing_a_tool_turns_off_the_eraser_button_left_on() {
    let mut harness = app_with_quick_bar();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    let mut ipad = Ipad::default();
    let eraser = center_of(&harness, ERASER_BUTTON);
    let select = center_of(&harness, "範囲選択");
    ipad.tap(&mut harness, FINGER, eraser);
    assert!(is_on(&harness, ERASER_BUTTON));
    ipad.tap(&mut harness, PEN, select);
    frames(&mut harness, 2);
    assert!(!is_on(&harness, ERASER_BUTTON));
    assert!(
        harness
            .get_by_label(ERASER_BUTTON)
            .accesskit_node()
            .is_disabled(),
        "1回のタップで選べていない"
    );
}

#[test]
fn choosing_a_color_turns_off_the_eraser_button_left_on() {
    let mut harness = app_with_quick_bar();
    let mut ipad = Ipad::default();
    let eraser = center_of(&harness, ERASER_BUTTON);
    let yellow = center_of(&harness, YELLOW_SLOT);
    ipad.tap(&mut harness, FINGER, eraser);
    assert!(is_on(&harness, ERASER_BUTTON));
    ipad.tap(&mut harness, PEN, yellow);
    frames(&mut harness, 2);
    assert!(!is_on(&harness, ERASER_BUTTON));
    let (from, to) = (
        on_canvas(&harness, (0.3, 0.5)),
        on_canvas(&harness, (0.7, 0.5)),
    );
    ipad.down(&mut harness, PEN, from);
    ipad.slide(&mut harness, PEN, to);
    ipad.up(&mut harness, PEN);
    let pigment = Picture::sent_by(&harness).topmost_pigment((0.5, 0.5));
    assert!(
        pigment.is_some_and(|[y, ..]| y > 0.0),
        "塗れていない: {pigment:?}"
    );
}

#[test]
fn mouse_click_toggles_shift_and_eraser_buttons() {
    let mut harness = app_with_quick_bar();
    for name in [SHIFT_BUTTON, ERASER_BUTTON] {
        let pos = center_of(&harness, name);
        for on in [true, false] {
            for pressed in [true, false] {
                harness.event(primary_button(pos, pressed));
                frames(&mut harness, 2);
            }
            assert_eq!(is_on(&harness, name), on, "{name}");
        }
    }
}

#[test]
fn quick_keys_left_on_turn_off_when_bar_is_hidden() {
    let mut harness = app_with_quick_bar();
    let mut ipad = Ipad::default();
    for name in [SHIFT_BUTTON, ERASER_BUTTON] {
        let button = center_of(&harness, name);
        ipad.tap(&mut harness, FINGER, button);
        assert!(is_on(&harness, name), "{name}");
    }
    toggle_quick_bar(&mut harness);
    frames(&mut harness, 2);
    let shift = harness.ctx.input(|i| i.modifiers.shift);
    let keys = harness.ctx.input(|i| i.keys_down.clone());
    assert!(!shift && keys.is_empty(), "{shift} {keys:?}");
    toggle_quick_bar(&mut harness);
    for name in [SHIFT_BUTTON, ERASER_BUTTON] {
        assert!(!is_on(&harness, name), "{name}");
    }
}

#[test]
fn eraser_button_erases_only_while_held_even_in_the_middle_of_a_line() {
    let mut harness = app_with_quick_bar();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    pen_path(&mut harness, &[(0.7, 0.2), (0.7, 0.8)], 1.0);
    let mut ipad = Ipad::default();
    let eraser = center_of(&harness, ERASER_BUTTON);
    let [start, middle, end] = [0.2, 0.55, 0.85].map(|u| on_canvas(&harness, (u, 0.5)));
    ipad.down(&mut harness, PEN, start);
    ipad.slide(&mut harness, PEN, middle);
    ipad.down(&mut harness, FINGER, eraser);
    ipad.slide(&mut harness, PEN, end);
    ipad.up(&mut harness, FINGER);
    ipad.up(&mut harness, PEN);
    let lines = |h: &Harness<'_, PaintApp>| {
        let picture = Picture::sent_by(h);
        [(0.4, 0.5), (0.7, 0.5), (0.7, 0.3)].map(|at| picture.has_line(LineLayer::Pen, at))
    };
    assert_eq!(lines(&harness), [true, false, true]);

    let (from, to) = (
        on_canvas(&harness, (0.6, 0.5)),
        on_canvas(&harness, (0.8, 0.5)),
    );
    ipad.down(&mut harness, PEN, from);
    ipad.slide(&mut harness, PEN, to);
    ipad.up(&mut harness, PEN);
    assert_eq!(lines(&harness), [true; 3], "離しても消しゴムのまま");
}

#[test]
fn quick_undo_redo_and_panels_work_with_panels_hidden() {
    let mut harness = app_with_quick_bar();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    let mut ipad = Ipad::default();
    let panels = center_of(&harness, PANELS_BUTTON);
    ipad.tap(&mut harness, FINGER, panels);
    assert!(harness.query_by_label("清書(ペン)").is_none());
    for v in [0.3, 0.6] {
        pen_path(&mut harness, &[(0.3, v), (0.7, v)], 1.0);
    }
    let lines = |h: &Harness<'_, PaintApp>| {
        let picture = Picture::sent_by(h);
        [(0.5, 0.3), (0.5, 0.6)].map(|at| picture.has_line(LineLayer::Pen, at))
    };
    let undo = center_of(&harness, UNDO_BUTTON);
    let redo = center_of(&harness, REDO_BUTTON);
    ipad.tap(&mut harness, FINGER, undo);
    assert_eq!(lines(&harness), [true, false], "1回で1段だけ戻らない");
    ipad.tap(&mut harness, FINGER, undo);
    assert_eq!(lines(&harness), [false, false]);
    ipad.tap(&mut harness, FINGER, redo);
    assert_eq!(lines(&harness), [true, false]);
    ipad.tap(&mut harness, FINGER, panels);
    assert!(harness.query_by_label("清書(ペン)").is_some());
}

#[test]
fn size_slider_changes_radius_of_current_tool_by_finger_and_mouse() {
    let mut harness = app_with_quick_bar();
    let mut ipad = Ipad::default();
    let wet = radius_in_panel(&harness);
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    let before = radius_in_panel(&harness);
    let slider = center_of(&harness, SIZE_SLIDER);
    ipad.down(&mut harness, FINGER, slider);
    assert_eq!(radius_in_panel(&harness), before, "触れただけで変わる");
    ipad.slide(&mut harness, FINGER, slider - egui::vec2(0.0, 30.0));
    let bigger = radius_in_panel(&harness);
    assert!(bigger > before * 1.2, "{before} → {bigger}");
    assert!(
        shown_texts(&harness)
            .iter()
            .filter(|t| **t == format!("{bigger:.1} px"))
            .count()
            >= 2,
        "キャンバスに実寸の輪と太さが出ない"
    );
    ipad.up(&mut harness, FINGER);

    harness.event(egui::Event::PointerMoved(slider));
    harness.event(primary_button(slider, true));
    frame(&mut harness);
    harness.event(egui::Event::PointerMoved(slider + egui::vec2(0.0, 60.0)));
    frame(&mut harness);
    harness.event(primary_button(slider + egui::vec2(0.0, 60.0), false));
    frames(&mut harness, 2);
    let smaller = radius_in_panel(&harness);
    assert!(smaller < bigger / 1.2, "{bigger} → {smaller}");

    click_in_panel(&mut harness, "水彩(乾く前)");
    frames(&mut harness, 2);
    assert_eq!(
        radius_in_panel(&harness),
        wet,
        "ほかのツールの太さまで変わる"
    );
}

#[test]
fn finger_sliding_onto_next_button_presses_only_the_first_one() {
    let mut harness = app_with_quick_bar();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    let mut ipad = Ipad::default();
    let draw = |h: &mut Harness<'_, PaintApp>, ipad: &mut Ipad, v: f32| {
        let [from, to] = [0.3, 0.7].map(|u| on_canvas(h, (u, v)));
        ipad.down(h, PEN, from);
        ipad.slide(h, PEN, to);
        ipad.up(h, PEN);
        assert!(
            Picture::sent_by(h).has_line(LineLayer::Pen, (0.5, v)),
            "線が引けない"
        );
    };
    let [shift, eraser, panels, slider] =
        [SHIFT_BUTTON, ERASER_BUTTON, PANELS_BUTTON, SIZE_SLIDER].map(|b| center_of(&harness, b));
    ipad.down(&mut harness, FINGER, shift);
    ipad.slide(&mut harness, FINGER, eraser);
    draw(&mut harness, &mut ipad, 0.3);
    ipad.up(&mut harness, FINGER);

    ipad.down(&mut harness, FINGER, slider);
    ipad.slide(&mut harness, FINGER, panels);
    draw(&mut harness, &mut ipad, 0.6);
    ipad.up(&mut harness, FINGER);
    assert!(
        harness.query_by_label("清書(ペン)").is_some(),
        "触れていない「パネル」が効いた"
    );
}

#[test]
fn press_and_release_within_one_frame_still_works() {
    let mut harness = app_with_quick_bar();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    for v in [0.3, 0.6] {
        pen_path(&mut harness, &[(0.3, v), (0.7, v)], 1.0);
    }
    let undo = center_of(&harness, UNDO_BUTTON);
    let click = vec![
        egui::Event::PointerMoved(undo),
        primary_button(undo, true),
        primary_button(undo, false),
    ];
    one_frame_with(&mut harness, click);
    frames(&mut harness, 2);
    let picture = Picture::sent_by(&harness);
    assert!(picture.has_line(LineLayer::Pen, (0.5, 0.3)));
    assert!(!picture.has_line(LineLayer::Pen, (0.5, 0.6)));
}

#[test]
fn eraser_button_is_disabled_while_selecting_lines() {
    let mut harness = app_with_quick_bar();
    click_in_panel(&mut harness, "清書(ペン)");
    frames(&mut harness, 2);
    let disabled =
        |h: &Harness<'_, PaintApp>| h.get_by_label(ERASER_BUTTON).accesskit_node().is_disabled();
    assert!(!disabled(&harness));
    harness.get_by_label("範囲選択").click();
    frames(&mut harness, 2);
    assert!(disabled(&harness));
}

#[test]
fn menu_over_quick_bar_takes_the_touch() {
    let mut harness = app_with_quick_bar();
    let mut ipad = Ipad::default();
    let menu = center_of(&harness, "ファイル");
    ipad.tap(&mut harness, FINGER, menu);
    frames(&mut harness, 3);
    let item = harness.get_by_label("新規キャンバス…").rect();
    let bar = harness.get_by_label(SHIFT_BUTTON).rect();
    let over_bar = egui::pos2(bar.center().x, item.center().y);
    assert!(item.contains(over_bar), "メニューが左端に重なっていない");
    ipad.tap(&mut harness, FINGER, over_bar);
    frames(&mut harness, 3);
    assert!(harness.query_by_label("作成する").is_some());
}
