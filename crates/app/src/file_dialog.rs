use eframe::egui;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Work,
    Image,
    Video,
}

impl FileKind {
    const ALL: [FileKind; 3] = [FileKind::Work, FileKind::Image, FileKind::Video];

    pub fn ext(self) -> &'static str {
        match self {
            FileKind::Work => work::EXT,
            FileKind::Image => "png",
            FileKind::Video => "mp4",
        }
    }

    fn label(self) -> &'static str {
        match self {
            FileKind::Work => "かさねいろの作品",
            FileKind::Image => "PNG 画像",
            FileKind::Video => "MP4 動画",
        }
    }

    fn default_folder(self) -> PathBuf {
        match self {
            FileKind::Work => store::works::works_dir(),
            FileKind::Image => store::assets::base_dir().join("snapshots"),
            FileKind::Video => video::videos_dir(),
        }
    }

    fn storage_key(self) -> &'static str {
        match self {
            FileKind::Work => "work_folder",
            FileKind::Image => "image_folder",
            FileKind::Video => "video_folder",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Open,
    Save,
}

#[derive(Clone, Debug)]
pub struct FileQuestion {
    pub purpose: Purpose,
    pub kind: FileKind,
    pub folder: PathBuf,
    pub file_name: String,
}

/// 取り消したら None
pub type Answer = Pin<Box<dyn Future<Output = Option<PathBuf>>>>;

pub trait AskFile {
    fn ask(&mut self, question: &FileQuestion, window: &eframe::Frame) -> Answer;
}

struct SystemDialog;

impl AskFile for SystemDialog {
    fn ask(&mut self, question: &FileQuestion, window: &eframe::Frame) -> Answer {
        let dialog = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .set_directory(&question.folder)
            .add_filter(question.kind.label(), &[question.kind.ext()]);
        match question.purpose {
            Purpose::Open => {
                let picked = dialog.pick_file();
                Box::pin(async { Some(picked.await?.path().to_owned()) })
            }
            Purpose::Save => {
                let picked = dialog.set_file_name(&question.file_name).save_file();
                Box::pin(async { Some(picked.await?.path().to_owned()) })
            }
        }
    }
}

pub(crate) struct FileDialog {
    system: Box<dyn AskFile>,
    chosen_folders: Vec<(FileKind, PathBuf)>,
    asked: Option<FileQuestion>,
    waiting: Option<(FileQuestion, Answer)>,
}

impl FileDialog {
    pub(crate) fn new(storage: Option<&dyn eframe::Storage>) -> Self {
        let folder = |kind: FileKind| storage?.get_string(kind.storage_key());
        Self {
            system: Box::new(SystemDialog),
            chosen_folders: FileKind::ALL
                .into_iter()
                .filter_map(|kind| Some((kind, PathBuf::from(folder(kind)?))))
                .collect(),
            asked: None,
            waiting: None,
        }
    }

    pub(crate) fn replace_system(&mut self, system: Box<dyn AskFile>) {
        self.system = system;
    }

    pub(crate) fn save_folders(&self, storage: &mut dyn eframe::Storage) {
        for (kind, folder) in &self.chosen_folders {
            if let Some(folder) = folder.to_str() {
                storage.set_string(kind.storage_key(), folder.to_owned());
            }
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.asked.is_some() || self.waiting.is_some()
    }

    pub(crate) fn ask_open(&mut self, kind: FileKind, near: Option<&Path>) {
        self.ask(Purpose::Open, kind, near, String::new());
    }

    pub(crate) fn ask_save(&mut self, kind: FileKind, near: Option<&Path>, file_name: String) {
        self.ask(Purpose::Save, kind, near, file_name);
    }

    fn ask(&mut self, purpose: Purpose, kind: FileKind, near: Option<&Path>, file_name: String) {
        if self.is_open() {
            return;
        }
        self.asked = Some(FileQuestion {
            purpose,
            kind,
            folder: self.starting_folder(kind, near.and_then(Path::parent)),
            file_name,
        });
    }

    fn starting_folder(&self, kind: FileKind, near: Option<&Path>) -> PathBuf {
        let chosen = self.chosen_folders.iter().find(|(k, _)| *k == kind);
        let folder = near
            .filter(|folder| folder.is_dir())
            .or(chosen.map(|(_, folder)| folder.as_path()))
            .filter(|folder| folder.is_dir());
        let folder = folder.map_or_else(
            || {
                let folder = kind.default_folder();
                if let Err(e) = std::fs::create_dir_all(&folder) {
                    log::warn!("{} を作れません: {e}", folder.display());
                }
                folder
            },
            Path::to_owned,
        );
        // Windows のダイアログは `..` や `/` の混ざったパスを開けない
        store::assets::real_dir(&folder)
    }

    pub(crate) fn poll(&mut self, window: &eframe::Frame) -> Option<(FileQuestion, PathBuf)> {
        if let Some(question) = self.asked.take() {
            let answer = self.system.ask(&question, window);
            self.waiting = Some((question, answer));
        }
        let (_, answer) = self.waiting.as_mut()?;
        let Poll::Ready(path) = answer
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        else {
            return None;
        };
        let (question, _) = self.waiting.take()?;
        let path = path?;
        if let Some(folder) = path.parent() {
            self.chosen_folders
                .retain(|(kind, _)| *kind != question.kind);
            self.chosen_folders.push((question.kind, folder.to_owned()));
        }
        Some((question, path))
    }

    pub(crate) fn block_ui_while_open(&self, ui: &mut egui::Ui) {
        if self.is_open() {
            ui.disable();
        }
    }
}

pub(crate) fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|x| x.eq_ignore_ascii_case(ext))
}

pub(crate) fn append_ext(path: &Path, ext: &str) -> PathBuf {
    let mut path = path.as_os_str().to_owned();
    path.push(".");
    path.push(ext);
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_is_appended_to_dotted_names() {
        assert!(has_ext(Path::new("絵.KASANE"), "kasane"));
        assert!(!has_ext(Path::new("夕焼け.v2"), "kasane"));
        assert_eq!(
            append_ext(Path::new("夕焼け.v2"), "kasane"),
            Path::new("夕焼け.v2.kasane")
        );
    }

    #[test]
    fn dialog_starts_near_open_file_then_last_folder_then_default() {
        let mut dialog = FileDialog::new(None);
        let near = std::env::temp_dir().join(format!("kasaneiro-near-{}", std::process::id()));
        let last = std::env::temp_dir().join(format!("kasaneiro-last-{}", std::process::id()));
        for dir in [&near, &last] {
            std::fs::create_dir_all(dir).unwrap();
        }
        dialog.chosen_folders = vec![(FileKind::Work, last.clone())];
        let start = |near| dialog.starting_folder(FileKind::Work, near);
        assert_eq!(start(Some(near.as_path())), store::assets::real_dir(&near));
        assert_eq!(start(None), store::assets::real_dir(&last));
        assert_eq!(
            start(Some(Path::new("/無いフォルダ"))),
            store::assets::real_dir(&last)
        );
        for dir in [&near, &last] {
            std::fs::remove_dir_all(dir).unwrap();
        }
        assert_eq!(
            dialog.starting_folder(FileKind::Work, None),
            store::assets::real_dir(&store::works::works_dir())
        );
    }
}
