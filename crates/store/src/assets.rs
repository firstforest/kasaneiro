use std::path::{Path, PathBuf};

#[cfg(not(feature = "embed-assets"))]
pub fn base_dir() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// ショートカットやターミナルからの起動で CWD は exe の場所と一致しない
#[cfg(feature = "embed-assets")]
pub fn base_dir() -> &'static Path {
    use std::sync::OnceLock;
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."))
    })
}

/// 無いフォルダはそのまま返す
pub fn real_dir(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned())
}

pub fn is_same_dir(a: &Path, b: &Path) -> bool {
    real_dir(a) == real_dir(b)
}

pub fn asset_dir(sub: &str) -> PathBuf {
    base_dir().join("assets").join(sub)
}

pub fn shader_dir() -> PathBuf {
    asset_dir("shaders")
}

/// Web 版はファイルを持てないので、ここから直接読む
#[cfg(any(feature = "embed-assets", target_arch = "wasm32"))]
static EMBEDDED_JSON_ASSETS: [(&str, include_dir::Dir<'static>); 5] = [
    (
        "pigments",
        include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../assets/pigments"),
    ),
    (
        "palettes",
        include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../assets/palettes"),
    ),
    (
        "presets",
        include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../assets/presets"),
    ),
    (
        "strokes",
        include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../assets/strokes"),
    ),
    (
        "music",
        include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../assets/music"),
    ),
];

/// ユーザーの編集・削除を起動のたびに上書き・復活させないよう、ディレクトリが既にあれば一切触らない
#[cfg(feature = "embed-assets")]
pub fn seed_default_assets() {
    for (sub, dir) in &EMBEDDED_JSON_ASSETS {
        let target = asset_dir(sub);
        if target.is_dir() {
            continue;
        }
        if let Err(e) = std::fs::create_dir_all(&target) {
            log::warn!("{} を作れません: {e}", target.display());
            continue;
        }
        for file in dir.files() {
            let path = target.join(file.path());
            if let Err(e) = std::fs::write(&path, file.contents()) {
                log::warn!("既定アセットを書き出せません({}): {e}", path.display());
            }
        }
    }
}

#[cfg(not(feature = "embed-assets"))]
pub fn seed_default_assets() {}

#[cfg(target_arch = "wasm32")]
fn embedded_dir(dir: &Path) -> Option<&'static include_dir::Dir<'static>> {
    let sub = dir.file_name()?.to_str()?;
    EMBEDDED_JSON_ASSETS
        .iter()
        .find(|(name, _)| *name == sub)
        .map(|(_, d)| d)
}

#[cfg(target_arch = "wasm32")]
const WEB_UNSUPPORTED: &str = "Web 版では保存できません";

/// `..\x` のような名前も、保存先のディレクトリ内の1ファイル名にする。
/// Windows は末尾の `.` / 空白を落として扱い、予約デバイス名(CON / NUL / COM1 など)は拡張子付きでも使えない
pub fn sanitize_name(name: &str) -> Result<String, String> {
    let replaced: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = replaced.trim().trim_end_matches(['.', ' ']);
    if trimmed.is_empty() {
        return Err(format!("「{name}」はファイル名に使えません"));
    }
    let stem = trimmed.split('.').next().unwrap_or("").to_ascii_uppercase();
    let numbered_device = (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.len() == 4
        && stem.as_bytes()[3].is_ascii_digit();
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered_device {
        return Ok(format!("_{trimmed}"));
    }
    Ok(trimmed.to_owned())
}

/// 手で置いた既存ファイルも読めるよう、保存時の正規化より緩く、保存先の外を指すものだけを拒否する
fn check_existing_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
        return Err(format!("名前「{name}」は使えません"));
    }
    Ok(())
}

/// 書き込み途中で落ちても既存ファイルが壊れないよう、別名で書いてから rename で置き換える
#[cfg(target_arch = "wasm32")]
pub fn write_atomic(_path: &Path, _bytes: &[u8]) -> Result<(), String> {
    Err(WEB_UNSUPPORTED.to_owned())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).map_err(|e| format!("{} に書けません: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{} へ置き換えられません: {e}", path.display())
    })
}

pub fn save_named(dir: &Path, name: &str, ext: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let name = sanitize_name(name)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
    let path = dir.join(format!("{name}.{ext}"));
    write_atomic(&path, bytes)?;
    Ok(path)
}

