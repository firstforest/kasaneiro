use std::path::{Path, PathBuf};
use std::time::Duration;

pub const BACKUP_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// 描きかけの絵を、この時間だけ手を止めたらブラウザの中へ保存する
const DRAFT_REST_SECS: f32 = 2.0;
const DRAFT_INTERVAL_SECS: f32 = 10.0;
/// 大きいキャンバスを続けて書いても、端末のストレージを傷めない速さ
const DRAFT_BYTES_PER_SEC: f32 = 5_000_000.0;
/// 描いた後のにじみと乾きは、間を倍に空けながら保存し直す
const FLOW_FIRST_SAVE_SECS: f32 = 30.0;
const FLOW_SETTLED_SECS: f32 = 300.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftStep {
    Save,
    Discard,
}

#[derive(Debug, Default)]
struct Draft {
    pending: Option<DraftStep>,
    secs_since_save: f32,
    secs_since_touch: f32,
    flowed_secs: f32,
    saved_flowed_secs: f32,
    left: bool,
    holds_other_picture: bool,
    writing_this_picture: bool,
}

impl Draft {
    fn changed() -> Self {
        Self {
            pending: Some(DraftStep::Save),
            secs_since_save: f32::INFINITY,
            ..Self::default()
        }
    }

    fn discarding() -> Self {
        Self {
            pending: Some(DraftStep::Discard),
            ..Self::changed()
        }
    }

    fn picture_changed(&mut self) {
        self.pending = Some(DraftStep::Save);
        self.flowed_secs = 0.0;
        self.saved_flowed_secs = 0.0;
    }

    fn outdated(&self) -> bool {
        let flowed =
            self.saved_flowed_secs < FLOW_SETTLED_SECS && self.flowed_secs > self.saved_flowed_secs;
        self.pending.is_some() || flowed
    }

    fn flowed_enough(&self) -> bool {
        self.saved_flowed_secs < FLOW_SETTLED_SECS
            && self.flowed_secs >= FLOW_FIRST_SAVE_SECS.max(self.saved_flowed_secs * 2.0)
    }

    fn rested(&self, bytes: usize) -> bool {
        let interval = DRAFT_INTERVAL_SECS.max(bytes as f32 / DRAFT_BYTES_PER_SEC);
        self.secs_since_touch >= DRAFT_REST_SECS && self.secs_since_save >= interval
    }
}

#[derive(Debug, Default)]
pub struct Document {
    work_file: Option<PathBuf>,
    restored_work_file: Option<PathBuf>,
    painted: bool,
    changed_since_save: bool,
    changed_since_backup: bool,
    secs_since_backup: f32,
    draft: Draft,
}

impl Document {
    pub fn work_file(&self) -> Option<&Path> {
        self.work_file.as_deref()
    }

    pub fn work_name(&self) -> Option<String> {
        let name = self.work_file()?.file_stem()?;
        Some(name.to_string_lossy().into_owned())
    }

    pub fn suggested_save_file(&self) -> Option<&Path> {
        self.work_file().or(self.restored_work_file.as_deref())
    }

    pub fn is_unsaved(&self) -> bool {
        self.changed_since_save
    }

    pub fn is_painted(&self) -> bool {
        self.painted
    }

    pub fn stroke_started(&mut self) {
        self.painted = true;
        self.picture_changed();
    }

    pub fn picture_changed(&mut self) {
        self.changed_since_save = true;
        self.changed_since_backup = true;
        self.draft.picture_changed();
    }

    pub fn reset(&mut self) {
        *self = Self {
            draft: Draft::discarding(),
            ..Self::default()
        };
    }

    pub fn saved_as(&mut self, file: &Path) {
        self.work_file = Some(file.to_owned());
        self.changed_since_save = false;
        self.backup_started();
        self.draft_outdated();
    }

    pub fn save_failed(&mut self) {
        self.changed_since_save = true;
        self.draft_outdated();
    }

