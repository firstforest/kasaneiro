use brush::WetStroke;
use brush::load::{BrushFrame, BrushLoad, DIP_PIGMENT_KEEP, PIGMENT_MAX, TAKE_DOSE};
use clock::water_level::WaterLevel;
use cue::DryAction;
use document::DraftStep;
use gpu::journal_replay::Replay;
use gpu::{Frame, MAX_SPLATS, ViewUniform};
use lineart::select::Grab;
use lineart::{LineLayer, LineStroke};
use studio::filming::{Filmed, Filming};
use studio::{Event, GpuHandles, Settings, Studio, Surface};
use test_engine::{hsv, lightness};
use timelapse::Pace;
use tool::{ActiveLayer, Tool};
use usage::{Refusal, Undone};

type Operation = fn(&mut Studio);

const FROM: [f32; 2] = [100.0, 256.0];
const TO: [f32; 2] = [400.0, 256.0];

fn studio() -> Studio {
    let gpu = test_engine::test_gpu();
    let mut studio = Studio::new(
        GpuHandles {
            device: gpu.device.clone(),
            queue: gpu.queue.clone(),
            target_format: test_engine::TARGET_FORMAT,
            shader_dir: store::assets::shader_dir(),
        },
        Settings::default(),
    );
    studio.recreate_canvas(canvas::CanvasSpec::square(512));
    studio
}

fn step(studio: &mut Studio, splats: Vec<brush::Splat>, brush: BrushFrame) {
    let frame = Frame {
        params: *studio.params(),
        splats,
        sim_steps: 0,
        line_target: studio.tools().line_target(),
        view: ViewUniform::default(),
        brush,
    };
    studio.step(Some(&frame), None);
}

fn paint(studio: &mut Studio) {
    studio.prepare_brush(|b| b.take_pigment(1, TAKE_DOSE));
    studio.begin_stroke(FROM, 1.0);
    let mut stroke = WetStroke::default();
    stroke.begin();
    for pos in [FROM, TO] {
        let (mut splats, mut brush) = (Vec::new(), BrushFrame::default());
        studio.move_stroke(pos, 1.0);
        stroke.push(pos, 1.0, studio.params(), Some(&mut brush), &mut splats);
        step(studio, splats, brush);
    }
    studio.end_stroke();
}

const GREY: [f32; 4] = [0.0, 1.0, 0.0, 1.3];

const SECONDS_PER_POINT: f32 = 1.0 / 30.0;
const NEAR_START: std::ops::Range<usize> = 128..144;

fn paint_row(studio: &mut Studio, y: f32) {
    paint_row_between(studio, 100.0..=400.0, y);
}

fn paint_row_between(studio: &mut Studio, xs: std::ops::RangeInclusive<f32>, y: f32) {
    studio.begin_stroke([*xs.start(), y], 1.0);
    let mut stroke = WetStroke::default();
    stroke.begin();
    let points = ((xs.end() - xs.start()) / 10.0) as usize;
    for i in 0..=points {
        let pos = [xs.start() + 10.0 * i as f32, y];
        let mut splats = Vec::new();
        let mut brush = BrushFrame {
            dt: SECONDS_PER_POINT,
            ..BrushFrame::default()
        };
        studio.move_stroke(pos, 1.0);
        stroke.push(pos, 1.0, studio.params(), Some(&mut brush), &mut splats);
        step(studio, splats, brush);
    }
    studio.end_stroke();
}

fn darkness_at(studio: &Studio, y: usize) -> f32 {
    let picture = picture(studio);
    let sum: u32 = NEAR_START
        .flat_map(|x| {
            let i = (y * 512 + x) * 4;
            picture[i..i + 3].iter().map(|v| u32::from(*v))
        })
        .sum();
    255.0 - sum as f32 / (NEAR_START.len() as f32 * 3.0)
}

fn grey_brush(dose: f32) -> BrushLoad {
    let mut load = BrushLoad::water_only();
    load.take_mix(GREY, dose);
    load
}

#[test]
fn eyedropper_takes_mixed_grey_as_dense_as_picked() {
    for dose in [0.5, 3.5] {
        let mut studio = studio();
        studio.prepare_brush(|b| *b = grey_brush(dose));
        paint_row(&mut studio, 150.0);
        studio.prepare_brush(|b| *b = BrushLoad::water_only());
        let mix = studio.pick_to_brush(Surface::Canvas, [136.0, 150.0], false);
        assert!(mix.is_some());
        paint_row(&mut studio, 350.0);
        let (source, painted) = (darkness_at(&studio, 150), darkness_at(&studio, 350));
        assert!(
            (source - painted).abs() < 12.0,
            "{dose} 回分のグレーを拾って塗った濃さ {painted} が元の {source} と違う"
        );
    }
}

#[test]
fn holding_eyedropper_enriches_mixed_grey_up_to_limit() {
    let mut studio = studio();
    studio.prepare_brush(|b| *b = grey_brush(1.0));
    paint_row(&mut studio, 150.0);
    studio.prepare_brush(|b| *b = BrushLoad::water_only());
    let mix = studio
        .pick_to_brush(Surface::Canvas, [136.0, 150.0], false)
        .unwrap();
    for frame in 0..375 {
        studio.keep_taking(mix, frame as f32 / 60.0, 1.0 / 60.0);
    }
    let load = studio.brush();
    assert!(
        (load.pigment_total() - PIGMENT_MAX).abs() < 0.01,
        "{load:?}"
    );
    let ratio = load.pigment[3] / load.pigment[1];
    assert!(
        (ratio - mix[3] / mix[1]).abs() < 0.02,
        "混ぜた割合が変わった: {ratio}"
    );
    paint_row(&mut studio, 350.0);
    let (source, painted) = (darkness_at(&studio, 150), darkness_at(&studio, 350));
    assert!(
        painted > source + 80.0,
        "押し続けて取ったグレー {painted} が元の {source} より濃くない"
    );
}

fn draw_pen_line(studio: &mut Studio) {
    studio.select_layer(ActiveLayer::Pen);
    studio.begin_stroke(FROM, 1.0);
    let mut line = LineStroke::new(LineLayer::Pen, studio.params());
    let mut splats = Vec::new();
    for pos in [FROM, TO] {
        studio.move_stroke(pos, 1.0);
        line.push(pos, 1.0, studio.params(), &mut splats);
    }
    line.finish(studio.params(), &mut splats);
    step(studio, splats, BrushFrame::default());
    studio.end_stroke();
}

fn picture(studio: &Studio) -> Vec<u8> {
    studio.snapshot().expect("キャンバスの画像")
}

fn assert_same_picture(actual: &[u8], expected: &[u8], message: &str) {
    let largest = actual.iter().zip(expected).map(|(a, b)| a.abs_diff(*b));
    let differing = actual.iter().zip(expected).filter(|(a, b)| a != b).count();
    let largest = largest.max().unwrap_or(0);
    assert!(
        differing == 0,
        "{message}: {differing} か所、最大 {largest}"
    );
}

