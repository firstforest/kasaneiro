//! GPU の所要時間の計測(回帰テストではない)。`#[ignore]` なので明示して回す:
//!
//! ```sh
//! mise exec -- cargo test --release --test perf_bench -- --ignored --nocapture
//! ```

mod common;

use ::brush::Splat;
use ::tool::WetTool;
use canvas::CANVAS_PRESETS;
use canvas::CanvasSpec;
use common::*;
use kasaneiro::headless::{HeadlessCanvas, LINE_FRAME_SPLATS};
use lineart::LineLayer;
use params::SimParams;
use replay::{RecordedStroke, Recording, TimedPoint};
use std::time::Instant;

const WARMUP: u32 = 10;
const SIM_FRAMES: u32 = 120;
const DISPLAY_FRAMES: u32 = 120;
const LINE_FRAMES: u32 = 200;

/// 矩形 [x0,x1)×[y0,y1) を半径 r の筆で横縞に塗りつぶす記録(1フレームに r ずつ進む)
fn fill_rect(x0: f32, x1: f32, y0: f32, y1: f32, r: f32, channel: u32) -> Recording {
    let mut strokes = Vec::new();
    let mut frame = 0;
    let mut y = y0 + r * 0.5;
    while y < y1 {
        let mut points = Vec::new();
        let mut x = x0;
        while x <= x1 {
            points.push(TimedPoint {
                frame,
                pos: [x, y],
                pressure: 1.0,
            });
            frame += 1;
            x += r;
        }
        strokes.push(RecordedStroke {
            channel,
            tool: WetTool::Paint.gpu_id(),
            load: None,
            points,
        });
        frame += 2;
        y += r;
    }
    Recording { strokes }
}

fn new_canvas(spec: CanvasSpec) -> HeadlessCanvas {
    let rs = render_state();
    HeadlessCanvas::new(rs.device, rs.queue, store::assets::shader_dir(), spec)
        .expect("シェーダーのビルドに失敗")
}

/// 入力なしで frames フレーム進めたときの 1 フレームあたり ms
fn time_idle(c: &mut HeadlessCanvas, frames: u32) -> f64 {
    c.idle(WARMUP);
    c.wait_idle();
    let t = Instant::now();
    c.idle(frames);
    c.wait_idle();
    t.elapsed().as_secs_f64() * 1000.0 / frames as f64
}

/// 乾燥レイヤーの合成キャッシュを1回焼き直す時間(ms)
fn time_dried_cache(c: &HeadlessCanvas, frames: u32) -> f64 {
    for _ in 0..WARMUP {
        c.render_dried_cache().unwrap();
    }
    c.wait_idle();
    let t = Instant::now();
    for _ in 0..frames {
        c.render_dried_cache().unwrap();
    }
    c.wait_idle();
    t.elapsed().as_secs_f64() * 1000.0 / frames as f64
}

/// PNG 書き出しの画像づくり(レンダ格子のターゲットへ描いて読み戻すまで。ファイル化は含まない)
fn time_export(c: &HeadlessCanvas, repeat: u32) -> f64 {
    c.export_image().unwrap();
    let t = Instant::now();
    for _ in 0..repeat {
        c.export_image().unwrap();
    }
    t.elapsed().as_secs_f64() * 1000.0 / repeat as f64
}

fn time_display(c: &HeadlessCanvas, frames: u32) -> f64 {
    for _ in 0..WARMUP {
        c.render_display().unwrap();
    }
    c.wait_idle();
    let t = Instant::now();
    for _ in 0..frames {
        c.render_display().unwrap();
    }
    c.wait_idle();
    t.elapsed().as_secs_f64() * 1000.0 / frames as f64
}

/// 清書ペンの直線の splat 列(アプリと同じ間隔 = 実効半径 × 0.25)
fn pen_splats(params: &SimParams, a: [f32; 2], b: [f32; 2]) -> Vec<Splat> {
    let step = params.splat_spacing(params.line_base_radius(), 1.0);
    let d = [b[0] - a[0], b[1] - a[1]];
    let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
    let dir = [d[0] / len, d[1] / len];
    let n = (len / step).ceil() as u32;
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            Splat::new([a[0] + d[0] * t, a[1] + d[1] * t], dir, 1.0)
        })
        .collect()
}

