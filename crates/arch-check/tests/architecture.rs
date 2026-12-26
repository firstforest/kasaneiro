//! crate 構成の制約の検査。依存の向きの正典はこのファイルの `CRATES` 表
//! (docs/architecture.md §2 の図はここから起こす)。方針は docs/design.md §3.1。
//!
//! - `crate_dependencies_follow_layers`: workspace 内の直接依存が表どおりか、ドメイン層・形式層の直接の外部依存が
//!   許可リストの中か、推移的にも wgpu / egui をリンクしないか、名指しで絞った crate(mixbox など)に誰が依存しているか
//! - `domain_and_format_crates_stay_pure`: ドメイン層・形式層のソースがファイル・環境・時刻・プロセスに触れないか
//! - `domain_state_is_private`: ドメイン層の構造体が、全フィールド公開のデータ(`DATA_TYPES`)か、全フィールド非公開の状態か
//! - `keys_are_read_only_through_keymap`: キー・修飾キーの判定が `app::keys` の外にないか
//! - `mixbox_stays_in_the_mix_engine`: mixbox の名前と係数が、混色エンジンとクレジット表示の外に出ていないか
//! - `compute_shader_table_matches_files`: `COMPUTE_SHADERS` 表・`assets/shaders/`・使う側が過不足なく一致するか
//! - `crates_inherit_workspace_lints`: 全 crate が `[workspace.lints]` を引き継ぐか

mod source;

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Layer {
    /// 仕様の概念のモデル。wgpu / egui / ファイルを知らない
    Domain,
    /// GPU に送る形とファイル形式。ドメインと同じく外の世界に触れない
    Format,
    /// 保存先・GPU・動画・UI。ファイルや OS に触れてよい
    Infra,
    /// 起動とテスト用の再エクスポート
    Entry,
}
use Layer::*;

const ANY: &[&str] = &["*"];

/// crate を足したらここに1行: (名前, 層, 直接依存してよい workspace crate)
const CRATES: &[(&str, Layer, &[&str])] = &[
    ("km", Domain, &[]),
    ("pigment", Domain, &[]),
    ("mix", Domain, &["pigment"]),
    ("geom", Domain, &[]),
    ("params", Domain, &[]),
    ("paper", Domain, &[]),
    ("clock", Domain, &[]),
    ("keymap", Domain, &[]),
    ("document", Domain, &[]),
    ("usage", Domain, &["keymap"]),
    ("canvas", Domain, &["geom"]),
    ("brush", Domain, &["params"]),
    ("layers", Domain, &["pigment"]),
    ("lineart", Domain, &["brush", "canvas", "geom", "params"]),
    ("tool", Domain, &["lineart", "params"]),
    ("history", Domain, &["lineart", "params"]),
    ("replay", Domain, &["tool", "brush", "params", "pigment"]),
    ("cue", Domain, &[]),
    (
        "cue-track",
        Domain,
        &[
            "cue", "brush", "layers", "lineart", "mix", "pigment", "replay", "tool",
        ],
    ),
    ("music", Domain, &["cue"]),
    ("synth", Domain, &["music"]),
    (
        "gpu-wire",
        Format,
        &["lineart", "layers", "brush", "canvas", "params", "pigment"],
    ),
    (
        "work",
        Format,
        &["gpu-wire", "layers", "canvas", "params", "pigment"],
    ),
    (
        "journal",
        Format,
        &["layers", "lineart", "brush", "canvas", "params", "pigment"],
    ),
    (
        "store",
        Infra,
        &["work", "journal", "replay", "usage", "params", "pigment"],
    ),
    (
        "gpu",
        Infra,
        &[
            "gpu-wire", "work", "journal", "layers", "lineart", "mix", "tool", "paper", "brush",
            "canvas", "params", "pigment",
        ],
    ),
    (
        "video",
        Infra,
        &[
            "gpu", "store", "journal", "replay", "brush", "canvas", "params", "pigment",
        ],
    ),
    ("cue-link", Infra, &["cue"]),
    (
        "kasaneoto",
        Infra,
        &[
            "cue-link",
            "cue-track",
            "cue",
            "layers",
            "music",
            "synth",
            "store",
            "replay",
            "brush",
            "params",
            "pigment",
        ],
    ),
    (
        "studio",
        Infra,
        &[
            "gpu",
            "cue-link",
            "cue-track",
            "cue",
            "journal",
            "work",
            "document",
            "history",
            "replay",
            "tool",
            "layers",
            "lineart",
            "brush",
            "canvas",
            "geom",
            "params",
            "pigment",
            "usage",
        ],
    ),
    ("usage-report", Entry, &["store", "usage"]),
    ("app", Infra, ANY),
    ("kasaneiro", Entry, ANY),
    ("arch-check", Entry, &[]),
];