/// 名前は一覧から来たもの(保存時の正規化はかけない)
pub fn read_named(dir: &Path, name: &str, ext: &str) -> Result<Vec<u8>, String> {
    check_existing_name(name)?;
    let path = dir.join(format!("{name}.{ext}"));
    #[cfg(target_arch = "wasm32")]
    {
        embedded_dir(dir)
            .and_then(|d| d.get_file(d.path().join(format!("{name}.{ext}"))))
            .map(|f| f.contents().to_vec())
            .ok_or_else(|| format!("{} がありません", path.display()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    std::fs::read(&path).map_err(|e| format!("{} を読めません: {e}", path.display()))
}

#[cfg(target_arch = "wasm32")]
pub fn list_names(dir: &Path, ext: &str) -> Vec<String> {
    let Some(d) = embedded_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = d
        .files()
        .filter(|f| f.path().extension().is_some_and(|x| x == ext))
        .filter_map(|f| Some(f.path().file_stem()?.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names
}

#[cfg(not(target_arch = "wasm32"))]
pub fn list_names(dir: &Path, ext: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| {
            let path = e.ok()?.path();
            if path.extension().is_some_and(|x| x == ext) {
                Some(path.file_stem()?.to_string_lossy().into_owned())
            } else {
                None
            }
        })
        .collect();
    names.sort();
    names
}

const JSON_EXT: &str = "json";

pub fn json_save<T: serde::Serialize>(
    dir: &Path,
    name: &str,
    value: &T,
    pretty: bool,
) -> Result<PathBuf, String> {
    let json = if pretty {
        serde_json::to_vec_pretty(value)
    } else {
        serde_json::to_vec(value)
    }
    .map_err(|e| e.to_string())?;
    save_named(dir, name, JSON_EXT, &json)
}

pub fn json_load<T: serde::de::DeserializeOwned>(dir: &Path, name: &str) -> Result<T, String> {
    let bytes = read_named(dir, name, JSON_EXT)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{name}.json の形式が不正です: {e}"))
}

pub fn json_delete(dir: &Path, name: &str) -> Result<(), String> {
    check_existing_name(name)?;
    let path = dir.join(format!("{name}.{JSON_EXT}"));
    std::fs::remove_file(&path).map_err(|e| format!("{} を削除できません: {e}", path.display()))
}

pub fn json_list(dir: &Path) -> Vec<String> {
    list_names(dir, JSON_EXT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_replaces_forbidden_chars() {
        assert_eq!(
            sanitize_name("a/b\\c:d*e?f\"g<h>i|j").unwrap(),
            "a_b_c_d_e_f_g_h_i_j"
        );
        assert_eq!(sanitize_name("タブ\t改行\nX").unwrap(), "タブ_改行_X");
        assert_eq!(sanitize_name("  夕焼け  ").unwrap(), "夕焼け");
    }

    #[test]
    fn sanitize_blocks_traversal() {
        assert_eq!(sanitize_name("..\\..\\x").unwrap(), ".._.._x");
        assert_eq!(sanitize_name("../x").unwrap(), ".._x");
    }

    #[test]
    fn sanitize_rejects_empty_and_dots() {
        for bad in ["", "   ", ".", "..", "...", " . "] {
            assert!(sanitize_name(bad).is_err(), "{bad:?} は拒否されるはず");
        }
        assert_eq!(sanitize_name("名前.").unwrap(), "名前");
    }

    #[test]
    fn sanitize_escapes_reserved_device_names() {
        assert_eq!(sanitize_name("CON").unwrap(), "_CON");
        assert_eq!(sanitize_name("nul.txt").unwrap(), "_nul.txt");
        assert_eq!(sanitize_name("com1").unwrap(), "_com1");
        assert_eq!(sanitize_name("CONSOLE").unwrap(), "CONSOLE");
        assert_eq!(sanitize_name("COMA").unwrap(), "COMA");
    }

    #[test]
    fn existing_name_rejects_paths() {
        assert!(check_existing_name("../x").is_err());
        assert!(check_existing_name("a\\b").is_err());
        assert!(check_existing_name("..").is_err());
        assert!(check_existing_name("夕焼け").is_ok());
    }

    #[test]
    fn json_store_roundtrip() {
        let dir =
            std::env::temp_dir().join(format!("kasaneiro-assets-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = json_save(&dir, "a/b", &vec![1u32, 2, 3], true).unwrap();
        assert_eq!(path, dir.join("a_b.json"));
        assert_eq!(json_list(&dir), vec!["a_b".to_owned()]);
        let back: Vec<u32> = json_load(&dir, "a_b").unwrap();
        assert_eq!(back, vec![1, 2, 3]);
        json_save(&dir, "a_b", &vec![4u32], false).unwrap();
        let back: Vec<u32> = json_load(&dir, "a_b").unwrap();
        assert_eq!(back, vec![4]);
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().is_some_and(|x| x == "tmp"))
            .count();
        assert_eq!(leftovers, 0, ".tmp が残っています");
        json_delete(&dir, "a_b").unwrap();
        assert!(json_delete(&dir, "a_b").is_err());
        assert!(json_list(&dir).is_empty());
        assert!(json_save(&dir, " .. ", &0u32, true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
