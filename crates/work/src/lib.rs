//! 作品: 描きかけの全状態([`WorkFile`])と、その1ファイルの形式(encode / decode)。
//! 数十 MB の生 f32 を持つので独自バイナリにする: 先頭にメタ JSON、続けて生ブロブを固定順で並べる。
//! GPU ⇄ f32 配列の変換は GPU 側が受け持ち、ここはファイル形式だけを扱う。

use canvas::CanvasSpec;
use gpu_wire::BASE_SLICES;
use layers::{DriedLayer, LayerStack};
use params::SimParams;
use pigment::Palette;
use serde::{Deserialize, Serialize};

/// 形式バージョン 1。リリース前は互換を持たない方針なので、形式を変えたらここを上げて
/// 古いファイルは拒否する
const MAGIC: &[u8; 4] = b"KSN1";

pub const EXT: &str = "kasane";

/// `latent_blob` のある作品が線画の後ろに持つブロブのバイト数(vec4 × 78)
const LATENT_BLOB_BYTES: usize = 78 * 16;

/// 各ブロブは行連続(パディングなし)。線画と下地はレンダ格子、それ以外はシミュ格子の寸法で並ぶ。
#[derive(Clone, PartialEq)]
pub struct WorkTextures {
    /// [水, 浮遊, 沈着]。rgba32float、現在表示中の parity
    pub wet: [Vec<f32>; 3],
    /// 使用スロットのみ、slot 昇順。rgba32float
    pub dried: Vec<Vec<f32>>,
    /// [鉛筆, ペン, ハイライト]。r32float
    pub lines: [Vec<f32>; 3],
    /// BASE_SLICES 枚の rgba16float の生ビット。下地がなければ None
    pub base: Option<Vec<u16>>,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct WorkMeta {
    width: u32,
    height: u32,
    render_width: u32,
    render_height: u32,
    /// 生ブロブの個数を決める
    layer_count: u32,
    params: SimParams,
    palette: Palette,
    /// 先頭が最下層
    layers: Vec<DriedLayer>,
    /// index = slot。decode が layer_count との個数一致を検査する
    layer_palettes: Vec<Palette>,
    /// true のときだけ末尾に下地のブロブが続く
    has_base: bool,
    /// true なら線画と下地の間に mix の内部データのブロブがある。色は `layer_palettes` から作れるので読み飛ばす。
    /// この項目のない作品は必ず持つ
    #[serde(default = "with_latent_blob")]
    latent_blob: bool,
}

fn with_latent_blob() -> bool {
    true
}

impl WorkMeta {
    /// 検査前の値
    fn spec(&self) -> CanvasSpec {
        CanvasSpec {
            width: self.width,
            height: self.height,
            render_width: self.render_width,
            render_height: self.render_height,
        }
    }
}

pub struct WorkFile {
    pub canvas: CanvasSpec,
    pub params: SimParams,
    pub palette: Palette,
    pub layers: LayerStack,
    pub textures: WorkTextures,
}

/// MAGIC + メタ長 + メタ JSON + 生 f32 ブロブ(固定順)
pub fn encode(work: &WorkFile) -> Result<Vec<u8>, String> {
    let meta = WorkMeta {
        width: work.canvas.width,
        height: work.canvas.height,
        render_width: work.canvas.render_width,
        render_height: work.canvas.render_height,
        layer_count: work.textures.dried.len() as u32,
        params: work.params,
        palette: work.palette.clone(),
        layers: work.layers.layers().to_vec(),
        layer_palettes: work.layers.palettes().to_vec(),
        has_base: work.layers.has_base(),
        latent_blob: false,
    };
    let meta_json = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(meta_json.len() as u32).to_le_bytes());
    out.extend_from_slice(&meta_json);
    // 生ブロブ: 湿レイヤー3 → 乾燥レイヤー → 線画3(以上 f32)→ 下地(f16、あるときだけ)。
    // gpu/persist.rs の export と同順
    for v in &work.textures.wet {
        out.extend_from_slice(bytemuck::cast_slice(v));
    }
    for v in &work.textures.dried {
        out.extend_from_slice(bytemuck::cast_slice(v));
    }
    for v in &work.textures.lines {
        out.extend_from_slice(bytemuck::cast_slice(v));
    }
    if let Some(base) = &work.textures.base {
        out.extend_from_slice(bytemuck::cast_slice(base));
    }
    Ok(out)
}

