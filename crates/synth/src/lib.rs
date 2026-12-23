//! 音の合成: 演奏の列([`music::Event`])をステレオの波形にする。
//!
//! [`Synth::render`] は音声のスレッドから呼ぶので、メモリを確保しない。

mod bed;
mod filter;
mod reverb;
mod voice;

use bed::Bed;
use filter::{Lowpass, Smooth};
use music::{Event, Mix, Sound};
use reverb::Reverb;
use voice::Voice;

const MAX_VOICES: usize = 32;
/// 残響へ送る前の全体のこもりの、開いているときの周波数
const OPEN_HZ: f32 = 14000.0;

pub struct Synth {
    sample_rate: f32,
    voices: [Voice; MAX_VOICES],
    bed: Bed,
    reverb: Reverb,
    tone: [Lowpass; 2],
    volume: Smooth,
    send: Smooth,
    muffle_hz: Smooth,
}

fn hz(pitch: f32) -> f32 {
    440.0 * ((pitch - 69.0) / 12.0).exp2()
}

impl Synth {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(1) as f32;
        Self {
            sample_rate: sr,
            voices: [Voice::SILENT; MAX_VOICES],
            bed: Bed::new(sr),
            reverb: Reverb::new(sr),
            tone: [Lowpass::default(); 2],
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
        // 空きがなければ、いちばん小さく鳴っている音を譲る
        if let Some(v) = self
            .voices
            .iter_mut()
            .min_by(|a, b| a.level().total_cmp(&b.level()))
        {
            *v = Voice::new(note, hz(note.pitch), self.sample_rate);
        }
    }

    fn set_mix(&mut self, mix: &Mix) {
        self.volume.target = mix.volume * mix.volume;
        self.send.target = mix.reverb;
        self.muffle_hz.target = mix.muffle.unwrap_or(OPEN_HZ);
        self.bed.set(mix.chord.map(hz), mix.bed, mix.bed_cutoff);
    }

    fn sample(&mut self) -> [f32; 2] {
        let mut mix = self.bed.sample();
        for v in self.voices.iter_mut().filter(|v| v.active()) {
            let [l, r] = v.sample();
            mix[0] += l;
            mix[1] += r;
        }
        let send = self.send.step();
        let wet = self.reverb.sample([mix[0] * send, mix[1] * send]);
        let cutoff = self.muffle_hz.step();
        let volume = self.volume.step();
        std::array::from_fn(|c| {
            let x = self.tone[c].sample(mix[c] + wet[c], cutoff, self.sample_rate);
            (x * volume * 1.6).tanh()
        })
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
                chord: [38.0, 50.0, 54.0, 59.0],
                bed,
                bed_cutoff: 2000.0,
                reverb: 0.4,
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
                timbre: Timbre {
                    ratio: 2.0,
                    index: 1.0,
                },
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
        let out = render(&[mix(0.0, None), note(1000, 0.0)], 6.0);
        assert!(out[..2000].iter().all(|x| *x == 0.0));
        assert!(out[2000..20000].iter().any(|x| x.abs() > 0.05));
        assert!(out[out.len() - 2000..].iter().all(|x| x.abs() < 1e-3));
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
    fn crowded_playing_stays_finite_and_within_range() {
        let mut events = vec![mix(1.0, None)];
        events.extend((0..200).map(|i| note(i * 100, (i % 3) as f32 - 1.0)));
        let out = render(&events, 2.0);
        assert!(out.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
    }
}
