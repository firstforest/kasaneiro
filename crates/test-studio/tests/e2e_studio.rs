use brush::WetStroke;
use brush::load::{BrushFrame, BrushLoad, PIGMENT_MAX, TAKE_DOSE};
use cue::DryAction;
use gpu::{Frame, MAX_SPLATS, ViewUniform};
use lineart::{LineLayer, LineStroke};
use studio::{Event, GpuHandles, Settings, Studio, Surface};
use tool::ActiveLayer;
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
    studio.begin_stroke([100.0, y], 1.0);
    let mut stroke = WetStroke::default();
    stroke.begin();
    for i in 0..=30 {
        let pos = [100.0 + 10.0 * i as f32, y];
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
