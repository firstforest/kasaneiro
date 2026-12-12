//! 制作過程の記録(ジャーナル): キャンバスに届いた命令の列をそのまま残し、同じ列を流し直して
//! 絵を再現する。
//!
//! 記録するのは [`GpuCanvas`] の境界を越える命令 = フレームごとの「パラメータ・splat・ステップ数・
//! 筆への指示」と、フレームの外の操作(乾かす・線画の引き直し・レイヤー操作・パレットなど)。
//! 流体の計算は同じ命令列に対して決定的なので、同じ GPU・同じシェーダーで流し直せば同じ絵になる。
//! ポインタ入力から splat への変換(手ぶれ補正・筆の残りの予測)は記録の手前で済んでいるので、
//! 再生はそれらを通らない。
//!
//! 形式: `MAGIC "KSJ1"` + ヘッダ長(u32 LE)+ ヘッダ JSON([`JournalHeader`])+ レコード列。
//! レコード = 種別(u8)+ 長さ(u32 LE)+ 本体。末尾に足していくだけなので、作品を開き直した
//! 続きも同じ記録へ追記できる。

use crate::gpu::{CanvasCallback, DriedLayer, GpuCanvas, LineTarget, ViewUniform};
use crate::headless::HeadlessCanvas;
use crate::work::StoredLayer;
use paint_core::load::{BrushFrame, BrushLoad};
use paint_core::sim::{CanvasSpec, LineTransform, SimParams, Splat};
use pigment::Palette;
use serde::{Deserialize, Serialize};
use std::hash::Hasher;
use std::io::{Read, Write};

const MAGIC: &[u8; 4] = b"KSJ1";

const TAG_FRAME: u8 = 1;
const TAG_IDLE: u8 = 2;
const TAG_OP: u8 = 3;
const TAG_RASTERIZE: u8 = 4;
const TAG_BLOB: u8 = 5;
const TAG_WRITE_LINE: u8 = 6;

const FLAG_PARAMS: u8 = 1;
const FLAG_BRUSH_SET: u8 = 2;

/// 記録の起点の状態。再生はこの状態のキャンバスを作ってからレコードを流す
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JournalHeader {
    /// 記録したアプリのバージョン(シェーダーや既定値が違うビルドでは再生結果が変わる)
    pub version: String,
    pub canvas: CanvasSpec,
    /// 起点で GPU に入っていたパレット・筆の中身・パラメータ
    pub palette: Palette,
    pub brush: BrushLoad,
    pub params: SimParams,
    /// 起点が白紙でなく作品ファイルの状態か(true なら再生に起点の作品ファイルが要る)
    pub base: bool,
}

/// フレームの外の操作。[`GpuCanvas`] の同名のメソッドに対応する(線画の描画先は
/// [`LineTarget::index`] の番号)
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Op {
    Clear,
    ClearWet,
    BackupWet,
    RestoreWet,
    ClearLine(u8),
    SnapshotLineBase(u8),
    RestoreLineBase(u8),
    ApplyLineTransform(u8, LineTransform),
    TransformLine(u8, LineTransform),
    SetBrush(BrushLoad),
    Layers(Vec<StoredLayer>),
    MergeIntoBase(usize),
    DeleteDried(usize),
    SetPalette(Palette),
    BakeDry(Palette),
    FastDry,
    Rewet,
}

/// 記録から読み出した1レコード
pub enum Event {
    /// 1フレーム分の入力。`params` はパラメータが前のフレームから変わったときだけ
    Frame {
        params: Option<SimParams>,
        splats: Vec<Splat>,
        sim_steps: u32,
        line_target: Option<LineTarget>,
        brush_set: Option<BrushLoad>,
        brush_dt: f32,
    },
    /// 入力のないフレームが `count` 回続いた(どれも `sim_steps` ステップ)
    Idle {
        sim_steps: u32,
        count: u32,
    },
    Op(Op),
    RasterizeLine {
        target: LineTarget,
        params: SimParams,
        splats: Vec<Splat>,
    },
    /// 線画1枚分の絵(レンダ格子)。出てきた順に 0, 1, 2… の番号が付く
    Blob(Vec<f32>),
    /// 線画1枚を番号 `blob` の絵で置き換える
    WriteLine {
        target: LineTarget,
        blob: u32,
    },
}

fn target_from(index: u8) -> Result<LineTarget, String> {
    LineTarget::from_index(index as usize).ok_or_else(|| format!("線画の描画先が不正です({index})"))
}

