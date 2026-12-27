//! 使い捨ての計測。main には入れない

use ::brush::load::{BrushLoad, Chamber};
use ::replay::RecordedStroke;
use ::tool::WetTool;
use test_engine::*;

#[derive(Clone, Copy)]
struct Recipe {
    name: &'static str,
    dose: f32,
    wipe: bool,
    prewet: bool,
    passes: u32,
    glazes: u32,
    boost: f32,
    pressure: f32,
}

const BASE: Recipe = Recipe {
    name: "",
    dose: 4.0,
    wipe: false,
    prewet: false,
    passes: 1,
    glazes: 1,
    boost: 1.0,
    pressure: 1.0,
};

fn load(channel: usize, dose: f32, wipe: bool) -> BrushLoad {
    let mut pigment = [0.0; 4];
    pigment[channel] = dose;
    let water = if wipe { 0.1 } else { 1.0 };
    BrushLoad::uniform(Chamber { water, pigment })
}

fn back_and_forth(passes: u32, load: BrushLoad, pressure: f32) -> RecordedStroke {
    let mut whole = hstroke(WetTool::Paint, 1, 90.0, 420.0, 100.0, 0);
    let there = whole.points.clone();
    for pass in 1..passes {
        let start = whole.points.last().unwrap().frame;
        let n = there.len();
        for i in 1..n {
            let mut p = there[if pass % 2 == 1 { n - 1 - i } else { i }].clone();
            p.frame = start + i as u32 * 2;
            whole.points.push(p);
        }
    }
    for p in &mut whole.points {
        p.pressure = pressure;
    }
    whole.load = Some(load);
    whole
}

#[test]
#[ignore]
fn dense_options() {
    let r = |name| Recipe { name, ..BASE };
    let recipes = [
        Recipe { dose: 1.0, ..r("now-1") },
        r("now-4"),
        Recipe { pressure: 0.5, ..r("now-4-half-pressure") },
        Recipe { wipe: true, ..r("now-4-wiped") },
        Recipe { passes: 5, ..r("now-4-5passes") },
        Recipe { wipe: true, passes: 5, ..r("now-4-wiped-5passes") },
        Recipe { wipe: true, prewet: true, ..r("now-4-wiped-on-wet") },
        Recipe { glazes: 2, ..r("now-4-glaze2") },
        Recipe { glazes: 3, ..r("now-4-glaze3") },
        Recipe { dose: 8.0, ..r("cap-8") },
        Recipe { dose: 12.0, ..r("cap-12") },
        Recipe { dose: 16.0, ..r("cap-16") },
        Recipe { dose: 8.0, wipe: true, ..r("cap-8-wiped") },
        Recipe { dose: 12.0, wipe: true, ..r("cap-12-wiped") },
        Recipe { wipe: true, boost: 2.0, ..r("wipe-x2") },
        Recipe { wipe: true, boost: 3.0, ..r("wipe-x3") },
        Recipe { dose: 1.0, wipe: true, boost: 3.0, ..r("wipe-x3-dose1") },
    ];
    println!("name,channel,conc_start,conc_end,r,g,b,width");
    for channel in 0..4usize {
        for recipe in recipes {
            let mut c = canvas();
            c.params.display_gain = recipe.boost;
            for _ in 0..recipe.glazes {
                if recipe.prewet {
                    let mut water = hstroke(WetTool::Paint, 1, 90.0, 420.0, 100.0, 0);
                    water.load = Some(BrushLoad::water_only());
                    c.play(recording(vec![water]));
                }
                let brush = load(channel, recipe.dose, recipe.wipe);
                c.play(recording(vec![back_and_forth(
                    recipe.passes,
                    brush,
                    recipe.pressure,
                )]));
                c.idle(120);
                if recipe.glazes > 1 {
                    c.bake_dry().unwrap();
                }
            }
            c.fast_dry().unwrap();
            c.idle(2);
            let wet = c.export_wet().unwrap();
            let conc = |x: usize, y: usize| {
                (0..4)
                    .map(|k| wet[1][(y * 512 + x) * 4 + k] + wet[2][(y * 512 + x) * 4 + k])
                    .sum::<f32>()
            };
            let mean = |x0: usize| {
                (x0..x0 + 40)
                    .flat_map(|x| (96..104).map(move |y| (x, y)))
                    .map(|(x, y)| conc(x, y))
                    .sum::<f32>()
                    / 320.0
            };
            let width = (0..200).filter(|y| conc(255, *y) > 0.05).count();
            let img = c.snapshot().unwrap();
            let rgb = img.mean_rgb(236, 96, 276, 104).map(|v| (v * 255.0).round());
            println!(
                "{},{channel},{:.3},{:.3},{},{},{},{width}",
                recipe.name,
                mean(130),
                mean(350),
                rgb[0],
                rgb[1],
                rgb[2]
            );
            save(&img, &format!("dense/{channel}-{}", recipe.name));
        }
    }
}

/// 1枚に4色の一筆を並べる。表示先を画面と同じ Unorm にする(既定の headless は sRGB を二重に掛けて淡く出る)
#[test]
#[ignore]
fn dense_sheet() {
    let columns = [
        ("now-1", 1.0, false, 1),
        ("now-4", 4.0, false, 1),
        ("now-4-glaze2", 4.0, false, 2),
        ("cap-8", 8.0, false, 1),
        ("cap-12", 12.0, false, 1),
        ("tube-16", 16.0, true, 1),
    ];
    let gpu = test_gpu();
    println!("adapter: {:?}", gpu.adapter.get_info().name);
    for (name, dose, wipe, glazes) in columns {
        let mut c = gpu::headless::HeadlessCanvas::with_format(
            gpu.device.clone(),
            gpu.queue.clone(),
            store::assets::shader_dir(),
            canvas::CanvasSpec::square(512),
            TARGET_FORMAT,
        )
        .unwrap();
        c.params.brush_radius = 24.0;
        for _ in 0..glazes {
            for channel in 0..4usize {
                let y = 80.0 + 110.0 * channel as f32;
                let mut s = hstroke(WetTool::Paint, 1, 150.0, 370.0, y, 0);
                for p in &mut s.points {
                    p.pos[1] += 18.0 * ((p.pos[0] - 150.0) / 35.0).sin();
                }
                s.load = Some(load(channel, dose, wipe));
                c.play(recording(vec![s]));
            }
            c.idle(120);
            c.bake_dry().unwrap();
        }
        c.idle(2);
        let img = c.snapshot().unwrap();
        for channel in 0..4u32 {
            let y = 80 + 110 * channel;
            let rgb = img
                .mean_rgb(256, y - 4, 264, y + 4)
                .map(|v| (v * 255.0).round());
            println!("{name},{channel},{rgb:?}");
        }
        save(&img, &format!("dense-sheet/{name}"));
    }
}
