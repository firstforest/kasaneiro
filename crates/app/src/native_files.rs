use crate::file_dialog::{AskFile, FileKind, FileQuestion, Purpose, append_ext, has_ext};
use crate::{FileModal, PaintApp};
use std::path::{Path, PathBuf};
use store::backup;

impl PaintApp {
    pub fn with_file_dialog(mut self, system: Box<dyn AskFile>) -> Self {
        self.file_dialog.replace_system(system);
        self
    }

    pub(crate) fn ask_open_work(&mut self) {
        let near = self.studio.document().suggested_save_file();
        self.file_dialog.ask_open(FileKind::Work, near);
    }

    pub(crate) fn ask_save_work(&mut self) {
        let suggested = self.studio.document().suggested_save_file();
        let file_name = match suggested.and_then(Path::file_name) {
            Some(name) => name.to_string_lossy().into_owned(),
            None => format!("{}.{}", backup::UNTITLED, work::EXT),
        };
        self.file_dialog
            .ask_save(FileKind::Work, suggested, file_name);
    }

    pub(crate) fn ask_save_image(&mut self) {
        let file_name = self.snapshot_name();
        self.file_dialog.ask_save(FileKind::Image, None, file_name);
    }

    pub(crate) fn ask_save_timelapse(&mut self) {
        let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let file_name = format!("{stamp}_{}_制作過程.mp4", self.picture_name());
        self.file_dialog.ask_save(FileKind::Video, None, file_name);
    }

    pub(crate) fn poll_files(&mut self, window: &eframe::Frame) {
        let Some((FileQuestion { purpose, kind, .. }, path)) = self.file_dialog.poll(window) else {
            return;
        };
        match purpose {
            Purpose::Open if self.studio.has_picture() => {
                self.opening = Some(path);
                self.file_modal = Some(FileModal::WorkLoad);
            }
            Purpose::Open => self.open_work(&path),
            Purpose::Save if has_ext(&path, kind.ext()) => self.save_file(kind, &path),
            Purpose::Save => {
                let path = append_ext(&path, kind.ext());
                // ダイアログが上書きを確かめたのは、拡張子を足す前の名前
                if path.exists() {
                    self.overwriting = Some((kind, path));
                    self.file_modal = Some(FileModal::FileOverwrite);
                } else {
                    self.save_file(kind, &path);
                }
            }
        }
    }

    pub(crate) fn save_file(&mut self, kind: FileKind, path: &Path) {
        match kind {
            FileKind::Work => self.save_work(path),
            FileKind::Image => {
                let result = self.write_image(path);
                self.show_saved(path, result);
            }
            FileKind::Video => self.start_timelapse_export(path.to_owned()),
        }
    }

    fn show_saved(&mut self, path: &Path, result: Result<(), String>) {
        match result {
            Ok(()) => self.status_msg = Some(format!("保存: {}", path.display())),
            Err(e) => self.show_file_error(format!("保存に失敗: {e}")),
        }
    }

    pub(crate) fn save_work(&mut self, path: &Path) {
        let result = self.write_work(path);
        self.show_saved(path, result);
    }

    fn write_work(&mut self, path: &Path) -> Result<(), String> {
        if backup::is_in_backup_dir(path) {
            return Err("自動バックアップのフォルダには保存できません".to_owned());
        }
        let work = self.export_work()?;
        let journal = if work.journal.is_some() {
            None
        } else {
            self.studio.journal_bytes()
        };
        // 起点が上書き前の作品そのもののことがあるので、作品ファイルを上書きする前に取っておく
        let base_kept = match self.journal_base.clone() {
            // keep_base が未保存の起点を作品の名前の起点へ置き換える(前の起点はそこで片付く)
            Some(base) => store::journals::keep_base(path, &base)
                .map(|kept| self.journal_base = Some(kept))
                .map_err(|e| log::warn!("制作過程の記録の起点を残せません: {e}"))
                .is_ok(),
            None => true,
        };
        store::works::save(path, &work)?;
        if let Some(journal) = journal.filter(|_| base_kept)
            && let Err(e) = store::journals::save(path, &journal)
        {
            log::warn!("制作過程の記録を保存できません: {e}");
        }
        self.studio.document_mut().saved_as(path);
        Ok(())
    }

    fn write_image(&mut self, path: &Path) -> Result<(), String> {
        let data = self.studio.begin_export_image()?.wait()?;
        let spec = self.studio.canvas_spec();
        store::export::save_png(
            path,
            spec.render_width,
            spec.render_height,
            &data,
            canvas::print_pixels_per_meter(&spec),
        )
    }

    pub(crate) fn open_work(&mut self, path: &Path) {
        // 開いている作品にすると、次の自動バックアップで消えるファイルへ上書き保存してしまう
        if let Some(backup) = backup::find(path) {
            self.restore_backup(&backup);
            return;
        }
        match store::works::load(path) {
            Ok(file) => self.show_work(path, file),
            Err(e) => self.show_file_error(e),
        }
    }

    fn start_timelapse_export(&mut self, path: PathBuf) {
        let Some(journal) = self.studio.journal_bytes() else {
            self.status_msg = Some("制作過程の記録がありません".to_owned());
            return;
        };
        self.watch_video_export(video::VideoJob::spawn_journal(
            self.render_state.device.clone(),
            self.render_state.queue.clone(),
            self.render_state.target_format,
            journal,
            self.journal_base.clone(),
            self.timelapse.settings,
            path,
        ));
    }
}
