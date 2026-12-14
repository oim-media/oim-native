// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Canonical OIM 2.0 artistic text renderer (`text.artistic`).
//!
//! Direct port of `@oim-media/core` (`artisticTextCurve.ts`, `artisticTextExtrusion.ts`)
//! and `@oim-media/scene` (`blocks/artisticText.ts`), rasterized through `resvg` with
//! the document's embedded WOFF/TTF fonts loaded into `usvg::fontdb::Database`.

use crate::color::ColorContext;
use crate::woff::decode_font_to_sfnt;
use base64::Engine as _;
use serde_json::Value;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};
use tiny_skia::{Color, Pixmap, PixmapPaint, Transform};

pub type ArtisticCache = Mutex<HashMap<(u64, u32, u32), Arc<Pixmap>>>;

struct ExtrusionStep {
    dx: f32,
    dy: f32,
    color: String,
    opacity: f32,
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn color_to_hex(c: Color) -> String {
    let u = c.to_color_u8();
    format!("#{:02x}{:02x}{:02x}", u.red(), u.green(), u.blue())
}

/// Port of `calculateTextCurvePath` from `@oim-media/core/src/artisticTextCurve.ts`.
fn calculate_text_curve_path(width: f32, height: f32, curve_amount: f32, curve_type: &str) -> String {
    let mid_y = height * 0.5;
    let clamped = curve_amount.clamp(-100.0, 100.0);
    if clamped == 0.0 {
        return format!("M 0 {mid_y} L {width} {mid_y}");
    }

    let max_delta = height * 0.45;
    let delta_y = (clamped / 100.0) * max_delta;

    if curve_type == "wave" {
        let cp1x = width * 0.25;
        let cp1y = mid_y - delta_y;
        let cp2x = width * 0.75;
        let cp2y = mid_y + delta_y;
        return format!("M 0 {mid_y} C {cp1x} {cp1y}, {cp2x} {cp2y}, {width} {mid_y}");
    }

    let y_start_end = mid_y + delta_y * 0.5;
    let y_control = mid_y - delta_y;
    let half_w = width * 0.5;
    format!("M 0 {y_start_end} Q {half_w} {y_control} {width} {y_start_end}")
}

/// Port of `shadeHexColor` from `@oim-media/core/src/artisticTextExtrusion.ts`.
fn shade_hex_color(color: &str, percent: f32) -> String {
    let Some(hex_raw) = color.strip_prefix('#') else {
        return color.to_string();
    };
    let hex: String = if hex_raw.len() == 3 {
        hex_raw.chars().flat_map(|c| [c, c]).collect()
    } else if hex_raw.len() == 6 {
        hex_raw.to_string()
    } else {
        return color.to_string();
    };
    let Ok(num) = u32::from_str_radix(&hex, 16) else {
        return color.to_string();
    };
    let factor = 1.0 - percent;
    let ch = |v: u32| -> u8 { ((v as f32 * factor).floor().clamp(0.0, 255.0)) as u8 };
    let r = ch((num >> 16) & 0xff);
    let g = ch((num >> 8) & 0xff);
    let b = ch(num & 0xff);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Port of `calculate3DExtrusionLayers` from `@oim-media/core/src/artisticTextExtrusion.ts`.
fn calculate_3d_extrusion_layers(
    depth: f32,
    angle_deg: f32,
    base_color: &str,
    shading: bool,
) -> Vec<ExtrusionStep> {
    let clamped = depth.clamp(0.0, 200.0);
    if clamped == 0.0 {
        return Vec::new();
    }
    let rad = angle_deg.to_radians();
    let cos = rad.cos();
    let sin = rad.sin();
    let steps = if clamped <= 60.0 {
        (clamped.round() as i32).max(1)
    } else {
        60
    };
    let mut layers = Vec::with_capacity(steps as usize);
    for i in (1..=steps).rev() {
        let t = i as f32 / steps as f32;
        let dist = if clamped <= 60.0 {
            i as f32
        } else {
            (clamped * i as f32) / steps as f32
        };
        let dx = (cos * dist * 10.0).round() / 10.0;
        let dy = (sin * dist * 10.0).round() / 10.0;
        let color = if shading {
            shade_hex_color(base_color, 1.0 - t * 0.5)
        } else {
            base_color.to_string()
        };
        layers.push(ExtrusionStep {
            dx,
            dy,
            color,
            opacity: 1.0,
        });
    }
    layers
}

fn artistic_text_lines(text: &str, font_size: f32, line_height: f32) -> Vec<(String, f32)> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let step = font_size * line_height;
    let middle = (lines.len().saturating_sub(1)) as f32 * 0.5;
    lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| (line.to_string(), (i as f32 - middle) * step))
        .collect()
}

