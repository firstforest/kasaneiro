//! 作品保存: 描きかけの全状態を1ファイル(`works/*.kasane`、git 管理外)へ保存/読込する。
//! 数十 MB の生 f32 を持つので独自バイナリにする: 先頭にメタ JSON、続けて生ブロブを固定順で並べる。
//! GPU ⇄ f32 配列の変換は [`crate::gpu::WorkTextures`] が受け持ち、ここはファイル形式だけを扱う。

use crate::gpu::{BASE_SLICES, MAX_LAYERS, WorkTextures};
use paint_core::sim::{CanvasSpec, SimParams};
use pigment::Palette;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 形式バージョン 1。リリース前は互換を持たない方針なので、形式を変えたらここを上げて
/// 古いファイルは拒否する
const MAGIC: &[u8; 4] = b"KSN1";

pub(crate) const EXT: &str = "kasane";

/// GpuCanvas::DriedLayer と対応する
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
pub struct StoredLayer {
    pub slot: u32,
    pub visible: bool,
    /// 濃度倍率。省略時 1(倍率を持たない作品は乾かしたときのままで読む)
    #[serde(default = "unit_density")]
    pub density: f32,
}

fn unit_density() -> f32 {
    1.0
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct WorkMeta {
    /// 欄がない作品は canvas_size から読む
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    render_width: u32,
    #[serde(default)]
    render_height: u32,
    /// width がない作品の欄。正方形・比 1 として読む
    #[serde(default, skip_serializing_if = "Option::is_none")]
    canvas_size: Option<u32>,
    /// 生ブロブの個数を決める
    layer_count: u32,
    params: SimParams,
    palette: Palette,
    /// 先頭が最下層
    layers: Vec<StoredLayer>,
    /// index = slot。decode が layer_count との個数一致を検査する
    layer_palettes: Vec<Palette>,
    /// true のときだけ latent の後ろに下地のブロブが続く
    #[serde(default)]
    has_base: bool,
}

impl WorkMeta {
    /// 検査前の値
    fn spec(&self) -> CanvasSpec {
        match self.canvas_size {
            Some(size) if self.width == 0 => CanvasSpec::square(size),
            _ => CanvasSpec {
                width: self.width,
                height: self.height,
                render_width: self.render_width,
                render_height: self.render_height,
            },
        }
    }
}

pub struct WorkFile {
    pub canvas: CanvasSpec,
    pub params: SimParams,
    pub palette: Palette,
    pub layers: Vec<StoredLayer>,
    /// index = slot。層数と常に一致(decode が検査)
    pub layer_palettes: Vec<Palette>,
    pub textures: WorkTextures,
}

pub fn works_dir() -> PathBuf {
    // ユーザーの制作物なので assets/ でなく基準ディレクトリ直下に置く(.gitignore 済み)
    crate::assets::base_dir().join("works")
}

pub fn list() -> Vec<String> {
    crate::assets::list_names(&works_dir(), EXT)
}

/// 名前は保存時と同じく正規化して判定する
pub fn exists(name: &str) -> bool {
    crate::assets::named_exists(&works_dir(), name, EXT)
}

/// `{name}.kasane.tmp` に書いてから rename で置き換える(書き込み途中で落ちても既存の作品は壊れない)
pub fn save(name: &str, work: &WorkFile) -> Result<PathBuf, String> {
    let bytes = encode(work)?;
    crate::assets::save_named(&works_dir(), name, EXT, &bytes)
}

pub fn load(name: &str) -> Result<WorkFile, String> {
    let bytes = crate::assets::read_named(&works_dir(), name, EXT)?;
    decode(&bytes).map_err(|e| format!("{name}.{EXT} の形式が不正です: {e}"))
}

/// MAGIC + メタ長 + メタ JSON + 生 f32 ブロブ(固定順)
pub(crate) fn encode(work: &WorkFile) -> Result<Vec<u8>, String> {
    let meta = WorkMeta {
        width: work.canvas.width,
        height: work.canvas.height,
        render_width: work.canvas.render_width,
        render_height: work.canvas.render_height,
        canvas_size: None,
        layer_count: work.textures.dried.len() as u32,
        params: work.params,
        palette: work.palette.clone(),
        layers: work.layers.clone(),
        layer_palettes: work.layer_palettes.clone(),
        has_base: work.textures.base.is_some(),
    };
    let meta_json = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(meta_json.len() as u32).to_le_bytes());
    out.extend_from_slice(&meta_json);
    // 生ブロブ: 湿レイヤー3 → 乾燥レイヤー → 線画3 → latent(以上 f32)→ 下地(f16、あるときだけ)。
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
    out.extend_from_slice(bytemuck::cast_slice(&work.textures.latents));
    if let Some(base) = &work.textures.base {
        out.extend_from_slice(bytemuck::cast_slice(base));
    }
    Ok(out)
}

