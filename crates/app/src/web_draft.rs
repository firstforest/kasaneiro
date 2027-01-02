//! 描きかけの絵を、手を止めるたびにブラウザの中へ保存し、次に開いたときに戻す

use crate::ui::{danger_button, finger_spacing};
use crate::web_files::download_blob;
use crate::web_storage::{self, DraftCard, DraftPlace, Found, PendingCard, Unusable};
use crate::{FileModal, PaintApp};
use document::DraftStep;
use eframe::egui;
use js_sys::Date;
use pigment::Palette;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use store::backup::UNTITLED;
use wasm_bindgen_futures::spawn_local;

/// 開いた直後に GPU のメモリが足りずに落ちることもあるので、しばらく動いてから無事と見なす
const SAFE_AFTER_MS: f64 = 1000.0;

type Arriving<T, E = String> = Rc<RefCell<Option<Result<T, E>>>>;

enum Stage {
    Looking(Arriving<Found, Unusable>),
    Opening {
        place: DraftPlace,
        draft: web_sys::File,
        bytes: Arriving<Vec<u8>>,
    },
    Stuck {
        place: DraftPlace,
        draft: web_sys::File,
    },
    Resting(DraftPlace),
    Working {
        place: DraftPlace,
        step: DraftStep,
        card: PendingCard,
        done: Arriving<()>,
    },
    Off,
}

pub(crate) struct WebDraft {
    stage: Stage,
    saved_palette: Option<Palette>,
    opened_at: Option<f64>,
    asked_to_persist: bool,
}

impl WebDraft {
    pub(crate) fn look() -> Self {
        let found = Arriving::default();
        arrive(&found, web_storage::find());
        Self {
            stage: Stage::Looking(found),
            saved_palette: None,
            opened_at: None,
            asked_to_persist: false,
        }
    }

    pub(crate) fn is_looking(&self) -> bool {
        matches!(self.stage, Stage::Looking(_))
    }
}

fn arrive<T: 'static, E: 'static>(
    slot: &Arriving<T, E>,
    work: impl Future<Output = Result<T, E>> + 'static,
) {
    let slot = slot.clone();
    spawn_local(async move {
        let result = work.await;
        *slot.borrow_mut() = Some(result);
    });
}

fn leaving() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| d.hidden())
}

impl PaintApp {
    pub(crate) fn poll_draft(&mut self, ctx: &egui::Context) {
        if let Some(opened_at) = self.web_draft.opened_at
            && Date::now() - opened_at > SAFE_AFTER_MS
        {
            web_storage::mark_opening(false);
            self.web_draft.opened_at = None;
        }
        let stage = std::mem::replace(&mut self.web_draft.stage, Stage::Off);
        self.web_draft.stage = self.advance_draft(ctx, stage);
    }

    fn advance_draft(&mut self, ctx: &egui::Context, stage: Stage) -> Stage {
        match stage {
            Stage::Looking(found) => match found.take() {
                None => Stage::Looking(found),
                Some(Ok(Found { place, draft: None })) => Stage::Resting(place),
                Some(Ok(Found {
                    place,
                    draft: Some(draft),
                })) => {
                    if web_storage::died_while_opening() {
                        self.draft_stuck(place, draft)
                    } else {
                        self.open_draft(place, draft)
                    }
                }
                Some(Err(Unusable::OpenInAnotherTab)) => {
                    self.status_msg =
                        Some("別のタブで開いているので、この絵は自動で保存されません".to_owned());
                    Stage::Off
                }
                Some(Err(Unusable::Refused(e))) => {
                    log::warn!("ブラウザの中に保存できません: {e}");
                    self.status_msg = Some("このブラウザでは、絵は自動で保存されません".to_owned());
                    Stage::Off
                }
            },
            Stage::Opening {
                place,
                draft,
                bytes,
            } => match bytes.take() {
                None => Stage::Opening {
                    place,
                    draft,
                    bytes,
                },
                Some(bytes) => self.show_draft(place, draft, bytes),
            },
            Stage::Resting(place) => self.start_draft_step(ctx, place),
            Stage::Working {
                place,
                step,
                card,
                done,
            } => match done.take() {
                None => {
                    if self.studio.document().draft_discarded() {
                        web_storage::remove_card();
                        *card.borrow_mut() = None;
                    }
                    Stage::Working {
                        place,
                        step,
                        card,
                        done,
                    }
                }
                Some(Ok(())) => {
                    self.studio.document_mut().draft_finished();
                    Stage::Resting(place)
                }
                Some(Err(e)) => {
                    log::warn!("ブラウザの中への保存に失敗: {e}");
                    self.studio.document_mut().draft_failed(step);
                    self.status_msg = Some(format!("自動保存に失敗: {e}"));
                    Stage::Resting(place)
                }
            },
            Stage::Stuck { .. } | Stage::Off => stage,
        }
    }

