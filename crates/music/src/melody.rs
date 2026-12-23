//! 旋律: 短い動機を8小節の問いと答えに並べ、筆の高さが指す音域へ歩いていく。

use crate::settings::{Chord, MusicSettings};

/// 1小節(6/8)の16分音符の数
pub const BAR: usize = 12;
/// 付点4分音符の拍
pub const BEAT: usize = 6;
/// 問いと答えで一区切りの小節数
const PART: usize = 8;
/// A A B B
pub const TUNE: usize = PART * 4;
/// 1音で進める最大の段数(5度)
const MAX_LEAP: i32 = 4;
/// 動機が中心から離れる最大の段数
const MOTIF_SPAN: i32 = 3;
/// B は A よりこの段数だけ高く歌う
const B_LIFT: f32 = 2.0;
/// 避ける音を弱い所で経過音として通す確率
const PASSING_CHANCE: f32 = 0.35;

/// 種が同じなら同じ列になる乱数(xorshift)
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    /// 0..1
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }

    fn sign(&mut self) -> i32 {
        if self.unit() < 0.5 { -1 } else { 1 }
    }
}

/// 1小節ぶんの動機。繰り返しが同じに聞こえるよう、乱数で決まることも一緒に覚える
#[derive(Clone, Copy)]
pub struct Motif {
    offsets: [i32; BAR],
    gates: [f32; BAR],
    passing: [bool; BAR],
    cuts: [f32; BAR],
}

impl Motif {
    fn new(rng: &mut Rng) -> Self {
        let mut offsets = [0; BAR];
        let mut at: i32 = 0;
        let mut leapt: Option<i32> = None;
        // 8分音符ごとに動かす。間の16分は隣へ寄る
        for i in (0..BAR).step_by(2) {
            if i > 0 {
                let size = match rng.unit() {
                    u if u < 0.10 => 0,
                    u if u < 0.75 => 1,
                    u if u < 0.92 => 2,
                    _ => 3,
                };
                // 跳んだ後は逆向きの隣へ戻る
                let step = match leapt.take() {
                    Some(dir) if rng.unit() < 0.8 => -dir,
                    _ => size * rng.sign(),
                };
                let step = if (at + step).abs() > MOTIF_SPAN {
                    -step
                } else {
                    step
                };
                if step.abs() >= 3 {
                    leapt = Some(step.signum());
                }
                at += step;
            }
            offsets[i] = at;
            offsets[i + 1] = at + rng.sign();
        }
        Self {
            offsets,
            gates: std::array::from_fn(|_| rng.unit()),
            passing: std::array::from_fn(|_| rng.unit() < PASSING_CHANCE),
            cuts: std::array::from_fn(|_| rng.unit()),
        }
    }

    pub fn sounds(&self, step: usize, chance: f32) -> bool {
        self.gates[step] < chance
    }

    pub fn cut(&self, step: usize, chance: f32) -> bool {
        self.cuts[step] < chance
    }
}

/// 句の中の、その小節の役目
#[derive(Clone, Copy)]
pub enum Role {
    /// `lift` は筆の高さに足す段数
    Sing { motif: Motif, lift: f32 },
    /// 主音を避けた長い1音で問いかける
    Question,
    /// 主音で答える
    Answer,
    /// 主音を3度打って曲を閉じる
    Finish,
}

/// A と B の2つの節
pub struct Tune {
    parts: [[Motif; 4]; 2],
}

impl Tune {
    pub fn new(rng: &mut Rng) -> Self {
        Self {
            parts: std::array::from_fn(|_| std::array::from_fn(|_| Motif::new(rng))),
        }
    }

    /// 5・6小節目は1・2小節目を繰り返し、3・7小節目だけ変える
    pub fn role(&self, bar: usize) -> Role {
        let (part, place) = Self::place(bar);
        let motif = match place {
            3 => return Role::Question,
            7 if bar % TUNE == TUNE - 1 => return Role::Finish,
            7 => return Role::Answer,
            0 | 4 => 0,
            1 | 5 => 1,
            2 => 2,
            _ => 3,
        };
        Role::Sing {
            motif: self.parts[part][motif],
            lift: part as f32 * B_LIFT,
        }
    }

    /// (A なら 0・B なら 1, 節の中の何小節目か)
    pub fn place(bar: usize) -> (usize, usize) {
        let bar = bar % TUNE;
        (bar / (PART * 2), bar % PART)
    }

    /// いまの次の節の頭
    pub fn next_part(bar: usize) -> usize {
        if bar % TUNE < PART * 2 { PART * 2 } else { 0 }
    }
}

/// いま歌っている位置(音階の段)
pub struct Walker {
    center: f32,
    last: i32,
}

impl Walker {
    pub fn new() -> Self {
        Self {
            center: 0.0,
            last: 0,
        }
    }

