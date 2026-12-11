// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

use crate::color::{ColorContext, parse_css_color};
use crate::paint::build_paint;
use serde_json::Value;
use std::f32::consts::PI;
use std::fmt::Write as _;
use tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, StrokeDash, Transform,
};

/// Build a `tiny_skia::Path` for non-SVG geometric shapes (`rect`, `ellipse`, `line`, `polygon`, `star`, `preset`).
pub fn build_shape_path(geom: &Value, corners: Option<&Value>, w: f32, h: f32) -> Option<Path> {
    let kind = geom.get("kind").and_then(Value::as_str)?;
    match kind {
        "rect" => {
            let radii = parse_corners(corners, w, h);
            rounded_rect_path(0.0, 0.0, w, h, radii)
        }
        "ellipse" => ellipse_path(w * 0.5, h * 0.5, w * 0.5, h * 0.5),
        "line" => {
            let mut pb = PathBuilder::new();
            pb.move_to(0.0, h * 0.5);
            pb.line_to(w, h * 0.5);
            pb.finish()
        }
        "polygon" => {
            let sides = geom.get("sides").and_then(Value::as_u64).unwrap_or(6).clamp(3, 64) as usize;
            regular_polygon_path(w, h, sides)
        }
        "star" => {
            let points = geom.get("points").and_then(Value::as_u64).unwrap_or(5).clamp(3, 64) as usize;
            let inner = geom.get("inner").and_then(Value::as_f64).unwrap_or(0.45) as f32;
            star_path(w, h, points, inner)
        }
        "preset" => {
            let name = geom.get("name").and_then(Value::as_str).unwrap_or("rect");
            match name {
                "circle" | "oval" => ellipse_path(w * 0.5, h * 0.5, w * 0.5, h * 0.5),
                "pill" | "capsule" => {
                    let r = w.min(h) * 0.5;
                    rounded_rect_path(0.0, 0.0, w, h, [r, r, r, r])
                }
                "diamond" => {
                    let mut pb = PathBuilder::new();
                    pb.move_to(w * 0.5, 0.0);
                    pb.line_to(w, h * 0.5);
                    pb.line_to(w * 0.5, h);
                    pb.line_to(0.0, h * 0.5);
                    pb.close();
                    pb.finish()
                }
                "triangle" => regular_polygon_path(w, h, 3),
                "hexagon" => regular_polygon_path(w, h, 6),
                "star" => star_path(w, h, 5, 0.45),
                _ => {
                    let radii = parse_corners(corners, w, h);
                    rounded_rect_path(0.0, 0.0, w, h, radii)
                }
            }
        }
        _ => None,
    }
}

