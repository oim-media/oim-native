// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Canonical ports of `@oim-media/core` pattern tiles (`patterns.ts`) and
//! generative fills (`generative/primitives/layer-stack.ts` + `ramp.ts` + `rng.ts`).

use crate::color::ColorContext;
use serde_json::Value;
use std::fmt::Write as _;
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, Mask, Paint, Path, Pattern, Pixmap, PixmapPaint,
    SpreadMode, Transform,
};

fn seeded_random(seed: f64) -> f64 {
    let x = seed.sin() * 10000.0;
    x - x.floor()
}

fn pattern_preset_svg(name: &str) -> Option<&'static str> {
    match name {
        "clouds" => Some(r#"<path d="M17.5 19A5.5 5.5 0 0 0 18 8.02a7.5 7.5 0 0 0-14.93 2.1A5.5 5.5 0 0 0 4.5 21h13a1 1 0 0 0 0-2z" />"#),
        "stars" => Some(r#"<path d="M12 2l3.09 6.26L22 9.27l-5 4.87 1.18 6.88L12 17.77l-6.18 3.25L7 14.14 2 9.27l6.91-1.01L12 2z" />"#),
        "heart" => Some(r#"<path d="M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z" />"#),
        "bubbles" => Some(r#"<circle cx="12" cy="12" r="8" fill="none" stroke-width="2" /><circle cx="15" cy="9" r="2" />"#),
        "bolt" => Some(r#"<path d="M13 2L3 14h9l-1 8 10-12h-9l1-8z" />"#),
        "leaf" => Some(r#"<path d="M11 20A7 7 0 0 1 9.8 6.1C15.5 5 17 4.48 19 2c1 2 2 3.5 1 8a7 7 0 0 1-9 10z" />"#),
        "drop" => Some(r#"<path d="M12 22a7 7 0 0 0 7-7c0-4.3-7-13-7-13S5 10.7 5 15a7 7 0 0 0 7 7z" />"#),
        "moon" => Some(r#"<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z" />"#),
        "crown" => Some(r#"<path d="M2 4l3 12h14l3-12-6 7-4-7-4 7-6-7z" />"#),
        "grid" => Some(r#"<path d="M24 0 H0 V24" fill="none" stroke-width="1" />"#),
        "waves" => Some(r#"<path d="M0 12 Q6 6 12 12 T24 12" fill="none" stroke-width="2" stroke-linecap="round" />"#),
        "stripes" => Some(r#"<path d="M0 0 L24 24 M-12 12 L12 36 M12 -12 L36 12" fill="none" stroke-width="3" />"#),
        "dots" => Some(r#"<circle cx="12" cy="12" r="6" />"#),
        "zigzags" => Some(r#"<path d="M0 12 L6 18 L18 6 L24 12" fill="none" stroke-width="2" stroke-linejoin="round" />"#),
        _ => None,
    }
}

/// Render an OIM 2.0 `pattern` fill tiled across `path` using the exact canonical `generatePatternSVG` math.
#[allow(clippy::too_many_arguments)]
pub fn paint_pattern_fill(
    pixmap: &mut Pixmap,
    path: &Path,
    pat: &Value,
    colors: &ColorContext,
    transform: Transform,
    opacity: f32,
    blend: BlendMode,
) {
    // Skip custom `tile` (1.x background pattern already baked or handled separately)
    if pat.get("tile").is_some() {
        return;
    }

    let preset = pat.get("preset").and_then(Value::as_str).unwrap_or("clouds");
    let bg = pat
        .get("bg")
        .and_then(|v| colors.resolve_str(v))
        .unwrap_or("transparent");
    let scale = pat.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
    let colors_list: Vec<String> = pat
        .get("colors")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| colors.resolve_str(v).map(ToString::to_string))
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| vec!["#D1D1C7".to_string()]);
    let active_svgs: Vec<&str> = pat
        .get("svgs")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .filter(|v: &Vec<&str>| !v.is_empty())
        .unwrap_or_else(|| vec![preset]);
    let sizes: Vec<f64> = pat
        .get("sizes")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();

    let base_size = 160.0_f64;
    let count_val: usize = 15;
    let dispersion_val = 0.5_f64;
    let cols = (count_val as f64).sqrt().ceil() as usize;
    let rows = count_val.div_ceil(cols);
    let grid_size = base_size / cols as f64;

    let mut content = String::with_capacity(4096);
    let offsets: [(f64, f64); 9] = [
        (0.0, 0.0),
        (-base_size, 0.0),
        (base_size, 0.0),
        (0.0, -base_size),
        (0.0, base_size),
        (-base_size, -base_size),
        (-base_size, base_size),
        (base_size, -base_size),
        (base_size, base_size),
    ];

    for r in 0..rows {
        for c in 0..cols {
            let idx = r * cols + c;
            if idx >= count_val {
                break;
            }
            let seed_base = idx as f64 * 23.456 + 1.23;
            let base_x = c as f64 * grid_size + grid_size / 2.0;
            let base_y = r as f64 * grid_size + grid_size / 2.0;
            let disp_x = (seeded_random(seed_base) - 0.5) * grid_size * dispersion_val * 1.5;
            let disp_y = (seeded_random(seed_base + 7.4) - 0.5) * grid_size * dispersion_val * 1.5;
            let pos_x = (base_x + disp_x).clamp(5.0, base_size - 5.0);
            let pos_y = (base_y + disp_y).clamp(5.0, base_size - 5.0);

            let color = &colors_list[idx % colors_list.len()];
            let svg_idx = idx % active_svgs.len();
            let svg_item = active_svgs[svg_idx];
            let size_mult = sizes.get(svg_idx).copied().unwrap_or(1.0);
            let scale_var =
                (0.8 + (seeded_random(seed_base + 13.9) - 0.5) * 0.7 * dispersion_val)
                    * size_mult
                    * scale;
            let rot_var = seeded_random(seed_base + 19.3) * 360.0 * dispersion_val;
            let markup = pattern_preset_svg(svg_item).unwrap_or(r#"<circle cx="12" cy="12" r="6" />"#);
            let is_stroke_only =
                matches!(svg_item, "waves" | "grid" | "stripes" | "zigzags");
            let fill_attr = if is_stroke_only { "none" } else { color.as_str() };
            let stroke_attr = if is_stroke_only { color.as_str() } else { "none" };
            let sw_attr = if is_stroke_only { "1.5" } else { "0" };

            for (dx, dy) in offsets {
                let x = pos_x + dx;
                let y = pos_y + dy;
                if x > -30.0 && x < base_size + 30.0 && y > -30.0 && y < base_size + 30.0 {
                    let _ = write!(
                        content,
                        r#"<g transform="translate({x}, {y}) scale({scale_var}) rotate({rot_var}) translate(-12, -12)" fill="{fill_attr}" stroke="{stroke_attr}" stroke-width="{sw_attr}" stroke-linecap="round" stroke-linejoin="round">{markup}</g>"#
                    );
                }
            }
        }
    }

    let bg_rect = if bg.eq_ignore_ascii_case("transparent") || bg.eq_ignore_ascii_case("none") {
        String::new()
    } else {
        format!(r#"<rect width="100%" height="100%" fill="{bg}" />"#)
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="160" viewBox="0 0 160 160">{bg_rect}{content}</svg>"#
    );

    let opt = resvg::usvg::Options::default();
    let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &opt) else {
        return;
    };
    let Some(mut tile) = Pixmap::new(160, 160) else {
        return;
    };
    let mut pmut = tile.as_mut();
    resvg::render(&tree, Transform::identity(), &mut pmut);

    let paint = Paint {
        shader: Pattern::new(
            tile.as_ref(),
            SpreadMode::Repeat,
            FilterQuality::Bicubic,
            opacity.clamp(0.0, 1.0),
            Transform::identity(),
        ),
        blend_mode: blend,
        anti_alias: true,
        ..Paint::default()
    };
    pixmap.fill_path(path, &paint, FillRule::Winding, transform, None);
}

// --- Generative fills (`stacked-waves` / `layer-stack`, Mulberry32 + Oklab) ---

struct Mulberry32(u32);

impl Mulberry32 {
    fn new(seed: u32) -> Self {
        Self(seed)
    }
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = (self.0 ^ (self.0 >> 15)).wrapping_mul(1 | self.0);
        t = (t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t))) ^ t;
        ((t ^ (t >> 14)) as f64) / 4_294_967_296.0
    }
}

fn srgb_to_linear(c: f64) -> f64 {
    if c > 0.04045 {
        ((c + 0.055) / 1.055).powf(2.4)
    } else {
        c / 12.92
    }
}

fn linear_to_srgb(c: f64) -> f64 {
    let clamped = c.clamp(0.0, 1.0);
    if clamped > 0.003_130_8 {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    } else {
        12.92 * clamped
    }
}

fn hex_to_rgb(hex: &str) -> (f64, f64, f64) {
    let clean = hex.trim().trim_start_matches('#');
    let full = if clean.len() == 3 {
        let mut s = String::with_capacity(6);
        for ch in clean.chars() {
            s.push(ch);
            s.push(ch);
        }
        s
    } else {
        clean.to_string()
    };
    let num = u32::from_str_radix(&full, 16).unwrap_or(0);
    (
        ((num >> 16) & 255) as f64 / 255.0,
        ((num >> 8) & 255) as f64 / 255.0,
        (num & 255) as f64 / 255.0,
    )
}

fn rgb_to_oklab(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let lr = srgb_to_linear(r);
    let lg = srgb_to_linear(g);
    let lb = srgb_to_linear(b);
    let l = (0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb).cbrt();
    let m = (0.2118591070 * lr + 0.6806951351 * lg + 0.1074457579 * lb).cbrt();
    let s = (0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb).cbrt();
    (
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    )
}

fn oklab_to_hex(l_ch: f64, a_ch: f64, b_ch: f64) -> String {
    let l_ = l_ch + 0.3963377774 * a_ch + 0.2158037573 * b_ch;
    let m_ = l_ch - 0.1055613458 * a_ch - 0.0638541728 * b_ch;
    let s_ = l_ch - 0.0894841775 * a_ch - 1.2914855480 * b_ch;
    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;
    let lr = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
    let lg = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
    let lb = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;
    let rb = (linear_to_srgb(lr) * 255.0).round().clamp(0.0, 255.0) as u8;
    let gb = (linear_to_srgb(lg) * 255.0).round().clamp(0.0, 255.0) as u8;
    let bb = (linear_to_srgb(lb) * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{rb:02x}{gb:02x}{bb:02x}")
}

fn interpolate_oklab(c1: &str, c2: &str, t: f64) -> String {
    let ct = t.clamp(0.0, 1.0);
    let (r1, g1, b1) = hex_to_rgb(c1);
    let (r2, g2, b2) = hex_to_rgb(c2);
    let (l1, a1, bb1) = rgb_to_oklab(r1, g1, b1);
    let (l2, a2, bb2) = rgb_to_oklab(r2, g2, b2);
    oklab_to_hex(l1 + (l2 - l1) * ct, a1 + (a2 - a1) * ct, bb1 + (bb2 - bb1) * ct)
}

fn ramp_color(stops: &[String], mode: &str, direction: &str, i: usize, total: usize) -> String {
    if stops.is_empty() {
        return "#3b82f6".to_string();
    }
    if total <= 1 || stops.len() == 1 {
        return stops[0].clone();
    }
    let mut t = i as f64 / (total - 1) as f64;
    if direction == "reverse" {
        t = 1.0 - t;
    } else if direction == "radial" {
        t = (t - 0.5).abs() * 2.0;
    }
    if mode == "monochrome" || stops.len() == 2 {
        return interpolate_oklab(&stops[0], &stops[stops.len() - 1], t);
    }
    let seg_count = stops.len() - 1;
    let scaled = t * seg_count as f64;
    let idx = (scaled.floor() as usize).min(seg_count - 1);
    interpolate_oklab(&stops[idx], &stops[idx + 1], scaled - idx as f64)
}

/// Paint an OIM 2.0 `generative` fill (`stacked-waves`, `stacked-peaks`, `stacked-steps`, `stacked-zigzags`)
/// clipped to `path`.
#[allow(clippy::too_many_arguments)]
pub fn paint_generative_fill(
    pixmap: &mut Pixmap,
    path: &Path,
    gen_cfg: &Value,
    colors: &ColorContext,
    w: f32,
    h: f32,
    transform: Transform,
    opacity: f32,
    blend: BlendMode,
) {
    let gen_id = gen_cfg
        .get("generatorId")
        .and_then(Value::as_str)
        .unwrap_or("stacked-waves");
    let interpolation = match gen_id {
        "stacked-peaks" => "peak",
        "stacked-steps" => "step",
        "stacked-zigzags" => "zigzag",
        _ => "wave",
    };

    let params = gen_cfg.get("params");
    let layers = params
        .and_then(|p| p.get("layers"))
        .and_then(Value::as_u64)
        .unwrap_or(5)
        .clamp(1, 12) as usize;
    let frequency = params
        .and_then(|p| p.get("frequency"))
        .and_then(Value::as_u64)
        .unwrap_or(4)
        .clamp(2, 12) as usize;
    let amplitude = params
        .and_then(|p| p.get("amplitude"))
        .and_then(Value::as_f64)
        .unwrap_or(0.5)
        .clamp(0.0, 1.0);
    let balance = params
        .and_then(|p| p.get("balance"))
        .and_then(Value::as_f64)
        .unwrap_or(0.5)
        .clamp(0.0, 1.0);
    let anchor = params
        .and_then(|p| p.get("anchor"))
        .and_then(Value::as_str)
        .unwrap_or("bottom");
    let seed = gen_cfg.get("seed").and_then(Value::as_u64).unwrap_or(1) as u32;

    let col_cfg = gen_cfg.get("colors");
    let bg_visible = col_cfg
        .and_then(|c| c.get("backgroundVisible"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let bg_color = col_cfg
        .and_then(|c| c.get("background"))
        .and_then(|v| colors.resolve_str(v))
        .unwrap_or("#0f172a");
    let mode = col_cfg
        .and_then(|c| c.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("palette");
    let direction = col_cfg
        .and_then(|c| c.get("direction"))
        .and_then(Value::as_str)
        .unwrap_or("forward");
    let stops: Vec<String> = col_cfg
        .and_then(|c| c.get("stops"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| colors.resolve_str(v).map(ToString::to_string))
                .collect()
        })
        .unwrap_or_else(|| vec!["#3b82f6".to_string(), "#0f172a".to_string()]);

    let width = w as f64;
    let height = h as f64;
    let bleed = 2.0_f64;
    let is_vertical = anchor == "bottom" || anchor == "top";
    let main_size = if is_vertical { height } else { width };
    let cross_size = if is_vertical { width } else { height };
    let layer_span = main_size / (layers as f64 + 1.0);
    let bias = (balance - 0.5) * cross_size * 0.4;

    let mut rng = Mulberry32::new(seed);
    let mut all_points: Vec<Vec<(f64, f64)>> = Vec::with_capacity(layers);
    for l in 0..layers {
        let base_offset = (l as f64 + 1.0) * layer_span;
        let step_cross = cross_size / frequency as f64;
        let mut pts = Vec::with_capacity(frequency + 1);
        for f in 0..=frequency {
            let cross_pos = f as f64 * step_cross;
            let noise = (rng.next() - 0.5) * layer_span * amplitude * 1.6;
            let point_offset = (base_offset + noise).clamp(10.0, (main_size - 10.0).max(10.0));
            if is_vertical {
                let x = cross_pos + if f > 0 && f < frequency { bias } else { 0.0 };
                let y = if anchor == "bottom" {
                    height - point_offset
                } else {
                    point_offset
                };
                pts.push((x, y));
            } else {
                let y = cross_pos + if f > 0 && f < frequency { bias } else { 0.0 };
                let x = if anchor == "right" {
                    width - point_offset
                } else {
                    point_offset
                };
                pts.push((x, y));
            }
        }
        all_points.push(pts);
    }

    let mut markup = String::with_capacity(2048);
    if bg_visible {
        let _ = write!(
            markup,
            r#"<rect width="{width}" height="{height}" fill="{bg_color}" />"#
        );
    }

    for l in 0..layers {
        let color = ramp_color(&stops, mode, direction, l, layers);
        let pts = &all_points[l];
        let mut d = String::new();
        let _ = write!(d, "M {} {}", pts[0].0, pts[0].1);
        match interpolation {
            "step" => {
                for p in 0..pts.len() - 1 {
                    let (p1, p2) = (pts[p], pts[p + 1]);
                    if is_vertical {
                        let _ = write!(d, " L {} {} L {} {}", p2.0, p1.1, p2.0, p2.1);
                    } else {
                        let _ = write!(d, " L {} {} L {} {}", p1.0, p2.1, p2.0, p2.1);
                    }
                }
            }
            "peak" => {
                for &(px, py) in &pts[1..] {
                    let _ = write!(d, " L {px} {py}");
                }
            }
            "zigzag" => {
                for p in 0..pts.len() - 1 {
                    let (p1, p2) = (pts[p], pts[p + 1]);
                    let mid_x = (p1.0 + p2.0) / 2.0
                        + if is_vertical { 0.0 } else if l % 2 == 0 { 30.0 } else { -30.0 };
                    let mid_y = (p1.1 + p2.1) / 2.0
                        + if is_vertical { if l % 2 == 0 { 30.0 } else { -30.0 } } else { 0.0 };
                    let _ = write!(d, " L {mid_x} {mid_y} L {} {}", p2.0, p2.1);
                }
            }
            _ => {
                for p in 0..pts.len() - 1 {
                    let (p1, p2) = (pts[p], pts[p + 1]);
                    let cpx = p1.0 + (p2.0 - p1.0) * 0.5;
                    let _ = write!(d, " C {cpx} {}, {cpx} {}, {} {}", p1.1, p2.1, p2.0, p2.1);
                }
            }
        }

        if l > 0 {
            let prev = &all_points[l - 1];
            let dy = if anchor == "bottom" { bleed } else if anchor == "top" { -bleed } else { 0.0 };
            let dx = if anchor == "right" { bleed } else if anchor == "left" { -bleed } else { 0.0 };
            for &(px, py) in prev.iter().rev() {
                let _ = write!(d, " L {} {}", px + dx, py + dy);
            }
        } else if anchor == "bottom" {
            let _ = write!(d, " L {width} {} L 0 {}", height + bleed, height + bleed);
        } else if anchor == "top" {
            let _ = write!(d, " L {width} {} L 0 {}", -bleed, -bleed);
        } else if anchor == "right" {
            let _ = write!(d, " L {} {height} L {} 0", width + bleed, width + bleed);
        } else {
            let _ = write!(d, " L {} {height} L {} 0", -bleed, -bleed);
        }
        d.push_str(" Z");
        let _ = write!(
            markup,
            r#"<path d="{d}" fill="{color}" stroke="{color}" stroke-width="0.5" stroke-linejoin="round" stroke-linecap="round" />"#
        );
    }

    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">{markup}</svg>"#
    );
    let opt = resvg::usvg::Options::default();
    let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &opt) else {
        return;
    };
    let Some(mut tmp) = Pixmap::new(pixmap.width(), pixmap.height()) else {
        return;
    };
    let mut pmut = tmp.as_mut();
    resvg::render(&tree, transform, &mut pmut);

    let mut mask = Mask::new(pixmap.width(), pixmap.height());
    if let Some(m) = mask.as_mut() {
        m.fill_path(path, FillRule::Winding, true, transform);
    }
    let pp = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        blend_mode: blend,
        ..PixmapPaint::default()
    };
    pixmap.draw_pixmap(0, 0, tmp.as_ref(), &pp, Transform::identity(), mask.as_ref());
}