    fn open_draft(&mut self, place: DraftPlace, draft: web_sys::File) -> Stage {
        web_storage::mark_opening(true);
        self.file_modal = Some(FileModal::DraftOpening);
        let bytes = Arriving::default();
        arrive(&bytes, web_storage::read(draft.clone()));
        Stage::Opening {
            place,
            draft,
            bytes,
        }
    }

    fn show_draft(
        &mut self,
        place: DraftPlace,
        draft: web_sys::File,
        bytes: Result<Vec<u8>, String>,
    ) -> Stage {
        let work = bytes.and_then(|bytes| work::decode(&bytes));
        let card = web_storage::card().unwrap_or_default();
        let work_file = card.work_file.map(PathBuf::from);
        let shown = match work {
            Ok(work) => self.place_work(work_file.as_deref().unwrap_or("".as_ref()), work),
            Err(e) => {
                log::warn!("前回の絵を開けません: {e}");
                false
            }
        };
        if !shown {
            web_storage::mark_opening(false);
            return self.draft_stuck(place, draft);
        }
        self.studio
            .document_mut()
            .resumed_from_draft(work_file, card.unsaved);
        self.web_draft.saved_palette = Some(self.studio.palette().clone());
        self.web_draft.opened_at = Some(Date::now());
        self.file_modal = None;
        self.status_msg = Some("前回の絵を開きました".to_owned());
        Stage::Resting(place)
    }

    fn draft_stuck(&mut self, place: DraftPlace, draft: web_sys::File) -> Stage {
        self.file_modal = Some(FileModal::DraftStuck);
        Stage::Stuck { place, draft }
    }

    fn start_draft_step(&mut self, ctx: &egui::Context, place: DraftPlace) -> Stage {
        let touching = self.studio.is_painting()
            || self.mixpad.painting
            || ctx.input(|i| i.pointer.any_down() || i.any_touches());
        let palette_changed = self
            .web_draft
            .saved_palette
            .as_ref()
            .is_some_and(|saved| saved != self.studio.palette());
        if palette_changed && self.studio.has_picture() {
            self.studio.document_mut().draft_outdated();
        }
        if touching {
            self.studio.document_mut().touched();
        }
        let busy = self.studio.is_painting()
            || self.is_filming()
            || self.replay_ui.player.is_some()
            || self.web_files.is_saving()
            || self.web_files.exporting_image();
        if busy {
            return Stage::Resting(place);
        }
        let bytes = self.studio.work_bytes();
        let step = self.studio.document_mut().next_draft_step(bytes, leaving());
        let Some(step) = step else {
            return Stage::Resting(place);
        };
        self.studio.document_mut().draft_started();
        let done = Arriving::default();
        let card = PendingCard::default();
        match step {
            DraftStep::Discard => {
                self.web_draft.saved_palette = None;
                web_storage::remove_card();
                arrive(&done, place.clone().remove());
            }
            DraftStep::Save => {
                self.web_draft.saved_palette = Some(self.studio.palette().clone());
                if !std::mem::replace(&mut self.web_draft.asked_to_persist, true) {
                    spawn_local(web_storage::ask_to_persist());
                }
                *card.borrow_mut() = Some(DraftCard {
                    work_file: self.draft_work_file(),
                    unsaved: self.studio.document().is_unsaved(),
                });
                let copy = self.studio.copy_work();
                arrive(&done, place.clone().write(copy, card.clone()));
            }
        }
        Stage::Working {
            place,
            step,
            card,
            done,
        }
    }

