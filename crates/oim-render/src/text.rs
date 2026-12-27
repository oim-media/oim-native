// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

use crate::artistic::escape_xml;
use crate::color::{ColorContext, parse_css_color};
use crate::color_font::ColorGlyphs;
use crate::effects::{GLOW_FALLBACK, MAX_LAYER_FILTERS, gaussian_blur};
use crate::paint::build_paint;
use crate::woff::load_embedded_fonts;
use cosmic_text::{
    Align, Attrs, Buffer, CacheKeyFlags, Color as CosmicColor, Command, Family, FeatureTag, FontFeatures,
    FontSystem, Metrics, Shaping, Stretch, Style, SwashCache, Weight, Wrap, fontdb,
};
use serde_json::Value;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};
use tiny_skia::{
    Color, FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform,
};

pub struct CachedTextLayer {
    pub pixmap: Pixmap,
    /// From the corner of the pixmap to the box of the text.
    pub pad: (f32, f32),
    pub scale: f32,
}

/// How tall a text may be, in device pixels.
const MAX_SIDE: f32 = 4096.0;

pub type TextLayerCache = Mutex<HashMap<(u64, u32, u32), Arc<CachedTextLayer>>>;

fn base_system_cosmic_db() -> &'static cosmic_text::fontdb::Database {
    static BASE: OnceLock<cosmic_text::fontdb::Database> = OnceLock::new();
    BASE.get_or_init(|| {
        let mut db = cosmic_text::fontdb::Database::new();
        db.load_system_fonts();
        db
    })
}

/// `Attrs::metadata` of the glyphs the renderer has to thicken itself.
const FAKE_BOLD: usize = 1;

/// The face of the family nearest to what the text asks for, as a browser picks it: the layout
/// drops a family without that exact weight and slant. What the face lacks is faked.
fn nearest_face<'a>(
    db: &fontdb::Database,
    attrs: Attrs<'a>,
    family: &'a str,
    weight: u16,
    italic: bool,
) -> Attrs<'a> {
    let style = if italic { Style::Italic } else { Style::Normal };
    let query = fontdb::Query {
        families: &[Family::Name(family)],
        weight: Weight(weight),
        stretch: Stretch::Normal,
        style,
    };
    let attrs = attrs.family(Family::Name(family)).weight(Weight(weight)).style(style);
    let Some(face) = db.query(&query).and_then(|id| db.face(id)) else {
        return attrs;
    };
    let mut attrs = attrs.weight(face.weight).style(face.style).stretch(face.stretch);
    if weight >= 600 && face.weight.0 < 600 {
        attrs = attrs.metadata(FAKE_BOLD);
    }
    if italic && face.style == Style::Normal {
        attrs = attrs.cache_key_flags(CacheKeyFlags::FAKE_ITALIC);
    }
    attrs
}

/// The size of the space that holds the room of a highlight, and the widest room.
const ROOM_SIZE: f32 = 0.1;
const MAX_ROOM: f32 = 1000.0;

/// Letters `em` further apart. As in CSS, they are then never joined in a ligature.
fn spaced(attrs: Attrs<'_>, em: f32) -> Attrs<'_> {
    if em == 0.0 || !em.is_finite() {
        return attrs;
    }
    let mut features = FontFeatures::new();
    features.disable(FeatureTag::STANDARD_LIGATURES).disable(FeatureTag::CONTEXTUAL_LIGATURES);
    attrs.letter_spacing(em.clamp(-10.0, 10.0)).font_features(features)
}

/// The first stroke of a text with a flat colour: its width in canvas units, and that colour.
fn text_stroke(layer: &Value, colors: &ColorContext, lang: &str) -> Option<(f32, Color)> {
    layer.get("strokes")?.as_array()?.iter().find_map(|stroke| {
        let color = colors.resolve_color(stroke.get("paint")?.get("value")?, 1.0)?;
        let width = resolve_scalar_f32(stroke.get("width")?, lang)?;
        (width > 0.0).then_some((width, color))
    })
}

/// How much thicker a browser draws the letters of a bold it fakes, as part of their size.
fn fake_bold_width(font_size: f32) -> f32 {
    let t = ((font_size - 9.0) / 27.0).clamp(0.0, 1.0);
    font_size * (1.0 / 24.0 + t * (1.0 / 32.0 - 1.0 / 24.0))
}

/// Paint the letters, their lines on whole pixels as browsers do. `Buffer::draw` would paint a
/// see-through colour as a solid one.
fn fill_letters(
    pixmap: &mut Pixmap,
    buffer: &Buffer,
    (fonts, cache): (&mut FontSystem, &mut SwashCache),
    (dx, dy): (f32, f32),
    color: CosmicColor,
) {
    let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
    let data = pixmap.data_mut();
    let mut painted: Vec<(fontdb::ID, String)> = Vec::new();
    for run in buffer.layout_runs() {
        let mut last = None;
        for glyph in run.glyphs {
            if is_color_glyph(fonts, glyph) {
                // Its characters are shaped again, so the glyphs they share are drawn once.
                if last.replace(glyph.start) != Some(glyph.start) {
                    let c = glyph.color_opt.unwrap_or(color);
                    let text = format!(
                        r##"<text x="{}" y="{}" font-size="{}" fill="#{:02x}{:02x}{:02x}" xml:space="preserve">{}</text>"##,
                        glyph.x + glyph.x_offset * glyph.font_size + dx,
                        (run.line_y + dy).round() + glyph.y - glyph.y_offset * glyph.font_size,
                        glyph.font_size, c.r(), c.g(), c.b(),
                        escape_xml(run.text.get(glyph.start..glyph.end).unwrap_or_default()),
                    );
                    match painted.iter_mut().find(|(font, _)| *font == glyph.font_id) {
                        Some((_, texts)) => texts.push_str(&text),
                        None => painted.push((glyph.font_id, text)),
                    }
                }
                continue;
            }
            let place = glyph.physical((dx, (run.line_y + dy).round()), 1.0);
            let base = glyph.color_opt.unwrap_or(color);
            cache.with_pixels(fonts, place.cache_key, base, |x, y, c| {
                let alpha = (c.a() as u16 * base.a() as u16 + 127) / 255;
                let c = CosmicColor::rgba(c.r(), c.g(), c.b(), alpha as u8);
                blend_glyph_rect(data, w, h, place.x + x, place.y + y, 1, 1, c);
            });
        }
    }
    for (font, texts) in painted {
        paint_color_glyphs(pixmap, fonts, font, &texts);
    }
}

/// Whether the font paints that glyph with gradients, which the text engine does not know.
fn is_color_glyph(fonts: &mut FontSystem, glyph: &cosmic_text::LayoutGlyph) -> bool {
    let font = fonts.get_font(glyph.font_id);
    font.is_some_and(|font| {
        let table = font.as_swash().table(u32::from_be_bytes(*b"COLR"));
        table.and_then(ColorGlyphs::new).is_some_and(|glyphs| glyphs.contains(glyph.glyph_id))
    })
}

/// Paint `<text>` elements with one font. shortcut: sweep gradients and the axes of a variable
/// colour font are not applied, `usvg` knows neither.
fn paint_color_glyphs(pixmap: &mut Pixmap, fonts: &FontSystem, font: fontdb::ID, texts: &str) {
    use resvg::usvg;
    let Some(face) = fonts.db().face(font) else { return };
    let source = match &face.source {
        fontdb::Source::Binary(data) => usvg::fontdb::Source::Binary(Arc::clone(data)),
        fontdb::Source::SharedFile(_, data) => usvg::fontdb::Source::Binary(Arc::clone(data)),
        fontdb::Source::File(path) => usvg::fontdb::Source::File(path.clone()),
    };
    let mut options = usvg::Options::default();
    let db = options.fontdb_mut();
    db.load_font_source(source);
    let Some((family, weight)) =
        db.faces().nth(face.index as usize).and_then(|f| Some((f.families.first()?.0.clone(), f.weight.0)))
    else {
        return;
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}"><g font-family="'{}'" font-weight="{weight}">{texts}</g></svg>"#,
        pixmap.width(),
        pixmap.height(),
        escape_xml(&family.replace(['\'', '\\'], "")),
    );
    if let Ok(tree) = usvg::Tree::from_str(&svg, &options) {
        resvg::render(&tree, Transform::identity(), &mut pixmap.as_mut());
    }
}

