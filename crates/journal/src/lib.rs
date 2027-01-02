//! 形式: `MAGIC "KSJ1"` + ヘッダ長(u32 LE)+ ヘッダ JSON([`JournalHeader`])+ レコード列。
//! レコード = 種別(u8)+ 長さ(u32 LE)+ 本体。末尾に足していくだけなので、開き直した続きも追記できる。
//! 流体の計算は同じ命令列に対して決定的なので、同じ GPU・同じシェーダーなら同じ絵になる

use brush::Splat;
use brush::load::{BrushFrame, BrushLoad};
use canvas::CanvasSpec;
use layers::DriedLayer;
use lineart::{LineLayer, LineTransform};
use params::SimParams;
use pigment::Palette;
use serde::{Deserialize, Serialize};
use std::hash::Hasher;
use std::io::{Read, Write};
use timelapse::{Activity, Outline};

const MAGIC: &[u8; 4] = b"KSJ1";

const TAG_FRAME: u8 = 1;
const TAG_IDLE: u8 = 2;
const TAG_OP: u8 = 3;
const TAG_RASTERIZE: u8 = 4;
const TAG_BLOB: u8 = 5;
const TAG_WRITE_LINE: u8 = 6;
const TAG_CONTINUE_LINE: u8 = 7;
const TAG_RASTERIZE_SIZED: u8 = 8;
const TAG_CONTINUE_LINE_SIZED: u8 = 9;

const FLAG_PARAMS: u8 = 1;
const FLAG_BRUSH_SET: u8 = 2;
const FLAG_PARAMS_SIZED: u8 = 4;

/// 長さを書かずに `SimParams` を入れていた頃の大きさ。同じファイルに続きを足すので、1つの記録に両方の形が混ざる
const UNSIZED_PARAMS_LEN: usize = 288;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JournalHeader {
    /// シェーダーや既定値が違うビルドでは再生結果が変わる
    pub version: String,
    pub canvas: CanvasSpec,
    pub palette: Palette,
    pub brush: BrushLoad,
    #[serde(deserialize_with = "recorded_params")]
    pub params: SimParams,
    /// true なら再生に起点の作品ファイルが要る
    pub base: bool,
}

/// 混ざり方の項目ができる前の記録は、前の混ざり方(0)で流し直す
fn recorded_params<'de, D: serde::Deserializer<'de>>(d: D) -> Result<SimParams, D::Error> {
    let mut fields = serde_json::Map::deserialize(d)?;
    for name in ["wet_paths", "damp_slow", "damp_seep"] {
        fields.entry(name).or_insert_with(|| 0.0.into());
    }
    SimParams::deserialize(serde_json::Value::Object(fields)).map_err(serde::de::Error::custom)
}

/// `GpuCanvas` への操作。線画の描画先は [`LineLayer::index`] の番号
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
    Layers(Vec<DriedLayer>),
    MergeIntoBase(usize),
    DeleteDried(usize),
    SetPalette(Palette),
    BakeDry(Palette),
    FastDry,
    Rewet,
    Flood { outline: Vec<[f32; 2]>, water: f32 },
}

pub enum Event {
    Frame {
        params: Option<SimParams>,
        splats: Vec<Splat>,
        sim_steps: u32,
        line_target: Option<LineLayer>,
        brush_set: Option<BrushLoad>,
        brush_dt: f32,
    },
    Idle {
        sim_steps: u32,
        count: u32,
    },
    Op(Op),
    RasterizeLine {
        target: LineLayer,
        params: SimParams,
        splats: Vec<Splat>,
        /// 直前の引き直しと同じストロークの続き(ペンの下地を取り直さない)
        continued: bool,
    },
    /// 出てきた順に 0, 1, 2… の番号が付く
    Blob(Vec<f32>),
    WriteLine {
        target: LineLayer,
        blob: u32,
    },
}

