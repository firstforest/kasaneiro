//! 旋律: 8小節の節を先に作り、候補を採点していちばん良いものを歌う。曲は数分の間に戻ってくる。

use crate::settings::{Chord, MusicSettings};

/// 1小節(6/8)の16分音符の数
pub(crate) const BAR: usize = 12;
/// 付点4分音符の拍
pub(crate) const BEAT: usize = 6;
/// 問いと答えで一区切りの小節数
pub(crate) const PART: usize = 8;
/// A A B B
pub(crate) const TUNE: usize = PART * 4;
/// 1小節の8分音符の数
const EIGHTHS: usize = BAR / 2;
/// 問いの小節と、答えの小節(節の中の位置)
pub(crate) const QUESTION: usize = 3;
pub(crate) const ANSWER: usize = 7;
/// 節の真ん中の高さ(音階の段)。B は A より高く歌う
const CENTER: [i32; 2] = [8, 10];
const CANDIDATES: usize = 64;
/// 弱い所で、避ける音を経過音として通す確率
const PASSING_CHANCE: f32 = 0.6;
/// 強拍に和音の隣の音を置き、下って解決する確率(3小節目だけ)
const LEANING_CHANCE: f32 = 0.5;
/// 弱い8分音符を休む確率
const REST_CHANCE: f32 = 0.12;

/// 種が同じなら同じ列になる乱数(xorshift)
pub(crate) struct Rng(u32);

impl Rng {
    pub(crate) fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    /// 0..1
    pub(crate) fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }

    fn sign(&mut self) -> i32 {
        if self.unit() < 0.5 { -1 } else { 1 }
    }
}

/// 8小節の旋律(音階の段)。どの刻みで歌っても筋が通るよう、8分音符すべてに音を持つ
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Line {
    notes: [[i32; EIGHTHS]; PART],
    rests: [[bool; EIGHTHS]; PART],
}

impl Line {
    /// `step` は16分音符。休む所は None
    pub(crate) fn at(&self, bar: usize, step: usize) -> Option<i32> {
        let e = step / 2;
        (!self.rests[bar][e]).then_some(self.notes[bar][e])
    }

    /// `rhythm` で歌ったときの (小節, 段)
    fn sung<'a>(&'a self, rhythm: &'a str) -> impl Iterator<Item = (usize, i32)> + 'a {
        (0..PART).flat_map(move |bar| {
            (0..BAR).filter_map(move |step| {
                let on = if bar == QUESTION || bar == ANSWER {
                    step == 0
                } else {
                    rhythm.as_bytes().get(step) == Some(&b'x')
                };
                on.then(|| self.at(bar, step))
                    .flatten()
                    .map(|degree| (bar, degree))
            })
        })
    }
}

/// 節を1つ作る。`base` があれば、3・7小節目だけを変えた変奏にする
fn compose(rng: &mut Rng, s: &MusicSettings, part: usize, base: Option<&Line>) -> Line {
    let mut best = draft(rng, s, part, base);
    let mut best_fault = fault(&best, s);
    for _ in 1..CANDIDATES {
        let line = draft(rng, s, part, base);
        let fault = fault(&line, s);
        if fault < best_fault {
            (best, best_fault) = (line, fault);
        }
    }
    best
}

