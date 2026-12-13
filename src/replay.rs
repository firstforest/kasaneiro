//! ストローク記録の保存/読込。モデル本体は [`paint_core::replay`] にあり、ここで再エクスポートする。

use crate::assets::{asset_dir, json_list, json_load, json_save};
use pigment::Palette;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub use paint_core::replay::*;

/// ファイルに保存するストローク記録。再生は常に記録時のパレットへ切り替える
/// (スロット番号だけだと、後から顔料を編集したとき色が変わる)。
/// `#[serde(flatten)]` により JSON は `{"strokes":[...],"palette":{...}}`。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredRecording {
    #[serde(flatten)]
    pub recording: Recording,
    pub palette: Palette,
}

pub fn strokes_dir() -> PathBuf {
    asset_dir("strokes")
}

pub fn list() -> Vec<String> {
    json_list(&strokes_dir())
}

/// 記録はサイズが大きいので整形しない JSON で保存する
pub fn save(name: &str, recording: &Recording, palette: &Palette) -> Result<PathBuf, String> {
    let stored = StoredRecording {
        recording: recording.clone(),
        palette: palette.clone(),
    };
    json_save(&strokes_dir(), name, &stored, false)
}

pub fn load(name: &str) -> Result<StoredRecording, String> {
    json_load(&strokes_dir(), name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_strokes_load() {
        for name in list() {
            let stored = load(&name).unwrap_or_else(|e| panic!("ストローク {name}: {e}"));
            assert!(!stored.recording.is_empty(), "{name} が空です");
        }
    }

    #[test]
    fn stored_recording_roundtrip_with_palette() {
        let mut rec = Recording::default();
        rec.strokes.push(RecordedStroke {
            channel: 1,
            tool: 0,
            load: None,
            points: vec![TimedPoint {
                frame: 0,
                pos: [1.0, 2.0],
                pressure: 1.0,
            }],
        });
        let pal = pigment::Palette::default_palette();
        let stored = StoredRecording {
            recording: rec,
            palette: pal.clone(),
        };
        let json = serde_json::to_string(&stored).unwrap();
        let back: StoredRecording = serde_json::from_str(&json).unwrap();
        assert_eq!(back.palette, pal);
        assert_eq!(back.recording.strokes.len(), 1);
    }
}