fn slots(studio: &Studio) -> Vec<u32> {
    studio.dried_layers().iter().map(|l| l.slot).collect()
}

#[test]
fn paints_and_undoes_without_window() {
    let mut studio = studio();
    let blank = picture(&studio);
    paint(&mut studio);
    let painted = picture(&studio);
    assert!(painted != blank, "水彩で描けていない");
    draw_pen_line(&mut studio);
    let lined = picture(&studio);
    assert!(lined != painted, "線画で描けていない");

    studio.take_events();
    studio.undo();
    assert_same_picture(&picture(&studio), &painted, "線画が戻らない");
    studio.redo();
    assert_same_picture(&picture(&studio), &lined, "線画をやり直せない");
    studio.undo();
    studio.undo();
    assert_same_picture(&picture(&studio), &blank, "水彩が戻らない");
    studio.undo();
    let undone = [Undone::Line, Undone::Line, Undone::Wet].map(Event::Undone);
    let events = studio.take_events();
    assert_eq!(events[..3], undone);
    assert_eq!(events[3..], [Event::Refused(Refusal::NothingToUndo)]);
}

const SCRIBBLE_ROWS: [f32; 13] = [
    10.0, 50.0, 90.0, 130.0, 170.0, 210.0, 250.0, 290.0, 330.0, 370.0, 410.0, 450.0, 490.0,
];

fn scribble() -> impl Iterator<Item = [f32; 2]> {
    let sides = [10.0, 500.0].into_iter().cycle();
    sides.zip(SCRIBBLE_ROWS).map(|(x, y)| [x, y])
}

#[test]
fn thin_pen_scribble_in_one_frame_is_not_cut() {
    let mut studio = studio();
    studio.params_mut().pen_radius = 1.0;
    studio.select_layer(ActiveLayer::Pen);
    let mut line = LineStroke::new(LineLayer::Pen, studio.params());
    let mut splats = Vec::new();
    studio.begin_stroke([10.0, 10.0], 1.0);
    for pos in scribble() {
        studio.move_stroke(pos, 1.0);
        line.push(pos, 1.0, studio.params(), &mut splats);
    }
    line.finish(studio.params(), &mut splats);
    assert!(splats.len() > MAX_SPLATS, "{}", splats.len());
    step(&mut studio, splats, BrushFrame::default());
    studio.end_stroke();

    let live = picture(&studio);
    studio.undo();
    studio.redo();
    assert_same_picture(&live, &picture(&studio), "描いた線がやり直した線と違う");
}

fn colour_per_row_of_wet_scribble_in_one_frame(brush_hold: f32) -> Vec<u32> {
    let mut studio = studio();
    studio.params_mut().brush_radius = 1.0;
    studio.params_mut().brush_hold = brush_hold;
    studio.prepare_brush(|b| b.take_pigment(1, TAKE_DOSE));
    let blank = picture(&studio);
    let mut stroke = WetStroke::default();
    let (mut splats, mut brush) = (Vec::new(), BrushFrame::default());
    studio.begin_stroke([10.0, 10.0], 1.0);
    for pos in scribble() {
        studio.move_stroke(pos, 1.0);
        stroke.push(pos, 1.0, studio.params(), Some(&mut brush), &mut splats);
    }
    assert!(splats.len() > MAX_SPLATS, "{}", splats.len());
    brush.dt = 1.0 / 60.0;
    step(&mut studio, splats, brush);
    studio.end_stroke();

    let painted = picture(&studio);
    let row_bytes = 512 * 4;
    let colour_in = |y: f32| {
        let row = y as usize * row_bytes..(y as usize + 1) * row_bytes;
        let pairs = painted[row.clone()].iter().zip(&blank[row]);
        pairs.map(|(a, b)| u32::from(a.abs_diff(*b))).sum()
    };
    SCRIBBLE_ROWS.map(colour_in).to_vec()
}

#[test]
fn thin_wet_scribble_in_one_frame_is_not_cut() {
    let rows = colour_per_row_of_wet_scribble_in_one_frame(0.0);
    assert!(rows.iter().all(|&colour| colour > 0), "{rows:?}");
}

#[test]
fn depleted_brush_does_not_regain_colour_within_one_frame() {
    let default_hold = params::SimParams::default().brush_hold;
    let rows = colour_per_row_of_wet_scribble_in_one_frame(default_hold);
    assert!(rows[0] > 0, "{rows:?}");
    assert!(rows.is_sorted_by(|a, b| a >= b), "{rows:?}");
}

const LONG_CANVAS: canvas::CanvasSpec = canvas::CanvasSpec::same_grid(2048, 128);
const LONG_STROKE: std::ops::Range<usize> = 100..1900;
const TEXELS_PER_FRAME: f32 = 600.0;

fn colour_along_fast_wet_stroke(brush_radius: f32, steps_per_frame: usize) -> Vec<f32> {
    let mut studio = studio();
    studio.recreate_canvas(LONG_CANVAS);
    studio.params_mut().brush_radius = brush_radius;
    let blank = picture(&studio);
    let mut stroke = WetStroke::default();
    let y = LONG_CANVAS.height as f32 / 2.0;
    let frames = LONG_STROKE.len() as f32 / TEXELS_PER_FRAME;
    let steps = frames as usize * steps_per_frame;
    for i in 0..=steps {
        let (mut splats, mut brush) = (Vec::new(), BrushFrame::default());
        if i == 0 {
            brush.set_load(BrushLoad::standard(0));
        }
        let x = LONG_STROKE.start as f32 + LONG_STROKE.len() as f32 * i as f32 / steps as f32;
        stroke.push([x, y], 1.0, studio.params(), Some(&mut brush), &mut splats);
        brush.dt = 4.0 / 60.0 / steps_per_frame as f32;
        step(&mut studio, splats, brush);
    }
    let painted = picture(&studio);
    let colour_at = |x: usize| {
        let pixel = (y as usize * LONG_CANVAS.width as usize + x) * 4;
        let channels = pixel..pixel + 3;
        channels
            .map(|c| f32::from(painted[c].abs_diff(blank[c])))
            .sum::<f32>()
    };
    LONG_STROKE.map(colour_at).collect()
}

fn mean(colours: &[f32]) -> f32 {
    colours.iter().sum::<f32>() / colours.len() as f32
}

fn ripple(colours: &[f32]) -> f32 {
    let highest = colours.iter().copied().fold(f32::MIN, f32::max);
    let lowest = colours.iter().copied().fold(f32::MAX, f32::min);
    (highest - lowest) / mean(colours)
}

#[test]
fn fast_wet_stroke_in_heavy_frames_keeps_even_colour() {
    for brush_radius in [6.0, 16.0, 40.0] {
        let smooth = colour_along_fast_wet_stroke(brush_radius, 40);
        let heavy = colour_along_fast_wet_stroke(brush_radius, 1);
        for (smooth, heavy) in smooth.chunks(150).zip(heavy.chunks(150)) {
            let (smooth, heavy) = (mean(smooth), mean(heavy));
            assert!(
                (0.7..1.5).contains(&(heavy / smooth)),
                "太さ {brush_radius}: なめらかな画面 {smooth:.1} / 重い画面 {heavy:.1}"
            );
        }
        let settled = LONG_STROKE.len() - 600..LONG_STROKE.len() - 300;
        let ripple = ripple(&heavy[settled]);
        println!("太さ {brush_radius}: うねり {ripple:.2}");
        assert!(ripple < 0.3, "太さ {brush_radius}: 濃淡が並ぶ {ripple:.2}");
    }
}