/// ブロブの並びはメタのキャンバス寸法 / layer_count から決まる
pub(crate) fn decode(bytes: &[u8]) -> Result<WorkFile, String> {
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
    // 乾燥レイヤーは GPU 側のスライス数(MAX_LAYERS)まで。レイヤー構成は層数と 1:1 で、
    // 各 slot はスライス番号として層数未満
    if meta.layer_count as usize > MAX_LAYERS {
        return Err(format!(
            "乾燥レイヤーが多すぎます({} > {MAX_LAYERS})",
            meta.layer_count
        ));
    }
    if meta.layers.len() != meta.layer_count as usize {
        return Err(format!(
            "レイヤー構成の個数が層数と一致しません({} != {})",
            meta.layers.len(),
            meta.layer_count
        ));
    }
    if let Some(bad) = meta.layers.iter().find(|l| l.slot >= meta.layer_count) {
        return Err(format!(
            "レイヤーのスロット番号が層数を超えています(slot={} / 層数={})",
            bad.slot, meta.layer_count
        ));
    }
    if let Some(bad) = meta
        .layers
        .iter()
        .find(|l| !(l.density.is_finite() && l.density >= 0.0))
    {
        return Err(format!("レイヤーの濃度倍率が不正です({})", bad.density));
    }
    // GpuCanvas::layer_palettes の不変条件(層数と 1:1)の入口検査
    if meta.layer_palettes.len() != meta.layer_count as usize {
        return Err(format!(
            "レイヤーごとパレットの個数が層数と一致しません({} != {})",
            meta.layer_palettes.len(),
            meta.layer_count
        ));
    }

    let texels = canvas.texels();
    let rgba = texels * 4;
    let latent_len = crate::gpu::LATENT_TOTAL * 4;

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
    let latents = take_f32(bytes, &mut cur, latent_len)?;
    // 下地もレンダ格子
    let base = if meta.has_base {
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
        layers: meta.layers,
        layer_palettes: meta.layer_palettes,
        textures: WorkTextures {
            wet,
            dried,
            lines,
            latents,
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
                latents: ramp(9.0, crate::gpu::LATENT_TOTAL * 4),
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
                layers: vec![
                    StoredLayer {
                        slot: 0,
                        visible: true,
                        density: 1.0,
                    },
                    StoredLayer {
                        slot: 1,
                        visible: false,
                        density: 0.4,
                    },
                ],
                layer_palettes: vec![recorded, Palette::default_palette()],
                textures: textures.clone(),
            };

            let bytes = encode(&work).unwrap();
            let back = decode(&bytes).unwrap();
            assert_eq!(back.canvas, canvas);
            assert_eq!(back.params, work.params);
            assert_eq!(back.palette, work.palette);
            assert_eq!(back.layers, work.layers);
            assert_eq!(back.layer_palettes, work.layer_palettes);
            // テクスチャは巨大なので assert_eq!(Debug ダンプ)を避け、等価判定だけ行う
            assert!(back.textures == textures, "テクスチャの往復が一致しません");
        }
    }

    #[test]
    fn rejects_layer_palette_count_mismatch() {
        let meta = serde_json::to_vec(&WorkMeta {
            width: 512,
            height: 512,
            render_width: 512,
            render_height: 512,
            canvas_size: None,
            layer_count: 2,
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: vec![
                StoredLayer {
                    slot: 0,
                    visible: true,
                    density: 1.0,
                },
                StoredLayer {
                    slot: 1,
                    visible: true,
                    density: 1.0,
                },
            ],
            layer_palettes: vec![Palette::default_palette()], // 2層なのに1個
            has_base: false,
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
            canvas_size: None,
            layer_count,
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: slots
                .iter()
                .map(|&slot| StoredLayer {
                    slot,
                    visible: true,
                    density: 1.0,
                })
                .collect(),
            layer_palettes: vec![Palette::default_palette(); layer_count as usize],
            has_base: false,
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
    fn reads_meta_without_base_field() {
        let texels = 512 * 512;
        let work = WorkFile {
            canvas: CanvasSpec::square(512),
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: Vec::new(),
            layer_palettes: Vec::new(),
            textures: WorkTextures {
                wet: [
                    vec![0.0; texels * 4],
                    vec![0.0; texels * 4],
                    vec![0.0; texels * 4],
                ],
                dried: Vec::new(),
                lines: [vec![0.0; texels], vec![0.0; texels], vec![0.0; texels]],
                latents: vec![0.0; crate::gpu::LATENT_TOTAL * 4],
                base: None,
            },
        };
        let bytes = encode(&work).unwrap();
        let meta_len = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let mut meta: serde_json::Value = serde_json::from_slice(&bytes[8..8 + meta_len]).unwrap();
        meta.as_object_mut()
            .unwrap()
            .remove("has_base")
            .expect("has_base 欄がある");
        let meta = serde_json::to_vec(&meta).unwrap();
        let mut old = Vec::new();
        old.extend_from_slice(MAGIC);
        old.extend_from_slice(&(meta.len() as u32).to_le_bytes());
        old.extend_from_slice(&meta);
        old.extend_from_slice(&bytes[8 + meta_len..]);
        let back = decode(&old).unwrap();
        assert!(back.textures.base.is_none());
    }

    #[test]
    fn rejects_trailing_bytes() {
        let texels = 512 * 512;
        let work = WorkFile {
            canvas: CanvasSpec::square(512),
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: Vec::new(),
            layer_palettes: Vec::new(),
            textures: WorkTextures {
                wet: [
                    vec![0.0; texels * 4],
                    vec![0.0; texels * 4],
                    vec![0.0; texels * 4],
                ],
                dried: Vec::new(),
                lines: [vec![0.0; texels], vec![0.0; texels], vec![0.0; texels]],
                latents: vec![0.0; crate::gpu::LATENT_TOTAL * 4],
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
            canvas_size: None,
            layer_count: 0,
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: Vec::new(),
            layer_palettes: Vec::new(),
            has_base: false,
        };
        expect_err(&meta_only(&with(123_456, 512, 123_456, 512)), "上限");
        expect_err(&meta_only(&with(520, 512, 520, 512)), "倍数");
        expect_err(&meta_only(&with(256, 384, 384, 512)), "縦横比");
        expect_err(&meta_only(&with(0, 0, 0, 0)), "0 です");
        let old_bad = WorkMeta {
            canvas_size: Some(123_456),
            ..with(0, 0, 0, 0)
        };
        expect_err(&meta_only(&old_bad), "上限");
    }

    #[test]
    fn reads_square_canvas_size_meta() {
        let texels = 512 * 512;
        let work = WorkFile {
            canvas: CanvasSpec::square(512),
            params: SimParams::default(),
            palette: Palette::default_palette(),
            layers: Vec::new(),
            layer_palettes: Vec::new(),
            textures: WorkTextures {
                wet: [
                    vec![0.0; texels * 4],
                    vec![0.0; texels * 4],
                    vec![0.0; texels * 4],
                ],
                dried: Vec::new(),
                lines: [vec![0.0; texels], vec![0.0; texels], vec![0.0; texels]],
                latents: vec![0.0; crate::gpu::LATENT_TOTAL * 4],
                base: None,
            },
        };
        let bytes = encode(&work).unwrap();
        let meta_len = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let mut meta: serde_json::Value = serde_json::from_slice(&bytes[8..8 + meta_len]).unwrap();
        let obj = meta.as_object_mut().unwrap();
        for key in ["width", "height", "render_width", "render_height"] {
            obj.remove(key).expect("寸法の欄がある");
        }
        obj.insert("canvas_size".to_owned(), 512.into());
        let meta = serde_json::to_vec(&meta).unwrap();
        let mut old = Vec::new();
        old.extend_from_slice(MAGIC);
        old.extend_from_slice(&(meta.len() as u32).to_le_bytes());
        old.extend_from_slice(&meta);
        old.extend_from_slice(&bytes[8 + meta_len..]);
        let back = decode(&old).unwrap();
        assert_eq!(back.canvas, CanvasSpec::square(512));
    }
}