fn base_system_svg_fontdb() -> &'static resvg::usvg::fontdb::Database {
    static BASE: OnceLock<resvg::usvg::fontdb::Database> = OnceLock::new();
    BASE.get_or_init(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();
        db
    })
}

/// Build a `usvg::fontdb::Database` containing cached system fonts plus all embedded document fonts.
pub fn build_svg_fontdb(meta: &Value) -> Arc<resvg::usvg::fontdb::Database> {
    let mut db = base_system_svg_fontdb().clone();
    if let Some(fonts) = meta.get("fonts").and_then(Value::as_array) {
        for font in fonts {
            if let Some(b64) = font.get("data").and_then(Value::as_str)
                && let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(b64.trim())
                && let Some(sfnt) = decode_font_to_sfnt(&raw)
            {
                db.load_font_data(sfnt);
            }
        }
    }
    Arc::new(db)
}

fn resolve_scalar_f32(val: &Value, lang: &str) -> Option<f32> {
    match val {
        Value::Number(n) => n.as_f64().map(|v| v as f32),
        Value::Object(obj) => {
            if let Some(modes) = obj.get("modes").and_then(Value::as_object) {
                let primary = lang.split('-').next().unwrap_or(lang);
                for candidate in [lang, primary] {
                    if let Some((_, v)) = modes
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(candidate))
                        && let Some(n) = v.as_f64()
                    {
                        return Some(n as f32);
                    }
                }
            }
            obj.get("value").and_then(Value::as_f64).map(|v| v as f32)
        }
        _ => None,
    }
}

