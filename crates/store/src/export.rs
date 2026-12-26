//! 書き出し画像(PNG)のファイル化。

use std::io::{BufWriter, Write};
use std::path::Path;

/// [`write_png`] でファイルへ書く
pub fn save_png(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
    pixels_per_meter: Option<u32>,
) -> Result<(), String> {
    let fail = |e: &dyn std::fmt::Display| format!("{} に書けません: {e}", path.display());
    let file = std::fs::File::create(path).map_err(|e| fail(&e))?;
    write_png(BufWriter::new(file), width, height, rgba, pixels_per_meter).map_err(|e| fail(&e))
}

/// RGBA8(行連続)を PNG として書く。`pixels_per_meter` は pHYs に両軸共通で書く(dpi = これ × 0.0254)
pub fn write_png(
    out: impl Write,
    width: u32,
    height: u32,
    rgba: &[u8],
    pixels_per_meter: Option<u32>,
) -> Result<(), String> {
    let mut encoder = png::Encoder::new(out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_pixel_dims(pixels_per_meter.map(|ppm| png::PixelDimensions {
        xppu: ppm,
        yppu: ppm,
        unit: png::Unit::Meter,
    }));
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())
}