/// 線画1フレーム(ペンを1フレームに [`LINE_FRAME_SPLATS`] 個の splat 分動かす)の ms
fn time_line_frame(c: &mut HeadlessCanvas, params: &SimParams, frames: u32) -> f64 {
    let spec = c.spec();
    let (w, h) = (spec.width as f32, spec.height as f32);
    let step = params.splat_spacing(params.line_base_radius(), 1.0);
    let seg = step * (LINE_FRAME_SPLATS - 1) as f32;
    let frame_splats = |i: u32| {
        let y = h * (0.2 + 0.6 * (i % 37) as f32 / 37.0);
        let x = w * 0.2 + (i % 11) as f32 * seg;
        pen_splats(params, [x, y], [x + seg, y])
    };
    for i in 0..WARMUP {
        c.line_stroke(LineLayer::Pen, params, &frame_splats(i));
    }
    c.wait_idle();
    let t = Instant::now();
    for i in 0..frames {
        c.line_stroke(LineLayer::Pen, params, &frame_splats(i));
    }
    c.wait_idle();
    t.elapsed().as_secs_f64() * 1000.0 / frames as f64
}

/// 線画の Undo(ペン層を消して `strokes` 本を引き直す)の ms
fn time_line_redraw(c: &mut HeadlessCanvas, strokes: &[(SimParams, Vec<Splat>)]) -> f64 {
    c.redraw_lines(LineLayer::Pen, strokes).unwrap();
    c.wait_idle();
    let t = Instant::now();
    const REPEAT: u32 = 3;
    for _ in 0..REPEAT {
        c.redraw_lines(LineLayer::Pen, strokes).unwrap();
    }
    c.wait_idle();
    t.elapsed().as_secs_f64() * 1000.0 / REPEAT as f64
}

/// 清書ペンの線画のコスト: ライブ描画の1フレームと、Undo の引き直し(40 本。1本はキャンバス幅の 4 割)。
/// 「全面」は線画パスをレンダ格子の全面で回したとき(splat の足跡の範囲に絞る前と同じ仕事量)
#[test]
#[ignore = "計測用。--ignored --nocapture で回す"]
fn perf_lines() {
    println!(
        "| キャンバス | 線画1フレーム 範囲 | 線画1フレーム 全面 | Undo 40本 範囲 | Undo 40本 全面 |"
    );
    println!("|---|---|---|---|---|");
    for preset in CANVAS_PRESETS {
        let spec = preset.spec;
        let (w, h) = (spec.width as f32, spec.height as f32);
        let mut c = new_canvas(spec);
        let params = SimParams {
            line_mode: 1,
            ..c.params
        };
        let strokes: Vec<(SimParams, Vec<Splat>)> = (0..40)
            .map(|i| {
                let t = i as f32 / 40.0;
                let a = [w * (0.1 + 0.4 * t), h * (0.1 + 0.8 * t)];
                let b = [a[0] + w * 0.4, a[1] + h * 0.05];
                (params, pen_splats(&params, a, b))
            })
            .collect();
        let mut row = Vec::new();
        for full in [false, true] {
            c.set_line_full_dispatch(full);
            row.push(time_line_frame(&mut c, &params, LINE_FRAMES));
        }
        for full in [false, true] {
            c.set_line_full_dispatch(full);
            row.push(time_line_redraw(&mut c, &strokes));
        }
        println!(
            "| {}({}) | {:.3} ms | {:.3} ms | {:.1} ms | {:.1} ms |",
            preset.name,
            spec.label(),
            row[0],
            row[1],
            row[2],
            row[3]
        );
    }
}

