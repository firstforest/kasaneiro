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

const GREY: [f32; 4] = [0.0, 1.0, 0.0, 1.3];

fn grey(dose: f32) -> BrushLoad {
    let mut load = BrushLoad::uniform(Chamber {
        water: 1.0,
        pigment: [0.0; 4],
    });
    load.take_mix(GREY, dose);
    load
}

fn unorm_canvas(side: u32, radius: f32) -> gpu::headless::HeadlessCanvas {
    let gpu = test_gpu();
    let mut c = gpu::headless::HeadlessCanvas::with_format(
        gpu.device.clone(),
        gpu.queue.clone(),
        store::assets::shader_dir(),
        canvas::CanvasSpec::square(side),
        TARGET_FORMAT,
    )
    .unwrap();
    c.params.brush_radius = radius;
    c
}

fn zigzag(load: BrushLoad, x: [f32; 2], y0: f32, step: f32, rows: u32) -> RecordedStroke {
    let mut whole: Option<RecordedStroke> = None;
    for row in 0..rows {
        let y = y0 + step * row as f32;
        let (a, b) = if row % 2 == 0 { (x[0], x[1]) } else { (x[1], x[0]) };
        let start = whole
            .as_ref()
            .map_or(0, |w| w.points.last().unwrap().frame + 4);
        let line = hstroke(WetTool::Paint, 1, a, b, y, start);
        match &mut whole {
            Some(w) => w.points.extend(line.points),
            None => whole = Some(line),
        }
    }
    let mut whole = whole.unwrap();
    whole.load = Some(load);
    whole
}

/// 混ぜたグレーを太い筆の一筆で広く塗る
#[test]
#[ignore]
fn grey_sheet() {
    const RADIUS: f32 = 50.0;
    let mut dish = unorm_canvas(256, RADIUS);
    dish.play(recording(vec![zigzag(grey(4.0), [70.0, 186.0], 80.0, 60.0, 3)]));
    dish.idle(30);
    let rub = |c: &mut gpu::headless::HeadlessCanvas| {
        c.play(recording(vec![zigzag(
            BrushLoad::empty(),
            [70.0, 186.0],
            80.0,
            30.0,
            5,
        )]));
        c.brush_load().unwrap()
    };
    save(&dish.snapshot().unwrap(), "grey-sheet/dish");
    let absorbed = rub(&mut dish);
    println!("absorbed: {absorbed:?}");
    for (name, load) in [
        ("eyedropper-1", grey(1.0)),
        ("absorbed", absorbed),
        ("now-4", grey(4.0)),
        ("cap-8", grey(8.0)),
        ("cap-12", grey(12.0)),
    ] {
        let mut c = unorm_canvas(512, RADIUS);
        c.play(recording(vec![zigzag(load, [80.0, 432.0], 80.0, 70.0, 6)]));
        c.idle(120);
        println!("{name} left: {:?}", c.brush_load().unwrap());
        c.bake_dry().unwrap();
        c.idle(2);
        let img = c.snapshot().unwrap();
        for y in [80u32, 220, 430] {
            let rgb = img
                .mean_rgb(236, y - 10, 276, y + 10)
                .map(|v| (v * 255.0).round());
            println!("{name},{y},{rgb:?}");
        }
        save(&img, &format!("grey-sheet/{name}"));
    }
}
