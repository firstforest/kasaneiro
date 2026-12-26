//! 筆: 筆の一押し([`Splat`])、ストロークから splat 列への変換、筆の中身([`load::BrushLoad`])。

pub mod load;
mod splat;
mod stroke;

pub use splat::Splat;
pub use stroke::{LineSmoother, StrokeState, WetStroke};
