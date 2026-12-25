use std::path::PathBuf;

pub(crate) const USAGE: &str = "\
かさねおと: かさねいろから届く合図で音を鳴らす

  kasaneoto                         かさねいろを待って鳴らす
  kasaneoto --play <記録>           ストローク記録を繰り返し流して鳴らす
  kasaneoto --render <記録> <wav>   ストローク記録の音を WAV に書き出す

  --settings <名前>   assets/music/<名前>.json を使う(既定 default)。保存すると鳴らしたまま反映する
  --canvas <幅>x<高さ>  記録したキャンバスの寸法(既定 512x512)
  --layers <枚数>     --play / --render を、乾いた層が 0〜8 枚ある所から始める(既定 0)
  --port <番号>       待ち受けるポート(既定 47810)
  --buffer <サンプル数>  音声の出力の刻み。小さいほど遅れが減り、途切れやすくなる

<記録> は assets/strokes/ の名前か、JSON ファイルのパス";

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Source {
    Listen,
    Play { strokes: String },
    Render { strokes: String, wav: PathBuf },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Args {
    pub source: Source,
    pub settings: String,
    pub canvas: [u32; 2],
    pub layers: usize,
    pub port: u16,
    pub buffer: Option<u32>,
}

/// `--help` なら None
pub(crate) fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Args>, String> {
    let mut out = Args {
        source: Source::Listen,
        settings: "default".to_owned(),
        canvas: [512, 512],
        layers: 0,
        port: cue_link::DEFAULT_PORT,
        buffer: None,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} の値がありません"));
        match arg.as_str() {
            "--help" | "-h" => return Ok(None),
            "--play" => out.source = Source::Play { strokes: value()? },
            "--render" => {
                out.source = Source::Render {
                    strokes: value()?,
                    wav: value()?.into(),
                }
            }
            "--settings" => out.settings = value()?,
            "--canvas" => {
                let v = value()?;
                out.canvas = v
                    .split_once('x')
                    .and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?]))
                    .filter(|c| c.iter().all(|n| *n > 0))
                    .ok_or(format!("--canvas は 512x512 の形で書いてください({v})"))?;
            }
            "--layers" => {
                out.layers = number(&arg, &value()?)?;
                if out.layers > layers::MAX_LAYERS {
                    return Err(format!("--layers は {} までです", layers::MAX_LAYERS));
                }
            }
            "--port" => out.port = number(&arg, &value()?)?,
            "--buffer" => out.buffer = Some(number(&arg, &value()?)?),
            _ => return Err(format!("知らない指定です: {arg}\n\n{USAGE}")),
        }
    }
    Ok(Some(out))
}

fn number<T: std::str::FromStr>(name: &str, v: &str) -> Result<T, String> {
    v.parse()
        .map_err(|_| format!("{name} は数で書いてください({v})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(line: &str) -> Result<Option<Args>, String> {
        parse(line.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn reads_options() {
        let a = run("--render a b.wav --canvas 768x1088 --port 5000")
            .unwrap()
            .unwrap();
        assert_eq!(
            a.source,
            Source::Render {
                strokes: "a".into(),
                wav: "b.wav".into()
            }
        );
        assert_eq!((a.canvas, a.port), ([768, 1088], 5000));
        assert_eq!(run("").unwrap().unwrap().source, Source::Listen);
        assert_eq!(run("--help"), Ok(None));
    }

    #[test]
    fn refuses_mistakes() {
        for line in [
            "--canvas 512",
            "--canvas 0x5",
            "--port x",
            "--play",
            "foo",
            "--layers 9",
        ] {
            assert!(run(line).is_err(), "{line}");
        }
    }
}