#[test]
fn dries_and_arranges_layers_without_window() {
    let mut studio = studio();
    for _ in 0..3 {
        paint(&mut studio);
        studio.dry(DryAction::Bake);
    }
    assert_eq!(slots(&studio), [0, 1, 2]);
    studio.dry(DryAction::Bake);
    assert_eq!(slots(&studio), [0, 1, 2], "空の層が増えた");

    studio.select_layer(ActiveLayer::Dried(2));
    studio.swap_dried_layers(2, 1);
    assert_eq!(slots(&studio), [0, 2, 1]);
    assert_eq!(studio.tools().active(), ActiveLayer::Dried(1));

    studio.merge_dried_layers(2);
    assert!(studio.has_base());
    assert_eq!(studio.dried_layers().len(), 1);
    assert_eq!(studio.tools().active(), ActiveLayer::Wet);

    studio.select_layer(ActiveLayer::Dried(0));
    studio.delete_dried_layer(0);
    assert!(studio.dried_layers().is_empty());
    assert_eq!(studio.tools().active(), ActiveLayer::Wet);
}

#[test]
fn operations_during_stroke_are_ignored() {
    let mut studio = studio();
    for _ in 0..2 {
        paint(&mut studio);
        studio.dry(DryAction::Bake);
    }
    paint(&mut studio);
    draw_pen_line(&mut studio);
    studio.undo();
    studio.select_layer(ActiveLayer::Wet);
    assert!(studio.can_redo());
    let before = (picture(&studio), studio.dried_layers());
    studio.take_events();

    let operations: [(&str, Operation); 11] = [
        ("元に戻す", Studio::undo),
        ("やり直し", Studio::redo),
        ("乾かす", |s| s.dry(DryAction::Bake)),
        ("にじみを止める", |s| s.dry(DryAction::Stop)),
        ("全体を濡らす", |s| s.dry(DryAction::Rewet)),
        ("レイヤーをクリア", Studio::clear_active_layer),
        ("並べ替え", |s| s.swap_dried_layers(0, 1)),
        ("表示", |s| s.set_dried_layer_visible(0, false)),
        ("濃さ", |s| s.set_dried_layer_density(0, 0.5)),
        ("削除", |s| s.delete_dried_layer(0)),
        ("統合", |s| s.merge_dried_layers(1)),
    ];
    studio.begin_stroke(FROM, 1.0);
    for (name, operate) in operations {
        operate(&mut studio);
        let after = (picture(&studio), studio.dried_layers());
        assert!(after == before, "描いている途中に効いた: {name}");
        assert_eq!(studio.take_events(), [], "{name}");
    }
    studio.end_stroke();
    studio.merge_dried_layers(1);
    assert_eq!(studio.dried_layers().len(), 1, "描き終えても効かない");
}

#[test]
fn failed_layer_operation_is_reported() {
    let mut studio = studio();
    let failures: [Operation; 2] = [|s| s.merge_dried_layers(1), |s| s.delete_dried_layer(0)];
    for operate in failures {
        operate(&mut studio);
        let events = studio.take_events();
        assert_eq!(events[0], Event::Refused(Refusal::Failed));
        assert!(matches!(&events[1], Event::Status(text) if !text.is_empty()));
        assert!(!studio.document().is_unsaved());
    }
}

#[test]
fn opened_work_looks_the_same() {
    let mut original = studio();
    paint(&mut original);
    original.dry(DryAction::Bake);
    draw_pen_line(&mut original);
    let work = original.begin_export_work().wait().expect("作品");

    let mut opened = studio();
    opened.recreate_canvas(test_engine::PORTRAIT);
    opened.import_work(work).expect("作品を開く");
    assert_eq!(opened.canvas_spec(), original.canvas_spec());
    step(&mut opened, Vec::new(), BrushFrame::default());
    step(&mut original, Vec::new(), BrushFrame::default());
    assert_same_picture(
        &picture(&opened),
        &picture(&original),
        "開いた作品が違って見える",
    );
}

#[test]
fn selection_stays_inside_portrait_canvas() {
    let mut studio = studio();
    studio.recreate_canvas(test_engine::PORTRAIT);
    let (width, height) = (256.0, 384.0);
    let drags = [
        (
            [100.0, 300.0],
            [900.0, 900.0],
            [100.0, 300.0, width, height],
        ),
        (
            [900.0, 900.0],
            [100.0, 300.0],
            [100.0, 300.0, width, height],
        ),
        ([100.0, 300.0], [-50.0, -50.0], [0.0, 0.0, 100.0, 300.0]),
        ([-50.0, -50.0], [100.0, 300.0], [0.0, 0.0, 100.0, 300.0]),
    ];
    for (from, to, expected) in drags {
        studio.press_selection(LineLayer::Pencil, None, from.into());
        studio.drag_selection(to.into(), false);
        studio.release_selection(1.0);
        let selected = studio.selection().expect("範囲").src();
        assert_eq!(selected.to_array(), expected, "{from:?} → {to:?}");
    }
}

fn between(from: [f32; 2], to: [f32; 2]) -> impl Iterator<Item = [f32; 2]> {
    const STEPS: usize = 20;
    (0..=STEPS).map(move |i| {
        let along = i as f32 / STEPS as f32;
        [0, 1].map(|axis| from[axis] + (to[axis] - from[axis]) * along)
    })
}

fn paint_slowly(studio: &mut Studio, from: [f32; 2], to: [f32; 2]) {
    studio.begin_stroke(from, 1.0);
    let mut stroke = WetStroke::default();
    stroke.begin();
    for pos in between(from, to) {
        let (mut splats, mut brush) = (Vec::new(), BrushFrame::default());
        studio.move_stroke(pos, 1.0);
        stroke.push(pos, 1.0, studio.params(), Some(&mut brush), &mut splats);
        brush.dt = 1.0 / 60.0;
        step(studio, splats, brush);
    }
    studio.end_stroke();
}

fn draw_line(studio: &mut Studio, layer: ActiveLayer, path: &[[f32; 2]], pressure: f32) {
    studio.select_layer(layer);
    let target = studio.tools().line_target().expect("線画レイヤー");
    studio.begin_stroke(path[0], pressure);
    let mut line = LineStroke::new(target, studio.params());
    for pos in path {
        let mut splats = Vec::new();
        studio.move_stroke(*pos, pressure);
        line.push(*pos, pressure, studio.params(), &mut splats);
        step(studio, splats, BrushFrame::default());
    }
    let mut splats = Vec::new();
    line.finish(studio.params(), &mut splats);
    step(studio, splats, BrushFrame::default());
    studio.end_stroke();
}

