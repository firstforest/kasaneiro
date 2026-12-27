use crate::works;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use work::WorkFile;

pub const UNTITLED: &str = "無題";

const WORK_FILE_EXT: &str = "path";

#[derive(Clone, Debug)]
pub struct BackupInfo {
    pub name: String,
    pub path: PathBuf,
    pub modified: SystemTime,
    /// まだ保存していない絵なら None
    pub work_file: Option<PathBuf>,
}

impl BackupInfo {
    pub fn time_label(&self) -> String {
        chrono::DateTime::<chrono::Local>::from(self.modified)
            .format("%m/%d %H:%M")
            .to_string()
    }

    /// 保存した後で取ったバックアップ = 保存していない描き足しを含む
    pub fn newer_than_saved(&self) -> bool {
        let saved = self
            .work_file
            .as_ref()
            .and_then(|path| std::fs::metadata(path).and_then(|m| m.modified()).ok());
        saved.is_none_or(|saved| self.modified > saved)
    }
}

pub fn backup_dir() -> PathBuf {
    works::works_dir().join("backup")
}

pub fn latest() -> Option<BackupInfo> {
    latest_in(&backup_dir())
}

pub fn find(path: &Path) -> Option<BackupInfo> {
    is_in_backup_dir(path).then(|| info(path.to_owned()))?
}

pub fn is_in_backup_dir(path: &Path) -> bool {
    path.parent()
        .is_some_and(|dir| crate::assets::is_same_dir(dir, &backup_dir()))
}

pub fn write(work_file: Option<&Path>, work: &WorkFile) -> Result<PathBuf, String> {
    write_in(&backup_dir(), work_file, &work::encode(work)?)
}

pub fn read(info: &BackupInfo) -> Result<WorkFile, String> {
    let bytes = std::fs::read(&info.path)
        .map_err(|e| format!("{} を読めません: {e}", info.path.display()))?;
    work::decode(&bytes).map_err(|e| format!("バックアップの形式が不正です: {e}"))
}

fn files_with_ext(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|x| x == ext))
        .collect()
}

fn latest_in(dir: &Path) -> Option<BackupInfo> {
    files_with_ext(dir, work::EXT)
        .into_iter()
        .filter_map(info)
        .max_by_key(|info| info.modified)
}

fn info(path: PathBuf) -> Option<BackupInfo> {
    let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
    let name = path.file_stem()?.to_string_lossy().into_owned();
    let work_file = match std::fs::read_to_string(path.with_extension(WORK_FILE_EXT)) {
        Ok(work_file) => Some(PathBuf::from(work_file)),
        Err(_) => (name != UNTITLED).then(|| works::file_named(&name)),
    };
    Some(BackupInfo {
        name,
        path,
        modified,
        work_file,
    })
}

fn write_in(dir: &Path, work_file: Option<&Path>, bytes: &[u8]) -> Result<PathBuf, String> {
    let name = work_file
        .and_then(Path::file_stem)
        .map_or(UNTITLED.into(), |stem| stem.to_string_lossy());
    let mut written = Vec::new();
    if let Some(work_file) = work_file.and_then(Path::to_str) {
        let work_file = work_file.as_bytes();
        written.push(crate::assets::save_named(
            dir,
            &name,
            WORK_FILE_EXT,
            work_file,
        )?);
    }
    let path = crate::assets::save_named(dir, &name, work::EXT, bytes)?;
    written.push(path.clone());
    let old_files = [work::EXT, WORK_FILE_EXT].map(|ext| files_with_ext(dir, ext));
    for old in old_files.into_iter().flatten() {
        if !written.contains(&old)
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

        let work_file = Path::new("/ほかの場所/絵A.kasane");
        write_in(&dir, Some(work_file), b"a").unwrap();
        let first = latest_in(&dir).unwrap();
        assert_eq!(first.name, "絵A");
        assert_eq!(first.work_file.as_deref(), Some(work_file));

        let path = write_in(&dir, None, b"b").unwrap();
        assert_eq!(files_with_ext(&dir, work::EXT), vec![path.clone()]);
        assert!(files_with_ext(&dir, WORK_FILE_EXT).is_empty());
        let second = latest_in(&dir).unwrap();
        assert!(second.work_file.is_none());
        assert_eq!(std::fs::read(&path).unwrap(), b"b");

        write_in(&dir, None, b"c").unwrap();
        assert_eq!(files_with_ext(&dir, work::EXT).len(), 1);
        assert_eq!(std::fs::read(&path).unwrap(), b"c");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_newer_than_its_work_file_counts_as_unsaved() {
        let dir =
            std::env::temp_dir().join(format!("kasaneiro-backup-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let work_file = dir.join("絵.kasane");
        let backups = dir.join("backup");
        write_in(&backups, Some(&work_file), b"a").unwrap();
        let backup = latest_in(&backups).unwrap();
        assert!(backup.newer_than_saved(), "作品がまだ無い");

        let file = std::fs::File::create(&work_file).unwrap();
        let second = std::time::Duration::from_secs(1);
        file.set_modified(backup.modified + second).unwrap();
        assert!(!backup.newer_than_saved(), "作品のほうが新しい");
        file.set_modified(backup.modified - second).unwrap();
        assert!(backup.newer_than_saved(), "作品のほうが古い");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn backup_without_work_path_belongs_to_works_dir() {
        let dir = std::env::temp_dir().join(format!("kasaneiro-backup-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("前の絵.kasane"), b"a").unwrap();
        let backup = latest_in(&dir).unwrap();
        assert_eq!(backup.work_file, Some(works::file_named("前の絵")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
