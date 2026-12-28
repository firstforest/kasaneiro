//! ffmpeg が起動できない環境では何もせず通す

use ::tool::WetTool;
use params::SimParams;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use test_engine::*;
use timelapse::Pace;
use video::{Progress, TimelapseSettings, VideoSettings};

fn ffmpeg_available() -> bool {
    let ok = Command::new(video::ffmpeg_path())
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("ffmpeg が見つからないので動画書き出しのテストを飛ばします");
    }
    ok
}

/// コマ1つにつき1行出る形式へ流して数える
fn video_frames(path: &std::path::Path) -> u64 {
    let out = Command::new(video::ffmpeg_path())
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "framecrc", "-"])
        .output()
        .unwrap();
    let lines = String::from_utf8(out.stdout).unwrap();
    lines.lines().filter(|l| !l.starts_with('#')).count() as u64
}

fn out_path(name: &str) -> PathBuf {
    e2e_dir().join(format!("{name}.mp4"))
}

fn settings() -> VideoSettings {
    VideoSettings {
        canvas: canvas::CanvasSpec::square(512),
        params: SimParams::default(),
        steps_per_frame: 1,
        fps: video::VIDEO_FPS,
        tail_frames: 10,
    }
}

#[test]
fn exports_replay_to_mp4() {
    if !ffmpeg_available() {
        return;
    }
    let rec = recording(vec![
        hstroke(WetTool::Paint, 0, 120.0, 390.0, 230.0, 0),
        hstroke(WetTool::Paint, 1, 120.0, 390.0, 258.0, 60),
    ]);
    let expected = video::replay_frames(&rec) + settings().tail_frames;
    let path = out_path("replay_video");
    let progress = Progress::default();
    let mut c = canvas();
    video::encode(&mut c, rec, &settings(), &path, &progress).unwrap();

    let done = progress.done.load(Ordering::Relaxed);
    assert!(
        (expected..=expected + 1).contains(&done),
        "フレーム数が合わない: {done}(予定 {expected})"
    );
    let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    assert!(len > 0, "{} が空", path.display());
    let last = c.snapshot().unwrap().mean_rgb(200, 220, 310, 270);
    assert!(
        lightness(last) < 0.9,
        "ストロークが描かれていない: {last:?}"
    );
}

#[test]
fn cancel_removes_partial_file() {
    if !ffmpeg_available() {
        return;
    }
    let rec = recording(vec![hstroke(WetTool::Paint, 0, 120.0, 390.0, 230.0, 0)]);
    let path = out_path("replay_video_cancel");
    let progress = Progress::default();
    progress.cancel.store(true, Ordering::Relaxed);
    let err = video::encode(&mut canvas(), rec, &settings(), &path, &progress).unwrap_err();
    assert!(err.contains("取り消し"), "{err}");
    assert!(!path.exists(), "書きかけ {} が残っている", path.display());
}

#[test]
fn exports_journal_timelapse() {
    if !ffmpeg_available() {
        return;
    }
    let mut c = canvas();
    c.start_journal().unwrap();
    c.play(recording(vec![
        hstroke(WetTool::Paint, 0, 120.0, 390.0, 230.0, 0),
        hstroke(WetTool::Paint, 1, 120.0, 390.0, 258.0, 60),
    ]));
    c.bake_dry().unwrap();
    c.play(recording(vec![hstroke(
        WetTool::Paint,
        2,
        150.0,
        350.0,
        244.0,
        0,
    )]));
    c.idle(200);
    c.steps_per_frame = 7;
    c.play(recording(vec![hstroke(
        WetTool::Paint,
        1,
        150.0,
        350.0,
        300.0,
        0,
    )]));
    let journal = c.journal_bytes().unwrap();
    let total = ::journal::outline(&journal).unwrap().steps();
    assert!(total > 300, "記録が短すぎる: {total}");
    let settings = TimelapseSettings {
        pace: Pace::Speed(2),
        shorten_waits: true,
    };

    let shared = test_gpu();
    let path = out_path("journal_timelapse");
    let progress = Progress::default();
    video::encode_journal(
        shared.device.clone(),
        shared.queue.clone(),
        TARGET_FORMAT,
        &journal,
        None,
        settings,
        &path,
        &progress,
    )
    .unwrap();
    assert_eq!(progress.done.load(Ordering::Relaxed) as u64, total);
    let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    assert!(len > 0, "{} が空", path.display());
    let shots = ::journal::outline(&journal)
        .unwrap()
        .plan(settings.pace, settings.shorten_waits)
        .into_shutter()
        .advance(total);
    let first_picture = 1;
    let hold = u64::from(timelapse::HOLD_SECS * timelapse::FPS);
    assert_eq!(video_frames(&path), first_picture + shots + hold);

    let cancel_path = out_path("journal_timelapse_cancel");
    let cancelled = Progress::default();
    cancelled.cancel.store(true, Ordering::Relaxed);
    let err = video::encode_journal(
        shared.device.clone(),
        shared.queue.clone(),
        TARGET_FORMAT,
        &journal,
        None,
        settings,
        &cancel_path,
        &cancelled,
    )
    .unwrap_err();
    assert!(err.contains("取り消し"), "{err}");
    assert!(!cancel_path.exists());
}
