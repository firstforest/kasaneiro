//! かさねいろ本体。起動(main.rs)と、e2e テスト(tests/)がウィンドウなしで同じ部品を駆動するための入口。

pub use app::{APP_ID, capture};
pub use gpu::headless;
pub use store::{assets, usage};
pub use {app, gpu, video};