/// ブロブの並びはメタのキャンバス寸法 / layer_count から決まる
pub fn decode(bytes: &[u8]) -> Result<WorkFile, String> {
    let mut cur = 0usize;
    if bytes.len() < 8 || &bytes[0..4] != MAGIC {
        return Err("識別子が一致しません(作品ファイルではありません)".to_owned());
    }
    cur += 4;
    let meta_len = u32::from_le_bytes(bytes[cur..cur + 4].try_into().unwrap()) as usize;
    cur += 4;
    let meta_end = cur + meta_len;
    if meta_end > bytes.len() {
        return Err("メタ情報が途中で切れています".to_owned());
    }
    let meta: WorkMeta =
        serde_json::from_slice(&bytes[cur..meta_end]).map_err(|e| e.to_string())?;
    cur = meta_end;

    // 壊れたメタで巨大確保に走らないよう、GPU 資源を作れない仕様は拒否する(選択肢とは照合しない)
    let canvas = meta.spec();
    canvas.validate()?;
    if meta.layers.len() != meta.layer_count as usize {
        return Err(format!(
            "レイヤー構成の個数が層数と一致しません({} != {})",
            meta.layers.len(),
            meta.layer_count
        ));
    }
    let layers = LayerStack::from_parts(meta.layers, meta.layer_palettes, meta.has_base)?;

    let texels = canvas.texels();
    let rgba = texels * 4;

    let wet = [
        take_f32(bytes, &mut cur, rgba)?,
        take_f32(bytes, &mut cur, rgba)?,
        take_f32(bytes, &mut cur, rgba)?,
    ];
    let mut dried = Vec::with_capacity(meta.layer_count as usize);
    for _ in 0..meta.layer_count {
        dried.push(take_f32(bytes, &mut cur, rgba)?);
    }
    // 線画はレンダ格子
    let line_len = canvas.render_texels();
    let lines = [
        take_f32(bytes, &mut cur, line_len)?,
        take_f32(bytes, &mut cur, line_len)?,
        take_f32(bytes, &mut cur, line_len)?,
    ];
    if meta.latent_blob {
        cur += LATENT_BLOB_BYTES;
        if cur > bytes.len() {
            return Err("テクスチャデータが途中で切れています".to_owned());
        }
    }
    // 下地もレンダ格子
    let base = if layers.has_base() {
        Some(take_u16(bytes, &mut cur, BASE_SLICES * line_len * 4)?)
    } else {
        None
    };
    if cur != bytes.len() {
        return Err(format!(
            "テクスチャデータの後ろに余分なデータがあります({} バイト)",
            bytes.len() - cur
        ));
    }

    Ok(WorkFile {
        canvas,
        params: meta.params,
        palette: meta.palette,
        layers,
        textures: WorkTextures {
            wet,
            dried,
            lines,
            base,
        },
    })
}

/// バイト列から `count` 個の u16(下地の f16 の生ビット)を読み進める
fn take_u16(bytes: &[u8], cur: &mut usize, count: usize) -> Result<Vec<u16>, String> {
    let end = *cur + count * 2;
    if end > bytes.len() {
        return Err("下地のデータが途中で切れています".to_owned());
    }
    let v: Vec<u16> = bytes[*cur..end]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    *cur = end;
    Ok(v)
}

