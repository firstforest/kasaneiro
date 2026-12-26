//! uniform buffer は bytemuck で生バイトのまま渡すので、ずれてもコンパイルも naga 検証も通ってしまう。
//! 整数表記なら u32、小数点か指数を含めば f32 と判定できる

use params::SimParams;
use std::path::Path;

fn rust_fields() -> Vec<(String, &'static str)> {
    let json = serde_json::to_string(&SimParams::default()).expect("SimParams の直列化");
    let body = json
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .expect("JSON オブジェクト");
    assert!(
        !body.contains(['{', '[']),
        "SimParams はスカラーだけのフラットな構造体の前提です"
    );
    body.split(',')
        .map(|kv| {
            let (key, value) = kv.split_once(':').expect("key:value");
            let key = key.trim_matches('"').to_owned();
            let ty = if value.contains(['.', 'e', 'E']) {
                "f32"
            } else {
                "u32"
            };
            (key, ty)
        })
        .collect()
}

fn wgsl_fields() -> Vec<(String, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/shaders/common.wgsl");
    let src = std::fs::read_to_string(&path).expect("common.wgsl");
    let start = src
        .find("struct SimParams {")
        .expect("struct SimParams が見つかりません");
    let body = &src[start + "struct SimParams {".len()..];
    let end = body.find('}').expect("struct SimParams の終わり");
    body[..end]
        .lines()
        .map(|line| line.split("//").next().unwrap_or("").trim())
        .filter(|line| !line.is_empty())
        .map(|line| {
            let line = line.trim_end_matches(',');
            let (name, ty) = line
                .split_once(':')
                .unwrap_or_else(|| panic!("解釈できない行: {line}"));
            (name.trim().to_owned(), ty.trim().to_owned())
        })
        .collect()
}

#[test]
fn sim_params_matches_wgsl() {
    let rust = rust_fields();
    let wgsl = wgsl_fields();
    for (i, (r, w)) in rust.iter().zip(&wgsl).enumerate() {
        assert_eq!(
            (r.0.as_str(), r.1),
            (w.0.as_str(), w.1.as_str()),
            "{i} 番目のフィールドが一致しません(Rust 側 / common.wgsl 側)"
        );
    }
    assert_eq!(
        rust.len(),
        wgsl.len(),
        "フィールド数が一致しません(Rust {} / WGSL {})",
        rust.len(),
        wgsl.len()
    );
    let size = std::mem::size_of::<SimParams>();
    assert!(
        rust.len() * 4 <= size && size - rust.len() * 4 < 16,
        "直列化されないフィールドが途中にあります(フィールド {} 個 / {size} バイト)",
        rust.len()
    );
}
