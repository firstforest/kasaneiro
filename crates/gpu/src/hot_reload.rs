//! WGSL ホットリロードのファイル監視。

/// WGSL をバイナリに埋め込んだ配布ビルドか(このときディスクの .wgsl は読まず、ホットリロードもしない)
pub const EMBEDDED_SHADERS: bool = cfg!(any(feature = "embed-assets", target_arch = "wasm32"));

#[cfg(not(target_arch = "wasm32"))]
pub use native::ShaderWatcher;
#[cfg(target_arch = "wasm32")]
pub use web::ShaderWatcher;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::EMBEDDED_SHADERS;
    use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
    use std::path::Path;
    use std::sync::mpsc::{Receiver, channel};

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

/// ブラウザにはファイル監視が無いので、何も拾わない
#[cfg(target_arch = "wasm32")]
mod web {
    use std::path::Path;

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