/// バイト列から `count` 個の f32 を読み進める。ブロブ開始オフセットは 4 の倍数とは限らない
/// (メタ JSON 長が可変)ため、cast_slice(要整列)でなく from_le_bytes で1個ずつ組む
fn take_f32(bytes: &[u8], cur: &mut usize, count: usize) -> Result<Vec<f32>, String> {
    let end = *cur + count * 4;
    if end > bytes.len() {
        return Err("テクスチャデータが途中で切れています".to_owned());
    }
    let v: Vec<f32> = bytes[*cur..end]
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    *cur = end;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use layers::MAX_LAYERS;

    /// 値はインデックス由来の決定論値にして、ブロブの並びの取り違えも検出する
    #[test]
    fn roundtrip() {
        let specs = [
            CanvasSpec::square(512),
            CanvasSpec::same_grid(256, 384),
            CanvasSpec {
                width: 256,
                height: 384,
                render_width: 384,
                render_height: 576,
            },
        ];
        for canvas in specs {
            let texels = canvas.texels();
            let ramp = |base: f32, n: usize| -> Vec<f32> {
                (0..n).map(|i| base + i as f32 * 1e-4).collect()
            };
            let textures = WorkTextures {
                wet: [
                    ramp(1.0, texels * 4),
                    ramp(2.0, texels * 4),
                    ramp(3.0, texels * 4),
                ],
                dried: vec![ramp(4.0, texels * 4), ramp(5.0, texels * 4)],
                lines: [
                    ramp(6.0, canvas.render_texels()),
                    ramp(7.0, canvas.render_texels()),
                    ramp(8.0, canvas.render_texels()),
                ],
                base: Some(
                    (0..BASE_SLICES * canvas.render_texels() * 4)
                        .map(|i| i as u16)
                        .collect(),
                ),
            };
            // 1枚目だけ色を変えて取り違えも検出する
            let mut recorded = Palette::default_palette();
            recorded.pigments[0].rgb = [1, 2, 3];
            let work = WorkFile {
                canvas,
                params: SimParams {
                    brush_radius: 12.5,
                    ..Default::default()
                },
                palette: Palette::default_palette(),
                layers: LayerStack::from_parts(
                    vec![
                        DriedLayer::new(1),
                        DriedLayer {
                            slot: 0,
                            visible: false,
                            density: 0.4,
                        },
                    ],
                    vec![recorded, Palette::default_palette()],
                    true,
                )
                .unwrap(),
                textures: textures.clone(),
            };

            let bytes = encode(&work).unwrap();
            let back = decode(&bytes).unwrap();
            assert_eq!(back.canvas, canvas);
            assert_eq!(back.params, work.params);
            assert_eq!(back.palette, work.palette);
            assert_eq!(back.layers, work.layers);
            // テクスチャは巨大なので assert_eq!(Debug ダンプ)を避け、等価判定だけ行う
            assert!(back.textures == textures, "テクスチャの往復が一致しません");
        }
    }

    /// `latent_blob` の項目がなく、線画と下地の間にブロブを持つ作品を読める
    #[test]
    fn skips_the_latent_blob() {
        let canvas = CanvasSpec::square(512);
        let texels = canvas.texels();
        let base: Vec<u16> = (0..BASE_SLICES * texels * 4).map(|i| i as u16).collect();
        let work = WorkFile {
            canvas,
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: LayerStack::from_parts(Vec::new(), Vec::new(), true).unwrap(),
            textures: WorkTextures {
                wet: [1.0, 2.0, 3.0].map(|v| vec![v; texels * 4]),
                dried: Vec::new(),
                lines: [4.0, 5.0, 6.0].map(|v| vec![v; texels]),
                base: Some(base),
            },
        };
        let new = encode(&work).unwrap();
        let meta_end = 8 + u32::from_le_bytes(new[4..8].try_into().unwrap()) as usize;
        let mut meta: serde_json::Value = serde_json::from_slice(&new[8..meta_end]).unwrap();
        meta.as_object_mut().unwrap().remove("latent_blob");
        let meta = serde_json::to_vec(&meta).unwrap();
        let base_at = new.len() - BASE_SLICES * texels * 4 * 2;

        let mut old = MAGIC.to_vec();
        old.extend((meta.len() as u32).to_le_bytes());
        old.extend(&meta);
        old.extend(&new[meta_end..base_at]);
        old.extend([0xAB; LATENT_BLOB_BYTES]);
        old.extend(&new[base_at..]);

        let back = decode(&old).unwrap();
        assert!(
            back.textures == work.textures,
            "テクスチャの並びがずれています"
        );
        expect_err(&old[..base_at], "途中で切れています");
    }

    #[test]
    fn rejects_layer_palette_count_mismatch() {
        let meta = serde_json::to_vec(&WorkMeta {
            width: 512,
            height: 512,
            render_width: 512,
            render_height: 512,
            layer_count: 2,
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: vec![
                DriedLayer {
                    slot: 0,
                    visible: true,
                    density: 1.0,
                },
                DriedLayer {
                    slot: 1,
                    visible: true,
                    density: 1.0,
                },
            ],
            layer_palettes: vec![Palette::default_palette()], // 2層なのに1個
            has_base: false,
            latent_blob: false,
        })
        .unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&(meta.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&meta);
        match decode(&bytes) {
            Err(e) => assert!(
                e.contains("パレットの個数"),
                "個数検査で拒否されるはず: {e}"
            ),
            Ok(_) => panic!("個数不一致が受理されました"),
        }
    }

    fn meta_only(meta: &WorkMeta) -> Vec<u8> {
        let json = serde_json::to_vec(meta).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&(json.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&json);
        bytes
    }

    fn expect_err(bytes: &[u8], needle: &str) {
        match decode(bytes) {
            Err(e) => assert!(
                e.contains(needle),
                "「{needle}」の検査で拒否されるはず: {e}"
            ),
            Ok(_) => panic!("「{needle}」の不正が受理されました"),
        }
    }

    #[test]
    fn rejects_bad_layer_layout() {
        let layered = |layer_count: u32, slots: &[u32]| WorkMeta {
            width: 512,
            height: 512,
            render_width: 512,
            render_height: 512,
            layer_count,
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: slots
                .iter()
                .map(|&slot| DriedLayer {
                    slot,
                    visible: true,
                    density: 1.0,
                })
                .collect(),
            layer_palettes: vec![Palette::default_palette(); layer_count as usize],
            has_base: false,
            latent_blob: false,
        };
        let too_many: Vec<u32> = (0..MAX_LAYERS as u32 + 1).collect();
        expect_err(
            &meta_only(&layered(MAX_LAYERS as u32 + 1, &too_many)),
            "多すぎます",
        );
        expect_err(&meta_only(&layered(2, &[0])), "レイヤー構成の個数");
        expect_err(&meta_only(&layered(2, &[0, 2])), "スロット番号");
    }

    #[test]
    fn rejects_trailing_bytes() {
        let texels = 512 * 512;
        let work = WorkFile {
            canvas: CanvasSpec::square(512),
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: LayerStack::default(),
            textures: WorkTextures {
                wet: [
                    vec![0.0; texels * 4],
                    vec![0.0; texels * 4],
                    vec![0.0; texels * 4],
                ],
                dried: Vec::new(),
                lines: [vec![0.0; texels], vec![0.0; texels], vec![0.0; texels]],
                base: None,
            },
        };
        let mut bytes = encode(&work).unwrap();
        assert!(decode(&bytes).is_ok());
        bytes.push(0);
        expect_err(&bytes, "余分なデータ");
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode(b"not a work file").is_err());
        assert!(decode(&[]).is_err());
    }

    #[test]
    fn rejects_invalid_canvas_spec() {
        let with = |width: u32, height: u32, render_width: u32, render_height: u32| WorkMeta {
            width,
            height,
            render_width,
            render_height,
            layer_count: 0,
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: Vec::new(),
            layer_palettes: Vec::new(),
            has_base: false,
            latent_blob: false,
        };
        expect_err(&meta_only(&with(123_456, 512, 123_456, 512)), "上限");
        expect_err(&meta_only(&with(520, 512, 520, 512)), "倍数");
        expect_err(&meta_only(&with(256, 384, 384, 512)), "縦横比");
        expect_err(&meta_only(&with(0, 0, 0, 0)), "0 です");
    }
}
