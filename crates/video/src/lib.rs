mod progress;

use ::brush::load::BrushFrame;
use ::replay::{Player, Recording};
use canvas::CanvasSpec;
use gpu::headless::HeadlessCanvas;
use gpu::journal_replay::Replay;
use gpu::wgpu;
use params::SimParams;
use pigment::Palette;
pub use progress::{Progress, Stage};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use timelapse::Pace;

/// 記録のフレーム番号はシミュの刻み(1/60 秒)
pub const VIDEO_FPS: u32 = 60;

/// 最後のストロークのにじみ・広がりが落ち着くまでを映す
pub const TAIL_FRAMES: u32 = 2 * VIDEO_FPS;

pub const FFMPEG_ENV: &str = "KASANEIRO_FFMPEG";

#[derive(Clone)]
pub struct VideoSettings {
    pub canvas: CanvasSpec,
    pub params: SimParams,
    pub steps_per_frame: u32,
    pub fps: u32,
    pub tail_frames: u32,
}

pub fn videos_dir() -> PathBuf {
    store::assets::base_dir().join("videos")
}

pub fn ffmpeg_path() -> PathBuf {
    if let Some(p) = std::env::var_os(FFMPEG_ENV) {
        return PathBuf::from(p);
    }
    let local = store::assets::base_dir().join(if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    });
    if local.is_file() {
        return local;
    }
    PathBuf::from("ffmpeg")
}

pub fn replay_frames(recording: &Recording) -> u32 {
    recording
        .strokes
        .iter()
        .flat_map(|s| s.points.iter())
        .map(|p| p.frame + 1)
        .max()
        .unwrap_or(0)
}

/// `canvas` は白紙・記録時パレット設定済みのもの
pub fn encode(
    canvas: &mut HeadlessCanvas,
    recording: Recording,
    settings: &VideoSettings,
    path: &Path,
    progress: &Progress,
) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
    }
    let spec = canvas.spec();
    let mut ffmpeg = Ffmpeg::spawn(spec.width, spec.height, settings.fps, None, path)?;
    let mut player = Some(Player::new(recording));
    let mut tail = 0;
    let result = (|| {
        loop {
            if progress.cancel.load(Ordering::Relaxed) {
                return Err("動画の書き出しを取り消しました".to_owned());
            }
            let mut splats = Vec::new();
            let mut brush = BrushFrame::default();
            match &mut player {
                Some(p) => {
                    if !p.advance(&mut canvas.params, &mut splats, &mut brush) {
                        player = None;
                    }
                }
                None if tail < settings.tail_frames => tail += 1,
                None => return Ok(()),
            }
            canvas.frame(splats, brush);
            let image = canvas.snapshot()?;
            ffmpeg.write_frame(&image.rgba)?;
            progress.done.fetch_add(1, Ordering::Relaxed);
        }
    })();
    match result {
        Ok(()) => ffmpeg.finish(),
        Err(e) => {
            ffmpeg.abort();
            let _ = std::fs::remove_file(path);
            Err(e)
        }
    }
}

struct Ffmpeg {
    child: Child,
    stdin: Option<std::process::ChildStdin>,
    /// パイプが詰まらないよう別スレッドで読み切り、失敗時のメッセージに使う
    stderr: Option<JoinHandle<String>>,
}

impl Ffmpeg {
    fn spawn(
        width: u32,
        height: u32,
        fps: u32,
        filter: Option<&str>,
        path: &Path,
    ) -> Result<Self, String> {
        let exe = ffmpeg_path();
        let mut cmd = Command::new(&exe);
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "rawvideo", "-pix_fmt", "rgba"])
            .args(["-s", &format!("{width}x{height}")])
            .args(["-framerate", &fps.to_string()])
            .args(["-i", "-"]);
        if let Some(filter) = filter {
            cmd.args(["-vf", filter]);
        }
        cmd.args(["-c:v", "libx264", "-preset", "medium", "-crf", "18"])
            .args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"])
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            // GUI アプリから起動したときにコンソールウィンドウを開かせない(CREATE_NO_WINDOW)
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().map_err(|e| {
            format!(
                "ffmpeg を起動できません({}: {e})。ffmpeg を PATH に通すか、exe の隣に置くか、環境変数 {FFMPEG_ENV} で場所を指定してください",
                exe.display()
            )
        })?;
        let stdin = child.stdin.take();
        let stderr = child.stderr.take().map(|mut err| {
            std::thread::spawn(move || {
                let mut s = String::new();
                let _ = err.read_to_string(&mut s);
                s
            })
        });
        Ok(Self {
            child,
            stdin,
            stderr,
        })
    }

    fn write_frame(&mut self, rgba: &[u8]) -> Result<(), String> {
        let stdin = self.stdin.as_mut().ok_or("ffmpeg の入力が閉じています")?;
        if let Err(e) = stdin.write_all(rgba) {
            // 書き込みの失敗は ffmpeg 側が落ちたとき。理由は stderr にある
            self.stdin = None;
            let _ = self.child.wait();
            return Err(format!(
                "ffmpeg への書き込みに失敗: {e}\n{}",
                self.take_stderr()
            ));
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(), String> {
        self.stdin = None; // EOF で ffmpeg に書き終わりを伝える
        let status = self
            .child
            .wait()
            .map_err(|e| format!("ffmpeg の終了待ちに失敗: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "ffmpeg が失敗しました({status})\n{}",
                self.take_stderr()
            ))
        }
    }

    /// kill はしない: ffmpeg がラッパー(mise の shim など)越しに起動されていると、kill が届くのはラッパーだけで、
    /// 本体が書きかけのファイルを開いたまま残る
    fn abort(mut self) {
        self.stdin = None;
        let _ = self.child.wait();
    }

    fn take_stderr(&mut self) -> String {
        self.stderr
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default()
            .trim()
            .to_owned()
    }
}

