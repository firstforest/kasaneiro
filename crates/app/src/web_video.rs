//! Web 版の制作過程の動画。画面のキャンバスで記録を流し直して撮るので、始める前に絵を取り出しておき、終わったら戻す

use crate::ui::{confirm_modal, finger_spacing};
use crate::web_awake::ScreenAwake;
use crate::web_codecs::{Movie, supported_config};
use crate::web_files::{blob_of, download_blob, read_blob};
use crate::{FileModal, PaintApp};
use eframe::egui;
use gpu::Readback;
use js_sys::{Array, Date, Object, Uint8Array};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use studio::filming::{Filmed, Filming};
use video::{Progress, TimelapseSettings};
use wasm_bindgen_futures::spawn_local;
use work::WorkFile;

const BAR_WIDTH: f32 = 320.0;
/// GPU がこれより長く続けて計算すると、取り消しなどの画面の反応が遅れる
const BATCH_MS: f64 = 30.0;
const BATCHES_IN_FLIGHT: u32 = 3;
const IMAGES_IN_FLIGHT: usize = 4;
const FRAMES_TO_ENCODE: u32 = 12;
const CPU_MS_PER_FRAME: f64 = 24.0;
const MAX_STEPS_PER_BATCH: f64 = 240.0;

type Arriving<T> = Rc<RefCell<Option<Result<T, String>>>>;

pub(crate) struct WebVideo {
    file_name: String,
    settings: TimelapseSettings,
    stage: Stage,
    progress: Progress,
    total: u32,
    started_at: Option<f64>,
    awake: ScreenAwake,
}

enum Stopped {
    Cancelled,
    Failed(String),
}

impl From<String> for Stopped {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

enum Stage {
    Preparing {
        work: Readback<WorkFile>,
        config: Arriving<Object>,
    },
    Filming(Box<Shooting>),
    Restoring {
        filming: Filming,
        before: Arriving<Vec<u8>>,
        movie: Result<web_sys::Blob, Stopped>,
    },
    Ready(Finished),
    /// 次の段へ移る間だけ
    Moving,
}

struct Finished {
    movie: web_sys::Blob,
    saved: Option<Result<(), String>>,
    asking_to_discard: bool,
}

impl Finished {
    fn is_saved(&self) -> bool {
        matches!(self.saved, Some(Ok(())))
    }
}

struct Shooting {
    filming: Filming,
    movie: Movie,
    images: VecDeque<(u32, Readback<Vec<u8>>)>,
    ended: bool,
    flushing: bool,
    pace: GpuPace,
    before: web_sys::Blob,
}

/// GPU の計算を、画面が固まらず、手も空かない量ずつ頼む
struct GpuPace {
    steps_per_batch: f64,
    in_flight: Arc<AtomicU32>,
    timing: Arc<Mutex<BatchTiming>>,
}

#[derive(Default)]
struct BatchTiming {
    last_done: f64,
    last_batch: Option<(f64, u32)>,
}

impl Default for GpuPace {
    fn default() -> Self {
        Self {
            steps_per_batch: 4.0,
            in_flight: Arc::default(),
            timing: Arc::default(),
        }
    }
}

impl GpuPace {
    fn steps_for_next_batch(&mut self) -> Option<u32> {
        if let Some((ms, steps)) = self.timing.lock().unwrap().last_batch.take() {
            let fits = f64::from(steps) * BATCH_MS / ms.max(0.1);
            let fits = fits.clamp(self.steps_per_batch * 0.5, self.steps_per_batch * 1.5);
            self.steps_per_batch = fits.clamp(1.0, MAX_STEPS_PER_BATCH);
        }
        let free = self.in_flight.load(Ordering::Relaxed) < BATCHES_IN_FLIGHT;
        free.then_some(self.steps_per_batch as u32)
    }

    fn batch_sent(&self, queue: &gpu::wgpu::Queue, steps: u32) {
        self.in_flight.fetch_add(1, Ordering::Relaxed);
        let (in_flight, timing) = (self.in_flight.clone(), self.timing.clone());
        let sent = Date::now();
        queue.on_submitted_work_done(move || {
            in_flight.fetch_sub(1, Ordering::Relaxed);
            let mut timing = timing.lock().unwrap();
            let now = Date::now();
            timing.last_batch = Some((now - timing.last_done.max(sent), steps));
            timing.last_done = now;
        });
    }
}

impl WebVideo {
    fn cancelling(&self) -> bool {
        self.progress.cancel.load(Ordering::Relaxed)
    }
}

impl PaintApp {
    pub(crate) fn is_filming(&self) -> bool {
        self.web_video.is_some()
    }