    fn draft_work_file(&self) -> Option<String> {
        let file = self.studio.document().work_file()?;
        Some(file.to_string_lossy().into_owned())
    }

    /// 絵を書き直すのを待つ間に更新しても、名前が残るようにする
    pub(crate) fn name_draft(&mut self) {
        let work_file = self.draft_work_file();
        if let Stage::Working { card, .. } = &self.web_draft.stage
            && self.studio.document().draft_writes_this_picture()
            && let Some(card) = &mut *card.borrow_mut()
        {
            card.work_file.clone_from(&work_file);
        }
        if web_storage::card().is_some()
            && self.studio.document().draft_holds_this_picture()
            && !matches!(self.web_draft.stage, Stage::Off)
        {
            web_storage::keep_card(&DraftCard {
                work_file,
                unsaved: true,
            });
        }
    }

    /// 見つかった絵で置き換わるので、分かるまで触らせない
    pub(crate) fn draft_looking_cover(&self, ctx: &egui::Context) {
        if self.web_draft.is_looking() {
            egui::Modal::new(egui::Id::new("draft_looking"))
                .backdrop_color(egui::Color32::TRANSPARENT)
                .frame(egui::Frame::NONE)
                .show(ctx, |_| {});
        }
    }

    pub(crate) fn draft_opening_modal(&self, ctx: &egui::Context) {
        egui::Modal::new(egui::Id::new("draft_opening")).show(ctx, |ui| {
            ui.label("前回の絵を開いています…");
        });
    }

    pub(crate) fn draft_stuck_modal(&mut self, ctx: &egui::Context) {
        let stage = std::mem::replace(&mut self.web_draft.stage, Stage::Off);
        let Stage::Stuck { place, draft } = stage else {
            self.web_draft.stage = stage;
            self.file_modal = None;
            return;
        };
        let mut next = None;
        let mut download_failed = None;
        egui::Modal::new(egui::Id::new("draft_stuck")).show(ctx, |ui| {
            finger_spacing(ui);
            ui.heading("前回の絵を開けませんでした");
            ui.horizontal(|ui| {
                if ui.button("もう一度開く").clicked() {
                    next = Some(DraftStep::Save);
                }
                if ui.button("作品ファイルとして保存").clicked() {
                    let card = web_storage::card().unwrap_or_default();
                    let work_file = card.work_file.map(PathBuf::from);
                    let name = work_file.as_deref().and_then(Path::file_stem);
                    let name = name.map_or(UNTITLED.into(), |name| name.to_string_lossy());
                    let name = format!("{name}.{}", work::EXT);
                    download_failed = download_blob(&name, &draft).err();
                }
                if ui.add(danger_button("破棄する")).clicked() {
                    next = Some(DraftStep::Discard);
                }
            });
        });
        if let Some(e) = download_failed {
            log::warn!("{e}");
        }
        self.web_draft.stage = match next {
            None => Stage::Stuck { place, draft },
            Some(DraftStep::Save) => self.open_draft(place, draft),
            Some(DraftStep::Discard) => {
                web_storage::mark_opening(false);
                self.file_modal = None;
                let done = Arriving::default();
                web_storage::remove_card();
                arrive(&done, place.clone().remove());
                Stage::Working {
                    place,
                    step: DraftStep::Discard,
                    card: PendingCard::default(),
                    done,
                }
            }
        };
    }
}
