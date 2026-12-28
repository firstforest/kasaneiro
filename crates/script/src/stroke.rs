use crate::motion;
use brush::load::PIGMENT_MAX;
use canvas::CanvasSpec;
use params::{BRUSH_RADIUS_MAX, LINE_RADIUS_MAX, LINE_RADIUS_MIN, PEN_RADIUS_MIN};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;

pub(crate) const BRUSH_RADII: RangeInclusive<f32> = 1.0..=BRUSH_RADIUS_MAX;
const MAX_WATER: f32 = 1.0;
const DEFAULT_SPEED: f32 = 600.0;
const SPEEDS: RangeInclusive<f32> = 1.0..=20_000.0;
const COORDINATES: RangeInclusive<f32> = -10_000.0..=10_000.0;

fn default_speed() -> f32 {
    DEFAULT_SPEED
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(from = "PointForm")]
pub struct Point {
    pos: [f32; 2],
    pressure: f32,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PointForm {
    Position([f32; 2]),
    Pressed([f32; 3]),
}

impl From<PointForm> for Point {
    fn from(form: PointForm) -> Self {
        match form {
            PointForm::Position(pos) => Point::new(pos, 1.0),
            PointForm::Pressed([x, y, pressure]) => Point::new([x, y], pressure),
        }
    }
}

impl Point {
    pub(crate) fn new(pos: [f32; 2], pressure: f32) -> Self {
        Self { pos, pressure }
    }

    pub fn pos(&self) -> [f32; 2] {
        self.pos
    }

    pub fn pressure(&self) -> f32 {
        self.pressure
    }

    fn is_on(&self, canvas: CanvasSpec) -> bool {
        let [x, y] = self.pos;
        (0.0..=canvas.width as f32).contains(&x) && (0.0..=canvas.height as f32).contains(&y)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stroke {
    radius: f32,
    path: Vec<Point>,
    #[serde(default = "default_speed")]
    speed: f32,
}

impl Stroke {
    pub fn radius(&self) -> f32 {
        self.radius
    }

    pub fn points_per_tick(&self) -> Vec<Vec<Point>> {
        motion::points_per_tick(&self.path, self.speed)
    }

    pub fn travel_fraction_per_tick(&self) -> Vec<f32> {
        motion::travel_fraction_per_tick(&self.points_per_tick(), self.speed)
    }

    pub fn turns_per_tick(&self) -> Vec<Vec<Point>> {
        motion::only_turns(self.points_per_tick())
    }

    pub(crate) fn check(
        &self,
        canvas: CanvasSpec,
        radii: RangeInclusive<f32>,
    ) -> Result<(), String> {
        if !radii.contains(&self.radius) {
            return Err(format!(
                "太さ(radius)は {}〜{} です({})",
                radii.start(),
                radii.end(),
                self.radius
            ));
        }
        if self.path.is_empty() {
            return Err("通る点がありません(path)".to_owned());
        }
        if self.path.iter().any(|p| !(0.0..=1.0).contains(&p.pressure)) {
            return Err("筆圧(点の3つ目の数)は 0〜1 です".to_owned());
        }
        if self
            .path
            .iter()
            .any(|p| p.pos.iter().any(|v| !COORDINATES.contains(v)))
        {
            return Err(format!(
                "点の位置は {}〜{} です",
                COORDINATES.start(),
                COORDINATES.end()
            ));
        }
        if let Some(start) = self.path.first()
            && !start.is_on(canvas)
        {
            let [x, y] = start.pos;
            return Err(format!(
                "描き始め({x}, {y})が紙の外です。紙は {} × {} です",
                canvas.width, canvas.height
            ));
        }
        if !SPEEDS.contains(&self.speed) {
            return Err(format!(
                "速さ(speed)は {}〜{} です({})",
                SPEEDS.start(),
                SPEEDS.end(),
                self.speed
            ));
        }
        Ok(())
    }

    pub(crate) fn scaled(&self, scale: f32) -> Self {
        Self {
            radius: self.radius * scale,
            path: self
                .path
                .iter()
                .map(|p| Point::new(p.pos.map(|v| v * scale), p.pressure))
                .collect(),
            speed: self.speed * scale,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paint {
    radius: f32,
    path: Vec<Point>,
    #[serde(default = "default_speed")]
    speed: f32,
    #[serde(default)]
    colors: Option<BTreeMap<String, f32>>,
    #[serde(default)]
    water: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dip {
    pub water: f32,
    pub pigment: [f32; 4],
}

impl Paint {
    pub fn stroke(&self) -> Stroke {
        Stroke {
            radius: self.radius,
            path: self.path.clone(),
            speed: self.speed,
        }
    }

    pub fn dip(&self, palette: &[String; 4]) -> Option<Dip> {
        if self.colors.is_none() && self.water.is_none() {
            return None;
        }
        let amount = |name| self.colors.as_ref()?.get(name).copied();
        Some(Dip {
            water: self.water.unwrap_or(MAX_WATER),
            pigment: std::array::from_fn(|slot| amount(&palette[slot]).unwrap_or(0.0)),
        })
    }

    pub(crate) fn check(
        &self,
        canvas: CanvasSpec,
        palette: Option<&[String; 4]>,
    ) -> Result<(), String> {
        self.stroke().check(canvas, BRUSH_RADII)?;
        if let Some(water) = self.water
            && !(0.0..=MAX_WATER).contains(&water)
        {
            return Err(format!("筆の水(water)は 0〜1 です({water})"));
        }
        let Some(colors) = &self.colors else {
            return Ok(());
        };
        for (name, amount) in colors {
            if !palette.is_some_and(|names| names.contains(name)) {
                return Err(format!("「{name}」がパレットにありません"));
            }
            if !(0.0..=PIGMENT_MAX).contains(amount) {
                return Err(format!("「{name}」の量は 0〜{PIGMENT_MAX} です({amount})"));
            }
        }
        Ok(())
    }

    pub(crate) fn scaled(&self, scale: f32) -> Self {
        let Stroke {
            radius,
            path,
            speed,
        } = self.stroke().scaled(scale);
        Self {
            radius,
            path,
            speed,
            colors: self.colors.clone(),
            water: self.water,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineKind {
    Pencil,
    Pen,
    Highlight,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    kind: LineKind,
    #[serde(default)]
    eraser: bool,
    radius: f32,
    path: Vec<Point>,
    #[serde(default = "default_speed")]
    speed: f32,
}

impl Line {
    pub fn kind(&self) -> LineKind {
        self.kind
    }

    pub fn eraser(&self) -> bool {
        self.eraser
    }

    pub fn stroke(&self) -> Stroke {
        Stroke {
            radius: self.radius,
            path: self.path.clone(),
            speed: self.speed,
        }
    }

    pub(crate) fn check(&self, canvas: CanvasSpec) -> Result<(), String> {
        let thinnest = match (self.kind, self.eraser) {
            (LineKind::Pen, false) => PEN_RADIUS_MIN,
            _ => LINE_RADIUS_MIN,
        };
        self.stroke().check(canvas, thinnest..=LINE_RADIUS_MAX)
    }

    pub(crate) fn scaled(&self, scale: f32) -> Self {
        let Stroke {
            radius,
            path,
            speed,
        } = self.stroke().scaled(scale);
        Self {
            radius,
            path,
            speed,
            ..*self
        }
    }
}