fn draft(rng: &mut Rng, s: &MusicSettings, part: usize, base: Option<&Line>) -> Line {
    let center = CENTER[part];
    let mut line = Line {
        notes: [[0; EIGHTHS]; PART],
        rests: [[false; EIGHTHS]; PART],
    };
    let mut last = center + (rng.unit() * 5.0) as i32 - 2;
    let mut leapt = 0;
    for bar in 0..PART {
        let source = match (bar, base) {
            (4 | 5, _) => Some((line.notes[bar - 4], line.rests[bar - 4])),
            (2 | 6 | 7, _) | (_, None) => None,
            (_, Some(b)) => Some((b.notes[bar], b.rests[bar])),
        };
        if let Some((notes, rests)) = source {
            (line.notes[bar], line.rests[bar]) = (notes, rests);
            last = notes[EIGHTHS - 1];
            continue;
        }
        let chord = s.chord(part, bar);
        if bar == QUESTION {
            last = nearest(last, s, |_, n| chord.contains(n) && !same_note(n, 0.0));
            line.notes[bar] = [last; EIGHTHS];
            continue;
        }
        if bar == ANSWER {
            last = nearest(last, s, |_, n| same_note(n, 0.0));
            line.notes[bar] = [last; EIGHTHS];
            continue;
        }
        for e in 0..EIGHTHS {
            let strong = e.is_multiple_of(BEAT / 2);
            let first = bar == 0 && e == 0;
            let size = match rng.unit() {
                u if u < 0.06 => 0,
                u if u < 0.76 => 1,
                u if u < 0.92 => 2,
                _ => 3 + i32::from(rng.unit() < 0.5),
            };
            let away = last - center;
            let dir = if leapt != 0 && rng.unit() < 0.7 {
                -leapt
            } else if away.abs() > 4 {
                -away.signum()
            } else {
                rng.sign()
            };
            let goal = if first { last } else { last + dir * size };
            let next = if strong {
                nearest(goal, s, |d, n| chord.contains(n) && (first || d != last))
            } else if rng.unit() < PASSING_CHANCE {
                goal
            } else {
                nearest(goal, s, |_, n| {
                    chord.contains(n) || !s.gaps.iter().any(|g| same_note(*g, n))
                })
            };
            leapt = if (next - last).abs() >= 3 {
                (next - last).signum()
            } else {
                0
            };
            line.notes[bar][e] = next;
            line.rests[bar][e] = !strong && bar != 6 && rng.unit() < REST_CHANCE;
            last = next;
        }
        if bar == 2 && rng.unit() < LEANING_CHANCE {
            let rest = line.notes[bar][0];
            line.notes[bar][..3].copy_from_slice(&[rest + 1, rest, rest]);
            line.rests[bar][..3].fill(false);
        }
        if bar == 6 {
            // どの刻みでも、主音へ隣の音から入る
            let home = nearest(line.notes[bar][2], s, |_, n| same_note(n, 0.0));
            let side = rng.sign();
            line.notes[bar][3] = home + side;
            line.notes[bar][4] = home + side * 2;
            line.notes[bar][5] = home + side * rng.sign();
            last = home;
        }
    }
    line
}

/// 旋律のまずさ。伝統曲の集まりの統計から外れるほど大きい
fn fault(line: &Line, s: &MusicSettings) -> f32 {
    let m = &s.melody;
    [(&m.normal, 1.0), (&m.fast, 0.6), (&m.slow, 0.3)]
        .into_iter()
        .map(|(rhythm, weight)| weight * fault_as(line, rhythm, s))
        .sum()
}

fn fault_as(line: &Line, rhythm: &str, s: &MusicSettings) -> f32 {
    let mut fault = 0.0;
    let (mut count, mut same, mut steps, mut leaps) = (0.0f32, 0.0, 0.0, 0.0);
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    let (mut tops, mut top_bar) = (0, 0);
    let mut before: Option<f32> = None;
    let mut jump = 0.0f32;
    for (bar, degree) in line.sung(rhythm) {
        let pitch = s.pitch(degree);
        low = low.min(pitch);
        if pitch > high {
            (high, tops, top_bar) = (pitch, 1, bar);
        } else if pitch == high {
            tops += 1;
        }
        if let Some(before) = before {
            let d = pitch - before;
            count += 1.0;
            same += f32::from(d == 0.0);
            steps += f32::from((1.0..=2.0).contains(&d.abs()));
            leaps += f32::from(d.abs() >= 5.0);
            // 大きく跳んだ後は、逆へ小さく戻ると落ち着く
            if jump.abs() >= 5.0 && (d * jump >= 0.0 || d.abs() > 4.0) {
                fault += 1.5;
            }
            if bar == ANSWER && !(1.0..=2.0).contains(&d.abs()) {
                fault += 6.0;
            }
            jump = d;
        }
        before = Some(pitch);
    }
    if count == 0.0 {
        return 0.0;
    }
    fault += (steps / count - 0.55).abs() * 20.0;
    fault += (same / count - 0.12).max(0.0) * 20.0;
    fault += (leaps / count - 0.13).max(0.0) * 20.0;
    // 頂点は1つだけ、繰り返しから外れる3・7小節目に置く
    fault += (tops - 1) as f32 * 1.5;
    if top_bar != 2 && top_bar != 6 {
        fault += 4.0;
    }
    let range = high - low;
    fault + (7.0 - range).max(0.0) + (range - 14.0).max(0.0)
}