    /// 筆を下ろした高さへ移り、和音の音で始める。`fresh` なら直前と同じ音を避ける
    pub fn land(&mut self, target: f32, fresh: bool, s: &MusicSettings, chord: &Chord) -> i32 {
        let before = self.last;
        self.center = target;
        self.last = nearest(target.round() as i32, s, |d, n| {
            chord.contains(n) && !(fresh && d == before)
        });
        self.last
    }

    /// `weak` な所でだけ、避ける音を経過音として通す
    pub fn walk(
        &mut self,
        target: f32,
        motif: &Motif,
        step: usize,
        weak: bool,
        s: &MusicSettings,
        chord: &Chord,
    ) -> i32 {
        self.center += ((target - self.center) * 0.5).clamp(-2.0, 2.0);
        let goal = self.center.round() as i32 + motif.offsets[step];
        let next = goal.clamp(self.last - MAX_LEAP, self.last + MAX_LEAP);
        self.last = if step.is_multiple_of(BEAT) {
            nearest(next, s, |_, n| chord.contains(n))
        } else if weak && motif.passing[step] {
            next
        } else {
            nearest(next, s, |_, n| {
                chord.contains(n) || !s.gaps.iter().any(|g| same_note(*g, n))
            })
        };
        self.last
    }

    /// 句の途中で筆が離れたときに落ち着く音
    pub fn rest(&mut self, s: &MusicSettings, chord: &Chord) -> i32 {
        self.last = nearest(self.last, s, |_, n| chord.contains(n));
        self.last
    }

    pub fn question(&mut self, s: &MusicSettings, chord: &Chord) -> i32 {
        self.last = nearest(self.last, s, |_, n| chord.contains(n) && !same_note(n, 0.0));
        self.last
    }

    pub fn answer(&mut self, s: &MusicSettings) -> i32 {
        self.last = nearest(self.last, s, |_, n| same_note(n, 0.0));
        self.last
    }
}

/// オクターブ違いも同じ音とみなす
pub fn same_note(a: f32, b: f32) -> bool {
    let d = (a - b).rem_euclid(12.0);
    d.min(12.0 - d) < 0.01
}

/// `ok(段, 根音からの半音数)` を満たす、いちばん近い段
pub fn nearest(degree: i32, s: &MusicSettings, ok: impl Fn(i32, f32) -> bool) -> i32 {
    (0..=s.scale.len() as i32)
        .flat_map(|d| [degree - d, degree + d])
        .find(|d| ok(*d, s.pitch(*d) - s.root))
        .unwrap_or(degree)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motifs_move_mostly_by_step_and_stay_near() {
        let mut rng = Rng::new(7);
        let (mut steps, mut all) = (0, 0);
        for _ in 0..200 {
            let m = Motif::new(&mut rng);
            for w in m.offsets.chunks(2).collect::<Vec<_>>().windows(2) {
                steps += usize::from((w[1][0] - w[0][0]).abs() <= 1);
                all += 1;
                assert!(w[1][0].abs() <= MOTIF_SPAN);
            }
        }
        let ratio = steps as f32 / all as f32;
        assert!((0.65..0.9).contains(&ratio), "{ratio}");
    }

    #[test]
    fn the_second_half_echoes_the_first_and_the_tune_closes() {
        let tune = Tune::new(&mut Rng::new(5));
        let offsets = |bar| match tune.role(bar) {
            Role::Sing { motif, .. } => motif.offsets,
            _ => panic!("{bar} 小節目は歌う所"),
        };
        for bar in [0, 1] {
            assert_eq!(offsets(bar), offsets(bar + 4));
            assert_eq!(offsets(bar), offsets(bar + 8));
            assert_ne!(offsets(bar), offsets(bar + 16));
        }
        assert_ne!(offsets(2), offsets(6));
        assert!(matches!(tune.role(3), Role::Question));
        assert!(matches!(tune.role(7), Role::Answer));
        assert!(matches!(tune.role(31), Role::Finish));
    }

    #[test]
    fn walker_follows_the_brush_without_big_leaps() {
        let s = MusicSettings::default();
        let chord = s.chord(0, 0);
        let motif = Motif::new(&mut Rng::new(3));
        let mut w = Walker::new();
        let mut last = w.land(4.0, false, &s, &chord);
        for i in 0..32 {
            let d = w.walk(18.0, &motif, i % BAR, false, &s, &chord);
            assert!((d - last).abs() <= MAX_LEAP + 2, "{last} → {d}");
            let n = s.pitch(d) - s.root;
            assert!(!s.gaps.iter().any(|g| same_note(*g, n)));
            if i.is_multiple_of(BEAT) {
                assert!(chord.contains(n));
            }
            last = d;
        }
        assert!((last - 18).abs() <= 5, "{last}");
        assert!(same_note(s.pitch(w.answer(&s)), s.root));
        assert!(!same_note(s.pitch(w.question(&s, &chord)), s.root));
    }
}