fn colour_at(studio: &Studio, [x, y]: [f32; 2]) -> [f32; 3] {
    let i = (y as usize * studio.canvas_spec().width as usize + x as usize) * 4;
    let picture = picture(studio);
    [0, 1, 2].map(|c| f32::from(picture[i + c]) / 255.0)
}

#[test]
fn water_thins_the_brush() {
    let mut studio = studio();
    studio.prepare_brush(|b| {
        b.dip_water(0.0);
        b.take_pigment(1, TAKE_DOSE);
    });
    paint_slowly(&mut studio, [100.0, 100.0], [400.0, 100.0]);
    studio.prepare_brush(|b| b.dip_water(DIP_PIGMENT_KEEP));
    paint_slowly(&mut studio, [100.0, 256.0], [400.0, 256.0]);
    studio.prepare_brush(|b| {
        b.wash();
        b.dip_water(0.0);
    });
    paint_slowly(&mut studio, [100.0, 400.0], [400.0, 400.0]);
    let [thick, thin, water] =
        [100.0, 256.0, 400.0].map(|y| 1.0 - lightness(colour_at(&studio, [250.0, y])));
    assert!(
        thick > thin + 0.03 && thin > water + 0.03,
        "濃 {thick} / 薄 {thin} / 水 {water}"
    );
    assert!(hsv(colour_at(&studio, [250.0, 400.0])).1 < 0.1);
}

#[test]
fn drying_keeps_the_colour() {
    let mut studio = studio();
    studio.prepare_brush(|b| b.take_pigment(1, TAKE_DOSE));
    paint_slowly(&mut studio, FROM, TO);
    let wet = colour_at(&studio, [250.0, 256.0]);
    studio.dry(DryAction::Bake);
    step(&mut studio, Vec::new(), BrushFrame::default());
    let dry = colour_at(&studio, [250.0, 256.0]);
    let context = format!("濡れた色 {wet:?} / 乾いた色 {dry:?}");
    assert!(lightness(wet) < 0.9, "描けていない: {context}");
    assert!((hsv(wet).0 - hsv(dry).0).abs() < 10.0, "{context}");
    assert!(hsv(dry).1 > 0.3, "色が抜けた: {context}");
    let darkest_wet_shade = 0.88;
    let brightest = lightness(wet) / darkest_wet_shade + 0.02;
    assert!(
        (lightness(wet)..brightest).contains(&lightness(dry)),
        "乾いて明るくなる幅が、濡れ色の分を超えている: {context}"
    );
}

#[test]
fn pen_strokes_darken_where_they_cross() {
    let a6 = canvas::CanvasSpec {
        width: 768,
        height: 1088,
        render_width: 1152,
        render_height: 1632,
    };
    for spec in [canvas::CanvasSpec::square(512), a6] {
        let mut studio = studio();
        studio.recreate_canvas(spec);
        for path in [
            &[[100.0, 256.0], [400.0, 256.0]][..],
            &[[256.0, 150.0], [256.0, 350.0]],
            &[[100.0, 128.0], [400.0, 128.0], [100.0, 128.0]],
        ] {
            draw_line(&mut studio, ActiveLayer::Pen, path, 1.0);
        }
        let ink = |at| 1.0 - lightness(colour_at(&studio, at));
        let paper = ink([25.0, 25.0]);
        let single = ink([150.0, 256.0]);
        let cross = ink([256.0, 256.0]);
        let back_and_forth = ink([200.0, 128.0]);
        assert!(single > paper + 0.3, "描けていない: {single} / 紙 {paper}");
        assert!(
            cross > single + 0.05,
            "重ねても濃くならない: {cross} / {single}"
        );
        assert!(
            (back_and_forth - single).abs() < 0.05,
            "1本の往復で濃さが変わった: {back_and_forth} / {single}"
        );
    }
}

#[test]
fn light_pressure_pen_line_is_continuous_and_even() {
    let mut studio = studio();
    let (from, to) = ([100.0, 250.0], [400.0, 268.0]);
    let path: Vec<_> = between(from, to).collect();
    draw_line(&mut studio, ActiveLayer::Pen, &path, 0.15);
    let picture = picture(&studio);
    let ink = |x: usize, y: usize| 255 - u32::from(picture[(y * 512 + x) * 4]);
    let paper = ink(25, 25);
    let along: Vec<u32> = (150..350)
        .map(|x| (240..280).map(|y| ink(x, y) - paper).sum())
        .collect();
    let (faintest, darkest) = (along.iter().min().unwrap(), along.iter().max().unwrap());
    assert!(
        *darkest > 20 && faintest * 10 > darkest * 8,
        "途切れているか、濃さがまだら: {along:?}"
    );
}

fn assert_undo_and_redo_restore(studio: &mut Studio, pictures: &[Vec<u8>]) {
    for (i, expected) in pictures.iter().enumerate().rev().skip(1) {
        studio.undo();
        assert_same_picture(&picture(studio), expected, &format!("{i} まで戻す"));
    }
    for (i, expected) in pictures.iter().enumerate().skip(1) {
        studio.redo();
        assert_same_picture(&picture(studio), expected, &format!("{i} までやり直す"));
    }
}

#[test]
fn line_operations_undo_and_redo_to_the_same_picture() {
    let mut studio = studio();
    let mut pictures = vec![picture(&studio)];
    draw_line(&mut studio, ActiveLayer::Pen, &[[100.0, 400.0], TO], 1.0);
    pictures.push(picture(&studio));
    draw_line(&mut studio, ActiveLayer::Pencil, &[FROM, TO], 1.0);
    pictures.push(picture(&studio));
    let transforms = [
        (Grab::Inside, [250.0, 256.0], [270.0, 300.0]),
        (Grab::Corner(2), [440.0, 344.0], [350.0, 320.0]),
        (Grab::Rotate, [200.0, 200.0], [300.0, 250.0]),
    ];
    let mut from = [80.0, 210.0];
    for (grab, start, end) in transforms {
        studio.press_selection(LineLayer::Pencil, None, from.into());
        studio.drag_selection([420.0, 330.0].into(), false);
        studio.release_selection(1.0);
        studio.press_selection(LineLayer::Pencil, Some(grab), start.into());
        studio.drag_selection(end.into(), false);
        studio.release_selection(1.0);
        studio.preview_selection();
        let preview = picture(&studio);
        assert!(preview != *pictures.last().unwrap(), "変わらない: {grab:?}");
        studio.confirm_selection();
        assert_same_picture(&picture(&studio), &preview, "確定で絵が変わった");
        pictures.push(preview);
        from = [60.0, 200.0];
    }
    studio.clear_active_layer();
    pictures.push(picture(&studio));
    assert_same_picture(&pictures[1], pictures.last().unwrap(), "ペンまで消えた");
    draw_line(&mut studio, ActiveLayer::Pencil, &[[50.0, 50.0], TO], 1.0);
    pictures.push(picture(&studio));
    assert_undo_and_redo_restore(&mut studio, &pictures);
}

