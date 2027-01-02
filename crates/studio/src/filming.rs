//! 制作過程の動画を、画面のキャンバスで記録を流し直して撮る。別のキャンバスを作るメモリが無くても撮れる代わりに、
//! 撮っている間は描けず、終わったら(やめたときも)撮る前の作品から絵を戻す

use crate::Studio;
use ::brush::load::BrushLoad;
use gpu::journal_replay::Replay;
use gpu::{Readback, ViewUniform};
use journal::Journal;
use timelapse::{FPS, HOLD_SECS, Pace, Shutter};
use work::WorkFile;

pub struct Filming {
    replay: Replay<Vec<u8>>,
    shutter: Shutter,
    scene: Scene,
    done: u64,
    total: u64,
    brush_before: BrushLoad,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scene {
    Opening,
    Painting,
    Ended,
}

pub enum Filmed {
    /// 撮るコマがまだ無い
    Painting,
    Shot {
        frames: u32,
        image: Readback<Vec<u8>>,
    },
    Ended,
}

impl Filming {
    pub fn done(&self) -> u64 {
        self.done
    }

    pub fn total(&self) -> u64 {
        self.total
    }
}

impl Studio {
    pub fn filming_loses_wet_undo(&self) -> bool {
        self.history.can_undo_wet()
    }

    /// `journal` は、いまの絵を [`Studio::begin_export_work`] で取り出したときの記録
    pub fn begin_filming(
        &mut self,
        journal: Vec<u8>,
        pace: Pace,
        shorten_waits: bool,
    ) -> Result<Filming, String> {
        let outline = journal::outline(&journal)?;
        let brush_before = self.brush;
        let replay = Replay::restart_on(journal, &mut self.canvas.write().unwrap())?;
        Ok(Filming {
            replay,
            shutter: outline.plan(pace, shorten_waits).into_shutter(),
            scene: Scene::Opening,
            done: 0,
            total: outline.steps(),
            brush_before,
        })
    }

    /// 次に撮るコマまで、長くても `max_frames` フレーム分だけ記録を進める
    pub fn film(&mut self, filming: &mut Filming, max_frames: u32) -> Result<Filmed, String> {
        let mut canvas = self.canvas.write().unwrap();
        let shot = |canvas: &gpu::GpuCanvas, frames| {
            let image = canvas.begin_snapshot(&ViewUniform::default())?;
            Ok(Filmed::Shot { frames, image })
        };
        match filming.scene {
            Scene::Opening => {
                filming.scene = Scene::Painting;
                return shot(&canvas, 1);
            }
            Scene::Ended => return Ok(Filmed::Ended),
            Scene::Painting => {}
        }
        for _ in 0..max_frames {
            let Some(steps) = filming.replay.step_on(&mut canvas)? else {
                filming.scene = Scene::Ended;
                return shot(&canvas, HOLD_SECS * FPS);
            };
            filming.done += u64::from(steps);
            let frames = filming.shutter.advance(u64::from(steps));
            if frames > 0 {
                return shot(&canvas, frames as u32);
            }
        }
        Ok(Filmed::Painting)
    }

    pub fn show_filmed(&self, view: &ViewUniform) {
        self.canvas.read().unwrap().show_through(view);
    }

    /// 撮る前の絵・筆・記録に戻す。水彩の1段の「元に戻す」だけは、退避した絵が流し直しで変わるので使えなくなる
    pub fn end_filming(&mut self, filming: Filming, before: WorkFile) -> Result<(), String> {
        self.canvas
            .write()
            .unwrap()
            .import_state(&before.textures, before.layers)?;
        self.history.wet_backup_lost();
        self.set_brush(filming.brush_before);
        match before.journal {
            Some(journal) => self.resume_journal(Journal::resume(journal)?),
            None => self.apply_palette(),
        }
        Ok(())
    }
}
