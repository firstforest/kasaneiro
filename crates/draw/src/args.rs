use std::path::PathBuf;

pub(crate) const USAGE: &str = "\
台本(JSON)のとおりに、かさねいろのエンジンで絵を描く

  draw <台本.json>              描いて、画像を snapshots/draw/<台本の名前>/ に、
                                作品を works/<台本の名前>.kasane に書く
  draw <台本.json> --draft      半分の大きさで下描きする(画像だけを snapshots/draw/<台本の名前>-下描き/ に書く)

  --overwrite   同じ名前の作品があっても書き換える

台本の書き方は docs/script.md";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Args {
    pub script: PathBuf,
    pub draft: bool,
    pub overwrite: bool,
}

pub(crate) fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Args>, String> {
    let mut script = None;
    let (mut draft, mut overwrite) = (false, false);
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => return Ok(None),
            "--draft" => draft = true,
            "--overwrite" => overwrite = true,
            path if !path.starts_with('-') && script.is_none() => script = Some(path.into()),
            _ => return Err(format!("知らない指定です: {arg}\n\n{USAGE}")),
        }
    }
    let script = script.ok_or_else(|| format!("台本を指定してください\n\n{USAGE}"))?;
    Ok(Some(Args {
        script,
        draft,
        overwrite,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(line: &str) -> Result<Option<Args>, String> {
        parse(line.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn reads_options() {
        let args = run("a.json --draft").unwrap().unwrap();
        assert_eq!(args.script, PathBuf::from("a.json"));
        assert!(args.draft && !args.overwrite);
        assert!(run("--overwrite a.json").unwrap().unwrap().overwrite);
        assert_eq!(run("--help"), Ok(None));
    }

    #[test]
    fn refuses_mistakes() {
        for line in ["", "--draft", "a.json b.json", "a.json --fast"] {
            assert!(run(line).is_err(), "{line}");
        }
    }
}