/// ドメイン層が直接依存してよい外部 crate。SimParams / Splat は uniform にそのまま送る Pod なので bytemuck を許す
const DOMAIN_EXTERNAL: &[&str] = &["serde", "bytemuck", "mixbox"];
const FORMAT_EXTERNAL: &[&str] = &["serde", "bytemuck", "serde_json", "flate2"];
/// ドメイン層・形式層が推移的にもリンクしてはいけない外部 crate
const NEVER_BELOW_INFRA: &[&str] = &["wgpu", "egui", "eframe", "winit"];

const UI_FRAMEWORKS: &[&str] = &["egui", "eframe", "winit"];

/// 直接依存してよい crate を名指しで絞る外部 crate
const ONLY_FROM: &[(&str, &[&str])] = &[
    // CC BY-NC。商用化時に差し替える範囲を mix に閉じる(WGSL 側は `mixbox_stays_in_the_mix_engine`)
    ("mixbox", &["mix"]),
    // 描画エンジンは UI の枠組みを知らない
    ("eframe", &["app", "kasaneiro"]),
    ("wgpu", &["gpu"]),
    ("cpal", &["kasaneoto"]),
];

/// ドメイン層・形式層のソースから参照してはいけないパス(配下も含む。別名は `use` をたどって解決する)
const FORBIDDEN_PATHS: &[&str] = &[
    "std::fs",
    "std::env",
    "std::process",
    "std::net",
    "std::thread",
    "std::time::Instant::now",
    "std::time::SystemTime",
    "include_str",
    "include_bytes",
];

/// ドメイン層で全フィールドを公開してよい構造体。守る不変条件を持たない値だけを載せる
const DATA_TYPES: &[(&str, &[&str])] = &[
    ("cue", &["Hsv", "BrushTone"]),
    ("cue-track", &["Contact"]),
    (
        "music",
        &[
            "Note",
            "Mix",
            "Event",
            "Layer",
            "MusicSettings",
            "Chord",
            "Part",
            "Scenes",
            "TouchLayer",
            "MelodyLayer",
            "KeysLayer",
            "ArpLayer",
            "BassLayer",
            "BeatLayer",
            "DriftLayer",
            "DriftLoop",
            "Echo",
            "WeaveLayer",
            "HueInstrument",
            "BedLayer",
            "Reverb",
            "Timbre",
            "HueTimbre",
        ],
    ),
    ("synth", &["Bands"]),
    ("pigment", &["Pigment", "Palette"]),
    ("geom", &["Vec2", "Rect"]),
    ("params", &["SimParams"]),
    ("keymap", &["Mods", "Chord", "Binding", "Section"]),
    ("usage", &["Entry"]),
    ("canvas", &["CanvasSpec", "CanvasPreset"]),
    ("brush", &["Splat", "Chamber", "BrushLoad", "BrushFrame"]),
    ("layers", &["DriedLayer", "SlotMoves"]),
    ("lineart", &["LineTransform", "RasterStroke"]),
    (
        "replay",
        &[
            "TimedPoint",
            "RecordedStroke",
            "Recording",
            "StoredRecording",
        ],
    ),
];

