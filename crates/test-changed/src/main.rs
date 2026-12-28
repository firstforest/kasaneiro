mod workspace;

use serde_json::Value;
use std::path::Path;
use std::process::{Command, ExitCode};
use workspace::Workspace;

/// main は CI で全部通っているので、そこからの差分だけを見る
const TESTED: &str = "origin/main";

fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .map_err(|e| format!("{program} を起動できません: {e}"))?;
    if out.status.success() {
        String::from_utf8(out.stdout).map_err(|e| e.to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

fn metadata() -> Result<Value, String> {
    let json = output(
        env!("CARGO"),
        &["metadata", "--format-version", "1", "--no-deps"],
    )?;
    serde_json::from_str(&json).map_err(|e| e.to_string())
}

/// 名前を変えたファイルは、元の場所と新しい場所の両方を挙げる
fn changed_files() -> Result<Vec<String>, String> {
    let base = output("git", &["merge-base", TESTED, "HEAD"])?;
    let changed = output(
        "git",
        &["diff", "--name-only", "--no-renames", "-z", base.trim()],
    )?;
    let untracked = output("git", &["ls-files", "--others", "--exclude-standard", "-z"])?;
    Ok(changed
        .split('\0')
        .chain(untracked.split('\0'))
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
        .collect())
}

fn run() -> Result<bool, String> {
    let workspace = Workspace::from_cargo_metadata(&metadata()?)?;
    let (run, skip) = workspace.tests_to_run_and_skip(&changed_files()?);
    println!("回す: {}", run.join(" "));
    println!("{TESTED} から変わっていないので飛ばす: {}", skip.join(" "));
    if run.is_empty() || std::env::args().any(|a| a == "--list") {
        return Ok(true);
    }
    let status = Command::new(env!("CARGO"))
        .args(["test", "--workspace"])
        .args(run.iter().flat_map(|t| ["--test", t]))
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .status()
        .map_err(|e| format!("cargo を起動できません: {e}"))?;
    Ok(status.success())
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
