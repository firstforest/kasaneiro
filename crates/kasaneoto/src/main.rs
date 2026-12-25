//! かさねおと: かさねいろから届く合図で音を鳴らす常駐ツール。

mod args;
mod engine;
mod output;
mod performance;
mod settings_file;

use args::Source;
use engine::{Engine, Message};
use performance::Performance;
use settings_file::SettingsFile;
use std::path::Path;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

/// 記録が終わってから、余韻と和音の変わり目を聴く時間(秒)
const TAIL_SECS: f32 = 6.0;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_target(false)
        .init();
    if let Err(e) = run() {
        log::error!("{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args = match args::parse(std::env::args().skip(1))? {
        Some(args) => args,
        None => {
            println!("{}", args::USAGE);
            return Ok(());
        }
    };
    store::assets::seed_default_assets();
    let mut settings = SettingsFile::open(&args.settings)?;
    if let Source::Render { strokes, wav } = &args.source {
        let performance = Performance::load(strokes, args.canvas, args.layers)?;
        return render(performance, settings.load()?, wav);
    }

    let (tx, rx) = channel();
    let engine = Engine::new(settings.load()?, rx);
    let mut speaker = output::Speaker::new(engine, args.buffer);
    let source = args.source.clone();
    let feeder = {
        let tx = tx.clone();
        let args = args.clone();
        std::thread::spawn(move || match source {
            Source::Play { strokes } => repeat(&strokes, &args, &tx),
            Source::Listen | Source::Render { .. } => listen(args.port, &tx),
        })
    };
    loop {
        speaker.keep_open();
        if let Some(changed) = settings.poll() {
            match changed {
                Ok(s) => {
                    log::info!("設定を読み直しました: {}", settings.path().display());
                    let _ = tx.send(Message::Settings(Box::new(s)));
                }
                Err(e) => log::error!("{e}(前の設定のまま鳴らします)"),
            }
        }
        if feeder.is_finished() {
            return feeder
                .join()
                .unwrap_or_else(|_| Err("合図の受け取りが異常終了しました".to_owned()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn listen(port: u16, tx: &Sender<Message>) -> Result<(), String> {
    let receiver = cue_link::Receiver::bind(port, Duration::from_millis(500))?;
    log::info!("かさねいろを待っています(ポート {port})。終わるには Ctrl+C");
    let mut connected = false;
    let mut last_error = None;
    loop {
        match receiver.recv() {
            Some(Ok(cue)) => {
                if !std::mem::replace(&mut connected, true) {
                    log::info!("かさねいろから合図が届きました");
                }
                last_error = None;
                if tx.send(Message::Cue(cue)).is_err() {
                    return Ok(());
                }
            }
            Some(Err(e)) if last_error.as_ref() != Some(&e) => {
                log::warn!("{e}");
                last_error = Some(e);
            }
            Some(Err(_)) | None => {}
        }
    }
}

/// 記録を実時間で繰り返し流す。1回ごとに乾いた層が1枚増える
fn repeat(strokes: &str, args: &args::Args, tx: &Sender<Message>) -> Result<(), String> {
    log::info!("記録「{strokes}」を繰り返します。終わるには Ctrl+C");
    let mut performance = Performance::load(strokes, args.canvas, args.layers)?;
    loop {
        let start = Instant::now();
        let mut ticks = 0u32;
        while let Some(cues) = performance.tick() {
            for cue in cues {
                if tx.send(Message::Cue(cue)).is_err() {
                    return Ok(());
                }
            }
            ticks += 1;
            let due = start + Duration::from_secs_f64(f64::from(ticks) / 60.0);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
        std::thread::sleep(Duration::from_secs_f32(TAIL_SECS));
        performance.restart()?;
    }
}

fn render(
    mut performance: Performance,
    settings: music::MusicSettings,
    wav: &Path,
) -> Result<(), String> {
    const RATE: u32 = 48000;
    const TICK: usize = RATE as usize / 60;
    let bad = |e: hound::Error| format!("{} に書けません: {e}", wav.display());
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(wav, spec).map_err(bad)?;
    let (tx, rx) = channel();
    let mut engine = Engine::new(settings, rx);
    engine.set_rate(RATE);
    let mut block = [0.0f32; TICK * 2];
    let mut tail = (TAIL_SECS * 60.0) as u32;
    let started = Instant::now();
    let mut ticks = 0u32;
    while tail > 0 {
        match performance.tick() {
            Some(cues) => {
                for cue in cues {
                    let _ = tx.send(Message::Cue(cue));
                }
            }
            None => tail -= 1,
        }
        engine.fill(&mut block);
        for x in block {
            writer
                .write_sample((x * f32::from(i16::MAX)) as i16)
                .map_err(bad)?;
        }
        ticks += 1;
    }
    writer.finalize().map_err(bad)?;
    let secs = f64::from(ticks) / 60.0;
    log::info!(
        "{} に {secs:.1} 秒を書き出しました(計算は実時間の {:.1}%)",
        wav.display(),
        started.elapsed().as_secs_f64() / secs * 100.0
    );
    Ok(())
}