/// 曲の並び: 初めの曲・その変奏・別の曲・初めの曲の変奏。4曲で一巡し、次は新しい曲にする
pub(crate) struct Songbook {
    rng: Rng,
    round: usize,
    /// [初めの曲, 別の曲] の [A, B]
    songs: [[Option<Line>; 2]; 2],
    /// いま歌っている節
    now: Option<(usize, Line)>,
    /// 一度でも歌った
    sung: bool,
}

impl Songbook {
    pub(crate) fn new(seed: u32) -> Self {
        Self {
            rng: Rng::new(seed),
            round: 0,
            songs: [[None; 2]; 2],
            now: None,
            sung: false,
        }
    }

    pub(crate) fn next_song(&mut self) {
        if !std::mem::take(&mut self.sung) {
            return;
        }
        self.round = (self.round + 1) % 4;
        self.now = None;
        if self.round == 0 {
            self.songs = [[None; 2]; 2];
        }
    }

    /// 別の曲を歌っている。一巡の中の山場にする
    pub(crate) fn at_peak(&self) -> bool {
        self.round == 2
    }

    /// 音階や和音が変わったら作り直す
    pub(crate) fn forget(&mut self) {
        self.songs = [[None; 2]; 2];
        self.now = None;
    }

    pub(crate) fn line(&mut self, part: usize, s: &MusicSettings) -> Line {
        self.sung = true;
        if let Some((_, line)) = self.now.filter(|(p, _)| *p == part) {
            return line;
        }
        let song = usize::from(self.at_peak());
        let base = match self.songs[song][part] {
            Some(line) => line,
            None => compose(&mut self.rng, s, part, None),
        };
        self.songs[song][part] = Some(base);
        let line = if self.round.is_multiple_of(2) {
            base
        } else {
            compose(&mut self.rng, s, part, Some(&base))
        };
        self.now = Some((part, line));
        line
    }
}

/// 曲の中の小節 → (A なら 0・B なら 1, 節の中の何小節目か)
pub(crate) fn place(bar: usize) -> (usize, usize) {
    let bar = bar % TUNE;
    (bar / (PART * 2), bar % PART)
}

/// いまの次の節の頭
pub(crate) fn next_part(bar: usize) -> usize {
    if bar % TUNE < PART * 2 { PART * 2 } else { 0 }
}

/// 筆の高さ(音階の段)に合わせて、旋律を移すオクターブ
pub(crate) fn octave(height: f32, part: usize, s: &MusicSettings) -> i32 {
    let len = s.scale.len() as f32;
    let shift = ((height - CENTER[part] as f32) / len).round();
    shift.clamp(-1.0, 1.0) as i32 * s.scale.len() as i32
}

/// オクターブ違いも同じ音とみなす
pub(crate) fn same_note(a: f32, b: f32) -> bool {
    let d = (a - b).rem_euclid(12.0);
    d.min(12.0 - d) < 0.01
}

/// 高さ `target` にいちばん近い和音の音。`avoid` の段は選ばない
pub(crate) fn chord_tone(target: f32, avoid: Option<i32>, s: &MusicSettings, chord: &Chord) -> i32 {
    nearest(target.round() as i32, s, |d, n| {
        chord.contains(n) && Some(d) != avoid
    })
}

