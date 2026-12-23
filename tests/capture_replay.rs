//! 解析用キャプチャ(`target/capture/<日時>/`)を headless で再生し、`replay.png` をそのディレクトリへ書く
//! (`mise run replay:capture`)。乾燥操作・スライダーの変更は記録に入らないので、終了時の `canvas.png` との差は
//! log.txt を見て判断する。headless は表示先を sRGB にしているので、非 sRGB の画面で撮った canvas.png より
//! 明るく写る。形と濃淡の並びで比べる

mod common;

use common::*;
use kasaneiro::capture::Session;
use params::SimParams;
use replay::StoredRecording;
use std::path::PathBuf;

#[test]
#[ignore]
fn replay_capture() {
    let dir = std::env::var("KASANEIRO_CAPTURE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| latest_capture());
    let read = |name: &str| {
        std::fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{name} を読めません: {e}"))
    };
    let stored: StoredRecording = serde_json::from_slice(&read("strokes.json")).unwrap();
    let params: SimParams = serde_json::from_slice(&read("params_start.json")).unwrap();
    let session: Session = serde_json::from_slice(&read("session.json")).unwrap();

    let rs = render_state();
    let mut c = kasaneiro::headless::HeadlessCanvas::new(
        rs.device,
        rs.queue,
        store::assets::shader_dir(),
        session.canvas,
    )
    .expect("シェーダーのビルドに失敗");
    c.set_palette(stored.palette.clone());
    c.params = params;
    let strokes = stored.recording.strokes.len();
    let played = c.play(stored.recording);
    c.idle(session.frames.saturating_sub(played));
    let path = dir.join("replay.png");
    save_png(&c.snapshot().unwrap(), &path, None);
    eprintln!(
        "ストローク {strokes} 本・{} 刻みを再生 → {}",
        session.frames.max(played),
        path.display()
    );
}

/// target/capture/ の中でいちばん新しいキャプチャ(ディレクトリ名が日時なので名前順の最後)
fn latest_capture() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .unwrap()
        .join("capture");
    std::fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("{} を読めません: {e}", root.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("session.json").is_file())
        .max()
        .unwrap_or_else(|| panic!("{} に書き出し済みのキャプチャがありません", root.display()))
}
