use eframe::egui::{
    Color32, ColorImage, Id, Painter, Pos2, Rect, TextureHandle, TextureOptions, vec2,
};
use jacaplan_formats::gantt_text::{needs_shaping, rasterize};
use std::collections::HashMap;

type Textures = HashMap<Id, Option<TextTexture>>;

#[derive(Clone)]
struct TextTexture {
    image: TextureHandle,
    left: f32,
}

pub(super) fn paint_shaped(
    painter: &Painter,
    clip: Rect,
    at: Pos2,
    size: f32,
    text: &str,
    color: Color32,
) -> bool {
    if !needs_shaping(text) {
        return false;
    }
    let ctx = painter.ctx();
    let pixels = ctx.pixels_per_point();
    let size_px = (size * pixels).round() as u32;
    let width = ((clip.right() - at.x) * pixels).floor() as u32;
    let key = Id::new((text, size_px, width));
    let cache_id = Id::new("gantt-shaped-text");
    let cached = ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Textures>(cache_id)
            .get(&key)
            .cloned()
    });
    let texture = cached.unwrap_or_else(|| {
        let texture = rasterize(text, size_px as f32, width as f32).map(|mask| {
            let pixels = mask
                .alpha
                .into_iter()
                .map(Color32::from_white_alpha)
                .collect();
            let image = ColorImage::new([mask.width, mask.height], pixels);
            let image = ctx.load_texture("gantt task name", image, TextureOptions::LINEAR);
            TextTexture {
                image,
                left: mask.left,
            }
        });
        ctx.data_mut(|data| {
            let cache = data.get_temp_mut_or_default::<Textures>(cache_id);
            if cache.len() >= 512 {
                cache.clear();
            }
            cache.insert(key, texture.clone());
        });
        texture
    });
    if let Some(texture) = texture {
        let size = texture.image.size_vec2() / pixels;
        let at = at + vec2(texture.left / pixels, -size.y * 0.5);
        painter.with_clip_rect(clip).image(
            texture.image.id(),
            Rect::from_min_size(at, size),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            color,
        );
    }
    true
}

#[cfg(test)]
#[test]
fn gantt_names_use_cjk_glyphs_and_shaped_textures() {
    use eframe::egui::{self, FontId, LayerId};
    let ctx = egui::Context::default();
    crate::configure(&ctx);
    let output = ctx.run(egui::RawInput::default(), |ctx| {
        assert!(ctx.fonts(|fonts| {
            fonts.has_glyphs(&FontId::proportional(14.0), "日本語の検証 验证套件")
        }));
        let painter = ctx.layer_painter(LayerId::background());
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(220.0, 24.0));
        assert!(paint_shaped(
            &painter,
            clip,
            clip.left_center(),
            14.0,
            "اختبار المجموعة",
            Color32::WHITE
        ));
    });
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Mesh(mesh) if matches!(mesh.texture_id, egui::TextureId::Managed(id) if id > 0))));
}
