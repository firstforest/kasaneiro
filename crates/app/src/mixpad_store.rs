//! 混色皿の中身の保存(eframe の保存先の `mixpad.bin`)。濡れたまま戻すので湿レイヤーの
//! [水, 浮遊, 沈着] をそのまま持つ。パレットは保存しない(戻した皿は今のパレットで発色する)。
//!
//! 形式: `MAGIC "KSM1"` + 1辺(u32 LE)+ f32 LE の [水, 浮遊, 沈着](各 1辺²×4)。

use std::path::PathBuf;

const MAGIC: &[u8; 4] = b"KSM1";
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
const FILE_NAME: &str = "mixpad.bin";

/// 各 size²·4 f32、行連続
#[derive(Debug, PartialEq)]
pub(crate) struct MixpadState {
    pub size: u32,
    pub wet: [Vec<f32>; 3],
}

#[cfg(not(target_arch = "wasm32"))]
fn path() -> Option<PathBuf> {
    eframe::storage_dir(crate::APP_ID).map(|dir| dir.join(FILE_NAME))
}

/// Web 版はファイルの保存先を持たない(読まず、書かない)
#[cfg(target_arch = "wasm32")]
fn path() -> Option<PathBuf> {
    None
}

pub(crate) fn save(state: &MixpadState) -> Result<PathBuf, String> {
    let path = path().ok_or("保存先のフォルダが分かりません")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
    }
    store::assets::write_atomic(&path, &encode(state))?;
    Ok(path)
}

pub(crate) fn load() -> Result<Option<MixpadState>, String> {
    let Some(path) = path() else {
        return Ok(None);
    };
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{} を読めません: {e}", path.display())),
    };
    decode(&bytes)
        .map(Some)
        .map_err(|e| format!("{} の形式が不正です: {e}", path.display()))
}

fn encode(state: &MixpadState) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + state.wet.iter().map(|v| v.len() * 4).sum::<usize>());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&state.size.to_le_bytes());
    for v in &state.wet {
        for f in v {
            out.extend_from_slice(&f.to_le_bytes());
        }
    }
    out
}

fn decode(bytes: &[u8]) -> Result<MixpadState, String> {
    if bytes.len() < 8 || &bytes[..4] != MAGIC {
        return Err("混色皿のファイルではありません".to_owned());
    }
    let size = u32::from_le_bytes(bytes[4..8].try_into().expect("4 バイト"));
    let per = (size as usize)
        .checked_mul(size as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or("大きさが不正です")?;
    let body = &bytes[8..];
    if body.len() != per * 3 * 4 {
        return Err(format!(
            "大きさ {size} に対してデータの長さが合いません({} バイト)",
            body.len()
        ));
    }
    let floats: Vec<f32> = body
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes(c.try_into().expect("4 バイト")))
        .collect();
    let wet = [0, 1, 2].map(|k| floats[k * per..(k + 1) * per].to_vec());
    Ok(MixpadState { size, wet })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> MixpadState {
        let n = 2 * 2 * 4;
        MixpadState {
            size: 2,
            wet: [0, 1, 2].map(|k| (0..n).map(|i| (k * 100 + i) as f32 * 0.5).collect()),
        }
    }

    #[test]
    fn roundtrip() {
        let state = sample();
        assert_eq!(decode(&encode(&state)).unwrap(), state);
    }

    #[test]
    fn rejects_wrong_length() {
        let mut bytes = encode(&sample());
        bytes.push(0);
        assert!(decode(&bytes).is_err());
        bytes.truncate(bytes.len() - 5);
        assert!(decode(&bytes).is_err());
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode(b"KSN2\0\0\0\0").is_err());
        assert!(decode(b"KS").is_err());
    }
}
