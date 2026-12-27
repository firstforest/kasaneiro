mod device;
mod performer;

pub use device::open_gpu;
pub use performer::Performer;

use canvas::CanvasSpec;
use pigment::{Palette, Pigment};
use script::{Script, Step};
use std::collections::BTreeSet;
use std::path::Path;

pub const FINISHED_PICTURE: &str = "完成";

pub struct Picture {
    pub spec: CanvasSpec,
    pub rgba: Vec<u8>,
}

pub fn read_script(path: &Path) -> Result<Script, String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let bytes = std::fs::read(path).map_err(|e| fail(&e))?;
    let script: Script = serde_json::from_slice(&bytes).map_err(|e| fail(&e))?;
    script.check().map_err(|e| fail(&e))?;
    for step in script.steps() {
        if let Step::Palette(names) = step {
            load_palette(names)?;
        }
    }
    check_picture_files(script.steps())?;
    Ok(script)
}

/// 大文字と小文字を区別しない環境でも重ならないようにする
fn check_picture_files(steps: &[Step]) -> Result<(), String> {
    let mut used = BTreeSet::from([FINISHED_PICTURE.to_owned()]);
    for (number, step) in (1..).zip(steps) {
        if let Step::Picture(name) = step {
            let file = store::assets::sanitize_name(name)
                .map_err(|e| format!("{number}番目の手順: {e}"))?;
            if !used.insert(file.to_lowercase()) {
                return Err(format!(
                    "{number}番目の手順: 画像「{file}.png」がほかの画像と重なります"
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn load_palette(names: &[String; 4]) -> Result<Palette, String> {
    load_palette_from(&store::pigments::pigments_dir(), names)
}

/// 複製した色のファイルは中の名前が元のままで、台本の `colors` から引けないので、台本に書いた名前にする
fn load_palette_from(dir: &Path, names: &[String; 4]) -> Result<Palette, String> {
    let load = |name: &String| {
        let pigment: Pigment = store::assets::json_load(dir, name)?;
        Ok::<_, String>(Pigment {
            name: name.clone(),
            ..pigment
        })
    };
    let [a, b, c, d] = names;
    Ok(Palette {
        pigments: [load(a)?, load(b)?, load(c)?, load(d)?],
    })
}

pub fn perform(
    performer: &mut Performer,
    steps: &[Step],
    mut on_picture: impl FnMut(&str, Picture) -> Result<(), String>,
    mut on_progress: impl FnMut(usize),
) -> Result<(), String> {
    for (number, step) in (1..).zip(steps) {
        let performed = if let Step::Picture(name) = step {
            performer
                .picture()
                .and_then(|picture| on_picture(name, picture))
        } else {
            performer.perform(step)
        };
        performed.map_err(|e| format!("{number}番目の手順: {e}"))?;
        on_progress(number);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_scripts_are_playable() {
        let dir = store::assets::asset_dir("scripts");
        let names = store::assets::list_names(&dir, "json");
        assert!(!names.is_empty());
        for name in names {
            read_script(&dir.join(format!("{name}.json"))).unwrap();
        }
    }

    fn read(name: &str, steps: &str) -> Result<Script, String> {
        let path = std::env::temp_dir().join(format!("draw-{name}-{}.json", std::process::id()));
        let json = format!(r#"{{"canvas": "A6 縦", "steps": [{steps}]}}"#);
        std::fs::write(&path, json).unwrap();
        let script = read_script(&path);
        std::fs::remove_file(&path).unwrap();
        script
    }

    #[test]
    fn copied_color_is_found_by_its_file_name() {
        let dir = std::env::temp_dir().join(format!("draw-pigments-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let originals = Palette::default_palette().pigments;
        let copies = ["写し1", "写し2", "写し3", "写し4"].map(str::to_owned);
        for (copy, original) in copies.iter().zip(&originals) {
            store::assets::json_save(&dir, copy, original, true).unwrap();
        }
        let loaded = load_palette_from(&dir, &copies);
        std::fs::remove_dir_all(&dir).unwrap();
        let loaded = loaded.unwrap().pigments;
        assert_eq!(loaded.each_ref().map(|p| p.rgb), originals.map(|p| p.rgb));

        let steps = r#"{"radius": 4, "colors": {"写し3": 2}, "path": [[0, 0]]}"#;
        let paint: script::Paint = serde_json::from_str(steps).unwrap();
        let dip = paint.dip(&loaded.map(|p| p.name)).unwrap();
        assert_eq!(dip.pigment, [0.0, 0.0, 2.0, 0.0]);
    }

    #[test]
    fn color_missing_from_library_is_refused_before_drawing() {
        let error = read("color", r#"{"palette": ["ない色", "あ", "い", "う"]}"#).unwrap_err();
        assert!(error.contains("ない色"), "{error}");
    }

    #[test]
    fn pictures_that_would_overwrite_each_other_are_refused_before_drawing() {
        let picture = |name: &str| format!(r#"{{"picture": "{name}"}}"#);
        assert!(read("distinct", &[picture("空"), picture("月")].join(",")).is_ok());
        for second in ["a_b", "a/b", "A_B", "完成", ""] {
            let steps = [picture("a_b"), picture(second)].join(",");
            let error = read("picture", &steps).expect_err(second);
            assert!(error.contains("2番目"), "{second}: {error}");
        }
    }
}