/// 記録の書き手。[`GpuCanvas`] が持ち、命令を受けるたびに足す
pub struct Journal {
    bytes: Vec<u8>,
    /// まだ書いていない「入力のないフレーム」の連なり(ステップ数, 回数)
    idle: Option<(u32, u32)>,
    /// 最後に記録したフレームのパラメータ(変わったときだけ書くため)
    last_params: Option<SimParams>,
    /// 書いた絵(Blob)の数 = 次の番号
    blobs: u32,
    /// 線画ごとの、最後に書いた絵の (番号, ハッシュ)。同じ絵を続けて書くときは番号だけ残す
    last_line: [Option<(u32, u64)>; 3],
    /// ここまでのシミュレーションのステップ数の合計(記録の長さ)
    steps: u64,
}

impl Journal {
    pub fn new(header: &JournalHeader) -> Self {
        let json = serde_json::to_vec(header).expect("ジャーナルのヘッダは JSON にできる");
        let mut bytes = Vec::with_capacity(json.len() + 8);
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&(json.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&json);
        Self {
            bytes,
            idle: None,
            last_params: None,
            blobs: 0,
            last_line: [None; 3],
            steps: 0,
        }
    }

    /// 保存してあった記録の続きを書く書き手にする
    pub fn resume(bytes: Vec<u8>) -> Result<Self, String> {
        let (_, events) = read(&bytes)?;
        let (mut last_params, mut blobs, mut steps) = (None, 0, 0u64);
        for event in events {
            match event? {
                Event::Frame {
                    params, sim_steps, ..
                } => {
                    if params.is_some() {
                        last_params = params;
                    }
                    steps += sim_steps as u64;
                }
                Event::Idle { sim_steps, count } => steps += sim_steps as u64 * count as u64,
                Event::Blob(_) => blobs += 1,
                _ => {}
            }
        }
        Ok(Self {
            bytes,
            idle: None,
            last_params,
            blobs,
            last_line: [None; 3],
            steps,
        })
    }

    /// ここまでの記録(ファイルへ書く形)
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.bytes.clone();
        if let Some((sim_steps, count)) = self.idle {
            push_idle(&mut out, sim_steps, count);
        }
        out
    }

    /// 記録したシミュレーションのステップ数の合計(1 ステップ = 1/60 秒)
    pub fn steps(&self) -> u64 {
        self.steps
    }

    fn flush_idle(&mut self) {
        if let Some((sim_steps, count)) = self.idle.take() {
            push_idle(&mut self.bytes, sim_steps, count);
        }
    }

    fn record(&mut self, tag: u8, body: &[u8]) {
        self.flush_idle();
        push_record(&mut self.bytes, tag, body);
    }

    /// 1フレーム分の入力(GPU へ渡したそのまま)
    pub fn frame(
        &mut self,
        params: &SimParams,
        splats: &[Splat],
        sim_steps: u32,
        line_target: Option<LineTarget>,
        brush: &BrushFrame,
    ) {
        self.steps += sim_steps as u64;
        let params_changed = self
            .last_params
            .is_none_or(|p| bytemuck::bytes_of(&p) != bytemuck::bytes_of(params));
        if splats.is_empty() && !params_changed && brush.set.is_none() {
            match &mut self.idle {
                Some((steps, count)) if *steps == sim_steps => *count += 1,
                _ => {
                    self.flush_idle();
                    self.idle = Some((sim_steps, 1));
                }
            }
            return;
        }
        let mut body = Vec::with_capacity(32 + std::mem::size_of_val(splats));
        body.extend_from_slice(&sim_steps.to_le_bytes());
        body.push(line_target.map_or(0, |t| t.index() as u8 + 1));
        let mut flags = 0;
        if params_changed {
            flags |= FLAG_PARAMS;
        }
        if brush.set.is_some() {
            flags |= FLAG_BRUSH_SET;
        }
        body.push(flags);
        body.extend_from_slice(&brush.dt.to_le_bytes());
        if params_changed {
            body.extend_from_slice(bytemuck::bytes_of(params));
            self.last_params = Some(*params);
        }
        if let Some(load) = &brush.set {
            let json = serde_json::to_vec(load).expect("筆の中身は JSON にできる");
            body.extend_from_slice(&(json.len() as u32).to_le_bytes());
            body.extend_from_slice(&json);
        }
        body.extend_from_slice(&(splats.len() as u32).to_le_bytes());
        body.extend_from_slice(bytemuck::cast_slice(splats));
        self.record(TAG_FRAME, &body);
    }

    pub fn op(&mut self, op: &Op) {
        let json = serde_json::to_vec(op).expect("操作は JSON にできる");
        self.record(TAG_OP, &json);
    }

    pub fn rasterize_line(&mut self, target: LineTarget, params: &SimParams, splats: &[Splat]) {
        let mut body = Vec::with_capacity(8 + std::mem::size_of::<SimParams>());
        body.push(target.index() as u8);
        body.extend_from_slice(bytemuck::bytes_of(params));
        body.extend_from_slice(&(splats.len() as u32).to_le_bytes());
        body.extend_from_slice(bytemuck::cast_slice(splats));
        self.record(TAG_RASTERIZE, &body);
    }

    /// 線画1枚を `data` で置き換えた。絵は圧縮して1回だけ残し、同じ絵を続けて書くときは番号で指す
    /// (線画の元に戻すは、同じ起点の絵を何度も書き戻す)
    pub fn write_line(&mut self, target: LineTarget, data: &[f32]) {
        let raw: &[u8] = bytemuck::cast_slice(data);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        hasher.write(raw);
        let hash = hasher.finish();
        let blob = match self.last_line[target.index()] {
            Some((id, h)) if h == hash => id,
            _ => {
                let mut encoder =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
                encoder.write_all(raw).expect("メモリへの圧縮は失敗しない");
                let packed = encoder.finish().expect("メモリへの圧縮は失敗しない");
                let mut body = Vec::with_capacity(packed.len() + 4);
                body.extend_from_slice(&(data.len() as u32).to_le_bytes());
                body.extend_from_slice(&packed);
                self.record(TAG_BLOB, &body);
                let id = self.blobs;
                self.blobs += 1;
                self.last_line[target.index()] = Some((id, hash));
                id
            }
        };
        let mut body = vec![target.index() as u8];
        body.extend_from_slice(&blob.to_le_bytes());
        self.record(TAG_WRITE_LINE, &body);
    }
}

