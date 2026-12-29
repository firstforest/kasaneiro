//! シェーダーの数値は固定せず、「目で見て判定する体験」が壊れていないかを色相・明度の帯で見る。
//! 落ちたらまず target/tmp/e2e/*.png を見る。
//! 既定パレット: 0=ハンザイエロー / 1=フタロブルー / 2=キナクリドンマゼンタ / 3=バーントシェンナ

use ::brush::Splat;
use ::brush::load::{BrushLoad, PIGMENT_MAX};
use ::replay::RecordedStroke;
use ::tool::WetTool;
use canvas::CanvasSpec;
use gpu::headless::{HeadlessCanvas, Image};
use lineart::LineLayer;
use lineart::LineTransform;
use params::SimParams;
use test_engine::*;

const YELLOW: u32 = 0;
const BLUE: u32 = 1;
const SIENNA: u32 = 3;

/// 黄 ≈ 60°、青 ≈ 200° の間
const GREEN_HUE: std::ops::Range<f32> = 90.0..170.0;

fn paper(c: &HeadlessCanvas) -> [f32; 3] {
    c.snapshot().unwrap().mean_rgb(0, 0, 32, 32)
}

/// two-color-adjacent.json: 黄 y=230 / 青 y=258、x=120..390
#[test]
fn wet_on_wet_blends_into_green_gradient() {
    let mut c = canvas();
    let stored = store::strokes::load("two-color-adjacent").unwrap();
    c.set_palette(stored.palette);
    c.play(stored.recording);
    c.idle(120);
    let img = c.snapshot().unwrap();
    let png = save(&img, "wet_on_wet");

    let rows: Vec<(u32, [f32; 3])> = (216..272)
        .step_by(4)
        .map(|y| (y, img.mean_rgb(200, y, 310, y + 4)))
        .collect();
    let profile: Vec<String> = rows
        .iter()
        .map(|(y, m)| {
            let (h, s, v) = hsv(*m);
            format!("y={y} h={h:.0} s={s:.2} v={v:.2}")
        })
        .collect();
    let ctx = format!("{}\n{}", png.display(), profile.join("\n"));

    let (top_h, _, _) = hsv(rows.first().unwrap().1);
    let (bottom_h, _, _) = hsv(rows.last().unwrap().1);
    assert!((40.0..80.0).contains(&top_h), "上端が黄でない\n{ctx}");
    assert!((170.0..240.0).contains(&bottom_h), "下端が青でない\n{ctx}");
    assert!(
        rows.iter().any(|(_, m)| {
            let (h, s, _) = hsv(*m);
            // 筆跡の重なりで顔料が積み上がらず全体が淡いので、彩度は控えめに見る
            GREEN_HUE.contains(&h) && s > 0.05
        }),
        "境界に緑が出ていない(混ざっていない)\n{ctx}"
    );
    // 境目は灰色に近く、色相はわずかな色の揺れで大きく振れるので、RGB の距離で見る
    let dist = |a: [f32; 3], b: [f32; 3]| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    let total = dist(rows.first().unwrap().1, rows.last().unwrap().1);
    let max_step = rows
        .windows(2)
        .map(|w| dist(w[0].1, w[1].1))
        .fold(0.0f32, f32::max);
    let ratio = max_step / total;
    eprintln!("隣の行の色の差の最大 / 黄→青の差 = {ratio:.3}");
    assert!(
        ratio < 0.35,
        "色が段差で切り替わっている(隣の行の差が黄→青の差の {:.0}%)\n{ctx}",
        ratio * 100.0
    );
    let gap = rows
        .iter()
        .map(|(_, m)| lightness(*m))
        .fold(0.0f32, f32::max);
    assert!(
        gap < lightness(paper(&c)) - 0.05,
        "境界に白い隙間がある\n{ctx}"
    );
}

#[test]
fn merge_into_base_keeps_look_at_render_scale() {
    let mut c = canvas_with(A6);
    // 重ね順が効く KM 合成の交差部も比べる
    let strokes = [
        (YELLOW, [100.0, 250.0], [400.0, 250.0]),
        (BLUE, [250.0, 100.0], [250.0, 400.0]),
        (SIENNA, [120.0, 120.0], [380.0, 380.0]),
    ];
    for (channel, a, b) in strokes {
        c.play(recording(vec![stroke(WetTool::Paint, channel, a, b, 0)]));
        c.idle(120);
        c.bake_dry().unwrap();
    }
    let look = |c: &mut HeadlessCanvas| {
        [0, 1].map(|mode| {
            c.params.compose_mode = mode;
            c.idle(1); // 合成キャッシュを焼き直すフレーム
            c.export_image().unwrap()
        })
    };
    let before = look(&mut c);
    c.merge_into_base(2).unwrap();
    assert_eq!(c.layer_count(), 1);
    let after = look(&mut c);
    let png = save(&after[1], "merge_into_base_x1.5");

    for mode in 0..2 {
        let worst = before[mode]
            .rgba
            .iter()
            .zip(&after[mode].rgba)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        // 下地は合成キャッシュと同じ半精度なので、丸めの差が 8bit で数段出る
        assert!(
            worst <= 2,
            "統合で見た目が変わった(合成方式 {mode}、最大差 {worst})\n{}",
            png.display()
        );
    }

    c.play(recording(vec![hstroke(
        WetTool::Paint,
        BLUE,
        100.0,
        400.0,
        450.0,
        0,
    )]));
    c.idle(120);
    c.bake_dry().unwrap();
    assert_eq!(c.layer_count(), 2);
}

/// 斜めのストロークで階段の縁を作り、縁のアンチエイリアスが乾いた層にも同じに掛かることも見る
#[test]
fn bake_keeps_look() {
    check_bake_keeps_look(CanvasSpec::square(512), "bake_keeps_look");
}

#[test]
fn bake_keeps_look_at_render_scale() {
    check_bake_keeps_look(A6, "bake_keeps_look_x1.5");
}

fn check_bake_keeps_look(spec: CanvasSpec, name: &str) {
    let mut c = canvas_with(spec);
    c.params.dry_shift = 1.0;
    c.params.dry_gran = 0.0;
    c.params.dry_edge = 0.0;
    c.play(recording(vec![
        stroke(WetTool::Paint, BLUE, [100.0, 140.0], [400.0, 330.0], 0),
        stroke(WetTool::Paint, YELLOW, [120.0, 380.0], [380.0, 160.0], 80),
    ]));
    c.idle(120);
    // 水が残っていると湿レイヤーは濡れの暗さが乗るので、水だけ抜いて顔料をその場に沈める
    c.fast_dry().unwrap();
    let look = |c: &mut HeadlessCanvas| {
        [0, 1].map(|mode| {
            c.params.compose_mode = mode;
            c.idle(1); // 合成キャッシュを焼き直すフレーム
            c.export_image().unwrap()
        })
    };
    let worst = |a: &Image, b: &Image| {
        a.rgba
            .iter()
            .zip(&b.rgba)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap()
    };
    let before = look(&mut c);
    c.bake_dry().unwrap();
    assert_eq!(c.layer_count(), 1);
    let after = look(&mut c);
    save(&before[1], &format!("{name}_before"));
    let png = save(&after[1], &format!("{name}_after"));

    // 乗算は湿レイヤーと乾いた層で式が違い、縁のアンチエイリアスがなくても 8bit で数段ずれる。
    // KM は同じ式なので半精度の丸めだけ
    for (mode, tolerance) in [(0, 4), (1, 2)] {
        let d = worst(&before[mode], &after[mode]);
        eprintln!("合成方式 {mode}: 乾かす前後の最大差 {d}");
        assert!(
            d <= tolerance,
            "乾かすと見た目が変わった(合成方式 {mode}、最大差 {d})\n{}",
            png.display()
        );
    }

    // edge_aa だけ変え、合成キャッシュが焼き直されることも見る
    c.params.edge_aa = 0.0;
    c.idle(1);
    let stair = c.export_image().unwrap();
    let d = worst(&after[1], &stair);
    eprintln!("edge_aa 1 と 0 の最大差 {d}");
    assert!(
        d >= 8,
        "乾いた層に縁のアンチエイリアスが掛かっていない(edge_aa 0 との最大差 {d})\n{}",
        png.display()
    );
}

#[test]
fn dried_layer_density_scales_look() {
    let mut c = canvas();
    c.play(recording(vec![hstroke(
        WetTool::Paint,
        BLUE,
        100.0,
        400.0,
        250.0,
        0,
    )]));
    c.idle(120);
    c.bake_dry().unwrap();
    let look = |c: &mut HeadlessCanvas, density: f32| {
        c.set_layer_density(0, density);
        c.idle(1); // 合成キャッシュを焼き直すフレーム
        c.snapshot().unwrap()
    };
    let base = look(&mut c, 1.0);
    let light = look(&mut c, 0.4);
    let dark = look(&mut c, 2.0);
    let none = look(&mut c, 0.0);
    let back = look(&mut c, 1.0);
    let png = save(&light, "dried_layer_density");

    let sum = |rgb: [f32; 3]| rgb.iter().sum::<f32>();
    let at = |img: &Image| sum(img.mean_rgb(200, 245, 300, 255));
    let paper = sum(base.mean_rgb(200, 400, 300, 410));
    let ctx = format!(
        "{}\n倍率1={} 0.4={} 2={} 0={} 紙={paper}",
        png.display(),
        at(&base),
        at(&light),
        at(&dark),
        at(&none)
    );
    assert!(
        at(&dark) < at(&base) && at(&base) < at(&light) && at(&light) < paper,
        "濃さが倍率の順に並ばない\n{ctx}"
    );
    assert!(
        (at(&none) - paper).abs() < 0.02,
        "倍率 0 で紙に戻らない\n{ctx}"
    );
    assert!(
        base.rgba == back.rgba,
        "倍率を 1 に戻しても元の見た目にならない\n{ctx}"
    );
}

#[test]
fn glazing_layers_over_dried_paint() {
    let mut c = canvas();
    c.play(recording(vec![hstroke(
        WetTool::Paint,
        YELLOW,
        100.0,
        400.0,
        200.0,
        0,
    )]));
    c.idle(120);
    c.bake_dry().unwrap();
    let under = c.snapshot().unwrap();

    c.play(recording(vec![stroke(
        WetTool::Paint,
        BLUE,
        [250.0, 100.0],
        [250.0, 300.0],
        0,
    )]));
    c.idle(120);
    c.bake_dry().unwrap();
    let img = c.snapshot().unwrap();
    let png = save(&img, "glazing");

    assert_eq!(c.layer_count(), 2);
    let yellow_before = under.mean_rgb(120, 195, 180, 205);
    let yellow_after = img.mean_rgb(120, 195, 180, 205);
    let cross = img.mean_rgb(245, 195, 255, 205);
    let blue = img.mean_rgb(245, 120, 255, 140);
    let ctx = format!(
        "{}\n黄(前)={yellow_before:?} 黄(後)={yellow_after:?} 交差={cross:?} {:?} 青={blue:?}",
        png.display(),
        hsv(cross)
    );

    assert!(
        dist(yellow_before, yellow_after) < 0.01,
        "上塗りで乾いた下の層が動いた\n{ctx}"
    );
    let (h, s, _) = hsv(cross);
    assert!(
        GREEN_HUE.contains(&h) && s > 0.1,
        "交差部が緑に重なっていない\n{ctx}"
    );
    assert!(
        lightness(cross) < lightness(yellow_after).min(lightness(blue)),
        "交差部が黄・青どちらより濃くなっていない\n{ctx}"
    );
}

