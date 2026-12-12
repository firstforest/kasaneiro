//! ストローク記録の動画書き出し。
//!
//! 画面のキャンバスとは別に [`HeadlessCanvas`] を作り、アプリの再生(H5)と同じ経路で記録を流す。
//! 1シミュレーションフレーム = 動画の1フレームとして見た目([`HeadlessCanvas::snapshot`])を読み戻し、
//! 外部の ffmpeg の stdin へ生の RGBA で流して MP4(H.264)にする。
//! 書き出しは別スレッドで走らせ、UI は [`VideoJob`] で進捗を見て、取り消せる。
//!
//! 制作過程の動画([`encode_journal`])は、制作過程の記録([`crate::journal`])を同じく headless で
//! 流し直し、一定のステップ数ごとに1コマ撮って、決めた長さの早回しにする。

use crate::headless::HeadlessCanvas;
use crate::journal::{self, Replay};
use crate::replay::{Player, Recording};
use eframe::egui_wgpu::wgpu;
use paint_core::load::BrushFrame;
use paint_core::sim::{CanvasSpec, SimParams};
use pigment::Palette;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::JoinHandle;

/// 動画のフレームレート。記録のフレーム番号はアプリの描画フレームなので、一般的なモニタの 60Hz に合わせる
pub const VIDEO_FPS: u32 = 60;

/// 再生し終えてから撮り続けるフレーム数。最後のストロークのにじみ・広がりが落ち着くまでを映す
pub const TAIL_FRAMES: u32 = 2 * VIDEO_FPS;

/// ffmpeg の実行ファイルを上書き指定する環境変数
pub const FFMPEG_ENV: &str = "KASANEIRO_FFMPEG";

/// 書き出しの条件。キャンバスの寸法・パラメータは書き出し開始時のアプリの値を写す
#[derive(Clone)]
pub struct VideoSettings {
    pub canvas: CanvasSpec,
    pub params: SimParams,
    pub steps_per_frame: u32,
    pub fps: u32,
    pub tail_frames: u32,
}

/// 動画の出力先ディレクトリ
pub fn videos_dir() -> PathBuf {
    crate::assets::base_dir().join("videos")
}

/// 使う ffmpeg: 環境変数 [`FFMPEG_ENV`] → exe(開発時はリポジトリ)隣の ffmpeg → PATH の ffmpeg
pub fn ffmpeg_path() -> PathBuf {
    if let Some(p) = std::env::var_os(FFMPEG_ENV) {
        return PathBuf::from(p);
    }
    let local = crate::assets::base_dir().join(if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    });
    if local.is_file() {
        return local;
    }
    PathBuf::from("ffmpeg")
}

/// 記録の再生にかかるフレーム数(最後の点のフレーム + 1)
pub fn replay_frames(recording: &Recording) -> u32 {
    recording
        .strokes
        .iter()
        .flat_map(|s| s.points.iter())
        .map(|p| p.frame + 1)
        .max()
        .unwrap_or(0)
}

/// 書き出しの進捗を共有する
#[derive(Default)]
pub struct Progress {
    /// 書き終えたフレーム数
    pub done: AtomicU32,
    /// 立っていたら次のフレームの前で打ち切る
    pub cancel: AtomicBool,
}

/// `canvas` で記録を再生しながら `path` へ動画を書き出す。`canvas` は白紙・記録時パレット設定済みのもの。
/// 取り消されたら書きかけのファイルを消して Err を返す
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

/// stdin に生の RGBA を受けて H.264 の MP4 を書く ffmpeg の子プロセス
struct Ffmpeg {
    child: Child,
    stdin: Option<std::process::ChildStdin>,
    /// stderr はパイプが詰まらないよう別スレッドで読み切り、失敗時のメッセージに使う
    stderr: Option<JoinHandle<String>>,
}

impl Ffmpeg {
    /// `filter` は ffmpeg の映像フィルタ(-vf)。None ならそのままの大きさで書く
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

