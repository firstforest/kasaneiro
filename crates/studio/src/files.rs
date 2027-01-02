use crate::Studio;
use gpu::{Readback, ViewUniform, wgpu};
use journal::Journal;
use work::{WorkFile, WorkHead};

/// 数百 MB の絵を、画面を止めずに少しずつ書き出すための、GPU に置いたままの写し
pub struct WorkCopy {
    pub head: WorkHead,
    /// 作品ファイルのブロブの順
    pub blobs: Vec<wgpu::Buffer>,
    pub journal: Option<Vec<u8>>,
}

impl Studio {
    pub fn copy_work(&self) -> WorkCopy {
        let canvas = self.canvas.read().unwrap();
        WorkCopy {
            head: WorkHead {
                canvas: canvas.spec(),
                params: self.params,
                palette: self.palette.clone(),
                layers: canvas.layers().clone(),
            },
            blobs: canvas.copy_state(),
            journal: canvas.journal_bytes().filter(|j| starts_blank(j)),
        }
    }

    pub fn work_bytes(&self) -> usize {
        work::blob_bytes(&self.spec, self.canvas.read().unwrap().layers())
    }

    pub fn begin_export_work(&self) -> Readback<WorkFile> {
        let canvas = self.canvas.read().unwrap();
        let (spec, layers) = (canvas.spec(), canvas.layers().clone());
        let (params, palette) = (self.params, self.palette.clone());
        let journal = canvas.journal_bytes().filter(|j| starts_blank(j));
        canvas.begin_export_state().map(move |textures| WorkFile {
            canvas: spec,
            params,
            palette,
            layers,
            textures,
            journal,
        })
    }

    pub fn import_work(&mut self, file: WorkFile) -> Result<(), String> {
        self.stop_fast_forward();
        if file.canvas != self.spec {
            self.recreate_canvas(file.canvas);
        }
        self.canvas
            .write()
            .unwrap()
            .import_state(&file.textures, file.layers)?;
        self.cues.ink().forget();
        self.params = file.params;
        self.set_palette(file.palette);
        self.history.reset_with_base(file.textures.lines);
        self.selection = None;
        self.painting = false;
        self.leave_missing_layer();
        Ok(())
    }

    pub fn begin_export_image(&self) -> Result<Readback<Vec<u8>>, String> {
        let canvas = self.canvas.read().unwrap();
        canvas.begin_export_image(&ViewUniform::default())
    }

    pub fn snapshot(&self) -> Result<Vec<u8>, String> {
        let canvas = self.canvas.read().unwrap();
        canvas.snapshot(&ViewUniform::default())
    }

    pub fn export_mixpad(&self) -> Result<[Vec<f32>; 3], String> {
        self.mixpad.read().unwrap().export_wet()
    }

    pub fn import_mixpad(&mut self, wet: &[Vec<f32>; 3]) -> Result<(), String> {
        self.mixpad.write().unwrap().import_wet(wet)
    }

    pub fn journal_bytes(&self) -> Option<Vec<u8>> {
        self.canvas.read().unwrap().journal_bytes()
    }

    pub fn start_journal(&mut self, from_work: bool) {
        // Web 版の `sync_brush` は数フレーム遅れの中身を返すので、筆も記録と同じ中身にそろえる
        let brush = self.sync_brush();
        self.set_brush(brush);
        let mut canvas = self.canvas.write().unwrap();
        canvas.start_journal(&self.palette, brush, from_work);
        self.mixpad_changed_brush = false;
    }

    pub fn resume_journal(&mut self, journal: Journal) {
        self.canvas.write().unwrap().set_journal(Some(journal));
        self.mixpad_changed_brush = false;
        self.apply_palette();
        let brush = self.sync_brush();
        self.set_brush(brush);
    }

    pub fn stop_journal(&mut self) {
        self.canvas.write().unwrap().set_journal(None);
    }
}

/// 起点の作品ファイルが要る記録は、作品ファイルに入れても1つでは流し直せない
fn starts_blank(journal: &[u8]) -> bool {
    journal::read(journal).is_ok_and(|(header, _)| !header.base)
}
