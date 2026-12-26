//! 色単体ライブラリ(`assets/pigments/*.json`、git にコミットする)の保存/読込。
//! 保存名 = 顔料名: [`save`] は書き込む前に `pigment.name` を保存名で上書きする。
//! 欠落フィールドのある JSON は読込エラーにする。

use crate::assets::{asset_dir, json_delete, json_list, json_load, json_save, sanitize_name};
use pigment::Pigment;
use std::path::{Path, PathBuf};

pub fn pigments_dir() -> PathBuf {
    asset_dir("pigments")
}

pub fn list() -> Vec<String> {
    json_list(&pigments_dir())
}

/// 呼び出し側は戻り値の正規化後の名前を UI の顔料名へ反映する
pub fn save(name: &str, pigment: &Pigment) -> Result<(PathBuf, String), String> {
    save_in(&pigments_dir(), name, pigment)
}

fn save_in(dir: &Path, name: &str, pigment: &Pigment) -> Result<(PathBuf, String), String> {
    let name = sanitize_name(name)?;
    let mut p = pigment.clone();
    p.name = name.clone();
    let path = json_save(dir, &name, &p, true)?;
    Ok((path, name))
}

pub fn delete(name: &str) -> Result<(), String> {
    json_delete(&pigments_dir(), name)
}

pub fn load(name: &str) -> Result<Pigment, String> {
    json_load(&pigments_dir(), name)
}

/// 読めないファイルはスキップする。ファイル監視はせず、モーダルを開くとき・保存後・↻ でのみ呼ぶ
pub fn load_all() -> Vec<(String, Pigment)> {
    list()
        .into_iter()
        .filter_map(|name| load(&name).ok().map(|p| (name, p)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_pigment_takes_the_saved_name() {
        let dir = std::env::temp_dir().join(format!("kasaneiro-pigments-{}", std::process::id()));
        let pigment = pigment::Palette::default_palette().pigments[0].clone();
        let (_, saved_name) = save_in(&dir, "空/青", &pigment).unwrap();
        let loaded: Pigment = json_load(&dir, &saved_name).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(saved_name, "空_青");
        assert_eq!(
            loaded,
            Pigment {
                name: saved_name,
                ..pigment
            }
        );
    }

    #[test]
    fn bundled_pigments_load() {
        let all = load_all();
        assert!(
            !all.is_empty(),
            "同梱の色が1つもありません(assets/pigments/)"
        );
        assert_eq!(all.len(), list().len(), "読めない同梱 JSON があります");
        for (name, p) in &all {
            assert_eq!(&p.name, name, "保存名と顔料名がズレています: {name}.json");
        }
    }
}
