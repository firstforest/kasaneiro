//! 合否は判定しない。読み手は .claude/agents/ui-reviewer.md

mod common;

use common::*;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, wgpu::WgpuTestRenderer};
use kasaneiro::app::PaintApp;
use kasaneiro::headless::Image;
use kasaneiro::video::VideoJob;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;

type App = Harness<'static, PaintApp>;

const SCALE: f32 = 2.0;
/// WCAG 2.2 SC 2.5.8
const MIN_TARGET: f32 = 24.0;

const NORMAL: egui::Vec2 = egui::vec2(1100.0, 780.0);
const SMALL: egui::Vec2 = egui::vec2(900.0, 600.0);
const TALL: egui::Vec2 = egui::vec2(1100.0, 2600.0);

#[test]
#[ignore = "UI レビュー用の撮影。`mise run ui:gallery` で回す"]
fn capture_all() {
    let dir = out_dir();
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }

    main_screens();
    layers();
    dev_mode();
    menus_and_modals();
    timer();
    video_export();
    water_level();
    quick_bar();
    println!("{}", dir.display());
}

fn main_screens() {
    for (name, size, theme) in [
        ("main", NORMAL, egui::Theme::Dark),
        ("main-light", NORMAL, egui::Theme::Light),
        ("main-small-window", SMALL, egui::Theme::Dark),
        ("main-tall", TALL, egui::Theme::Dark),
    ] {
        shoot(&mut app(size, theme), name);
    }

    let mut h = dark();
    hover(&mut h, "乾かす(固定)");
    frames(&mut h, 60);
    shoot(&mut h, "tooltip");
}

fn layers() {
    let mut h = dark();
    click(&mut h, "パレット(4色一式)");
    shoot(&mut h, "palette-list");

    for (name, layer) in [
        ("layer-highlight", "ハイライト(白)"),
        ("layer-pen", "清書(ペン)"),
        ("layer-pencil", "下書き(鉛筆)"),
    ] {
        let mut h = dark();
        click(&mut h, layer);
        shoot(&mut h, name);
    }

    let mut h = dark();
    click(&mut h, "水張り");
    let loop_line = [(0.3, 0.3), (0.6, 0.25), (0.7, 0.5), (0.5, 0.7), (0.3, 0.6)];
    let rect = logical(h.get_by_label("キャンバス").rect());
    for (i, (u, v)) in loop_line.into_iter().enumerate() {
        let phase = if i == 0 {
            egui::TouchPhase::Start
        } else {
            egui::TouchPhase::Move
        };
        h.event(egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase,
            pos: rect.lerp_inside(egui::vec2(u, v)),
            force: Some(1.0),
        });
        frames(&mut h, 1);
    }
    shoot(&mut h, "flood-loop");

    let mut h = dark();
    click(&mut h, "下書き(鉛筆)");
    drag(&mut h, (0.3, 0.3), (0.6, 0.4));
    click(&mut h, "下書きの色");
    shoot(&mut h, "pencil-color");

    let mut h = dark();
    click(&mut h, "下書き(鉛筆)");
    drag(&mut h, (0.3, 0.3), (0.6, 0.4));
    click(&mut h, "範囲選択");
    drag(&mut h, (0.2, 0.2), (0.7, 0.5));
    shoot(&mut h, "line-select");

    let mut h = dark();
    click(&mut h, "塗る色 2:");
    drag(&mut h, (0.2, 0.3), (0.8, 0.3));
    shoot(&mut h, "wet-painted");
    click(&mut h, "乾かす(固定)");
    click(&mut h, "乾いた層 1");
    shoot(&mut h, "layer-dried");
    click(&mut h, "この層を削除…");
    shoot(&mut h, "layer-dried-delete");
}

fn dev_mode() {
    let mut h = app(TALL, egui::Theme::Dark);
    click(&mut h, "🔧 開発モード");
    click(&mut h, "調整パラメータ(味付け)");
    click(&mut h, "表示・診断");
    click(&mut h, "回転");
    shoot(&mut h, "dev-mode-tall");
}