/// `ok(段, 根音からの半音数)` を満たす、いちばん近い段
pub(crate) fn nearest(degree: i32, s: &MusicSettings, ok: impl Fn(i32, f32) -> bool) -> i32 {
    (0..=s.scale.len() as i32)
        .flat_map(|d| [degree - d, degree + d])
        .find(|d| ok(*d, s.pitch(*d) - s.root))
        .unwrap_or(degree)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(n: usize) -> Vec<(usize, Line)> {
        let s = MusicSettings::default();
        let mut rng = Rng::new(11);
        (0..n)
            .map(|i| (i % 2, compose(&mut rng, &s, i % 2, None)))
            .collect()
    }

    /// 6/8 の伝統曲の集まりを測った値(2度 52%、同音 12%、4度以上 13%)のまわりに収まる
    #[test]
    fn melodies_move_like_traditional_tunes() {
        let s = MusicSettings::default();
        let (mut all, mut same, mut step, mut leap) = (0, 0, 0, 0);
        let (mut peaked, mut wide) = (0, 0);
        let lines = lines(200);
        for (_, line) in &lines {
            let sung: Vec<(usize, f32)> = line
                .sung(&s.melody.normal)
                .map(|(bar, d)| (bar, s.pitch(d)))
                .collect();
            for w in sung.windows(2) {
                let d = (w[1].1 - w[0].1).abs();
                all += 1;
                same += usize::from(d == 0.0);
                step += usize::from((1.0..=2.0).contains(&d));
                leap += usize::from(d >= 5.0);
            }
            let max = sung.iter().map(|n| n.1).fold(f32::MIN, f32::max);
            let min = sung.iter().map(|n| n.1).fold(f32::MAX, f32::min);
            peaked += usize::from(sung.iter().filter(|n| n.1 == max).count() == 1);
            wide += usize::from((5.0..=16.0).contains(&(max - min)));
        }
        let part = |n| n as f32 / all as f32;
        let of = |n| n as f32 / lines.len() as f32;
        println!(
            "同音 {:.2} 2度 {:.2} 4度以上 {:.2} 頂点1つ {:.2} 音域 {:.2}",
            part(same),
            part(step),
            part(leap),
            of(peaked),
            of(wide)
        );
        assert!(part(same) < 0.17);
        assert!((0.45..0.7).contains(&part(step)));
        assert!(part(leap) < 0.17);
        assert!(of(peaked) > 0.7 && of(wide) > 0.95);
    }

    #[test]
    fn phrases_repeat_exactly_and_come_home_by_step() {
        let s = MusicSettings::default();
        for (part, line) in lines(100) {
            for bar in [0, 1] {
                assert_eq!(line.notes[bar], line.notes[bar + 4]);
                assert_eq!(line.rests[bar], line.rests[bar + 4]);
            }
            let semitones = |d| s.pitch(d) - s.root;
            assert!(same_note(semitones(line.notes[ANSWER][0]), 0.0));
            assert!(!same_note(semitones(line.notes[QUESTION][0]), 0.0));
            for rhythm in [&s.melody.slow, &s.melody.normal, &s.melody.fast] {
                let sung: Vec<_> = line.sung(rhythm).collect();
                let [.., before, end] = sung[..] else {
                    unreachable!()
                };
                assert_eq!((before.1 - end.1).abs(), 1);
            }
            // 倚音を置く3小節目のほかは、拍の頭が和音の音になる
            for bar in [0, 1, 4, 5] {
                let chord = s.chord(part, bar);
                for e in [0, 3] {
                    assert!(chord.contains(semitones(line.notes[bar][e])));
                }
            }
        }
    }

    #[test]
    fn the_first_song_returns_varied_and_a_new_book_follows() {
        let s = MusicSettings::default();
        let mut book = Songbook::new(5);
        let mut songs = Vec::new();
        for _ in 0..5 {
            songs.push(book.line(0, &s));
            assert_eq!(book.line(0, &s), *songs.last().unwrap());
            book.next_song();
        }
        for varied in [songs[1], songs[3]] {
            for bar in [0, 1, 3, 4, 5] {
                assert_eq!(varied.notes[bar], songs[0].notes[bar]);
            }
        }
        assert_ne!(songs[1].notes, songs[3].notes);
        assert_ne!(songs[2].notes[0], songs[0].notes[0]);
        assert_ne!(songs[4].notes[..2], songs[0].notes[..2]);
    }

    #[test]
    fn the_brush_height_chooses_the_octave() {
        let s = MusicSettings::default();
        let at = |y: f32| octave(s.touch.low + (1.0 - y) * s.touch.range, 0, &s);
        assert!(at(0.0) > at(0.6) && at(0.6) >= at(1.0));
    }
}
