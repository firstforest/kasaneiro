//! 中身の正典は GPU の `state` バッファ。CPU の `mirror` は数フレーム遅れるので、
//! 編集する前や記録に残すときは [`GpuBrush::sync`] で最新を待つ

use ::brush::load::BrushLoad;
use gpu_wire::BrushState;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const MAP_PENDING: u8 = 0;
const MAP_OK: u8 = 1;
const MAP_FAILED: u8 = 2;

/// BrushFlow(atomic<i32> × 5)のバイト数
const FLOW_SIZE: u64 = 5 * 4;

pub(crate) struct GpuBrush {
    pub(super) state: wgpu::Buffer,
    pub(super) flow: wgpu::Buffer,
    staging: wgpu::Buffer,
    /// 中身を書き換えうる操作(set・brush.wgsl)を積むたびに 1 進める
    version: u64,
    mirror: BrushLoad,
    mirror_version: u64,
    copied: Option<u64>,
    mapping: Option<(u64, Arc<AtomicU8>)>,
    /// 別のキャンバスと `state` を共有している側(混色皿)は false
    readback: bool,
}

impl GpuBrush {
    pub(super) fn new(device: &wgpu::Device, shared: Option<wgpu::Buffer>, readback: bool) -> Self {
        let state = shared.unwrap_or_else(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("brush_state"),
                size: std::mem::size_of::<BrushState>() as u64,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        });
        let flow = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("brush_flow"),
            size: FLOW_SIZE,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("brush_readback"),
            size: std::mem::size_of::<BrushState>() as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self {
            state,
            flow,
            staging,
            version: 0,
            mirror: BrushLoad::empty(),
            mirror_version: 0,
            copied: None,
            mapping: None,
            readback,
        }
    }

    pub(super) fn set(&mut self, queue: &wgpu::Queue, load: BrushLoad) {
        queue.write_buffer(&self.state, 0, bytemuck::bytes_of(&BrushState::from(load)));
        self.version += 1;
        self.mirror = load;
        self.mirror_version = self.version;
    }

    pub(super) fn touched(&mut self) {
        self.version += 1;
    }

    /// フレームの compute を積んだ最後に呼ぶ
    pub(super) fn encode_readback(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if self.readback
            && self.mirror_version < self.version
            && self.copied.is_none()
            && self.mapping.is_none()
        {
            encoder.copy_buffer_to_buffer(&self.state, 0, &self.staging, 0, self.staging.size());
            self.copied = Some(self.version);
        }
    }

    /// コピーを積んだコマンドが submit 済みのときに呼ぶ(次のフレームを積む前)
    pub(super) fn poll(&mut self, device: &wgpu::Device, wait: bool) -> Result<(), String> {
        if let Some(version) = self.copied.take() {
            let flag = Arc::new(AtomicU8::new(MAP_PENDING));
            let done = flag.clone();
            self.staging
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    let state = if result.is_ok() { MAP_OK } else { MAP_FAILED };
                    done.store(state, Ordering::Release);
                });
            self.mapping = Some((version, flag));
        }
        let Some((version, flag)) = self.mapping.clone() else {
            return Ok(());
        };
        let poll = if wait {
            wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            }
        } else {
            wgpu::PollType::Poll
        };
        device
            .poll(poll)
            .map_err(|e| format!("GPU の完了待ちに失敗: {e:?}"))?;
        match flag.load(Ordering::Acquire) {
            MAP_PENDING => Ok(()),
            MAP_OK => {
                let state: BrushState =
                    bytemuck::pod_read_unaligned(&self.staging.slice(..).get_mapped_range()[..]);
                self.staging.unmap();
                if version > self.mirror_version {
                    self.mirror = state.into();
                    self.mirror_version = version;
                }
                self.mapping = None;
                Ok(())
            }
            _ => {
                self.mapping = None;
                Err("筆の中身の読み戻しに失敗しました".to_owned())
            }
        }
    }

    pub(crate) fn mirror(&self) -> BrushLoad {
        self.mirror
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn sync(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<BrushLoad, String> {
        while self.copied.is_some() || self.mapping.is_some() {
            self.poll(device, true)?;
        }
        if self.mirror_version < self.version {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("brush_sync"),
            });
            self.encode_readback(&mut encoder);
            queue.submit([encoder.finish()]);
            while self.copied.is_some() || self.mapping.is_some() {
                self.poll(device, true)?;
            }
        }
        Ok(self.mirror)
    }

    /// ブラウザでは map_async がイベントループに戻るまで解決しないので、届いている最新の中身を返す
    #[cfg(target_arch = "wasm32")]
    pub(super) fn sync(
        &mut self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
    ) -> Result<BrushLoad, String> {
        self.poll(device, false)?;
        Ok(self.mirror)
    }
}