const TIMELAPSE_MAX_SIDE: u32 = 1920;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelapseSettings {
    pub pace: Pace,
    pub shorten_waits: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn encode_journal(
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    journal: &[u8],
    base: Option<&[u8]>,
    settings: TimelapseSettings,
    path: &Path,
    progress: &Progress,
) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
    }
    let mut shutter = journal::outline(journal)?
        .plan(settings.pace, settings.shorten_waits)
        .into_shutter();
    let (mut replay, mut canvas) = Replay::start(
        journal,
        device,
        queue,
        format,
        store::assets::shader_dir(),
        base,
    )?;
    let spec = canvas.spec();
    // H.264(yuv420p)は偶数の寸法しか受け付けない
    let filter = format!(
        "scale='if(gt(iw,ih),min(iw,{m}),-2)':'if(gt(iw,ih),-2,min(ih,{m}))'",
        m = TIMELAPSE_MAX_SIDE
    );
    let mut ffmpeg = Ffmpeg::spawn(spec.width, spec.height, timelapse::FPS, Some(&filter), path)?;
    let result = (|| {
        ffmpeg.write_frame(&canvas.snapshot()?.rgba)?;
        while let Some(steps) = replay.step(&mut canvas)? {
            if progress.cancel.load(Ordering::Relaxed) {
                return Err("動画の書き出しを取り消しました".to_owned());
            }
            let shots = shutter.advance(u64::from(steps));
            if shots > 0 {
                let image = canvas.snapshot()?;
                for _ in 0..shots {
                    ffmpeg.write_frame(&image.rgba)?;
                }
            }
            progress.done.fetch_add(steps, Ordering::Relaxed);
        }
        let last = canvas.snapshot()?;
        for _ in 0..timelapse::HOLD_SECS * timelapse::FPS {
            ffmpeg.write_frame(&last.rgba)?;
        }
        Ok(())
    })();
    match result {
        Ok(()) => ffmpeg.finish(),
        Err(e) => {
            ffmpeg.abort();
            let _ = std::fs::remove_file(path);
            Err(e)
        }
    }
}

pub struct VideoJob {
    path: PathBuf,
    total: u32,
    progress: Arc<Progress>,
    handle: Option<JoinHandle<Result<(), String>>>,
}

impl VideoJob {
    /// `write` は進捗を `total` まで進めながら `path` へ書く
    pub fn run(
        path: PathBuf,
        total: u32,
        write: impl FnOnce(&Path, &Progress) -> Result<(), String> + Send + 'static,
    ) -> Self {
        let progress = Arc::new(Progress::default());
        let shared = Arc::clone(&progress);
        let out = path.clone();
        Self {
            path,
            total,
            progress,
            handle: Some(std::thread::spawn(move || write(&out, &shared))),
        }
    }

    /// `device` / `queue` は画面と共有してよい(キャンバスは別に作る)
    pub fn spawn(
        device: wgpu::Device,
        queue: wgpu::Queue,
        recording: Recording,
        palette: Palette,
        settings: VideoSettings,
        path: PathBuf,
    ) -> Self {
        let total = replay_frames(&recording) + settings.tail_frames;
        Self::run(path, total, move |out, progress| {
            let mut canvas =
                HeadlessCanvas::new(device, queue, store::assets::shader_dir(), settings.canvas)?;
            canvas.params = settings.params;
            canvas.steps_per_frame = settings.steps_per_frame;
            canvas.set_palette(palette);
            encode(&mut canvas, recording, &settings, out, progress)
        })
    }

    /// 進捗の単位はシミュレーションのステップ数
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_journal(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        journal: Vec<u8>,
        base: Option<PathBuf>,
        settings: TimelapseSettings,
        path: PathBuf,
    ) -> Self {
        let total = journal::outline(&journal)
            .map_or(0, |outline| outline.steps())
            .min(u32::MAX as u64) as u32;
        Self::run(path, total, move |out, progress| {
            let base = match &base {
                Some(p) => Some(
                    std::fs::read(p).map_err(|e| format!("{} を読めません: {e}", p.display()))?,
                ),
                None => None,
            };
            // 選んだ動画を上書きするとき、取り消しや失敗で元の動画を失わないようにする
            let unfinished = out.with_extension("part.mp4");
            encode_journal(
                device,
                queue,
                format,
                &journal,
                base.as_deref(),
                settings,
                &unfinished,
                progress,
            )
            .and_then(|()| {
                std::fs::rename(&unfinished, out)
                    .map_err(|e| format!("{} へ置き換えられません: {e}", out.display()))
            })
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&unfinished);
            })
        })
    }

    pub fn stage(&self) -> Stage {
        self.progress.at(self.total)
    }

    pub fn cancel(&self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }

    pub fn poll(&mut self) -> Option<Result<PathBuf, String>> {
        if !self.handle.as_ref()?.is_finished() {
            return None;
        }
        let result = match self.handle.take()?.join() {
            Ok(r) => r.map(|()| self.path.clone()),
            Err(_) => Err("動画の書き出しスレッドが異常終了しました".to_owned()),
        };
        Some(result)
    }
}