/// Stroke the outline of each letter with the width and colour `pen` gives it.
#[allow(clippy::too_many_arguments)]
fn stroke_letters(
    pixmap: &mut Pixmap,
    buffer: &Buffer,
    (fonts, cache): (&mut FontSystem, &mut SwashCache),
    (dx, dy): (f32, f32),
    pen: impl Fn(&cosmic_text::LayoutGlyph) -> Option<(f32, Color)>,
) {
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            let Some((width, color)) = pen(glyph) else { continue };
            if is_color_glyph(fonts, glyph) {
                continue;
            }
            let place = glyph.physical((dx, (run.line_y + dy).round()), 1.0);
            let Some(outline) = cache.get_outline_commands(fonts, place.cache_key) else { continue };
            let mut path = PathBuilder::new();
            for command in outline {
                match command {
                    Command::MoveTo(p) => path.move_to(p.x, -p.y),
                    Command::LineTo(p) => path.line_to(p.x, -p.y),
                    Command::QuadTo(c, p) => path.quad_to(c.x, -c.y, p.x, -p.y),
                    Command::CurveTo(a, b, p) => path.cubic_to(a.x, -a.y, b.x, -b.y, p.x, -p.y),
                    Command::Close => path.close(),
                }
            }
            // The outline comes upright: the text engine only leans the letter it paints, 14 degrees.
            let leans = place.cache_key.flags.contains(CacheKeyFlags::FAKE_ITALIC);
            let slant = if leans { -14_f32.to_radians().tan() } else { 0.0 };
            let lean = Transform::from_row(1.0, 0.0, slant, 1.0, 0.0, 0.0);
            let Some(path) = path.finish().and_then(|p| p.transform(lean)) else { continue };
            let mut paint = Paint::default();
            paint.set_color(color);
            let stroke = Stroke { width, ..Stroke::default() };
            let (x, y) = (place.x as f32 + place.cache_key.x_bin.as_float(), place.y as f32);
            pixmap.stroke_path(&path, &paint, &stroke, Transform::from_translate(x, y), None);
        }
    }
}

/// The pen that thickens the letters marked as `FAKE_BOLD` with their own colour.
fn bold_pen(
    font_size: f32,
    scale: f32,
    color: CosmicColor,
) -> impl Fn(&cosmic_text::LayoutGlyph) -> Option<(f32, Color)> {
    move |glyph| {
        let c = glyph.color_opt.unwrap_or(color);
        (glyph.metadata == FAKE_BOLD).then(|| {
            (fake_bold_width(font_size) * scale, Color::from_rgba8(c.r(), c.g(), c.b(), c.a()))
        })
    }
}

/// Build a `FontSystem` populated with all embedded fonts from the OIM document (WOFF/TTF/OTF)
/// plus cached system fonts as fallback (avoids rescanning OS font directories per document).
pub fn build_font_system(meta: &Value) -> FontSystem {
    let mut db = base_system_cosmic_db().clone();
    load_embedded_fonts!(db, meta);
    FontSystem::new_with_locale_and_db("en-US".to_string(), db)
}

/// A shadow of the letters, in canvas units. `blur` is that of CSS: twice the standard deviation.
struct TextShadow {
    x: f32,
    y: f32,
    blur: f32,
    color: Color,
}

/// The shadows a text casts. A glow is two of them, as on the web.
fn text_shadows(layer: &Value, colors: &ColorContext) -> Vec<TextShadow> {
    let effects = layer.get("effects").and_then(Value::as_array);
    let mut shadows = Vec::new();
    for fx in effects.into_iter().flatten().take(MAX_LAYER_FILTERS) {
        let number = |key: &str| fx.get(key).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let color = |opacity| fx.get("color").and_then(|c| colors.resolve_color(c, opacity));
        match fx.get("kind").and_then(Value::as_str) {
            Some("shadow") if fx.get("inner").and_then(Value::as_bool) != Some(true) => {
                let opacity = fx.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                let color = color(opacity).unwrap_or(Color::BLACK);
                shadows.push(TextShadow { x: number("x"), y: number("y"), blur: number("blur"), color });
            }
            Some("glow") => {
                let color = color(1.0).or_else(|| parse_css_color(GLOW_FALLBACK)).unwrap_or(Color::BLACK);
                let radius = number("radius");
                shadows.extend([0.4, 1.0].map(|part| TextShadow { x: 0.0, y: 0.0, blur: radius * part, color }));
            }
            _ => {}
        }
    }
    shadows
}

/// The colour of a mark or of its highlight: that of its role in the active palette, or its own.
fn role_color(colors: &ColorContext, mark: &Value, opacity: f32) -> Option<Color> {
    let role = mark.get("colorRole").and_then(Value::as_str).filter(|role| colors.vars.contains_key(*role));
    match role {
        Some(role) => colors.resolve_color(&serde_json::json!({ "var": role }), opacity),
        None => colors.resolve_color(mark.get("color")?, opacity),
    }
}

