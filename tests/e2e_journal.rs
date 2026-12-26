//! 全操作の記録(ジャーナル)の e2e: 同じ命令列を流したキャンバスは同じ絵になること、
//! アプリが記録したジャーナルを headless で再生すると実際のキャンバスと一致することを見る。

mod common;

use common::*;
use tool::WetTool;

/// 同じストロークを流した2枚のキャンバスは、湿レイヤー・乾いた層・筆の中身までビット単位で一致する
/// (流体の計算が決定的であること。ジャーナルの再生が実際の絵を再現する前提)
#[test]
fn same_input_gives_identical_state() {
    let run = || {
        let mut c = canvas();
        c.play(recording(vec![
            hstroke(WetTool::Paint, 0, 120.0, 380.0, 220.0, 0),
            hstroke(WetTool::Paint, 2, 380.0, 120.0, 250.0, 40),
        ]));
        c.idle(60);
        c.bake_dry().unwrap();
        c.play(recording(vec![hstroke(
            WetTool::Paint,
            1,
            150.0,
            350.0,
            235.0,
            0,
        )]));
        c.idle(90);
        let state = c.export_state().unwrap();
        (state, c.brush_load().unwrap())
    };
    let (a, brush_a) = run();
    let (b, brush_b) = run();
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    for kind in 0..3 {
        assert!(
            bits(&a.wet[kind]) == bits(&b.wet[kind]),
            "湿レイヤー {kind} が一致しない"
        );
    }
    assert_eq!(a.dried.len(), 1);
    assert!(
        bits(&a.dried[0]) == bits(&b.dried[0]),
        "乾いた層が一致しない"
    );
    assert_eq!(brush_a, brush_b, "筆の中身が一致しない");
    // 何も描かれていない比較になっていないこと
    assert!(a.wet[2].iter().any(|&x| x > 0.0), "沈着顔料がない");
}

#[test]
fn failed_line_redraw_is_not_recorded() {
    let rs = render_state();
    let mut gpu = gpu::GpuCanvas::new(
        rs.device,
        rs.queue,
        rs.target_format,
        store::assets::shader_dir(),
        canvas::CanvasSpec::square(512),
    );
    gpu.start_journal(
        &pigment::Palette::default_palette(),
        brush::load::BrushLoad::default(),
        false,
    );
    let before = gpu.journal_bytes();
    let params = params::SimParams::default();
    for redraw in [
        gpu::GpuCanvas::rasterize_line,
        gpu::GpuCanvas::continue_line,
    ] {
        assert!(redraw(&gpu, lineart::LineLayer::Pen, &params, &[]).is_err());
        assert!(
            gpu.journal_bytes() == before,
            "失敗した引き直しが記録に残る"
        );
    }
}