#[test]
fn cancelled_selection_leaves_the_picture() {
    let mut studio = studio();
    draw_line(&mut studio, ActiveLayer::Pencil, &[FROM, TO], 1.0);
    let drawn = picture(&studio);
    studio.press_selection(LineLayer::Pencil, None, [80.0, 200.0].into());
    studio.drag_selection([420.0, 330.0].into(), false);
    studio.release_selection(1.0);
    studio.press_selection(LineLayer::Pencil, Some(Grab::Inside), FROM.into());
    studio.drag_selection(TO.into(), false);
    studio.release_selection(1.0);
    studio.preview_selection();
    assert!(picture(&studio) != drawn, "動いていない");
    assert!(studio.cancel_selection());
    assert_same_picture(&picture(&studio), &drawn, "取り消しても戻らない");
}

fn replayed_picture(studio: &Studio) -> Vec<u8> {
    let gpu = test_engine::test_gpu();
    let journal = studio.journal_bytes().expect("記録");
    let (mut replay, mut canvas) = Replay::start(
        &journal,
        gpu.device.clone(),
        gpu.queue.clone(),
        test_engine::TARGET_FORMAT,
        store::assets::shader_dir(),
        None,
    )
    .expect("再生の準備");
    replay.run(&mut canvas).expect("再生");
    canvas.snapshot().expect("再生した絵").rgba
}

#[test]
fn line_erased_midway_undoes_and_redoes_to_the_same_picture() {
    let mut studio = studio();
    studio.start_journal(false);
    let mut pictures = vec![picture(&studio)];
    draw_line(
        &mut studio,
        ActiveLayer::Pen,
        &[[350.0, 100.0], [350.0, 400.0]],
        1.0,
    );
    pictures.push(picture(&studio));

    let y = 256.0;
    let legs = [
        (false, 100.0, 300.0),
        (true, 300.0, 430.0),
        (false, 430.0, 150.0),
        (true, 150.0, 200.0),
    ];
    studio.begin_stroke([100.0, y], 0.6);
    let mut line = LineStroke::new(LineLayer::Pen, studio.params());
    for (erasing, from, to) in legs {
        studio.edit_tools(|t| t.hold_erase(erasing));
        for pos in between([from, y], [to, y]) {
            let mut splats = Vec::new();
            studio.move_stroke(pos, 0.6);
            line.push(pos, 0.6, studio.params(), &mut splats);
            step(&mut studio, splats, BrushFrame::default());
        }
    }
    let mut splats = Vec::new();
    line.finish(studio.params(), &mut splats);
    step(&mut studio, splats, BrushFrame::default());
    studio.end_stroke();
    studio.edit_tools(|t| t.hold_erase(false));
    pictures.push(picture(&studio));
    assert_undo_and_redo_restore(&mut studio, &pictures);
    assert_same_picture(
        &replayed_picture(&studio),
        pictures.last().unwrap(),
        "記録を流し直した絵が違う",
    );
}

#[test]
fn clearing_and_deleting_paint_change_only_that_paint() {
    let mut studio = studio();
    let blank = picture(&studio);
    paint(&mut studio);
    let painted = picture(&studio);
    for _ in 0..2 {
        studio.clear_active_layer();
        assert_same_picture(&picture(&studio), &blank, "クリアしても残った");
    }
    studio.undo();
    assert_same_picture(&picture(&studio), &painted, "クリアが戻らない");
    studio.dry(DryAction::Bake);
    studio.delete_dried_layer(0);
    step(&mut studio, Vec::new(), BrushFrame::default());
    assert_same_picture(&picture(&studio), &blank, "削除しても残った");
}

fn let_paint_settle(studio: &mut Studio) {
    for _ in 0..15 {
        let frame = Frame {
            params: *studio.params(),
            splats: Vec::new(),
            sim_steps: 4,
            line_target: None,
            view: ViewUniform::default(),
            brush: BrushFrame::default(),
        };
        studio.step(Some(&frame), None);
    }
}

#[test]
fn settled_paint_is_undone_and_cleared() {
    let mut studio = studio();
    let blank = picture(&studio);
    paint(&mut studio);
    let_paint_settle(&mut studio);
    let first = picture(&studio);
    paint_slowly(&mut studio, [250.0, 100.0], [250.0, 400.0]);
    let_paint_settle(&mut studio);
    let both = picture(&studio);
    assert!(first != blank && both != first, "描けていない");

    studio.undo();
    assert_same_picture(&picture(&studio), &first, "元に戻しても残った");
    studio.clear_active_layer();
    assert_same_picture(&picture(&studio), &blank, "クリアしても残った");
    studio.undo();
    assert_same_picture(&picture(&studio), &first, "クリアが戻らない");
    studio.clear();
    step(&mut studio, Vec::new(), BrushFrame::default());
    assert_same_picture(&picture(&studio), &blank, "全部消しても残った");
}

#[test]
fn clearing_everything_leaves_blank_paper() {
    let mut studio = studio();
    let blank = picture(&studio);
    paint(&mut studio);
    studio.dry(DryAction::Bake);
    paint(&mut studio);
    draw_line(&mut studio, ActiveLayer::Pencil, &[FROM, TO], 1.0);
    draw_line(&mut studio, ActiveLayer::Pen, &[FROM, TO], 1.0);
    assert!(picture(&studio) != blank, "描けていない");
    studio.clear();
    step(&mut studio, Vec::new(), BrushFrame::default());
    assert_same_picture(&picture(&studio), &blank, "全部消しても残った");
}

#[test]
fn pen_eraser_erases_its_own_width() {
    let mut studio = studio();
    let blank = colour_at(&studio, [250.0, 256.0]);
    draw_line(&mut studio, ActiveLayer::Pen, &[FROM, TO], 1.0);
    let line = colour_at(&studio, [250.0, 256.0]);
    studio.edit_tools(|t| t.select_line_mode(LineLayer::Pen, true, false));
    let across = [[250.0, 150.0], [250.0, 350.0]];
    draw_line(&mut studio, ActiveLayer::Pen, &across, 1.0);
    let (pen, eraser) = (
        studio.params().pen_radius,
        studio.params().pen_eraser_radius,
    );
    let inside_eraser_only = (pen + eraser) / 2.0;
    for side in [-1.0, 1.0] {
        let at = |distance: f32| colour_at(&studio, [250.0 + side * distance, 256.0]);
        assert_eq!(at(inside_eraser_only), blank, "ペンの太さでしか消えない");
        assert_eq!(at(eraser + 5.0), line, "消しゴムの外まで消えた");
    }
}

#[test]
fn picked_colour_is_added_or_replaces_the_brush() {
    let mut studio = studio();
    studio.prepare_brush(|b| b.take_pigment(1, 2.0 * TAKE_DOSE));
    paint_row(&mut studio, 256.0);
    let palette = serde_json::to_string(studio.palette()).unwrap();
    for replace in [false, true] {
        studio.prepare_brush(|b| {
            b.wash();
            b.dip_water(0.0);
            b.take_pigment(0, TAKE_DOSE);
        });
        studio.pick_to_brush(Surface::Canvas, [136.0, 256.0], replace);
        let [yellow, blue, ..] = studio.brush().pigment;
        assert!(blue > 0.5, "拾えていない: {:?}", studio.brush());
        assert_eq!(yellow > 0.5, !replace, "{:?}", studio.brush());
    }
    assert_eq!(serde_json::to_string(studio.palette()).unwrap(), palette);
}