fn menus_and_modals() {
    use egui::Theme::{Dark, Light};
    for (name, theme, path) in [
        ("menu-file", Dark, &["ファイル"][..]),
        ("menu-help", Dark, &["ヘルプ"]),
        ("modal-color", Dark, &["色をつくる(#1)…"]),
        ("modal-new-canvas", Dark, &["ファイル", "新規キャンバス…"]),
        ("modal-preset", Dark, &["ファイル", "設定プリセット…"]),
        (
            "modal-timelapse",
            Dark,
            &["ファイル", "制作過程の動画を書き出す (MP4)…"],
        ),
        ("modal-clear", Dark, &["ファイル", "全部消す…"]),
        ("modal-clear-light", Light, &["ファイル", "全部消す…"]),
        ("modal-shortcuts", Dark, &["ヘルプ", "操作説明…"]),
        ("modal-about", Dark, &["ヘルプ", "かさねいろについて…"]),
    ] {
        let mut h = app(NORMAL, theme);
        for item in path {
            click(&mut h, item);
        }
        shoot(&mut h, name);
    }
}

fn timer() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let mut h = app(NORMAL, theme);
        click(&mut h, "タイマー");
        shoot(&mut h, &format!("timer-menu-{theme:?}"));
        click(&mut h, "5分");
        click(&mut h, "スタート");
        shoot(&mut h, &format!("timer-running-{theme:?}"));
        click(&mut h, "タイマー");
        shoot(&mut h, &format!("timer-running-menu-{theme:?}"));
        click(&mut h, "一時停止");
        shoot(&mut h, &format!("timer-paused-{theme:?}"));
        click(&mut h, "タイマー");
        click(&mut h, "再開");
        for (name, secs) in [("last-minute", 250.0), ("over", 60.0)] {
            let now = h.ctx.input(|i| i.time);
            h.input_mut().time = Some(now + secs);
            frames(&mut h, 1);
            h.input_mut().time = None;
            frames(&mut h, 2);
            shoot(&mut h, &format!("timer-{name}-{theme:?}"));
        }
    }
}

fn video_export() {
    for (name, size, theme) in [
        ("video-export", NORMAL, egui::Theme::Dark),
        ("video-export-light", NORMAL, egui::Theme::Light),
        ("video-export-small-window", SMALL, egui::Theme::Dark),
    ] {
        let mut h = app(size, theme);
        let (finish, wait) = std::sync::mpsc::channel::<()>();
        h.state_mut().watch_video_export(VideoJob::run(
            "絵.mp4".into(),
            100,
            move |_, progress| {
                progress
                    .done
                    .store(35, std::sync::atomic::Ordering::Relaxed);
                let _ = wait.recv();
                Ok(())
            },
        ));
        frames(&mut h, 5);
        let now = h.ctx.input(|i| i.time);
        h.input_mut().time = Some(now + 60.0);
        frames(&mut h, 1);
        h.input_mut().time = None;
        frames(&mut h, 2);
        shoot(&mut h, name);
        drop(finish);
    }
}

#[test]
#[ignore = "書き出し中の表示だけの撮影"]
fn capture_video_export() {
    video_export();
}

fn water_level() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let mut h = app(NORMAL, theme);
        click(&mut h, "水");
        click(&mut h, "塗る色 2:");
        drag(&mut h, (0.2, 0.3), (0.8, 0.3));
        click(&mut h, "⏩ この水位まで");
        shoot(&mut h, &format!("water-level-waiting-{theme:?}"));
        click(&mut h, "水位を見る");
        drag(&mut h, (0.3, 0.2), (0.5, 0.6));
        shoot(&mut h, &format!("water-level-shown-{theme:?}"));
    }
}