#[test]
fn erase_restores_paper_white() {
    let mut c = canvas();
    let paper = paper(&c);
    c.play(recording(vec![hstroke(
        WetTool::Paint,
        YELLOW,
        100.0,
        400.0,
        256.0,
        0,
    )]));
    c.idle(30);
    c.play(recording(vec![hstroke(
        WetTool::Erase,
        0,
        220.0,
        300.0,
        256.0,
        0,
    )]));
    c.idle(60);
    let img = c.snapshot().unwrap();
    let png = save(&img, "erase");

    let erased = img.mean_rgb(250, 250, 270, 262);
    let kept = img.mean_rgb(120, 250, 180, 262);
    let ctx = format!(
        "{}\n消去部={erased:?} 残り={kept:?} 紙={paper:?}",
        png.display()
    );
    assert!(
        dist(erased, paper) < 0.02,
        "消去部が紙の白に戻っていない\n{ctx}"
    );
    assert!(hsv(kept).1 > 0.2, "消していない部分まで色が抜けた\n{ctx}");
}

/// 0 = 変化なし、1 = 紙の白まで
fn lift_ratio(channel: u32, name: &str) -> (f32, String) {
    let mut c = canvas();
    let paper = lightness(paper(&c));
    c.play(recording(vec![hstroke(
        WetTool::Paint,
        channel,
        100.0,
        400.0,
        256.0,
        0,
    )]));
    c.idle(120);
    c.fast_dry().unwrap();
    let before = c.snapshot().unwrap();
    c.play(recording(vec![hstroke(
        WetTool::Lift,
        channel,
        220.0,
        300.0,
        256.0,
        0,
    )]));
    c.idle(10);
    c.play(recording(vec![hstroke(
        WetTool::Absorb,
        channel,
        220.0,
        300.0,
        256.0,
        0,
    )]));
    c.idle(10);
    c.fast_dry().unwrap();
    let img = c.snapshot().unwrap();
    let png = save(&img, name);

    let b = lightness(before.mean_rgb(250, 250, 270, 262));
    let a = lightness(img.mean_rgb(250, 250, 270, 262));
    let kept_before = before.mean_rgb(120, 250, 180, 262);
    let kept_after = img.mean_rgb(120, 250, 180, 262);
    let ctx = format!(
        "{}\n明度 前={b:.3} 後={a:.3} 紙={paper:.3} 範囲外 前={kept_before:?} 後={kept_after:?}",
        png.display()
    );
    assert!(
        dist(kept_before, kept_after) < 0.03,
        "削っていない部分まで変わった\n{ctx}"
    );
    ((a - b) / (paper - b), ctx)
}

/// 染みつき(ω)の強いフタロブルーは、弱いバーントシェンナより削れ残る
#[test]
fn staining_pigment_resists_lift() {
    let (sienna, ctx_s) = lift_ratio(SIENNA, "lift_sienna_cmp");
    let (blue, ctx_b) = lift_ratio(BLUE, "lift_blue");
    assert!(
        sienna > 0.3,
        "削っても薄くならない(回復率 {sienna:.2})\n{ctx_s}"
    );
    assert!(
        blue < sienna - 0.1,
        "染みつきの差が削れ方に出ていない(青 {blue:.2} / シェンナ {sienna:.2})\n{ctx_b}\n{ctx_s}"
    );
}

/// ping-pong の2枚がずれていれば、古い側が表に出て差が出る。横幅を超える高さ(y ≥ 256)にも描いて、
/// タイルの添字が横・縦で取り違えられていないかも見る
#[test]
fn active_tiles_match_full_compute_on_portrait() {
    let run = |active_tiles: u32| {
        let mut c = canvas_with(PORTRAIT);
        c.params.active_tiles = active_tiles;
        c.play(recording(vec![hstroke(
            WetTool::Paint,
            YELLOW,
            40.0,
            200.0,
            60.0,
            0,
        )]));
        c.idle(30);
        c.fast_dry().unwrap();
        c.play(recording(vec![stroke(
            WetTool::Paint,
            BLUE,
            [180.0, 120.0],
            [180.0, 300.0],
            0,
        )]));
        c.idle(30);
        c.bake_dry().unwrap();
        c.idle(3);
        c.play(recording(vec![hstroke(
            WetTool::Paint,
            SIENNA,
            30.0,
            230.0,
            340.0,
            0,
        )]));
        c.idle(30);
        c.snapshot().unwrap()
    };
    let tiled = run(1);
    let full = run(0);
    let png = save(&tiled, "active_tiles_portrait_tiled");
    save(&full, "active_tiles_portrait_full");
    let max_diff = tiled
        .rgba
        .iter()
        .zip(&full.rgba)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(
        max_diff <= 2,
        "縦長キャンバスでアクティブタイルの有無で絵が変わる(最大差 {max_diff}/255)\n{}",
        png.display()
    );
}

#[test]
fn active_tiles_follow_water_spreading_on_bare_paper() {
    let run = |active_tiles: u32| {
        let mut c = canvas_with(PORTRAIT);
        c.params.active_tiles = active_tiles;
        c.params.wick_bare = 1.0;
        c.params.wet_expand = 1.0;
        c.params.brush_water = 1.0;
        // 色を遠くまで広げてタイルの境目をまたがせる。混ざりにくくすると、またぐ前に止まる
        c.params.damp_slow = 0.0;
        c.params.brush_radius = 12.0;
        c.play(recording(vec![stroke(
            WetTool::Paint,
            BLUE,
            [126.0, 60.0],
            [126.0, 320.0],
            0,
        )]));
        let before = c.snapshot().unwrap();
        c.idle(400);
        (before, c.snapshot().unwrap())
    };
    let (before, tiled) = run(1);
    let (_, full) = run(0);
    let png = save(&tiled, "active_tiles_spreading_tiled");
    save(&full, "active_tiles_spreading_full");
    let beyond_brush = |img: &Image| img.mean_rgb(150, 100, 160, 280);
    assert!(
        dist(beyond_brush(&before), beyond_brush(&full)) > 0.05,
        "水が筆の外へ広がっていない\n{}",
        png.display()
    );
    let max_diff = tiled
        .rgba
        .iter()
        .zip(&full.rgba)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(
        max_diff <= 2,
        "広がる水がタイルの境目で止まる(最大差 {max_diff}/255)\n{}",
        png.display()
    );
}

/// 水が尽きた領域は濡れマスクを残したまま計算から外れる
#[test]
fn active_tiles_match_full_compute_after_evaporation() {
    let run = |active_tiles: u32| {
        let mut c = canvas();
        c.params.active_tiles = active_tiles;
        // 蒸発を速めて、水が尽きるまでを短く回す
        c.params.evap_rate = 0.02;
        c.play(recording(vec![hstroke(
            WetTool::Paint,
            YELLOW,
            80.0,
            420.0,
            200.0,
            0,
        )]));
        c.idle(200);
        c.params.evap_rate = 0.0003;
        c.play(recording(vec![stroke(
            WetTool::Paint,
            BLUE,
            [250.0, 120.0],
            [250.0, 260.0],
            0,
        )]));
        c.idle(60);
        c.snapshot().unwrap()
    };
    let tiled = run(1);
    let full = run(0);
    let png = save(&tiled, "active_tiles_evaporated_tiled");
    save(&full, "active_tiles_evaporated_full");
    let max_diff = tiled
        .rgba
        .iter()
        .zip(&full.rgba)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(
        max_diff <= 2,
        "蒸発後のアクティブタイルの有無で絵が変わる(最大差 {max_diff}/255)\n{}",
        png.display()
    );
}

/// Fast Dry・乾かす(bake)は current 側だけを書き替えるので、片方が古いまま残ると後でそのタイルを読むパスに混ざる
#[test]
fn inactive_tiles_keep_pingpong_in_sync_on_portrait() {
    let mut c = canvas_with(PORTRAIT);
    c.play(recording(vec![hstroke(
        WetTool::Paint,
        YELLOW,
        40.0,
        200.0,
        330.0,
        0,
    )]));
    c.idle(10);
    assert_ne!(
        c.pingpong_mismatch().unwrap(),
        [0; 3],
        "濡れている間は2枚が食い違うはず"
    );
    c.fast_dry().unwrap();
    c.idle(2);
    assert_eq!(
        c.pingpong_mismatch().unwrap(),
        [0; 3],
        "Fast Dry の後に2枚がずれている"
    );
    c.play(recording(vec![hstroke(
        WetTool::Paint,
        BLUE,
        40.0,
        200.0,
        80.0,
        0,
    )]));
    c.idle(10);
    c.bake_dry().unwrap();
    c.idle(2);
    assert_eq!(
        c.pingpong_mismatch().unwrap(),
        [0; 3],
        "乾かした後に2枚がずれている"
    );
}

#[test]
fn rectangular_canvas_paints_where_pointed() {
    let mut c = canvas_with(PORTRAIT);
    let paper = paper(&c);
    c.play(recording(vec![hstroke(
        WetTool::Paint,
        BLUE,
        40.0,
        120.0,
        320.0,
        0,
    )]));
    c.idle(30);
    let img = c.snapshot().unwrap();
    let png = save(&img, "rectangular_canvas");
    assert_eq!((img.width, img.height), (256, 384), "読み戻しの寸法");
    assert_eq!(img.rgba.len(), 256 * 384 * 4);
    let on = img.mean_rgb(70, 316, 90, 324);
    let (h, s, _) = hsv(on);
    assert!(
        (170.0..260.0).contains(&h) && s > 0.15,
        "指した位置が青くない: {on:?} {:?}\n{}",
        hsv(on),
        png.display()
    );
    for (x0, y0) in [(200u32, 70u32), (70, 60)] {
        let away = img.mean_rgb(x0, y0, x0 + 20, y0 + 8);
        assert!(
            dist(away, paper) < 0.03,
            "({x0}, {y0}) まで色が付いた: {away:?}\n{}",
            png.display()
        );
    }
}

#[test]
fn paint_brush_picks_up_wet_color() {
    let run = |pool: bool| {
        let mut c = canvas();
        if pool {
            let strokes = [230.0, 250.0, 270.0]
                .iter()
                .enumerate()
                .map(|(k, &y)| hstroke(WetTool::Paint, YELLOW, 60.0, 220.0, y, k as u32 * 40))
                .collect();
            c.play(recording(strokes));
            c.idle(10);
        }
        let mut thirsty = hstroke(WetTool::Paint, YELLOW, 80.0, 440.0, 250.0, 0);
        thirsty.load = Some(BrushLoad {
            water: 0.05,
            pigment: [0.0; 4],
            tip: None,
        });
        c.play(recording(vec![thirsty]));
        let brush = c.brush_load().unwrap();
        c.idle(120);
        (c.snapshot().unwrap(), brush)
    };
    let (img, brush) = run(true);
    let (control, control_brush) = run(false);
    let png = save(&img, "brush_pickup");
    save(&control, "brush_pickup_off");
    let trail = img.mean_rgb(300, 244, 420, 256);
    let control_trail = control.mean_rgb(300, 244, 420, 256);
    let ctx = format!(
        "{}
溜まりあり: 線 {:?} hsv {:?} 筆 {:?}
溜まりなし: 線 {:?} hsv {:?} 筆 {:?}",
        png.display(),
        trail,
        hsv(trail),
        brush,
        control_trail,
        hsv(control_trail),
        control_brush
    );

    assert!(
        brush.concentration() > 0.3 && brush.tip().water > 0.07,
        "筆が黄の溜まりを吸い込んでいない
{ctx}"
    );
    assert_eq!(
        control_brush.pigment, [0.0; 4],
        "透明な筆に色が入った
{ctx}"
    );
    let (h, s, _) = hsv(trail);
    assert!(
        (40.0..80.0).contains(&h) && s > hsv(control_trail).1 + 0.03,
        "吸い込んだ黄が先の紙へ運ばれていない
{ctx}"
    );
}

