//! パレット・ライブラリ(`assets/palettes/*.json`、git にコミットする)の保存/読込。
//! 顔料は4スロットまとめてが最小単位なので、欠落フィールドのある JSON は既定値で埋めず読込エラーにする。

use crate::assets::{asset_dir, json_delete, json_list, json_load, json_save};
use pigment::Palette;
use std::path::PathBuf;

pub fn palettes_dir() -> PathBuf {
    asset_dir("palettes")
}

pub fn list() -> Vec<String> {
    json_list(&palettes_dir())
}

pub fn save(name: &str, palette: &Palette) -> Result<PathBuf, String> {
    json_save(&palettes_dir(), name, palette, true)
}

pub fn delete(name: &str) -> Result<(), String> {
    json_delete(&palettes_dir(), name)
}

pub fn load(name: &str) -> Result<Palette, String> {
    json_load(&palettes_dir(), name)
}

/// 読めないファイルはスキップする。ファイル監視はせず、モーダルを開くとき・保存後・↻ でのみ呼ぶ
pub fn load_all() -> Vec<(String, Palette)> {
    list()
        .into_iter()
        .filter_map(|name| load(&name).ok().map(|p| (name, p)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// assets/palettes/ を実際に触るテストの直列化(一時パレットの save/delete と同梱一覧の
    /// 検査が並列に走ると、一覧と読込の間で件数が食い違う)
    static DIR_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn roundtrip() {
        let pal = Palette::default_palette();
        let json = serde_json::to_string(&pal).unwrap();
        let back: Palette = serde_json::from_str(&json).unwrap();
        assert_eq!(pal, back);
    }

    /// 一時名は同梱パレットと衝突させない
    #[test]
    fn save_then_delete() {
        let _guard = DIR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let name = "テスト用一時パレット(自動テスト)";
        let pal = Palette::default_palette();
        save(name, &pal).unwrap();
        assert!(list().contains(&name.to_owned()));
        delete(name).unwrap();
        assert!(!list().contains(&name.to_owned()));
        assert!(delete(name).is_err(), "二重削除はエラーを返すはず");
    }

    /// default.json と `Palette::default_palette()` の二重管理の検査(serde default を持つフィールドの書き漏れも検出する)
    #[test]
    fn bundled_default_matches_code() {
        let _guard = DIR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(load("default").unwrap(), Palette::default_palette());
    }

    #[test]
    fn bundled_palettes_load() {
        let _guard = DIR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for name in list() {
            load(&name).unwrap_or_else(|e| panic!("パレット {name}: {e}"));
        }
    }
}
