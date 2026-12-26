use crate::Point;

pub const TICKS_PER_SEC: f32 = 60.0;

const CURVE_SEGMENTS: usize = 16;

/// 刻みの間に進む分も曲線の上から取る。刻みごとに1点だと、速いストロークの曲線が角ばる
const POINT_GAP: f32 = 1.0;

/// 曲線からこれだけ外れるまでは、直線で進む
const STRAIGHT_TOLERANCE: f32 = 0.25;

pub(crate) fn points_per_tick(path: &[Point], speed: f32) -> Vec<Vec<Point>> {
    let step = speed / TICKS_PER_SEC;
    let per_tick = (step / POINT_GAP).ceil().max(1.0) as usize;
    let mut ticks: Vec<Vec<Point>> = Vec::new();
    for section in sections_between_corners(path) {
        let points = evenly_spaced(&smooth_curve(section), step / per_tick as f32);
        let Some((first, rest)) = points.split_first() else {
            continue;
        };
        if ticks.last().and_then(|tick| tick.last()) != Some(first) {
            ticks.push(vec![*first]);
        }
        ticks.extend(rest.chunks(per_tick).map(<[Point]>::to_vec));
    }
    ticks
}

/// 水彩の筆は、点を細かく渡すほど濃く塗り、早く使い切る。曲がりを保つのに要る点だけを残す
pub(crate) fn only_bends(ticks: Vec<Vec<Point>>) -> Vec<Vec<Point>> {
    let mut from = None;
    let mut bends_in = |tick: Vec<Point>| {
        let mut kept: Vec<Point> = Vec::new();
        let mut skipped = 0;
        for i in 0..tick.len() {
            let start = kept.last().copied().or(from);
            let strays = start.is_some_and(|start| {
                tick[skipped..i]
                    .iter()
                    .any(|p| distance_from_line(*p, start, tick[i]) > STRAIGHT_TOLERANCE)
            });
            if strays {
                kept.push(tick[i - 1]);
                skipped = i;
            }
        }
        kept.extend(tick.last());
        from = kept.last().copied();
        kept
    };
    ticks.into_iter().map(&mut bends_in).collect()
}

fn distance_from_line(p: Point, a: Point, b: Point) -> f32 {
    let ([px, py], [ax, ay], [bx, by]) = (p.pos(), a.pos(), b.pos());
    let (dx, dy) = (bx - ax, by - ay);
    let length = dx.hypot(dy);
    if length < 1e-3 {
        return distance(p, a);
    }
    ((px - ax) * dy - (py - ay) * dx).abs() / length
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
    if let [_, .., end] = curve {
        // 端数の誤差で終点の手前に残った点は、1刻み余らせるので終点に置き換える
        if points.len() > 1
            && points
                .last()
                .is_some_and(|p| distance(*p, *end) < step * 0.01)
        {
            points.pop();
        }
        points.push(*end);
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

    fn point_per_tick(path: &[Point], speed: f32) -> Vec<Point> {
        let ticks = points_per_tick(path, speed);
        ticks.iter().filter_map(|t| t.last().copied()).collect()
    }

    #[test]
    fn straight_stroke_needs_one_point_per_tick() {
        let ticks = points_per_tick(&path(&[[0.0, 5.0, 0.0], [700.0, 90.0, 1.0]]), 6000.0);
        assert!(ticks.iter().skip(1).all(|t| t.len() > 1));
        assert!(only_bends(ticks).iter().all(|t| t.len() == 1));
    }

    #[test]
    fn straight_stroke_advances_advances_at_speed() {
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