fn push_record(out: &mut Vec<u8>, tag: u8, body: &[u8]) {
    out.push(tag);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
}

fn push_idle(out: &mut Vec<u8>, sim_steps: u32, count: u32) {
    let mut body = [0u8; 8];
    body[..4].copy_from_slice(&sim_steps.to_le_bytes());
    body[4..].copy_from_slice(&count.to_le_bytes());
    push_record(out, TAG_IDLE, &body);
}

/// 記録のバイト列をヘッダとレコードの列に分ける
pub fn read(bytes: &[u8]) -> Result<(JournalHeader, Events<'_>), String> {
    if bytes.len() < 8 || &bytes[..4] != MAGIC {
        return Err("制作過程の記録ではありません(識別子が一致しません)".to_owned());
    }
    let len = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let end = 8usize
        .checked_add(len)
        .filter(|&e| e <= bytes.len())
        .ok_or("制作過程の記録のヘッダが途中で切れています")?;
    let header: JournalHeader = serde_json::from_slice(&bytes[8..end])
        .map_err(|e| format!("制作過程の記録のヘッダが不正です: {e}"))?;
    header.canvas.validate()?;
    Ok((
        header,
        Events {
            rest: &bytes[end..],
        },
    ))
}

/// レコードを先頭から順に読む
pub struct Events<'a> {
    rest: &'a [u8],
}

impl Iterator for Events<'_> {
    type Item = Result<Event, String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        let parsed = (|| {
            let mut cur = Cursor(self.rest);
            let tag = cur.u8()?;
            let len = cur.u32()? as usize;
            let body = cur.take(len)?;
            self.rest = cur.0;
            decode(tag, body)
        })();
        if parsed.is_err() {
            self.rest = &[];
        }
        Some(parsed)
    }
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.0.len() < n {
            return Err("制作過程の記録が途中で切れています".to_owned());
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn params(&mut self) -> Result<SimParams, String> {
        Ok(bytemuck::pod_read_unaligned(
            self.take(std::mem::size_of::<SimParams>())?,
        ))
    }

    fn splats(&mut self) -> Result<Vec<Splat>, String> {
        let n = self.u32()? as usize;
        let raw = self.take(n * std::mem::size_of::<Splat>())?;
        Ok(raw
            .chunks_exact(std::mem::size_of::<Splat>())
            .map(bytemuck::pod_read_unaligned)
            .collect())
    }
}

