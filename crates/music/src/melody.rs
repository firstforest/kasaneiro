//! 旋律: 筆の高さを音域の目標とし、短い動機を繰り返しながらそこへ歩いていく。

use crate::settings::{Chord, MusicSettings};

pub const BAR: usize = 16;
/// 1音で進める最大の段数(5度)
const MAX_LEAP: i32 = 4;
/// 動機が中心から離れる最大の段数
const MOTIF_SPAN: i32 = 3;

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

/// 1小節ぶんの動機。繰り返しが同じに聞こえるよう、鳴らすかどうかの乱数も一緒に覚える
pub struct Motif {
    offsets: [i32; BAR],
    gates: [f32; BAR],
    tail: i32,
}

impl Motif {
    pub fn new(rng: &mut Rng) -> Self {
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
            tail: rng.sign() * 2,
        }
    }

    pub fn sounds(&self, step: usize, chance: f32) -> bool {
        self.gates[step] < chance
    }

    /// `varied` なら最後の拍だけ変える
    fn offset(&self, step: usize, varied: bool) -> i32 {
        self.offsets[step] + if varied && step >= 12 { self.tail } else { 0 }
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

    /// 筆を下ろした高さへ移り、和音の音で始める
    pub fn land(&mut self, target: f32, s: &MusicSettings, chord: &Chord) -> i32 {
        self.center = target;
        self.last = nearest_chord_tone(target.round() as i32, s, chord);
        self.last
    }

    pub fn walk(
        &mut self,
        target: f32,
        motif: &Motif,
        step: usize,
        varied: bool,
        s: &MusicSettings,
        chord: &Chord,
    ) -> i32 {
        self.center += ((target - self.center) * 0.5).clamp(-2.0, 2.0);
        let goal = self.center.round() as i32 + motif.offset(step, varied);
        let next = goal.clamp(self.last - MAX_LEAP, self.last + MAX_LEAP);
        self.last = if step.is_multiple_of(8) {
            nearest_chord_tone(next, s, chord)
        } else {
            next
        };
        self.last
    }

    /// 句の終わりの、落ち着く音
    pub fn rest_on(&mut self, s: &MusicSettings, chord: &Chord) -> i32 {
        self.last = nearest_chord_tone(self.last, s, chord);
        self.last
    }
}

fn nearest_chord_tone(degree: i32, s: &MusicSettings, chord: &Chord) -> i32 {
    (0..=s.scale.len() as i32)
        .flat_map(|d| [degree - d, degree + d])
        .find(|d| chord.contains(s.pitch(*d) - s.root))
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
                let d = (w[1][0] - w[0][0]).abs();
                steps += usize::from(d <= 1);
                all += 1;
                assert!(w[1][0].abs() <= MOTIF_SPAN);
            }
        }
        let ratio = steps as f32 / all as f32;
        assert!((0.65..0.9).contains(&ratio), "{ratio}");
    }

    #[test]
    fn walker_follows_the_brush_without_big_leaps() {
        let s = MusicSettings::default();
        let chord = s.chords[0];
        let mut rng = Rng::new(3);
        let motif = Motif::new(&mut rng);
        let mut w = Walker::new();
        let mut last = w.land(4.0, &s, &chord);
        for i in 0..32 {
            let d = w.walk(18.0, &motif, i % BAR, false, &s, &chord);
            assert!((d - last).abs() <= MAX_LEAP + 2, "{last} → {d}");
            if i % 8 == 0 {
                assert!(chord.contains(s.pitch(d) - s.root));
            }
            last = d;
        }
        assert!((last - 18).abs() <= 5, "{last}");
    }
}
