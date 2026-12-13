//! かさねいろ本体のライブラリ部。e2e テスト(tests/)も同じモジュールをウィンドウなしで駆動する。

/// eframe のアプリ ID(保存先のフォルダ名にもなる)
pub const APP_ID: &str = "kasaneiro";

pub mod app;
pub mod assets;
pub mod capture;
pub mod export;
pub mod gpu;
pub mod headless;
mod input;
mod mixpad_store;
mod palette_store;
mod pigment_store;
mod preset;
pub mod replay;
pub mod video;
mod work;