fn quick_bar() {
    const IPAD: egui::Vec2 = egui::vec2(1180.0, 746.0);
    for (name, size, theme, layer) in [
        ("quick-bar", IPAD, egui::Theme::Dark, "水彩(乾く前)"),
        ("quick-bar-light", IPAD, egui::Theme::Light, "清書(ペン)"),
        (
            "quick-bar-small-window",
            SMALL,
            egui::Theme::Dark,
            "水彩(乾く前)",
        ),
    ] {
        let mut h = app(size, theme);
        click(&mut h, "表示");
        click(&mut h, "左端のショートカット");
        h.key_press(egui::Key::Escape);
        frames(&mut h, 3);
        click(&mut h, layer);
        shoot(&mut h, name);
        for (held, target) in [
            ("shift", "ショートカット: Shift"),
            ("size", "ショートカット: 太さ"),
        ] {
            let pos = logical(h.get_by_label(target).rect()).center();
            let touch = |phase| egui::Event::Touch {
                device_id: egui::TouchDeviceId(1),
                id: egui::TouchId(1),
                phase,
                pos,
                force: Some(1.0),
            };
            h.event(touch(egui::TouchPhase::Start));
            frames(&mut h, 2);
            shoot(&mut h, &format!("{name}-{held}"));
            h.event(touch(egui::TouchPhase::Cancel));
            frames(&mut h, 2);
        }
    }
}

#[test]
#[ignore = "左端のショートカットだけの撮影"]
fn capture_quick_bar() {
    quick_bar();
}

fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ui-gallery")
}

fn app(size: egui::Vec2, theme: egui::Theme) -> App {
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(SCALE)
        .with_theme(theme)
        .with_step_dt(1.0 / 60.0)
        .renderer(WgpuTestRenderer::from_render_state(render_state()))
        .build_eframe(|cc| PaintApp::new(cc));
    frames(&mut harness, 5);
    harness
}

fn dark() -> App {
    app(NORMAL, egui::Theme::Dark)
}

fn frames(harness: &mut App, n: usize) {
    for _ in 0..n {
        harness.step();
        wait_for_gpu();
    }
}

/// 部品の矩形は物理ピクセルで返る
fn logical(rect: egui::Rect) -> egui::Rect {
    rect / SCALE
}

fn find<'h>(harness: &'h App, name: &'h str) -> egui_kittest::Node<'h> {
    harness
        .query_by_label(name)
        .unwrap_or_else(|| harness.get_by_label_contains(name))
}