/// 出る量は穂先の濡れ具合の分だけ少ないので、腹の大きさ brush_hold の見積もりより少し長持ちする
#[test]
fn full_brush_depletes_on_dry_paper_only() {
    let mut c = canvas();
    c.play(recording(vec![hstroke(
        WetTool::Paint,
        BLUE,
        100.0,
        400.0,
        250.0,
        0,
    )]));
    let there = c.brush_load().unwrap();
    let mut back = hstroke(WetTool::Paint, BLUE, 400.0, 100.0, 250.0, 0);
    back.load = Some(there);
    c.play(recording(vec![back]));
    let back = c.brush_load().unwrap();
    // 腹だけで 300px 塗ったときの見積もり 0.5^(300 / 腹で塗れる長さ)
    let expected = 0.5f32.powf(300.0 / c.params.brush_length(c.params.brush_hold));
    let ctx = format!("行き {there:?} / 戻り {back:?}(腹の見積もり {expected:.2})");
    assert!(
        (expected - 0.02..0.97).contains(&there.water),
        "乾いた紙で筆が見込みどおり減っていない: {ctx}"
    );
    assert!(
        there.tip().water > 0.85 * there.water,
        "ふつうの速さで穂先が乾いた(腹からの補充が追いつかない): {ctx}"
    );
    // 紙が穂先とほぼ同じだけ濡れているので、戻りでは受け渡しが小さい
    assert!(
        back.water <= there.water + 0.01 && there.water - back.water < 0.5 * (1.0 - there.water),
        "自分が塗った所を戻って筆が大きく変わった: {ctx}"
    );
    assert!(
        (there.concentration() - 1.0).abs() < 0.1 && (back.concentration() - 1.0).abs() < 0.1,
        "筆の濃さが変わった: {ctx}"
    );
}

/// brush_size_hold = 1 では塗れる長さが半径に比例し、0 では太さによらない
#[test]
fn thick_brush_lasts_longer() {
    let left = |radius: f32, size_hold: f32| {
        let mut c = canvas();
        c.params.brush_radius = radius;
        c.params.brush_size_hold = size_hold;
        c.play(recording(vec![hstroke(
            WetTool::Paint,
            BLUE,
            60.0,
            460.0,
            256.0,
            0,
        )]));
        let water = c.brush_load().unwrap().water;
        println!("半径 {radius} / brush_size_hold {size_hold}: 筆の残り {water:.3}");
        water
    };
    let (thin, thick) = (left(8.0, 1.0), left(32.0, 1.0));
    let (thin_flat, thick_flat) = (left(8.0, 0.0), left(32.0, 0.0));
    let ctx = format!(
        "半径 8 / 32 の残り: 比例 {thin:.3} / {thick:.3}、一定 {thin_flat:.3} / {thick_flat:.3}"
    );
    assert!(
        1.0 - thick < 0.5 * (1.0 - thin),
        "太い筆の減りが細い筆の半分より多い: {ctx}"
    );
    assert!(
        (thin_flat - thick_flat).abs() < 0.1,
        "brush_size_hold = 0 で太さによって減りが変わった: {ctx}"
    );
}

#[test]
fn washed_brush_lifts_wet_paint() {
    let mut c = canvas();
    let mut dry = hstroke(WetTool::Paint, YELLOW, 60.0, 450.0, 400.0, 0);
    dry.load = Some(BrushLoad::empty());
    c.play(recording(vec![dry]));
    let after_dry = c.brush_load().unwrap();
    let pool = [230.0, 250.0, 270.0]
        .iter()
        .enumerate()
        .map(|(k, &y)| hstroke(WetTool::Paint, YELLOW, 60.0, 450.0, y, k as u32 * 80))
        .collect();
    c.play(recording(pool));
    c.idle(10);
    let before = c.snapshot().unwrap().mean_rgb(150, 245, 350, 255);
    let mut washed = hstroke(WetTool::Paint, YELLOW, 80.0, 430.0, 250.0, 0);
    washed.load = Some(BrushLoad::empty());
    c.play(recording(vec![washed]));
    let brush = c.brush_load().unwrap();
    c.idle(60);
    let img = c.snapshot().unwrap();
    let png = save(&img, "washed_brush_lift");
    let lifted = img.mean_rgb(150, 245, 350, 255);
    let blank = img.mean_rgb(100, 395, 400, 405);
    let ctx = format!(
        "{}\n乾いた紙の後の筆 {after_dry:?}\n吸った後の筆 {brush:?}\n溜まり {before:?} → 吸った跡 {lifted:?} / 乾いた紙をなでた所 {blank:?}",
        png.display()
    );

    assert_eq!(
        after_dry,
        BrushLoad::empty(),
        "乾いた紙で空の筆が変わった\n{ctx}"
    );
    assert!(
        hsv(blank).1 < 0.03 && lightness(blank) > lightness(paper(&c)) - 0.02,
        "空の筆が乾いた紙に何か置いた\n{ctx}"
    );
    assert!(
        brush.tip().water > 0.1 && brush.tip().pigment[YELLOW as usize] > 0.05,
        "空の筆が濡れた黄を吸っていない\n{ctx}"
    );
    assert!(
        hsv(lifted).1 < hsv(before).1 - 0.01,
        "吸った跡が淡くなっていない\n{ctx}"
    );
}

fn assert_painted(img: &Image, png: &std::path::Path) {
    let paper = img.mean_rgb(0, 0, 20, 20);
    let painted = (0..img.height)
        .flat_map(|y| (0..img.width).map(move |x| (x, y)))
        .filter(|&(x, y)| dist(img.rgb(x, y), paper) > 0.05)
        .count();
    let total = (img.width * img.height) as usize;
    assert!(
        painted > total / 200 && painted < total,
        "描かれた画素が {painted}/{total}\n{}",
        png.display()
    );
}

/// 光る場所は流れのわずかな違いで移るので、決まった座標ではなく、塗りの内側のすべての画素で、
/// 中心(3×3 の平均)と周りの輪(半径 6..10)の中央値の明度の差の最大を見る
#[test]
fn dark_pool_notches_do_not_glow() {
    let stored = store::strokes::load("dark-pool-notches").unwrap();
    let mut c = canvas();
    c.set_palette(stored.palette.clone());
    let played = c.play(stored.recording.clone());
    // 記録した人が閉じるまでの時間(キャプチャの session.json の frames = 11537)まで進める
    c.idle(11537u32.saturating_sub(played));
    let img = c.snapshot().unwrap();
    let png = save(&img, "dark_pool_notches");
    assert_painted(&img, &png);

    let n = img.width as i32;
    let paper = lightness(img.mean_rgb(0, 0, 20, 20));
    let lum: Vec<f32> = (0..n * n)
        .map(|i| lightness(img.rgb((i % n) as u32, (i / n) as u32)))
        .collect();
    let l = |x: i32, y: i32| lum[(y * n + x) as usize];
    let is_paper = |x: i32, y: i32| l(x, y) > paper - 0.02;
    let ring: Vec<(i32, i32)> = (-10..=10)
        .flat_map(|dy| (-10..=10).map(move |dx| (dx, dy)))
        .filter(|(dx, dy)| (36..=100).contains(&(dx * dx + dy * dy)))
        .collect();
    let mut worst = (0.0f32, 0, 0);
    for y in 12..n - 12 {
        for x in 12..n - 12 {
            if (-5..=5).any(|dy| (-5..=5).any(|dx| is_paper(x + dx, y + dy))) {
                continue;
            }
            let center = (-1..=1)
                .flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)))
                .map(|(dx, dy)| l(x + dx, y + dy))
                .sum::<f32>()
                / 9.0;
            let mut around: Vec<f32> = ring
                .iter()
                .map(|(dx, dy)| l(x + dx, y + dy))
                .filter(|v| *v < paper - 0.02)
                .collect();
            around.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let g = center - around[around.len() / 2];
            if g > worst.0 {
                worst = (g, x, y);
            }
        }
    }
    let (g, x, y) = worst;
    assert!(
        g < 0.04,
        "塗りの内側に光る点がある: ({x}, {y}) で周りより {g:.3} 明るい\n{}",
        png.display()
    );
}

/// ペン入力の記録なので、1フレームに来る splat の数がむらになる
#[test]
fn washed_brush_trail_has_no_beads() {
    let stored = store::strokes::load("washed-brush-over-dense").unwrap();
    let last = stored.recording.strokes.last().unwrap();
    let path: Vec<[f32; 2]> = last.points.iter().map(|p| p.pos).collect();
    let mut c = canvas();
    c.set_palette(stored.palette.clone());
    c.play(stored.recording.clone());
    let img = c.snapshot().unwrap();
    let png = save(&img, "washed_brush_trail");
    assert_painted(&img, &png);

    // 軌跡は曲がっているので、始点と終点を結ぶ直線で取ると筋の縁の段差を揺れとして数えてしまう
    let along = |t: f32| {
        let mut rest = t;
        let mut pos = *path.last().unwrap();
        for seg in path.windows(2) {
            let d = [seg[1][0] - seg[0][0], seg[1][1] - seg[0][1]];
            let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if rest <= len {
                let k = if len > 0.0 { rest / len } else { 0.0 };
                pos = [seg[0][0] + d[0] * k, seg[0][1] + d[1] * k];
                break;
            }
            rest -= len;
        }
        lightness(img.rgb(pos[0] as u32, pos[1] as u32))
    };
    // 溜まりの縁の段差を含めないよう、溜まりを出た先(始点から 120〜200px)だけを見る
    const WINDOW: i32 = 15;
    let ripple: Vec<f32> = (120..200)
        .map(|t| {
            let avg = (-WINDOW / 2..=WINDOW / 2)
                .map(|d| along((t + d) as f32))
                .sum::<f32>()
                / WINDOW as f32;
            along(t as f32) - avg
        })
        .collect();
    let rms = (ripple.iter().map(|d| d * d).sum::<f32>() / ripple.len() as f32).sqrt();
    assert!(
        rms < 0.0025,
        "なぞった筋が段々になっている(移動平均からの揺れ RMS {rms:.4})\n{}",
        png.display()
    );
}

#[test]
fn light_pressure_paints_thin_lines() {
    const YS: [f32; 3] = [120.0, 250.0, 380.0];
    const PRESSURES: [f32; 3] = [1.0, 0.3, 0.1];
    let mut c = canvas();
    let strokes = YS
        .iter()
        .zip(PRESSURES)
        .enumerate()
        .map(|(k, (&y, p))| {
            let mut s = hstroke(WetTool::Paint, SIENNA, 100.0, 412.0, y, k as u32 * 80);
            for pt in &mut s.points {
                pt.pressure = p;
            }
            s
        })
        .collect();
    c.play(recording(strokes));
    c.idle(120);
    let img = c.snapshot().unwrap();
    let png = save(&img, "light_pressure_thin");
    let paper = img.mean_rgb(0, 0, 32, 32);

    let profile = |y: f32| -> (u32, f32) {
        let ink = |row: u32| lightness(paper) - lightness(img.mean_rgb(200, row, 312, row + 1));
        let rows = (y as u32 - 40)..(y as u32 + 40);
        let width = rows.filter(|&r| ink(r) > 0.02).count() as u32;
        let center = (y as u32 - 1..=y as u32 + 1).map(ink).fold(0.0, f32::max);
        (width, center)
    };
    let p: Vec<(u32, f32)> = YS.iter().map(|&y| profile(y)).collect();
    let ctx = format!(
        "(幅, 中心の濃さ) 筆圧1.0={:?} 0.3={:?} 0.1={:?}\n{}",
        p[0],
        p[1],
        p[2],
        png.display()
    );
    assert!(
        p[0].0 > p[1].0 && p[1].0 > p[2].0,
        "筆圧で幅が変わらない: {ctx}"
    );
    assert!(p[2].0 * 4 <= p[0].0, "弱い筆圧の線が十分細くない: {ctx}");
    assert!(p[2].1 > p[0].1 * 0.7, "弱い筆圧の線が薄すぎる: {ctx}");
}

