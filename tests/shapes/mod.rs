use eframe::egui::epaint::{ColorImage, Mesh, Primitive, Vertex};
use eframe::egui::{Pos2, Rect, TextureId, vec2};
use egui_kittest::Harness;
use kasaneiro::app::PaintApp;

/// キャンバスと混色皿の絵はエンジンが描くので、何も描かれていない紙の明るさとして扱う
const PAPER: [f32; 4] = [0.94, 0.94, 0.94, 1.0];

/// 画面に置いた図形を、GPU を使わずに指定した点だけ塗って色を調べる
pub(crate) fn rect_colors(
    harness: &Harness<'_, PaintApp>,
    rect: Rect,
    at: &[(f32, f32)],
) -> Vec<[f32; 3]> {
    let ctx = &harness.ctx;
    let shapes = harness.output().shapes.clone();
    let primitives = ctx.tessellate(shapes, ctx.pixels_per_point());
    let font = ctx.fonts(|f| f.image());
    at.iter()
        .map(|&(u, v)| {
            let point = rect.lerp_inside(vec2(u, v));
            let mut color = [0.0; 4];
            for p in primitives.iter().filter(|p| p.clip_rect.contains(point)) {
                match &p.primitive {
                    Primitive::Mesh(mesh) => paint_mesh(mesh, &font, point, &mut color),
                    Primitive::Callback(c) if c.rect.contains(point) => color = PAPER,
                    Primitive::Callback(_) => {}
                }
            }
            [color[0], color[1], color[2]]
        })
        .collect()
}

fn paint_mesh(mesh: &Mesh, font: &ColorImage, point: Pos2, color: &mut [f32; 4]) {
    if mesh.texture_id != TextureId::default() {
        return;
    }
    for triangle in mesh.indices.chunks_exact(3) {
        let corners = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize]);
        let Some(weights) = barycentric(&corners, point) else {
            continue;
        };
        let blend = |of: fn(&Vertex) -> [f32; 4]| -> [f32; 4] {
            std::array::from_fn(|c| (0..3).map(|i| weights[i] * of(&corners[i])[c]).sum())
        };
        let uv = blend(|v| [v.uv.x, v.uv.y, 0.0, 0.0]);
        let texel = font_texel(font, uv[0], uv[1]);
        let top = blend(|v| v.color.to_array().map(|c| f32::from(c) / 255.0));
        let alpha = top[3] * texel[3];
        for c in 0..4 {
            color[c] = top[c] * texel[c] + color[c] * (1.0 - alpha);
        }
    }
}

fn font_texel(font: &ColorImage, u: f32, v: f32) -> [f32; 4] {
    let at = |t: f32, size: usize| ((t * size as f32) as usize).min(size - 1);
    let color = font[(at(u, font.width()), at(v, font.height()))];
    color.to_array().map(|c| f32::from(c) / 255.0)
}

/// 隣り合う三角形の境目の点は、片方だけに入れる(両方に入れると、半透明の色が2回重なる)
fn barycentric(corners: &[Vertex; 3], point: Pos2) -> Option<[f32; 3]> {
    let [a, b, c] = [corners[0].pos, corners[1].pos, corners[2].pos];
    let cross = |from: Pos2, to: Pos2, at: Pos2| {
        (to - from).x * (at - from).y - (to - from).y * (at - from).x
    };
    let area = cross(a, b, c);
    if area == 0.0 {
        return None;
    }
    let edges = [(b, c), (c, a), (a, b)];
    let owns_edge = |(from, to): (Pos2, Pos2)| {
        let along = (to - from) * area.signum();
        along.y > 0.0 || (along.y == 0.0 && along.x > 0.0)
    };
    let weights = edges.map(|(from, to)| cross(from, to, point) / area);
    let inside = weights
        .iter()
        .zip(edges)
        .all(|(w, edge)| *w > 0.0 || (*w == 0.0 && owns_edge(edge)));
    inside.then_some(weights)
}