/// キー入力を読んでよい唯一のファイル
const KEYS_FILE: &str = "crates/app/src/keys.rs";
const KEY_PATHS: &[&str] = &["egui::Key", "egui::Modifiers", "egui::Event::Key"];
const KEY_METHODS: &[&str] = &[
    "key_pressed",
    "key_down",
    "key_released",
    "consume_key",
    "consume_shortcut",
];

/// compute パスではない WGSL
const NON_COMPUTE_SHADERS: &[&str] = &["common.wgsl", "display.wgsl", "mix_mixbox.wgsl"];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn layer_of(name: &str) -> Option<(Layer, &'static [&'static str])> {
    CRATES.iter().find(|c| c.0 == name).map(|c| (c.1, c.2))
}

fn metadata() -> Value {
    let out = std::process::Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--manifest-path",
        ])
        .arg(workspace_root().join("Cargo.toml"))
        .output()
        .expect("cargo metadata を起動できません");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("cargo metadata の出力")
}

fn strs(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().expect("配列").iter()
}

fn package_names(metadata: &Value) -> BTreeMap<&str, &str> {
    strs(&metadata["packages"])
        .map(|p| (p["id"].as_str().unwrap(), p["name"].as_str().unwrap()))
        .collect()
}

/// 通常の依存だけ(dev / build は見ない)
fn dependency_graph(metadata: &Value) -> BTreeMap<&str, Vec<&str>> {
    strs(&metadata["resolve"]["nodes"])
        .map(|n| {
            let deps = strs(&n["deps"])
                .filter(|d| strs(&d["dep_kinds"]).any(|k| k["kind"].is_null()))
                .map(|d| d["pkg"].as_str().unwrap())
                .collect();
            (n["id"].as_str().unwrap(), deps)
        })
        .collect()
}

fn linked_packages<'a>(graph: &BTreeMap<&'a str, Vec<&'a str>>, from: &str) -> BTreeSet<&'a str> {
    let mut reach = BTreeSet::new();
    let mut stack: Vec<&str> = graph[from].clone();
    while let Some(id) = stack.pop() {
        if reach.insert(id) {
            stack.extend(&graph[id]);
        }
    }
    reach
}

#[test]
fn studio_does_not_link_ui_frameworks() {
    let m = metadata();
    let name = package_names(&m);
    let studio = name.iter().find(|(_, n)| **n == "studio").unwrap().0;
    let linked: Vec<&str> = linked_packages(&dependency_graph(&m), studio)
        .iter()
        .map(|id| name[id])
        .filter(|n| UI_FRAMEWORKS.contains(n))
        .collect();
    assert!(linked.is_empty(), "studio ⇒ {linked:?}");
}

#[test]
fn crate_dependencies_follow_layers() {
    let m = metadata();
    let members: BTreeSet<&str> = strs(&m["workspace_members"])
        .map(|v| v.as_str().unwrap())
        .collect();
    let name = package_names(&m);
    let graph = dependency_graph(&m);

    let mut errors = Vec::new();
    for id in &members {
        let me = name[id];
        let Some((layer, allowed)) = layer_of(me) else {
            errors.push(format!(
                "{me}: CRATES 表にありません(層と依存してよい crate を1行足してください)"
            ));
            continue;
        };
        for dep in &graph[id] {
            let d = name[dep];
            if members.contains(dep) {
                if allowed != ANY && !allowed.contains(&d) {
                    errors.push(format!("{me} → {d}: 表で許していない workspace 依存"));
                }
            } else if let Some((_, only)) = ONLY_FROM.iter().find(|o| o.0 == d)
                && !only.contains(&me)
            {
                errors.push(format!(
                    "{me} → {d}: {d} に直接依存してよいのは {only:?} だけ"
                ));
            }
        }
        let external = match layer {
            Domain => DOMAIN_EXTERNAL,
            Format => FORMAT_EXTERNAL,
            Infra | Entry => continue,
        };
        for d in graph[id]
            .iter()
            .filter(|d| !members.contains(**d))
            .map(|d| name[d])
        {
            if !external.contains(&d) {
                errors.push(format!(
                    "{me} → {d}: {layer:?} 層が直接依存してよい外部 crate ではありません"
                ));
            }
        }
        for d in linked_packages(&graph, id)
            .iter()
            .map(|x| name[x])
            .filter(|d| NEVER_BELOW_INFRA.contains(d))
        {
            errors.push(format!(
                "{me} ⇒ {d}: {layer:?} 層は推移的にも {d} をリンクしない"
            ));
        }
    }
    for (c, _, _) in CRATES {
        if !members.iter().any(|id| name[id] == *c) {
            errors.push(format!("{c}: CRATES 表にあるが workspace にありません"));
        }
    }
    assert!(errors.is_empty(), "\n{}", errors.join("\n"));
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|x| x == "rs") {
            out.push(path);
        }
    }
}

