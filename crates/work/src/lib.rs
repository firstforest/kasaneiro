use canvas::CanvasSpec;
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use gpu_wire::BASE_SLICES;
use layers::{DriedLayer, LayerStack};
use params::SimParams;
use pigment::Palette;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

/// リリース前は互換を持たない方針なので、形式を変えたらここを上げて古いファイルは拒否する
const MAGIC: &[u8; 4] = b"KSN2";

pub const EXT: &str = "kasane";

pub const MAGIC_LEN: usize = MAGIC.len();

/// 各ブロブは行連続(パディングなし)。線画と下地はレンダ格子、それ以外はシミュ格子の寸法で並ぶ
#[derive(Clone, PartialEq)]
pub struct WorkTextures {
    /// [水, 浮遊, 沈着]。rgba32float、現在表示中の parity
    pub wet: [Vec<f32>; 3],
    /// 使用スロットのみ、slot 昇順。rgba32float
    pub dried: Vec<Vec<f32>>,
    /// [鉛筆, ペン, ハイライト]。r32float
    pub lines: [Vec<f32>; 3],
    /// BASE_SLICES 枚の rgba16float の生ビット
    pub base: Option<Vec<u16>>,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct WorkMeta {
    width: u32,
    height: u32,
    render_width: u32,
    render_height: u32,
    layer_count: u32,
    params: SimParams,
    palette: Palette,
    /// 先頭が最下層
    layers: Vec<DriedLayer>,
    /// index = slot
    layer_palettes: Vec<Palette>,
    has_base: bool,
    /// 記録を入れない作品と、記録を入れる前の作品には無い
    #[serde(default)]
    journal_len: Option<u32>,
}

impl WorkMeta {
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
    /// 白紙からこの絵になるまでの制作過程の記録(`journal` の形式)
    pub journal: Option<Vec<u8>>,
}

/// 作品ファイルのうち、ブロブより前に書く分
pub struct WorkHead {
    pub canvas: CanvasSpec,
    pub params: SimParams,
    pub palette: Palette,
    pub layers: LayerStack,
}

impl WorkHead {
    /// MAGIC + メタ長 + メタ JSON。`packed_journal_len` は deflate で圧縮した記録の長さ
    pub fn encode(&self, packed_journal_len: Option<u32>) -> Result<Vec<u8>, String> {
        let meta = WorkMeta {
            width: self.canvas.width,
            height: self.canvas.height,
            render_width: self.canvas.render_width,
            render_height: self.canvas.render_height,
            layer_count: self.layers.len() as u32,
            params: self.params,
            palette: self.palette.clone(),
            layers: self.layers.layers().to_vec(),
            layer_palettes: self.layers.palettes().to_vec(),
            has_base: self.layers.has_base(),
            journal_len: packed_journal_len,
        };
        let meta_json = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity(MAGIC.len() + 4 + meta_json.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(meta_json.len() as u32).to_le_bytes());
        out.extend_from_slice(&meta_json);
        Ok(out)
    }
}

/// ブロブを全部合わせた長さ
pub fn blob_bytes(canvas: &CanvasSpec, layers: &LayerStack) -> usize {
    let base_slices = if layers.has_base() { BASE_SLICES } else { 0 };
    canvas.texels() * 16 * (3 + layers.len()) + canvas.render_texels() * (4 * 3 + 8 * base_slices)
}

/// `WorkHead` + 生ブロブ(固定順)+ 圧縮した制作過程の記録(あるときだけ)
pub fn encode(work: &WorkFile) -> Result<Vec<u8>, String> {
    let journal = work.journal.as_deref().map(deflate).transpose()?;
    let head = WorkHead {
        canvas: work.canvas,
        params: work.params,
        palette: work.palette.clone(),
        layers: work.layers.clone(),
    };
    let head = head.encode(journal.as_ref().map(|j| j.len() as u32))?;
    // 大きいキャンバスでは数百 MB になり、伸ばしながら書くと確保し直す分のメモリが余計に要る
    // (Web 版は 4GB までしか使えない)
    let blob_len = blob_bytes(&work.canvas, &work.layers) + journal.as_ref().map_or(0, Vec::len);
    let mut out = Vec::with_capacity(head.len() + blob_len);
    out.extend_from_slice(&head);
    // 湿レイヤー3 → 乾燥レイヤー → 線画3(以上 f32)→ 下地(f16、あるときだけ)。crates/gpu/src/persist.rs の export と同順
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
    if let Some(journal) = &journal {
        out.extend_from_slice(journal);
    }
    Ok(out)
}

fn deflate(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
    encoder
        .write_all(raw)
        .and_then(|()| encoder.finish())
        .map_err(|e| format!("制作過程の記録を圧縮できません: {e}"))
}

fn inflate(packed: &[u8]) -> Result<Vec<u8>, String> {
    let mut raw = Vec::new();
    DeflateDecoder::new(packed)
        .read_to_end(&mut raw)
        .map_err(|e| format!("制作過程の記録を展開できません: {e}"))?;
    Ok(raw)
}

pub fn check_magic(head: &[u8]) -> Result<(), String> {
    if head.starts_with(MAGIC) {
        Ok(())
    } else {
        Err("識別子が一致しません(現行形式の作品ファイルではありません)".to_owned())
    }
}

pub fn decode(bytes: &[u8]) -> Result<WorkFile, String> {
    check_magic(bytes)?;
    // 長さは壊れていることがあり、wasm の usize(32bit)では足すと桁あふれするので、位置を計算せずに切り出す
    let (meta_json, blobs) = bytes[MAGIC_LEN..]
        .split_first_chunk::<4>()
        .and_then(|(len, rest)| rest.split_at_checked(u32::from_le_bytes(*len) as usize))
        .ok_or("メタ情報が途中で切れています")?;
    let meta: WorkMeta = serde_json::from_slice(meta_json).map_err(|e| e.to_string())?;
    let mut cur = bytes.len() - blobs.len();

    // 壊れたメタで巨大確保に走らないよう、GPU 資源を作れない仕様は拒否する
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
    let line_len = canvas.render_texels();
    let lines = [
        take_f32(bytes, &mut cur, line_len)?,
        take_f32(bytes, &mut cur, line_len)?,
        take_f32(bytes, &mut cur, line_len)?,
    ];
    let base = if layers.has_base() {
        Some(take_u16(bytes, &mut cur, BASE_SLICES * line_len * 4)?)
    } else {
        None
    };
    let journal = match meta.journal_len {
        Some(len) => {
            let packed = bytes[cur..]
                .get(..len as usize)
                .ok_or("制作過程の記録が途中で切れています")?;
            cur += packed.len();
            Some(inflate(packed)?)
        }
        None => None,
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
        journal,
    })
}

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