/// 最後のポインタ点は「遠くへ飛び、筆圧はほぼ 0」で届く。終点の細い筆圧の間隔で区間全体を埋めると、
/// 太い所に splat が詰まって筆の中身を使い切り、払いの先が薄く抜ける
#[test]
fn fast_flick_tail_keeps_density() {
    const Y: f32 = 256.0;
    let mut c = canvas();
    let mut s = hstroke(WetTool::Paint, SIENNA, 80.0, 320.0, Y, 0);
    for pt in &mut s.points {
        pt.pressure = 0.8;
    }
    let last = s.points.last().unwrap().clone();
    s.points.push(::replay::TimedPoint {
        frame: last.frame + 1,
        pos: [440.0, Y],
        pressure: 0.02,
    });
    c.play(recording(vec![s]));
    c.idle(120);
    let img = c.snapshot().unwrap();
    let png = save(&img, "fast_flick_tail");
    let paper = img.mean_rgb(0, 0, 32, 32);

    let ink = |x: u32, row: u32| lightness(paper) - lightness(img.mean_rgb(x, row, x + 4, row + 1));
    let center = |x: u32| {
        (Y as u32 - 1..=Y as u32 + 1)
            .map(|r| ink(x, r))
            .fold(0.0, f32::max)
    };
    let width = |x: u32| {
        ((Y as u32 - 60)..(Y as u32 + 60))
            .filter(|&r| ink(x, r) > 0.02)
            .count()
    };
    let body = (140..280).step_by(10).map(center).fold(0.0, f32::max);
    let tail: Vec<f32> = (330..400).step_by(10).map(center).collect();
    let widths: Vec<usize> = (330..440).step_by(10).map(width).collect();
    let ctx = format!(
        "胴の中心の濃さ {body:.3} 払いの中心の濃さ {tail:.3?} 払いの幅 {widths:?}\n{}",
        png.display()
    );
    assert!(
        tail.iter().all(|&t| t > body * 0.6),
        "払いの先が薄く抜ける: {ctx}"
    );
    assert!(
        widths.windows(2).all(|w| w[1] <= w[0]),
        "払いが単調に細っていない: {ctx}"
    );
}