    pub(crate) fn ask_save_timelapse(&mut self) {
        if self.web_files.is_saving() {
            self.show_file_error("前の保存がまだ終わっていません".to_owned());
            return;
        }
        if self.web_files.exporting_image() {
            self.show_file_error("前の画像の書き出しがまだ終わっていません".to_owned());
            return;
        }
        self.studio.stop_fast_forward();
        self.studio.confirm_selection();
        self.studio.cancel_lasso();
        let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let canvas = self.studio.canvas_spec();
        let config = Arriving::default();
        arrive(&config, supported_config(canvas.width, canvas.height));
        self.web_video = Some(WebVideo {
            file_name: format!("{stamp}_{}_制作過程.mp4", self.picture_name()),
            settings: self.timelapse.settings,
            stage: Stage::Preparing {
                work: self.studio.begin_export_work(),
                config,
            },
            progress: Progress::default(),
            total: 0,
            started_at: None,
            awake: ScreenAwake::default(),
        });
        self.file_modal = Some(FileModal::Filming);
    }

    pub(crate) fn poll_web_video(&mut self) {
        let Some(mut video) = self.web_video.take() else {
            return;
        };
        if !matches!(video.stage, Stage::Ready(_)) {
            video.awake.keep();
        }
        let stage = std::mem::replace(&mut video.stage, Stage::Moving);
        match self.advance_web_video(&mut video, stage) {
            Ok(stage) => {
                video.stage = stage;
                self.web_video = Some(video);
            }
            Err(Stopped::Cancelled) => {
                self.file_modal = None;
                self.status_msg = Some("動画の書き出しを取り消しました".to_owned());
            }
            Err(Stopped::Failed(e)) => {
                self.show_file_error(format!("動画の書き出しに失敗: {e}"));
            }
        }
    }

    /// Err は、絵が画面に戻っている(か、まだ何も変えていない・戻せなかった)ときだけ返す
    fn advance_web_video(&mut self, video: &mut WebVideo, stage: Stage) -> Result<Stage, Stopped> {
        match stage {
            Stage::Preparing { mut work, config } => {
                if video.cancelling() {
                    return Err(Stopped::Cancelled);
                }
                if config.borrow().is_none() {
                    return Ok(Stage::Preparing { work, config });
                }
                let Some(file) = work.poll() else {
                    return Ok(Stage::Preparing { work, config });
                };
                let config = config
                    .take()
                    .ok_or_else(|| "動画の形式を決められません".to_owned())??;
                Ok(self.start_filming(video, file?, &config)?)
            }
            Stage::Filming(mut shooting) => match self.shoot(video, &mut shooting) {
                Ok(None) => Ok(Stage::Filming(shooting)),
                Ok(Some(movie)) => Ok(restoring(*shooting, Ok(movie))),
                Err(e) => Ok(restoring(*shooting, Err(e))),
            },
            Stage::Restoring {
                filming,
                before,
                movie,
            } => {
                let Some(bytes) = before.take() else {
                    return Ok(Stage::Restoring {
                        filming,
                        before,
                        movie,
                    });
                };
                bytes
                    .and_then(|bytes| work::decode(&bytes))
                    .and_then(|work| self.studio.end_filming(filming, work))
                    .map_err(|e| format!("絵を戻せません。保存した作品を開いてください: {e}"))?;
                video.awake = ScreenAwake::default();
                movie.map(|movie| {
                    Stage::Ready(Finished {
                        movie,
                        saved: None,
                        asking_to_discard: false,
                    })
                })
            }
            Stage::Ready(finished) => Ok(Stage::Ready(finished)),
            Stage::Moving => Err("書き出しの手順が途切れました".to_owned().into()),
        }
    }

    fn start_filming(
        &mut self,
        video: &mut WebVideo,
        work: WorkFile,
        config: &Object,
    ) -> Result<Stage, String> {
        let canvas = work.canvas;
        let journal = work
            .journal
            .clone()
            .ok_or("この絵には、白紙からの記録がありません")?;
        let bytes = work::encode(&work)?;
        drop(work);
        let parts = Array::of1(&Uint8Array::from(&bytes[..]));
        drop(bytes);
        let before = blob_of(&parts, "application/octet-stream")
            .map_err(|e| format!("絵を取っておけません: {e:?}"))?;
        // 撮っている途中でブラウザに閉じられても、絵が残るようにする
        if self.studio.document().is_unsaved() {
            let name = self.picture_name();
            download_blob(&format!("{name}.{}", work::EXT), &before)?;
            if self.studio.document().work_name().is_some() {
                let path = store::works::file_named(&name);
                self.studio.document_mut().saved_as(&path);
            }
        }
        let movie = Movie::start(config, canvas.width, canvas.height)?;
        let TimelapseSettings {
            pace,
            shorten_waits,
        } = video.settings;
        let filming = self.studio.begin_filming(journal, pace, shorten_waits)?;
        video.total = filming.total().min(u64::from(u32::MAX)) as u32;
        Ok(Stage::Filming(Box::new(Shooting {
            filming,
            movie,
            images: VecDeque::new(),
            ended: false,
            flushing: false,
            pace: GpuPace::default(),
            before,
        })))
    }