#[test]
#[ignore = "計測用。--ignored --nocapture で回す"]
fn perf_bench() {
    println!(
        "| キャンバス | 乾いた紙 | 一部濡れ(320²) | 全面計算 | 全面濡れ | 全面濡れの蒸発後 | 表示 層0 | 表示 層8 | キャッシュ焼き直し 層8 | 書き出し 層8 |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for preset in CANVAS_PRESETS {
        let spec = preset.spec;
        let (w, h) = (spec.width as f32, spec.height as f32);
        let mut c = new_canvas(spec);
        let dry = time_idle(&mut c, SIM_FRAMES);

        // 寸法によらず同じ 320×320 を濡らす(コストが濡れ面積比例なら寸法によらず揃う)
        c.params.brush_radius = 24.0;
        c.play(fill_rect(96.0, 416.0, 96.0, 416.0, 24.0, 1));
        let wet = time_idle(&mut c, SIM_FRAMES);

        c.params.active_tiles = 0;
        let full = time_idle(&mut c, SIM_FRAMES / 2);
        c.params.active_tiles = 1;

        let display0 = time_display(&c, DISPLAY_FRAMES);

        // 全面を濡らした状態(蒸発を止めて、全タイルが計算中のまま測る)
        let r = w.min(h) / 8.0;
        c.params.brush_radius = r;
        c.play(fill_rect(0.0, w, 0.0, h, r, 2));
        let evap = c.params.evap_rate;
        c.params.evap_rate = 0.0;
        let soaked = time_idle(&mut c, SIM_FRAMES / 2);

        // 蒸発し切らせた後(濡れマスクは残る)。乾いた紙と同じ速さに戻るかを見る。
        // 水が尽きてから浮遊顔料が沈み切る(1ステップ約5%ずつ)まで数百ステップ待つ
        c.params.evap_rate = 0.05;
        c.idle(600);
        c.params.evap_rate = evap;
        let evaporated = time_idle(&mut c, SIM_FRAMES);

        // 全面を塗っては乾かすのを 8 回(表示のコストは顔料が載ったテクセルで決まる)
        for layer in 0..8 {
            c.play(fill_rect(0.0, w, 0.0, h, r, layer % 4));
            c.bake_dry().unwrap();
        }
        c.params.brush_radius = 16.0;
        // 乾燥レイヤーの合成キャッシュを焼かせる(表示の計測に焼き直しを混ぜない)
        c.idle(1);
        let display8 = time_display(&c, DISPLAY_FRAMES);
        let cache8 = time_dried_cache(&c, DISPLAY_FRAMES);
        let export8 = time_export(&c, 5);

        println!(
            "| {}({}) | {dry:.2} ms | {wet:.2} ms | {full:.2} ms | {soaked:.2} ms | {evaporated:.2} ms | {display0:.2} ms | {display8:.2} ms | {cache8:.2} ms | {export8:.1} ms |",
            preset.name,
            spec.label()
        );
    }
}

/// キャンバスの作り直し(新規キャンバス)で画面が止まる時間。「引き継ぎ」はアプリの経路で、
/// コンパイル済みのパイプラインを旧キャンバスから使う。「コンパイル」は作り直すたびにコンパイルしたとき
/// (OS のシェーダーキャッシュに載っていると短く出る)
#[test]
#[ignore = "計測用。--ignored --nocapture で回す"]
fn perf_new_canvas() {
    let rs = render_state();
    let create = |spec| {
        gpu::GpuCanvas::new(
            rs.device.clone(),
            rs.queue.clone(),
            rs.target_format,
            store::assets::shader_dir(),
            spec,
        )
    };
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let mut old = create(CanvasSpec::square(512));
    old.rebuild_pipelines().unwrap();
    println!("| キャンバス | 引き継ぎ | コンパイル |");
    println!("|---|---|---|");
    for preset in CANVAS_PRESETS {
        let t = Instant::now();
        create(preset.spec).share_pipelines(&old);
        let shared = ms(t);
        let t = Instant::now();
        create(preset.spec).rebuild_pipelines().unwrap();
        println!(
            "| {}({}) | {shared:.0} ms | {:.0} ms |",
            preset.name,
            preset.spec.label(),
            ms(t)
        );
    }
}