/// crate の src 配下を (リポジトリ直下からのパス, 構文木つきのソース) で返す
fn sources(dir: &str) -> Vec<(String, source::Source)> {
    let root = workspace_root();
    let mut files = Vec::new();
    rust_files(&root.join(dir), &mut files);
    files
        .into_iter()
        .map(|f| {
            let rel = f.strip_prefix(&root).unwrap().to_string_lossy();
            let rel = rel.replace('\\', "/");
            let src = source::Source::parse(&std::fs::read_to_string(&f).unwrap())
                .unwrap_or_else(|e| panic!("{rel}: {e}"));
            (rel, src)
        })
        .collect()
}

#[test]
fn domain_and_format_crates_stay_pure() {
    let mut errors = Vec::new();
    for (c, _, _) in CRATES.iter().filter(|c| matches!(c.1, Domain | Format)) {
        for (file, src) in sources(&format!("crates/{c}/src")) {
            for (line, path) in src.references(FORBIDDEN_PATHS) {
                errors.push(format!("{file}:{line}: {path}"));
            }
        }
    }
    assert!(
        errors.is_empty(),
        "ドメイン層・形式層はファイル・環境・時刻・プロセスに触れない(置き場は store などの Infra 層):\n{}",
        errors.join("\n")
    );
}

#[test]
fn domain_state_is_private() {
    let mut errors = Vec::new();
    for (c, _, _) in CRATES.iter().filter(|c| c.1 == Domain) {
        let data = DATA_TYPES
            .iter()
            .find(|d| d.0 == *c)
            .map_or(&[][..], |d| d.1);
        let mut open = BTreeSet::new();
        for (file, src) in sources(&format!("crates/{c}/src")) {
            for s in src.structs() {
                if s.public_fields == 0 {
                    continue;
                }
                let at = format!("{file}:{}: {}", s.line, s.name);
                if s.public_fields < s.fields {
                    errors.push(format!("{at}: 公開と非公開のフィールドが混ざっています"));
                } else if !data.contains(&s.name.as_str()) {
                    errors.push(format!("{at}: DATA_TYPES 表にない公開フィールド"));
                }
                open.insert(s.name);
            }
        }
        for d in data.iter().filter(|d| !open.contains(**d)) {
            errors.push(format!(
                "{c}::{d}: DATA_TYPES 表にあるが公開フィールドの構造体がありません"
            ));
        }
    }
    assert!(
        errors.is_empty(),
        "状態を持つ型はフィールドを非公開にし、規則をメソッドに置く。不変条件のない値なら DATA_TYPES 表に足す:\n{}",
        errors.join("\n")
    );
}

#[test]
fn keys_are_read_only_through_keymap() {
    let mut errors = Vec::new();
    let dirs = CRATES
        .iter()
        .filter(|c| c.1 == Infra)
        .map(|c| format!("crates/{}/src", c.0))
        .chain(["src".to_owned()]);
    for (file, src) in dirs.flat_map(|d| sources(&d)) {
        if file == KEYS_FILE {
            continue;
        }
        let found = src
            .references(KEY_PATHS)
            .into_iter()
            .chain(src.method_calls(KEY_METHODS))
            .chain(src.member_accesses("modifiers"));
        for (line, what) in found {
            errors.push(format!("{file}:{line}: {what}"));
        }
    }
    assert!(
        errors.is_empty(),
        "キーの割り当ては keymap の表に足し、keys::pressed / held / mouse_mods で引く:\n{}",
        errors.join("\n")
    );
}