pub fn target_from(index: u8) -> Result<LineLayer, String> {
    LineLayer::from_index(index as usize).ok_or_else(|| format!("線画の描画先が不正です({index})"))
}

pub struct Journal {
    bytes: Vec<u8>,
    idle: Option<(u32, u32)>,
    last_params: Option<SimParams>,
    blobs: u32,
    last_line: [Option<(u32, u64)>; 3],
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
                Event::Op(_) | Event::RasterizeLine { .. } | Event::WriteLine { .. } => {}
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

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.bytes.clone();
        if let Some((sim_steps, count)) = self.idle {
            push_idle(&mut out, sim_steps, count);
        }
        out
    }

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

    pub fn frame(
        &mut self,
        params: &SimParams,
        splats: &[Splat],
        sim_steps: u32,
        line_target: Option<LineLayer>,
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
            flags |= FLAG_PARAMS | FLAG_PARAMS_SIZED;
        }
        if brush.set.is_some() {
            flags |= FLAG_BRUSH_SET;
        }
        body.push(flags);
        body.extend_from_slice(&brush.dt.to_le_bytes());
        if params_changed {
            push_params(&mut body, params);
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

    pub fn rasterize_line(&mut self, target: LineLayer, params: &SimParams, splats: &[Splat]) {
        self.line(TAG_RASTERIZE_SIZED, target, params, splats);
    }

    pub fn continue_line(&mut self, target: LineLayer, params: &SimParams, splats: &[Splat]) {
        self.line(TAG_CONTINUE_LINE_SIZED, target, params, splats);
    }

    fn line(&mut self, tag: u8, target: LineLayer, params: &SimParams, splats: &[Splat]) {
        let mut body = Vec::with_capacity(12 + std::mem::size_of::<SimParams>());
        body.push(target.index() as u8);
        push_params(&mut body, params);
        body.extend_from_slice(&(splats.len() as u32).to_le_bytes());
        body.extend_from_slice(bytemuck::cast_slice(splats));
        self.record(tag, &body);
    }

    /// 線画の元に戻すは同じ起点の絵を何度も書き戻すので、同じ絵は番号で指す
    pub fn write_line(&mut self, target: LineLayer, data: &[f32]) {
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

fn push_params(out: &mut Vec<u8>, params: &SimParams) {
    let raw = bytemuck::bytes_of(params);
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    out.extend_from_slice(raw);
}

fn push_idle(out: &mut Vec<u8>, sim_steps: u32, count: u32) {
    let mut body = [0u8; 8];
    body[..4].copy_from_slice(&sim_steps.to_le_bytes());
    body[4..].copy_from_slice(&count.to_le_bytes());
    push_record(out, TAG_IDLE, &body);
}

pub fn read<B: AsRef<[u8]>>(source: B) -> Result<(JournalHeader, Events<B>), String> {
    let bytes = source.as_ref();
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
            bytes: source,
            next: end,
        },
    ))
}

pub struct Events<B> {
    bytes: B,
    next: usize,
}

impl<B: AsRef<[u8]>> Iterator for Events<B> {
    type Item = Result<Event, String>;

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.bytes.as_ref();
        if self.next >= bytes.len() {
            return None;
        }
        let parsed: Result<(Event, usize), String> = (|| {
            let mut cur = Cursor(&bytes[self.next..]);
            let tag = cur.u8()?;
            let len = cur.u32()? as usize;
            let body = cur.take(len)?;
            let event = decode(tag, body)?;
            Ok((event, bytes.len() - cur.0.len()))
        })();
        self.next = parsed.as_ref().map_or(bytes.len(), |(_, next)| *next);
        Some(parsed.map(|(event, _)| event))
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

