use std::path::PathBuf;

pub(crate) fn screenshots_dir() -> PathBuf {
    store::assets::base_dir().join("screenshots")
}

/// アプリ自身が書く `ui-latest.png` と違う名前にする(保存が再撮影を呼ぶループにならないように)
#[cfg(not(target_arch = "wasm32"))]
const SHOT_REQUEST_FILE: &str = "request-shot";

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::ScreenshotWatcher;
#[cfg(target_arch = "wasm32")]
pub(crate) use web::ScreenshotWatcher;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::SHOT_REQUEST_FILE;
    use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
    use std::path::Path;
    use std::sync::mpsc::{Receiver, channel};

    pub(crate) struct ScreenshotWatcher {
        // drop すると監視が止まる
        _watcher: Option<RecommendedWatcher>,
        rx: Option<Receiver<notify::Result<notify::Event>>>,
    }

    impl ScreenshotWatcher {
        pub(crate) fn new(dir: &Path) -> Self {
            // 監視対象ディレクトリが無いと watch が失敗するので先に作る
            if let Err(e) = std::fs::create_dir_all(dir) {
                log::warn!(
                    "スクショ監視ディレクトリを作れません({}): {e}",
                    dir.display()
                );
            }
            let (tx, rx) = channel();
            let watcher = notify::recommended_watcher(tx).and_then(|mut w| {
                w.watch(dir, RecursiveMode::NonRecursive)?;
                Ok(w)
            });
            match watcher {
                Ok(w) => Self {
                    _watcher: Some(w),
                    rx: Some(rx),
                },
                Err(e) => {
                    log::warn!("スクショ監視の初期化に失敗({}): {e}", dir.display());
                    Self {
                        _watcher: None,
                        rx: None,
                    }
                }
            }
        }

        /// 応答としてトリガーを消しても再発火しないよう、削除イベントは無視する
        pub(crate) fn take_request(&mut self) -> bool {
            let Some(rx) = &self.rx else {
                return false;
            };
            let mut requested = false;
            while let Ok(event) = rx.try_recv() {
                if let Ok(event) = event
                    && matches!(
                        event.kind,
                        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Any
                    )
                    && event
                        .paths
                        .iter()
                        .any(|p| p.file_name().is_some_and(|n| n == SHOT_REQUEST_FILE))
                {
                    requested = true;
                }
            }
            requested
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::path::Path;

    pub(crate) struct ScreenshotWatcher;

    impl ScreenshotWatcher {
        pub(crate) fn new(_dir: &Path) -> Self {
            Self
        }

        pub(crate) fn take_request(&mut self) -> bool {
            false
        }
    }
}
