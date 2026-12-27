mod args;

use args::Args;
use draw::{FINISHED_PICTURE, Performer, Picture, open_gpu, perform, read_script};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let drawn = match args::parse(std::env::args().skip(1)) {
        Ok(Some(args)) => draw(&args),
        Ok(None) => {
            println!("{}", args::USAGE);
            Ok(())
        }
        Err(e) => Err(e),
    };
    match drawn {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn draw(args: &Args) -> Result<(), String> {
    let script = read_script(&args.script)?;
    let name = script_name(&args.script)?;
    if !args.draft && !args.overwrite && store::works::file_named(&name).is_file() {
        return Err(format!(
            "作品「{name}」がもうあります。書き換えるなら --overwrite を付けてください"
        ));
    }
    let (canvas, steps, pictures) = if args.draft {
        let pictures = pictures_dir(&format!("{name}-下描き"));
        (script.draft_canvas()?, script.draft_steps(), pictures)
    } else {
        let steps = script.steps().to_vec();
        (script.canvas()?, steps, pictures_dir(&name))
    };

    let started = Instant::now();
    let mut performer = Performer::new(open_gpu()?, canvas)?;
    let total = steps.len();
    perform(
        &mut performer,
        &steps,
        |picture_name, picture| save_picture(&pictures, picture_name, &picture),
        |done| println!("{done}/{total}  {:.0}秒", started.elapsed().as_secs_f32()),
    )?;
    save_picture(&pictures, FINISHED_PICTURE, &performer.picture()?)?;
    if !args.draft {
        save_work(&name, &performer)?;
    }
    Ok(())
}

fn script_name(path: &Path) -> Result<String, String> {
    let stem = path
        .file_stem()
        .ok_or_else(|| format!("{} は台本のファイルではありません", path.display()))?;
    store::assets::sanitize_name(&stem.to_string_lossy())
}

fn pictures_dir(name: &str) -> PathBuf {
    store::assets::base_dir().join("snapshots/draw").join(name)
}

fn save_picture(dir: &Path, name: &str, picture: &Picture) -> Result<(), String> {
    let name = store::assets::sanitize_name(name)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
    let path = dir.join(format!("{name}.png"));
    store::export::save_png(
        &path,
        picture.spec.render_width,
        picture.spec.render_height,
        &picture.rgba,
        canvas::print_pixels_per_meter(&picture.spec),
    )?;
    println!("画像: {}", path.display());
    Ok(())
}

fn save_work(name: &str, performer: &Performer) -> Result<(), String> {
    let path = store::works::file_named(name);
    let dir = store::works::works_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
    store::works::save(&path, &performer.work()?)?;
    println!("作品: {}", path.display());
    if let Some(journal) = performer.studio().journal_bytes() {
        let path = store::journals::save(&path, &journal)?;
        println!("制作過程の記録: {}", path.display());
    }
    Ok(())
}
