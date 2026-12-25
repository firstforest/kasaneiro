//! 使い方のログ(`usage/*.jsonl`)を数えて `target/usage-report.md` に書く。
//! `mise run ui:usage -- [--since YYYYMMDD] [--until YYYYMMDD] [--dir <ログの場所>]`

use std::path::PathBuf;
use store::assets::base_dir;

struct Args {
    dir: PathBuf,
    since: Option<String>,
    until: Option<String>,
}

fn args() -> Result<Args, String> {
    let mut out = Args {
        dir: base_dir().join("usage"),
        since: None,
        until: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(name) = args.next() {
        let value = args.next().ok_or(format!("{name} の値がありません"))?;
        match name.as_str() {
            "--dir" => out.dir = value.into(),
            "--since" => out.since = Some(day(&value)?),
            "--until" => out.until = Some(day(&value)?),
            _ => return Err(format!("知らない引数です: {name}")),
        }
    }
    Ok(out)
}

fn day(value: &str) -> Result<String, String> {
    let day = value.replace('-', "");
    if day.len() == 8 && day.bytes().all(|b| b.is_ascii_digit()) {
        Ok(day)
    } else {
        Err(format!("日付は YYYYMMDD で書いてください: {value}"))
    }
}

fn run() -> Result<(), String> {
    let args = args()?;
    let loaded = store::usage::load(&args.dir, args.since.as_deref(), args.until.as_deref())?;
    if loaded.sessions.is_empty() {
        return Err(format!("ログがありません: {}", args.dir.display()));
    }
    let mut text = usage::report(&loaded.sessions);
    if loaded.unread > 0 {
        text.push_str(&format!("\n読めなかった行: {}\n", loaded.unread));
    }
    let path = base_dir().join("target").join("usage-report.md");
    std::fs::create_dir_all(base_dir().join("target"))
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|e| format!("{} に書けません: {e}", path.display()))?;
    println!("{}", path.display());
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