/// Render an OIM 2.0 `text.artistic` layer using the canonical SVG builder + `resvg`.
#[allow(clippy::too_many_arguments)]
pub fn render_artistic_text_layer(
    pixmap: &mut Pixmap,
    fontdb: &Arc<resvg::usvg::fontdb::Database>,
    cache: &ArtisticCache,
    layer: &Value,
    lang: &str,
    colors: &ColorContext,
    box_w: f32,
    box_h: f32,
    transform: Transform,
    layer_opacity: f32,
) {
    let Some(text_block) = layer.get("text") else {
        return;
    };
    let Some(art) = text_block.get("artistic") else {
        return;
    };
    let Some(content_val) = text_block.get("content") else {
        return;
    };
    let mut text = oim::resolve_content(content_val, lang);
    if text.is_empty() {
        return;
    }
    if let Some(tr) = text_block.get("transform").and_then(Value::as_str) {
        text = match tr {
            "uppercase" => text.to_uppercase(),
            "lowercase" => text.to_lowercase(),
            _ => text,
        };
    }

    let width = if box_w > 0.0 { box_w } else { 400.0 };
    let height = if box_h > 0.0 { box_h } else { 120.0 };

    let font_obj = text_block.get("font");
    let family = font_obj
        .and_then(|f| f.get("family"))
        .and_then(Value::as_str)
        .unwrap_or("Bangers");
    let font_size = font_obj
        .and_then(|f| f.get("size"))
        .and_then(|s| resolve_scalar_f32(s, lang))
        .unwrap_or(48.0)
        .max(1.0);
    let bold = font_obj
        .and_then(|f| f.get("weight"))
        .is_some_and(|w| {
            w.as_str() == Some("bold")
                || w.as_u64().is_some_and(|n| n >= 700)
                || w.as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .is_some_and(|n| n >= 700)
        });
    let letter_spacing = text_block
        .get("letterSpacing")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    let line_height = text_block
        .get("lineHeight")
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or(1.25)
        .clamp(0.8, 3.0);

    let first_fill = layer
        .get("fills")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first());
    let fill_color = first_fill
        .filter(|f| f.get("kind").and_then(Value::as_str) == Some("color"))
        .and_then(|f| f.get("value"))
        .and_then(|v| colors.resolve_color(v, 1.0))
        .map(color_to_hex)
        .unwrap_or_else(|| "#FBBF24".to_string());
    let grad_preset = first_fill
        .filter(|f| f.get("kind").and_then(Value::as_str) == Some("gradient"))
        .and_then(|f| f.get("preset"))
        .and_then(Value::as_str)
        .unwrap_or("none");

    let stroke_of = |align: &str| -> (Option<String>, f32) {
        let Some(strokes) = layer.get("strokes").and_then(Value::as_array) else {
            return (None, 0.0);
        };
        let Some(st) = strokes
            .iter()
            .find(|s| s.get("align").and_then(Value::as_str) == Some(align))
        else {
            return (None, 0.0);
        };
        let col = st
            .get("paint")
            .and_then(|p| p.get("value"))
            .and_then(|v| colors.resolve_color(v, 1.0))
            .map(color_to_hex);
        let w = st
            .get("width")
            .and_then(|v| resolve_scalar_f32(v, lang))
            .unwrap_or(0.0);
        (col, w)
    };
    let (outer_stroke_color, outer_stroke_width) = stroke_of("outside");
    let (inner_stroke_color, inner_stroke_width) = stroke_of("inside");

    let curve_amount = art
        .get("curve")
        .and_then(|c| c.get("amount"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    let curve_type = art
        .get("curve")
        .and_then(|c| c.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("arc");
    let is_curved = curve_amount != 0.0;
    let curve_path_d = calculate_text_curve_path(width, height, curve_amount, curve_type);

    let ext = art.get("extrusion");
    let ext_depth = ext
        .and_then(|e| e.get("depth"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    let ext_angle = ext
        .and_then(|e| e.get("angle"))
        .and_then(Value::as_f64)
        .unwrap_or(45.0) as f32;
    let ext_color = ext
        .and_then(|e| e.get("color"))
        .and_then(|v| colors.resolve_color(v, 1.0))
        .map(color_to_hex)
        .unwrap_or_else(|| "#111827".to_string());
    let ext_shading = ext
        .and_then(|e| e.get("shading"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let extrusion_layers =
        calculate_3d_extrusion_layers(ext_depth, ext_angle, &ext_color, ext_shading);

    let (front_fill, gradient_svg) = match grad_preset {
        "sunset-gold" => (
            "url(#artistic-grad)".to_string(),
            r##"<linearGradient id="artistic-grad" x1="0%" y1="0%" x2="0%" y2="100%">
                <stop offset="0%" stop-color="#FDE047" />
                <stop offset="50%" stop-color="#F97316" />
                <stop offset="100%" stop-color="#BE185D" />
              </linearGradient>"##,
        ),
        "metallic-chrome" => (
            "url(#artistic-grad)".to_string(),
            r##"<linearGradient id="artistic-grad" x1="0%" y1="0%" x2="0%" y2="100%">
                <stop offset="0%" stop-color="#FFFFFF" />
                <stop offset="35%" stop-color="#E2E8F0" />
                <stop offset="50%" stop-color="#64748B" />
                <stop offset="51%" stop-color="#0F172A" />
                <stop offset="75%" stop-color="#94A3B8" />
                <stop offset="100%" stop-color="#FFFFFF" />
              </linearGradient>"##,
        ),
        "neon-glow" => (
            "url(#artistic-grad)".to_string(),
            r##"<linearGradient id="artistic-grad" x1="0%" y1="0%" x2="100%" y2="0%">
                <stop offset="0%" stop-color="#67E8F9" />
                <stop offset="100%" stop-color="#A5F3FC" />
              </linearGradient>"##,
        ),
        _ => (fill_color, ""),
    };

    let font_family_attr = format!("{}, sans-serif", escape_xml(family));
    let font_weight = if bold { "bold" } else { "normal" };
    let letter_spacing_attr = if letter_spacing != 0.0 {
        format!(r#"letter-spacing="{letter_spacing}px""#)
    } else {
        String::new()
    };

    let ext_stroke_w = if outer_stroke_width > 0.0 {
        outer_stroke_width
    } else {
        1.0
    };
    let inner_col = if inner_stroke_width > 0.0 {
        inner_stroke_color.as_deref().unwrap_or("#FFFFFF")
    } else {
        "none"
    };
    let inner_w = if inner_stroke_width > 0.0 {
        inner_stroke_width
    } else {
        0.0
    };

    let mut content_svg = String::new();
    for (line_text, offset) in artistic_text_lines(&text, font_size, line_height) {
        let escaped = escape_xml(&line_text);
        content_svg.push_str(&format!(r#"<g transform="translate(0, {offset})">"#));
        if is_curved {
            for l in &extrusion_layers {
                content_svg.push_str(&format!(
                    r##"<text font-family="{font_family_attr}" font-size="{font_size}" font-weight="{font_weight}" {letter_spacing_attr} fill="{}" stroke="{}" stroke-width="{ext_stroke_w}" stroke-linejoin="round" transform="translate({}, {})" opacity="{}"><textPath href="#curve-path" startOffset="50%" text-anchor="middle">{escaped}</textPath></text>"##,
                    l.color, l.color, l.dx, l.dy, l.opacity
                ));
            }
            if let Some(ref osc) = outer_stroke_color
                && outer_stroke_width > 0.0
            {
                let ow2 = outer_stroke_width * 2.0;
                content_svg.push_str(&format!(
                    r##"<text font-family="{font_family_attr}" font-size="{font_size}" font-weight="{font_weight}" {letter_spacing_attr} fill="none" stroke="{osc}" stroke-width="{ow2}" stroke-linejoin="round"><textPath href="#curve-path" startOffset="50%" text-anchor="middle">{escaped}</textPath></text>"##,
                ));
            }
            content_svg.push_str(&format!(
                r##"<text font-family="{font_family_attr}" font-size="{font_size}" font-weight="{font_weight}" {letter_spacing_attr} fill="{front_fill}" stroke="{inner_col}" stroke-width="{inner_w}" paint-order="stroke fill" stroke-linejoin="round"><textPath href="#curve-path" startOffset="50%" text-anchor="middle">{escaped}</textPath></text>"##,
            ));
        } else {
            let cx = width * 0.5;
            let cy = height * 0.5;
            for l in &extrusion_layers {
                content_svg.push_str(&format!(
                    r#"<text x="{cx}" y="{cy}" font-family="{font_family_attr}" font-size="{font_size}" font-weight="{font_weight}" {letter_spacing_attr} text-anchor="middle" dominant-baseline="central" fill="{}" stroke="{}" stroke-width="{ext_stroke_w}" stroke-linejoin="round" transform="translate({}, {})" opacity="{}">{escaped}</text>"#,
                    l.color, l.color, l.dx, l.dy, l.opacity
                ));
            }
            if let Some(ref osc) = outer_stroke_color
                && outer_stroke_width > 0.0
            {
                let ow2 = outer_stroke_width * 2.0;
                content_svg.push_str(&format!(
                    r#"<text x="{cx}" y="{cy}" font-family="{font_family_attr}" font-size="{font_size}" font-weight="{font_weight}" {letter_spacing_attr} text-anchor="middle" dominant-baseline="central" fill="none" stroke="{osc}" stroke-width="{ow2}" stroke-linejoin="round">{escaped}</text>"#,
                ));
            }
            content_svg.push_str(&format!(
                r#"<text x="{cx}" y="{cy}" font-family="{font_family_attr}" font-size="{font_size}" font-weight="{font_weight}" {letter_spacing_attr} text-anchor="middle" dominant-baseline="central" fill="{front_fill}" stroke="{inner_col}" stroke-width="{inner_w}" paint-order="stroke fill" stroke-linejoin="round">{escaped}</text>"#,
            ));
        }
        content_svg.push_str("</g>");
    }

    // Pad viewBox to preserve `overflow="visible"` (extrusion / arc / tall glyphs).
    let pad = (ext_depth + outer_stroke_width * 2.0 + font_size * 0.6)
        .ceil()
        .clamp(16.0, 256.0);
    let vb_x = -pad;
    let vb_y = -pad;
    let vb_w = width + pad * 2.0;
    let vb_h = height + pad * 2.0;

    let path_def = if is_curved {
        format!(r#"<path id="curve-path" d="{curve_path_d}" fill="none" />"#)
    } else {
        String::new()
    };

    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{vb_w}" height="{vb_h}" viewBox="{vb_x} {vb_y} {vb_w} {vb_h}"><defs>{gradient_svg}{path_def}</defs><g>{content_svg}</g></svg>"#
    );

    // Rasterize at native viewBox resolution once and cache across animation frames.
    let pw = vb_w.ceil().clamp(1.0, 4096.0) as u32;
    let ph = vb_h.ceil().clamp(1.0, 4096.0) as u32;
    let mut hasher = DefaultHasher::new();
    svg.hash(&mut hasher);
    let key = (hasher.finish(), pw, ph);

    let local = if let Some(cached) = cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .cloned()
    {
        cached
    } else {
        let opts = resvg::usvg::Options {
            fontdb: Arc::clone(fontdb),
            ..resvg::usvg::Options::default()
        };
        let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &opts) else {
            return;
        };
        let Some(mut pm) = Pixmap::new(pw, ph) else {
            return;
        };
        let sx = pw as f32 / vb_w;
        let sy = ph as f32 / vb_h;
        resvg::render(&tree, Transform::from_scale(sx, sy), &mut pm.as_mut());
        let arc = Arc::new(pm);
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= 32 {
            guard.clear();
        }
        guard.insert(key, Arc::clone(&arc));
        arc
    };

    let sx = pw as f32 / vb_w;
    let sy = ph as f32 / vb_h;
    let paint = PixmapPaint {
        opacity: layer_opacity.clamp(0.0, 1.0),
        quality: tiny_skia::FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    let tf = transform
        .pre_translate(-pad, -pad)
        .pre_scale(1.0 / sx, 1.0 / sy);
    pixmap.draw_pixmap(0, 0, local.as_ref().as_ref(), &paint, tf, None);
}
