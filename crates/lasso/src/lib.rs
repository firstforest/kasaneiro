use geom::Vec2;

/// flood.wgsl は画素ごとに全部の辺を見るので、頂点を増やすと重くなる
pub const MAX_OUTLINE: usize = 512;
const MIN_STEP: f32 = 1.0;
const TOLERANCE: f32 = 0.25;

#[derive(Clone, Debug, PartialEq)]
pub struct Lasso {
    points: Vec<Vec2>,
}

impl Lasso {
    pub fn start(at: Vec2) -> Self {
        Self { points: vec![at] }
    }

    pub fn extend(&mut self, to: Vec2) {
        if self.points[self.points.len() - 1].distance(to) >= MIN_STEP {
            self.points.push(to);
        }
    }

    pub fn points(&self) -> &[Vec2] {
        &self.points
    }

    /// 外接矩形で測ると、斜めの直線が太く見える
    pub fn is_thinner_than(&self, width: f32) -> bool {
        let start = self.points[0];
        let farthest = self.points.iter().fold(start, |far, &p| {
            if p.distance(start) > far.distance(start) {
                p
            } else {
                far
            }
        });
        if farthest == start || self.outline().len() < 3 {
            return true;
        }
        let along = (farthest - start).normalized();
        let (lowest, highest) = self
            .points
            .iter()
            .map(|&p| along.x * (p.y - start.y) - along.y * (p.x - start.x))
            .fold((0.0_f32, 0.0_f32), |(lo, hi), d| (lo.min(d), hi.max(d)));
        highest - lowest < width
    }

    pub fn outline(&self) -> Vec<Vec2> {
        let mut tolerance = TOLERANCE;
        loop {
            let outline = simplified(&self.points, tolerance);
            if outline.len() <= MAX_OUTLINE {
                return outline;
            }
            tolerance *= 2.0;
        }
    }
}

/// Douglas–Peucker。長い線でも積み上がらないよう再帰にしない
fn simplified(points: &[Vec2], tolerance: f32) -> Vec<Vec2> {
    let last = points.len() - 1;
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[last] = true;
    let mut spans = vec![(0, last)];
    while let Some((from, to)) = spans.pop() {
        let farthest = (from + 1..to)
            .map(|i| {
                (
                    i,
                    distance_to_segment(points[i], points[from], points[to]),
                )
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, distance)) = farthest
            && distance > tolerance
        {
            keep[i] = true;
            spans.extend([(from, i), (i, to)]);
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(&p, kept)| kept.then_some(p))
        .collect()
}

fn distance_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let (ab, ap) = (b - a, p - a);
    let length_squared = ab.x * ab.x + ab.y * ab.y;
    if length_squared == 0.0 {
        return ap.length();
    }
    let t = ((ap.x * ab.x + ap.y * ab.y) / length_squared).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use geom::vec2;

    fn drawn(points: impl IntoIterator<Item = Vec2>) -> Lasso {
        let mut points = points.into_iter();
        let mut lasso = Lasso::start(points.next().unwrap());
        points.for_each(|p| lasso.extend(p));
        lasso
    }

    #[test]
    fn straight_sides_keep_only_corners() {
        let side = |from: Vec2, to: Vec2| (0..50).map(move |i| from + (to - from) * (i as f32 / 50.0));
        let corners = [vec2(0.0, 0.0), vec2(100.0, 0.0), vec2(100.0, 80.0)];
        let lasso = drawn(
            side(corners[0], corners[1])
                .chain(side(corners[1], corners[2]))
                .chain([corners[2]]),
        );
        assert_eq!(lasso.outline(), corners);
    }

    #[test]
    fn long_wobbly_loop_fits_the_limit() {
        let lasso = drawn((0..20000).map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 20000.0;
            let r = 1500.0 + 40.0 * (a * 900.0).sin();
            vec2(r * a.cos(), r * a.sin())
        }));
        let outline = lasso.outline();
        assert!((3..=MAX_OUTLINE).contains(&outline.len()), "{}", outline.len());
    }

    #[test]
    fn tap_and_straight_line_enclose_nothing() {
        assert!(drawn([vec2(5.0, 5.0)]).is_thinner_than(1.0));
        for direction in [vec2(4.0, 0.0), vec2(0.0, 4.0), vec2(4.0, 3.0)] {
            let line = (0..20).map(|i| direction * i as f32);
            assert!(drawn(line.clone()).is_thinner_than(1.0), "{direction:?}");
            let there_and_back = line.clone().chain(line.rev());
            assert!(drawn(there_and_back).is_thinner_than(1.0), "{direction:?}");
        }
    }

    #[test]
    fn closed_shapes_are_as_wide_as_they_look() {
        let triangle = [vec2(0.0, 0.0), vec2(20.0, 0.0), vec2(0.0, 20.0)];
        assert!(!drawn(triangle).is_thinner_than(10.0));
        let eight = (0..=100).map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 100.0;
            vec2(60.0 * a.sin(), 30.0 * (2.0 * a).sin())
        });
        assert!(!drawn(eight).is_thinner_than(30.0));
    }
}