    /// 記録した後に増えた項目は既定値にする。混ざり方を変える項目は、当時の絵と変わらないよう 0 にする
    fn params(&mut self, sized: bool) -> Result<SimParams, String> {
        let len = if sized {
            self.u32()? as usize
        } else {
            UNSIZED_PARAMS_LEN
        };
        let raw = self.take(len)?;
        let mut params = SimParams {
            damp_slow: 0.0,
            damp_seep: 0.0,
            ..SimParams::default()
        };
        bytemuck::bytes_of_mut(&mut params)
            .get_mut(..len)
            .ok_or("制作過程の記録が、このかさねいろより新しい版で書かれています")?
            .copy_from_slice(raw);
        Ok(params)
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
                Some(cur.params(flags & FLAG_PARAMS_SIZED != 0)?)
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
        TAG_RASTERIZE | TAG_CONTINUE_LINE | TAG_RASTERIZE_SIZED | TAG_CONTINUE_LINE_SIZED => {
            let sized = matches!(tag, TAG_RASTERIZE_SIZED | TAG_CONTINUE_LINE_SIZED);
            Ok(Event::RasterizeLine {
                target: target_from(cur.u8()?)?,
                params: cur.params(sized)?,
                splats: cur.splats()?,
                continued: matches!(tag, TAG_CONTINUE_LINE | TAG_CONTINUE_LINE_SIZED),
            })
        }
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

pub fn outline(bytes: &[u8]) -> Result<Outline, String> {
    let (_, events) = read(bytes)?;
    let mut outline = Outline::default();
    for event in events {
        match event? {
            Event::Frame {
                splats, sim_steps, ..
            } => {
                let activity = if splats.is_empty() {
                    Activity::Waiting
                } else {
                    Activity::Working
                };
                outline.push(activity, u64::from(sim_steps));
            }
            Event::Idle { sim_steps, count } => {
                outline.push(Activity::Waiting, u64::from(sim_steps) * u64::from(count));
            }
            Event::Op(Op::SetBrush(_) | Op::BackupWet | Op::SnapshotLineBase(_))
            | Event::Blob(_) => {}
            Event::Op(_) | Event::RasterizeLine { .. } | Event::WriteLine { .. } => {
                outline.mark_change();
            }
        }
    }
    Ok(outline)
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

    #[test]
    fn journal_from_before_mixing_params_keeps_its_mixing() {
        let before = SimParams {
            wet_paths: 0.0,
            damp_slow: 0.0,
            damp_seep: 0.0,
            ..SimParams::default()
        };
        let mut json = serde_json::to_value(header()).unwrap();
        for name in ["wet_paths", "damp_slow", "damp_seep"] {
            json["params"].as_object_mut().unwrap().remove(name);
        }
        let json = serde_json::to_vec(&json).unwrap();
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&(json.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&json);
        assert_eq!(read(&bytes).unwrap().0.params, before);

        let journal = Journal::new(&header());
        assert_eq!(
            read(&journal.to_bytes()).unwrap().0.params,
            SimParams::default()
        );
    }

    #[test]
    fn records_without_params_length_stay_readable_before_new_ones() {
        let recorded = SimParams {
            brush_radius: 30.0,
            wet_paths: 0.0,
            damp_slow: 0.0,
            damp_seep: 0.0,
            ..SimParams::default()
        };
        let raw = &bytemuck::bytes_of(&recorded)[..288];
        let mut bytes = Journal::new(&header()).to_bytes();
        let mut frame = 1u32.to_le_bytes().to_vec();
        frame.extend_from_slice(&[0, FLAG_PARAMS]);
        frame.extend_from_slice(&0.0f32.to_le_bytes());
        frame.extend_from_slice(raw);
        frame.extend_from_slice(&0u32.to_le_bytes());
        push_record(&mut bytes, TAG_FRAME, &frame);
        for tag in [TAG_RASTERIZE, TAG_CONTINUE_LINE] {
            let mut line = vec![LineLayer::Pencil.index() as u8];
            line.extend_from_slice(raw);
            line.extend_from_slice(&0u32.to_le_bytes());
            push_record(&mut bytes, tag, &line);
        }

        let mut journal = Journal::resume(bytes).unwrap();
        let blue = SimParams {
            pencil_blue: 1.0,
            pencil_opacity: 0.3,
            ..recorded
        };
        journal.frame(&blue, &[], 1, None, &BrushFrame::default());
        journal.rasterize_line(LineLayer::Pencil, &blue, &[]);

        let bytes = journal.to_bytes();
        let params: Vec<SimParams> = read(&bytes)
            .unwrap()
            .1
            .filter_map(|event| match event.unwrap() {
                Event::Frame { params, .. } => params,
                Event::RasterizeLine { params, .. } => Some(params),
                Event::Idle { .. } | Event::Op(_) | Event::Blob(_) | Event::WriteLine { .. } => {
                    None
                }
            })
            .collect();
        assert_eq!(params, [recorded, recorded, recorded, blue, blue]);
    }

    #[test]
    fn outline_waits_while_only_the_brush_is_prepared() {
        use timelapse::Pace;
        let params = SimParams::default();
        let splat = Splat::new([10.0, 20.0], [1.0, 0.0], 0.5);
        let idle = BrushFrame::default();
        let dip = BrushFrame {
            set: Some(BrushLoad::standard(2)),
            ..BrushFrame::default()
        };
        let secs = |change: Option<Op>| {
            let mut journal = Journal::new(&header());
            for _ in 0..600 {
                journal.frame(&params, &[splat], 1, None, &idle);
            }
            for wait in 0..4 {
                for _ in 0..3600 {
                    journal.frame(&params, &[], 1, None, &idle);
                }
                if wait < 3 {
                    journal.frame(&params, &[], 1, None, &dip);
                    if let Some(op) = &change {
                        journal.op(op);
                    }
                }
            }
            let outline = outline(&journal.to_bytes()).unwrap();
            assert_eq!(outline.steps(), journal.steps());
            outline.plan(Pace::Speed(2), true).video_secs()
        };
        let brush_only = secs(Some(Op::SetBrush(BrushLoad::standard(1))));
        assert_eq!(brush_only, 5 + 1 + 2);
        let split = Op::Layers(Vec::new());
        assert_eq!(secs(Some(split)), 5 + 2 + 2);
        assert_eq!(secs(None), brush_only);
    }

    #[test]
    #[expect(clippy::wildcard_enum_match_arm)]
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
            Some(LineLayer::Pen),
            &BrushFrame::default(),
        );
        let lines = vec![0.5f32; 64];
        journal.write_line(LineLayer::Pencil, &lines);
        journal.write_line(LineLayer::Pencil, &lines);
        journal.rasterize_line(LineLayer::Highlight, &changed, &[splat]);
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
                line_target: Some(LineLayer::Pen),
                brush_set: None,
                ..
            } if splats.len() == 2
        ));
        assert!(matches!(&events[4], Event::Blob(data) if *data == lines));
        assert!(matches!(
            events[5],
            Event::WriteLine {
                target: LineLayer::Pencil,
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
        assert_eq!(outline(&bytes).unwrap().steps(), 8);

        let mut resumed = Journal::resume(bytes).unwrap();
        assert_eq!(resumed.steps(), 8);
        resumed.write_line(LineLayer::Pen, &lines);
        let bytes = resumed.to_bytes();
        let last = read(&bytes).unwrap().1.last().unwrap().unwrap();
        assert!(matches!(last, Event::WriteLine { blob: 1, .. }));
    }

    #[test]
    fn continued_line_is_told_apart() {
        let mut journal = Journal::new(&header());
        let params = SimParams::default();
        journal.rasterize_line(LineLayer::Pen, &params, &[]);
        journal.continue_line(LineLayer::Pen, &params, &[]);
        let bytes = journal.to_bytes();
        let continued: Vec<bool> = read(&bytes)
            .unwrap()
            .1
            .map(|e| matches!(e, Ok(Event::RasterizeLine { continued, .. }) if continued))
            .collect();
        assert_eq!(continued, [false, true]);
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
