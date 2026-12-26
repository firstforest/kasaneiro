use crate::works;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use work::WorkFile;

pub const UNTITLED: &str = "無題";

#[derive(Clone, Debug)]
pub struct BackupInfo {
    pub name: String,
    pub path: PathBuf,
    pub modified: SystemTime,
}

impl BackupInfo {
    pub fn is_untitled(&self) -> bool {
        self.name == UNTITLED
    }

    pub fn time_label(&self) -> String {
        chrono::DateTime::<chrono::Local>::from(self.modified)
            .format("%m/%d %H:%M")
            .to_string()
    }

    /// 保存した後で取ったバックアップ = 保存していない描き足しを含む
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

pub fn latest() -> Option<BackupInfo> {
    latest_in(&backup_dir())
}

pub fn write(name: &str, work: &WorkFile) -> Result<PathBuf, String> {
    write_in(&backup_dir(), name, &work::encode(work)?)
}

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

        write_in(&dir, UNTITLED, b"c").unwrap();
        assert_eq!(backup_files(&dir).len(), 1);
        assert_eq!(std::fs::read(&path).unwrap(), b"c");

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