    /// 書き出しをやめる。入力を閉じて ffmpeg が自分で終わるのを待つ(呼び出し側が書きかけを消す)。
    /// kill はしない: ffmpeg がラッパー(mise の shim など)越しに起動されていると、kill が届くのは
    /// ラッパーだけで、本体が書きかけのファイルを開いたまま残る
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

/// 制作過程の動画のフレームレート(早回しなので 30fps で足りる)
pub const TIMELAPSE_FPS: u32 = 30;

/// 制作過程の動画の最後に、仕上がった絵を止めて映す秒数
pub const TIMELAPSE_HOLD_SECS: u32 = 2;

/// 制作過程の動画の長辺の上限(画素)。これより大きいキャンバスは縮めて書く
const TIMELAPSE_MAX_SIDE: u32 = 1920;

/// 制作過程の動画の1コマあたりのシミュレーションのステップ数。記録の長さ `total_steps` を
/// `secs` 秒に収める(1 より小さくはしない = 短い記録は等速より遅くしない)
pub fn timelapse_stride(total_steps: u64, secs: u32) -> u64 {
    total_steps
        .div_ceil((secs.max(1) * TIMELAPSE_FPS) as u64)
        .max(1)
}

/// 制作過程の記録 `journal` を流し直しながら、`secs` 秒ほどの早回しの動画を `path` へ書く。
/// `base` は記録の起点の作品ファイル(起点が白紙なら None)、`format` は表示先フォーマット
/// (アプリの画面と同じ色で焼く)。進捗は流し終えたステップ数。取り消されたら書きかけを消して Err
#[allow(clippy::too_many_arguments)]
pub fn encode_journal(
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    journal: &[u8],
    base: Option<&[u8]>,
    secs: u32,
    path: &Path,
    progress: &Progress,
) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
    }
    let stride = timelapse_stride(journal::total_steps(journal)?, secs);
    let (mut replay, mut canvas) = Replay::start(journal, device, queue, format, base)?;
    let spec = canvas.spec();
    // 長辺を上限に収め、H.264(yuv420p)が受け付ける偶数の寸法にする
    let filter = format!(
        "scale='if(gt(iw,ih),min(iw,{m}),-2)':'if(gt(iw,ih),-2,min(ih,{m}))'",
        m = TIMELAPSE_MAX_SIDE
    );
    let mut ffmpeg = Ffmpeg::spawn(spec.width, spec.height, TIMELAPSE_FPS, Some(&filter), path)?;
    let result = (|| {
        // 起点の絵を最初の1コマにする
        ffmpeg.write_frame(&canvas.snapshot()?.rgba)?;
        let mut since_shot = 0u64;
        while let Some(steps) = replay.step(&mut canvas)? {
            if progress.cancel.load(Ordering::Relaxed) {
                return Err("動画の書き出しを取り消しました".to_owned());
            }
            since_shot += steps as u64;
            if since_shot >= stride {
                since_shot = 0;
                ffmpeg.write_frame(&canvas.snapshot()?.rgba)?;
            }
            progress.done.fetch_add(steps, Ordering::Relaxed);
        }
        // 仕上がった絵で止める
        let last = canvas.snapshot()?;
        for _ in 0..TIMELAPSE_HOLD_SECS * TIMELAPSE_FPS {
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

/// 別スレッドで走っている書き出し
pub struct VideoJob {
    pub name: String,
    pub path: PathBuf,
    /// 予定の総フレーム数(再生 + 余韻)
    pub total: u32,
    progress: Arc<Progress>,
    handle: Option<JoinHandle<Result<(), String>>>,
}

impl VideoJob {
    /// 書き出しを始める。`device` / `queue` は画面と共有してよい(キャンバスは別に作る)
    pub fn spawn(
        device: wgpu::Device,
        queue: wgpu::Queue,
        name: String,
        recording: Recording,
        palette: Palette,
        settings: VideoSettings,
        path: PathBuf,
    ) -> Self {
        let total = replay_frames(&recording) + settings.tail_frames;
        let progress = Arc::new(Progress::default());
        let shared = Arc::clone(&progress);
        let out = path.clone();
        let handle = std::thread::spawn(move || {
            let mut canvas = HeadlessCanvas::new(device, queue, settings.canvas)?;
            canvas.params = settings.params;
            canvas.steps_per_frame = settings.steps_per_frame;
            canvas.set_palette(palette);
            encode(&mut canvas, recording, &settings, &out, &shared)
        });
        Self {
            name,
            path,
            total,
            progress,
            handle: Some(handle),
        }
    }

    /// 制作過程の動画の書き出しを始める([`encode_journal`] を別スレッドで走らせる)。
    /// 進捗の単位はシミュレーションのステップ数
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_journal(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        name: String,
        journal: Vec<u8>,
        base: Option<PathBuf>,
        secs: u32,
        path: PathBuf,
    ) -> Self {
        let total = journal::total_steps(&journal)
            .unwrap_or(0)
            .min(u32::MAX as u64) as u32;
        let progress = Arc::new(Progress::default());
        let shared = Arc::clone(&progress);
        let out = path.clone();
        let handle = std::thread::spawn(move || {
            let base = match &base {
                Some(p) => Some(
                    std::fs::read(p).map_err(|e| format!("{} を読めません: {e}", p.display()))?,
                ),
                None => None,
            };
            encode_journal(
                device,
                queue,
                format,
                &journal,
                base.as_deref(),
                secs,
                &out,
                &shared,
            )
        });
        Self {
            name,
            path,
            total,
            progress,
            handle: Some(handle),
        }
    }

    /// 書き終えたフレーム数(制作過程の動画では流し終えたステップ数)
    pub fn done(&self) -> u32 {
        self.progress.done.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }

    /// 終わっていれば結果を返す(1回だけ)。走っている間は None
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