fn decode(tag: u8, body: &[u8]) -> Result<Event, String> {
    let mut cur = Cursor(body);
    match tag {
        TAG_FRAME => {
            let sim_steps = cur.u32()?;
            let line_target = match cur.u8()? {
                0 => None,
                n => Some(target_from(n - 1)?),
            };
            let flags = cur.u8()?;
            let brush_dt = cur.f32()?;
            let params = if flags & FLAG_PARAMS != 0 {
                Some(cur.params()?)
            } else {
                None
            };
            let brush_set = if flags & FLAG_BRUSH_SET != 0 {
                let len = cur.u32()? as usize;
                Some(serde_json::from_slice(cur.take(len)?).map_err(|e| e.to_string())?)
            } else {
                None
            };
            Ok(Event::Frame {
                params,
                splats: cur.splats()?,
                sim_steps,
                line_target,
                brush_set,
                brush_dt,
            })
        }
        TAG_IDLE => Ok(Event::Idle {
            sim_steps: cur.u32()?,
            count: cur.u32()?,
        }),
        TAG_OP => serde_json::from_slice(body)
            .map(Event::Op)
            .map_err(|e| format!("制作過程の記録の操作が不正です: {e}")),
        TAG_RASTERIZE => Ok(Event::RasterizeLine {
            target: target_from(cur.u8()?)?,
            params: cur.params()?,
            splats: cur.splats()?,
        }),
        TAG_BLOB => {
            let len = cur.u32()? as usize;
            let mut raw = Vec::with_capacity(len * 4);
            flate2::read::DeflateDecoder::new(cur.0)
                .read_to_end(&mut raw)
                .map_err(|e| format!("制作過程の記録の線画を展開できません: {e}"))?;
            if raw.len() != len * 4 {
                return Err("制作過程の記録の線画のサイズが不正です".to_owned());
            }
            Ok(Event::Blob(
                raw.chunks_exact(4)
                    .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                    .collect(),
            ))
        }
        TAG_WRITE_LINE => Ok(Event::WriteLine {
            target: target_from(cur.u8()?)?,
            blob: cur.u32()?,
        }),
        other => Err(format!("制作過程の記録に未知のレコードがあります({other})")),
    }
}

/// 記録の長さ(シミュレーションのステップ数の合計)
pub fn total_steps(bytes: &[u8]) -> Result<u64, String> {
    let (_, events) = read(bytes)?;
    let mut steps = 0u64;
    for event in events {
        match event? {
            Event::Frame { sim_steps, .. } => steps += sim_steps as u64,
            Event::Idle { sim_steps, count } => steps += sim_steps as u64 * count as u64,
            _ => {}
        }
    }
    Ok(steps)
}

/// 記録を headless のキャンバスへ流し直す
pub struct Replay<'a> {
    events: Events<'a>,
    params: SimParams,
    blobs: Vec<Vec<f32>>,
    /// 読みかけの「入力のないフレーム」の連なり(ステップ数, 残り回数)
    idle: (u32, u32),
}

impl<'a> Replay<'a> {
    /// 記録の起点の状態のキャンバスを作る。起点が作品の状態(`header.base`)なら、その作品ファイルの
    /// バイト列を `base` に渡す。`format` は表示先フォーマット(スナップショットの見た目を決める)
    pub fn start(
        bytes: &'a [u8],
        device: eframe::wgpu::Device,
        queue: eframe::wgpu::Queue,
        format: eframe::wgpu::TextureFormat,
        base: Option<&[u8]>,
    ) -> Result<(Self, HeadlessCanvas), String> {
        let (header, events) = read(bytes)?;
        let mut canvas = HeadlessCanvas::with_format(device, queue, header.canvas, format)?;
        if header.base {
            let base = base.ok_or("記録の起点の作品ファイルがありません")?;
            canvas.load_work(base)?;
        }
        canvas.set_palette(header.palette.clone());
        canvas.params = header.params;
        let (gpu, _, queue) = canvas.parts();
        gpu.set_brush(queue, header.brush);
        gpu.write_params(queue, &header.params);
        Ok((
            Self {
                events,
                params: header.params,
                blobs: Vec::new(),
                idle: (0, 0),
            },
            canvas,
        ))
    }

