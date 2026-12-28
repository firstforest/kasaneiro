use crate::Point;

pub const TICKS_PER_SEC: f32 = 60.0;

const CURVE_SEGMENTS: usize = 16;

/// 刻みの間に進む分も曲線の上から取る。刻みごとに1点だと、速いストロークの曲線が角ばる
const POINT_GAP: f32 = 1.0;

/// 直線で進んだときの位置と筆圧が、これより外れない間は点を省く
const POS_TOLERANCE: f32 = 0.25;
const PRESSURE_TOLERANCE: f32 = 0.02;

pub(crate) fn points_per_tick(path: &[Point], speed: f32) -> Vec<Vec<Point>> {
    let step = speed / TICKS_PER_SEC;
    let per_tick = (step / POINT_GAP).ceil().max(1.0) as usize;
    let mut ticks: Vec<Vec<Point>> = Vec::new();
    for section in sections_split_at_repeated_points(path) {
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

pub(crate) fn travel_fraction_per_tick(ticks: &[Vec<Point>], speed: f32) -> Vec<f32> {
    let mut last: Option<Point> = None;
    ticks
        .iter()
        .map(|tick| {
            let points = || last.iter().chain(tick);
            let length: f32 = points()
                .zip(points().skip(1))
                .map(|(a, b)| distance(*a, *b))
                .sum();
            let progress = last.map_or(1.0, |_| (length * TICKS_PER_SEC / speed).min(1.0));
            last = tick.last().copied();
            progress
        })
        .collect()
}

/// 水彩の筆は、点を細かく渡すほど濃く塗り、早く使い切る。動きを保つのに要る点だけを残す
pub(crate) fn only_turns(ticks: Vec<Vec<Point>>) -> Vec<Vec<Point>> {
    let mut last = None;
    ticks
        .into_iter()
        .map(|tick| {
            let from = last;
            last = tick.last().copied();
            without_steady_points(from, &tick)
        })
        .collect()
}

fn without_steady_points(from: Option<Point>, tick: &[Point]) -> Vec<Point> {
    let points: Vec<Point> = from.into_iter().chain(tick.iter().copied()).collect();
    let mut kept = Vec::new();
    let mut start = 0;
    for end in 1..points.len() {
        if !is_steady(&points[start..=end]) {
            start = end - 1;
            kept.push(points[start]);
        }
    }
    kept.extend(points.last());
    kept
}

fn is_steady(points: &[Point]) -> bool {
    let (first, last) = (points[0], points[points.len() - 1]);
    let steps = || points.windows(2).map(|pair| distance(pair[0], pair[1]));
    let length = steps().sum::<f32>().max(f32::MIN_POSITIVE);
    let mut travelled = 0.0;
    steps().zip(&points[1..]).all(|(step, point)| {
        travelled += step;
        let straight = between(first, last, travelled / length);
        distance(*point, straight) <= POS_TOLERANCE
            && (point.pressure() - straight.pressure()).abs() <= PRESSURE_TOLERANCE
    })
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

fn sections_split_at_repeated_points(path: &[Point]) -> impl Iterator<Item = &[Point]> {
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
        assert!(only_turns(ticks).iter().all(|t| t.len() == 1));
    }

    #[test]
    fn fast_stroke_keeps_its_turn_and_pressure_peak() {
        let there_and_back = [
            [100.0, 100.0, 1.0],
            [430.0, 100.0, 1.0],
            [100.0, 100.0, 1.0],
        ];
        let thick_middle = [
            [100.0, 400.0, 0.0],
            [150.0, 400.0, 1.0],
            [200.0, 400.0, 0.0],
        ];
        for speed in [1500.0, 6000.0, 20000.0] {
            let turns = |points| only_turns(points_per_tick(&path(points), speed));
            let peak = |points, value: fn(&Point) -> f32| {
                turns(points)
                    .iter()
                    .flatten()
                    .map(value)
                    .fold(0.0, f32::max)
            };
            let farthest = peak(&there_and_back, |p| p.pos()[0]);
            assert!(farthest > 428.0, "速さ {speed}: {farthest}");
            let thickest = peak(&thick_middle, |p| p.pressure());
            assert!(thickest > 0.95, "速さ {speed}: {thickest}");
        }
    }

    #[test]
    fn last_tick_goes_only_the_remaining_way() {
        let ticks = points_per_tick(&path(&[[0.0, 0.0, 1.0], [250.0, 0.0, 1.0]]), 6000.0);
        let progress = travel_fraction_per_tick(&ticks, 6000.0);
        for (progress, expected) in progress.iter().zip([1.0, 1.0, 1.0, 0.5]) {
            assert!(
                (progress - expected).abs() < 0.01,
                "{progress} / {expected}"
            );
        }
        assert_eq!(progress.len(), 4);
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
