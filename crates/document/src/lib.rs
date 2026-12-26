//! いま描いている絵とファイルの関係: 開いている作品の名前・未保存の印・自動バックアップの要否。
//! ファイルの読み書きと GPU からの読み戻しは呼ぶ側が行い、ここは「済んだ / 変わった」を受けて状態を進める。

use std::time::Duration;

/// 自動バックアップの間隔(前回のバックアップ・保存から描き足したときだけ書く)
pub const BACKUP_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// 初期値は、起動した白紙
#[derive(Debug, Default)]
pub struct Document {
    name: Option<String>,
    painted: bool,
    /// 最後の保存・読込から絵を変えたか
    unsaved: bool,
    /// 最後のバックアップ・保存・読込から絵を変えたか
    backup_stale: bool,
    /// 最後のバックアップ・保存・読込からの経過秒
    since_backup: f32,
}

impl Document {
    /// 開いている作品の名前(最後に保存・読込した作品)。Some なら確認なしに上書き保存してよい
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn is_unsaved(&self) -> bool {
        self.unsaved
    }

    /// いまのキャンバスに描いたか(絵を破棄する操作の確認を出す条件)。
    /// 記録の再生だけでできた絵は、もう一度再生すれば出るので数えない
    pub fn is_painted(&self) -> bool {
        self.painted
    }

    /// 筆を下ろした
    pub fn stroke_started(&mut self) {
        self.painted = true;
        self.changed();
    }

    /// 絵が変わった(保存・バックアップの対象ができた)
    pub fn changed(&mut self) {
        self.unsaved = true;
        self.backup_stale = true;
    }

    /// 新規キャンバス・全部消す: 白紙に戻り、開いている作品との結び付きも外れる
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn saved_as(&mut self, name: &str) {
        self.name = Some(name.to_owned());
        self.unsaved = false;
        self.backup_taken();
    }

    /// 保存した扱いにした後で、ファイルに出せなかったと分かった(Web 版は結果が後のフレームで届く)
    pub fn save_failed(&mut self) {
        self.unsaved = true;
    }

    pub fn opened(&mut self, name: &str) {
        self.painted = true;
        self.saved_as(name);
    }

    /// バックアップから復元した。開いている作品にはしない(保存済みの作品を黙って上書きしないため)。
    /// 作品としては未保存だが、バックアップにはあるので取り直しはしない
    pub fn restored(&mut self) {
        *self = Self {
            painted: true,
            unsaved: true,
            ..Self::default()
        };
    }

    /// 毎フレーム、経過秒を渡す
    pub fn tick(&mut self, dt: f32) {
        self.since_backup += dt;
    }

    /// 終了時にバックアップが要るか(間隔によらない)
    pub fn needs_backup(&self) -> bool {
        self.backup_stale
    }

    /// 自動バックアップを取る時機か
    pub fn backup_due(&self) -> bool {
        self.backup_stale && self.since_backup >= BACKUP_INTERVAL.as_secs_f32()
    }

    /// バックアップを取り始めた。次はここから数える
    pub fn backup_taken(&mut self) {
        self.backup_stale = false;
        self.since_backup = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: f32 = 10.0 * 60.0;

    #[test]
    fn backup_waits_for_change_and_interval() {
        let mut d = Document::default();
        d.tick(LONG);
        assert!(!d.backup_due());
        d.changed();
        assert!(d.backup_due());
        d.backup_taken();
        assert!(!d.needs_backup());
        d.changed();
        assert!(d.needs_backup() && !d.backup_due());
        d.tick(LONG);
        assert!(d.backup_due());
    }

    #[test]
    fn backup_does_not_count_as_saving() {
        let mut d = Document::default();
        d.changed();
        d.backup_taken();
        assert!(d.is_unsaved());
    }

    #[test]
    fn saving_restarts_backup_interval() {
        let mut d = Document::default();
        d.tick(LONG);
        d.stroke_started();
        d.saved_as("a");
        assert_eq!(d.name(), Some("a"));
        assert!(!d.is_unsaved() && !d.needs_backup());
        d.changed();
        assert!(!d.backup_due());
    }

    #[test]
    fn failed_save_is_unsaved_again() {
        let mut d = Document::default();
        d.stroke_started();
        d.saved_as("a");
        d.save_failed();
        assert_eq!(d.name(), Some("a"));
        assert!(d.is_unsaved());
    }

    #[test]
    fn restored_is_unsaved_untitled_and_already_backed_up() {
        let mut d = Document::default();
        d.opened("a");
        d.changed();
        d.restored();
        assert_eq!(d.name(), None);
        assert!(d.is_painted() && d.is_unsaved() && !d.needs_backup());
    }

    #[test]
    fn opened_work_asks_before_discarding_but_reset_does_not() {
        let mut d = Document::default();
        d.changed();
        assert!(!d.is_painted());
        d.opened("a");
        assert!(d.is_painted() && !d.is_unsaved());
        d.stroke_started();
        d.reset();
        assert_eq!(d.name(), None);
        assert!(!d.is_painted() && !d.is_unsaved() && !d.needs_backup());
    }
}
