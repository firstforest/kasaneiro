//! 作品ファイルに入れられない記録(起点の作品ファイルが要るもの)の置き場所。記録を作品に入れる前の記録もここから読む。
//! 作品名は、`works/` の外の作品では `<作品名>@<フォルダのハッシュ>`(ほかのフォルダの同じ名前の作品と分ける)。
//! `<作品名>.rec` = 記録 / `<作品名>.base` = 起点が白紙でないときの起点の作品ファイル / `_session-*.base` = 未保存の間の起点。
//! 起点は元の作品ファイルへのハードリンクで作る。上書きは別ファイルを書いてからの差し替えなので、リンクは元の中身を指し続ける

use crate::assets::{is_same_dir, real_dir, sanitize_name};
use crate::works;
use std::path::{Path, PathBuf};

const JOURNAL_EXT: &str = "rec";
const BASE_EXT: &str = "base";
const SESSION_PREFIX: &str = "_session-";

pub fn rec_dir() -> PathBuf {
    works::works_dir().join("rec")
}

fn record_name(work_file: &Path) -> Result<String, String> {
    let name = work_file.file_stem().unwrap_or_default().to_string_lossy();
    let dir = work_file.parent().unwrap_or(Path::new(""));
    if is_same_dir(dir, &works::works_dir()) {
        return sanitize_name(&name);
    }
    let dir = real_dir(dir);
    sanitize_name(&format!(
        "{name}@{:016x}",
        fnv1a(dir.to_string_lossy().as_bytes())
    ))
}

/// 標準ライブラリのハッシュは Rust の版で値が変わりうるので、ファイル名には使えない
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn journal_path(work_file: &Path) -> Result<PathBuf, String> {
    Ok(rec_dir().join(format!("{}.{JOURNAL_EXT}", record_name(work_file)?)))
}

fn base_path(work_file: &Path) -> Result<PathBuf, String> {
    Ok(rec_dir().join(format!("{}.{BASE_EXT}", record_name(work_file)?)))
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
pub fn keep_base(work_file: &Path, base: &Path) -> Result<PathBuf, String> {
    let to = base_path(work_file)?;
    if base != to {
        link_or_copy(base, &to)?;
        release_base(base);
    }
    Ok(to)
}

/// 記録のほうが新しいことで作品の状態まで追いついていると分かるので、作品ファイルを書いた後に呼ぶ
pub fn save(work_file: &Path, journal: &[u8]) -> Result<PathBuf, String> {
    crate::assets::save_named(&rec_dir(), &record_name(work_file)?, JOURNAL_EXT, journal)
}

/// 記録が無い・作品より古い(作品だけが後から書かれた)・起点が要るのに無いときは None
pub fn load(work_file: &Path) -> Option<(Vec<u8>, Option<PathBuf>)> {
    let path = journal_path(work_file).ok()?;
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if modified(&path)? < modified(work_file)? {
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
    let base = base_path(work_file).ok()?;
    base.is_file().then_some((bytes, Some(base)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_name_in_other_folder_has_its_own_record() {
        let in_works = works::file_named("絵");
        assert_eq!(record_name(&in_works).unwrap(), "絵");
        let [a, b] = ["a", "b"].map(|dir| {
            let other = std::env::temp_dir().join(dir).join("絵.kasane");
            record_name(&other).unwrap()
        });
        assert!(
            a.starts_with("絵@") && b.starts_with("絵@") && a != b,
            "{a} {b}"
        );
    }
}
