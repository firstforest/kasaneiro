//! 使い方のログ(`usage/*.jsonl`、1行 = 1つの出来事)と、印の画像(`usage/shots/`)の置き場所。
//! 手元にだけ置き、どこへも送らない。

use crate::assets::base_dir;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use usage::Entry;

/// これより古いログと画像は起動時に消す
const KEEP: Duration = Duration::from_secs(365 * 24 * 60 * 60);

/// 記録するなら置き場所。`KASANEIRO_USAGE` = 0 / 1 で切り替え、なければ配布ビルドでだけ取らない
pub fn dir_if_enabled() -> Option<PathBuf> {
    let on = match std::env::var("KASANEIRO_USAGE") {
        Ok(v) => v != "0",
        Err(_) => !cfg!(feature = "embed-assets"),
    };
    on.then(|| base_dir().join("usage"))
}

/// 起動1回分のログ
pub struct UsageFile {
    dir: PathBuf,
    /// ファイル名の頭。起動した日時
    stamp: String,
}

impl UsageFile {
    pub fn new(dir: PathBuf) -> Self {
        remove_older_than(&dir, "jsonl", KEEP);
        remove_older_than(&dir.join("shots"), "png", KEEP);
        Self {
            dir,
            stamp: chrono::Local::now().format("%Y%m%d-%H%M%S").to_string(),
        }
    }

    pub fn append(&self, entries: &[Entry]) -> Result<(), String> {
        let mut lines = Vec::new();
        for entry in entries {
            serde_json::to_writer(&mut lines, entry).map_err(|e| e.to_string())?;
            lines.push(b'\n');
        }
        let path = self.dir.join(format!("{}.jsonl", self.stamp));
        std::fs::create_dir_all(&self.dir)
            .and_then(|()| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
            })
            .and_then(|mut file| file.write_all(&lines))
            .map_err(|e| format!("{} に書けません: {e}", path.display()))
    }

    /// `t` = 起動からのミリ秒
    pub fn shot_name(&self, t: u64) -> String {
        format!("{}-{t}.png", self.stamp)
    }

    pub fn shot_path(&self, name: &str) -> PathBuf {
        self.dir.join("shots").join(name)
    }
}

fn remove_older_than(dir: &Path, ext: &str, keep: Duration) {
    let Ok(files) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for path in files.flatten().map(|f| f.path()) {
        let old = path.extension().is_some_and(|e| e == ext)
            && path
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > keep));
        if old && let Err(e) = std::fs::remove_file(&path) {
            log::warn!("古い使い方のログを消せません({}): {e}", path.display());
        }
    }
}

/// いま動いているコード。リポジトリならコミット(変更があれば末尾に +)、なければ版
pub fn build_id() -> String {
    let git = |args: &[&str]| -> Option<String> {
        let mut command = std::process::Command::new("git");
        command.arg("-C").arg(base_dir()).args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let out = command.output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    if cfg!(feature = "embed-assets") {
        return env!("CARGO_PKG_VERSION").to_owned();
    }
    match git(&["rev-parse", "--short", "HEAD"]) {
        Some(commit) => {
            let clean = git(&["status", "--porcelain", "--untracked-files=no"])
                .is_some_and(|s| s.is_empty());
            format!("{commit}{}", if clean { "" } else { "+" })
        }
        None => env!("CARGO_PKG_VERSION").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use usage::{By, Event};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kasaneiro-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn appended_lines_are_json() {
        let dir = temp("usage-append");
        let file = UsageFile::new(dir.clone());
        let used = Entry {
            t: 42,
            event: Event::Use {
                op: "Dry".to_owned(),
                by: By::Key,
                ms: None,
            },
        };
        file.append(std::slice::from_ref(&used)).unwrap();
        file.append(&[used]).unwrap();
        let text = std::fs::read_to_string(dir.join(format!("{}.jsonl", file.stamp))).unwrap();
        let line = r#"{"t":42,"e":"use","op":"Dry","by":"key"}"#;
        assert_eq!(text, format!("{line}\n{line}\n"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_old_files_of_the_kind_are_removed() {
        let dir = temp("usage-old");
        std::fs::create_dir_all(&dir).unwrap();
        let old = SystemTime::now() - Duration::from_secs(1000);
        for name in ["old.jsonl", "old.txt", "new.jsonl"] {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            if name.starts_with("old") {
                file.set_modified(old).unwrap();
            }
        }
        remove_older_than(&dir, "jsonl", Duration::from_secs(500));
        let left = |name: &str| dir.join(name).exists();
        assert!(!left("old.jsonl") && left("old.txt") && left("new.jsonl"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