/// Render a `shape` layer with `geometry.kind == "paths"` via `resvg`.
#[allow(clippy::too_many_arguments)]
pub fn render_svg_paths(
    pixmap: &mut Pixmap,
    geom: &Value,
    layer_fills: Option<&[Value]>,
    colors: &ColorContext,
    w: f32,
    h: f32,
    transform: Transform,
    layer_opacity: f32,
) {
    let Some(paths) = geom.get("paths").and_then(Value::as_array) else {
        return;
    };
    let vb = geom
        .get("viewBox")
        .and_then(Value::as_array)
        .and_then(|arr| {
            if arr.len() == 4 {
                Some([
                    arr[0].as_f64()? as f32,
                    arr[1].as_f64()? as f32,
                    arr[2].as_f64()? as f32,
                    arr[3].as_f64()? as f32,
                ])
            } else {
                None
            }
        })
        .unwrap_or([0.0, 0.0, w.max(1.0), h.max(1.0)]);

    let fallback_fill = layer_fills
        .and_then(|fs| fs.first())
        .and_then(|f| {
            if f.get("kind").and_then(Value::as_str) == Some("color") {
                f.get("value").and_then(|v| colors.resolve_str(v))
            } else {
                None
            }
        })
        .unwrap_or("none");

    let mut svg = String::with_capacity(512);
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{} {} {} {}" opacity="{layer_opacity}">"#,
        vb[0], vb[1], vb[2], vb[3]
    );

    for p in paths {
        let Some(d) = p.get("d").and_then(Value::as_str) else {
            continue;
        };
        let has_stroke = p.get("stroke").and_then(Value::as_str).is_some();
        let fill = p
            .get("fill")
            .and_then(Value::as_str)
            .unwrap_or(if has_stroke { "none" } else { fallback_fill });
        let _ = write!(svg, r#"<path d="{}" fill="{}""#, escape_attr(d), escape_attr(fill));
        if let Some(rule) = p.get("fillRule").and_then(Value::as_str) {
            let _ = write!(svg, r#" fill-rule="{}""#, escape_attr(rule));
        }
        if let Some(stroke) = p.get("stroke").and_then(Value::as_str) {
            let _ = write!(svg, r#" stroke="{}""#, escape_attr(stroke));
        }
        if let Some(sw) = p.get("strokeWidth").and_then(Value::as_f64) {
            let _ = write!(svg, r#" stroke-width="{sw}""#);
        }
        if let Some(cap) = p.get("cap").and_then(Value::as_str) {
            let _ = write!(svg, r#" stroke-linecap="{}""#, escape_attr(cap));
        }
        if let Some(join) = p.get("join").and_then(Value::as_str) {
            let _ = write!(svg, r#" stroke-linejoin="{}""#, escape_attr(join));
        }
        if let Some(op) = p.get("opacity").and_then(Value::as_f64) {
            let _ = write!(svg, r#" opacity="{op}""#);
        }
        if let Some(tf) = p.get("transform").and_then(Value::as_array)
            && tf.len() == 6
        {
            let nums: Vec<f64> = tf.iter().filter_map(Value::as_f64).collect();
            if nums.len() == 6 {
                let _ = write!(
                    svg,
                    r#" transform="matrix({} {} {} {} {} {})""#,
                    nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]
                );
            }
        }
        svg.push_str("/>");
    }
    svg.push_str("</svg>");

    let opt = resvg::usvg::Options::default();
    if let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &opt) {
        // Clip SVG to its viewport (matching browser `<svg overflow="hidden">`)
        let scale = (transform.sx.hypot(transform.ky)).max(0.01);
        let pw = (w * scale).ceil().max(1.0) as u32;
        let ph = (h * scale).ceil().max(1.0) as u32;
        if let Some(mut local) = Pixmap::new(pw, ph) {
            let mut pmut = local.as_mut();
            resvg::render(&tree, Transform::from_scale(scale, scale), &mut pmut);
            let inv = 1.0 / scale;
            let tf = transform.pre_scale(inv, inv);
            let paint = tiny_skia::PixmapPaint::default();
            pixmap.draw_pixmap(0, 0, local.as_ref(), &paint, tf, None);
        }
    }
}

/// Paint fills, simple drop shadows, and strokes for a geometric `Path`.
#[allow(clippy::too_many_arguments)]
pub fn paint_shape(
    pixmap: &mut Pixmap,
    path: &Path,
    layer: &Value,
    colors: &ColorContext,
    w: f32,
    h: f32,
    transform: Transform,
    layer_opacity: f32,
) {
    // Simple offset drop shadow (non-blurred approximation in v1; clean & fast)
    if let Some(effects) = layer.get("effects").and_then(Value::as_array) {
        for fx in effects {
            if fx.get("kind").and_then(Value::as_str) == Some("shadow")
                && !fx.get("inner").and_then(Value::as_bool).unwrap_or(false)
            {
                let sx = fx.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let sy = fx.get("y").and_then(Value::as_f64).unwrap_or(4.0) as f32;
                let op = fx.get("opacity").and_then(Value::as_f64).unwrap_or(0.18) as f32;
                let col = fx
                    .get("color")
                    .and_then(|c| colors.resolve_color(c, op * layer_opacity))
                    .unwrap_or_else(|| {
                        let mut c = parse_css_color("#000000").unwrap_or(tiny_skia::Color::BLACK);
                        c.set_alpha((op * layer_opacity).clamp(0.0, 1.0));
                        c
                    });
                let mut sp = Paint::default();
                sp.set_color(col);
                sp.anti_alias = true;
                let stf = transform.pre_translate(sx, sy);
                pixmap.fill_path(path, &sp, FillRule::Winding, stf, None);
            }
        }
    }

    // Fills
    if let Some(fills) = layer.get("fills").and_then(Value::as_array) {
        for fill in fills {
            if let Some(paint) = build_paint(fill, colors, w, h, layer_opacity) {
                pixmap.fill_path(path, &paint, FillRule::Winding, transform, None);
            }
        }
    }

    // Strokes
    if let Some(strokes) = layer.get("strokes").and_then(Value::as_array) {
        for st in strokes {
            let width = st
                .get("width")
                .and_then(Value::as_f64)
                .map(|v| v as f32)
                .unwrap_or(1.0);
            if width <= 0.0 {
                continue;
            }
            if let Some(paint_val) = st.get("paint")
                && let Some(paint) = build_paint(paint_val, colors, w, h, layer_opacity)
            {
                let mut stroke = Stroke {
                    width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                match st.get("style").and_then(Value::as_str) {
                    Some("dashed") => {
                        stroke.dash = StrokeDash::new(vec![width * 3.0, width * 2.0], 0.0);
                    }
                    Some("dotted") => {
                        stroke.dash = StrokeDash::new(vec![width, width * 2.0], 0.0);
                    }
                    _ => {}
                }
                pixmap.stroke_path(path, &paint, &stroke, transform, None);
            }
        }
    }
}

fn parse_corners(corners: Option<&Value>, w: f32, h: f32) -> [f32; 4] {
    let max_r = (w.min(h) * 0.5).max(0.0);
    match corners {
        Some(Value::Number(n)) => {
            let r = (n.as_f64().unwrap_or(0.0) as f32).clamp(0.0, max_r);
            [r, r, r, r]
        }
        Some(Value::Array(arr)) if arr.len() == 4 => [
            (arr[0].as_f64().unwrap_or(0.0) as f32).clamp(0.0, max_r),
            (arr[1].as_f64().unwrap_or(0.0) as f32).clamp(0.0, max_r),
            (arr[2].as_f64().unwrap_or(0.0) as f32).clamp(0.0, max_r),
            (arr[3].as_f64().unwrap_or(0.0) as f32).clamp(0.0, max_r),
        ],
        _ => [0.0; 4],
    }
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: [f32; 4]) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let [tl, tr, br, bl] = r;
    let k = 0.552_284_8_f32;
    let mut pb = PathBuilder::new();
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    if tr > 0.0 {
        pb.cubic_to(x + w - tr + tr * k, y, x + w, y + tr - tr * k, x + w, y + tr);
    }
    pb.line_to(x + w, y + h - br);
    if br > 0.0 {
        pb.cubic_to(
            x + w,
            y + h - br + br * k,
            x + w - br + br * k,
            y + h,
            x + w - br,
            y + h,
        );
    }
    pb.line_to(x + bl, y + h);
    if bl > 0.0 {
        pb.cubic_to(
            x + bl - bl * k,
            y + h,
            x,
            y + h - bl + bl * k,
            x,
            y + h - bl,
        );
    }
    pb.line_to(x, y + tl);
    if tl > 0.0 {
        pb.cubic_to(x, y + tl - tl * k, x + tl - tl * k, y, x + tl, y);
    }
    pb.close();
    pb.finish()
}

fn ellipse_path(cx: f32, cy: f32, rx: f32, ry: f32) -> Option<Path> {
    if rx <= 0.0 || ry <= 0.0 {
        return None;
    }
    let kx = rx * 0.552_284_8;
    let ky = ry * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - ry);
    pb.cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
    pb.cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
    pb.cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
    pb.cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
    pb.close();
    pb.finish()
}

fn regular_polygon_path(w: f32, h: f32, sides: usize) -> Option<Path> {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let rx = w * 0.5;
    let ry = h * 0.5;
    let mut pb = PathBuilder::new();
    for i in 0..sides {
        let angle = -PI * 0.5 + (2.0 * PI * i as f32) / sides as f32;
        let px = cx + rx * angle.cos();
        let py = cy + ry * angle.sin();
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    pb.close();
    pb.finish()
}

fn star_path(w: f32, h: f32, points: usize, inner_ratio: f32) -> Option<Path> {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let rx = w * 0.5;
    let ry = h * 0.5;
    let ir = inner_ratio.clamp(0.1, 0.95);
    let mut pb = PathBuilder::new();
    let total = points * 2;
    for i in 0..total {
        let angle = -PI * 0.5 + (2.0 * PI * i as f32) / total as f32;
        let mult = if i % 2 == 0 { 1.0 } else { ir };
        let px = cx + rx * mult * angle.cos();
        let py = cy + ry * mult * angle.sin();
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    pb.close();
    pb.finish()
}

fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}
