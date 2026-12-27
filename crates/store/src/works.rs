use std::path::{Path, PathBuf};
use work::{EXT, WorkFile, decode, encode};

pub fn works_dir() -> PathBuf {
    // ユーザーの制作物なので assets/ でなく基準ディレクトリ直下に置く
    crate::assets::base_dir().join("works")
}

pub fn file_named(name: &str) -> PathBuf {
    works_dir().join(format!("{name}.{EXT}"))
}

/// 書き込み途中で落ちても既存の作品が壊れないよう、別名で書いてから rename で置き換える
pub fn save(path: &Path, work: &WorkFile) -> Result<(), String> {
    crate::assets::write_atomic(path, &encode(work)?)
}

pub fn load(path: &Path) -> Result<WorkFile, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{} を読めません: {e}", path.display()))?;
    parse(
        &path.file_name().unwrap_or_default().to_string_lossy(),
        &bytes,
    )
}

pub fn parse(file_name: &str, bytes: &[u8]) -> Result<WorkFile, String> {
    decode(bytes).map_err(|e| invalid(file_name, e))
}

pub fn check_head(file_name: &str, head: &[u8]) -> Result<(), String> {
    work::check_magic(head).map_err(|e| invalid(file_name, e))
}

fn invalid(file_name: &str, e: String) -> String {
    format!("{file_name} の形式が不正です: {e}")
}
