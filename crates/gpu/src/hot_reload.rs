//! WGSL ホットリロードとスクショ撮影トリガーのファイル監視。

use std::path::PathBuf;

/// WGSL をバイナリに埋め込んだ配布ビルドか(このときディスクの .wgsl は読まず、ホットリロードもしない)
pub const EMBEDDED_SHADERS: bool = cfg!(any(feature = "embed-assets", target_arch = "wasm32"));

pub fn shader_dir() -> PathBuf {
    store::assets::asset_dir("shaders")
}

pub fn screenshots_dir() -> PathBuf {
    store::assets::base_dir().join("screenshots")
}

/// 外部(AI の Bash)から撮影を指示するトリガーファイル名(screenshots/ 直下)。
/// アプリ自身が書く `ui-latest.png` は名前が違うので、保存が再撮影を呼ぶループにはならない。
pub const SHOT_REQUEST_FILE: &str = "request-shot";

#[cfg(not(target_arch = "wasm32"))]
pub use native::{ScreenshotWatcher, ShaderWatcher};
#[cfg(target_arch = "wasm32")]
pub use web::{ScreenshotWatcher, ShaderWatcher};

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::{EMBEDDED_SHADERS, SHOT_REQUEST_FILE};
    use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
    use std::path::Path;
    use std::sync::mpsc::{Receiver, channel};

    pub struct ScreenshotWatcher {
        // 監視を生かし続けるため保持する(drop すると監視が止まる)
        _watcher: Option<RecommendedWatcher>,
        rx: Option<Receiver<notify::Result<notify::Event>>>,
    }

    impl ScreenshotWatcher {
        /// 失敗してもアプリは起動させる(ボタンからの撮影は別経路で常に効く)
        pub fn new(dir: &Path) -> Self {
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

        /// 削除イベントは無視する(応答としてトリガーを消しても再発火しないよう)
        pub fn take_request(&mut self) -> bool {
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

    pub struct ShaderWatcher {
        // 監視を生かし続けるため保持する(drop すると監視が止まる)
        _watcher: Option<RecommendedWatcher>,
        rx: Option<Receiver<notify::Result<notify::Event>>>,
    }

    impl ShaderWatcher {
        /// 監視の初期化に失敗してもアプリは起動させる(ホットリロードが効かないだけ)。
        pub fn new(dir: &Path) -> Self {
            // embed-assets ではディスク上の .wgsl を使わないので監視しない
            // (編集が反映されないのに再ビルドだけ走る、という誤解を防ぐ)
            if EMBEDDED_SHADERS {
                return Self {
                    _watcher: None,
                    rx: None,
                };
            }
            let (tx, rx) = channel();
            let watcher = notify::recommended_watcher(tx).and_then(|mut w| {
                w.watch(dir, RecursiveMode::Recursive)?;
                Ok(w)
            });
            match watcher {
                Ok(w) => Self {
                    _watcher: Some(w),
                    rx: Some(rx),
                },
                Err(e) => {
                    log::warn!("シェーダー監視の初期化に失敗({}): {e}", dir.display());
                    Self {
                        _watcher: None,
                        rx: None,
                    }
                }
            }
        }

        /// 再ビルド自体が .wgsl を読むので、アクセス系イベントは拾わない(拾うと再ビルドが連鎖する)
        pub fn take_dirty(&mut self) -> bool {
            let Some(rx) = &self.rx else {
                return false;
            };
            let mut dirty = false;
            while let Ok(event) = rx.try_recv() {
                if let Ok(event) = event
                    && matches!(
                        event.kind,
                        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Any
                    )
                    && event
                        .paths
                        .iter()
                        .any(|p| p.extension().is_some_and(|ext| ext == "wgsl"))
                {
                    dirty = true;
                }
            }
            dirty
        }
    }
}

/// ブラウザにはファイル監視が無いので、どちらも何も拾わない
#[cfg(target_arch = "wasm32")]
mod web {
    use std::path::Path;

    pub struct ScreenshotWatcher;

    impl ScreenshotWatcher {
        pub fn new(_dir: &Path) -> Self {
            Self
        }

        pub fn take_request(&mut self) -> bool {
            false
        }
    }

    pub struct ShaderWatcher;

    impl ShaderWatcher {
        pub fn new(_dir: &Path) -> Self {
            Self
        }

        pub fn take_dirty(&mut self) -> bool {
            false
        }
    }
}
