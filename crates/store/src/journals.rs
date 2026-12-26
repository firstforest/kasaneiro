//! `<作品名>.rec` = 記録 / `<作品名>.base` = 起点が白紙でないときの起点の作品ファイル / `_session-*.base` = 未保存の間の起点。
//! 起点は元の作品ファイルへのハードリンクで作る。上書きは別ファイルを書いてからの差し替えなので、リンクは元の中身を指し続ける

use crate::assets::sanitize_name;
use crate::works;
use std::path::{Path, PathBuf};

const JOURNAL_EXT: &str = "rec";
const BASE_EXT: &str = "base";
const SESSION_PREFIX: &str = "_session-";

pub fn rec_dir() -> PathBuf {
    works::works_dir().join("rec")
}

fn journal_path(name: &str) -> Result<PathBuf, String> {
    Ok(rec_dir().join(format!("{}.{JOURNAL_EXT}", sanitize_name(name)?)))
}

fn base_path(name: &str) -> Result<PathBuf, String> {
    Ok(rec_dir().join(format!("{}.{BASE_EXT}", sanitize_name(name)?)))
}

fn session_prefix() -> String {
    format!("{SESSION_PREFIX}{}-", std::process::id())
}

fn session_base() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    rec_dir().join(format!("{}{n}.{BASE_EXT}", session_prefix()))
}

fn is_session_base(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with(SESSION_PREFIX))
}

/// このプロセスのものは残す
pub fn clean_sessions() {
    let Ok(entries) = std::fs::read_dir(rec_dir()) else {
        return;
    };
    let mine = session_prefix();
    for path in entries.filter_map(|e| Some(e.ok()?.path())) {
        let stale = is_session_base(&path)
            && !path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(&mine));
        if stale && let Err(e) = std::fs::remove_file(&path) {
            log::warn!("{} を消せません: {e}", path.display());
        }
    }
}

fn link_or_copy(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
    }
    let _ = std::fs::remove_file(to);
    if std::fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("{} を {} へ写せません: {e}", from.display(), to.display()))
}

pub fn keep_session_base(work_file: &Path) -> Result<PathBuf, String> {
    let to = session_base();
    link_or_copy(work_file, &to)?;
    Ok(to)
}

/// 作品の名前で取っておいた起点は、その作品の記録が使うので残す
pub fn release_base(base: &Path) {
    if is_session_base(base) {
        let _ = std::fs::remove_file(base);
    }
}

/// 起点が上書き前の作品ファイルそのもののことがあるので、作品ファイルを上書きする前に呼ぶ
pub fn keep_base(name: &str, base: &Path) -> Result<PathBuf, String> {
    let to = base_path(name)?;
    if base != to {
        link_or_copy(base, &to)?;
        release_base(base);
    }
    Ok(to)
}

/// 記録のほうが新しいことで作品の状態まで追いついていると分かるので、作品ファイルを書いた後に呼ぶ
pub fn save(name: &str, journal: &[u8]) -> Result<PathBuf, String> {
    crate::assets::save_named(&rec_dir(), name, JOURNAL_EXT, journal)
}

/// 記録が無い・作品より古い(作品だけが後から書かれた)・起点が要るのに無いときは None
pub fn load(name: &str) -> Option<(Vec<u8>, Option<PathBuf>)> {
    let path = journal_path(name).ok()?;
    let work_file = works::works_dir().join(format!("{name}.{}", work::EXT));
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if modified(&path)? < modified(&work_file)? {
        log::info!("{} は作品より古いので使いません", path.display());
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let (header, _) = journal::read(&bytes)
        .map_err(|e| log::warn!("{}: {e}", path.display()))
        .ok()?;
    if !header.base {
        return Some((bytes, None));
    }
    let base = base_path(name).ok()?;
    base.is_file().then_some((bytes, Some(base)))
}
