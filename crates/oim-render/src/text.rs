// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

use crate::color::ColorContext;
use crate::woff::decode_font_to_sfnt;
use base64::Engine as _;
use cosmic_text::{
    Align, Attrs, Buffer, Color as CosmicColor, Family, FontSystem, Metrics, Shaping, Style,
    SwashCache, Weight, Wrap,
};
use serde_json::Value;
use tiny_skia::{Color, Pixmap, PixmapPaint, Transform};

/// Build a `FontSystem` populated with all embedded fonts from the OIM document (WOFF/TTF/OTF)
/// plus system fonts as fallback.
pub fn build_font_system(meta: &Value) -> FontSystem {
    let mut fs = FontSystem::new();
    if let Some(fonts) = meta.get("fonts").and_then(Value::as_array) {
        for font in fonts {
            if let Some(b64) = font.get("data").and_then(Value::as_str)
                && let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(b64.trim())
                && let Some(sfnt) = decode_font_to_sfnt(&raw)
            {
                fs.db_mut().load_font_data(sfnt);
            }
        }
    }
    fs
}

/// Render a `text` layer onto `pixmap` using `cosmic-text`.
#[allow(clippy::too_many_arguments)]
pub fn render_text_layer(
    pixmap: &mut Pixmap,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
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
    let Some(content_val) = text_block.get("content") else {
        return;
    };
    let mut text = oim::resolve_content(content_val, lang);
    if text.is_empty() {
        return;
    }

    // Text transform
    if let Some(tr) = text_block.get("transform").and_then(Value::as_str) {
        text = match tr {
            "uppercase" => text.to_uppercase(),
            "lowercase" => text.to_lowercase(),
            "capitalize" => capitalize_words(&text),
            _ => text,
        };
    }

    let font_obj = text_block.get("font");
    let family_name = font_obj
        .and_then(|f| f.get("family"))
        .and_then(Value::as_str)
        .unwrap_or("Inter");
    let font_size = font_obj
        .and_then(|f| f.get("size"))
        .and_then(|s| resolve_scalar_f32(s, lang))
        .unwrap_or(24.0)
        .max(1.0);
    let weight_num = font_obj
        .and_then(|f| f.get("weight"))
        .and_then(|w| {
            w.as_u64().or_else(|| match w.as_str() {
                Some("bold") => Some(700),
                Some("semibold") => Some(600),
                Some("medium") => Some(500),
                Some("light") => Some(300),
                _ => w.as_str().and_then(|s| s.parse::<u64>().ok()),
            })
        })
        .unwrap_or(400)
        .clamp(100, 900) as u16;
    let italic = font_obj
        .and_then(|f| f.get("italic"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let line_height_mult = text_block
        .get("lineHeight")
        .and_then(|lh| {
            lh.as_f64()
                .or_else(|| lh.as_str().and_then(|s| s.parse::<f64>().ok()))
        })
        .map(|v| v as f32)
        .unwrap_or(1.2)
        .max(0.8);
    let line_height = font_size * line_height_mult;

    let align = match text_block.get("align").and_then(Value::as_str) {
        Some("center") => Align::Center,
        Some("right") => Align::Right,
        Some("justify") => Align::Justified,
        _ => Align::Left,
    };

    let layout_w = if box_w > 0.0 {
        box_w
    } else {
        text_block
            .get("maxWidth")
            .and_then(|v| resolve_scalar_f32(v, lang))
            .unwrap_or(1.0)
            .max(1.0)
    };

    // Resolve text fill color
    let fill_color = layer
        .get("fills")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|f| {
            if f.get("kind").and_then(Value::as_str) == Some("color") {
                let op = f.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                colors.resolve_color(f.get("value")?, op * layer_opacity)
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            let mut c = Color::BLACK;
            c.set_alpha(layer_opacity.clamp(0.0, 1.0));
            c
        });

    let rgba8 = fill_color.to_color_u8();
    let cosmic_color = CosmicColor::rgba(rgba8.red(), rgba8.green(), rgba8.blue(), rgba8.alpha());

    // Render at scaled font metrics if uniform scale is present, or draw into a local pixmap & composite
    let scale = (transform.sx.hypot(transform.ky)).max(0.01);
    let render_w = (layout_w * scale).ceil().max(1.0) as u32;
    let render_h = ((box_h.max(line_height * 4.0)) * scale).ceil().max(1.0) as u32;

    let metrics = Metrics::new(font_size * scale, line_height * scale);
    let mut buffer = Buffer::new(font_system, metrics);
    buffer.set_wrap(font_system, Wrap::WordOrGlyph);
    buffer.set_size(font_system, Some(render_w as f32), Some(render_h as f32));

    let attrs = Attrs::new()
        .family(Family::Name(family_name))
        .weight(Weight(weight_num))
        .style(if italic { Style::Italic } else { Style::Normal })
        .color(cosmic_color);

    buffer.set_text(font_system, &text, &attrs, Shaping::Advanced);
    for line in buffer.lines.iter_mut() {
        line.set_align(Some(align));
    }
    buffer.shape_until_scroll(font_system, false);

    // Render into a local premultiplied pixmap sized to the scaled box, then composite with full transform
    let Some(mut local) = Pixmap::new(render_w, render_h) else {
        return;
    };
    let lw = local.width() as i32;
    let lh = local.height() as i32;
    let data = local.data_mut();

    buffer.draw(font_system, swash_cache, cosmic_color, |x, y, w, h, color| {
        let a = color.a();
        if a == 0 || w == 0 || h == 0 {
            return;
        }
        let sr = color.r() as u32;
        let sg = color.g() as u32;
        let sb = color.b() as u32;
        let sa = a as u32;

        for dy in 0..h as i32 {
            let py = y + dy;
            if py < 0 || py >= lh {
                continue;
            }
            for dx in 0..w as i32 {
                let px = x + dx;
                if px < 0 || px >= lw {
                    continue;
                }
                let idx = ((py * lw + px) * 4) as usize;
                // Source premultiplied
                let sp_r = (sr * sa + 127) / 255;
                let sp_g = (sg * sa + 127) / 255;
                let sp_b = (sb * sa + 127) / 255;
                let inv_a = 255 - sa;
                data[idx] = (sp_r + (data[idx] as u32 * inv_a + 127) / 255).min(255) as u8;
                data[idx + 1] = (sp_g + (data[idx + 1] as u32 * inv_a + 127) / 255).min(255) as u8;
                data[idx + 2] = (sp_b + (data[idx + 2] as u32 * inv_a + 127) / 255).min(255) as u8;
                data[idx + 3] = (sa + (data[idx + 3] as u32 * inv_a + 127) / 255).min(255) as u8;
            }
        }
    });

    // Undo the `scale` baked into `local` when applying `transform`
    let inv_scale = 1.0 / scale;
    let tf = transform.pre_scale(inv_scale, inv_scale);
    let paint = PixmapPaint::default();
    pixmap.draw_pixmap(0, 0, local.as_ref(), &paint, tf, None);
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

fn capitalize_words(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut cap_next = true;
    for ch in s.chars() {
        if ch.is_whitespace() {
            cap_next = true;
            out.push(ch);
        } else if cap_next {
            for uc in ch.to_uppercase() {
                out.push(uc);
            }
            cap_next = false;
        } else {
            out.push(ch);
        }
    }
    out
}
