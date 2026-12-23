use music::MusicSettings;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// 保存の途中で読まないよう、変わってからこの時間だけ待つ
const SETTLE: Duration = Duration::from_millis(80);

pub(crate) struct SettingsFile {
    path: PathBuf,
    /// 監視を生かし続けるため保持する
    _watcher: Option<RecommendedWatcher>,
    rx: Receiver<notify::Result<notify::Event>>,
    changed: Option<Instant>,
    last: Option<Vec<u8>>,
}

impl SettingsFile {
    /// `name` は assets/music/ の名前
    pub(crate) fn open(name: &str) -> Result<Self, String> {
        let dir = store::assets::asset_dir("music");
        let file = format!("{}.json", store::assets::sanitize_name(name)?);
        Ok(Self::watch(dir.join(file)))
    }

    fn watch(path: PathBuf) -> Self {
        let (tx, rx) = channel();
        let dir = path.parent().unwrap_or(Path::new("."));
        let watcher = notify::recommended_watcher(tx).and_then(|mut w| {
            w.watch(dir, RecursiveMode::NonRecursive)?;
            Ok(w)
        });
        if let Err(e) = &watcher {
            log::warn!("設定の変更を見張れません({}): {e}", dir.display());
        }
        Self {
            path,
            _watcher: watcher.ok(),
            rx,
            changed: None,
            last: None,
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn load(&mut self) -> Result<MusicSettings, String> {
        let bad = |e: &dyn std::fmt::Display| format!("{} を読めません: {e}", self.path.display());
        let bytes = std::fs::read(&self.path).map_err(|e| bad(&e))?;
        let parsed = serde_json::from_slice::<MusicSettings>(&bytes)
            .map_err(|e| bad(&e))
            .and_then(|s| match s.unknown_chord() {
                Some(name) => Err(bad(&format!("和音 {name} が chords にありません"))),
                None => Ok(s),
            });
        self.last = Some(bytes);
        parsed
    }

    /// 中身が変わっていれば読み直した結果
    pub(crate) fn poll(&mut self) -> Option<Result<MusicSettings, String>> {
        let name = self.path.file_name();
        for event in self.rx.try_iter().flatten() {
            if event.paths.iter().any(|p| p.file_name() == name) {
                self.changed = Some(Instant::now());
            }
        }
        if self.changed?.elapsed() < SETTLE {
            return None;
        }
        self.changed = None;
        let before = self.last.take();
        let loaded = self.load();
        (self.last != before).then_some(loaded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_default_matches_code() {
        let settings = SettingsFile::open("default").unwrap().load().unwrap();
        assert_eq!(settings, MusicSettings::default());
    }

    #[test]
    fn every_bundled_setting_is_readable() {
        for name in store::assets::json_list(&store::assets::asset_dir("music")) {
            SettingsFile::open(&name).unwrap().load().unwrap();
        }
    }
}