    fn shoot(
        &mut self,
        video: &WebVideo,
        shooting: &mut Shooting,
    ) -> Result<Option<web_sys::Blob>, Stopped> {
        if video.cancelling() {
            return Err(Stopped::Cancelled);
        }
        if let Some(e) = shooting.movie.error() {
            return Err(e.into());
        }
        if shooting.flushing {
            return Ok(shooting.movie.finished().transpose()?);
        }
        while shooting.movie.waiting_frames() < FRAMES_TO_ENCODE
            && let Some((frames, image)) = shooting.images.front_mut()
            && let Some(rgba) = image.poll()
        {
            shooting.movie.add_image(&rgba?, *frames)?;
            shooting.images.pop_front();
        }
        self.film_ahead(shooting)?;
        video
            .progress
            .done
            .store(shooting.filming.done() as u32, Ordering::Relaxed);
        if shooting.ended && shooting.images.is_empty() {
            shooting.movie.end()?;
            shooting.flushing = true;
        }
        Ok(None)
    }

    fn film_ahead(&mut self, shooting: &mut Shooting) -> Result<(), String> {
        let started = Date::now();
        while !shooting.ended
            && shooting.images.len() < IMAGES_IN_FLIGHT
            && Date::now() - started < CPU_MS_PER_FRAME
            && let Some(steps) = shooting.pace.steps_for_next_batch()
        {
            let before = shooting.filming.done();
            match self.studio.film(&mut shooting.filming, steps)? {
                Filmed::Painting => {}
                Filmed::Shot { frames, image } => shooting.images.push_back((frames, image)),
                Filmed::Ended => shooting.ended = true,
            }
            let advanced = (shooting.filming.done() - before).max(1) as u32;
            shooting.pace.batch_sent(&self.render_state.queue, advanced);
        }
        self.studio.show_filmed(&self.view_uniform());
        Ok(())
    }

    pub(crate) fn filming_modal(&mut self, ctx: &egui::Context) {
        let Some(video) = &mut self.web_video else {
            self.file_modal = None;
            return;
        };
        let now = ctx.input(|i| i.time);
        let mut close = false;
        if let Stage::Ready(finished) = &mut video.stage
            && finished.asking_to_discard
        {
            match confirm_modal(
                ctx,
                "file_modal_discard_movie",
                "動画を破棄しますか？",
                "まだ保存していません",
                "破棄して閉じる",
            ) {
                Some(true) => {
                    self.web_video = None;
                    self.file_modal = None;
                }
                Some(false) => finished.asking_to_discard = false,
                None => {}
            }
            return;
        }
        egui::Modal::new(egui::Id::new("file_modal_filming")).show(ctx, |ui| {
            ui.set_width(BAR_WIDTH);
            finger_spacing(ui);
            ui.heading("制作過程の動画");
            if let Stage::Ready(finished) = &mut video.stage {
                match &finished.saved {
                    None => ui.label("できあがりました"),
                    Some(Ok(())) => ui.label(format!("保存: {}", video.file_name)),
                    Some(Err(e)) => ui.colored_label(ui.visuals().error_fg_color, e),
                };
                ui.horizontal(|ui| {
                    if ui.button("動画を保存").clicked() {
                        finished.saved = Some(download_blob(&video.file_name, &finished.movie));
                    }
                    if ui.button("閉じる").clicked() {
                        close = finished.is_saved();
                        finished.asking_to_discard = !close;
                    }
                });
                return;
            }
            let (ratio, text) = match video.stage {
                Stage::Preparing { .. } => (0.0, "準備中…".to_owned()),
                _ => {
                    let elapsed = now - *video.started_at.get_or_insert(now);
                    let stage = video.progress.at(video.total);
                    (stage.ratio(), stage.status(elapsed))
                }
            };
            ui.add(
                egui::ProgressBar::new(ratio as f32)
                    .desired_width(BAR_WIDTH)
                    .text(text),
            );
            let running = matches!(video.stage, Stage::Preparing { .. } | Stage::Filming(_));
            let cancel = ui.add_enabled(
                running && !video.cancelling(),
                egui::Button::new("取り消し"),
            );
            if cancel.clicked() {
                video.progress.cancel.store(true, Ordering::Relaxed);
            }
        });
        if close {
            self.web_video = None;
            self.file_modal = None;
        }
    }
}

fn restoring(shooting: Shooting, movie: Result<web_sys::Blob, Stopped>) -> Stage {
    let before = Arriving::default();
    let blob = shooting.before;
    arrive(&before, async move {
        read_blob(&blob)
            .await
            .map_err(|e| format!("取っておいた絵を読めません: {e:?}"))
    });
    Stage::Restoring {
        filming: shooting.filming,
        before,
        movie,
    }
}

fn arrive<T: 'static>(slot: &Arriving<T>, work: impl Future<Output = Result<T, String>> + 'static) {
    let slot = slot.clone();
    spawn_local(async move {
        let result = work.await;
        *slot.borrow_mut() = Some(result);
    });
}