/// 比較の基準は、同じ手順をにじみ拡張なし(wet_expand = 0)で再生したキャンバス
#[test]
fn color_blends_over_dried_paint_but_not_onto_bare_paper() {
    let run = |wet_expand: Option<f32>, name: &str| {
        let mut c = canvas();
        if let Some(w) = wet_expand {
            c.params.wet_expand = w;
        }
        c.play(recording(vec![hstroke(
            WetTool::Paint,
            SIENNA,
            60.0,
            450.0,
            250.0,
            0,
        )]));
        c.idle(120);
        c.fast_dry().unwrap();
        c.play(recording(vec![stroke(
            WetTool::Paint,
            BLUE,
            [200.0, 130.0],
            [200.0, 370.0],
            0,
        )]));
        c.idle(600);
        c.fast_dry().unwrap();
        let img = c.snapshot().unwrap();
        let png = save(&img, name);
        (img, png)
    };
    let (on, png) = run(None, "blend_over_paint_on");
    let (off, _) = run(Some(0.0), "blend_over_paint_off");

    let profile = |img: &Image| -> Vec<f32> {
        (0..17)
            .map(|k| lightness(img.mean_rgb(204 + k * 6, 246, 207 + k * 6, 254)))
            .collect()
    };
    let max_step = |p: &[f32]| {
        p.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max)
    };
    let (p_on, p_off) = (profile(&on), profile(&off));
    let far_on = on.mean_rgb(320, 244, 340, 256);
    let far_off = off.mean_rgb(320, 244, 340, 256);
    let bare_on = on.mean_rgb(218, 164, 226, 176);
    let bare_off = off.mean_rgb(218, 164, 226, 176);
    let paper = on.mean_rgb(0, 0, 32, 32);
    let fmt = |p: &[f32]| {
        p.iter()
            .map(|v| format!("{v:.3}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let ctx = format!(
        "{}\n帯の明度 馴染む  {}\n帯の明度 馴染まない {}\n帯の遠く 馴染む={far_on:?} 馴染まない={far_off:?}\n白い紙 馴染む={bare_on:?} 馴染まない={bare_off:?} 紙={paper:?}",
        png.display(),
        fmt(&p_on),
        fmt(&p_off),
    );
    assert!(
        max_step(&p_off) > 0.04,
        "基準(にじみ拡張なし)で筆跡の縁に段が出ていない(測る位置がずれた)\n{ctx}"
    );
    assert!(
        max_step(&p_on) < 0.025,
        "乾いた色の上で置いた色の縁に段が残った\n{ctx}"
    );
    assert!(
        dist(far_on, far_off) < 0.01,
        "乾いた色の上を水が一気に走った\n{ctx}"
    );
    assert!(
        dist(bare_on, bare_off) < 0.01 && dist(bare_on, paper) < 0.02,
        "白い紙へ水と青が広がった\n{ctx}"
    );
}

#[test]
fn wet_colors_meet_at_uneven_border() {
    let run = |wet_paths: Option<f32>, name: &str| {
        let mut c = canvas();
        c.params.damp_seep = 0.0;
        if let Some(v) = wet_paths {
            c.params.wet_paths = v;
        }
        c.params.brush_radius = 40.0;
        c.play(recording(vec![
            hstroke(WetTool::Paint, BLUE, 80.0, 430.0, 220.0, 0),
            hstroke(WetTool::Paint, YELLOW, 80.0, 430.0, 290.0, 60),
        ]));
        c.idle(900);
        let img = c.snapshot().unwrap();
        save(&img, name);
        let border: Vec<f32> = (120..392)
            .step_by(4)
            .map(|x| {
                let warmth = |y: u32| {
                    let m = img.mean_rgb(x, y, x + 4, y + 2);
                    m[0] - m[2]
                };
                let (cool, warm) = (warmth(200), warmth(308));
                let half = 0.5 * (cool + warm);
                (200..308)
                    .step_by(2)
                    .find(|&y| warmth(y) > half)
                    .expect("青と黄の境目がない") as f32
            })
            .collect();
        border.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / (border.len() - 1) as f32
    };
    let uneven = run(None, "wet_border_uneven");
    let even = run(Some(0.0), "wet_border_even");
    eprintln!("4px ごとの境目のずれの平均: 既定 {uneven:.2}px / ふぞろいなし {even:.2}px");
    assert!(
        uneven > even * 1.5,
        "境目がふぞろいになっていない: 既定 {uneven:.2}px / ふぞろいなし {even:.2}px"
    );
}

#[test]
fn mixed_color_spreads_evenly_into_water() {
    let run = |wet_paths: Option<f32>, name: &str| {
        let mut c = canvas();
        if let Some(v) = wet_paths {
            c.params.wet_paths = v;
        }
        c.params.brush_radius = 60.0;
        let wash = [(200.0, 0), (290.0, 60)].map(|(y, start)| {
            let mut s = hstroke(WetTool::Paint, BLUE, 80.0, 430.0, y, start);
            s.load = Some(BrushLoad::water_only());
            s
        });
        c.play(recording(wash.into()));
        c.params.brush_radius = 24.0;
        let mut green = BrushLoad::standard(BLUE);
        green.take_pigment(YELLOW, 1.0);
        let mut s = hstroke(WetTool::Paint, BLUE, 200.0, 312.0, 245.0, 0);
        s.load = Some(green);
        c.play(recording(vec![s]));
        c.idle(300);
        let img = c.snapshot().unwrap();
        save(&img, name);
        img
    };
    let uneven = run(None, "water_spread_default");
    let even = run(Some(0.0), "water_spread_even");
    let gap = (150..340)
        .step_by(4)
        .flat_map(|y| (120..392).step_by(4).map(move |x| (x, y)))
        .map(|(x, y)| {
            let (a, b) = (
                uneven.mean_rgb(x, y, x + 4, y + 4),
                even.mean_rgb(x, y, x + 4, y + 4),
            );
            (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max)
        })
        .fold(0.0, f32::max);
    eprintln!("ふぞろいなしとの色の差の最大: {gap:.4}");
    assert!(
        gap < 0.004,
        "水だけの所への広がりがふぞろいになっている: 色の差 {gap:.4}"
    );
}

fn yellow_on_blue(water: f32, seep: f32, name: &str) -> Image {
    let mut c = canvas();
    c.params.evap_rate = 0.0;
    c.params.damp_seep = seep;
    c.params.brush_radius = 60.0;
    let wash = [(200.0, 0), (290.0, 60)].map(|(y, start)| {
        let mut s = hstroke(WetTool::Paint, BLUE, 60.0, 450.0, y, start);
        let mut load = BrushLoad::standard(BLUE);
        load.wipe(water);
        s.load = Some(load);
        s
    });
    c.play(recording(wash.into()));
    c.params.brush_radius = 24.0;
    let mut yellow = BrushLoad::standard(YELLOW);
    yellow.wipe(water);
    let mut s = hstroke(WetTool::Paint, YELLOW, 150.0, 360.0, 245.0, 0);
    s.load = Some(yellow);
    c.play(recording(vec![s]));
    c.idle(720);
    let img = c.snapshot().unwrap();
    save(&img, name);
    img
}

fn largest_color_gap(a: &Image, b: &Image) -> f32 {
    (180..308)
        .step_by(4)
        .flat_map(|y| (160..352).step_by(4).map(move |x| (x, y)))
        .map(|(x, y)| {
            dist(
                a.mean_rgb(x, y, x + 4, y + 4),
                b.mean_rgb(x, y, x + 4, y + 4),
            )
        })
        .fold(0.0, f32::max)
}

#[test]
fn damper_paper_seeps_more_unevenly() {
    let seeped = |water: f32, name: &str| {
        let on = yellow_on_blue(water, 1.0, &format!("damp_seep_{name}"));
        let off = yellow_on_blue(water, 0.0, &format!("damp_seep_{name}_off"));
        largest_color_gap(&on, &off)
    };
    let fresh = seeped(1.0, "fresh");
    let damp = seeped(0.3, "damp");
    eprintln!("滲みなしとの色の差の最大: 塗りたて {fresh:.4} / 乾きかけ {damp:.4}");
    assert!(
        fresh < 0.004 && damp > 0.03,
        "乾きかけだけが滲んでいない: 塗りたて {fresh:.4} / 乾きかけ {damp:.4}"
    );
}

#[test]
fn colors_meeting_in_plenty_of_water_mix_as_before() {
    let run = |before: bool, name: &str| {
        let mut c = canvas();
        if before {
            c.params.damp_slow = 0.0;
            c.params.damp_seep = 0.0;
        }
        c.params.brush_radius = 40.0;
        c.play(recording(vec![
            hstroke(WetTool::Paint, BLUE, 80.0, 430.0, 215.0, 0),
            hstroke(WetTool::Paint, YELLOW, 80.0, 430.0, 285.0, 60),
        ]));
        c.idle(300);
        let img = c.snapshot().unwrap();
        save(&img, name);
        img
    };
    let gap = largest_color_gap(
        &run(false, "plenty_of_water_now"),
        &run(true, "plenty_of_water_before"),
    );
    eprintln!("前の混ざり方との色の差の最大: {gap:.4}");
    assert!(
        gap < 0.02,
        "水がたっぷりある所の混ざり方が変わっている: 色の差 {gap:.4}"
    );
}

/// 広がる速さの違う2色を混ぜて置くと、水へ広がるだけで縁の色の割合が変わる
#[test]
fn mixed_color_on_damp_plain_water_does_not_seep() {
    let run = |paper: f32, brush: f32, wait: u32, seep: f32, name: &str| {
        let mut c = canvas();
        c.params.damp_seep = seep;
        c.params.brush_radius = 60.0;
        let wash = [(200.0, 0), (290.0, 60)].map(|(y, start)| {
            let mut s = hstroke(WetTool::Paint, BLUE, 60.0, 450.0, y, start);
            let mut load = BrushLoad::water_only();
            load.wipe(paper);
            s.load = Some(load);
            s
        });
        c.play(recording(wash.into()));
        c.params.brush_radius = 24.0;
        let mut mixed = BrushLoad::standard(BLUE);
        mixed.take_pigment(SIENNA, 1.0);
        mixed.wipe(brush);
        let mut s = hstroke(WetTool::Paint, BLUE, 150.0, 360.0, 245.0, 0);
        s.load = Some(mixed);
        c.play(recording(vec![s]));
        c.idle(wait);
        let img = c.snapshot().unwrap();
        save(&img, name);
        img
    };
    for (paper, brush, wait) in [(0.45, 0.3, 720), (0.6, 0.6, 3600)] {
        let name = format!("damp_water_seep_{paper}_{brush}_{wait}");
        let gap = largest_color_gap(
            &run(paper, brush, wait, 1.0, &name),
            &run(paper, brush, wait, 0.0, &format!("{name}_off")),
        );
        eprintln!("水だけの所での滲みなしとの色の差の最大: 紙 {paper} / 筆 {brush} / {wait} 刻み後 {gap:.4}");
        assert!(
            gap < 0.004,
            "水だけの所で縁が滲んでいる: 紙 {paper} / 筆 {brush} / {wait} 刻み後の色の差 {gap:.4}"
        );
    }
}

/// 往復は x = 200 / 230 / 260。半径 16 なので縁が 2px 重なる
#[test]
fn wiped_brush_zigzag_has_no_white_seams() {
    let mut c = canvas();
    let mut load = BrushLoad::standard(BLUE);
    load.wipe(0.1);
    let path = [
        [200.0, 150.0],
        [200.0, 350.0],
        [230.0, 350.0],
        [230.0, 150.0],
        [260.0, 150.0],
        [260.0, 350.0],
        [260.0, 300.0],
        [180.0, 300.0],
    ];
    let mut zigzag = stroke(WetTool::Paint, BLUE, path[0], path[1], 0);
    for seg in path.windows(2).skip(1) {
        let start = zigzag.points.last().unwrap().frame;
        let next = stroke(WetTool::Paint, BLUE, seg[0], seg[1], start);
        zigzag.points.extend(next.points.into_iter().skip(1));
    }
    zigzag.load = Some(load);
    c.play(recording(vec![zigzag]));
    c.idle(240);
    let img = c.snapshot().unwrap();
    let png = save(&img, "wiped_brush_zigzag");

    let band = |x: u32| lightness(img.mean_rgb(x - 1, 180, x + 2, 220));
    let centers = [band(200), band(230), band(260)];
    let seams = [band(215), band(245)];
    let lightest_center = centers.iter().copied().fold(0.0f32, f32::max);
    let single = lightness(img.mean_rgb(227, 180, 234, 220));
    let crossed = lightness(img.mean_rgb(227, 296, 234, 304));
    let ctx = format!(
        "{}\n往復の中心 {centers:?} / 境目 {seams:?} / 1回だけ {single:.3} / 横切った所 {crossed:.3}",
        png.display()
    );
    for seam in seams {
        assert!(
            seam < lightest_center + 0.01,
            "往復の境目が白い筋になっている\n{ctx}"
        );
    }
    assert!(
        crossed < single - 0.005,
        "重ねた所が濃くなっていない\n{ctx}"
    );
}

/// 少ない水が1歩ごとの濡れ縁へ寄ると粒の列になるので、芯の明度の 15px 移動平均からの揺れを見る
#[test]
fn wiped_brush_paints_without_spreading() {
    let run = |keep: f32| {
        let mut c = canvas();
        let mut load = BrushLoad::standard(BLUE);
        load.wipe(keep);
        let mut s = hstroke(WetTool::Paint, BLUE, 100.0, 400.0, 250.0, 0);
        s.load = Some(load);
        c.play(recording(vec![s]));
        c.idle(240);
        c.snapshot().unwrap()
    };
    let full = run(1.0);
    let wiped = run(0.3);
    let png = save(&full, "wiped_brush_full");
    let wiped_png = save(&wiped, "wiped_brush_wiped");
    let band = |img: &Image, dy: u32| lightness(img.mean_rgb(200, 250 + dy, 300, 251 + dy));
    let ripple = |img: &Image| {
        let l: Vec<f32> = (150..350).map(|x| lightness(img.rgb(x, 250))).collect();
        let r: Vec<f32> = (7..l.len() - 7)
            .map(|i| l[i] - l[i - 7..=i + 7].iter().sum::<f32>() / 15.0)
            .collect();
        (r.iter().map(|d| d * d).sum::<f32>() / r.len() as f32).sqrt()
    };
    let (core, wiped_core) = (band(&full, 0), band(&wiped, 0));
    let (edge, wiped_edge) = (band(&full, 12), band(&wiped, 12));
    let wiped_ripple = ripple(&wiped);
    let ctx = format!(
        "{} / {}\n芯 満タン {core:.3} 拭った {wiped_core:.3} / 縁(12px) 満タン {edge:.3} 拭った {wiped_edge:.3} / \
         拭った線の揺れ RMS {wiped_ripple:.4}",
        png.display(),
        wiped_png.display()
    );

    assert!(
        (wiped_core - core).abs() < 0.03,
        "拭った筆の線の芯の濃さが満タンの筆と大きく違う\n{ctx}"
    );
    assert!(
        wiped_edge > edge + 0.02,
        "拭った筆の線が満タンの筆と同じだけ広がった\n{ctx}"
    );
    assert!(
        wiped_ripple < 0.0025,
        "拭った筆の線が粒の列になっている\n{ctx}"
    );
}

/// 紙のほうが穂先より濡れているので水は筆へ吸われるが、顔料は接触で紙へ移る
#[test]
fn dense_dry_brush_bleeds_into_wet_wash() {
    let mut c = canvas();
    c.params.brush_radius = 24.0;
    let mut wash = Vec::new();
    for (k, y) in [220.0, 250.0, 280.0].into_iter().enumerate() {
        let mut s = hstroke(WetTool::Paint, BLUE, 100.0, 412.0, y, k as u32 * 70);
        s.load = Some(BrushLoad::water_only());
        wash.push(s);
    }
    c.play(recording(wash));
    let mut load = BrushLoad::standard(BLUE);
    load.take_pigment(BLUE, 1.0);
    load.water = 0.27;
    let mut s = stroke(WetTool::Paint, BLUE, [256.0, 100.0], [256.0, 420.0], 0);
    s.load = Some(load);
    c.play(recording(vec![s]));
    c.idle(240);
    let img = c.snapshot().unwrap();
    let png = save(&img, "dense_dry_brush_into_wash");
    let paper = lightness(img.mean_rgb(0, 0, 20, 20));
    let ink = |y: u32| paper - lightness(img.mean_rgb(250, y, 262, y + 12));
    let (dry, wet) = (ink(140), ink(244));
    let hue = hsv(img.mean_rgb(250, 244, 262, 256)).0;
    println!("乾いた紙の線 {dry:.3} / 濡れた帯の中 {wet:.3}(色相 {hue:.0})");
    assert!(
        dry > 0.05,
        "乾いた紙に線が描けていない: {dry}
{}",
        png.display()
    );
    assert!(
        wet > dry * 0.4 && (170.0..260.0).contains(&hue),
        "濡れた帯の中に青がにじみ込んでいない: 帯 {wet:.3} / 乾いた紙 {dry:.3}(色相 {hue:.0})
{}",
        png.display()
    );
}

/// 1フレームに splat が6個ほど入り、穂先の残りの予測が1 splat で 3 割ずつ減るいちばん厳しい筆にする。
/// 受け渡しを塊に分けないと、フレームの後ろの splat だけ水が細ってフレームごとに丸が並ぶ
#[test]
fn fast_thick_stroke_has_no_beads() {
    let spec = canvas::CANVAS_PRESETS
        .iter()
        .find(|p| p.name == "A4 縦")
        .unwrap()
        .spec;
    let mut c = canvas_with(spec);
    c.params.brush_radius = 62.0;
    c.params.brush_size_hold = 0.0;
    let (x, y0, y1) = (200.0, 2000.0, 400.0);
    let n = ((y0 - y1) / 100.0) as u32;
    c.play(recording(vec![RecordedStroke {
        channel: BLUE,
        tool: WetTool::Paint.gpu_id(),
        load: Some(BrushLoad::standard(BLUE)),
        points: (0..=n)
            .map(|i| ::replay::TimedPoint {
                frame: i,
                pos: [x, y0 + (y1 - y0) * i as f32 / n as f32],
                pressure: 1.0,
            })
            .collect(),
    }]));
    c.idle(90);
    let img = c.snapshot().unwrap();
    let png = save(&img, "fast-thick-stroke");
    let profile: Vec<f32> = (0..=300)
        .map(|i| {
            let y = 1900 - i * 4;
            lightness(img.mean_rgb(196, y, 204, y + 4))
        })
        .collect();
    let k = 12;
    let ripple = (k..profile.len() - k)
        .map(|i| (profile[i] - (profile[i - k] + profile[i + k]) / 2.0).abs())
        .fold(0.0f32, f32::max);
    println!("明るさのうねり {ripple:.4}");
    assert!(
        profile[0] < 0.9,
        "線が描けていない: {}
{}",
        profile[0],
        png.display()
    );
    assert!(
        ripple < 0.01,
        "フレームごとに濃淡が出て数珠になっている(うねり {ripple:.4})
{}",
        png.display()
    );
}

#[test]
fn wet_state_roundtrip_keeps_wet_paint() {
    let mut a = canvas_with(gpu::MIX_CANVAS);
    a.play(recording(vec![hstroke(
        WetTool::Paint,
        YELLOW,
        60.0,
        200.0,
        128.0,
        0,
    )]));
    let wet = a.export_wet().unwrap();
    assert!(
        wet[0].iter().any(|&w| w > 0.0),
        "塗った直後なのに水が読み戻せない"
    );
    let mut b = canvas_with(gpu::MIX_CANVAS);
    b.import_wet(&wet).unwrap();
    let diff = |a: &HeadlessCanvas, b: &HeadlessCanvas| {
        let (ia, ib) = (a.snapshot().unwrap(), b.snapshot().unwrap());
        ia.rgba
            .iter()
            .zip(&ib.rgba)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap()
    };
    // 表示は毎フレーム書く SimParams の uniform を読むので、両方を1フレーム進めてから比べる
    a.idle(1);
    b.idle(1);
    let d = diff(&a, &b);
    assert!(d <= 1, "戻した皿の見た目が違う(最大差 {d})");
    a.idle(60);
    b.idle(60);
    save(&b.snapshot().unwrap(), "wet-roundtrip");
    let d = diff(&a, &b);
    assert!(d <= 2, "戻した皿が元の皿と同じように乾かない(最大差 {d})");
    let back = b.export_wet().unwrap();
    assert!(back[0].iter().any(|&w| w > 0.0), "戻した皿の水がすぐ消えた");
}

/// マスクの外に置かれた色水は、筆の色のまま筆跡の縁に点で居座る。
/// 斜めの筆跡は円の外周がテクセルをいろいろな距離でかすめるので、縁の取りこぼしが出やすい
#[test]
fn paint_leaves_no_water_on_dry_cells() {
    let mut c = canvas();
    c.play(recording(vec![
        stroke(WetTool::Paint, YELLOW, [40.0, 50.0], [210.0, 190.0], 0),
        stroke(WetTool::Paint, BLUE, [50.0, 200.0], [200.0, 60.0], 40),
    ]));
    c.idle(30);
    let [water, susp, dep] = c.export_wet().unwrap();
    let stray = (0..water.len() / 4)
        .filter(|&i| {
            let held = water[i * 4]
                + (0..4)
                    .map(|k| susp[i * 4 + k] + dep[i * 4 + k])
                    .sum::<f32>();
            water[i * 4 + 3] <= 0.5 && held > 0.0
        })
        .count();
    save(&c.snapshot().unwrap(), "paint-no-dry-water");
    assert_eq!(stray, 0, "乾いたセルに水か顔料が残っている({stray} セル)");
}

const A6: CanvasSpec = CanvasSpec {
    width: 768,
    height: 1088,
    render_width: 1152,
    render_height: 1632,
};

const PORTRAIT_X15: CanvasSpec = CanvasSpec {
    width: 256,
    height: 384,
    render_width: 384,
    render_height: 576,
};

fn line_params(base: &SimParams, target: LineLayer) -> SimParams {
    SimParams {
        line_mode: match target {
            LineLayer::Pencil => 0,
            LineLayer::Pen => 1,
            LineLayer::Highlight => 2,
        },
        ..*base
    }
}

/// アプリと同じ間隔 = 実効半径 × 0.25
fn line_splats(params: &SimParams, path: &[[f32; 2]], pressure: f32) -> Vec<Splat> {
    let step = params.splat_spacing(params.line_base_radius(), pressure);
    let mut out = Vec::new();
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        let dir = [d[0] / len, d[1] / len];
        let n = (len / step).ceil() as u32;
        for i in 0..n {
            let t = i as f32 / n as f32;
            out.push(Splat::new(
                [a[0] + d[0] * t, a[1] + d[1] * t],
                dir,
                pressure,
            ));
        }
    }
    out.push(Splat::new(*path.last().unwrap(), [0.0; 2], pressure));
    out
}

