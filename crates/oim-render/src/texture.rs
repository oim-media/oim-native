// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! The `texture` effect of a layer: grain, paper, dots or a picture of its author over what it
//! paints (`effects/catalog.ts` of `@oim-media/core`).

use crate::color::{ColorContext, is_markup_color};
use crate::fill::draw;
use crate::geometry::{build_geometry_mask, render_svg_paths};
use crate::paint::{decode_data_uri_pixmap_cached, parse_blend_mode, resolve_resource};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use tiny_skia::{
    FillRule, FilterQuality, Mask, MaskType, Paint, PathBuilder, Pattern, Pixmap, PixmapPaint, Rect, SpreadMode, Transform,
};

/// The most pixels a side of a tile is drawn with: noise takes long. A larger one is stretched.
pub const MAX_SIDE: f32 = 512.0;
/// The schema's own limits.
const SCALES: (f64, f64) = (0.2, 5.0);

/// The side of the tile, its usual blend and intensity, and its drawing with the ink `ink`.
fn preset(name: &str, ink: &str) -> Option<(f32, &'static str, f64, String)> {
    let noise = |frequency: &str, octaves: u8| crate::fill::noise(ink, frequency, octaves);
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

/// The author's own picture of the texture `fx`, and the size of one repeat in canvas units.
/// `None` for one that is not inside the file: its preset is painted then.
fn picture<'a>(fx: &'a Value, resources: Option<&'a Value>) -> Option<(&'a str, f32, f32)> {
    let image = fx.get("image")?;
    let src = resolve_resource(image.get("src")?, resources);
    let src = src.as_str().or_else(|| src.get("src").and_then(Value::as_str))?;
    let inside = ["png", "jpeg", "webp"].iter().any(|kind| {
        src.strip_prefix("data:image/").and_then(|s| s.strip_prefix(kind)).is_some_and(|s| s.starts_with(";base64,"))
    });
    let side = |key: &str| image.get(key).and_then(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite() && *v > 0.0);
    inside.then_some((src, side("width")?, side("height")?))
}

type Sizes = Arc<Vec<Arc<Pixmap>>>;

