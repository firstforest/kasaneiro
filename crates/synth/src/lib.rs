//! 音の合成: 演奏の列([`music::Event`])をステレオの波形にする。
//!
//! [`Synth::render`] は音声のスレッドから呼ぶので、メモリを確保しない。

mod bed;
mod chorus;
mod echo;
mod filter;
mod reverb;
mod voice;

use bed::Bed;
use chorus::Chorus;
use echo::Echo;
use filter::{Filter, Smooth};
use music::{Event, Instrument, Mix, Place, Sound};
use reverb::Reverb;
use voice::Voice;

const MAX_VOICES: usize = 40;
/// 全体のこもりの、開いているときの周波数
const OPEN_HZ: f32 = 18000.0;
/// この大きさのバスドラムで、ほかの音がいちばん沈む
const FULL_KICK: f32 = 0.42;
const PUMP_BACK_SECS: f32 = 0.16;
/// 低音だけは、設定によらずこの割合まで沈めてバスドラムに場所を空ける
const BASS_PUMP: f32 = 0.6;
/// 残響へ送る割合
const SEND_KEYS: f32 = 0.32;
const SEND_LONG: f32 = 0.84;
const SEND_SNARE: f32 = 0.5;
const SEND_BED: f32 = 0.56;
const SEND_ECHO: f32 = 0.6;
/// 奥の音ほど多く送る(手前, 中ほど, 奥)
const DEPTH: [f32; 3] = [1.0, 1.3, 2.0];
/// こだまへ送る電子ピアノの割合と、戻す割合
const ECHO_KEYS: f32 = 0.44;
const ECHO_BACK: f32 = 0.55;
/// これより低い、音として聞こえない揺れを切る
const RUMBLE_HZ: f32 = 28.0;
/// 全体がこれより大きくなった分を、この指数で抑える
const PRESS_FROM: f32 = 0.22;
const PRESS: f32 = 0.4;
const PRESS_IN_SECS: f32 = 0.02;
const PRESS_OUT_SECS: f32 = 0.25;
const GAIN: f32 = 2.96;
/// 出力の天井(-1 dB)。近づくほど丸く抑える
const CEILING: f32 = 0.89;

pub struct Synth {
    sample_rate: f32,
    voices: Vec<Voice>,
    bed: Bed,
    chorus: Chorus,
    echo: Echo,
    reverb: Reverb,
    /// バスドラムの余韻。1 でいちばん沈む
    pumped: Smooth,
    pump: f32,
    rumble: [Filter; 2],
    tone: [Filter; 2],
    /// 全体の大きさ
    loudness: Smooth,
    volume: Smooth,
    send: Smooth,
    muffle_hz: Smooth,
}

fn hz(pitch: f32) -> f32 {
    440.0 * ((pitch - 69.0) / 12.0).exp2()
}

fn mono(x: [f32; 2]) -> f32 {
    x[0] + x[1]
}