fn max_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

/// 矩形はシミュのテクセル単位で、レンダ画素の境界に乗る値を渡す。インク量はテクセル1つの面積を 1 と数える
fn ink_in(line: &[f32], spec: CanvasSpec, [x0, y0, x1, y1]: [u32; 4]) -> f32 {
    let scale = spec.render_scale();
    let px = |v: u32| (v as f32 * scale).round() as usize;
    let w = spec.render_width as usize;
    let mut sum = 0.0;
    for y in px(y0)..px(y1) {
        for x in px(x0)..px(x1) {
            sum += line[y * w + x];
        }
    }
    sum / (scale * scale)
}

fn line_strokes(base: &SimParams) -> Vec<(LineLayer, SimParams, Vec<Splat>)> {
    let pencil = line_params(base, LineLayer::Pencil);
    let pen = line_params(base, LineLayer::Pen);
    let highlight = line_params(base, LineLayer::Highlight);
    let eraser = SimParams {
        line_eraser: 1,
        ..pen
    };
    vec![
        (
            LineLayer::Pencil,
            pencil,
            line_splats(&pencil, &[[20.0, 40.0], [230.0, 90.0], [-10.0, 150.0]], 0.8),
        ),
        (
            LineLayer::Pen,
            pen,
            line_splats(&pen, &[[30.0, 200.0], [240.0, 210.0], [250.0, 400.0]], 1.0),
        ),
        (
            LineLayer::Pen,
            pen,
            line_splats(&pen, &[[128.0, 160.0], [131.0, 300.0]], 0.4),
        ),
        (
            LineLayer::Pen,
            eraser,
            line_splats(&eraser, &[[100.0, 190.0], [150.0, 230.0]], 1.0),
        ),
        (
            LineLayer::Highlight,
            highlight,
            line_splats(&highlight, &[[60.0, 300.0], [200.0, 330.0]], 0.7),
        ),
    ]
}

#[test]
fn thin_lines_stay_even_when_zoomed_out() {
    const SCREEN: u32 = 512;
    for (side, radius) in [
        (512, 1.0),
        (1216, 1.0),
        (1216, 2.0),
        (1216, 4.0),
        (1984, 1.0),
    ] {
        let texels_per_pixel = side as f32 / SCREEN as f32;
        let mut c = canvas_with(CanvasSpec::square(side));
        let mut pen = line_params(&c.params, LineLayer::Pen);
        *pen.line_radius_mut(pen.line_mode, false) = radius;
        let middle = side as f32 / 2.0;
        let lines: Vec<f32> = (-6..=6)
            .map(|i| middle + (31.0 * texels_per_pixel).round() * i as f32 + 0.37 * i as f32)
            .collect();
        for &x in &lines {
            let ends = [[x, middle - 80.0], [x, middle + 80.0]];
            c.line_stroke(LineLayer::Pen, &pen, &line_splats(&pen, &ends, 1.0));
        }
        let mut view = canvas::View::new(&c.spec());
        view.zoom_at(geom::vec2(0.5, 0.5), 0.2);
        let image = c.display_image(&(&view).into(), SCREEN, SCREEN).unwrap();
        save(&image, &format!("zoomed_out_lines_{side}_{radius}"));
        let light = |x: u32| {
            let at = ((SCREEN / 2 * SCREEN + x) * 4) as usize;
            lightness([0, 1, 2].map(|i| image.rgba[at + i] as f32 / 255.0))
        };
        let paper = light(SCREEN / 2 + 3);
        let darkness: Vec<f32> = lines
            .iter()
            .map(|&x| {
                let uv = view.texel_to_screen(geom::vec2(x, middle));
                let px = (uv.x * SCREEN as f32) as u32;
                (px - 2..=px + 2).map(|x| paper - light(x)).sum()
            })
            .collect();
        let (min, max) = darkness
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), &d| (lo.min(d), hi.max(d)));
        assert!(
            min > 0.01 && max < min * 1.5,
            "{side} 角・太さ {radius} の線が縮小で欠ける: {darkness:?}"
        );
    }
}

#[test]
fn line_transform_moves_and_scales_selection() {
    for spec in [PORTRAIT, PORTRAIT_X15] {
        let mut c = canvas_with(spec);
        let pencil = line_params(&c.params, LineLayer::Pencil);
        let target = LineLayer::Pencil;
        c.line_stroke(
            target,
            &pencil,
            &line_splats(&pencil, &[[60.0, 100.0], [180.0, 100.0]], 1.0),
        );
        c.line_stroke(
            target,
            &pencil,
            &line_splats(&pencil, &[[60.0, 300.0], [180.0, 300.0]], 1.0),
        );
        let before = c.read_line(target).unwrap();
        let all = |line: &[f32]| ink_in(line, spec, [0, 0, spec.width, spec.height]);
        let src = [40.0, 80.0, 200.0, 120.0];
        let src_ink = ink_in(&before, spec, [40, 80, 200, 120]);
        assert!(src_ink > 100.0, "{spec:?} 選ぶ線が描けていない: {src_ink}");

        let same = LineTransform {
            src,
            dst: src,
            angle: 0.0,
        };
        c.transform_line(target, &same).unwrap();
        assert_eq!(
            max_diff(&before, &c.read_line(target).unwrap()),
            0.0,
            "{spec:?}"
        );

        let moved = LineTransform {
            src,
            dst: [40.0, 180.0, 200.0, 220.0],
            angle: 0.0,
        };
        c.transform_line(target, &moved).unwrap();
        let after = c.read_line(target).unwrap();
        assert_eq!(
            ink_in(&after, spec, [40, 80, 200, 120]),
            0.0,
            "{spec:?} 元の所に線が残っている"
        );
        let dst_ink = ink_in(&after, spec, [40, 180, 200, 220]);
        assert!(
            (dst_ink - src_ink).abs() < src_ink * 1e-4,
            "{spec:?} 移動でインクの量が変わった: {src_ink} → {dst_ink}"
        );
        assert!(
            (all(&after) - all(&before)).abs() < all(&before) * 1e-4,
            "{spec:?} 範囲の外の線が変わった"
        );

        // 長さも太さも半分なので、インクはおよそ 1/4
        let shrunk = LineTransform {
            src: [40.0, 180.0, 200.0, 220.0],
            dst: [40.0, 180.0, 120.0, 200.0],
            angle: 0.0,
        };
        c.transform_line(target, &shrunk).unwrap();
        let after = c.read_line(target).unwrap();
        let small = ink_in(&after, spec, [40, 180, 120, 200]);
        assert!(
            (small / src_ink - 0.25).abs() < 0.05,
            "{spec:?} 半分に縮めたインクの量: {src_ink} → {small}"
        );
        assert_eq!(
            ink_in(&after, spec, [120, 180, 200, 220]),
            0.0,
            "{spec:?} 縮めた範囲の外に線が残っている"
        );

        let onto = LineTransform {
            src: [40.0, 180.0, 120.0, 200.0],
            dst: [40.0, 290.0, 120.0, 310.0],
            angle: 0.0,
        };
        let kept_before = ink_in(&after, spec, [40, 280, 200, 320]);
        c.transform_line(target, &onto).unwrap();
        let after = c.read_line(target).unwrap();
        let kept = ink_in(&after, spec, [40, 280, 200, 320]);
        assert!(
            kept >= kept_before,
            "{spec:?} 重ねた先の線が減った: {kept_before} → {kept}"
        );
    }
}

#[test]
fn line_transform_rotates_selection() {
    for spec in [PORTRAIT, PORTRAIT_X15] {
        let mut c = canvas_with(spec);
        let pencil = line_params(&c.params, LineLayer::Pencil);
        let target = LineLayer::Pencil;
        c.line_stroke(
            target,
            &pencil,
            &line_splats(&pencil, &[[60.0, 100.0], [180.0, 100.0]], 1.0),
        );
        c.line_stroke(
            target,
            &pencil,
            &line_splats(&pencil, &[[60.0, 300.0], [180.0, 300.0]], 1.0),
        );
        let before = c.read_line(target).unwrap();
        let src = [40.0, 60.0, 200.0, 140.0];
        let src_ink = ink_in(&before, spec, [40, 60, 200, 140]);
        let outside = ink_in(&before, spec, [40, 280, 200, 320]);
        let turned = LineTransform {
            src,
            dst: src,
            angle: std::f32::consts::FRAC_PI_2,
        };
        c.transform_line(target, &turned).unwrap();
        let after = c.read_line(target).unwrap();
        let vertical = ink_in(&after, spec, [105, 30, 135, 170]);
        assert!(
            (vertical / src_ink - 1.0).abs() < 0.02,
            "{spec:?} 回した線のインクの量: {src_ink} → {vertical}"
        );
        assert_eq!(
            ink_in(&after, spec, [40, 60, 100, 140]) + ink_in(&after, spec, [140, 60, 200, 140]),
            0.0,
            "{spec:?} 横の線が残っている"
        );
        assert_eq!(
            ink_in(&after, spec, [40, 280, 200, 320]),
            outside,
            "{spec:?} 範囲の外の線が変わった"
        );
    }
}

#[test]
fn line_transform_rotates_clockwise_without_mirroring() {
    for spec in [PORTRAIT, PORTRAIT_X15] {
        let mut c = canvas_with(spec);
        let pencil = line_params(&c.params, LineLayer::Pencil);
        let target = LineLayer::Pencil;
        c.line_stroke(
            target,
            &pencil,
            &line_splats(&pencil, &[[60.0, 80.0], [80.0, 80.0]], 1.0),
        );
        let upper_left = ink_in(&c.read_line(target).unwrap(), spec, [50, 70, 90, 90]);
        assert!(upper_left > 10.0, "{spec:?} 線が描けていない: {upper_left}");
        let src = [40.0, 60.0, 200.0, 140.0];
        let quarter_turn = LineTransform {
            src,
            dst: src,
            angle: std::f32::consts::FRAC_PI_2,
        };
        c.transform_line(target, &quarter_turn).unwrap();
        let upper_right = ink_in(&c.read_line(target).unwrap(), spec, [130, 30, 150, 70]);
        assert!(
            (upper_right / upper_left - 1.0).abs() < 0.02,
            "{spec:?} 左上の線が右上へ回っていない: {upper_left} → {upper_right}"
        );
    }
}

