//! crate 構成の制約の検査。依存の向きの正典はこのファイルの `CRATES` 表
//! (docs/architecture.md §2 の図はここから起こす)。方針は docs/design.md §3.1。
//!
//! - `crate_dependencies_follow_layers`: workspace 内の直接依存が表どおりか、ドメイン層・形式層の直接の外部依存が
//!   許可リストの中か、推移的にも wgpu / egui をリンクしないか、名指しで絞った crate(mixbox など)に誰が依存しているか
//! - `domain_and_format_crates_stay_pure`: ドメイン層・形式層のソースがファイル・環境・時刻・プロセスに触れないか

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
    ("geom", Domain, &[]),
    ("params", Domain, &[]),
    ("paper", Domain, &[]),
    ("clock", Domain, &[]),
    ("keymap", Domain, &[]),
    ("canvas", Domain, &["geom"]),
    ("brush", Domain, &["params"]),
    ("layers", Domain, &["pigment"]),
    ("lineart", Domain, &["brush", "canvas", "geom", "params"]),
    ("tool", Domain, &["lineart", "params"]),
    ("history", Domain, &["lineart"]),
    ("replay", Domain, &["tool", "brush", "params", "pigment"]),
    (
        "cue",
        Domain,
        &["brush", "layers", "lineart", "pigment", "replay", "tool"],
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
        &["work", "journal", "replay", "params", "pigment"],
    ),
    (
        "gpu",
        Infra,
        &[
            "gpu-wire", "work", "journal", "store", "layers", "lineart", "tool", "replay", "paper",
            "brush", "canvas", "params", "pigment",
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
            "cue-link", "cue", "layers", "music", "synth", "store", "replay", "brush", "params",
            "pigment",
        ],
    ),
    ("app", Infra, ANY),
    ("kasaneiro", Entry, ANY),
    ("arch-check", Entry, &[]),
];

/// ドメイン層が直接依存してよい外部 crate。SimParams / Splat は uniform にそのまま送る Pod なので bytemuck を許す
const DOMAIN_EXTERNAL: &[&str] = &["serde", "bytemuck", "mixbox"];
const FORMAT_EXTERNAL: &[&str] = &["serde", "bytemuck", "serde_json", "flate2"];
/// ドメイン層・形式層が推移的にもリンクしてはいけない外部 crate
const NEVER_BELOW_INFRA: &[&str] = &["wgpu", "egui", "eframe", "winit"];

/// 直接依存してよい crate を名指しで絞る外部 crate
const ONLY_FROM: &[(&str, &[&str])] = &[
    // CC BY-NC。商用化時に差し替える範囲を pigment に閉じる
    ("mixbox", &["pigment"]),
    ("eframe", &["gpu", "app", "kasaneiro"]),
    ("cpal", &["kasaneoto"]),
];

/// ドメイン層・形式層のソースに現れてはいけない語(`//` 以降は見ない)
const FORBIDDEN_TOKENS: &[&str] = &[
    "std::fs",
    "std::env",
    "std::process",
    "std::net",
    "std::thread",
    "Instant::now",
    "SystemTime",
    "include_str!",
    "include_bytes!",
];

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

#[test]
fn crate_dependencies_follow_layers() {
    let m = metadata();
    let members: BTreeSet<&str> = strs(&m["workspace_members"])
        .map(|v| v.as_str().unwrap())
        .collect();
    let name: BTreeMap<&str, &str> = strs(&m["packages"])
        .map(|p| (p["id"].as_str().unwrap(), p["name"].as_str().unwrap()))
        .collect();
    // 通常の依存だけ(dev / build は見ない)
    let graph: BTreeMap<&str, Vec<&str>> = strs(&m["resolve"]["nodes"])
        .map(|n| {
            let deps = strs(&n["deps"])
                .filter(|d| strs(&d["dep_kinds"]).any(|k| k["kind"].is_null()))
                .map(|d| d["pkg"].as_str().unwrap())
                .collect();
            (n["id"].as_str().unwrap(), deps)
        })
        .collect();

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
        let mut reach = BTreeSet::new();
        let mut stack = vec![*id];
        while let Some(x) = stack.pop() {
            for y in &graph[x] {
                if reach.insert(*y) {
                    stack.push(*y);
                }
            }
        }
        for d in reach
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

#[test]
fn domain_and_format_crates_stay_pure() {
    let root = workspace_root();
    let mut errors = Vec::new();
    for (c, _, _) in CRATES.iter().filter(|c| matches!(c.1, Domain | Format)) {
        let mut files = Vec::new();
        rust_files(&root.join("crates").join(c).join("src"), &mut files);
        for file in files {
            let src = std::fs::read_to_string(&file).unwrap();
            for (i, line) in src.lines().enumerate() {
                let code = line.split("//").next().unwrap();
                for token in FORBIDDEN_TOKENS.iter().filter(|t| code.contains(**t)) {
                    errors.push(format!(
                        "crates/{c}/{}:{}: {token}",
                        file.strip_prefix(root.join("crates").join(c))
                            .unwrap()
                            .display(),
                        i + 1
                    ));
                }
            }
        }
    }
    assert!(
        errors.is_empty(),
        "ドメイン層・形式層はファイル・環境・時刻・プロセスに触れない(置き場は store などの Infra 層):\n{}",
        errors.join("\n")
    );
}
