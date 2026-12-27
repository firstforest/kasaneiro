use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const SCREEN_TESTS: &[&str] = &["ui", "e2e"];
const PICTURE_TEST_PREFIXES: &[&str] = &["engine_", "studio_"];
const NOT_TESTED: &[&str] = &[".claude/", ".github/", "docs/", "web/"];
const ROOT_CRATE_DIRS: &[&str] = &["src/", "tests/"];

struct Member {
    dependencies: Vec<String>,
    tests: Vec<String>,
}

pub(crate) struct Workspace {
    root: String,
    members: BTreeMap<String, Member>,
}

#[derive(Debug, PartialEq)]
enum Affected<'a> {
    Nothing,
    Crate(&'a str),
    Everything,
}

impl Workspace {
    /// `cargo metadata --no-deps` の出力から作る
    pub(crate) fn from_metadata(metadata: &Value) -> Result<Self, String> {
        let packages = metadata["packages"].as_array().ok_or("packages が無い")?;
        let root_manifest = format!(
            "{}/Cargo.toml",
            text(&metadata["workspace_root"])?.replace('\\', "/")
        );
        let mut root = None;
        let mut members = BTreeMap::new();
        for package in packages {
            let name = text(&package["name"])?;
            if text(&package["manifest_path"])?.replace('\\', "/") == root_manifest {
                root = Some(name.clone());
            }
            let dependencies = list(&package["dependencies"])?
                .iter()
                .filter(|d| d["path"].is_string())
                .map(|d| text(&d["name"]))
                .collect::<Result<_, _>>()?;
            let tests = list(&package["targets"])?
                .iter()
                .map(|t| text(&t["name"]))
                .filter(|t| t.as_ref().map_or(true, |t| is_selectable(t)))
                .collect::<Result<_, _>>()?;
            members.insert(
                name,
                Member {
                    dependencies,
                    tests,
                },
            );
        }
        Ok(Self {
            root: root.ok_or("ルートの crate が無い")?,
            members,
        })
    }

    /// (回すテスト, 飛ばすテスト)
    pub(crate) fn split_tests(&self, changed_files: &[String]) -> (Vec<&str>, Vec<&str>) {
        let affected: Vec<_> = changed_files.iter().map(|f| self.affected_by(f)).collect();
        let (mut run, mut skip) = (Vec::new(), Vec::new());
        for (name, member) in &self.members {
            let linked = self.linked_from(name);
            let needed = affected.iter().any(|a| match a {
                Affected::Nothing => false,
                Affected::Crate(c) => linked.contains(c),
                Affected::Everything => true,
            });
            let tests = member.tests.iter().map(String::as_str);
            if needed {
                run.extend(tests);
            } else {
                skip.extend(tests);
            }
        }
        (run, skip)
    }

    fn affected_by(&self, file: &str) -> Affected<'_> {
        if let Some(name) = file
            .strip_prefix("crates/")
            .and_then(|rest| rest.split('/').next())
            .and_then(|dir| self.members.get_key_value(dir))
        {
            return Affected::Crate(name.0);
        }
        if ROOT_CRATE_DIRS.iter().any(|dir| file.starts_with(dir)) {
            return Affected::Crate(&self.root);
        }
        let document = !file.contains('/') && file.ends_with(".md");
        if document || NOT_TESTED.iter().any(|dir| file.starts_with(dir)) {
            return Affected::Nothing;
        }
        Affected::Everything
    }

    fn linked_from<'a>(&'a self, name: &'a str) -> BTreeSet<&'a str> {
        let mut linked = BTreeSet::new();
        let mut stack = vec![name];
        while let Some(name) = stack.pop() {
            if linked.insert(name) {
                stack.extend(self.members[name].dependencies.iter().map(String::as_str));
            }
        }
        linked
    }
}

fn is_selectable(target: &str) -> bool {
    SCREEN_TESTS.contains(&target) || PICTURE_TEST_PREFIXES.iter().any(|p| target.starts_with(p))
}

fn text(value: &Value) -> Result<String, String> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("文字列でない: {value}"))
}

fn list(value: &Value) -> Result<&Vec<Value>, String> {
    value
        .as_array()
        .ok_or_else(|| format!("配列でない: {value}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENGINE: &[&str] = &["engine_journal", "engine_watercolor"];
    const STUDIO: &[&str] = &["studio_draw", "studio_operations", "studio_video"];
    const SCREEN: &[&str] = SCREEN_TESTS;

    fn tests_for(files: &[&str]) -> Vec<String> {
        let files: Vec<String> = files.iter().map(|f| (*f).to_owned()).collect();
        let workspace = Workspace::from_metadata(&crate::metadata().unwrap()).unwrap();
        let (run, skip) = workspace.split_tests(&files);
        assert_eq!(
            run.len() + skip.len(),
            ENGINE.len() + STUDIO.len() + SCREEN.len()
        );
        let mut run: Vec<String> = run.into_iter().map(str::to_owned).collect();
        run.sort();
        run
    }

    fn sorted(groups: &[&[&str]]) -> Vec<String> {
        let mut all: Vec<String> = groups.concat().iter().map(|t| (*t).to_owned()).collect();
        all.sort();
        all
    }

    #[test]
    fn screen_change_skips_engine_and_studio() {
        for file in ["crates/app/src/ui/panels.rs", "tests/ui.rs"] {
            assert_eq!(tests_for(&[file]), sorted(&[SCREEN]), "{file}");
        }
    }

    #[test]
    fn studio_change_skips_engine_only() {
        assert_eq!(
            tests_for(&["crates/studio/src/undo.rs"]),
            sorted(&[STUDIO, SCREEN])
        );
    }

    #[test]
    fn engine_and_what_it_uses_run_everything() {
        for file in [
            "crates/gpu/src/frame.rs",
            "crates/brush/src/lib.rs",
            "crates/paper/src/lib.rs",
            "crates/test-engine/src/lib.rs",
            "assets/shaders/display.wgsl",
            "Cargo.lock",
            "mise.toml",
            "crates/removed-crate/src/lib.rs",
        ] {
            assert_eq!(
                tests_for(&[file]),
                sorted(&[ENGINE, STUDIO, SCREEN]),
                "{file}"
            );
        }
    }

    #[test]
    fn documents_run_nothing() {
        assert_eq!(
            tests_for(&["docs/status.md", "README.md", ".github/workflows/ci.yml"]),
            sorted(&[])
        );
    }
}
