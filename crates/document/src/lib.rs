use std::path::{Path, PathBuf};
use std::time::Duration;

pub const BACKUP_INTERVAL: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Default)]
pub struct Document {
    work_file: Option<PathBuf>,
    restored_work_file: Option<PathBuf>,
    painted: bool,
    changed_since_save: bool,
    changed_since_backup: bool,
    secs_since_backup: f32,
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
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn saved_as(&mut self, file: &Path) {
        self.work_file = Some(file.to_owned());
        self.changed_since_save = false;
        self.backup_started();
    }

    pub fn save_failed(&mut self) {
        self.changed_since_save = true;
    }

    pub fn opened(&mut self, file: &Path) {
        self.painted = true;
        self.saved_as(file);
    }

    pub fn restored_from_backup(&mut self, work_file: Option<PathBuf>) {
        *self = Self {
            restored_work_file: work_file,
            painted: true,
            changed_since_save: true,
            ..Self::default()
        };
    }

    pub fn tick(&mut self, elapsed_secs: f32) {
        self.secs_since_backup += elapsed_secs;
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
}
