//! assets/shaders/ の WGSL がコンパイル可能かの検査(実行時ロードのため cargo build では捕まらない)。
//! 連結ルールは crates/gpu の rebuild_pipelines() と同じ。

use gpu::prelude;
use std::path::Path;

#[test]
fn all_shaders_compile() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/shaders");
    let read = |name: &str| {
        std::fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    let shared = prelude::shared_shaders("display.wgsl");

    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .expect("assets/shaders")
        .filter_map(|e| {
            let path = e.ok()?.path();
            let name = path.file_name()?.to_str()?.to_owned();
            (path.extension().is_some_and(|x| x == "wgsl") && !shared.contains(&name.as_str()))
                .then_some(name)
        })
        .collect();
    names.sort();
    assert!(
        names.iter().any(|n| n == "display.wgsl"),
        "シェーダーが見つかりません"
    );

    for name in &names {
        let mut full = prelude::shader_prelude();
        for file in prelude::shared_shaders(name).iter().chain([&name.as_str()]) {
            full += &read(file);
            full.push('\n');
        }
        let module = naga::front::wgsl::parse_str(&full)
            .unwrap_or_else(|e| panic!("{name}: パースエラー:\n{}", e.emit_to_string(&full)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{name}: 検証エラー: {e:?}"));
    }
}
