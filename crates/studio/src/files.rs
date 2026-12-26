use crate::Studio;
use gpu::{Readback, ViewUniform};
use journal::Journal;
use work::WorkFile;

impl Studio {
    pub fn begin_export_work(&self) -> Readback<WorkFile> {
        let canvas = self.canvas.read().unwrap();
        let (spec, layers) = (canvas.spec(), canvas.layers().clone());
        let (params, palette) = (self.params, self.palette.clone());
        canvas.begin_export_state().map(move |textures| WorkFile {
            canvas: spec,
            params,
            palette,
            layers,
            textures,
        })
    }

    pub fn import_work(&mut self, file: WorkFile) -> Result<(), String> {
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

    /// レンダ格子の解像度で、表示の拡大・回転は入れない
    pub fn begin_export_image(&self) -> Result<Readback<Vec<u8>>, String> {
        let canvas = self.canvas.read().unwrap();
        canvas.begin_export_image(&ViewUniform::default())
    }

    /// シミュ格子の解像度で、表示の拡大・回転は入れない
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

    pub fn journal_steps(&self) -> Option<u64> {
        self.canvas.read().unwrap().journal_steps()
    }

    pub fn start_journal(&mut self, from_work: bool) {
        let brush = self.sync_brush();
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