/// メタ JSON 長が可変でブロブの先頭が 4 の倍数とは限らないため、cast_slice(要整列)は使えない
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

    /// ブロブの並びの取り違えも検出できるよう、値はインデックス由来にする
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
                    pencil_blue: 0.9,
                    pencil_opacity: 0.25,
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
                journal: Some(vec![7; 1000]),
            };

            let bytes = encode(&work).unwrap();
            let journal_len = deflate(&vec![7; 1000]).unwrap().len();
            let head = WorkHead {
                canvas,
                params: work.params,
                palette: work.palette.clone(),
                layers: work.layers.clone(),
            };
            let head = head.encode(Some(journal_len as u32)).unwrap();
            assert!(bytes.starts_with(&head));
            assert_eq!(
                bytes.len(),
                head.len() + blob_bytes(&canvas, &work.layers) + journal_len
            );
            let back = decode(&bytes).unwrap();
            assert_eq!(back.canvas, canvas);
            assert_eq!(back.params, work.params);
            assert_eq!(back.palette, work.palette);
            assert_eq!(back.layers, work.layers);
            assert_eq!(back.journal, work.journal);
            // テクスチャは巨大なので、Debug ダンプを出す assert_eq! を避ける
            assert!(back.textures == textures, "テクスチャの往復が一致しません");
        }
    }

    #[test]
    fn works_saved_before_journals_stay_readable() {
        let texels = 64 * 64;
        let meta = WorkMeta {
            width: 64,
            height: 64,
            render_width: 64,
            render_height: 64,
            layer_count: 0,
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: Vec::new(),
            layer_palettes: Vec::new(),
            has_base: false,
            journal_len: None,
        };
        let mut json = serde_json::to_value(&meta).unwrap();
        json.as_object_mut().unwrap().remove("journal_len").unwrap();
        let json = serde_json::to_vec(&json).unwrap();
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&(json.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&json);
        bytes.resize(bytes.len() + texels * (3 * 16 + 3 * 4), 0);
        assert_eq!(decode(&bytes).unwrap().journal, None);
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
            journal_len: None,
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
    fn rejects_broken_header() {
        expect_err(b"", "識別子");
        expect_err(b"\0\0\0\x18ftypmp42", "識別子");
        expect_err(MAGIC, "メタ情報が途中");
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(b"{}");
        expect_err(&bytes, "メタ情報が途中");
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
            journal_len: None,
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
            journal: None,
        };
        let mut bytes = encode(&work).unwrap();
        assert!(decode(&bytes).is_ok());
        bytes.push(0);
        expect_err(&bytes, "余分なデータ");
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
            journal_len: None,
        };
        expect_err(&meta_only(&with(123_456, 512, 123_456, 512)), "上限");
        expect_err(&meta_only(&with(520, 512, 520, 512)), "倍数");
        expect_err(&meta_only(&with(256, 384, 384, 512)), "縦横比");
        expect_err(&meta_only(&with(0, 0, 0, 0)), "0 です");
    }
}
