mod motion;
mod stroke;

pub use motion::TICKS_PER_SEC;
pub use stroke::{Dip, Line, LineKind, Paint, Point, Stroke};

use canvas::{CANVAS_PRESETS, CanvasSpec};
use layers::MAX_LAYERS;
use serde::Deserialize;
use std::collections::BTreeSet;
use stroke::BRUSH_RADII;

const MAX_WAIT_SECS: f32 = 600.0;
const DRAFT_DIVISOR: u32 = 2;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    canvas: String,
    steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Palette([String; 4]),
    Paint(Paint),
    Lift(Stroke),
    Erase(Stroke),
    Absorb(Stroke),
    Line(Line),
    Wait(f32),
    Dry(Drying),
    Picture(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Drying {
    Bake,
    Stop,
    Rewet,
}

impl Script {
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    pub fn canvas(&self) -> Result<CanvasSpec, String> {
        CANVAS_PRESETS
            .iter()
            .find(|preset| preset.name == self.canvas)
            .map(|preset| preset.spec)
            .ok_or_else(|| {
                let names: Vec<&str> = CANVAS_PRESETS.iter().map(|p| p.name).collect();
                format!(
                    "キャンバス「{}」はありません。使えるのは {} です",
                    self.canvas,
                    names.join("・")
                )
            })
    }

    pub fn check(&self) -> Result<(), String> {
        let canvas = self.canvas()?;
        let mut palette: Option<&[String; 4]> = None;
        let mut baked_layers = 0;
        for (number, step) in (1..).zip(&self.steps) {
            let checked = match step {
                Step::Palette(names) => {
                    palette = Some(names);
                    check_palette(names)
                }
                Step::Paint(paint) => paint.check(canvas, palette),
                Step::Lift(stroke) | Step::Erase(stroke) | Step::Absorb(stroke) => {
                    stroke.check(canvas, BRUSH_RADII)
                }
                Step::Line(line) => line.check(canvas),
                Step::Wait(secs) => check_wait(*secs),
                Step::Dry(drying) => {
                    baked_layers += usize::from(*drying == Drying::Bake);
                    check_layers(baked_layers)
                }
                Step::Picture(_) => Ok(()),
            };
            checked.map_err(|e| format!("{number}番目の手順: {e}"))?;
        }
        Ok(())
    }

    /// 縮めても、にじむ距離は縮まない
    pub fn draft_canvas(&self) -> Result<CanvasSpec, String> {
        let full = self.canvas()?;
        let sides = [
            full.width,
            full.height,
            full.render_width,
            full.render_height,
        ];
        let [width, height, render_width, render_height] = sides.map(|side| side / DRAFT_DIVISOR);
        let draft = CanvasSpec {
            width,
            height,
            render_width,
            render_height,
        };
        draft
            .validate()
            .map_err(|_| format!("「{}」は半分の大きさで下描きできません", self.canvas))?;
        Ok(draft)
    }

    #[must_use]
    pub fn draft_steps(&self) -> Vec<Step> {
        let scale = 1.0 / DRAFT_DIVISOR as f32;
        self.steps.iter().map(|step| step.scaled(scale)).collect()
    }
}

impl Step {
    fn scaled(&self, scale: f32) -> Self {
        match self {
            Step::Paint(paint) => Step::Paint(paint.scaled(scale)),
            Step::Lift(stroke) => Step::Lift(stroke.scaled(scale)),
            Step::Erase(stroke) => Step::Erase(stroke.scaled(scale)),
            Step::Absorb(stroke) => Step::Absorb(stroke.scaled(scale)),
            Step::Line(line) => Step::Line(line.scaled(scale)),
            Step::Palette(_) | Step::Wait(_) | Step::Dry(_) | Step::Picture(_) => self.clone(),
        }
    }
}

pub fn wait_ticks(secs: f32) -> u32 {
    (secs * TICKS_PER_SEC).round() as u32
}

fn check_palette(names: &[String; 4]) -> Result<(), String> {
    let distinct: BTreeSet<&String> = names.iter().collect();
    if distinct.len() == names.len() {
        Ok(())
    } else {
        Err("パレットに同じ色が2回出てきます".to_owned())
    }
}

fn check_wait(secs: f32) -> Result<(), String> {
    if (0.0..=MAX_WAIT_SECS).contains(&secs) {
        Ok(())
    } else {
        Err(format!("待つ秒数は 0〜{MAX_WAIT_SECS} です({secs})"))
    }
}

fn check_layers(baked: usize) -> Result<(), String> {
    if baked <= MAX_LAYERS {
        Ok(())
    } else {
        Err(format!("乾いた層は {MAX_LAYERS} 枚までです"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(canvas: &str, steps: &str) -> Result<Script, String> {
        let json = format!(r#"{{"canvas": "{canvas}", "steps": [{steps}]}}"#);
        let script: Script = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        script.check()?;
        Ok(script)
    }

    #[test]
    fn paint_takes_colour_up_to_brush_limit() {
        let paint = |amount: &str| {
            format!(
                r#"{PALETTE}, {{"paint": {{"radius": 4, "colors": {{"黄": {amount}}}, "path": [[0, 0]]}}}}"#
            )
        };
        assert!(script("A6 縦", &paint("12")).is_ok());
        assert!(script("A6 縦", &paint("12.5")).is_err());
    }

    const PALETTE: &str = r#"{"palette": ["黄", "赤", "青", "黒"]}"#;

    #[test]
    fn reads_every_kind_of_step() {
        let steps = format!(
            r#"{PALETTE},
            {{"paint": {{"radius": 40, "colors": {{"黄": 1, "赤": 0.5}}, "path": [[0, 0], [100, 0, 0.5]]}}}},
            {{"paint": {{"radius": 40, "path": [[0, 0]]}}}},
            {{"lift": {{"radius": 4, "path": [[0, 0]]}}}},
            {{"erase": {{"radius": 4, "path": [[0, 0]]}}}},
            {{"absorb": {{"radius": 4, "path": [[0, 0]], "speed": 100}}}},
            {{"line": {{"kind": "pen", "radius": 0.3, "path": [[0, 0], [9, 9]]}}}},
            {{"line": {{"kind": "highlight", "eraser": true, "radius": 2, "path": [[0, 0]]}}}},
            {{"wait": 1.5}}, {{"dry": "bake"}}, {{"dry": "stop"}}, {{"dry": "rewet"}},
            {{"picture": "空"}}"#
        );
        assert_eq!(script("A6 縦", &steps).unwrap().steps().len(), 13);
    }

    #[test]
    fn mistakes_are_reported_with_step_number() {
        let bakes = [r#"{"dry": "bake"}"#; MAX_LAYERS + 1].join(",");
        let mistakes = [
            (r#"{"wait": 1}, {"wait": -1}"#, "2番目"),
            (
                r#"{"lift": {"radius": 0, "path": [[0, 0]]}}"#,
                "1番目の手順: 太さ",
            ),
            (r#"{"lift": {"radius": 4, "path": []}}"#, "点がありません"),
            (r#"{"lift": {"radius": 4, "path": [[0, 0, 1.5]]}}"#, "筆圧"),
            (
                r#"{"lift": {"radius": 4, "path": [[0, 0]], "speed": 0}}"#,
                "速さ",
            ),
            (
                r#"{"lift": {"radius": 4, "path": [[0, 0], [1e10, 0]]}}"#,
                "点の位置",
            ),
            (
                r#"{"paint": {"radius": 4, "colors": {"黄": 1}, "path": [[0, 0]]}}"#,
                "パレット",
            ),
            (
                r#"{"paint": {"radius": 4, "water": 1.5, "path": [[0, 0]]}}"#,
                "水",
            ),
            (
                r#"{"palette": ["黄", "赤", "青", "黒"]}, {"paint": {"radius": 4, "colors": {"黄": 13}, "path": [[0, 0]]}}"#,
                "2番目の手順",
            ),
            (
                r#"{"line": {"kind": "pen", "radius": 65, "path": [[0, 0]]}}"#,
                "0.3〜64",
            ),
            (
                r#"{"line": {"kind": "pen", "eraser": true, "radius": 0.5, "path": [[0, 0]]}}"#,
                "1〜64",
            ),
            (
                r#"{"line": {"kind": "pencil", "radius": 0.5, "path": [[0, 0]]}}"#,
                "1〜64",
            ),
            (r#"{"lift": {"radius": 257, "path": [[0, 0]]}}"#, "1〜256"),
            (r#"{"lift": {"radius": 0.5, "path": [[0, 0]]}}"#, "1〜256"),
            (r#"{"paint": {"radius": 257, "path": [[0, 0]]}}"#, "1〜256"),
            (
                r#"{"erase": {"radius": 4, "path": [[-1, 5], [9, 5]]}}"#,
                "紙は 768 × 1088",
            ),
            (
                r#"{"line": {"kind": "pen", "radius": 4, "path": [[5, 1089], [9, 5]]}}"#,
                "紙は 768 × 1088",
            ),
            (r#"{"palette": ["黄", "黄", "青", "黒"]}"#, "同じ色"),
            (&bakes, "9番目"),
        ];
        for (steps, expected) in mistakes {
            let error = script("A6 縦", steps).expect_err(steps);
            assert!(error.contains(expected), "{steps}: {error}");
        }
        let unknown_color = format!(
            r#"{PALETTE}, {{"paint": {{"radius": 4, "colors": {{"緑": 1}}, "path": [[0, 0]]}}}}"#
        );
        assert!(script("A6 縦", &unknown_color).unwrap_err().contains("緑"));
        assert!(script("A7", "").unwrap_err().contains("A6 縦"));
        let misspelled = r#"{"lift": {"radius": 4, "path": [[0, 0]], "sped": 1}}"#;
        assert!(script("A6 縦", misspelled).unwrap_err().contains("sped"));
    }

    #[test]
    fn strokes_can_leave_the_paper_and_be_as_thick_as_in_the_app() {
        let steps = r#"{"lift": {"radius": 256, "path": [[768, 1088], [-300, 1500], [5, 5]]}},
            {"line": {"kind": "pen", "radius": 64, "path": [[0, 0], [900, 5]]}}"#;
        script("A6 縦", steps).unwrap();
    }

    #[test]
    fn brush_is_dipped_only_when_colors_or_water_are_given() {
        let names = ["黄", "赤", "青", "黒"].map(str::to_owned);
        let dip = |brush: &str| {
            let steps =
                format!(r#"{PALETTE}, {{"paint": {{"radius": 4, "path": [[0, 0]] {brush}}}}}"#);
            let script = script("A6 縦", &steps).unwrap();
            let Step::Paint(paint) = &script.steps()[1] else {
                panic!("塗る手順ではない");
            };
            paint.dip(&names).map(|d| (d.water, d.pigment))
        };
        assert_eq!(dip(""), None);
        assert_eq!(dip(r#", "water": 0.5"#), Some((0.5, [0.0; 4])));
        assert_eq!(
            dip(r#", "colors": {"青": 2}"#),
            Some((1.0, [0.0, 0.0, 2.0, 0.0]))
        );
    }

    #[test]
    fn draft_is_half_size() {
        let full = script(
            "A6 縦",
            r#"{"lift": {"radius": 40, "path": [[100, 200, 0.5]], "speed": 300}}, {"wait": 3}"#,
        )
        .unwrap();
        let draft = full.draft_canvas().unwrap();
        assert_eq!((draft.width, draft.render_height), (384, 816));
        let half = script(
            "A6 縦",
            r#"{"lift": {"radius": 20, "path": [[50, 100, 0.5]], "speed": 150}}, {"wait": 3}"#,
        )
        .unwrap();
        assert_eq!(full.draft_steps(), half.steps());
        assert!(script("A4 縦", "").unwrap().draft_canvas().is_err());
    }
}
