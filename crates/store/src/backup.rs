//! 作品の自動バックアップ。
//!
//! 描いている間、一定間隔で作品ファイルと同じ形式のまま `works/backup/` へ書く。残すのは
//! 1世代(1ファイル)だけで、ファイル名が作品名、更新時刻がバックアップの時刻になる。
//! 保存し忘れたままの終了・クラッシュからの復旧用で、作品の一覧(`works/` 直下)には出ない。

use crate::works;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use work::WorkFile;

/// 自動バックアップの間隔(前回のバックアップ・保存から描き足したときだけ書く)
pub const INTERVAL: Duration = Duration::from_secs(5 * 60);

/// まだ名前を付けて保存していない作品のバックアップ名
pub const UNTITLED: &str = "無題";

/// 残っているバックアップ
#[derive(Clone, Debug)]
pub struct BackupInfo {
    /// バックアップを取ったときの作品名(名前を付ける前なら [`UNTITLED`])
    pub name: String,
    pub path: PathBuf,
    pub modified: SystemTime,
}

impl BackupInfo {
    /// 名前を付ける前の作品のバックアップか
    pub fn is_untitled(&self) -> bool {
        self.name == UNTITLED
    }

    /// 表示用の時刻(ローカル時刻)
    pub fn time_label(&self) -> String {
        chrono::DateTime::<chrono::Local>::from(self.modified)
            .format("%m/%d %H:%M")
            .to_string()
    }

    /// 同名の保存済み作品より新しいか(作品が無ければ true)。保存した後で取ったバックアップ =
    /// 保存していない描き足しを含む
    pub fn newer_than_saved(&self) -> bool {
        let saved = works::works_dir().join(format!("{}.{}", self.name, work::EXT));
        match std::fs::metadata(saved).and_then(|m| m.modified()) {
            Ok(saved) => self.modified > saved,
            Err(_) => true,
        }
    }
}

pub fn backup_dir() -> PathBuf {
    works::works_dir().join("backup")
}

/// 残っているバックアップ(無ければ None)
pub fn latest() -> Option<BackupInfo> {
    latest_in(&backup_dir())
}

/// バックアップを書く。書けたら、それ以外のバックアップを消して1世代にする
pub fn write(name: &str, work: &WorkFile) -> Result<PathBuf, String> {
    write_in(&backup_dir(), name, &work::encode(work)?)
}

/// バックアップを作品として読む
pub fn read(info: &BackupInfo) -> Result<WorkFile, String> {
    let bytes = std::fs::read(&info.path)
        .map_err(|e| format!("{} を読めません: {e}", info.path.display()))?;
    work::decode(&bytes).map_err(|e| format!("バックアップの形式が不正です: {e}"))
}

fn backup_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|x| x == work::EXT))
        .collect()
}

fn latest_in(dir: &Path) -> Option<BackupInfo> {
    backup_files(dir)
        .into_iter()
        .filter_map(|path| {
            let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
            let name = path.file_stem()?.to_string_lossy().into_owned();
            Some(BackupInfo {
                name,
                path,
                modified,
            })
        })
        .max_by_key(|info| info.modified)
}

fn write_in(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let path = crate::assets::save_named(dir, name, work::EXT, bytes)?;
    for old in backup_files(dir) {
        if old != path
            && let Err(e) = std::fs::remove_file(&old)
        {
            log::warn!("古いバックアップ {} を消せません: {e}", old.display());
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 別の名前で書くと前のバックアップは消え、1世代だけ残る
    #[test]
    fn keeps_one_generation() {
        let dir =
            std::env::temp_dir().join(format!("kasaneiro-backup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(latest_in(&dir).is_none());

        write_in(&dir, "絵A", b"a").unwrap();
        let first = latest_in(&dir).unwrap();
        assert_eq!(first.name, "絵A");

        let path = write_in(&dir, UNTITLED, b"b").unwrap();
        assert_eq!(backup_files(&dir), vec![path.clone()]);
        let second = latest_in(&dir).unwrap();
        assert!(second.is_untitled());
        assert_eq!(std::fs::read(&path).unwrap(), b"b");

        // 同じ名前は上書き
        write_in(&dir, UNTITLED, b"c").unwrap();
        assert_eq!(backup_files(&dir).len(), 1);
        assert_eq!(std::fs::read(&path).unwrap(), b"c");

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
