// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! The `texture` effect of a layer: grain, paper or dots over what it paints
//! (`effects/catalog.ts` of `@oim-media/core`).

use crate::color::{ColorContext, is_markup_color};
use crate::fill::draw;
use crate::geometry::build_geometry_mask;
use crate::paint::parse_blend_mode;
use serde_json::Value;
use tiny_skia::{
    FillRule, FilterQuality, Mask, MaskType, Paint, PathBuilder, Pattern, Pixmap, Rect, SpreadMode, Transform,
};

/// The most pixels a side of a tile is drawn with: noise takes long. A larger one is stretched.
const MAX_SIDE: f32 = 512.0;
/// The schema's own limits.
const SCALES: (f64, f64) = (0.2, 5.0);

/// The side of the tile, its usual blend and intensity, and its drawing with the ink `ink`.
fn preset(name: &str, ink: &str) -> Option<(f32, &'static str, f64, String)> {
    let noise = |frequency: &str, octaves: u8| {
        format!(
            r#"<filter id="t" x="0" y="0" width="100%" height="100%"><feTurbulence type="fractalNoise" baseFrequency="{frequency}" numOctaves="{octaves}" stitchTiles="stitch" result="n"/><feColorMatrix in="n" type="luminanceToAlpha" result="a"/><feFlood flood-color="{ink}"/><feComposite in2="a" operator="in"/></filter><rect width="100%" height="100%" filter="url(#t)"/>"#
        )
    };
    Some(match name {
        "film-grain-35mm" => (128.0, "overlay", 35.0, noise("0.75", 3)),
        "fine-noise" => (128.0, "overlay", 25.0, noise("0.95", 2)),
        "vintage-paper" => (256.0, "multiply", 25.0, noise("0.02 0.04", 4)),
        "rough-canvas" => (128.0, "overlay", 30.0, noise("0.35", 3)),
        "dust-scratches" => (
            256.0,
            "screen",
            30.0,
            format!(
                r#"<filter id="t" x="0" y="0" width="100%" height="100%"><feTurbulence type="fractalNoise" baseFrequency="0.04 0.9" numOctaves="3" result="t1"/><feColorMatrix in="t1" type="matrix" values="1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 18 -15" result="scratches"/><feTurbulence type="fractalNoise" baseFrequency="0.8" numOctaves="2" result="t2"/><feColorMatrix in="t2" type="matrix" values="1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 25 -22" result="dust"/><feMerge result="m"><feMergeNode in="scratches"/><feMergeNode in="dust"/></feMerge><feColorMatrix in="m" type="luminanceToAlpha" result="a"/><feFlood flood-color="{ink}"/><feComposite in2="a" operator="in"/></filter><rect width="100%" height="100%" filter="url(#t)"/>"#
            ),
        ),
        "halftone-dots" => (16.0, "overlay", 25.0, format!(r#"<circle cx="8" cy="8" r="2.5" fill="{ink}"/>"#)),
        "scanlines" => (8.0, "overlay", 20.0, format!(r#"<rect width="8" height="1" fill="{ink}"/>"#)),
        "concentric-rings" => (
            32.0,
            "soft-light",
            25.0,
            format!(
                r#"<g fill="none" stroke="{ink}" stroke-width="1.5"><circle cx="16" cy="16" r="15"/><circle cx="16" cy="16" r="8"/></g>"#
            ),
        ),
        _ => return None,
    })
}

fn textures(layer: &Value) -> impl Iterator<Item = &Value> {
    let effects = layer.get("effects").and_then(Value::as_array).into_iter().flatten();
    effects.filter(|fx| fx.get("kind").and_then(Value::as_str) == Some("texture"))
}

/// Whether the texture must meet only what the layer paints, and not what is under it: as in
/// CSS, where opacity isolates the layer, and in a text, whose letters hold the texture.
pub fn needs_isolation(layer: &Value, is_shape: bool, opacity: f32) -> bool {
    (!is_shape || opacity < 1.0) && textures(layer).next().is_some()
}

/// Paint the textures of a layer over its figure or, if it is not a shape, over all that
/// `pixmap` holds, which must then be only the layer.
pub fn paint_textures(
    pixmap: &mut Pixmap,
    layer: &Value,
    colors: &ColorContext,
    (w, h): (f32, f32),
    transform: Transform,
) -> Option<()> {
    let mut textures = textures(layer).peekable();
    textures.peek()?;
    let kind = layer.get("type").and_then(Value::as_str);
    let (path, mask, place) = if kind == Some("shape") {
        let geometry = layer.get("geometry").unwrap_or(&Value::Null);
        // A path without a fill is an open line with no inside: it takes the texture on its box.
        let open = geometry.get("kind").and_then(Value::as_str) == Some("paths")
            && layer.get("fills").and_then(Value::as_array).is_none_or(Vec::is_empty);
        let (width, height) = (pixmap.width(), pixmap.height());
        let mask = (!open)
            .then(|| build_geometry_mask(geometry, layer.get("corners"), w, h, width, height, transform))
            .flatten();
        (Rect::from_xywh(0.0, 0.0, w, h)?, mask, transform)
    } else {
        let all = Rect::from_xywh(0.0, 0.0, pixmap.width() as f32, pixmap.height() as f32)?;
        (all, Some(Mask::from_pixmap(pixmap.as_ref(), MaskType::Alpha)), Transform::identity())
    };
    let path = PathBuilder::from_rect(path);

    for fx in textures {
        let ink = fx.get("color").and_then(|c| colors.resolve_str(c)).filter(|c| is_markup_color(c));
        let name = fx.get("preset").and_then(Value::as_str).unwrap_or("");
        let Some((side, blend, intensity, figure)) = preset(name, ink.unwrap_or("#ffffff")) else { continue };
        let strength = fx.get("intensity").and_then(Value::as_f64).unwrap_or(intensity) as f32 / 100.0;
        // The web applies it twice to a layer, in the tile and over it, and once to a text.
        let ink = strength.clamp(0.01, 1.0);
        let alpha = if kind == Some("text") { ink } else { ink * strength.clamp(0.0, 1.0) };

        let scale = fx.get("scale").and_then(Value::as_f64).filter(|s| *s > 0.0).unwrap_or(1.0);
        let seen = side * scale.clamp(SCALES.0, SCALES.1) as f32;
        let pixels = (seen * transform.sx.hypot(transform.ky)).round().clamp(1.0, MAX_SIDE);
        let k = pixels / side;
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}">{figure}</svg>"#);
        let Some(tile) = draw(svg, pixels as u32, pixels as u32, Transform::from_scale(k, k)) else { continue };
        let k = seen / pixels;
        let on_canvas = place.invert()?.pre_concat(transform).pre_scale(k, k);
        let paint = Paint {
            shader: Pattern::new(
                tile.as_ref().as_ref(),
                SpreadMode::Repeat,
                FilterQuality::Bilinear,
                alpha,
                on_canvas,
            ),
            blend_mode: parse_blend_mode(Some(fx.get("blend").and_then(Value::as_str).unwrap_or(blend))),
            ..Paint::default()
        };
        pixmap.fill_path(&path, &paint, FillRule::Winding, place, mask.as_ref());
    }
    Some(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::paint::build_paint;
    use serde_json::json;
    use tiny_skia::BlendMode;

    /// A grey canvas of 200 with a layer of 100 at 50, 50 that carries `effect`.
    fn painted(mut layer: Value, effect: Value) -> Pixmap {
        let colors = ColorContext::from_document(&Value::Null, None);
        let mut pixmap = Pixmap::new(200, 200).unwrap();
        let grey = build_paint(&json!({ "kind": "color", "value": "#404040" }), &colors, 200.0, 200.0, 1.0).unwrap();
        pixmap.fill_rect(Rect::from_xywh(0.0, 0.0, 200.0, 200.0).unwrap(), &grey, Transform::identity(), None);
        layer["effects"] = json!([effect]);
        paint_textures(&mut pixmap, &layer, &colors, (100.0, 100.0), Transform::from_translate(50.0, 50.0));
        pixmap
    }

    fn changed(pixmap: &Pixmap) -> Vec<(u32, u32)> {
        let at = |i: usize| (i as u32 % 200, i as u32 / 200);
        let pixels = pixmap.pixels().iter().enumerate();
        pixels.filter(|(_, p)| p.red() != 0x40).map(|(i, _)| at(i)).collect()
    }

    #[test]
    fn a_texture_stays_in_the_figure_and_repeats_from_its_corner() {
        let lines = json!({ "kind": "texture", "preset": "scanlines", "intensity": 100, "blend": "normal" });
        let rect = json!({ "type": "shape", "geometry": { "kind": "rect" } });
        let ink = changed(&painted(rect, lines.clone()));
        assert!(ink.iter().all(|(x, y)| (50..150).contains(x) && (50..150).contains(y)));
        // One line of one unit in each eight.
        assert!(ink.contains(&(60, 50)) && ink.contains(&(60, 58)) && !ink.contains(&(60, 54)));
        assert_eq!(ink.len(), 13 * 100);

        let circle = json!({ "type": "shape", "geometry": { "kind": "ellipse" } });
        assert!(!changed(&painted(circle, lines.clone())).contains(&(51, 50)));
        // An open line has no inside: its box.
        let open = json!({ "type": "shape", "geometry": {
            "kind": "paths", "viewBox": [0, 0, 100, 100], "paths": [{ "d": "M0 0L9 9", "stroke": "#000000" }],
        } });
        assert_eq!(changed(&painted(open, lines)).len(), 13 * 100);
    }

    #[test]
    fn every_preset_of_the_specification_is_painted() {
        let rect = json!({ "type": "shape", "geometry": { "kind": "rect" } });
        for preset in [
            "film-grain-35mm", "fine-noise", "dust-scratches", "vintage-paper", "rough-canvas", "halftone-dots",
            "scanlines", "concentric-rings",
        ] {
            let with = |extra: Value| {
                let mut fx = json!({ "kind": "texture", "preset": preset, "intensity": 100 });
                fx.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
                painted(rect.clone(), fx)
            };
            assert!(!changed(&with(json!({ "blend": "normal" }))).is_empty(), "{preset}");
            assert!(changed(&with(json!({ "intensity": 0 }))).is_empty(), "{preset}");
            let red = with(json!({ "blend": "normal", "color": "#ff0000" }));
            let inked = |p: &tiny_skia::PremultipliedColorU8| p.red() > 0x40 && p.green() < 0x40;
            assert!(red.pixels().iter().any(inked), "{preset}");
        }
        let unknown = json!({ "kind": "texture", "preset": "lava", "intensity": 100 });
        assert!(changed(&painted(rect, unknown)).is_empty());
    }

    #[test]
    fn a_text_takes_the_texture_in_its_letters_once() {
        let mut only = Pixmap::new(20, 20).unwrap();
        let colors = ColorContext::from_document(&Value::Null, None);
        let black = Paint { anti_alias: false, ..Paint::default() };
        only.fill_rect(Rect::from_xywh(0.0, 0.0, 10.0, 20.0).unwrap(), &black, Transform::identity(), None);
        let fx = json!({ "kind": "texture", "preset": "scanlines", "intensity": 50, "blend": "normal" });
        let text = json!({ "type": "text", "effects": [fx] });
        assert!(needs_isolation(&text, false, 1.0));
        paint_textures(&mut only, &text, &colors, (20.0, 20.0), Transform::identity());
        assert_eq!(only.pixel(5, 0).unwrap().red(), 128);
        assert_eq!(only.pixel(15, 0).unwrap().alpha(), 0);

        // A layer takes it twice, and is only isolated if it is see-through.
        let layer = json!({ "type": "shape", "geometry": { "kind": "rect" }, "effects": text["effects"] });
        assert!(!needs_isolation(&layer, true, 1.0) && needs_isolation(&layer, true, 0.5));
        let seen = painted(layer.clone(), layer["effects"][0].clone()).pixel(60, 50).unwrap().red();
        assert!(seen.abs_diff(0x40 + 48) <= 1, "{seen}");
        assert_eq!(parse_blend_mode(Some("soft-light")), BlendMode::SoftLight);
    }
}
