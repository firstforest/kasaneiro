//! パレット・ライブラリ(`assets/palettes/*.json`、git にコミットする)の保存/読込。
//! 顔料は4スロットまとめてが最小単位なので、欠落フィールドのある JSON は既定値で埋めず読込エラーにする。

use crate::assets::{asset_dir, json_delete, json_list, json_load, json_save};
use pigment::Palette;
use std::path::{Path, PathBuf};

pub fn palettes_dir() -> PathBuf {
    asset_dir("palettes")
}

pub fn list() -> Vec<String> {
    json_list(&palettes_dir())
}

pub fn save(name: &str, palette: &Palette) -> Result<PathBuf, String> {
    save_in(&palettes_dir(), name, palette)
}

fn save_in(dir: &Path, name: &str, palette: &Palette) -> Result<PathBuf, String> {
    json_save(dir, name, palette, true)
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

    #[test]
    fn saved_palette_loads_back_unchanged() {
        let dir = std::env::temp_dir().join(format!("kasaneiro-palettes-{}", std::process::id()));
        let mut palette = Palette::default_palette();
        palette.pigments.reverse();
        save_in(&dir, "夕焼け", &palette).unwrap();
        let loaded: Palette = json_load(&dir, "夕焼け").unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(loaded, palette);
    }

    /// default.json と `Palette::default_palette()` の二重管理の検査(serde default を持つフィールドの書き漏れも検出する)
    #[test]
    fn bundled_default_matches_code() {
        assert_eq!(load("default").unwrap(), Palette::default_palette());
    }

    #[test]
    fn bundled_palettes_load() {
        for name in list() {
            load(&name).unwrap_or_else(|e| panic!("パレット {name}: {e}"));
        }
    }
}