impl Synth {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(1) as f32;
        Self {
            sample_rate: sr,
            voices: (0..MAX_VOICES).map(|i| Voice::new(sr, i as u32)).collect(),
            bed: Bed::new(sr),
            chorus: Chorus::new(sr),
            echo: Echo::new(sr),
            reverb: Reverb::new(sr),
            pumped: Smooth::new(0.0, PUMP_BACK_SECS, sr),
            pump: 0.0,
            rumble: [Filter::default(); 2],
            tone: [Filter::default(); 2],
            loudness: Smooth::new(0.0, PRESS_OUT_SECS, sr),
            volume: Smooth::new(0.0, 0.05, sr),
            send: Smooth::new(0.0, 0.6, sr),
            muffle_hz: Smooth::new(OPEN_HZ, 0.08, sr),
        }
    }

    /// `out` は左右交互。`events` は時刻順で、`at` は `out` の先頭からのサンプル数
    pub fn render(&mut self, events: &[Event], out: &mut [f32]) {
        let mut events = events.iter().peekable();
        for (i, frame) in out.chunks_exact_mut(2).enumerate() {
            while let Some(e) = events.next_if(|e| e.at as usize <= i) {
                match &e.sound {
                    Sound::Note(note) => self.start(note),
                    Sound::Mix(mix) => self.set_mix(mix),
                }
            }
            let [l, r] = self.sample();
            frame[0] = l;
            frame[1] = r;
        }
    }

    fn start(&mut self, note: &music::Note) {
        if note.instrument == Instrument::Kick {
            let depth = (note.amp / FULL_KICK).min(1.0);
            self.pumped.jump(depth.max(self.pumped.value()));
            self.pumped.aim(0.0);
        }
        // 空きがなければ、いちばん小さく鳴っている音を譲る
        if let Some(v) = self
            .voices
            .iter_mut()
            .min_by(|a, b| a.level().total_cmp(&b.level()))
        {
            v.start(note, hz(note.pitch));
        }
    }

    fn set_mix(&mut self, mix: &Mix) {
        self.volume.aim(mix.volume * mix.volume);
        self.send.aim(mix.reverb);
        self.pump = mix.pump;
        // 削る間はすぐこもり、終わるとゆっくり開く
        let secs = if mix.muffle.is_some() { 0.15 } else { 0.6 };
        self.muffle_hz.set_tau(secs, self.sample_rate);
        self.muffle_hz.aim(mix.muffle.unwrap_or(OPEN_HZ));
        self.echo.set(mix.echo_secs, mix.echo, mix.echo_feedback);
        self.bed.set(mix.chord.map(hz), mix.bed, mix.bed_cutoff);
    }

    fn sample(&mut self) -> [f32; 2] {
        let [mut keys, mut long, mut drums, mut bass] = [[0.0f32; 2]; 4];
        // [手前, それ以外]
        let mut sends = [0.0; 2];
        for v in self.voices.iter_mut().filter(|v| v.active()) {
            let x = v.sample();
            let (bus, send) = match v.instrument() {
                Instrument::Keys => (&mut keys, SEND_KEYS),
                Instrument::Glass | Instrument::Bell | Instrument::Soft => (&mut long, SEND_LONG),
                Instrument::Bass => (&mut bass, 0.0),
                Instrument::Snare => (&mut drums, SEND_SNARE),
                Instrument::Kick | Instrument::Hat => (&mut drums, 0.0),
            };
            bus[0] += x[0];
            bus[1] += x[1];
            let send = mono(x) * send * DEPTH[v.place() as usize];
            sends[usize::from(v.place() != Place::Front)] += send;
        }
        let keys = self.chorus.sample(keys);
        let bed = self.bed.sample();
        let echo = self
            .echo
            .sample([0, 1].map(|c| keys[c] * ECHO_KEYS + long[c]));
        sends[1] += mono(bed) * SEND_BED + mono(echo) * SEND_ECHO;
        let send = self.send.step();
        let wet = self.reverb.sample(sends.map(|x| x * send));
        let pumped = self.pumped.step();
        let pump = 1.0 - self.pump * pumped;
        let mixed: [f32; 2] = std::array::from_fn(|c| {
            let back = bed[c] + keys[c] * 0.95 + wet[c] + echo[c] * ECHO_BACK;
            let x = back * pump
                + long[c] * (0.75 + 0.25 * pump)
                + bass[c] * (1.0 - BASS_PUMP * pumped)
                + drums[c];
            self.rumble[c].run(x, RUMBLE_HZ, 0.7, self.sample_rate).high
        });
        let gain = self.press(mixed[0].abs().max(mixed[1].abs())) * self.volume.step() * GAIN;
        let cutoff = self.muffle_hz.step();
        std::array::from_fn(|c| {
            let x = self.tone[c]
                .run(mixed[c], cutoff, 0.7, self.sample_rate)
                .low;
            (x * gain / CEILING).tanh() * CEILING
        })
    }

    /// 大きい所を軽く抑えて、全体をまとめる倍率
    fn press(&mut self, peak: f32) -> f32 {
        let secs = if peak > self.loudness.value() {
            PRESS_IN_SECS
        } else {
            PRESS_OUT_SECS
        };
        self.loudness.set_tau(secs, self.sample_rate);
        self.loudness.aim(peak);
        (PRESS_FROM / self.loudness.step().max(PRESS_FROM)).powf(PRESS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use music::{Note, Timbre};

    const SR: u32 = 48000;

    fn mix(bed: f32, muffle: Option<f32>) -> Event {
        Event {
            at: 0,
            sound: Sound::Mix(Mix {
                volume: 1.0,
                chord: [53.0, 57.0, 60.0, 64.0],
                bed,
                bed_cutoff: 2000.0,
                pump: 0.4,
                reverb: 0.4,
                echo: 0.0,
                echo_feedback: 0.3,
                echo_secs: 0.6,
                muffle,
            }),
        }
    }

    fn note(at: u32, pan: f32) -> Event {
        Event {
            at,
            sound: Sound::Note(Note {
                pitch: 69.0,
                amp: 0.3,
                pan,
                secs: 0.5,
                instrument: Instrument::Bell,
                timbre: Timbre {
                    ratio: 2.0,
                    index: 1.0,
                },
                place: Place::Front,
            }),
        }
    }

    fn render(events: &[Event], secs: f32) -> Vec<f32> {
        let mut out = vec![0.0; (SR as f32 * secs) as usize * 2];
        Synth::new(SR).render(events, &mut out);
        out
    }

    fn energy(samples: &[f32], channel: usize) -> f32 {
        samples.iter().skip(channel).step_by(2).map(|x| x * x).sum()
    }

    #[test]
    fn note_starts_on_time_and_dies_away() {
        let out = render(&[mix(0.0, None), note(1000, 0.0)], 9.0);
        assert!(out[..2000].iter().all(|x| *x == 0.0));
        assert!(out[2000..20000].iter().any(|x| x.abs() > 0.05));
        assert!(out[out.len() - 2000..].iter().all(|x| x.abs() < 1e-3));
    }

    /// 自己相関がいちばん高くなる周期
    fn period(x: &[f32]) -> usize {
        let score = |lag: usize| x.iter().zip(&x[lag..]).map(|(a, b)| a * b).sum::<f32>();
        (80..400)
            .max_by(|a, b| score(*a).total_cmp(&score(*b)))
            .unwrap()
    }

    #[test]
    fn every_instrument_is_in_tune_and_about_as_loud() {
        for instrument in [
            Instrument::Keys,
            Instrument::Glass,
            Instrument::Bell,
            Instrument::Soft,
        ] {
            let mut n = note(0, 0.0);
            if let Sound::Note(n) = &mut n.sound {
                // D4 = 293.66 Hz
                (n.pitch, n.secs, n.instrument) = (62.0, 3.0, instrument);
            }
            let mut m = mix(0.0, None);
            if let Sound::Mix(m) = &mut m.sound {
                m.reverb = 0.0;
            }
            let out = render(&[m, n], 5.0);
            let left: Vec<f32> = out.iter().step_by(2).copied().collect();
            let early = &left[SR as usize / 4..SR as usize / 4 + 9600];
            // 周期 163.45 サンプル
            assert!(
                (163..=164).contains(&period(early)),
                "{instrument:?} {}",
                period(early)
            );
            let rms = (early.iter().map(|x| x * x).sum::<f32>() / early.len() as f32).sqrt();
            assert!((0.03..0.6).contains(&rms), "{instrument:?} {rms}");
            assert!(left[left.len() - 1000..].iter().all(|x| x.abs() < 2e-3));
        }
    }

    #[test]
    fn pan_moves_the_sound() {
        let out = render(&[mix(0.0, None), note(0, -0.8)], 0.3);
        assert!(energy(&out, 0) > energy(&out, 1) * 2.0);
    }

    #[test]
    fn bed_keeps_sounding_and_muffling_darkens_it() {
        let brightness = |muffle| {
            let out = render(&[mix(0.6, muffle)], 3.0);
            let tail = &out[out.len() - SR as usize..];
            assert!(energy(tail, 0) > 1.0);
            let diff: Vec<f32> = tail.windows(3).map(|w| w[2] - w[0]).collect();
            energy(&diff, 0) / energy(tail, 0)
        };
        assert!(brightness(Some(300.0)) < brightness(None) * 0.7);
    }

    #[test]
    fn echo_comes_back_on_the_other_side() {
        let mut m = mix(0.0, None);
        if let Sound::Mix(m) = &mut m.sound {
            m.reverb = 0.0;
            m.echo = 0.5;
        }
        let out = render(&[m, note(0, -1.0)], 1.1);
        let at = |secs: f32| (SR as f32 * secs) as usize * 2;
        let echoed = &out[at(0.62)..at(0.9)];
        assert!(energy(echoed, 1) > 0.01);
        assert!(energy(echoed, 1) > energy(echoed, 0) * 2.0);
    }

    #[test]
    fn changing_chords_does_not_click() {
        let mut next = mix(0.6, None);
        next.at = SR * 2;
        if let Sound::Mix(m) = &mut next.sound {
            m.chord = [52.0, 55.0, 59.0, 62.0];
        }
        let out = render(&[mix(0.6, None), next], 5.0);
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        let jump = |r: std::ops::Range<usize>| {
            left[r]
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max)
        };
        let sr = SR as usize;
        assert!(jump(2 * sr..5 * sr) < jump(sr..2 * sr) * 2.0);
    }

    #[test]
    fn crowded_playing_stays_finite_and_within_range() {
        let mut events = vec![mix(1.0, None)];
        events.extend((0..200).map(|i| note(i * 100, (i % 3) as f32 - 1.0)));
        let out = render(&events, 2.0);
        assert!(out.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
    }
}
