//! 色単体ライブラリ(`assets/pigments/*.json`、git にコミットする)の保存/読込。
//! 保存名 = 顔料名: [`save`] は書き込む前に `pigment.name` を保存名で上書きする。
//! 欠落フィールドのある JSON は読込エラーにする。

use crate::assets::{asset_dir, json_delete, json_list, json_load, json_save, sanitize_name};
use pigment::Pigment;
use std::path::PathBuf;

pub fn pigments_dir() -> PathBuf {
    asset_dir("pigments")
}

pub fn list() -> Vec<String> {
    json_list(&pigments_dir())
}

/// 呼び出し側は戻り値の正規化後の名前を UI の顔料名へ反映する
pub fn save(name: &str, pigment: &Pigment) -> Result<(PathBuf, String), String> {
    let name = sanitize_name(name)?;
    let mut p = pigment.clone();
    p.name = name.clone();
    let path = json_save(&pigments_dir(), &name, &p, true)?;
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

    /// assets/pigments/ を実際に触るテストの直列化(一時色の save/delete と同梱一覧の
    /// 検査が並列に走ると、一覧と読込の間で件数が食い違う)
    static DIR_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn roundtrip() {
        let p = pigment::Palette::default_palette().pigments[0].clone();
        let json = serde_json::to_string(&p).unwrap();
        let back: Pigment = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }

    /// 一時名は同梱色と衝突させない
    #[test]
    fn save_then_delete() {
        let _guard = DIR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let name = "テスト用一時色(自動テスト)";
        let p = pigment::Palette::default_palette().pigments[0].clone();
        save(name, &p).unwrap();
        assert!(list().contains(&name.to_owned()));
        delete(name).unwrap();
        assert!(!list().contains(&name.to_owned()));
        assert!(delete(name).is_err(), "二重削除はエラーを返すはず");
    }

    #[test]
    fn bundled_pigments_load() {
        let _guard = DIR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