#[test]
fn line_transform_preview_and_redraw_match() {
    let spec = PORTRAIT_X15;
    let mut c = canvas_with(spec);
    let pen = line_params(&c.params, LineLayer::Pen);
    let target = LineLayer::Pen;
    let first = line_splats(&pen, &[[60.0, 100.0], [180.0, 140.0]], 1.0);
    let second = line_splats(&pen, &[[100.0, 60.0], [110.0, 400.0]], 0.7);
    let last = LineTransform {
        src: [40.0, 80.0, 200.0, 160.0],
        dst: [90.0, 200.0, 330.0, 320.0],
        angle: 0.4,
    };
    let steps = [
        LineTransform {
            dst: [50.0, 90.0, 210.0, 170.0],
            ..last
        },
        LineTransform {
            dst: [60.0, 150.0, 140.0, 190.0],
            ..last
        },
        last,
    ];

    c.line_stroke(target, &pen, &first);
    let original = c.read_line(target).unwrap();
    c.preview_line_transform(target, &steps).unwrap();
    let previewed = c.read_line(target).unwrap();
    assert!(
        max_diff(&original, &previewed) > 0.5,
        "プレビューで絵が変わっていない"
    );
    c.cancel_line_transform(target);
    assert_eq!(
        max_diff(&original, &c.read_line(target).unwrap()),
        0.0,
        "取り消しで戻らない"
    );

    c.transform_line(target, &last).unwrap();
    assert_eq!(
        max_diff(&previewed, &c.read_line(target).unwrap()),
        0.0,
        "プレビューと1回の変形が違う"
    );
    c.line_stroke(target, &pen, &second);
    let live = c.read_line(target).unwrap();

    c.redraw_lines(target, &[(pen, first)]).unwrap();
    c.transform_line(target, &last).unwrap();
    c.line_stroke(target, &pen, &second);
    assert_eq!(
        max_diff(&live, &c.read_line(target).unwrap()),
        0.0,
        "引き直しで絵が変わった"
    );
}

/// [鉛筆, ペン, ハイライト]
fn read_lines(c: &HeadlessCanvas) -> [Vec<f32>; 3] {
    [LineLayer::Pencil, LineLayer::Pen, LineLayer::Highlight].map(|t| c.read_line(t).unwrap())
}

#[test]
fn line_bbox_dispatch_matches_full_dispatch() {
    for spec in [PORTRAIT, PORTRAIT_X15] {
        let mut c = canvas_with(spec);
        let strokes = line_strokes(&c.params);
        let mut live = Vec::new();
        for full in [false, true] {
            c.set_line_full_dispatch(full);
            for target in [LineLayer::Pencil, LineLayer::Pen, LineLayer::Highlight] {
                c.redraw_lines(target, &[]).unwrap();
            }
            for (target, params, splats) in &strokes {
                c.line_stroke(*target, params, splats);
            }
            live.push(read_lines(&c));
        }
        let mut redraw = Vec::new();
        for full in [false, true] {
            c.set_line_full_dispatch(full);
            for target in [LineLayer::Pencil, LineLayer::Pen, LineLayer::Highlight] {
                let mine: Vec<(SimParams, Vec<Splat>)> = strokes
                    .iter()
                    .filter(|(t, ..)| *t == target)
                    .map(|(_, p, s)| (*p, s.clone()))
                    .collect();
                c.redraw_lines(target, &mine).unwrap();
            }
            redraw.push(read_lines(&c));
        }
        for i in 0..3 {
            let ink: f32 = live[0][i].iter().sum();
            assert!(ink > 100.0, "{spec:?} 線画 {i} が描けていない: {ink}");
            assert_eq!(
                max_diff(&live[0][i], &live[1][i]),
                0.0,
                "{spec:?} 線画 {i}: ライブ描画で範囲を絞ると全面と違う"
            );
            assert_eq!(
                max_diff(&redraw[0][i], &redraw[1][i]),
                0.0,
                "{spec:?} 線画 {i}: 引き直しで範囲を絞ると全面と違う"
            );
        }
    }
}

struct PenCase {
    name: &'static str,
    radius: f32,
    path: [[f32; 2]; 2],
    /// [x0, y0, x1, y1]。線の端の丸みを含めないよう、両端から離れた区間を囲む
    rect: [u32; 4],
}

#[test]
fn pen_line_downscales_to_same_coverage() {
    let cases = [
        PenCase {
            name: "thick",
            radius: 4.0,
            path: [[30.0, 60.3], [226.0, 60.3]],
            rect: [80, 40, 176, 80],
        },
        PenCase {
            name: "thin",
            radius: 0.5,
            path: [[30.0, 150.6], [226.0, 150.6]],
            rect: [80, 140, 176, 160],
        },
        PenCase {
            name: "diagonal",
            radius: 3.0,
            path: [[30.0, 200.0], [226.0, 330.0]],
            rect: [80, 210, 176, 320],
        },
    ];
    let mut ink = Vec::new();
    let mut looks = Vec::new();
    for spec in [PORTRAIT, PORTRAIT_X15] {
        let mut c = canvas_with(spec);
        for case in &cases {
            let params = SimParams {
                pen_radius: case.radius,
                ..line_params(&c.params, LineLayer::Pen)
            };
            c.line_stroke(
                LineLayer::Pen,
                &params,
                &line_splats(&params, &case.path, 1.0),
            );
        }
        let line = c.read_line(LineLayer::Pen).unwrap();
        ink.push(
            cases
                .iter()
                .map(|case| ink_in(&line, spec, case.rect))
                .collect::<Vec<_>>(),
        );
        let img = c.snapshot().unwrap();
        save(&img, &format!("pen_downscale_x{}", spec.render_scale()));
        looks.push(img);
    }
    for (i, case) in cases.iter().enumerate() {
        let name = case.name;
        let [x0, y0, x1, y1] = case.rect;
        let (a, b) = (ink[0][i], ink[1][i]);
        let (la, lb) = (
            lightness(looks[0].mean_rgb(x0, y0, x1, y1)),
            lightness(looks[1].mean_rgb(x0, y0, x1, y1)),
        );
        println!("{name}: インク量 比1 {a:.2} / 比1.5 {b:.2}、表示の明るさ {la:.4} / {lb:.4}");
        assert!(a > 10.0, "{name}: 線が描けていない: {a}");
        assert!(
            (a - b).abs() / a < 0.02,
            "{name}: 比 1.5 のインク量が比 1 と違う: {a} vs {b}"
        );
        assert!(
            (la - lb).abs() < 0.01,
            "{name}: 表示の線の濃さが比 1 と違う: {la} vs {lb}"
        );
    }
}

#[test]
fn light_pressure_pen_line_has_no_gaps() {
    for spec in [PORTRAIT, PORTRAIT_X15] {
        let mut c = canvas_with(spec);
        let pen = line_params(&c.params, LineLayer::Pen);
        c.line_stroke(
            LineLayer::Pen,
            &pen,
            &line_splats(&pen, &[[20.0, 100.0], [236.0, 118.0]], 0.05),
        );
        let line = c.read_line(LineLayer::Pen).unwrap();
        let width = spec.render_width as usize;
        let darkest_in_column = |x: usize| {
            line.iter()
                .skip(x)
                .step_by(width)
                .copied()
                .fold(0.0, f32::max)
        };
        let along: Vec<f32> = (width / 4..width * 3 / 4).map(darkest_in_column).collect();
        let faintest = along.iter().copied().fold(f32::MAX, f32::min);
        let darkest = along.iter().copied().fold(0.0, f32::max);
        assert!(
            darkest > 0.05 && faintest > darkest * 0.6,
            "{spec:?} 細い線が点線に欠けている: 薄い所 {faintest} / 濃い所 {darkest}"
        );
    }
}

/// line_block = 0 でも同じ配置で試し、検査が効いていることを確かめる
#[test]
fn line_block_stops_water_at_render_scale() {
    for spec in [PORTRAIT, PORTRAIT_X15] {
        let mut right = Vec::new();
        for block in [1.0, 0.0] {
            let mut c = canvas_with(spec);
            let paper = paper(&c);
            c.params.wick_bare = 1.0;
            c.params.wet_expand = 1.0;
            c.params.brush_water = 1.0;
            c.params.line_block = block;
            let pen = SimParams {
                pen_radius: 2.5,
                pen_strength: 1.0,
                ..line_params(&c.params, LineLayer::Pen)
            };
            c.line_stroke(
                LineLayer::Pen,
                &pen,
                &line_splats(&pen, &[[140.0, -10.0], [140.0, 394.0]], 1.0),
            );
            c.params.brush_radius = 12.0;
            c.play(recording(vec![stroke(
                WetTool::Paint,
                BLUE,
                [126.0, 60.0],
                [126.0, 320.0],
                0,
            )]));
            c.idle(400);
            let img = c.snapshot().unwrap();
            let png = save(
                &img,
                &format!("line_block_{block}_x{}", spec.render_scale()),
            );
            let left = img.mean_rgb(126, 100, 134, 280);
            assert!(
                dist(left, paper) > 0.05,
                "{spec:?} line_block={block}: 線の左に色が届いていない: {left:?}\n{}",
                png.display()
            );
            right.push((dist(img.mean_rgb(146, 100, 160, 280), paper), png));
        }
        let ((blocked, png_on), (open, png_off)) = (&right[0], &right[1]);
        assert!(
            *blocked < 0.02,
            "{spec:?}: 線の右まで色が越えた: {blocked}\n{}",
            png_on.display()
        );
        assert!(
            *open > 0.05,
            "{spec:?}: 線が無くても色が右へ届かない(検査の配置が効いていない): {open}\n{}",
            png_off.display()
        );
    }
}

/// 座標は [`PORTRAIT`] 基準 × `scale`
fn layered_scene(c: &mut HeadlessCanvas, scale: f32, extras: bool) {
    let at = |p: [f32; 2]| [p[0] * scale, p[1] * scale];
    for (channel, a, b) in [
        (YELLOW, [30.0, 60.0], [220.0, 300.0]),
        (BLUE, [220.0, 80.0], [40.0, 280.0]),
    ] {
        c.play(recording(vec![stroke(
            WetTool::Paint,
            channel,
            at(a),
            at(b),
            0,
        )]));
        c.idle(120);
        c.bake_dry().unwrap();
    }
    if extras {
        c.merge_into_base(1).unwrap();
    }
    c.play(recording(vec![stroke(
        WetTool::Paint,
        SIENNA,
        at([30.0, 320.0]),
        at([226.0, 340.0]),
        0,
    )]));
    c.idle(30);
    if extras {
        let pencil = line_params(&c.params, LineLayer::Pencil);
        c.line_stroke(
            LineLayer::Pencil,
            &pencil,
            &line_splats(&pencil, &[at([20.0, 30.0]), at([236.0, 140.0])], 0.8),
        );
        let pen = line_params(&c.params, LineLayer::Pen);
        c.line_stroke(
            LineLayer::Pen,
            &pen,
            &line_splats(
                &pen,
                &[at([40.0, 360.0]), at([128.0, 190.0]), at([216.0, 360.0])],
                1.0,
            ),
        );
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(l: f32) -> f32 {
    let l = l.clamp(0.0, 1.0);
    if l <= 0.0031308 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

fn downscale_linear(img: &Image, width: u32, height: u32) -> Vec<[f32; 3]> {
    let sx = img.width as f32 / width as f32;
    let sy = img.height as f32 / height as f32;
    // 縮小先の1区間 [i·s, (i+1)·s) に重なる元の画素とその重なり幅
    let spans = |i: u32, s: f32| {
        let (lo, hi) = (i as f32 * s, (i + 1) as f32 * s);
        (lo.floor() as u32..hi.ceil() as u32)
            .map(move |j| (j, hi.min(j as f32 + 1.0) - lo.max(j as f32)))
    };
    let mut out = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0.0f32; 3];
            let mut area = 0.0;
            for (py, wy) in spans(y, sy) {
                for (px, wx) in spans(x, sx) {
                    let rgb = img.rgb(px, py);
                    for c in 0..3 {
                        sum[c] += wx * wy * srgb_to_linear(rgb[c]);
                    }
                    area += wx * wy;
                }
            }
            out.push(sum.map(|v| v / area));
        }
    }
    out
}