/// A picture and its halvings, the largest first: reduced in one go, letters or paper come out jagged.
fn sizes(whole: Arc<Pixmap>) -> Sizes {
    /// As many as a work may carry.
    const KEPT: usize = 4;
    static MADE: Mutex<Vec<Sizes>> = Mutex::new(Vec::new());
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hit) = made.iter().find(|s| s.first().is_some_and(|first| Arc::ptr_eq(first, &whole))) {
        return Arc::clone(hit);
    }
    let mut all = vec![whole];
    while let Some(last) = all.last().filter(|p| p.width().min(p.height()) > 1)
        && let Some(mut half) = Pixmap::new(last.width() / 2, last.height() / 2)
    {
        let to = Transform::from_scale(half.width() as f32 / last.width() as f32, half.height() as f32 / last.height() as f32);
        let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..PixmapPaint::default() };
        half.draw_pixmap(0, 0, last.as_ref().as_ref(), &paint, to, None);
        all.push(Arc::new(half));
    }
    let all = Arc::new(all);
    if made.len() == KEPT {
        made.remove(0);
    }
    made.push(Arc::clone(&all));
    all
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
    resources: Option<&Value>,
) -> Option<()> {
    let mut textures = textures(layer).peekable();
    textures.peek()?;
    let kind = layer.get("type").and_then(Value::as_str);
    let (path, mask, place) = if kind == Some("shape") {
        let geometry = layer.get("geometry").unwrap_or(&Value::Null);
        let paths = geometry.get("paths").and_then(Value::as_array).filter(|_| {
            geometry.get("kind").and_then(Value::as_str) == Some("paths")
        });
        // A drawing (an SVG) brings its own colours: the texture goes on the paths it paints.
        let drawing = paths.is_some_and(|all| {
            all.len() > 1 || all.iter().any(|p| ["fill", "fillGradient", "stroke"].iter().any(|key| p.get(key).is_some()))
        });
        // A path without a fill is an open line with no inside: it takes the texture on its box.
        let open = paths.is_some() && layer.get("fills").and_then(Value::as_array).is_none_or(Vec::is_empty);
        let (width, height) = (pixmap.width(), pixmap.height());
        let mask = if drawing {
            let mut alone = Pixmap::new(width, height)?;
            render_svg_paths(&mut alone, geometry, layer, colors, w, h, transform, 1.0);
            Some(Mask::from_pixmap(alone.as_ref(), MaskType::Alpha))
        } else if open {
            None
        } else {
            build_geometry_mask(geometry, layer.get("corners"), w, h, width, height, transform)
        };
        (Rect::from_xywh(0.0, 0.0, w, h)?, mask, transform)
    } else {
        let all = Rect::from_xywh(0.0, 0.0, pixmap.width() as f32, pixmap.height() as f32)?;
        (all, Some(Mask::from_pixmap(pixmap.as_ref(), MaskType::Alpha)), Transform::identity())
    };
    let path = PathBuilder::from_rect(path);

    for fx in textures {
        let scale = fx.get("scale").and_then(Value::as_f64).filter(|s| *s > 0.0).unwrap_or(1.0);
        let scale = scale.clamp(SCALES.0, SCALES.1) as f32;
        let on_screen = scale * transform.sx.hypot(transform.ky);
        let strength = |usual: f64| fx.get("intensity").and_then(Value::as_f64).unwrap_or(usual) as f32 / 100.0;

        // The tile, what one of its pixels measures in canvas units, its usual blend and its opacity.
        let (tile, (kx, ky), blend, alpha) = if let Some((src, width, height)) = picture(fx, resources) {
            // In its own colours, and with the intensity once. One that cannot be read paints nothing.
            let Some(whole) = decode_data_uri_pixmap_cached(src) else { continue };
            let all = sizes(whole);
            let covers = |p: &&Arc<Pixmap>| p.width() as f32 >= width * on_screen;
            let tile = Arc::clone(all.iter().rev().find(covers).or(all.first())?);
            let k = (width * scale / tile.width() as f32, height * scale / tile.height() as f32);
            (tile, k, "multiply", strength(100.0).clamp(0.0, 1.0))
        } else {
            let ink = fx.get("color").and_then(|c| colors.resolve_str(c)).filter(|c| is_markup_color(c));
            let name = fx.get("preset").and_then(Value::as_str).unwrap_or("");
            let Some((side, blend, intensity, figure)) = preset(name, ink.unwrap_or("#ffffff")) else { continue };
            // The web applies it twice to a layer, in the tile and over it, and once to a text.
            let ink = strength(intensity).clamp(0.01, 1.0);
            let alpha = if kind == Some("text") { ink } else { ink * strength(intensity).clamp(0.0, 1.0) };
            let pixels = (side * on_screen).round().clamp(1.0, MAX_SIDE);
            let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}">{figure}</svg>"#);
            let fitted = Transform::from_scale(pixels / side, pixels / side);
            let Some(tile) = draw(svg, pixels as u32, pixels as u32, fitted) else { continue };
            let k = side * scale / pixels;
            (tile, (k, k), blend, alpha)
        };
        let on_canvas = place.invert()?.pre_concat(transform).pre_scale(kx, ky);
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
        paint_textures(&mut pixmap, &layer, &colors, (100.0, 100.0), Transform::from_translate(50.0, 50.0), None);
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
            "kind": "paths", "viewBox": [0, 0, 100, 100], "paths": [{ "d": "M0 0L9 9" }],
        } });
        assert_eq!(changed(&painted(open, lines.clone())).len(), 13 * 100);
        // A drawing with its own colours, even without a fill on the layer: the paths it paints.
        let drawing = json!({ "type": "shape", "geometry": {
            "kind": "paths", "viewBox": [0, 0, 100, 100], "paths": [{ "d": "M0 0H50V100H0Z", "fill": "#ffffff" }],
        } });
        let ink = changed(&painted(drawing, lines));
        assert_eq!(ink.len(), 13 * 50);
        assert!(ink.iter().all(|(x, _)| (50..100).contains(x)));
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

    /// Red on its left half and white on its right one, 8 x 4 pixels.
    const PICTURE: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAECAYAAACzzX7wAAAAFElEQVR42mP4z8DwHwWjAQbaKwAAqh1foWMsdvcAAAAASUVORK5CYII=";

    #[test]
    fn a_picture_repeats_at_its_size_in_its_own_colours() {
        let layer = |effect: Value| json!({ "type": "shape", "geometry": { "kind": "rect" }, "effects": [effect] });
        let paint = |effect: Value, resources: Option<&Value>| {
            let mut pixmap = Pixmap::new(200, 200).unwrap();
            pixmap.fill(tiny_skia::Color::from_rgba8(0x80, 0xff, 0x80, 0xff));
            let colors = ColorContext::from_document(&Value::Null, None);
            let at = Transform::from_translate(20.0, 20.0);
            paint_textures(&mut pixmap, &layer(effect), &colors, (160.0, 160.0), at, resources);
            pixmap
        };
        let rgb = |p: &Pixmap, x: u32| p.pixel(x, 100).map(|c| (c.red(), c.green(), c.blue())).unwrap();
        let near = |a: (u8, u8, u8), b: (u8, u8, u8)| {
            a.0.abs_diff(b.0) <= 2 && a.1.abs_diff(b.1) <= 2 && a.2.abs_diff(b.2) <= 2
        };
        let shared = json!({ "r": { "kind": "image", "src": PICTURE } });
        let fx = |src: Value| json!({
            "kind": "texture", "preset": "scanlines", "intensity": 50, "scale": 2,
            "image": { "src": src, "width": 20, "height": 10 },
        });
        for painted in [paint(fx(json!({ "ref": "r" })), Some(&shared)), paint(fx(json!(PICTURE)), None)] {
            // Multiplied by red at half strength; white leaves it. One repeat is 40 wide.
            for x in [30, 70, 150] {
                assert!(near(rgb(&painted, x), (128, 128, 64)), "{x}: {:?}", rgb(&painted, x));
            }
            for x in [50, 90, 170] {
                assert!(near(rgb(&painted, x), (128, 255, 128)), "{x}: {:?}", rgb(&painted, x));
            }
        }

        // One that is not inside the file gives way to its preset; one that cannot be read paints nothing.
        let mut preset = fx(json!("https://a.example/x.png"));
        let away = paint(preset.clone(), None);
        preset.as_object_mut().unwrap().remove("image");
        assert!(away.data() == paint(preset, None).data());
        let broken = paint(fx(json!("data:image/png;base64,AAAA")), None);
        assert_eq!((rgb(&broken, 30), rgb(&broken, 50)), ((128, 255, 128), (128, 255, 128)));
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
        paint_textures(&mut only, &text, &colors, (20.0, 20.0), Transform::identity(), None);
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
