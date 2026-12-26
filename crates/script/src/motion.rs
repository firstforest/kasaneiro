use crate::Point;

pub const TICKS_PER_SEC: f32 = 60.0;

const CURVE_SEGMENTS: usize = 16;

pub(crate) fn point_per_tick(path: &[Point], speed: f32) -> Vec<Point> {
    let step = speed / TICKS_PER_SEC;
    let mut points: Vec<Point> = Vec::new();
    for section in sections_between_corners(path) {
        for point in evenly_spaced(&smooth_curve(section), step) {
            if points.last() != Some(&point) {
                points.push(point);
            }
        }
    }
    points
}

fn evenly_spaced(curve: &[Point], step: f32) -> Vec<Point> {
    let mut points: Vec<Point> = curve.first().copied().into_iter().collect();
    let mut until_next = step;
    for pair in curve.windows(2) {
        let length = distance(pair[0], pair[1]);
        let mut at = until_next;
        while at < length {
            points.push(between(pair[0], pair[1], at / length));
            at += step;
        }
        until_next = at - length;
    }
    if curve.len() > 1 {
        points.extend(curve.last());
    }
    points
}

/// 同じ点を続けて2回書いた所は角にする
fn sections_between_corners(path: &[Point]) -> impl Iterator<Item = &[Point]> {
    path.chunk_by(|a, b| a.pos() != b.pos())
}

fn smooth_curve(points: &[Point]) -> Vec<Point> {
    let Some(&first) = points.first() else {
        return Vec::new();
    };
    let last = points.len() - 1;
    let mut curve = vec![first];
    for i in 0..last {
        let [a, b] = [points[i], points[i + 1]];
        let before = if i == 0 {
            mirrored(a, b)
        } else {
            points[i - 1]
        };
        let after = if i + 1 == last {
            mirrored(b, a)
        } else {
            points[i + 2]
        };
        curve.extend((1..=CURVE_SEGMENTS).map(|k| {
            let t = k as f32 / CURVE_SEGMENTS as f32;
            Point::new(
                centripetal([before, a, b, after].map(|p| p.pos()), t),
                between(a, b, t).pressure(),
            )
        }));
    }
    curve
}

fn mirrored(center: Point, other: Point) -> Point {
    let ([cx, cy], [ox, oy]) = (center.pos(), other.pos());
    Point::new([2.0 * cx - ox, 2.0 * cy - oy], center.pressure())
}

/// centripetal Catmull-Rom。点の間隔が不揃いでも輪や行き過ぎを作らない
fn centripetal([p0, p1, p2, p3]: [[f32; 2]; 4], t: f32) -> [f32; 2] {
    let knot = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]).sqrt().max(1e-3);
    let t1 = knot(p0, p1);
    let t2 = t1 + knot(p1, p2);
    let t3 = t2 + knot(p2, p3);
    let u = t1 + (t2 - t1) * t;
    let mix = |a: [f32; 2], b: [f32; 2], from: f32, to: f32| {
        let k = (u - from) / (to - from);
        [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]
    };
    let (a1, a2, a3) = (
        mix(p0, p1, 0.0, t1),
        mix(p1, p2, t1, t2),
        mix(p2, p3, t2, t3),
    );
    let (b1, b2) = (mix(a1, a2, 0.0, t2), mix(a2, a3, t1, t3));
    mix(b1, b2, t1, t2)
}

pub(crate) fn distance(a: Point, b: Point) -> f32 {
    let ([ax, ay], [bx, by]) = (a.pos(), b.pos());
    (bx - ax).hypot(by - ay)
}

pub(crate) fn between(a: Point, b: Point, t: f32) -> Point {
    let lerp = |from: f32, to: f32| from + (to - from) * t;
    let ([ax, ay], [bx, by]) = (a.pos(), b.pos());
    Point::new(
        [lerp(ax, bx), lerp(ay, by)],
        lerp(a.pressure(), b.pressure()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(points: &[[f32; 3]]) -> Vec<Point> {
        points
            .iter()
            .map(|&[x, y, p]| Point::new([x, y], p))
            .collect()
    }

    #[test]
    fn straight_stroke_advances_at_speed() {
        let points = point_per_tick(&path(&[[0.0, 5.0, 0.0], [100.0, 5.0, 1.0]]), 600.0);
        assert_eq!(points.len(), 11);
        for (i, p) in points.iter().enumerate() {
            let x = 10.0 * i as f32;
            assert!((p.pos()[0] - x).abs() < 0.01 && (p.pos()[1] - 5.0).abs() < 0.01);
            assert!((p.pressure() - x / 100.0).abs() < 0.01);
        }
    }

    #[test]
    fn single_point_is_one_touch() {
        assert_eq!(point_per_tick(&path(&[[3.0, 4.0, 1.0]]), 600.0).len(), 1);
    }

    #[test]
    fn curve_passes_through_points_and_rounds_them() {
        let bend = [[0.0, 0.0, 1.0], [100.0, 0.0, 1.0], [100.0, 100.0, 1.0]];
        let curve = smooth_curve(&path(&bend));
        for [x, y, _] in bend {
            assert!(
                curve
                    .iter()
                    .any(|p| distance(*p, Point::new([x, y], 1.0)) < 0.01)
            );
        }
        assert!(curve.iter().any(|p| p.pos()[1] < -1.0));
    }

    #[test]
    fn doubled_point_keeps_the_corner() {
        let corner = [203.0, 400.0];
        let v = [
            [100.0, 100.0, 1.0],
            [corner[0], corner[1], 1.0],
            [corner[0], corner[1], 1.0],
            [300.0, 100.0, 1.0],
        ];
        for speed in [600.0, 1500.0] {
            let points = point_per_tick(&path(&v), speed);
            let at_corner = points.iter().position(|p| p.pos() == corner);
            let at_corner = at_corner.expect("角の点を通らない");
            let sides = [
                (&points[..=at_corner], path(&v[..2])),
                (&points[at_corner..], path(&v[2..])),
            ];
            for (side, ends) in sides {
                assert!(side.len() > 2);
                for p in side {
                    let detour = distance(ends[0], *p) + distance(*p, ends[1]);
                    assert!(detour - distance(ends[0], ends[1]) < 0.01, "{p:?}");
                }
            }
        }
    }
}