fn diff_255(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3)
        .map(|c| ((linear_to_srgb(a[c]) - linear_to_srgb(b[c])) * 255.0).abs())
        .fold(0.0, f32::max)
}

/// 0.002 は common.wgsl の EDGE_AA_PRESENCE と同じ値。[層][テクセル]
fn presence(state: &gpu::WorkTextures, density: f32) -> Vec<Vec<bool>> {
    let mark = |conc: &dyn Fn(usize) -> f32, n: usize| -> Vec<bool> {
        (0..n).map(|i| density * conc(i) > 0.002).collect()
    };
    let n = state.wet[1].len() / 4;
    let sum4 = |v: &[f32], i: usize| v[i * 4..i * 4 + 4].iter().map(|x| x.max(0.0)).sum::<f32>();
    let mut layers = vec![mark(
        &|i| {
            (0..4)
                .map(|c| (state.wet[1][i * 4 + c] + state.wet[2][i * 4 + c]).max(0.0))
                .sum()
        },
        n,
    )];
    for dried in &state.dried {
        layers.push(mark(&|i| sum4(dried, i), n));
    }
    layers
}

#[test]
fn pencil_color_and_opacity_recolor_drawn_line_only() {
    let mut c = canvas_with(PORTRAIT);
    for (target, y) in [(LineLayer::Pencil, 100.0), (LineLayer::Pen, 250.0)] {
        let params = SimParams {
            pencil_strength: 1.0,
            pencil_gran: 0.0,
            ..line_params(&c.params, target)
        };
        let splats = line_splats(&params, &[[40.0, y], [216.0, y]], 1.0);
        c.line_stroke(target, &params, &splats);
    }
    let average = |img: &Image, y: usize| {
        let row = (y * img.width as usize + 100) * 4;
        let pixels = &img.rgba[row..row + 56 * 4];
        [0, 1, 2].map(|k| pixels.chunks(4).map(|p| f32::from(p[k])).sum::<f32>() / 56.0)
    };
    let mut look = |rgb: Option<[u8; 3]>, opacity: f32| {
        if let Some(rgb) = rgb {
            c.params.set_pencil_rgb(rgb);
        }
        c.params.pencil_opacity = opacity;
        c.idle(1);
        let img = c.export_image().unwrap();
        save(&img, &format!("pencil_look_{rgb:?}_{opacity}"));
        (average(&img, 100), average(&img, 250), average(&img, 20))
    };
    let (gray, pen, paper) = look(None, 1.0);
    let (red, pen_after, _) = look(Some([220, 40, 40]), 1.0);
    let (half, _, _) = look(Some([220, 40, 40]), 0.5);
    let (none, _, _) = look(Some([220, 40, 40]), 0.0);

    assert!((gray[0] - gray[1]).abs() < 8.0, "既定がグレーでない {gray:?}");
    assert!(red[0] > red[1] + 60.0, "赤くならない {red:?}");
    assert_eq!(pen, pen_after, "清書の色まで変わった");
    assert_eq!(none, paper, "不透明度 0 で線が残る");
    for k in 0..3 {
        let [red, half, paper] = [red, half, paper].map(|c| srgb_to_linear(c[k] / 255.0));
        let middle = (red + paper) / 2.0;
        assert!((half - middle).abs() < 0.01, "{half} {middle}");
    }
}

#[test]
fn export_image_matches_snapshot_at_scale_1() {
    for spec in [PORTRAIT, PORTRAIT_X15] {
        let mut c = canvas_with(spec);
        layered_scene(&mut c, 1.0, true);
        let export = c.export_image().unwrap();
        save(&export, &format!("export_x{}", spec.render_scale()));
        assert_eq!(
            [export.width, export.height],
            [spec.render_width, spec.render_height]
        );
        assert_eq!(
            export.rgba.len(),
            (spec.render_width * spec.render_height * 4) as usize
        );
        if spec.render_scale() == 1.0 {
            assert!(
                export.rgba == c.snapshot().unwrap().rgba,
                "比 1 の書き出しがスナップショットと違う"
            );
        }
    }
}

/// 色の有無が一様な領域はテクセルごとに、縁をまたぐ所は 8×8 テクセルの窓の平均色で比べる
#[test]
fn render_scale_downscales_to_same_look() {
    let mut a = canvas_with(PORTRAIT);
    let mut b = canvas_with(PORTRAIT_X15);
    for c in [&mut a, &mut b] {
        layered_scene(c, 1.0, false);
        // 合成方式を変えるフレームで湿レイヤーが動かないように、シミュを止める
        c.steps_per_frame = 0;
    }
    let (sa, sb) = (a.export_state().unwrap(), b.export_state().unwrap());
    assert!(
        sa.wet == sb.wet && sa.dried == sb.dried,
        "シミュの状態がレンダ格子の比で変わった"
    );
    let layers = presence(&sa, a.params.pigment_density);
    let (w, h) = (PORTRAIT.width, PORTRAIT.height);
    // 縁の再構成が素通しになるテクセルだけを選ぶ
    let uniform = |x: u32, y: u32| {
        layers.iter().all(|l| {
            let v = l[(y * w + x) as usize];
            (y.saturating_sub(2)..(y + 3).min(h)).all(|yy| {
                (x.saturating_sub(2)..(x + 3).min(w)).all(|xx| l[(yy * w + xx) as usize] == v)
            })
        })
    };

    for mode in [0, 1] {
        for c in [&mut a, &mut b] {
            c.params.compose_mode = mode;
            c.idle(1);
        }
        let (ia, ib) = (a.export_image().unwrap(), b.export_image().unwrap());
        let png = save(&ib, &format!("render_scale_mode{mode}_x1.5"));
        save(&ia, &format!("render_scale_mode{mode}_x1"));
        let down = downscale_linear(&ib, w, h);
        let lin = |x: u32, y: u32| ia.rgb(x, y).map(srgb_to_linear);

        let mut inner = (0.0f32, 0usize);
        for y in 0..h {
            for x in 0..w {
                if uniform(x, y) {
                    inner.0 = inner.0.max(diff_255(lin(x, y), down[(y * w + x) as usize]));
                    inner.1 += 1;
                }
            }
        }

        let mut edge = (0.0f32, 0usize);
        for wy in 0..h / 8 {
            for wx in 0..w / 8 {
                let texels: Vec<(u32, u32)> = (wy * 8..wy * 8 + 8)
                    .flat_map(|y| (wx * 8..wx * 8 + 8).map(move |x| (x, y)))
                    .collect();
                if texels.iter().all(|&(x, y)| uniform(x, y)) {
                    continue;
                }
                let mean = |f: &dyn Fn(u32, u32) -> [f32; 3]| {
                    let mut sum = [0.0f32; 3];
                    for &(x, y) in &texels {
                        let v = f(x, y);
                        for c in 0..3 {
                            sum[c] += v[c] / texels.len() as f32;
                        }
                    }
                    sum
                };
                let d = diff_255(mean(&lin), mean(&|x, y| down[(y * w + x) as usize]));
                edge.0 = edge.0.max(d);
                edge.1 += 1;
            }
        }
        println!(
            "合成方式 {mode}: 一様な領域 {} テクセルの最大差 {:.2}/255、縁をまたぐ窓 {} 個の平均色の最大差 {:.2}/255",
            inner.1, inner.0, edge.1, edge.0
        );
        assert!(inner.1 > 10_000 && edge.1 > 50, "検査する領域が少なすぎる");
        assert!(
            inner.0 <= 2.0,
            "合成方式 {mode}: 一様な領域で比 1.5 の縮小が比 1 と違う(最大 {:.2}/255)\n{}",
            inner.0,
            png.display()
        );
        assert!(
            edge.0 <= 3.0,
            "合成方式 {mode}: 縁をまたぐ窓の平均色が比 1 と違う(最大 {:.2}/255)\n{}",
            edge.0,
            png.display()
        );
    }
}

#[test]
fn work_roundtrip_keeps_export_at_render_scale() {
    let mut c = canvas_with(PORTRAIT_X15);
    layered_scene(&mut c, 1.0, true);
    c.steps_per_frame = 0;
    c.idle(1);
    let bytes = c.encode_work().unwrap();
    let before = c.export_image().unwrap();

    let mut d = canvas_with(PORTRAIT_X15);
    d.load_work(&bytes).unwrap();
    assert_eq!(d.layer_count(), 1);
    d.steps_per_frame = 0;
    d.idle(1); // 読んだパラメータで合成キャッシュを焼く
    let after = d.export_image().unwrap();
    let png = save(&after, "work_roundtrip_x1.5");
    assert!(
        before.rgba == after.rgba,
        "読み直した作品の書き出しが違う\n{}",
        png.display()
    );
    let mut other = canvas_with(PORTRAIT);
    assert!(other.load_work(&bytes).is_err());
}

#[test]
fn a4_export_has_print_size_and_resolution() {
    let spec = canvas::CANVAS_PRESETS
        .iter()
        .find(|p| p.name == "A4 縦")
        .unwrap()
        .spec;
    let mut c = canvas_with(spec);
    c.params.brush_radius *= 3.0;
    c.params.pen_radius *= 3.0;
    c.params.pencil_radius *= 3.0;
    layered_scene(&mut c, 6.5, true);
    let img = c.export_image().unwrap();
    assert_eq!([img.width, img.height], [2496, 3528]);
    let ppm = canvas::print_pixels_per_meter(&spec);
    let path = e2e_dir().join("a4_export.png");
    save_png(&img, &path, ppm);
    println!("{}", path.display());

    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
    let reader = decoder.read_info().unwrap();
    let info = reader.info();
    assert_eq!([info.width, info.height], [2496, 3528]);
    let dims = info.pixel_dims.expect("pHYs がない");
    assert_eq!(dims.unit, png::Unit::Meter);
    let dpi = dims.xppu as f32 * 0.0254;
    assert!(
        (301.0..303.0).contains(&dpi) && dims.xppu == dims.yppu,
        "{dims:?}"
    );
}

/// 受け渡しの集計は i32 の固定小数点なので、あふれると筆の顔料が減らなくなる
#[test]
fn thickest_richest_brush_still_runs_down() {
    let mut c = canvas_with(CanvasSpec::square(1024));
    c.params.brush_radius = params::BRUSH_RADIUS_MAX;
    c.params.brush_pigment = 1.0;
    let mut load = BrushLoad::water_only();
    load.take_pigment(BLUE, PIGMENT_MAX);
    let mut s = hstroke(WetTool::Paint, BLUE, 200.0, 800.0, 512.0, 0);
    s.load = Some(load);
    c.play(recording(vec![s]));
    let left = c.brush_load().unwrap();
    assert!(
        left.tip().pigment_total() < PIGMENT_MAX * 0.97,
        "塗っても穂先の顔料が減らない: {left:?}"
    );
}

#[test]
fn stopping_bleed_settles_floating_pigment() {
    let mut c = canvas();
    c.play(recording(vec![hstroke(
        WetTool::Paint,
        BLUE,
        100.0,
        400.0,
        256.0,
        0,
    )]));
    let total = |c: &HeadlessCanvas| {
        c.export_wet()
            .unwrap()
            .map(|values| values.iter().map(|v| f64::from(*v)).sum::<f64>())
    };
    let [water, floating, settled] = total(&c);
    assert!(water > 0.0 && floating > 0.0, "{water} {floating}");
    c.fast_dry().unwrap();
    let [dry_water, dry_floating, dry_settled] = total(&c);
    assert_eq!([dry_water, dry_floating], [0.0, 0.0], "乾いていない");
    let expected = floating + settled;
    assert!(
        (dry_settled - expected).abs() < expected * 0.001,
        "顔料の量が変わった: {expected} → {dry_settled}"
    );
}
