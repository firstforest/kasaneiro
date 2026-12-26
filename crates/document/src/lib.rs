use std::time::Duration;

pub const BACKUP_INTERVAL: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Default)]
pub struct Document {
    work_name: Option<String>,
    painted: bool,
    changed_since_save: bool,
    changed_since_backup: bool,
    secs_since_backup: f32,
}

impl Document {
    pub fn work_name(&self) -> Option<&str> {
        self.work_name.as_deref()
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

    pub fn saved_as(&mut self, name: &str) {
        self.work_name = Some(name.to_owned());
        self.changed_since_save = false;
        self.backup_started();
    }

    pub fn save_failed(&mut self) {
        self.changed_since_save = true;
    }

    pub fn opened(&mut self, name: &str) {
        self.painted = true;
        self.saved_as(name);
    }

    pub fn restored_from_backup(&mut self) {
        *self = Self {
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
        d.saved_as("a");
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
        d.saved_as("a");
        assert_eq!(d.work_name(), Some("a"));
        assert!(!d.is_unsaved() && !d.needs_backup());
        d.picture_changed();
        assert!(!d.backup_due());
    }

    #[test]
    fn failed_save_is_unsaved_again() {
        let mut d = Document::default();
        d.stroke_started();
        d.saved_as("a");
        d.save_failed();
        assert_eq!(d.work_name(), Some("a"));
        assert!(d.is_unsaved());
    }

    #[test]
    fn restored_is_unsaved_untitled_and_already_backed_up() {
        let mut d = Document::default();
        d.opened("a");
        d.picture_changed();
        d.restored_from_backup();
        assert_eq!(d.work_name(), None);
        assert!(d.is_painted() && d.is_unsaved() && !d.needs_backup());
    }

    #[test]
    fn opened_work_asks_before_discarding_but_reset_does_not() {
        let mut d = Document::default();
        d.picture_changed();
        assert!(!d.is_painted());
        d.opened("a");
        assert!(d.is_painted() && !d.is_unsaved());
        d.stroke_started();
        d.reset();
        assert_eq!(d.work_name(), None);
        assert!(!d.is_painted() && !d.is_unsaved() && !d.needs_backup());
    }
}
