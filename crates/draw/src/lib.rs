mod device;
mod performer;

pub use device::open_gpu;
pub use performer::Performer;

use canvas::CanvasSpec;
use pigment::Palette;
use script::{Script, Step};
use std::path::Path;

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
    Ok(script)
}

pub(crate) fn load_palette(names: &[String; 4]) -> Result<Palette, String> {
    let [a, b, c, d] = names;
    let load = |name: &String| store::pigments::load(name);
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

    #[test]
    fn color_missing_from_library_is_refused_before_drawing() {
        let path = std::env::temp_dir().join(format!("draw-script-{}.json", std::process::id()));
        let json = r#"{"canvas": "A6 縦", "steps": [{"palette": ["ない色", "あ", "い", "う"]}]}"#;
        std::fs::write(&path, json).unwrap();
        let read = read_script(&path);
        std::fs::remove_file(&path).unwrap();
        assert!(read.unwrap_err().contains("ない色"));
    }
}
