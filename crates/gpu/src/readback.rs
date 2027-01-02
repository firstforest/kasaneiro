use std::sync::mpsc::{Receiver, channel};

type MapResult = Result<(), wgpu::BufferAsyncError>;
type Build<T> = Box<dyn FnOnce(Vec<Vec<u8>>) -> T>;

/// 要求した時点の中身が届く。その後にテクスチャを描き変えても、キャンバスを作り直しても変わらない
pub struct Readback<T> {
    device: wgpu::Device,
    buffers: Vec<wgpu::Buffer>,
    results: Receiver<MapResult>,
    arrived: usize,
    build: Option<Build<T>>,
}

impl<T: 'static> Readback<T> {
    /// `buffers` へのコピーは submit 済みであること
    pub(crate) fn begin(
        device: &wgpu::Device,
        buffers: Vec<wgpu::Buffer>,
        build: impl FnOnce(Vec<Vec<u8>>) -> T + 'static,
    ) -> Self {
        let (tx, results) = channel();
        for buffer in &buffers {
            let tx = tx.clone();
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    let _ = tx.send(result);
                });
        }
        Self {
            device: device.clone(),
            buffers,
            results,
            arrived: 0,
            build: Some(Box::new(build)),
        }
    }

    #[must_use]
    pub fn map<U: 'static>(mut self, f: impl FnOnce(T) -> U + 'static) -> Readback<U> {
        let build = self.build.take();
        Readback {
            device: self.device,
            buffers: self.buffers,
            results: self.results,
            arrived: self.arrived,
            build: build.map(|b| -> Build<U> { Box::new(move |blobs| f(b(blobs))) }),
        }
    }

    /// フレームごとに呼ぶ。Some を返した後は呼ばない
    pub fn poll(&mut self) -> Option<Result<T, String>> {
        if let Err(e) = self.device.poll(wgpu::PollType::Poll) {
            return Some(Err(wait_failed(&e)));
        }
        while let Ok(result) = self.results.try_recv() {
            if let Err(e) = result {
                return Some(Err(map_failed(&e)));
            }
            self.arrived += 1;
        }
        (self.arrived == self.buffers.len()).then(|| self.finish())
    }

    /// Web 版では待てないので Err になる
    pub fn wait(mut self) -> Result<T, String> {
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(|e| wait_failed(&e))?;
        while self.arrived < self.buffers.len() {
            crate::recv_mapped(&self.results)?.map_err(|e| map_failed(&e))?;
            self.arrived += 1;
        }
        self.finish()
    }

    fn finish(&mut self) -> Result<T, String> {
        let build = self.build.take().ok_or("読み戻しは受け取り済みです")?;
        let blobs = std::mem::take(&mut self.buffers)
            .into_iter()
            .map(|buffer| {
                let data = buffer.slice(..).get_mapped_range().to_vec();
                buffer.unmap();
                // ブラウザでは、消えるまで待つと動画の書き出しのように続けて読むときにメモリが足りなくなる
                buffer.destroy();
                data
            })
            .collect();
        Ok(build(blobs))
    }
}

fn wait_failed(e: &wgpu::PollError) -> String {
    format!("GPU の完了待ちに失敗: {e:?}")
}

fn map_failed(e: &wgpu::BufferAsyncError) -> String {
    format!("読み戻しバッファの map に失敗: {e:?}")
}