    pub fn opened(&mut self, file: &Path) {
        self.painted = true;
        self.saved_as(file);
        self.draft = Draft {
            holds_other_picture: true,
            ..Draft::changed()
        };
    }

    pub fn restored_from_backup(&mut self, work_file: Option<PathBuf>) {
        *self = Self {
            restored_work_file: work_file,
            painted: true,
            changed_since_save: true,
            draft: Draft::changed(),
            ..Self::default()
        };
    }

    pub fn resumed_from_draft(&mut self, work_file: Option<PathBuf>, unsaved: bool) {
        *self = Self {
            work_file,
            painted: true,
            changed_since_save: unsaved,
            ..Self::default()
        };
    }

    pub fn tick(&mut self, elapsed_secs: f32) {
        self.secs_since_backup += elapsed_secs;
        self.draft.secs_since_save += elapsed_secs;
        self.draft.secs_since_touch += elapsed_secs;
    }

    pub fn touched(&mut self) {
        self.draft.secs_since_touch = 0.0;
    }

    pub fn flowed(&mut self, sim_secs: f32) {
        self.draft.flowed_secs += sim_secs;
    }

    pub fn draft_outdated(&mut self) {
        self.draft.pending = Some(DraftStep::Save);
    }

    /// `leaving` はページが隠れている間。隠れたときに1回だけ、待たずに保存する
    pub fn next_draft_step(&mut self, work_bytes: usize, leaving: bool) -> Option<DraftStep> {
        let just_left = leaving && !self.draft.left;
        self.draft.left = leaving;
        if just_left && self.draft.outdated() {
            return self.draft.pending.or(Some(DraftStep::Save));
        }
        match self.draft.pending {
            Some(DraftStep::Discard) => Some(DraftStep::Discard),
            None if !self.draft.flowed_enough() => None,
            _ => self.draft.rested(work_bytes).then_some(DraftStep::Save),
        }
    }

    /// 別の作品を開いてから書き終えるまでは、前の絵のまま
    pub fn draft_holds_this_picture(&self) -> bool {
        !self.draft.holds_other_picture
    }

    /// 書いている間に別の作品を開くと、書いているのは前の絵になる
    pub fn draft_writes_this_picture(&self) -> bool {
        self.draft.writing_this_picture
    }

    pub fn draft_discarded(&self) -> bool {
        self.draft.pending == Some(DraftStep::Discard)
    }

    pub fn draft_started(&mut self) {
        self.draft.pending = None;
        self.draft.secs_since_save = 0.0;
        self.draft.saved_flowed_secs = self.draft.flowed_secs;
        self.draft.writing_this_picture = true;
    }

    pub fn draft_finished(&mut self) {
        if self.draft.writing_this_picture {
            self.draft.holds_other_picture = false;
        }
    }

    pub fn draft_failed(&mut self, step: DraftStep) {
        self.draft.pending.get_or_insert(step);
    }

    pub fn needs_backup(&self) -> bool {
        self.changed_since_backup
    }

    pub fn backup_due(&self) -> bool {
        self.changed_since_backup && self.secs_since_backup >= BACKUP_INTERVAL.as_secs_f32()
    }

    pub fn backup_started(&mut self) {
        self.changed_since_backup = false;
        self.secs_since_backup = 0.0;
    }

