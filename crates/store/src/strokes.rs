//! ストローク記録(assets/strokes/*.json)の保存/読込。

use crate::assets::{asset_dir, json_list, json_load, json_save};
use pigment::Palette;
use std::path::PathBuf;

use replay::{Recording, StoredRecording};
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
}
