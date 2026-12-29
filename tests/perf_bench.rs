//! 回帰テストではないので `#[ignore]` を付け、明示して回す:
//!
//! ```sh
//! mise exec -- cargo test --release --test perf_bench -- --ignored --nocapture
//! ```

mod common;

use ::brush::Splat;
use ::brush::load::{BrushFrame, BrushLoad};
use ::tool::WetTool;
use canvas::CANVAS_PRESETS;
use canvas::CanvasSpec;
use clock::water_level::WaterLevel;
use common::*;
use kasaneiro::headless::{HeadlessCanvas, LINE_FRAME_SPLATS};
use lineart::LineLayer;
use params::SimParams;
use replay::{RecordedStroke, Recording, TimedPoint};
use std::time::{Duration, Instant};
use studio::{GpuHandles, Settings, Studio};

const WARMUP: u32 = 10;
const SIM_FRAMES: u32 = 120;
const DISPLAY_FRAMES: u32 = 120;
const LINE_FRAMES: u32 = 200;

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

fn time_idle(c: &mut HeadlessCanvas, frames: u32) -> f64 {
    c.idle(WARMUP);
    c.wait_idle();
    let t = Instant::now();
    c.idle(frames);
    c.wait_idle();
    t.elapsed().as_secs_f64() * 1000.0 / frames as f64
}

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

        // コストが濡れ面積比例なら寸法によらず揃う
        c.params.brush_radius = 24.0;
        c.play(fill_rect(96.0, 416.0, 96.0, 416.0, 24.0, 1));
        let wet = time_idle(&mut c, SIM_FRAMES);

        c.params.active_tiles = 0;
        let full = time_idle(&mut c, SIM_FRAMES / 2);
        c.params.active_tiles = 1;

        let display0 = time_display(&c, DISPLAY_FRAMES);

        let r = w.min(h) / 8.0;
        c.params.brush_radius = r;
        c.play(fill_rect(0.0, w, 0.0, h, r, 2));
        let evap = c.params.evap_rate;
        c.params.evap_rate = 0.0;
        let soaked = time_idle(&mut c, SIM_FRAMES / 2);

        // 水が尽きてから浮遊顔料が沈み切るまで数百ステップ待つ
        c.params.evap_rate = 0.05;
        c.idle(600);
        c.params.evap_rate = evap;
        let evaporated = time_idle(&mut c, SIM_FRAMES);

        for layer in 0..8 {
            c.play(fill_rect(0.0, w, 0.0, h, r, layer % 4));
            c.bake_dry().unwrap();
        }
        c.params.brush_radius = 16.0;
        // 表示の計測に焼き直しを混ぜない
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
    let ms_since = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let mut old = create(CanvasSpec::square(512));
    old.rebuild_pipelines().unwrap();
    println!("| キャンバス | パイプラインを引き継ぐ | コンパイルし直す |");
    println!("|---|---|---|");
    for preset in CANVAS_PRESETS {
        let t = Instant::now();
        create(preset.spec).reuse_pipelines_from(&old);
        let reused = ms_since(t);
        let t = Instant::now();
        create(preset.spec).rebuild_pipelines().unwrap();
        println!(
            "| {}({}) | {reused:.0} ms | {:.0} ms |",
            preset.name,
            preset.spec.label(),
            ms_since(t)
        );
    }
}

fn studio_with_wet_rows(spec: CanvasSpec, ys: &[f32], radius: f32) -> Studio {
    let gpu = test_gpu();
    let mut studio = Studio::new(
        GpuHandles {
            device: gpu.device.clone(),
            queue: gpu.queue.clone(),
            target_format: test_engine::TARGET_FORMAT,
            shader_dir: store::assets::shader_dir(),
        },
        Settings::default(),
    );
    studio.recreate_canvas(spec);
    let params = SimParams {
        brush_radius: radius,
        ..*studio.params()
    };
    let columns = (spec.width as f32 / (radius * 0.5)).ceil() as u32;
    for y in ys {
        let splats = (0..=columns)
            .map(|i| Splat::new([i as f32 * radius * 0.5, *y], [1.0, 0.0], 1.0))
            .collect();
        studio.step(
            Some(&gpu::Frame {
                params,
                splats,
                sim_steps: 0,
                line_target: None,
                view: gpu::ViewUniform::default(),
                brush: BrushFrame {
                    set: Some(BrushLoad::standard(0)),
                    dt: 1.0,
                    ..BrushFrame::default()
                },
            }),
            None,
        );
    }
    studio
}

struct Rush {
    from: f32,
    secs: f64,
    steps: u32,
    stopped_at: f32,
}

fn rush_to(studio: &mut Studio, level: WaterLevel) -> Rush {
    const VSYNC: Duration = Duration::from_micros(16_667);
    const GIVE_UP: Duration = Duration::from_secs(240);
    studio.show_water(true);
    studio.start_fast_forward_to(level);
    let started = Instant::now();
    let (mut steps, mut from) = (0, None);
    while let Some(ticks) = studio.rush_ticks(1, started.elapsed().as_secs_f64()) {
        if started.elapsed() > GIVE_UP {
            break;
        }
        let frame_started = Instant::now();
        let wait = |sim_steps| gpu::Frame {
            params: *studio.params(),
            splats: Vec::new(),
            sim_steps,
            line_target: None,
            view: gpu::ViewUniform::default(),
            brush: BrushFrame::default(),
        };
        let (canvas, mixpad) = (wait(ticks), wait(ticks));
        studio.step(Some(&canvas), Some(&mixpad));
        steps += ticks;
        from = from.or(studio.highest_wetness());
        std::thread::sleep(VSYNC.saturating_sub(frame_started.elapsed()));
    }
    Rush {
        from: from.unwrap_or(0.0),
        secs: started.elapsed().as_secs_f64(),
        steps,
        stopped_at: studio.highest_wetness().unwrap_or(0.0),
    }
}

#[test]
#[ignore = "計測用。--ignored --nocapture で回す"]
fn perf_rush_to_water_level() {
    println!("| キャンバス | 濡れた所 | 水位 | かかった時間 | ステップ | 4倍速なら |");
    println!("|---|---|---|---|---|---|");
    for preset in CANVAS_PRESETS {
        let height = preset.spec.height as f32;
        let radius = 40.0;
        let everywhere: Vec<f32> = (0..=(height / radius) as u32)
            .map(|i| i as f32 * radius)
            .collect();
        for (place, rows) in [("一筆", vec![height * 0.5]), ("全面", everywhere)] {
            let mut studio = studio_with_wet_rows(preset.spec, &rows, radius);
            let done = rush_to(&mut studio, WaterLevel::default());
            println!(
                "| {}({}) | {place} | {:.0}% → {:.1}% | {:.1} 秒 | {} | {:.0} 秒 |",
                preset.name,
                preset.spec.label(),
                done.from * 100.0,
                done.stopped_at * 100.0,
                done.secs,
                done.steps,
                f64::from(done.steps) / f64::from(clock::TICK_HZ * clock::FAST_FORWARD_SPEED),
            );
        }
    }
}