fn hover(harness: &mut App, name: &str) -> egui::Pos2 {
    let pos = logical(find(harness, name).rect()).center();
    harness.event(egui::Event::PointerMoved(pos));
    pos
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn click(harness: &mut App, name: &str) {
    find(harness, name).scroll_to_me();
    frames(harness, 30);
    let pos = hover(harness, name);
    harness.event(button(pos, true));
    harness.event(button(pos, false));
    // モーダルの大きさとフェードが落ち着くまで待つ
    frames(harness, 30);
}

fn drag(harness: &mut App, from: (f32, f32), to: (f32, f32)) {
    let rect = logical(harness.get_by_label("キャンバス").rect());
    let at = |t: f32| {
        rect.lerp_inside(egui::vec2(
            from.0 + (to.0 - from.0) * t,
            from.1 + (to.1 - from.1) * t,
        ))
    };
    harness.event(egui::Event::PointerMoved(at(0.0)));
    harness.event(button(at(0.0), true));
    frames(harness, 1);
    for i in 1..=20 {
        harness.event(egui::Event::PointerMoved(at(i as f32 / 20.0)));
        frames(harness, 1);
    }
    harness.event(button(at(1.0), false));
    frames(harness, 5);
}

struct Part {
    role: String,
    name: String,
    value: String,
    disabled: bool,
    clipped: bool,
    interactive: bool,
    rect: egui::Rect,
    layer: egui::LayerId,
}

fn visible_parts(ctx: &egui::Context) -> HashMap<u64, (egui::LayerId, egui::Rect)> {
    let modal = ctx.memory(|m| m.top_modal_layer());
    ctx.viewport(|v| {
        v.prev_pass
            .widgets
            .layers()
            .filter(|(layer, _)| modal.is_none_or(|m| **layer == m || layer.order > m.order))
            .flat_map(|(_, widgets)| widgets)
            .filter(|w| w.interact_rect.is_positive())
            .map(|w| (w.id.value(), (w.layer_id, w.interact_rect)))
            .collect()
    })
}

fn shoot(harness: &mut App, name: &str) {
    let shot = harness.render().expect("描画");
    let image = Image {
        width: shot.width(),
        height: shot.height(),
        rgba: shot.into_raw(),
    };
    let dir = out_dir();
    save_png(&image, &dir.join(format!("{name}.png")), None);

    let parts = parts(harness);
    let mut tsv =
        String::from("役割\t名前\t値\t状態\tx\ty\t幅\t高さ\t押せる大きさ\tコントラスト\n");
    for (i, p) in parts.iter().enumerate() {
        writeln!(
            tsv,
            "{}\t{}\t{}\t{}\t{:.0}\t{:.0}\t{:.1}\t{:.1}\t{}\t{}",
            p.role,
            p.name,
            p.value,
            match (p.disabled, p.clipped) {
                (true, true) => "無効・一部だけ見える",
                (true, false) => "無効",
                (false, true) => "一部だけ見える",
                (false, false) => "",
            },
            p.rect.min.x,
            p.rect.min.y,
            p.rect.width(),
            p.rect.height(),
            target_size(&parts, i),
            contrast(&image, p.rect).map_or(String::new(), |c| format!("{c:.1}")),
        )
        .unwrap();
    }
    std::fs::write(dir.join(format!("{name}.tsv")), tsv).unwrap();
}

fn parts(harness: &App) -> Vec<Part> {
    use egui::accesskit::Role;
    let visible = visible_parts(&harness.ctx);
    let clean = |s: Option<String>| s.unwrap_or_default().replace(['\n', '\t'], " / ");
    harness
        .root()
        .children_recursive()
        .filter_map(|node| {
            let ak = node.accesskit_node();
            ak.bounding_box()?;
            let rect = logical(node.rect());
            let role = ak.role();
            let container = matches!(
                role,
                Role::GenericContainer
                    | Role::TextRun
                    | Role::Window
                    | Role::Pane
                    | Role::ScrollView
            );
            if container {
                return None;
            }
            let &(layer, shown) = visible.get(&ak.locate().0.0)?;
            Some(Part {
                role: format!("{role:?}"),
                clipped: !shown.expand(0.5).contains_rect(rect),
                layer,
                name: clean(ak.label()),
                value: clean(ak.value().or(ak.numeric_value().map(|v| format!("{v:.2}")))),
                disabled: ak.is_disabled(),
                interactive: matches!(
                    role,
                    Role::Button
                        | Role::CheckBox
                        | Role::RadioButton
                        | Role::Slider
                        | Role::SpinButton
                        | Role::TextInput
                        | Role::ComboBox
                        | Role::Link
                        | Role::ColorWell
                ),
                rect,
            })
        })
        .collect()
}

/// 24px 未満でも、中心に置いた直径 24px の円が隣にかからなければ「余白で可」
fn target_size(parts: &[Part], index: usize) -> &'static str {
    let undersized = |p: &Part| p.rect.width() < MIN_TARGET || p.rect.height() < MIN_TARGET;
    let me = &parts[index];
    if !me.interactive || me.clipped {
        return "";
    }
    if !undersized(me) {
        return "可";
    }
    let center = me.rect.center();
    let crowded = parts.iter().enumerate().any(|(i, other)| {
        i != index
            && other.interactive
            && !other.clipped
            && other.layer == me.layer
            && (other.rect.distance_to_pos(center) < MIN_TARGET / 2.0
                || undersized(other) && other.rect.center().distance(center) < MIN_TARGET)
    });
    if crowded { "不足" } else { "余白で可" }
}

/// いちばん多い色を地とみなす概算
fn contrast(image: &Image, rect: egui::Rect) -> Option<f32> {
    let px = |v: f32, max: u32| ((v * SCALE).max(0.0) as u32).min(max);
    let (x0, x1) = (px(rect.min.x, image.width), px(rect.max.x, image.width));
    let (y0, y1) = (px(rect.min.y, image.height), px(rect.max.y, image.height));
    let mut counts: HashMap<[u8; 3], u32> = HashMap::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * image.width + x) * 4) as usize;
            let c = [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2]];
            *counts.entry(c).or_default() += 1;
        }
    }
    let ground = luminance(*counts.iter().max_by_key(|(_, n)| **n)?.0);
    counts
        .keys()
        .map(|&c| {
            let l = luminance(c);
            (l.max(ground) + 0.05) / (l.min(ground) + 0.05)
        })
        .reduce(f32::max)
}

/// WCAG の相対輝度
fn luminance(rgb: [u8; 3]) -> f32 {
    let [r, g, b] = rgb.map(|c| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