#[test]
fn picked_colour_goes_into_the_refilled_brush() {
    let mut studio = studio();
    studio.set_auto_refill(true);
    studio.prepare_brush(|b| {
        b.dip_water(0.0);
        b.take_pigment(1, TAKE_DOSE);
    });
    for y in [100.0, 256.0] {
        paint_slowly(&mut studio, [50.0, y], [450.0, y]);
    }
    assert!(studio.sync_brush().water < 0.95, "塗っても減らない");
    studio.pick_to_brush(Surface::Canvas, [250.0, 256.0], false);
    assert_eq!(studio.brush().water, 1.0, "減った筆に足された");
}

#[test]
fn pencil_look_marks_drawn_picture_unsaved() {
    let mut studio = studio();
    studio.set_pencil_rgb([40, 90, 220]);
    assert!(!studio.document().is_unsaved(), "白紙なのに未保存になった");
    draw_line(&mut studio, ActiveLayer::Pencil, &[FROM, TO], 1.0);

    let changes: [fn(&mut Studio); 3] = [
        |s| s.set_pencil_opacity(0.4),
        |s| s.set_pencil_rgb([220, 40, 40]),
        Studio::reset_pencil_color,
    ];
    for change in changes {
        studio
            .document_mut()
            .saved_as(std::path::Path::new("a.kasane"));
        change(&mut studio);
        assert!(studio.document().is_unsaved());
        assert!(studio.document().needs_backup());
    }

    studio.set_pencil_opacity(0.0);
    assert_eq!(studio.params().pencil_opacity, params::PENCIL_OPACITY_MIN);
}

fn flood_loop(studio: &mut Studio, points: &[[f32; 2]]) {
    studio.edit_tools(|t| {
        if t.tool() != Tool::Flood {
            t.toggle_flood();
        }
    });
    studio.start_lasso(points[0].into());
    for pair in points.windows(2) {
        between(pair[0], pair[1]).for_each(|p| studio.extend_lasso(p.into()));
    }
    studio.flood_lasso(1.0);
}

fn wet_cells(studio: &Studio) -> [Vec<f32>; 3] {
    let work = studio.begin_export_work().wait().expect("作品");
    work.textures.wet
}

fn water_at(water: &[f32], [x, y]: [usize; 2]) -> (f32, f32) {
    let i = (y * 512 + x) * 4;
    (water[i], water[i + 3])
}

const BOX: [[f32; 2]; 4] = [
    [150.0, 150.0],
    [350.0, 150.0],
    [350.0, 350.0],
    [150.0, 350.0],
];

#[test]
fn flood_lays_even_water_only_inside_the_loop() {
    let mut studio = studio();
    flood_loop(&mut studio, &BOX);
    let level = studio.params().water_at_wetness(1.0);
    let [water, floating, settled] = wet_cells(&studio);
    let mut wet = 0;
    for y in 0..512 {
        for x in 0..512 {
            let inside = (150..350).contains(&x) && (150..350).contains(&y);
            let expected = if inside { (level, 1.0) } else { (0.0, 0.0) };
            assert_eq!(water_at(&water, [x, y]), expected, "{x}, {y}");
            wet += usize::from(inside);
        }
    }
    assert_eq!(wet, 200 * 200);
    assert!(floating.iter().chain(&settled).all(|v| *v == 0.0), "色");
}

#[test]
fn flood_fills_crossed_and_concave_loops() {
    let mut studio = studio();
    let twice_around = [BOX, BOX].concat();
    flood_loop(&mut studio, &twice_around);
    let [water, ..] = wet_cells(&studio);
    assert!(water_at(&water, [250, 250]).0 > 0.0, "二周すると穴が空く");

    studio.undo();
    let bay = [
        [150.0, 150.0],
        [250.0, 300.0],
        [350.0, 150.0],
        [350.0, 350.0],
        [150.0, 350.0],
    ];
    flood_loop(&mut studio, &bay);
    let [water, ..] = wet_cells(&studio);
    assert_eq!(water_at(&water, [250, 200]), (0.0, 0.0), "へこみの外");
    assert!(water_at(&water, [250, 330]).0 > 0.0);
}

#[test]
fn flood_keeps_color_and_deeper_water_and_undoes_at_once() {
    let mut studio = studio();
    studio.start_journal(false);
    paint(&mut studio);
    let painted = wet_cells(&studio);
    studio.params_mut().flood_level = 0.3;
    flood_loop(&mut studio, &BOX);
    let level = studio.params().water_at_wetness(0.3);
    let flooded = wet_cells(&studio);
    assert_eq!(flooded[1..], painted[1..], "色が動いた");
    for at in [[250, 256], [250, 200], [120, 256]] {
        let (before, _) = water_at(&painted[0], at);
        let expected = if at[0] < 150 {
            before
        } else {
            before.max(level)
        };
        assert_eq!(water_at(&flooded[0], at).0, expected, "{at:?}");
    }
    advance(&mut studio, 30);
    assert_same_picture(
        &replayed_picture(&studio),
        &picture(&studio),
        "記録を流し直した絵が違う",
    );
    studio.undo();
    assert!(wet_cells(&studio) == painted, "1回で戻らない");
}

#[test]
fn shallow_flood_does_not_lower_deeper_water() {
    let mut studio = studio();
    flood_loop(&mut studio, &BOX);
    let deep = wet_cells(&studio);
    studio.params_mut().flood_level = 0.3;
    flood_loop(&mut studio, &BOX);
    assert!(wet_cells(&studio) == deep, "深い水が減った");
}

#[test]
fn slanted_line_does_not_use_up_the_undo() {
    let mut studio = studio();
    let blank = wet_cells(&studio);
    paint(&mut studio);
    flood_loop(&mut studio, &[[100.0, 100.0], [300.0, 250.0]]);
    studio.undo();
    assert!(wet_cells(&studio) == blank, "前の一筆に戻れない");
}

fn advance(studio: &mut Studio, steps: u32) {
    for _ in 0..steps {
        let frame = Frame {
            params: *studio.params(),
            splats: Vec::new(),
            sim_steps: 1,
            line_target: None,
            view: ViewUniform::default(),
            brush: BrushFrame::default(),
        };
        studio.step(Some(&frame), None);
    }
}