    pub fn backup_failed(&mut self) {
        self.changed_since_backup = self.changed_since_save;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONGER_THAN_INTERVAL: f32 = 10.0 * 60.0;

    #[test]
    fn backup_waits_for_change_and_interval() {
        let mut d = Document::default();
        d.tick(LONGER_THAN_INTERVAL);
        assert!(!d.backup_due());
        d.picture_changed();
        assert!(d.backup_due());
        d.backup_started();
        assert!(!d.needs_backup());
        d.picture_changed();
        assert!(d.needs_backup() && !d.backup_due());
        d.tick(LONGER_THAN_INTERVAL);
        assert!(d.backup_due());
    }

    #[test]
    fn failed_backup_is_retried_after_interval() {
        let mut d = Document::default();
        d.stroke_started();
        d.tick(LONGER_THAN_INTERVAL);
        d.backup_started();
        d.backup_failed();
        assert!(d.needs_backup() && !d.backup_due());
        d.tick(LONGER_THAN_INTERVAL);
        assert!(d.backup_due());
    }

    #[test]
    fn failed_backup_is_not_retried_for_saved_work() {
        let mut d = Document::default();
        d.stroke_started();
        d.backup_started();
        d.saved_as(Path::new("絵/a.kasane"));
        d.backup_failed();
        assert!(!d.needs_backup());
    }

    #[test]
    fn backup_does_not_count_as_saving() {
        let mut d = Document::default();
        d.picture_changed();
        d.backup_started();
        assert!(d.is_unsaved());
    }

    #[test]
    fn saving_restarts_backup_interval() {
        let mut d = Document::default();
        d.tick(LONGER_THAN_INTERVAL);
        d.stroke_started();
        d.saved_as(Path::new("絵/a.kasane"));
        assert_eq!(d.work_name().as_deref(), Some("a"));
        assert!(!d.is_unsaved() && !d.needs_backup());
        d.picture_changed();
        assert!(!d.backup_due());
    }

    #[test]
    fn failed_save_is_unsaved_again() {
        let mut d = Document::default();
        d.stroke_started();
        d.saved_as(Path::new("絵/a.kasane"));
        d.save_failed();
        assert_eq!(d.work_name().as_deref(), Some("a"));
        assert!(d.is_unsaved());
    }

    #[test]
    fn restored_is_unsaved_untitled_and_already_backed_up() {
        let mut d = Document::default();
        d.opened(Path::new("絵/a.kasane"));
        d.picture_changed();
        d.restored_from_backup(Some(PathBuf::from("絵/a.kasane")));
        assert_eq!(d.work_file(), None);
        assert_eq!(d.suggested_save_file(), Some(Path::new("絵/a.kasane")));
        assert!(d.is_painted() && d.is_unsaved() && !d.needs_backup());
    }

    #[test]
    fn opened_work_asks_before_discarding_but_reset_does_not() {
        let mut d = Document::default();
        d.picture_changed();
        assert!(!d.is_painted());
        d.opened(Path::new("絵/a.kasane"));
        assert!(d.is_painted() && !d.is_unsaved());
        d.stroke_started();
        d.reset();
        assert_eq!(d.suggested_save_file(), None);
        assert!(!d.is_painted() && !d.is_unsaved() && !d.needs_backup());
    }

    const SMALL: usize = 16_000_000;
    const LARGE: usize = 300_000_000;

    fn rest(d: &mut Document, secs: f32) {
        d.touched();
        d.tick(secs);
    }

    fn leave(d: &mut Document) -> Option<DraftStep> {
        d.next_draft_step(LARGE, false);
        d.next_draft_step(LARGE, true)
    }

    #[test]
    fn hidden_page_saves_once_then_keeps_the_interval() {
        let mut d = Document::default();
        d.stroke_started();
        d.touched();
        let mut saves = 0;
        for _ in 0..60 {
            d.tick(1.0);
            d.flowed(1.0 / 15.0);
            if d.next_draft_step(SMALL, true).is_some() {
                d.draft_started();
                d.draft_failed(DraftStep::Save);
                saves += 1;
            }
        }
        assert!((2..=7).contains(&saves), "{saves} 回");
    }

    #[test]
    fn draft_is_saved_when_hand_rests() {
        let mut d = Document::default();
        d.tick(LONGER_THAN_INTERVAL);
        assert_eq!(
            d.next_draft_step(SMALL, false),
            None,
            "起動した白紙で前の絵を消さない"
        );
        d.stroke_started();
        d.touched();
        assert_eq!(d.next_draft_step(SMALL, false), None);
        rest(&mut d, 3.0);
        assert_eq!(d.next_draft_step(SMALL, false), Some(DraftStep::Save));
        d.draft_started();
        assert_eq!(d.next_draft_step(SMALL, false), None);
    }

    #[test]
    fn large_pictures_are_written_less_often() {
        let mut d = Document::default();
        d.stroke_started();
        d.draft_started();
        d.stroke_started();
        rest(&mut d, 15.0);
        assert_eq!(d.next_draft_step(SMALL, false), Some(DraftStep::Save));
        assert_eq!(d.next_draft_step(LARGE, false), None);
        assert_eq!(leave(&mut d), Some(DraftStep::Save));
        rest(&mut d, 60.0);
        assert_eq!(d.next_draft_step(LARGE, false), Some(DraftStep::Save));
    }

    #[test]
    fn drying_paint_is_saved_again_until_it_settles() {
        let mut d = Document::default();
        d.stroke_started();
        d.draft_started();
        let mut saves = 0;
        for _ in 0..3600 {
            rest(&mut d, 1.0);
            d.tick(10.0);
            d.flowed(1.0);
            if d.next_draft_step(SMALL, false).is_some() {
                d.draft_started();
                saves += 1;
            }
        }
        assert_eq!(saves, 5);
        assert_eq!(leave(&mut d), None);
        d.stroke_started();
        assert_eq!(leave(&mut d), Some(DraftStep::Save));
    }

    #[test]
    fn draft_follows_saving_and_opening_and_discarding() {
        let mut d = Document::default();
        d.opened(Path::new("a.kasane"));
        rest(&mut d, 15.0);
        assert_eq!(d.next_draft_step(SMALL, false), Some(DraftStep::Save));
        d.draft_started();
        d.saved_as(Path::new("b.kasane"));
        rest(&mut d, 15.0);
        assert_eq!(d.next_draft_step(SMALL, false), Some(DraftStep::Save));
        d.reset();
        assert_eq!(d.next_draft_step(SMALL, false), Some(DraftStep::Discard));
        d.stroke_started();
        rest(&mut d, 15.0);
        assert_eq!(d.next_draft_step(SMALL, false), Some(DraftStep::Save));
    }

    #[test]
    fn opened_work_does_not_rename_the_draft_of_the_previous_picture() {
        let mut d = Document::default();
        d.stroke_started();
        d.draft_started();
        d.saved_as(Path::new("a.kasane"));
        assert!(d.draft_holds_this_picture() && d.draft_writes_this_picture());
        d.opened(Path::new("b.kasane"));
        d.draft_finished();
        d.saved_as(Path::new("b.kasane"));
        assert!(!d.draft_holds_this_picture() && !d.draft_writes_this_picture());
        rest(&mut d, 3.0);
        assert_eq!(
            d.next_draft_step(LARGE, false),
            Some(DraftStep::Save),
            "開いた絵は、前の保存からの間を待たない"
        );
        d.draft_started();
        assert!(!d.draft_holds_this_picture() && d.draft_writes_this_picture());
        d.draft_finished();
        assert!(d.draft_holds_this_picture());
    }

    #[test]
    fn failed_draft_waits_for_interval_but_does_not_undo_discarding() {
        let mut d = Document::default();
        d.stroke_started();
        d.draft_started();
        d.draft_failed(DraftStep::Save);
        rest(&mut d, 3.0);
        assert_eq!(d.next_draft_step(SMALL, false), None);
        rest(&mut d, 10.0);
        assert_eq!(d.next_draft_step(SMALL, false), Some(DraftStep::Save));
        d.draft_started();
        d.reset();
        d.draft_failed(DraftStep::Save);
        assert_eq!(d.next_draft_step(SMALL, false), Some(DraftStep::Discard));
    }

    #[test]
    fn resumed_draft_keeps_its_name_and_unsaved_mark() {
        let mut d = Document::default();
        d.reset();
        d.resumed_from_draft(Some(PathBuf::from("a.kasane")), true);
        assert_eq!(d.work_name().as_deref(), Some("a"));
        assert!(d.is_painted() && d.is_unsaved());
        assert_eq!(leave(&mut d), None, "戻した絵はもう保存してある");
    }
}