    /// 次の1フレームを流す(その手前の操作も流す)。進めたシミュレーションのステップ数を返す。
    /// 記録の終わりなら None
    pub fn step(&mut self, canvas: &mut HeadlessCanvas) -> Result<Option<u32>, String> {
        loop {
            if self.idle.1 > 0 {
                self.idle.1 -= 1;
                self.frame(canvas, Vec::new(), self.idle.0, None, BrushFrame::default());
                return Ok(Some(self.idle.0));
            }
            let Some(event) = self.events.next() else {
                return Ok(None);
            };
            match event? {
                Event::Frame {
                    params,
                    splats,
                    sim_steps,
                    line_target,
                    brush_set,
                    brush_dt,
                } => {
                    if let Some(p) = params {
                        self.params = p;
                    }
                    let brush = BrushFrame {
                        set: brush_set,
                        dt: brush_dt,
                        ..BrushFrame::default()
                    };
                    self.frame(canvas, splats, sim_steps, line_target, brush);
                    return Ok(Some(sim_steps));
                }
                Event::Idle { sim_steps, count } => self.idle = (sim_steps, count),
                Event::Op(op) => apply_op(canvas, &op)?,
                Event::RasterizeLine {
                    target,
                    params,
                    splats,
                } => {
                    let (gpu, device, queue) = canvas.parts();
                    gpu.rasterize_line(device, queue, target, &params, &splats)?;
                }
                Event::Blob(data) => self.blobs.push(data),
                Event::WriteLine { target, blob } => {
                    let data = self
                        .blobs
                        .get(blob as usize)
                        .ok_or("制作過程の記録が、まだ出ていない線画を指しています")?;
                    let (gpu, _, queue) = canvas.parts();
                    gpu.write_line(queue, target, data)?;
                }
            }
        }
    }

    /// 記録を最後まで流す。進めたステップ数の合計を返す
    pub fn run(&mut self, canvas: &mut HeadlessCanvas) -> Result<u64, String> {
        let mut steps = 0u64;
        while let Some(n) = self.step(canvas)? {
            steps += n as u64;
        }
        Ok(steps)
    }

    fn frame(
        &self,
        canvas: &mut HeadlessCanvas,
        splats: Vec<Splat>,
        sim_steps: u32,
        line_target: Option<LineTarget>,
        brush: BrushFrame,
    ) {
        canvas.params = self.params;
        canvas.raw_frame(&CanvasCallback {
            params: self.params,
            splats,
            sim_steps,
            line_target,
            view: ViewUniform::default(),
            brush,
        });
    }
}