#[test]
fn color_spreads_in_flooded_paper() {
    let colored = |flooded: bool| {
        let mut studio = studio();
        if flooded {
            flood_loop(&mut studio, &BOX);
        }
        let blank = picture(&studio);
        studio.prepare_brush(|b| b.take_pigment(1, TAKE_DOSE));
        paint_row_between(&mut studio, 220.0..=280.0, 250.0);
        advance(&mut studio, 120);
        let changed = picture(&studio);
        let pixels = changed.chunks(4).zip(blank.chunks(4));
        pixels.filter(|(a, b)| b[0].abs_diff(a[0]) > 4).count()
    };
    let (dry, flooded) = (colored(false), colored(true));
    assert!(
        flooded * 2 > dry * 3,
        "水張りした所で広がらない: {flooded} / 乾いた紙 {dry}"
    );
}

fn wait(studio: &mut Studio, sim_steps: u32) {
    let frame = Frame {
        params: *studio.params(),
        splats: Vec::new(),
        sim_steps,
        line_target: None,
        view: ViewUniform::default(),
        brush: BrushFrame::default(),
    };
    studio.step(Some(&frame), None);
    test_engine::test_gpu()
        .device
        .poll(gpu::wgpu::PollType::wait_indefinitely())
        .unwrap();
}

fn paint_wet_row(studio: &mut Studio) {
    studio.prepare_brush(|b| *b = grey_brush(1.0));
    paint_row(studio, 150.0);
}

fn highest_wetness_on_paper(studio: &Studio) -> f32 {
    let work = studio.begin_export_work().wait().unwrap();
    let highest = work.textures.wet[0]
        .chunks(4)
        .filter(|cell| cell[3] > 0.5)
        .map(|cell| cell[0])
        .fold(0.0, f32::max);
    studio.params().paper_wetness(highest)
}

const STEPS_PER_FRAME: u32 = 4;

#[test]
fn fast_forward_stops_when_highest_water_falls_to_level() {
    let mut studio = studio();
    studio.params_mut().evap_rate = 0.01;
    paint_wet_row(&mut studio);
    paint_wet_row(&mut studio);
    let painted = highest_wetness_on_paper(&studio);
    assert!(painted > 0.6, "塗った直後の水位 {painted}");

    let level = WaterLevel::from_percent(40);
    studio.start_fast_forward_to(level);
    for _ in 0..600 {
        if studio.fast_forward_to().is_none() {
            break;
        }
        wait(&mut studio, STEPS_PER_FRAME);
    }
    assert_eq!(studio.fast_forward_to(), None, "いつまでも止まらない");
    let left = highest_wetness_on_paper(&studio);
    assert!(
        (0.35..=0.4).contains(&left),
        "40% で止めたのに、いちばん濡れた所の水位が {left}"
    );
    assert_eq!(studio.take_events(), []);

    studio.start_fast_forward_to(level);
    wait(&mut studio, STEPS_PER_FRAME);
    wait(&mut studio, STEPS_PER_FRAME);
    assert_eq!(studio.fast_forward_to(), None);
    assert_eq!(
        studio.take_events(),
        [Event::Status("水位はもう 40% 以下です".to_owned())]
    );
}

#[test]
fn rushing_to_level_beats_the_usual_fast_forward_and_replays_the_same() {
    let mut studio = studio();
    studio.start_journal(false);
    studio.params_mut().evap_rate = 0.008;
    paint_wet_row(&mut studio);
    studio.start_fast_forward_to(WaterLevel::from_percent(40));
    let (mut frames, mut steps) = (0, 0);
    while studio.fast_forward_to().is_some() {
        frames += 1;
        assert!(frames < 600, "いつまでも止まらない");
        let instant_gpu = f64::from(frames) / 1000.0;
        let ticks = studio.rush_ticks(1, instant_gpu).unwrap();
        steps += ticks;
        wait(&mut studio, ticks);
    }
    assert!(
        steps > frames * STEPS_PER_FRAME * 2,
        "{frames} 画面で {steps} ステップしか進まない"
    );
    let left = highest_wetness_on_paper(&studio);
    assert!(
        (0.38..=0.4).contains(&left),
        "いちばん濡れた所の水位が {left}"
    );
    assert_eq!(studio.rush_ticks(1, 1.0), None);
    assert_same_picture(
        &replayed_picture(&studio),
        &picture(&studio),
        "記録を再生した絵が違う",
    );
}

#[test]
fn painting_water_stops_fast_forward_but_drawing_lines_does_not() {
    let mut studio = studio();
    paint_wet_row(&mut studio);
    let level = WaterLevel::from_percent(10);
    studio.start_fast_forward_to(level);
    wait(&mut studio, STEPS_PER_FRAME);

    studio.select_layer(ActiveLayer::Pen);
    studio.begin_stroke(FROM, 1.0);
    studio.end_stroke();
    assert_eq!(studio.fast_forward_to(), Some(level));

    studio.select_layer(ActiveLayer::Wet);
    studio.begin_stroke(FROM, 1.0);
    studio.end_stroke();
    assert_eq!(studio.fast_forward_to(), None);
}

#[test]
fn flooding_stops_fast_forward_but_abandoned_loop_does_not() {
    let mut studio = studio();
    paint_wet_row(&mut studio);
    let level = WaterLevel::from_percent(10);
    studio.start_fast_forward_to(level);
    wait(&mut studio, STEPS_PER_FRAME);
    flood_loop(&mut studio, &BOX[..1]);
    flood_loop(&mut studio, &[BOX[0], BOX[2]]);
    assert_eq!(studio.fast_forward_to(), Some(level));
    flood_loop(&mut studio, &BOX);
    assert_eq!(studio.fast_forward_to(), None);
}

#[test]
fn rewinding_or_replacing_picture_stops_fast_forward() {
    let mut studio = studio();
    paint_wet_row(&mut studio);
    let operations: [Operation; 5] = [
        |s| s.dry(DryAction::Rewet),
        Studio::undo,
        Studio::clear,
        |s| s.recreate_canvas(s.canvas_spec()),
        |s| {
            let work = s.begin_export_work().wait().unwrap();
            s.import_work(work).unwrap();
        },
    ];
    for operation in operations {
        paint_wet_row(&mut studio);
        studio.start_fast_forward_to(WaterLevel::from_percent(10));
        wait(&mut studio, STEPS_PER_FRAME);
        assert!(studio.fast_forward_to().is_some());
        operation(&mut studio);
        assert_eq!(studio.fast_forward_to(), None);
    }
}

#[test]
fn water_view_colors_wet_and_drier_places_without_touching_picture() {
    let mut studio = studio();
    paint_wet_row(&mut studio);
    let before = picture(&studio);
    let wetness = highest_wetness_on_paper(&studio);
    let seen_with_mark = |mark: f32| {
        let view = ViewUniform::default().with_water_shown(mark);
        let shown = studio.surface(Surface::Canvas).read().unwrap();
        shown.snapshot(&view).unwrap()
    };
    let rgb = |image: &[u8], x: usize, y: usize| -> [i32; 3] {
        std::array::from_fn(|c| i32::from(image[(y * 512 + x) * 4 + c]))
    };

    let above = seen_with_mark(wetness * 0.2);
    let [r, _, b] = rgb(&above, 250, 150);
    assert!(b > r + 40, "目標より濡れた所が青くない: {r} {b}");
    let below = seen_with_mark(1.0);
    let [r, _, b] = rgb(&below, 250, 150);
    assert!(r > b + 40, "目標より乾いた所が橙でない: {r} {b}");
    let [r, g, b] = rgb(&above, 250, 400);
    assert!(r == g && g == b, "水の無い所に色が付いている: {r} {g} {b}");
    assert_same_picture(&picture(&studio), &before, "水位を見たら絵が変わった");
}

