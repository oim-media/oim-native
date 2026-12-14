// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

use crate::color::ColorContext;
use crate::effects::gaussian_blur;
use crate::paint::build_paint;
use crate::woff::decode_font_to_sfnt;
use base64::Engine as _;
use cosmic_text::{
    Align, Attrs, Buffer, Color as CosmicColor, Family, FontSystem, Metrics, Shaping, Style,
    SwashCache, Weight, Wrap,
};
use serde_json::Value;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Transform};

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

    // Parse inline `{mark}...{/mark}` spans into rich segments if `text.marks` is present
    let marks_map = text_block.get("marks").and_then(Value::as_object);
    let mut segments = parse_marked_segments(&text, marks_map);

    // Text transform (applied per segment so mark byte ranges stay exact)
    if let Some(tr) = text_block.get("transform").and_then(Value::as_str) {
        for (seg, _) in &mut segments {
            *seg = match tr {
                "uppercase" => seg.to_uppercase(),
                "lowercase" => seg.to_lowercase(),
                "capitalize" => capitalize_words(seg),
                _ => std::mem::take(seg),
            };
        }
    }

    let mut mark_byte_ranges: Vec<(usize, usize, String)> = Vec::new();
    let mut plain_text = String::new();
    for (seg, mk) in &segments {
        let start = plain_text.len();
        plain_text.push_str(seg);
        let end = plain_text.len();
        if let Some(key) = mk {
            mark_byte_ranges.push((start, end, key.clone()));
        }
    }
    text = plain_text;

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

    // Resolve text fill (color OR gradient)
    let first_fill = layer
        .get("fills")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first());
    let gradient_fill = first_fill.filter(|f| f.get("kind").and_then(Value::as_str) == Some("gradient"));

    let fill_color = first_fill
        .and_then(|f| {
            if f.get("kind").and_then(Value::as_str) == Some("color") {
                let op = f.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                colors.resolve_color(f.get("value")?, op * layer_opacity)
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            let mut c = Color::WHITE;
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

    let base_attrs = Attrs::new()
        .family(Family::Name(family_name))
        .weight(Weight(weight_num))
        .style(if italic { Style::Italic } else { Style::Normal })
        .color(cosmic_color);

    if marks_map.is_some() && segments.len() > 1 {
        let rich: Vec<(&str, Attrs)> = segments
            .iter()
            .map(|(seg, mark_key)| {
                let mut a = base_attrs.clone();
                if let Some(mk) = mark_key
                    && let Some(mobj) = marks_map.and_then(|m| m.get(mk))
                    && let Some(cval) = mobj.get("color")
                    && let Some(col) = colors.resolve_color(cval, layer_opacity)
                {
                    let u = col.to_color_u8();
                    a = a.color(CosmicColor::rgba(u.red(), u.green(), u.blue(), u.alpha()));
                }
                (seg.as_str(), a)
            })
            .collect();
        buffer.set_rich_text(font_system, rich, &base_attrs, Shaping::Advanced, Some(align));
    } else {
        buffer.set_text(font_system, &text, &base_attrs, Shaping::Advanced);
        for line in buffer.lines.iter_mut() {
            line.set_align(Some(align));
        }
    }
    buffer.shape_until_scroll(font_system, false);

    // Render into a local premultiplied pixmap sized to the scaled box, then composite with full transform
    let Some(mut local) = Pixmap::new(render_w, render_h) else {
        return;
    };

    // Draw inline mark-level highlights (`marks[key].highlight`, e.g. `{key}DARK COCOA{/key}`)
    if let Some(marks) = marks_map
        && !mark_byte_ranges.is_empty()
    {
        for (m_start, m_end, m_key) in &mark_byte_ranges {
            let Some(hl) = marks.get(m_key).and_then(|m| m.get("highlight")) else {
                continue;
            };
            if !hl.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
                continue;
            }
            let Some(hl_col) = hl
                .get("color")
                .and_then(|c| colors.resolve_color(c, layer_opacity))
            else {
                continue;
            };
            let mut hp = Paint::default();
            hp.set_color(hl_col);
            hp.anti_alias = true;
            let is_marker = hl.get("style").and_then(Value::as_str) == Some("marker");
            let pad_x = font_size * scale * 0.14;
            for run in buffer.layout_runs() {
                let mut x0 = f32::INFINITY;
                let mut x1 = f32::NEG_INFINITY;
                for g in run.glyphs {
                    if g.end > *m_start && g.start < *m_end {
                        x0 = x0.min(g.x);
                        x1 = x1.max(g.x + g.w);
                    }
                }
                if x1 > x0 {
                    let top = if is_marker {
                        run.line_top + run.line_height * 0.45
                    } else {
                        run.line_top
                    };
                    let height = if is_marker {
                        run.line_height * 0.52
                    } else {
                        run.line_height
                    };
                    if let Some(rect) = Rect::from_xywh(
                        (x0 - pad_x).max(0.0),
                        top,
                        (x1 - x0) + pad_x * 2.0,
                        height,
                    ) {
                        local.fill_path(
                            &PathBuilder::from_rect(rect),
                            &hp,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }
        }
    }

    // Draw text-level highlight (`box` / `marker`) behind glyphs if enabled
    if let Some(hl) = text_block.get("highlight")
        && hl.get("enabled").and_then(Value::as_bool).unwrap_or(true)
        && let Some(cval) = hl.get("color")
        && let Some(hl_col) = colors.resolve_color(cval, layer_opacity)
    {
        let mut hp = tiny_skia::Paint::default();
        hp.set_color(hl_col);
        hp.anti_alias = true;
        let is_marker = hl.get("style").and_then(Value::as_str) == Some("marker");
        for run in buffer.layout_runs() {
            let pad_x = font_size * scale * 0.18;
            let top = if is_marker {
                run.line_top + run.line_height * 0.45
            } else {
                run.line_top
            };
            let height = if is_marker {
                run.line_height * 0.52
            } else {
                run.line_height
            };
            let (hx, hw) = if is_marker {
                let x0 = run.glyphs.first().map_or(0.0, |g| g.x);
                let x1 = run.glyphs.last().map_or(0.0, |g| g.x + g.w);
                ((x0 - pad_x).max(0.0), (x1 - x0) + pad_x * 2.0)
            } else {
                // "box" style spans the full text container width
                (0.0, render_w as f32)
            };
            if hw > 0.0
                && let Some(rect) = Rect::from_xywh(hx, top, hw, height)
            {
                let path = PathBuilder::from_rect(rect);
                local.fill_path(&path, &hp, FillRule::Winding, Transform::identity(), None);
            }
        }
    }

    // Draw `decoration` (`underline` / `line-through`)
    if let Some(dec) = text_block.get("decoration").and_then(Value::as_str)
        && (dec.contains("underline") || dec.contains("line-through"))
    {
        let mut dp = tiny_skia::Paint::default();
        dp.set_color(fill_color);
        let thick = (font_size * scale * 0.08).max(1.5);
        for run in buffer.layout_runs() {
            let x0 = run.glyphs.first().map_or(0.0, |g| g.x);
            let x1 = run.glyphs.last().map_or(0.0, |g| g.x + g.w);
            if x1 <= x0 {
                continue;
            }
            if dec.contains("underline") {
                let y = run.line_y + font_size * scale * 0.12;
                if let Some(rect) = Rect::from_xywh(x0, y, x1 - x0, thick) {
                    local.fill_path(&PathBuilder::from_rect(rect), &dp, FillRule::Winding, Transform::identity(), None);
                }
            }
            if dec.contains("line-through") {
                let y = run.line_y - font_size * scale * 0.3;
                if let Some(rect) = Rect::from_xywh(x0, y, x1 - x0, thick) {
                    local.fill_path(&PathBuilder::from_rect(rect), &dp, FillRule::Winding, Transform::identity(), None);
                }
            }
        }
    }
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

    // If text uses a gradient fill, apply gradient across the actual rendered text height (matching CSS background-clip: text)
    if let Some(gfill) = gradient_fill {
        let mut min_y = render_h;
        let mut max_y = 0u32;
        let ldata_ro = local.data();
        for y in 0..render_h {
            let row_start = (y * render_w * 4) as usize;
            let row_end = row_start + (render_w * 4) as usize;
            if ldata_ro[row_start..row_end]
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[3] > 0)
            {
                min_y = min_y.min(y);
                max_y = max_y.max(y + 1);
            }
        }
        let grad_y = if min_y < max_y { min_y as f32 } else { 0.0 };
        let grad_h = if min_y < max_y {
            (max_y - min_y) as f32
        } else {
            (box_h * scale).max(font_size * scale)
        };
        if let Some(paint) = build_paint(gfill, colors, render_w as f32, grad_h, layer_opacity)
            && let Some(mut grad_pm) = Pixmap::new(render_w, render_h)
            && let Some(rect) = Rect::from_xywh(0.0, 0.0, render_w as f32, grad_h)
        {
            let path = PathBuilder::from_rect(rect);
            grad_pm.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::from_translate(0.0, grad_y),
                None,
            );
            let gdata = grad_pm.data();
            let ldata = local.data_mut();
            for (gp, lp) in gdata
                .as_chunks::<4>()
                .0
                .iter()
                .zip(ldata.as_chunks_mut::<4>().0.iter_mut())
            {
                let a = lp[3] as u16;
                if a == 0 {
                    continue;
                }
                lp[0] = ((gp[0] as u16 * a + 127) / 255) as u8;
                lp[1] = ((gp[1] as u16 * a + 127) / 255) as u8;
                lp[2] = ((gp[2] as u16 * a + 127) / 255) as u8;
                lp[3] = ((gp[3] as u16 * a + 127) / 255) as u8;
            }
        }
    }

    // Text drop shadows (`layer.effects` with `kind == "shadow"`)
    if let Some(effects) = layer.get("effects").and_then(Value::as_array) {
        let inv_scale = 1.0 / scale;
        for fx in effects {
            if fx.get("kind").and_then(Value::as_str) == Some("shadow")
                && !fx.get("inner").and_then(Value::as_bool).unwrap_or(false)
            {
                let sx = fx.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let sy = fx.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let blur = fx.get("blur").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let op = fx.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                let col = fx
                    .get("color")
                    .and_then(|c| colors.resolve_color(c, op * layer_opacity))
                    .unwrap_or(Color::BLACK);
                let u = col.to_color_u8();
                let pad = ((blur * 1.5) * scale).ceil().clamp(0.0, 64.0) as u32;
                let sw = render_w + pad * 2;
                let sh = render_h + pad * 2;
                if let Some(mut shadow_pm) = Pixmap::new(sw, sh) {
                    let ldata = local.data();
                    let sdata = shadow_pm.data_mut();
                    for py in 0..render_h {
                        for px in 0..render_w {
                            let src_i = ((py * render_w + px) * 4) as usize;
                            let a = ldata[src_i + 3] as u16;
                            if a == 0 {
                                continue;
                            }
                            let dst_i = (((py + pad) * sw + (px + pad)) * 4) as usize;
                            let eff_a = (u.alpha() as u16 * a + 127) / 255;
                            sdata[dst_i] = ((u.red() as u16 * eff_a + 127) / 255) as u8;
                            sdata[dst_i + 1] = ((u.green() as u16 * eff_a + 127) / 255) as u8;
                            sdata[dst_i + 2] = ((u.blue() as u16 * eff_a + 127) / 255) as u8;
                            sdata[dst_i + 3] = eff_a as u8;
                        }
                    }
                    if blur > 0.1 {
                        gaussian_blur(&mut shadow_pm, (blur * 0.5) * scale);
                    }
                    let stf = transform
                        .pre_translate(sx - pad as f32 * inv_scale, sy - pad as f32 * inv_scale)
                        .pre_scale(inv_scale, inv_scale);
                    pixmap.draw_pixmap(0, 0, shadow_pm.as_ref(), &PixmapPaint::default(), stf, None);
                }
            }
        }
    }

    // Text outline strokes (`layer.strokes`) via circular dilation of glyph alpha
    if let Some(strokes) = layer.get("strokes").and_then(Value::as_array) {
        let inv_scale = 1.0 / scale;
        for st in strokes {
            let width = st
                .get("width")
                .and_then(|w| resolve_scalar_f32(w, lang))
                .unwrap_or(0.0);
            if width <= 0.1 {
                continue;
            }
            let Some(col) = st
                .get("paint")
                .and_then(|p| p.get("value"))
                .and_then(|v| colors.resolve_color(v, layer_opacity))
            else {
                continue;
            };
            let u = col.to_color_u8();
            let rad = (width * scale).ceil().clamp(1.0, 24.0) as i32;
            let pad = rad as u32;
            let sw = render_w + pad * 2;
            let sh = render_h + pad * 2;
            if let Some(mut stroke_pm) = Pixmap::new(sw, sh) {
                let mut offsets: Vec<(i32, i32)> = Vec::new();
                let r2 = rad * rad;
                for dy in -rad..=rad {
                    for dx in -rad..=rad {
                        if dx * dx + dy * dy <= r2 {
                            offsets.push((dx, dy));
                        }
                    }
                }
                let ldata = local.data();
                let sdata = stroke_pm.data_mut();
                for py in 0..render_h as i32 {
                    for px in 0..render_w as i32 {
                        let a = ldata[((py as u32 * render_w + px as u32) * 4 + 3) as usize];
                        if a == 0 {
                            continue;
                        }
                        for &(dx, dy) in &offsets {
                            let tx = (px + rad + dx) as u32;
                            let ty = (py + rad + dy) as u32;
                            let di = ((ty * sw + tx) * 4) as usize;
                            if a > sdata[di + 3] {
                                let eff_a = (u.alpha() as u16 * a as u16 + 127) / 255;
                                sdata[di] = ((u.red() as u16 * eff_a + 127) / 255) as u8;
                                sdata[di + 1] = ((u.green() as u16 * eff_a + 127) / 255) as u8;
                                sdata[di + 2] = ((u.blue() as u16 * eff_a + 127) / 255) as u8;
                                sdata[di + 3] = eff_a as u8;
                            }
                        }
                    }
                }
                let stf = transform
                    .pre_translate(-(pad as f32) * inv_scale, -(pad as f32) * inv_scale)
                    .pre_scale(inv_scale, inv_scale);
                pixmap.draw_pixmap(0, 0, stroke_pm.as_ref(), &PixmapPaint::default(), stf, None);
            }
        }
    }

    // Artistic 3D extrusion (`text.artistic.extrusion`): stamp offset copies behind the text
    if let Some(ext) = text_block
        .get("artistic")
        .and_then(|a| a.get("extrusion"))
    {
        let depth = ext.get("depth").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 64.0) as i32;
        if depth > 0 {
            let angle_deg = ext.get("angle").and_then(Value::as_f64).unwrap_or(45.0) as f32;
            let rad = angle_deg.to_radians();
            let dx = rad.cos();
            let dy = rad.sin();
            let ext_col = ext
                .get("color")
                .and_then(|c| colors.resolve_color(c, layer_opacity))
                .unwrap_or(Color::BLACK);
            let u = ext_col.to_color_u8();
            let shading = ext.get("shading").and_then(Value::as_bool).unwrap_or(false);

            if let Some(mut stamp) = Pixmap::new(render_w, render_h) {
                let ldata = local.data();
                let sdata = stamp.data_mut();
                for (lp, sp) in ldata
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(sdata.as_chunks_mut::<4>().0.iter_mut())
                {
                    let a = lp[3] as u16;
                    if a == 0 {
                        continue;
                    }
                    let eff_a = (u.alpha() as u16 * a + 127) / 255;
                    sp[0] = ((u.red() as u16 * eff_a + 127) / 255) as u8;
                    sp[1] = ((u.green() as u16 * eff_a + 127) / 255) as u8;
                    sp[2] = ((u.blue() as u16 * eff_a + 127) / 255) as u8;
                    sp[3] = eff_a as u8;
                }
                let inv_scale = 1.0 / scale;
                for step in (1..=depth).rev() {
                    let op = if shading {
                        (1.0 - (step as f32 / (depth as f32 + 2.0)) * 0.45).clamp(0.2, 1.0)
                    } else {
                        1.0
                    };
                    let stf = transform
                        .pre_translate(dx * step as f32, dy * step as f32)
                        .pre_scale(inv_scale, inv_scale);
                    let pp = PixmapPaint {
                        opacity: op,
                        ..PixmapPaint::default()
                    };
                    pixmap.draw_pixmap(0, 0, stamp.as_ref(), &pp, stf, None);
                }
            }
        }
    }

    // Undo the `scale` baked into `local` when applying `transform`
    let inv_scale = 1.0 / scale;
    let tf = transform.pre_scale(inv_scale, inv_scale);
    let paint = PixmapPaint::default();
    pixmap.draw_pixmap(0, 0, local.as_ref(), &paint, tf, None);
}

fn parse_marked_segments(
    input: &str,
    marks: Option<&serde_json::Map<String, Value>>,
) -> Vec<(String, Option<String>)> {
    let Some(marks) = marks else {
        return vec![(input.to_string(), None)];
    };
    let mut out = Vec::new();
    let mut rest = input;
    while let Some(open) = rest.find('{') {
        if open > 0 {
            out.push((rest[..open].to_string(), None));
        }
        let after_open = &rest[open + 1..];
        let Some(close_tag) = after_open.find('}') else {
            out.push((rest[open..].to_string(), None));
            return out;
        };
        let tag = &after_open[..close_tag];
        let closing = format!("{{/{tag}}}");
        let body_start = &after_open[close_tag + 1..];
        if marks.contains_key(tag)
            && let Some(end_idx) = body_start.find(&closing)
        {
            out.push((body_start[..end_idx].to_string(), Some(tag.to_string())));
            rest = &body_start[end_idx + closing.len()..];
            continue;
        }
        out.push((rest[open..open + 1 + close_tag + 1].to_string(), None));
        rest = body_start;
    }
    if !rest.is_empty() {
        out.push((rest.to_string(), None));
    }
    out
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
