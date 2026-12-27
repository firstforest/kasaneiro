mod common;

use brush::load::BrushFrame;
use draw::{Performer, Picture, perform};
use kasaneiro::gpu::journal_replay::Replay;
use kasaneiro::gpu::{Frame, ViewUniform};
use params::SimParams;
use script::Script;
use studio::{GpuHandles, Settings, Studio};

const STROKE_CENTER: [u32; 2] = [128, 64];
const PEN_LINE: [u32; 2] = [128, 160];
const UNTOUCHED: [u32; 2] = [20, 230];

const PAINT_ERASE_AND_LINE: &str = r#"
    {"palette": ["ハンザイエロー", "キナクリドンマゼンタ", "ウルトラマリンブルー", "インディゴ"]},
    {"paint": {"radius": 60, "colors": {"ウルトラマリンブルー": 2}, "path": [[40, 128], [472, 128]]}},
    {"picture": "塗る"},
    {"erase": {"radius": 30, "path": [[256, 128]]}},
    {"picture": "消す"},
    {"dry": "bake"},
    {"line": {"kind": "pen", "radius": 6, "path": [[100, 320], [412, 320]]}}
"#;

fn gpu() -> GpuHandles {
    let gpu = common::render_state();
    GpuHandles {
        device: gpu.device.clone(),
        queue: gpu.queue.clone(),
        target_format: gpu.target_format,
        shader_dir: store::assets::shader_dir(),
    }
}

fn draw_half_size(steps: &str) -> (Performer, Result<Vec<(String, Picture)>, String>) {
    let json = format!(r#"{{"canvas": "正方形 512", "steps": [{steps}]}}"#);
    let script: Script = serde_json::from_str(&json).expect("台本");
    script.check().expect("台本の中身");
    let mut performer = Performer::new(gpu(), script.draft_canvas().unwrap()).unwrap();
    let mut pictures = Vec::new();
    let performed = perform(
        &mut performer,
        &script.draft_steps(),
        |name, picture| {
            pictures.push((name.to_owned(), picture));
            Ok(())
        },
        |_| {},
    );
    (performer, performed.map(|()| pictures))
}

fn color(picture: &Picture, [x, y]: [u32; 2]) -> [i32; 3] {
    let at = ((y * picture.spec.render_width + x) * 4) as usize;
    [0, 1, 2].map(|c| i32::from(picture.rgba[at + c]))
}

fn difference(a: [i32; 3], b: [i32; 3]) -> i32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum()
}

#[test]
fn script_paints_erases_and_draws_lines() {
    let (mut performer, pictures) = draw_half_size(PAINT_ERASE_AND_LINE);
    let pictures = pictures.unwrap();
    let finished = performer.picture().unwrap();
    let names: Vec<&str> = pictures.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["塗る", "消す"]);
    let (painted, erased) = (&pictures[0].1, &pictures[1].1);

    let paper = color(painted, UNTOUCHED);
    let blue = color(painted, STROKE_CENTER);
    assert!(
        difference(blue, paper) > 60 && blue[2] > blue[0],
        "青く塗れていない: {blue:?} / 紙 {paper:?}"
    );
    assert!(
        difference(color(erased, STROKE_CENTER), paper) < 12,
        "紙の白まで消えていない: {:?}",
        color(erased, STROKE_CENTER)
    );
    assert!(difference(color(erased, PEN_LINE), paper) < 12);
    let ink: i32 = color(&finished, PEN_LINE).iter().sum();
    assert!(
        ink + 200 < paper.iter().sum(),
        "ペンの線が引けていない: {ink}"
    );
    assert_eq!(performer.studio().dried_layers().len(), 1);
}

#[test]
fn pen_line_reaches_the_corner() {
    let v = r#"{"line": {"kind": "pen", "radius": 4, "speed": 1500,
        "path": [[100, 100], [206, 400], [206, 400], [300, 100]]}}"#;
    let (mut performer, performed) = draw_half_size(v);
    performed.unwrap();
    let picture = performer.picture().unwrap();
    let paper = color(&picture, UNTOUCHED);
    let ink = difference(color(&picture, [103, 200]), paper);
    assert!(ink > 200, "角まで線が届いていない: {ink}");
    let saved = performer.studio().params().pen_smooth;
    assert_eq!(saved, SimParams::default().pen_smooth);
}