#[test]
fn picking_displayed_color_ignores_water_view() {
    let mut studio = studio();
    let view = ViewUniform::default();
    assert!(studio.pick_to_slot(Surface::Canvas, &view, [0.5, 0.8]));
    let slot = studio.params().brush_channel as usize;
    let paper = studio.palette().pigments[slot].rgb;
    assert!(studio.pick_to_slot(Surface::Canvas, &view.with_water_shown(0.4), [0.5, 0.8]));
    assert_eq!(studio.palette().pigments[slot].rgb, paper);
}

fn paint_dry_and_paint_over(studio: &mut Studio) {
    paint_row(studio, 150.0);
    studio.dry(DryAction::Bake);
    studio.edit_tools(|t| t.select_layer(ActiveLayer::Pen));
    studio.edit_tools(|t| t.select_layer(ActiveLayer::Wet));
    studio.set_brush(BrushLoad::standard(2));
    paint_row(studio, 300.0);
    run_secs(studio, 0.5);
}

fn run_secs(studio: &mut Studio, secs: f32) {
    for _ in 0..(secs * 60.0) as u32 {
        let frame = Frame {
            params: *studio.params(),
            splats: Vec::new(),
            sim_steps: 1,
            line_target: None,
            view: ViewUniform::default(),
            brush: BrushFrame::default(),
        };
        studio.step(Some(&frame), None);
    }
}

fn film_all(studio: &mut Studio, filming: &mut Filming) -> Vec<(u32, Vec<u8>)> {
    let mut shots = Vec::new();
    loop {
        match studio.film(filming, 7).unwrap() {
            Filmed::Painting => {}
            Filmed::Shot { frames, image } => shots.push((frames, image.wait().unwrap())),
            Filmed::Ended => return shots,
        }
    }
}

#[test]
fn filming_on_the_canvas_ends_with_the_picture_and_keeps_recording() {
    let mut studio = studio();
    studio.start_journal(false);
    paint_dry_and_paint_over(&mut studio);
    let drawn = picture(&studio);
    let brush = studio.sync_brush();
    let before = studio.begin_export_work().wait().unwrap();
    let journal = before.journal.clone().expect("作品に記録が入っていない");
    let outline = journal::outline(&journal).unwrap();

    let pace = Pace::Speed(2);
    let mut filming = studio.begin_filming(journal.clone(), pace, false).unwrap();
    let shots = film_all(&mut studio, &mut filming);
    assert_eq!(filming.done(), filming.total());
    assert_ne!(shots[0].1, drawn, "白紙から始まっていない");
    assert!(
        shots.last().unwrap().1 == drawn,
        "最後のコマが描いた絵と違う"
    );
    let frames: u32 = shots.iter().map(|(frames, _)| frames).sum();
    let planned = outline.plan(pace, false).video_secs();
    assert!(
        u64::from(frames).div_ceil(30).abs_diff(planned) <= 1,
        "{frames} コマ、予定 {planned} 秒"
    );

    studio.end_filming(filming, before).unwrap();
    assert!(picture(&studio) == drawn, "撮った後に絵が変わった");
    assert_eq!(studio.sync_brush(), brush);
    assert!(!studio.can_undo());
    paint_row(&mut studio, 400.0);
    let continued = studio.begin_export_work().wait().unwrap().journal.unwrap();
    assert!(
        continued.starts_with(&journal[..journal.len() - 64]),
        "記録が続きになっていない"
    );
    assert_same_picture(
        &replayed_picture(&studio),
        &picture(&studio),
        "撮った後に描き足した絵",
    );
}

#[test]
fn filming_stopped_halfway_gives_the_picture_back() {
    let mut studio = studio();
    studio.start_journal(false);
    paint_dry_and_paint_over(&mut studio);
    let drawn = picture(&studio);
    let before = studio.begin_export_work().wait().unwrap();
    let journal = before.journal.clone().unwrap();
    let mut filming = studio
        .begin_filming(journal, Pace::Speed(10), true)
        .unwrap();
    for _ in 0..4 {
        studio.film(&mut filming, 5).unwrap();
    }
    assert!(picture(&studio) != drawn, "まだ途中のはず");
    studio.end_filming(filming, before).unwrap();
    assert!(picture(&studio) == drawn);
}

#[test]
fn record_from_an_opened_work_is_not_put_in_the_work() {
    let mut studio = studio();
    studio.start_journal(true);
    paint(&mut studio);
    assert_eq!(studio.begin_export_work().wait().unwrap().journal, None);
}

fn read(buffer: &gpu::wgpu::Buffer) -> Vec<u8> {
    buffer.map_async(gpu::wgpu::MapMode::Read, .., |mapped| mapped.unwrap());
    test_engine::test_gpu()
        .device
        .poll(gpu::wgpu::PollType::wait_indefinitely())
        .unwrap();
    buffer.get_mapped_range(..).to_vec()
}

#[test]
fn copied_work_is_the_same_as_saved_work() {
    let mut studio = studio();
    paint(&mut studio);
    studio.dry(DryAction::Bake);
    studio.merge_dried_layers(0);
    paint(&mut studio);
    studio.dry(DryAction::Bake);
    draw_line(&mut studio, ActiveLayer::Pen, &[FROM, TO], 1.0);
    studio.select_layer(ActiveLayer::Wet);
    paint(&mut studio);

    let mut saved = studio.begin_export_work().wait().unwrap();
    saved.journal = None;
    let copy = studio.copy_work();
    let mut copied = copy.head.encode(None).unwrap();
    for blob in &copy.blobs {
        copied.extend(read(blob));
    }
    assert!(copied == work::encode(&saved).unwrap());
    assert_eq!(
        studio.work_bytes(),
        copied.len() - copy.head.encode(None).unwrap().len()
    );
}

#[test]
fn flowing_paint_outdates_the_draft() {
    let still_flowing = |studio: &mut Studio| {
        studio.document_mut().draft_started();
        let frame = Frame {
            params: *studio.params(),
            splats: Vec::new(),
            sim_steps: 1,
            line_target: None,
            view: ViewUniform::default(),
            brush: BrushFrame::default(),
        };
        studio.step(Some(&frame), None);
        studio.document_mut().next_draft_step(0, false);
        studio.document_mut().next_draft_step(0, true)
    };
    let mut studio = studio();
    assert_eq!(still_flowing(&mut studio), None, "白紙は変わらない");
    paint(&mut studio);
    assert_eq!(still_flowing(&mut studio), Some(DraftStep::Save));
    studio.dry(DryAction::Bake);
    assert_eq!(still_flowing(&mut studio), None, "乾いた絵は変わらない");
}
