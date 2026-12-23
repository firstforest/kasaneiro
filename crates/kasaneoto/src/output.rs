use crate::engine::Engine;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RETRY: Duration = Duration::from_secs(2);

/// 既定の出力先。イヤホンの抜き差しなどで切れたら開き直す
pub(crate) struct Speaker {
    /// ロックを取るのは音声のスレッドだけ(開き直すときを除く)
    engine: Arc<Mutex<Engine>>,
    buffer: Option<u32>,
    stream: Option<cpal::Stream>,
    broken: Arc<AtomicBool>,
    retry_at: Instant,
    last_error: Option<String>,
}

impl Speaker {
    pub(crate) fn new(engine: Engine, buffer: Option<u32>) -> Self {
        Self {
            engine: Arc::new(Mutex::new(engine)),
            buffer,
            stream: None,
            broken: Arc::new(AtomicBool::new(false)),
            retry_at: Instant::now(),
            last_error: None,
        }
    }

    pub(crate) fn keep_open(&mut self) {
        if self.broken.swap(false, Ordering::Relaxed) {
            self.stream = None;
        }
        if self.stream.is_some() || Instant::now() < self.retry_at {
            return;
        }
        match self.open() {
            Ok(stream) => {
                self.stream = Some(stream);
                self.last_error = None;
            }
            Err(e) => {
                self.retry_at = Instant::now() + RETRY;
                if self.last_error.as_ref() != Some(&e) {
                    log::error!("音の出力先を開けません: {e}(見つかるまで試し続けます)");
                    self.last_error = Some(e);
                }
            }
        }
    }

    // cpal の enum は #[non_exhaustive]
    #[expect(clippy::wildcard_enum_match_arm)]
    fn open(&self) -> Result<cpal::Stream, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("出力先がありません")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let format = supported.sample_format();
        let mut config: StreamConfig = supported.into();
        if let Some(frames) = self.buffer {
            config.buffer_size = BufferSize::Fixed(frames);
        }
        self.engine
            .lock()
            .map_err(|_| "音の計算が異常終了しました")?
            .set_rate(config.sample_rate);
        let stream = match format {
            SampleFormat::F32 => self.build::<f32>(&device, config),
            SampleFormat::I16 => self.build::<i16>(&device, config),
            SampleFormat::I32 => self.build::<i32>(&device, config),
            SampleFormat::U16 => self.build::<u16>(&device, config),
            other => return Err(format!("出力の形式 {other} には対応していません")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        let name = device
            .description()
            .map_or_else(|_| "既定の出力先".to_owned(), |d| d.to_string());
        log::info!("出力先: {name}({} Hz)", config.sample_rate);
        Ok(stream)
    }

    // cpal の enum は #[non_exhaustive]
    #[expect(clippy::wildcard_enum_match_arm)]
    fn build<T: SizedSample + FromSample<f32>>(
        &self,
        device: &Device,
        config: StreamConfig,
    ) -> Result<cpal::Stream, cpal::Error> {
        let engine = self.engine.clone();
        let broken = self.broken.clone();
        let channels = usize::from(config.channels.max(1));
        let mut stereo = Vec::new();
        device.build_output_stream(
            config,
            move |out: &mut [T], _| {
                stereo.resize(out.len() / channels * 2, 0.0);
                match engine.try_lock() {
                    Ok(mut engine) => engine.fill(&mut stereo),
                    Err(_) => stereo.fill(0.0),
                }
                spread(&stereo, out, channels);
            },
            move |e| match e.kind() {
                ErrorKind::Xrun => log::debug!("音が途切れました: {e}"),
                ErrorKind::RealtimeDenied => log::debug!("{e}"),
                _ => {
                    log::warn!("音の出力が切れました: {e}");
                    broken.store(true, Ordering::Relaxed);
                }
            },
            None,
        )
    }
}

/// 1ch なら左右を混ぜ、3ch 目からは無音にする
fn spread<T: SizedSample + FromSample<f32>>(stereo: &[f32], out: &mut [T], channels: usize) {
    for (lr, frame) in stereo.chunks_exact(2).zip(out.chunks_exact_mut(channels)) {
        if channels == 1 {
            frame[0] = T::from_sample((lr[0] + lr[1]) * 0.5);
        } else {
            for (c, x) in frame.iter_mut().enumerate() {
                *x = T::from_sample(lr.get(c).copied().unwrap_or(0.0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreads_to_any_channel_count() {
        let mut mono = [0.0f32; 2];
        spread(&[1.0, 0.0, 0.5, 0.5], &mut mono, 1);
        assert_eq!(mono, [0.5, 0.5]);
        let mut quad = [9.0f32; 4];
        spread(&[0.25, -0.25], &mut quad, 4);
        assert_eq!(quad, [0.25, -0.25, 0.0, 0.0]);
    }
}