/// mixbox(CC BY-NC)の名前が出てよいファイル(混色エンジンの CPU 側・GPU 側と、クレジット表示)
const MIXBOX_FILES: &[&str] = &[
    "crates/mix/Cargo.toml",
    "crates/mix/src/lib.rs",
    "assets/shaders/mix_mixbox.wgsl",
    "crates/app/src/ui/file_menu.rs",
];

#[test]
fn mixbox_stays_in_the_mix_engine() {
    let root = workspace_root();
    let mut files = Vec::new();
    for (c, _, _) in CRATES.iter().filter(|c| c.1 != Entry) {
        rust_files(&root.join(format!("crates/{c}/src")), &mut files);
        files.push(root.join(format!("crates/{c}/Cargo.toml")));
    }
    for entry in std::fs::read_dir(root.join("assets/shaders")).expect("assets/shaders") {
        files.push(entry.unwrap().path());
    }
    let found: BTreeSet<String> = files
        .into_iter()
        .filter(|f| {
            std::fs::read_to_string(f)
                .unwrap()
                .to_lowercase()
                .contains("mixbox")
        })
        .map(|f| {
            let rel = f.strip_prefix(&root).unwrap().to_string_lossy();
            rel.replace('\\', "/")
        })
        .collect();
    let allowed: BTreeSet<String> = MIXBOX_FILES.iter().map(|f| (*f).to_owned()).collect();
    assert_eq!(
        found, allowed,
        "左 = mixbox の名前があるファイル、右 = 許可"
    );
}

#[test]
fn compute_shader_table_matches_files() {
    let is_wgsl = |s: &String| s.ends_with(".wgsl") && !s.contains(char::is_whitespace);
    let mut table = BTreeSet::new();
    let mut used = BTreeSet::new();
    for (_, src) in sources("crates/gpu/src") {
        let (inside, outside) = src.string_literals("COMPUTE_SHADERS");
        table.extend(inside.into_iter().filter(is_wgsl));
        used.extend(outside.into_iter().filter(is_wgsl));
    }
    let except_non_compute = |names: BTreeSet<String>| -> BTreeSet<String> {
        names
            .into_iter()
            .filter(|n| !NON_COMPUTE_SHADERS.contains(&n.as_str()))
            .collect()
    };
    let files = std::fs::read_dir(workspace_root().join("assets/shaders"))
        .expect("assets/shaders")
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(is_wgsl)
        .collect();
    assert!(!table.is_empty(), "COMPUTE_SHADERS 表が見つかりません");
    assert_eq!(
        table,
        except_non_compute(files),
        "左 = COMPUTE_SHADERS 表、右 = assets/shaders/"
    );
    assert_eq!(
        table,
        except_non_compute(used),
        "左 = COMPUTE_SHADERS 表、右 = gpu crate で使う名前"
    );
}

#[test]
fn crates_inherit_workspace_lints() {
    let m = metadata();
    let members: BTreeSet<&str> = strs(&m["workspace_members"])
        .map(|v| v.as_str().unwrap())
        .collect();
    for p in strs(&m["packages"]).filter(|p| members.contains(p["id"].as_str().unwrap())) {
        let manifest = p["manifest_path"].as_str().unwrap();
        let text = std::fs::read_to_string(manifest).unwrap();
        let inherits = text
            .lines()
            .map(str::trim)
            .skip_while(|l| *l != "[lints]")
            .skip(1)
            .take_while(|l| !l.starts_with('['))
            .any(|l| l == "workspace = true");
        assert!(
            inherits,
            "{manifest}: [lints] workspace = true がありません"
        );
    }
}
