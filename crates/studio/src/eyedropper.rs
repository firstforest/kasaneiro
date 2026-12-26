use crate::{Studio, Surface};
use ::brush::load::TAKE_DOSE;
use gpu::ViewUniform;
use usage::Refusal;

/// 紙の斑・粒状感で1テクセルの比が揺れるのをならす
const SAMPLE_RADIUS: u32 = 3;
/// 1テクセルあたりの顔料の合計。被覆率 1−exp(−総濃度) で 0.5% 程度
const MIN_PIGMENT: f32 = 0.005;
/// これ未満の割合の色は、筆の色見本に余計な色が出ないように落とす
const MIN_SHARE: f32 = 0.02;

impl Studio {
    /// 乾いた層は、乾かした時点のパレットの色で今の4スロットへ写せないので拾わない。
    /// `replace` なら筆の顔料を捨ててから取る
    pub fn pick_to_brush(&mut self, surface: Surface, [x, y]: [f32; 2], replace: bool) {
        let spec = self.surface(surface).read().unwrap().spec();
        if !(0.0..spec.width as f32).contains(&x) || !(0.0..spec.height as f32).contains(&y) {
            return;
        }
        let sample = self.surface(surface).read().unwrap().read_wet_sample(
            x as u32,
            y as u32,
            SAMPLE_RADIUS,
        );
        let sample = match sample {
            Ok(sample) => sample,
            Err(e) => {
                self.report_status(e);
                return;
            }
        };
        let mut amounts = sample.pigment;
        let total: f32 = amounts.iter().sum();
        if total < MIN_PIGMENT {
            self.report_refusal(Refusal::NothingToPick);
            self.report_status("スポイト: 濡れた絵の具がありません");
            return;
        }
        for amount in &mut amounts {
            if *amount < total * MIN_SHARE {
                *amount = 0.0;
            }
        }
        let wetness = self.params.paper_wetness(sample.water);
        self.prepare_brush(|b| {
            if replace {
                b.clear_pigment();
            }
            b.take_mix(amounts, TAKE_DOSE);
            b.fill_water_to(wetness);
        });
        self.params.brush_channel = (0..4)
            .max_by(|&a, &b| amounts[a].total_cmp(&amounts[b]))
            .unwrap_or(0) as u32;
        let picked = self.describe_mix(&amounts);
        let verb = if replace { "持ち替え" } else { "足す" };
        self.report_status(format!("スポイト: 筆に{verb} ← {picked}"));
    }

    fn describe_mix(&self, amounts: &[f32; 4]) -> String {
        let total: f32 = amounts.iter().sum();
        let parts: Vec<String> = self
            .palette
            .pigments
            .iter()
            .zip(amounts)
            .filter(|(_, amount)| **amount > 0.0)
            .map(|(pigment, amount)| format!("{} {:.0}%", pigment.name, amount / total * 100.0))
            .collect();
        parts.join(" / ")
    }

    /// `at` は `view` で映した画面の 0..1。取れたら true
    pub fn pick_to_slot(&mut self, surface: Surface, view: &ViewUniform, at: [f32; 2]) -> bool {
        let shown = {
            let canvas = self.surface(surface).read().unwrap();
            canvas.snapshot(view).map(|rgba| (canvas.spec(), rgba))
        };
        let (spec, rgba) = match shown {
            Ok(shown) => shown,
            Err(e) => {
                self.report_status(e);
                return false;
            }
        };
        let texel = |at: f32, side: u32| ((at * side as f32) as i32).clamp(0, side as i32 - 1);
        let (x, y) = (texel(at[0], spec.width), texel(at[1], spec.height));
        let i = (y as usize * spec.width as usize + x as usize) * 4;
        let rgb = [rgba[i], rgba[i + 1], rgba[i + 2]];
        let slot = self.params.brush_channel.min(3) as usize;
        self.palette.pigments[slot].rgb = rgb;
        self.apply_palette();
        let [r, g, b] = rgb;
        self.report_status(format!(
            "スポイト: スロット #{} ← #{r:02X}{g:02X}{b:02X}",
            slot + 1
        ));
        true
    }
}
