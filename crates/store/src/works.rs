//! 作品ファイル(`works/*.kasane`、git 管理外)の保存/読込。形式は `work` crate。

use std::path::PathBuf;
use work::{EXT, WorkFile, decode, encode};

pub fn works_dir() -> PathBuf {
    // ユーザーの制作物なので assets/ でなく基準ディレクトリ直下に置く(.gitignore 済み)
    crate::assets::base_dir().join("works")
}

pub fn list() -> Vec<String> {
    crate::assets::list_names(&works_dir(), EXT)
}

/// 名前は保存時と同じく正規化して判定する
pub fn exists(name: &str) -> bool {
    crate::assets::named_exists(&works_dir(), name, EXT)
}

/// `{name}.kasane.tmp` に書いてから rename で置き換える(書き込み途中で落ちても既存の作品は壊れない)
pub fn save(name: &str, work: &WorkFile) -> Result<PathBuf, String> {
    let bytes = encode(work)?;
    crate::assets::save_named(&works_dir(), name, EXT, &bytes)
}

pub fn load(name: &str) -> Result<WorkFile, String> {
    let bytes = crate::assets::read_named(&works_dir(), name, EXT)?;
    parse(&format!("{name}.{EXT}"), &bytes)
}

/// `file_name` はエラーの表示に使う
pub fn parse(file_name: &str, bytes: &[u8]) -> Result<WorkFile, String> {
    decode(bytes).map_err(|e| invalid(file_name, e))
}

/// 全体を読む前に、先頭の `work::MAGIC_LEN` バイトだけで断る
pub fn check_head(file_name: &str, head: &[u8]) -> Result<(), String> {
    work::check_magic(head).map_err(|e| invalid(file_name, e))
}

fn invalid(file_name: &str, e: String) -> String {
    format!("{file_name} の形式が不正です: {e}")
}