fn apply_op(canvas: &mut HeadlessCanvas, op: &Op) -> Result<(), String> {
    if let Op::SetPalette(palette) = op {
        canvas.set_palette(palette.clone());
        return Ok(());
    }
    let (gpu, device, queue): (&mut GpuCanvas, _, _) = canvas.parts();
    match op {
        Op::Clear => gpu.clear(device, queue),
        Op::ClearWet => gpu.clear_wet(device, queue),
        Op::BackupWet => gpu.backup_wet(device, queue),
        Op::RestoreWet => gpu.restore_wet(device, queue),
        Op::ClearLine(t) => gpu.clear_line(device, queue, target_from(*t)?),
        Op::SnapshotLineBase(t) => gpu.snapshot_line_base(device, queue, target_from(*t)?),
        Op::RestoreLineBase(t) => gpu.restore_line_base(device, queue, target_from(*t)?),
        Op::ApplyLineTransform(t, xf) => {
            gpu.apply_line_transform(device, queue, target_from(*t)?, xf)?
        }
        Op::TransformLine(t, xf) => gpu.transform_line(device, queue, target_from(*t)?, xf)?,
        Op::SetBrush(load) => gpu.set_brush(queue, *load),
        Op::Layers(layers) => {
            gpu.layers = layers
                .iter()
                .map(|l| DriedLayer {
                    slot: l.slot,
                    visible: l.visible,
                    density: l.density,
                })
                .collect();
            gpu.sync_layers(queue);
        }
        Op::MergeIntoBase(count) => gpu.merge_into_base(device, queue, *count)?,
        Op::DeleteDried(index) => gpu.delete_dried_layer(device, queue, *index)?,
        Op::BakeDry(palette) => gpu.bake_dry(device, queue, palette)?,
        Op::FastDry => gpu.fast_dry(device, queue)?,
        Op::Rewet => gpu.rewet(device, queue)?,
        Op::SetPalette(_) => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> JournalHeader {
        JournalHeader {
            version: "test".to_owned(),
            canvas: CanvasSpec::square(512),
            palette: Palette::default_palette(),
            brush: BrushLoad::standard(1),
            params: SimParams::default(),
            base: false,
        }
    }

    /// 書いたレコードが同じ順・同じ中身で読める。入力のないフレームは1レコードにまとまり、
    /// パラメータは変わったフレームにだけ付き、同じ線画の絵は1回だけ残る
    #[test]
    fn roundtrip() {
        let mut journal = Journal::new(&header());
        let params = SimParams::default();
        let splat = Splat::new([10.0, 20.0], [1.0, 0.0], 0.5);
        let brush = BrushFrame {
            set: Some(BrushLoad::standard(2)),
            dt: 0.25,
            ..BrushFrame::default()
        };
        journal.frame(&params, &[splat], 1, None, &brush);
        for _ in 0..5 {
            journal.frame(&params, &[], 1, None, &BrushFrame::default());
        }
        journal.op(&Op::BakeDry(Palette::default_palette()));
        let mut changed = params;
        changed.brush_radius += 1.0;
        journal.frame(
            &changed,
            &[splat, splat],
            0,
            Some(LineTarget::Pen),
            &BrushFrame::default(),
        );
        let lines = vec![0.5f32; 64];
        journal.write_line(LineTarget::Pencil, &lines);
        journal.write_line(LineTarget::Pencil, &lines);
        journal.rasterize_line(LineTarget::Highlight, &changed, &[splat]);
        journal.frame(&changed, &[], 2, None, &BrushFrame::default());
        assert_eq!(journal.steps(), 1 + 5 + 2);

        let bytes = journal.to_bytes();
        let (head, events) = read(&bytes).unwrap();
        assert_eq!(head.canvas, CanvasSpec::square(512));
        let events: Vec<Event> = events.map(Result::unwrap).collect();
        assert_eq!(events.len(), 9);
        match &events[0] {
            Event::Frame {
                params: Some(p),
                splats,
                sim_steps: 1,
                line_target: None,
                brush_set: Some(load),
                brush_dt,
            } => {
                assert_eq!(bytemuck::bytes_of(p), bytemuck::bytes_of(&params));
                assert_eq!(splats.len(), 1);
                assert_eq!(splats[0].pos, [10.0, 20.0]);
                assert_eq!(*load, BrushLoad::standard(2));
                assert_eq!(*brush_dt, 0.25);
            }
            _ => panic!("先頭がフレームでない"),
        }
        assert!(matches!(
            events[1],
            Event::Idle {
                sim_steps: 1,
                count: 5
            }
        ));
        assert!(matches!(events[2], Event::Op(Op::BakeDry(_))));
        assert!(matches!(
            &events[3],
            Event::Frame {
                params: Some(_),
                splats,
                sim_steps: 0,
                line_target: Some(LineTarget::Pen),
                brush_set: None,
                ..
            } if splats.len() == 2
        ));
        assert!(matches!(&events[4], Event::Blob(data) if *data == lines));
        assert!(matches!(
            events[5],
            Event::WriteLine {
                target: LineTarget::Pencil,
                blob: 0
            }
        ));
        assert!(matches!(events[6], Event::WriteLine { blob: 0, .. }));
        assert!(matches!(events[7], Event::RasterizeLine { .. }));
        assert!(matches!(
            events[8],
            Event::Idle {
                sim_steps: 2,
                count: 1
            }
        ));
        assert_eq!(total_steps(&bytes).unwrap(), 8);

        // 続きを書く書き手は、長さと絵の番号を引き継ぐ
        let mut resumed = Journal::resume(bytes).unwrap();
        assert_eq!(resumed.steps(), 8);
        resumed.write_line(LineTarget::Pen, &lines);
        let bytes = resumed.to_bytes();
        let last = read(&bytes).unwrap().1.last().unwrap().unwrap();
        assert!(matches!(last, Event::WriteLine { blob: 1, .. }));
    }

    #[test]
    fn rejects_truncated() {
        let mut journal = Journal::new(&header());
        journal.op(&Op::FastDry);
        let bytes = journal.to_bytes();
        assert!(read(&bytes[..6]).is_err());
        let cut = &bytes[..bytes.len() - 2];
        assert!(read(cut).unwrap().1.any(|e| e.is_err()));
    }
}
