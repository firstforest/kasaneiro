//! 書き出し画像(PNG)のファイル化。画素は [`crate::gpu::GpuCanvas::export_image`] が読み戻した
//! レンダ格子の RGBA8 で、ここは印刷の解像度(pHYs)を添えて PNG に書くだけを受け持つ。
//! 解像度はキャンバスの仕様が判のある選択肢に一致するときだけ書く
//! ([`paint_core::sim::print_pixels_per_meter`])。

use std::io::BufWriter;
use std::path::Path;

/// RGBA8(行連続、`width`×`height`)を PNG として書く。`pixels_per_meter` があれば pHYs に
/// 1 メートルあたりの画素数(両軸共通)として書く(印刷時の dpi = これ × 0.0254)
pub fn save_png(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
    pixels_per_meter: Option<u32>,
) -> Result<(), String> {
    let fail = |e: &dyn std::fmt::Display| format!("{} に書けません: {e}", path.display());
    let file = std::fs::File::create(path).map_err(|e| fail(&e))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_pixel_dims(pixels_per_meter.map(|ppm| png::PixelDimensions {
        xppu: ppm,
        yppu: ppm,
        unit: png::Unit::Meter,
    }));
    let mut writer = encoder.write_header().map_err(|e| fail(&e))?;
    writer.write_image_data(rgba).map_err(|e| fail(&e))?;
    writer.finish().map_err(|e| fail(&e))
}