/// Render a `text` layer onto `pixmap` using `cosmic-text` (with per-layer pixmap + shadow cache).
#[allow(clippy::too_many_arguments)]
pub fn render_text_layer(
    pixmap: &mut Pixmap,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    text_cache: &TextLayerCache,
    layer: &Value,
    lang: &str,
    palette_key: &str,
    colors: &ColorContext,
    box_w: f32,
    box_h: f32,
    transform: Transform,
    layer_opacity: f32,
) {
    let scale = (transform.sx.hypot(transform.ky)).max(0.01);
    let scale_q = (scale * 100.0).round() as u32;
    let mut hasher = DefaultHasher::new();
    layer.get("id").and_then(Value::as_str).unwrap_or("").hash(&mut hasher);
    lang.hash(&mut hasher);
    palette_key.hash(&mut hasher);
    scale_q.hash(&mut hasher);
    let cache_key = (
        hasher.finish(),
        (box_w * 10.0).round() as u32,
        (box_h * 10.0).round() as u32,
    );
    if let Some(cached) = text_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&cache_key)
        .cloned()
    {
        draw_text(pixmap, &cached, transform, layer_opacity);
        return;
    }

    // Build layer at opacity 1.0 into a cached padded pixmap, then composite with `layer_opacity`.
    let build_opacity = 1.0_f32;
    // The layout panics without a single font to fall back to.
    if font_system.db().is_empty() {
        return;
    }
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

    // Drop cap (`text.dropCap`): split first letter from segments if enabled
    let drop_cap_cfg = text_block
        .get("dropCap")
        .filter(|dc| dc.get("enabled").and_then(Value::as_bool).unwrap_or(false));
    let mut drop_cap_letter: Option<String> = None;
    if drop_cap_cfg.is_some() {
        for (seg, _) in &mut segments {
            if let Some(ch) = seg.chars().next() {
                drop_cap_letter = Some(ch.to_string());
                seg.drain(..ch.len_utf8());
                break;
            }
        }
        segments.retain(|(seg, _)| !seg.is_empty());
    }

    // The room a highlight leaves on each side of its words, held by a space that keeps to them.
    let highlight_room = |key: &Option<String>| {
        let highlight = marks_map?.get(key.as_ref()?)?.get("highlight")?;
        let room = highlight.get("paddingX").and_then(Value::as_f64).unwrap_or(4.0) as f32;
        (highlight.get("enabled").and_then(Value::as_bool) != Some(false) && room > 0.0).then_some(room)
    };
    let segments: Vec<(String, Option<String>, Option<f32>)> = segments
        .into_iter()
        .flat_map(|(seg, key)| {
            let room = highlight_room(&key).filter(|_| !seg.is_empty());
            let side = room.map(|r| ("\u{a0}".to_string(), None, Some(r.min(MAX_ROOM))));
            [side.clone(), Some((seg, key, None)), side].into_iter().flatten()
        })
        .collect();

    let mut mark_byte_ranges: Vec<(usize, usize, String)> = Vec::new();
    let mut plain_text = String::new();
    for (seg, mk, _) in &segments {
        let start = plain_text.len();
        plain_text.push_str(seg);
        let end = plain_text.len();
        if let Some(key) = mk {
            mark_byte_ranges.push((start, end, key.clone()));
        }
    }
    text = plain_text;

    let font_obj = text_block.get("font");
    let explicit_family = font_obj.and_then(|f| f.get("family")).and_then(Value::as_str);
    let family_name = explicit_family.unwrap_or("Inter");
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
        .unwrap_or(1.25)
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
                colors.resolve_color(f.get("value")?, op * build_opacity)
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            let mut c = Color::BLACK;
            c.set_alpha(build_opacity);
            c
        });

    let rgba8 = fill_color.to_color_u8();
    let cosmic_color = CosmicColor::rgba(rgba8.red(), rgba8.green(), rgba8.blue(), rgba8.alpha());

    // Render at scaled font metrics into a local pixmap & composite (clamped to prevent OOM)
    let mut render_w = ((layout_w * scale).ceil().clamp(1.0, MAX_SIDE)) as u32;

    // If dropCap is active, measure the big floated first letter on the left and indent the body text
    let mut body_offset_x: f32 = 0.0;
    // What the box has of a pixel to the right and below: the letters are drawn there from the start,
    // so that copying them to the canvas does not blur them.
    let upright = transform.kx.abs() + transform.ky.abs() < 1e-4 && transform.sx > 0.0 && transform.sy > 0.0;
    let (part_x, part_y) = if upright { (transform.tx.rem_euclid(1.0), transform.ty.rem_euclid(1.0)) } else { (0.0, 0.0) };
    let mut dc_buffer_opt: Option<(Buffer, CosmicColor, f32)> = None;
    if let (Some(dc), Some(letter)) = (drop_cap_cfg, drop_cap_letter.as_deref()) {
        let dc_lines = dc.get("lines").and_then(Value::as_u64).unwrap_or(2);
        let dc_scale = if dc_lines == 3 { 3.2_f32 } else { 2.2_f32 };
        let dc_font_size = font_size * dc_scale;
        let dc_line_height = dc_font_size * 0.85;
        let dc_margin_right = dc
            .get("marginRight")
            .and_then(Value::as_f64)
            .unwrap_or(8.0) as f32;
        let dc_family = dc
            .get("fontFamily")
            .and_then(Value::as_str)
            .unwrap_or(family_name);
        let dc_col = dc
            .get("color")
            .and_then(|c| colors.resolve_color(c, build_opacity))
            .unwrap_or(fill_color);
        let du = dc_col.to_color_u8();
        let dc_cosmic = CosmicColor::rgba(du.red(), du.green(), du.blue(), du.alpha());

        let dc_metrics = Metrics::new(dc_font_size * scale, dc_line_height * scale);
        let mut dc_buf = Buffer::new(font_system, dc_metrics);
        dc_buf.set_wrap(font_system, Wrap::None);
        dc_buf.set_size(font_system, Some(render_w as f32), Some(MAX_SIDE));
        let dc_attrs =
            nearest_face(font_system.db(), Attrs::new(), dc_family, 700, false).color(dc_cosmic);
        dc_buf.set_text(font_system, letter, &dc_attrs, Shaping::Advanced);
        dc_buf.shape_until_scroll(font_system, false);

        let letter_w = dc_buf
            .layout_runs()
            .next()
            .map_or(dc_font_size * scale * 0.6, |r| r.line_w);
        body_offset_x = (letter_w + dc_margin_right * scale).min((render_w as f32) * 0.6);
        dc_buffer_opt = Some((dc_buf, dc_cosmic, dc_line_height * scale));
    }

    let body_w = (render_w as f32 - body_offset_x).max(1.0);
    let metrics = Metrics::new(font_size * scale, line_height * scale);
    let mut buffer = Buffer::new(font_system, metrics);
    // As on the web, a word wider than its box stays whole.
    buffer.set_wrap(font_system, Wrap::Word);
    buffer.set_size(font_system, Some(body_w), Some(MAX_SIDE));

    let default_family = if explicit_family.is_none() {
        let db = font_system.db();
        if db.faces().any(|f| {
            f.families
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case("Arial"))
        }) {
            Family::Name("Arial")
        } else if db.faces().any(|f| {
            f.families
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case("Liberation Sans"))
        }) {
            Family::Name("Liberation Sans")
        } else {
            Family::SansSerif
        }
    } else {
        Family::SansSerif
    };

    let base_attrs = Attrs::new()
        .family(match explicit_family {
            Some(name) => Family::Name(name),
            None => default_family,
        })
        .weight(Weight(weight_num))
        .style(if italic { Style::Italic } else { Style::Normal })
        .color(cosmic_color);
    let base_attrs = match explicit_family {
        Some(name) => nearest_face(font_system.db(), base_attrs, name, weight_num, italic),
        None => base_attrs,
    };

    let spacing = text_block.get("letterSpacing").and_then(Value::as_f64).unwrap_or(0.0) as f32 / font_size;
    let base_attrs = spaced(base_attrs, spacing);

    if !mark_byte_ranges.is_empty() {
        let rich: Vec<(&str, Attrs)> = segments
            .iter()
            .map(|(seg, mark_key, room)| {
                let mut a = base_attrs.clone();
                if let Some(room) = room {
                    // As good as no letter, all of it spacing.
                    let sliver = Metrics::new(ROOM_SIZE, line_height * scale);
                    return (seg.as_str(), a.metrics(sliver).letter_spacing(room * scale / ROOM_SIZE));
                }
                let mark = mark_key.as_ref().and_then(|key| marks_map?.get(key));
                let on = |key| mark.and_then(|m| m.get(key)).and_then(Value::as_bool) == Some(true);
                if let Some(family) = explicit_family
                    && (on("bold") || on("italic"))
                {
                    let weight = if on("bold") { 700 } else { weight_num };
                    let plain = Attrs::new().color(cosmic_color);
                    a = nearest_face(font_system.db(), plain, family, weight, italic || on("italic"));
                    a = spaced(a, spacing);
                }
                if let Some(mobj) = mark
                    && let Some(col) = role_color(colors, mobj, build_opacity)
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

    // Then the lines take the width of that word, and the alignment says at which side of the box it leaves.
    // shortcut: a centred text with marks leaves the web's box only at the right; do the same when a work shows it.
    let widest = buffer.layout_runs().map(|run| run.line_w).fold(0.0, f32::max);
    let mut before = 0.0;
    if widest > body_w + 0.5 {
        buffer.set_size(font_system, Some(widest.ceil()), Some(MAX_SIDE));
        buffer.shape_until_scroll(font_system, false);
        before = match align {
            Align::Center => (widest.ceil() - body_w) * 0.5,
            Align::Right => widest.ceil() - body_w,
            _ => 0.0,
        };
        render_w = (body_offset_x + widest).ceil().clamp(1.0, MAX_SIDE) as u32;
    }
    let lines_w = render_w as f32;
    render_w += 1;
    body_offset_x += part_x;

    // Match CSS `display: flex; flex-direction: column; justify-content: center;`
    // when the layer specifies an explicit `box.height`.
    let has_explicit_box_h = layer
        .get("box")
        .and_then(|b| b.get("height"))
        .and_then(Value::as_f64)
        .is_some_and(|h| h > 0.0);
    let body_content_h = buffer
        .layout_runs()
        .last()
        .map_or(0.0, |r| r.line_top + r.line_height);
    let dc_content_h = dc_buffer_opt.as_ref().map_or(0.0, |(_, _, h)| *h);
    let total_content_h = body_content_h.max(dc_content_h);
    let above = if has_explicit_box_h && total_content_h > 0.0 {
        (box_h * scale - total_content_h) * 0.5
    } else {
        0.0
    };
    // Words that do not fit leave the box on both sides, so the pixmap starts that far above it.
    let lift = (-above).max(0.0).ceil();
    // Browsers count in whole units the ascent and descent of the font, and the room above them in
    // the line. The web player lays the canvas out at its own size and scales it afterwards.
    let font = buffer.layout_runs().find_map(|run| run.glyphs.first()).map(|g| g.font_id);
    let (ascent, descent) = font.map_or((0.0, 0.0), |id| ascent_and_descent(font_system, id));
    let (ascent, descent) = (ascent * font_size, descent * font_size);
    let room = |ascent: f32, descent: f32| (line_height - ascent - descent) * 0.5;
    let whole = room(ascent.round(), descent.round()).floor() + ascent.round() - room(ascent, descent) - ascent;
    let body_offset_y = above + lift + part_y + whole * scale;

    // Render into a local premultiplied pixmap sized to the scaled box, then composite with full transform
    let render_h = (box_h.max(line_height * 4.0) * scale).max(body_offset_y + total_content_h);
    let render_h = render_h.ceil().clamp(1.0, MAX_SIDE) as u32 + 1;
    let Some(mut local) = Pixmap::new(render_w, render_h) else {
        return;
    };

    // Draw floated drop cap letter at the left
    if let Some((dc_buf, dc_cosmic, _)) = &dc_buffer_opt {
        let dc_cosmic = *dc_cosmic;
        let at = (part_x, body_offset_y);
        fill_letters(&mut local, dc_buf, (font_system, swash_cache), at, dc_cosmic);
        let size = dc_buf.metrics().font_size / scale;
        let pen = bold_pen(size, scale, dc_cosmic);
        stroke_letters(&mut local, dc_buf, (font_system, swash_cache), at, pen);
    }

    // Draw inline mark-level highlights (`marks[key].highlight`, e.g. `{key}DARK COCOA{/key}`)
    if let Some(marks) = marks_map
        && !mark_byte_ranges.is_empty()
    {
        // Where each line starts in the text: its letters count from there.
        let mut line_starts = vec![0];
        for (i, line) in buffer.lines.iter().enumerate() {
            line_starts.push(line_starts[i] + line.text().len() + line.ending().as_str().len());
        }
        for (m_start, m_end, m_key) in &mark_byte_ranges {
            let Some(hl) = marks.get(m_key).and_then(|m| m.get("highlight")) else {
                continue;
            };
            if !hl.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
                continue;
            }
            let Some(hl_col) = role_color(colors, hl, build_opacity)
                .or_else(|| parse_css_color("rgba(245, 158, 11, 0.35)"))
            else {
                continue;
            };
            let mut hp = Paint::default();
            hp.set_color(hl_col);
            hp.anti_alias = true;
            let hl_style = hl.get("style").and_then(Value::as_str).unwrap_or("marker");
            let is_underline_thick = hl_style == "underline-thick";
            let pad_x = hl
                .get("paddingX")
                .and_then(Value::as_f64)
                .unwrap_or(4.0) as f32
                * scale;
            let pad_y = hl
                .get("paddingY")
                .and_then(Value::as_f64)
                .unwrap_or(2.0) as f32
                * scale;
            let border_radius = match hl_style {
                "pill" => 9999.0,
                "box" => 0.0,
                _ => hl
                    .get("borderRadius")
                    .and_then(Value::as_f64)
                    .unwrap_or(3.0) as f32
                    * scale,
            };
            for run in buffer.layout_runs() {
                let mut x0 = f32::INFINITY;
                let mut x1 = f32::NEG_INFINITY;
                let mut font = None;
                let from = line_starts.get(run.line_i).copied().unwrap_or(0);
                for g in run.glyphs {
                    if from + g.end > *m_start && from + g.start < *m_end {
                        x0 = x0.min(g.x);
                        x1 = x1.max(g.x + g.w);
                        font = font.or(Some(g.font_id));
                    }
                }
                if x1 > x0 {
                    // As in CSS, as tall as the font and not as the line.
                    let (above, below) = font.map_or((0.8, 0.2), |id| ascent_and_descent(font_system, id));
                    let em = font_size * scale;
                    let base = body_offset_y + run.line_y;
                    let bottom = base + below * em + pad_y;
                    let top = if is_underline_thick { bottom - em * 0.4 } else { base - above * em - pad_y };
                    let (top, height) = (top.max(0.0), bottom - top.max(0.0));
                    let rx = (body_offset_x + x0 - pad_x).max(0.0);
                    let rw = (x1 - x0) + pad_x * 2.0;
                    if let Some(path) = rounded_rect_path(rx, top, rw, height, border_radius) {
                        local.fill_path(&path, &hp, FillRule::Winding, Transform::identity(), None);
                    }
                }
            }
        }
    }

    // Draw text-level highlight (`box` / `marker` / `pill` / `underline-thick`) behind glyphs if enabled
    if let Some(hl) = text_block.get("highlight")
        && hl.get("enabled").and_then(Value::as_bool).unwrap_or(true)
        && let Some(cval) = hl.get("color")
        && let Some(hl_col) = colors.resolve_color(cval, build_opacity)
    {
        let mut hp = tiny_skia::Paint::default();
        hp.set_color(hl_col);
        hp.anti_alias = true;
        let hl_style = hl.get("style").and_then(Value::as_str).unwrap_or("box");
        let is_underline_thick = hl_style == "underline-thick";
        for run in buffer.layout_runs() {
            let (top, height) = if is_underline_thick {
                let h = font_size * scale * 0.4;
                (body_offset_y + run.line_top + run.line_height - h, h)
            } else {
                (body_offset_y + run.line_top, run.line_height)
            };
            let (hx, hw) = (part_x, lines_w);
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
        let thick = (font_size * scale * 0.075).max(1.5);
        for run in buffer.layout_runs() {
            let x0 = body_offset_x + run.glyphs.first().map_or(0.0, |g| g.x);
            let x1 = body_offset_x + run.glyphs.last().map_or(0.0, |g| g.x + g.w);
            if x1 <= x0 {
                continue;
            }
            if dec.contains("underline") {
                let y = body_offset_y + run.line_y + font_size * scale * 0.06;
                if let Some(rect) = Rect::from_xywh(x0, y, x1 - x0, thick) {
                    local.fill_path(&PathBuilder::from_rect(rect), &dp, FillRule::Winding, Transform::identity(), None);
                }
            }
            if dec.contains("line-through") {
                let y = body_offset_y + run.line_y - font_size * scale * 0.3;
                if let Some(rect) = Rect::from_xywh(x0, y, x1 - x0, thick) {
                    local.fill_path(&PathBuilder::from_rect(rect), &dp, FillRule::Winding, Transform::identity(), None);
                }
            }
        }
    }
    let at = (body_offset_x, body_offset_y);
    fill_letters(&mut local, &buffer, (font_system, swash_cache), at, cosmic_color);
    let pen = bold_pen(font_size, scale, cosmic_color);
    stroke_letters(&mut local, &buffer, (font_system, swash_cache), at, pen);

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
        if let Some(paint) = build_paint(gfill, colors, lines_w, grad_h, build_opacity)
            && let Some(mut grad_pm) = Pixmap::new(render_w, render_h)
            && let Some(rect) = Rect::from_xywh(0.0, 0.0, lines_w, grad_h)
        {
            let path = PathBuilder::from_rect(rect);
            grad_pm.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::from_translate(part_x, grad_y),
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

    // The stroke goes centred on the edge of the letters and over their fill, as `-webkit-text-stroke`
    // does, so half of it may leave the box.
    let mut edge = 0u32;
    if let Some((width, color)) = text_stroke(layer, colors, lang) {
        // As wide as the room around the letters allows.
        let width = (width * scale).min(128.0);
        edge = (width * 0.5).ceil() as u32 + 1;
        let Some(mut inked) = Pixmap::new(render_w + edge * 2, render_h + edge * 2) else {
            return;
        };
        let e = edge as i32;
        let source = PixmapPaint::default();
        inked.draw_pixmap(e, e, local.as_ref(), &source, Transform::identity(), None);
        let pen = |size: f32| {
            move |glyph: &cosmic_text::LayoutGlyph| {
                let bold = if glyph.metadata == FAKE_BOLD { fake_bold_width(size) } else { 0.0 };
                Some((width + bold * scale, color))
            }
        };
        let (left, top) = (edge as f32, edge as f32 + body_offset_y);
        if let Some((dc_buf, _, _)) = &dc_buffer_opt {
            let size = dc_buf.metrics().font_size / scale;
            let fonts = (&mut *font_system, &mut *swash_cache);
            stroke_letters(&mut inked, dc_buf, fonts, (left + part_x, top), pen(size));
        }
        let at = (left + body_offset_x, top);
        stroke_letters(&mut inked, &buffer, (font_system, swash_cache), at, pen(font_size));
        local = inked;
    }
    let (render_w, render_h) = (local.width(), local.height());

    // Composite shadows + extrusion + local glyphs into one cached padded pixmap
    let shadows = text_shadows(layer, colors);
    let max_pad = shadows
        .iter()
        .map(|s| ((s.blur * 1.5 + s.x.abs().max(s.y.abs())) * scale).ceil().clamp(0.0, 96.0))
        .fold(0.0, f32::max);
    let pad_u = max_pad.ceil() as u32;
    // From the corner of the pixmap to the box of the text.
    let to_box = ((pad_u + edge) as f32 + before + part_x, (pad_u + edge) as f32 + lift + part_y);
    let cw = render_w + pad_u * 2;
    let ch = render_h + pad_u * 2;
    let Some(mut composed) = Pixmap::new(cw, ch) else {
        return;
    };
    let origin_tf = Transform::from_translate(pad_u as f32, pad_u as f32);

    // The first one is on top.
    for TextShadow { x: sx, y: sy, blur, color } in shadows.into_iter().rev() {
        let u = color.to_color_u8();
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
            let stf = origin_tf.pre_translate(sx * scale - pad as f32, sy * scale - pad as f32);
            composed.draw_pixmap(0, 0, shadow_pm.as_ref(), &PixmapPaint::default(), stf, None);
        }
    }

    composed.draw_pixmap(0, 0, local.as_ref(), &PixmapPaint::default(), origin_tf, None);

    let cached = Arc::new(CachedTextLayer { pixmap: composed, pad: to_box, scale });
    draw_text(pixmap, &cached, transform, layer_opacity);

    let mut guard = text_cache.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= 64 {
        guard.clear();
    }
    guard.insert(cache_key, cached);
}

/// Copy a text already drawn to its place.
fn draw_text(pixmap: &mut Pixmap, text: &CachedTextLayer, transform: Transform, opacity: f32) {
    let k = 1.0 / text.scale;
    let tf = transform.pre_translate(-text.pad.0 * k, -text.pad.1 * k).pre_scale(k, k);
    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    pixmap.draw_pixmap(0, 0, text.pixmap.as_ref(), &paint, tf, None);
}

/// How far a font goes above and below its line, in parts of its size.
fn ascent_and_descent(fonts: &mut FontSystem, id: fontdb::ID) -> (f32, f32) {
    fonts.get_font(id).map_or((0.8, 0.2), |font| {
        let m = font.as_swash().metrics(&[]);
        let em = f32::from(m.units_per_em.max(1));
        (m.ascent / em, m.descent / em)
    })
}

#[allow(clippy::too_many_arguments)]
fn blend_glyph_rect(
    data: &mut [u8],
    lw: i32,
    lh: i32,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    color: CosmicColor,
) {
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
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
    if rad <= 0.5 {
        return Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }
    let k = 0.552_284_8 * rad;
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x + w - rad, y);
    pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
    pb.line_to(x + w, y + h - rad);
    pb.cubic_to(
        x + w,
        y + h - rad + k,
        x + w - rad + k,
        y + h,
        x + w - rad,
        y + h,
    );
    pb.line_to(x + rad, y + h);
    pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
    pb.finish()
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

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A text written with a font that is neither bold nor slanted: how much ink, and its pixels.
    fn ink(content: &str, font: Value) -> (u64, Vec<u8>) {
        let mut db = fontdb::Database::new();
        db.load_font_data(include_bytes!("../tests/data/fraunces.ttf").to_vec());
        ink_with(db, content, font)
    }

    fn ink_with(db: fontdb::Database, content: &str, mut font: Value) -> (u64, Vec<u8>) {
        font["family"] = json!("Fraunces");
        font["size"] = json!(60);
        paint(db, &json!({ "text": {
            "content": content, "font": font,
            "marks": { "b": { "bold": true }, "i": { "italic": true } },
        } }))
    }

    fn paint(db: fontdb::Database, layer: &Value) -> (u64, Vec<u8>) {
        paint_at(db, layer, Transform::identity())
    }

    fn paint_at(db: fontdb::Database, layer: &Value, transform: Transform) -> (u64, Vec<u8>) {
        let mut fonts = FontSystem::new_with_locale_and_db("en-US".into(), db);
        let mut pixmap = Pixmap::new(400, 100).unwrap();
        let colors = ColorContext::from_document(&Value::Null, None);
        render_text_layer(
            &mut pixmap,
            &mut fonts,
            &mut SwashCache::new(),
            &TextLayerCache::default(),
            layer,
            "en",
            "",
            &colors,
            400.0,
            100.0,
            transform,
            1.0,
        );
        (pixmap.data().iter().map(|v| *v as u64).sum(), pixmap.take())
    }

    #[test]
    fn a_text_without_any_font_is_left_out() {
        let (ink, _) = ink_with(fontdb::Database::new(), "Similar", json!({}));
        assert_eq!(ink, 0);
    }

    #[test]
    fn a_bold_or_italic_the_font_lacks_is_faked() {
        let (plain, upright) = ink("Similar", json!({}));
        assert!(plain > 0);
        let (bold, _) = ink("Similar", json!({ "weight": 700 }));
        assert!(bold as f64 > plain as f64 * 1.05, "{bold} {plain}");
        assert_eq!(ink("{b}Similar{/b}", json!({})).0, bold);

        let (_, slanted) = ink("Similar", json!({ "italic": true }));
        assert_ne!(slanted, upright);
        assert_eq!(ink("{i}Similar{/i}", json!({})).1, slanted);
    }

    #[test]
    fn a_faked_bold_leans_with_a_faked_italic() {
        let (_, lean) = ink("Sill", json!({ "italic": true }));
        let (_, both) = ink("Sill", json!({ "italic": true, "weight": 700 }));
        let dark = |pixels: &[u8], x: usize, y: usize| pixels[(y * 400 + x) * 4 + 3] > 100;
        let mut thicker = 0;
        for y in 3..97 {
            for x in (3..397).filter(|x| dark(&both, *x, y) && !dark(&lean, *x, y)) {
                thicker += 1;
                let near = (y - 3..=y + 3).any(|y| (x - 3..=x + 3).any(|x| dark(&lean, x, y)));
                assert!(near, "ink away from the letter at {x}, {y}");
            }
        }
        assert!(thicker > 0);
    }

    #[test]
    fn letter_spacing_moves_every_letter_apart() {
        let right = |content: &str, spacing: f64| {
            let mut db = fontdb::Database::new();
            db.load_font_data(include_bytes!("../tests/data/fraunces.ttf").to_vec());
            let (_, pixels) = paint(db, &json!({ "text": {
                "content": content, "letterSpacing": spacing, "marks": { "b": { "bold": true } },
                "font": { "family": "Fraunces", "size": 60 },
            } }));
            pixels.chunks(4).enumerate().filter(|(_, p)| p[3] > 100).map(|(i, _)| i % 400).max().unwrap()
        };
        for content in ["Similar", "{b}Similar{/b}"] {
            // Six gaps between seven letters.
            assert!(right(content, 10.0).abs_diff(right(content, 0.0) + 60) <= 1, "{content}");
            assert!(right(content, -5.0).abs_diff(right(content, 0.0) - 30) <= 1, "{content}");
        }
        assert_eq!(right("Similar", 1e300), right("Similar", 0.0));
    }

    /// The box of what a highlighted text paints in green, its highlight, and in red, its letters.
    fn highlighted(content: &str, highlight: Value) -> [[usize; 4]; 2] {
        let mut db = fontdb::Database::new();
        db.load_font_data(include_bytes!("../tests/data/fraunces.ttf").to_vec());
        let mut highlight = highlight;
        highlight["color"] = json!("#00ff00");
        let layer = json!({
            "text": { "content": content, "font": { "family": "Fraunces", "size": 30 },
                "lineHeight": 1.5, "marks": { "h": { "highlight": highlight } } },
            "fills": [{ "kind": "color", "value": "#ff0000" }],
        });
        let (_, pixels) = paint(db, &layer);
        [1, 0].map(|channel| {
            let ink = pixels.chunks(4).enumerate().filter(|(_, p)| p[channel] > 200);
            ink.fold([usize::MAX, usize::MAX, 0, 0], |b, (i, _)| {
                let (x, y) = (i % 400, i / 400);
                [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]
            })
        })
    }

    #[test]
    fn a_highlight_makes_room_for_itself() {
        let box_ = |pad: f64| json!({ "style": "box", "paddingX": pad, "paddingY": 0 });
        let [tight, letters] = highlighted("ma{h}ss{/h}il", box_(0.0));
        let [wide, moved] = highlighted("ma{h}ss{/h}il", box_(20.0));
        // It starts where it did, is 40 wider, and what follows goes 40 further.
        assert!(wide[0].abs_diff(tight[0]) <= 1, "{wide:?} {tight:?}");
        assert!(wide[2].abs_diff(tight[2] + 40) <= 1, "{wide:?} {tight:?}");
        assert!(moved[2].abs_diff(letters[2] + 40) <= 1, "{moved:?} {letters:?}");
        // As tall as the font, not as the line of 45; the padding goes around it.
        let height = |b: [usize; 4]| b[3] - b[1] + 1;
        assert!((35..=40).contains(&height(tight)), "{tight:?}");
        let [padded, _] = highlighted("ma{h}ss{/h}il", json!({ "style": "box", "paddingY": 3 }));
        assert_eq!(height(padded), height(tight) + 6);
        assert_eq!(padded[2] - padded[0], tight[2] - tight[0] + 8);
        // A thick underline is at the foot of the same box, 0.4 of the letter's size tall.
        let [line, _] = highlighted("ma{h}ss{/h}il", json!({ "style": "underline-thick", "paddingY": 0 }));
        assert!(line[3].abs_diff(tight[3]) <= 1 && height(line).abs_diff(12) <= 1, "{line:?} {tight:?}");
    }

    #[test]
    fn words_that_do_not_fit_leave_the_box_on_both_sides() {
        let words = ["ill"; 12].join("\n");
        let rows = |height: f64| {
            let mut db = fontdb::Database::new();
            db.load_font_data(include_bytes!("../tests/data/fraunces.ttf").to_vec());
            let layer = json!({
                "box": { "height": height },
                "text": { "content": words, "font": { "family": "Fraunces", "size": 20 }, "lineHeight": 1.0 },
            });
            let mut out = Pixmap::new(400, 400).unwrap();
            let colors = ColorContext::from_document(&Value::Null, None);
            let mut fonts = FontSystem::new_with_locale_and_db("en-US".into(), db);
            let cache = TextLayerCache::default();
            // The second time it comes from the cache, to the same place.
            let mut seen = [(0, 0); 2];
            for seen in &mut seen {
                out.fill(Color::TRANSPARENT);
                let at = Transform::from_translate(0.0, 200.0 - height as f32 * 0.5);
                render_text_layer(&mut out, &mut fonts, &mut SwashCache::new(), &cache, &layer, "en", "", &colors, 400.0, height as f32, at, 1.0);
                let mut inked = out.pixels().iter().enumerate().filter(|(_, p)| p.alpha() > 100).map(|(i, _)| i / 400);
                *seen = (inked.next().unwrap(), inked.next_back().unwrap());
            }
            assert_eq!(seen[0], seen[1]);
            seen[0]
        };
        // Twelve lines of 20 around the middle of the box, whatever its height.
        let fits = rows(300.0);
        assert!(fits.1 - fits.0 > 220, "{fits:?}");
        assert_eq!(rows(40.0), fits);
    }

    #[test]
    fn a_highlight_after_a_line_break_is_on_its_own_words() {
        let highlight = json!({ "style": "box", "paddingX": 0 });
        let [alone, _] = highlighted("{h}mass{/h}", highlight.clone());
        let [second, _] = highlighted("ill\n{h}mass{/h}", highlight.clone());
        assert_eq!((second[0], second[2]), (alone[0], alone[2]));
        assert!(second[1] > 40);
        let [first, _] = highlighted("{h}ill{/h}\nmass", highlight);
        assert!(first[3] < 50, "{first:?}");
    }

    /// How many pixels of a text with that fill and those extras are mostly red, green and blue.
    fn channels(fill: &str, extras: Value) -> [usize; 3] {
        let mut db = fontdb::Database::new();
        db.load_font_data(include_bytes!("../tests/data/fraunces.ttf").to_vec());
        let mut layer = json!({
            "text": { "content": "Similar", "font": { "family": "Fraunces", "size": 60 } },
            "fills": [{ "kind": "color", "value": fill }],
        });
        for (key, value) in extras.as_object().unwrap() {
            layer[key] = value.clone();
        }
        let (_, pixels) = paint(db, &layer);
        [0, 1, 2].map(|i| pixels.chunks(4).filter(|p| p[i] > 128 && p[(i + 1) % 3] < 100).count())
    }

    #[test]
    fn a_stroke_is_centred_on_the_edge_and_over_the_fill() {
        let stroke = |width: f64| {
            json!({ "strokes": [{ "paint": { "kind": "color", "value": "#00ff00" }, "width": width }] })
        };
        let plain = channels("#ff0000", json!({}));
        let edged = channels("#ff0000", stroke(3.0));
        assert!(edged[1] > 0);
        assert!(edged[0] < plain[0], "it covers part of the fill: {edged:?} {plain:?}");
        // Hollow letters: the same line, with nothing inside.
        let hollow = channels("transparent", stroke(3.0));
        assert_eq!(hollow[0], 0);
        assert!(hollow[1].abs_diff(edged[1]) * 20 < edged[1], "{hollow:?} {edged:?}");
        assert!(channels("transparent", stroke(6.0))[1] > hollow[1] * 3 / 2);
    }

    /// The columns and rows of the canvas between which a text is more than half inked.
    fn inked(text: Value, transform: Transform) -> [usize; 4] {
        let mut db = fontdb::Database::new();
        db.load_font_data(include_bytes!("../tests/data/fraunces.ttf").to_vec());
        let mut layer = json!({ "text": text });
        layer["text"]["font"] = json!({ "family": "Fraunces", "size": 30 });
        let (_, pixels) = paint_at(db, &layer, transform);
        let ink = pixels.chunks(4).enumerate().filter(|(_, p)| p[3] > 128);
        ink.fold([usize::MAX, 0, usize::MAX, 0], |b, (i, _)| {
            let (x, y) = (i % 400, i / 400);
            [b[0].min(x), b[1].max(x), b[2].min(y), b[3].max(y)]
        })
    }

    #[test]
    fn a_word_wider_than_its_box_stays_whole() {
        let word = |align: &str| {
            inked(json!({ "content": "ill ".to_owned() + &"mass".repeat(9), "align": align }), Transform::identity())
        };
        let ends = |align: &str| word(align)[..2].to_vec();
        // Two lines, however wide the second is.
        let [.., top, bottom] = word("left");
        assert!((45..75).contains(&(bottom - top)), "{top} {bottom}");
        // It leaves the box at the end, at the start, or at both sides.
        assert!(ends("left")[0] > 0 && ends("left")[1] == 399, "{:?}", ends("left"));
        assert!(ends("right")[0] == 0 && ends("right")[1] < 399, "{:?}", ends("right"));
        assert_eq!(ends("center"), [0, 399]);
    }

    #[test]
    fn a_line_sits_where_browsers_put_it() {
        let foot = |transform| inked(json!({ "content": "ill" }), transform)[3];
        // In a line of 37.5 the font goes 29 above and 8 below, with no whole unit left: the baseline is at 29.
        assert_eq!(foot(Transform::identity()), 28);
        // In one of 30 the room is -3.5, and half a unit counts as a whole one: 29 - 4.
        assert_eq!(inked(json!({ "content": "ill", "lineHeight": 1 }), Transform::identity())[3], 24);
        // The same units at half the size, 0.2 lower: 14.7.
        assert_eq!(foot(Transform::from_row(0.5, 0.0, 0.0, 0.5, 0.0, 0.2)), 14);
    }

    #[test]
    fn a_text_between_two_pixels_is_not_blurred() {
        let mut db = fontdb::Database::new();
        db.load_font_data(include_bytes!("../tests/data/fraunces.ttf").to_vec());
        let layer = json!({ "text": { "content": "Similar", "font": { "family": "Fraunces", "size": 30 } } });
        let at = |x, y| paint_at(db.clone(), &layer, Transform::from_translate(x, y)).1;
        // The baseline, at 29, goes to the same pixel with 0.2 more, and to the next one with 0.5.
        assert!(at(0.0, 0.0) == at(0.0, 0.2));
        assert!(at(0.0, 0.0)[..400 * 4 * 90] == at(0.0, 0.5)[400 * 4..400 * 4 * 91]);
        assert!(at(3.0, 0.0) != at(3.5, 0.0), "across, letters do have places between pixels");
    }

    #[test]
    fn a_glow_is_two_shadows() {
        let shadows = |effect: Value| {
            let colors = ColorContext::from_document(&Value::Null, None);
            let shadows = text_shadows(&json!({ "effects": [effect] }), &colors);
            shadows.iter().map(|s| (s.x, s.y, s.blur, s.color.to_color_u8())).collect::<Vec<_>>()
        };
        let amber = tiny_skia::ColorU8::from_rgba(0xf5, 0x9e, 0x0b, 255);
        assert_eq!(shadows(json!({ "kind": "glow", "radius": 20 })), [(0.0, 0.0, 8.0, amber), (0.0, 0.0, 20.0, amber)]);
        assert!(shadows(json!({ "kind": "shadow", "inner": true })).is_empty());
        let glow = json!({ "effects": [{ "kind": "glow", "radius": 6, "color": "#00ff00" }] });
        let [_, green, _] = channels("#ff0000", glow);
        assert!(green > 100, "{green}");
    }

    #[test]
    fn a_mark_takes_the_colour_of_its_role() {
        let mut colors = ColorContext::from_document(&Value::Null, None);
        let mark = json!({ "colorRole": "accent", "color": "#00ff00" });
        let color = |colors: &ColorContext| role_color(colors, &mark, 1.0).unwrap().to_color_u8();
        assert_eq!(color(&colors).green(), 255);
        colors.vars.insert("accent".into(), "#ff0000".into());
        assert_eq!((color(&colors).red(), color(&colors).green()), (255, 0));
    }

    #[test]
    fn a_see_through_text_is_not_painted_solid() {
        assert_eq!(channels("transparent", json!({})), [0; 3]);
        assert_eq!(channels("rgba(255, 0, 0, 0.2)", json!({}))[0], 0);
    }

    #[test]
    fn the_first_shadow_is_on_top() {
        let shadow = |color: &str| json!({ "kind": "shadow", "x": 4, "y": 4, "blur": 0, "color": color });
        let both = json!({ "effects": [shadow("#00ff00"), shadow("#0000ff")] });
        let [_, green, blue] = channels("#ff0000", both);
        assert!(green > 0 && blue == 0, "{green} {blue}");
    }

    #[test]
    fn a_colour_font_keeps_its_gradient() {
        let mut db = fontdb::Database::new();
        db.load_font_data(include_bytes!("../tests/data/colour.ttf").to_vec());
        // Its only letter is a square: blue above, red below, whatever the colour of the text.
        let layer = json!({
            "text": { "content": "AA", "font": { "family": "OIM Test Colour", "size": 60 } },
            "fills": [{ "kind": "color", "value": "#00ff00" }],
            "strokes": [{ "paint": { "kind": "color", "value": "#00ff00" }, "width": 4 }],
        });
        let (_, pixels) = paint(db, &layer);
        let ink: Vec<(usize, &[u8])> =
            pixels.chunks(4).enumerate().filter(|(_, p)| p[3] == 255).collect();
        let (first, last) = (ink[0], ink[ink.len() - 1]);
        assert!(first.1[2] > 200 && first.1[0] < 60, "{first:?}");
        assert!(last.1[0] > 200 && last.1[2] < 60, "{last:?}");
        assert!(ink.iter().all(|(_, p)| p[1] < 10));
        // Two squares of 48, 60 apart.
        let across = |x: usize| ink.iter().any(|(at, _)| at % 400 == x);
        assert!(across(10) && !across(54) && across(70) && !across(114));
    }
}