#[test]
fn fast_thin_brush_fades_without_steps() {
    for (radius, speed) in [(4, 6000), (6, 3000), (8, 12000)] {
        let line = format!(
            r#"{{"palette": ["ハンザイエロー", "キナクリドンマゼンタ", "ウルトラマリンブルー", "インディゴ"]}},
            {{"paint": {{"radius": {radius}, "speed": {speed}, "colors": {{"ウルトラマリンブルー": 3}},
                "path": [[56, 256], [480, 256]]}}}}"#
        );
        let (mut performer, performed) = draw_half_size(&line);
        performed.unwrap();
        let picture = performer.picture().unwrap();
        let paper = color(&picture, UNTOUCHED);
        let depths: Vec<i32> = (30..238)
            .map(|x| difference(color(&picture, [x, 128]), paper))
            .collect();
        let mut faintest = i32::MAX;
        for &depth in &depths {
            faintest = faintest.min(depth);
            assert!(
                depth * 100 < faintest * 115 + 500,
                "半径 {radius}・速さ {speed} で、薄れたあとに濃く戻る: {depths:?}"
            );
        }
        assert!(faintest > 20, "線が途切れる: {depths:?}");
    }
}

#[test]
fn fast_brush_follows_the_circle() {
    let on_circle = |i: usize| {
        let (y, x) = (i as f32 * std::f32::consts::TAU / 32.0).sin_cos();
        [256.0 + 160.0 * x, 256.0 + 160.0 * y]
    };
    let path: Vec<[f32; 2]> = (0..=32).map(on_circle).collect();
    let steps = format!(
        r#"{{"palette": ["ハンザイエロー", "キナクリドンマゼンタ", "ウルトラマリンブルー", "インディゴ"]}},
        {{"paint": {{"radius": 12, "speed": 12000, "colors": {{"ウルトラマリンブルー": 4}}, "path": {path:?}}}}}"#
    );
    let (mut performer, performed) = draw_half_size(&steps);
    performed.unwrap();
    let picture = performer.picture().unwrap();
    let paper = color(&picture, UNTOUCHED);
    let depths: Vec<i32> = (0..32)
        .map(|i| on_circle(i).map(|v| (v / 2.0) as u32))
        .map(|at| difference(color(&picture, at), paper))
        .collect();
    assert!(depths.iter().all(|d| *d > 20), "円から外れる: {depths:?}");
}

#[test]
fn next_stroke_continues_with_used_brush() {
    let path = |y: u32| format!(r#""radius": 20, "path": [[60, {y}], [450, {y}]]"#);
    let steps = format!(
        r#"{{"palette": ["ハンザイエロー", "キナクリドンマゼンタ", "ウルトラマリンブルー", "インディゴ"]}},
        {{"paint": {{"colors": {{"ウルトラマリンブルー": 2}}, {}}}}},
        {{"paint": {{{}}}}},
        {{"paint": {{"colors": {{"ウルトラマリンブルー": 2}}, {}}}}},
        {{"paint": {{"water": 1, {}}}}}"#,
        path(80),
        path(200),
        path(320),
        path(440)
    );
    let (mut performer, performed) = draw_half_size(&steps);
    performed.unwrap();
    let picture = performer.picture().unwrap();
    let paper = color(&picture, [128, 5]);
    let depth = |y| difference(color(&picture, [60, y]), paper);
    let (fresh, used, dipped_again, water) = (depth(40), depth(100), depth(160), depth(220));
    assert!(
        fresh.min(dipped_again) > used + 30 && used > water + 30,
        "色を取った筆 {fresh}・続きの筆 {used}・取り直した筆 {dipped_again}・水だけの筆 {water}"
    );
}

#[test]
fn saved_work_and_journal_give_the_same_picture() {
    let (mut performer, performed) = draw_half_size(PAINT_ERASE_AND_LINE);
    performed.unwrap();
    let finished = performer.picture().unwrap();

    let bytes = work::encode(&performer.work().unwrap()).unwrap();
    let mut opened = Studio::new(gpu(), Settings::default());
    opened.import_work(work::decode(&bytes).unwrap()).unwrap();
    let still = Frame {
        params: *opened.params(),
        splats: Vec::new(),
        sim_steps: 0,
        line_target: None,
        view: ViewUniform::default(),
        brush: BrushFrame::default(),
    };
    opened.step(Some(&still), None);
    let image = opened.begin_export_image().unwrap().wait().unwrap();
    let largest = image
        .iter()
        .zip(&finished.rgba)
        .map(|(a, b)| a.abs_diff(*b));
    assert_eq!(largest.max(), Some(0), "開いた作品が違って見える");

    let journal = performer.studio().journal_bytes().expect("制作過程の記録");
    let GpuHandles {
        device,
        queue,
        target_format,
        shader_dir,
    } = gpu();
    let (mut replay, mut canvas) =
        Replay::start(&journal, device, queue, target_format, shader_dir, None).unwrap();
    replay.run(&mut canvas).unwrap();
    assert!(
        canvas.export_image().unwrap().rgba == finished.rgba,
        "記録を流し直した絵が違う"
    );
}

#[test]
fn impossible_step_stops_with_its_number() {
    let (_, performed) = draw_half_size(r#"{"wait": 0}, {"dry": "bake"}"#);
    let error = performed.err().expect("空の水彩を乾かせた");
    assert!(error.contains("2番目") && error.contains("空"), "{error}");
}
