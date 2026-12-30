// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

use crate::color::ColorContext;
use crate::effects::apply_image_filters;
use crate::fill::{paint_fill, painting_order};
use crate::paint::{
    build_paint, paint_image_fill, parse_blend_mode,
};
use serde_json::Value;
use std::f32::consts::PI;
use std::fmt::Write as _;
use tiny_skia::{
    BlendMode, FillRule, LineCap, LineJoin, Mask, Path, PathBuilder, Pixmap, PixmapPaint,
    Rect, Stroke, StrokeDash, Transform,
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
                "arch" => {
                    let r = (w * 0.5).min(h).max(0.0);
                    rounded_rect_path(0.0, 0.0, w, h, [r, r, 0.0, 0.0])
                }
                "pill" | "capsule" => {
                    let r = (w.min(h) * 0.5).max(0.0);
                    rounded_rect_path(0.0, 0.0, w, h, [r, r, r, r])
                }
                _ => build_preset_polygon(name, w, h)
                    .or_else(|| build_preset_curve(name, w, h))
                    .or_else(|| rounded_rect_path(0.0, 0.0, w, h, parse_corners(corners, w, h))),
            }
        }
        _ => None,
    }
}

/// The path of a layer's figure. The outline of a preset, an ellipse or a line is half its stroke inside
/// the box, so the whole stroke is in it; the one of a rectangle is the box.
pub fn build_layer_path(geom: &Value, layer: &Value, w: f32, h: f32) -> Option<Path> {
    let text = |key| geom.get(key).and_then(Value::as_str);
    let drawn = matches!(text("kind"), Some("line" | "ellipse" | "preset")) && text("name") != Some("rect");
    let mut strokes = layer.get("strokes").and_then(Value::as_array).into_iter().flatten();
    // A colour, or a gradient: what the figure's stroke can be painted with.
    let painted = |p: &Value| ["value", "gradient", "preset"].iter().any(|key| p.get(*key).is_some());
    let centred = strokes.find(|s| s.get("align").is_none() && s.get("paint").is_some_and(painted));
    let width = centred.and_then(|s| s.get("width")).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let inset = if drawn { (width * 0.5).clamp(0.0, w.min(h).max(0.0) * 0.25) } else { 0.0 };
    build_shape_path(geom, layer.get("corners"), w - inset * 2.0, h - inset * 2.0)?
        .transform(Transform::from_translate(inset, inset))
}

/// A curved preset stretched to `(0..w, 0..h)`.
fn build_preset_curve(name: &str, w: f32, h: f32) -> Option<Path> {
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="{}"/></svg>"#, preset_svg_path(name)?);
    let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).ok()?;
    let resvg::usvg::Node::Path(path) = tree.root().children().first()? else {
        return None;
    };
    let path = path.data().clone();
    let b = path.compute_tight_bounds()?;
    let fit = Transform::from_scale(w / b.width().max(1e-4), h / b.height().max(1e-4));
    path.transform(fit.pre_translate(-b.left(), -b.top()))
}

/// Canonical SVG path strings (viewBox 0 0 100 100) from `@oim-media/core/src/geoShapes.ts`.
fn preset_svg_path(name: &str) -> Option<&'static str> {
    match name {
        "heart" => Some("M 50,88 C 10,60 -5,30 15,12 C 30,-2 50,5 50,25 C 50,5 70,-2 85,12 C 105,30 90,60 50,88 Z"),
        "blob" => Some("M 50,10 C 75,10 92,25 90,50 C 88,75 75,90 50,90 C 25,90 10,75 10,50 C 10,25 25,10 50,10 Z"),
        "scribble" => Some("M 5,80 Q 25,65 50,75 T 95,70 Q 75,85 50,82 T 5,88"),
        "moon" => Some("M 50,5 C 25.15,5 5,25.15 5,50 C 5,74.85 25.15,95 50,95 C 30,80 30,20 50,5 Z"),
        "cloud" => Some("M 25,85 C 8,85 5,62 22,58 C 14,40 35,32 45,42 C 48,22 75,20 78,42 C 96,40 97,66 80,68 C 80,78 78,85 68,85 Z"),
        "drop" => Some("M 50,5 C 62,25 80,45 80,65 C 80,81.5 66.5,95 50,95 C 33.5,95 20,81.5 20,65 C 20,45 38,25 50,5 Z"),
        "bubble" => Some("M 20,5 L 80,5 C 88.3,5 95,11.7 95,20 L 95,57 C 95,65.3 88.3,72 80,72 L 42,72 L 22,93 L 28,72 L 20,72 C 11.7,72 5,65.3 5,57 L 5,20 C 5,11.7 11.7,5 20,5 Z"),
        "flower" => Some("M 65.6,41.0 C 85.5,35.7 97.5,39.9 95.0,50.0 C 97.5,60.1 85.5,64.3 65.6,59.0 C 80.1,73.5 82.5,86.1 72.5,89.0 C 65.0,96.2 55.3,87.9 50.0,68.0 C 44.7,87.9 35.0,96.2 27.5,89.0 C 17.5,86.1 19.9,73.5 34.4,59.0 C 14.5,64.3 2.5,60.1 5.0,50.0 C 2.5,39.9 14.5,35.7 34.4,41.0 C 19.9,26.5 17.5,13.9 27.5,11.0 C 35.0,3.8 44.7,12.1 50.0,32.0 C 55.3,12.1 65.0,3.8 72.5,11.0 C 82.5,13.9 80.1,26.5 65.6,41.0 Z"),
        _ => None,
    }
}

fn preset_polygon_points(name: &str) -> Option<&'static [(f32, f32)]> {
    match name {
        "triangle" => Some(&[(50.0, 5.0), (95.0, 90.0), (5.0, 90.0)]),
        "star" => Some(&[
            (50.0, 2.0), (62.0, 38.0), (100.0, 38.0), (69.0, 59.0), (80.0, 95.0),
            (50.0, 73.0), (20.0, 95.0), (31.0, 59.0), (0.0, 38.0), (38.0, 38.0),
        ]),
        "arrow" => Some(&[(5.0, 40.0), (60.0, 40.0), (60.0, 20.0), (95.0, 50.0), (60.0, 80.0), (60.0, 60.0), (5.0, 60.0)]),
        "diamond" => Some(&[(50.0, 5.0), (95.0, 50.0), (50.0, 95.0), (5.0, 50.0)]),
        "hexagon" => Some(&[(25.0, 5.0), (75.0, 5.0), (95.0, 50.0), (75.0, 95.0), (25.0, 95.0), (5.0, 50.0)]),
        "octagon" => Some(&[(30.0, 5.0), (70.0, 5.0), (95.0, 30.0), (95.0, 70.0), (70.0, 95.0), (30.0, 95.0), (5.0, 70.0), (5.0, 30.0)]),
        "pentagon" => Some(&[(50.0, 5.0), (94.7, 37.5), (77.6, 90.0), (22.4, 90.0), (5.3, 37.5)]),
        "cross" => Some(&[
            (35.0, 5.0), (65.0, 5.0), (65.0, 35.0), (95.0, 35.0), (95.0, 65.0), (65.0, 65.0),
            (65.0, 95.0), (35.0, 95.0), (35.0, 65.0), (5.0, 65.0), (5.0, 35.0), (35.0, 35.0),
        ]),
        "bolt" => Some(&[(62.0, 5.0), (18.0, 58.0), (46.0, 58.0), (34.0, 95.0), (82.0, 40.0), (55.0, 40.0), (72.0, 5.0)]),
        "burst" => Some(&[
            (95.0, 50.0), (82.8, 58.8), (89.0, 72.5), (74.0, 74.0), (72.5, 89.0), (58.8, 82.8),
            (50.0, 95.0), (41.2, 82.8), (27.5, 89.0), (26.0, 74.0), (11.0, 72.5), (17.2, 58.8),
            (5.0, 50.0), (17.2, 41.2), (11.0, 27.5), (26.0, 26.0), (27.5, 11.0), (41.2, 17.2),
            (50.0, 5.0), (58.8, 17.2), (72.5, 11.0), (74.0, 26.0), (89.0, 27.5), (82.8, 41.2),
        ]),
        _ => None,
    }
}

/// Canonical `maskOutlinePath` / `filterClipPath` from `@oim-media/core/src/mask-outline.ts`:
/// maps `GEO_SHAPES` from `CATALOGUE_CONTENT = [5, 5, 90, 90]` into `[0..w, 0..h]`.
fn build_mask_outline_path(geom: &Value, corners: Option<&Value>, w: f32, h: f32) -> Option<Path> {
    if geom.get("kind").and_then(Value::as_str) == Some("preset") {
        let name = geom.get("name").and_then(Value::as_str).unwrap_or("rect");
        if let Some(pts) = preset_polygon_points(name) {
            let mut pb = PathBuilder::new();
            for (i, &(px, py)) in pts.iter().enumerate() {
                let x = (px - 5.0) / 90.0 * w;
                let y = (py - 5.0) / 90.0 * h;
                if i == 0 {
                    pb.move_to(x, y);
                } else {
                    pb.line_to(x, y);
                }
            }
            pb.close();
            return pb.finish();
        }
        if name == "arch" {
            // GEO_SHAPES.arch: M 5,95 L 5,50 C 5,25.15 25.15,5 50,5 C 74.85,5 95,25.15 95,50 L 95,95 Z
            // mapped from [5, 5, 90, 90] to [0..w, 0..h]
            let mx = |u: f32| (u - 5.0) / 90.0 * w;
            let my = |v: f32| (v - 5.0) / 90.0 * h;
            let mut pb = PathBuilder::new();
            pb.move_to(mx(5.0), my(95.0));
            pb.line_to(mx(5.0), my(50.0));
            pb.cubic_to(mx(5.0), my(25.15), mx(25.15), my(5.0), mx(50.0), my(5.0));
            pb.cubic_to(mx(74.85), my(5.0), mx(95.0), my(25.15), mx(95.0), my(50.0));
            pb.line_to(mx(95.0), my(95.0));
            pb.close();
            return pb.finish();
        }
    }
    build_shape_path(geom, corners, w, h)
}

/// Canonical polygon presets in `0 0 100 100` from `@oim-media/core/src/geoShapes.ts`.
fn build_preset_polygon(name: &str, w: f32, h: f32) -> Option<Path> {
    let pts = preset_polygon_points(name)?;
    // Normalize polygon points to fill 0..w, 0..h (matching canonical `presetPath` in @oim-media/core)
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(px, py) in pts {
        min_x = min_x.min(px);
        max_x = max_x.max(px);
        min_y = min_y.min(py);
        max_y = max_y.max(py);
    }
    let span_x = (max_x - min_x).max(1e-4);
    let span_y = (max_y - min_y).max(1e-4);

    let mut pb = PathBuilder::new();
    for (i, &(px, py)) in pts.iter().enumerate() {
        let x = (px - min_x) * w / span_x;
        let y = (py - min_y) * h / span_y;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    pb.finish()
}

/// The SVG of a `paths` geometry. `ink` is the layer's colour as a fill and as a
/// stroke: what `currentColor` stands for, and the fill of a path that says neither.
pub fn paths_svg(geom: &Value, ink: (&str, &str), w: f32, h: f32, opacity: f32) -> Option<String> {
    let paths = geom.get("paths").and_then(Value::as_array)?;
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

    let mut svg = String::with_capacity(512);
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{} {} {} {}" opacity="{opacity}">"#,
        vb[0], vb[1], vb[2], vb[3]
    );

    let mut gradients = 0;
    for p in paths {
        let Some(d) = p.get("d").and_then(Value::as_str) else {
            continue;
        };
        gradients += 2;
        let mut paint = |key: &str, id: usize, current: &str| {
            if let Some(gradient) = p.get(format!("{key}Gradient")) {
                svg += &path_gradient(gradient, id);
                return Some(format!("url(#g{id})"));
            }
            let own = p.get(key).and_then(Value::as_str)?;
            Some(escape_attr(if own.eq_ignore_ascii_case("currentColor") { current } else { own }))
        };
        let fill = paint("fill", gradients, ink.0);
        let stroke = paint("stroke", gradients + 1, ink.1);
        let fill = fill.unwrap_or(if stroke.is_some() { "none".into() } else { escape_attr(ink.0) });
        let _ = write!(svg, r#"<path d="{}" fill="{fill}""#, escape_attr(d));
        if let Some(rule) = p.get("fillRule").and_then(Value::as_str) {
            let _ = write!(svg, r#" fill-rule="{}""#, escape_attr(rule));
        }
        if let Some(stroke) = stroke {
            let _ = write!(svg, r#" stroke="{stroke}""#);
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
    Some(svg)
}

/// A path's own gradient, as an SVG definition.
fn path_gradient(gradient: &Value, id: usize) -> String {
    let radial = gradient.get("type").and_then(Value::as_str) == Some("radial");
    let (tag, axis): (&str, &[&str]) = if radial {
        ("radialGradient", &["cx", "cy", "r", "fx", "fy"])
    } else {
        ("linearGradient", &["x1", "y1", "x2", "y2"])
    };
    let mut out = format!(r#"<{tag} id="g{id}""#);
    if gradient.get("units").and_then(Value::as_str) == Some("userSpaceOnUse") {
        out += r#" gradientUnits="userSpaceOnUse""#;
    }
    for key in axis {
        if let Some(v) = gradient.get(*key).and_then(Value::as_f64) {
            let _ = write!(out, r#" {key}="{v}""#);
        }
    }
    out.push('>');
    for stop in gradient.get("stops").and_then(Value::as_array).into_iter().flatten() {
        let number = |key| stop.get(key).and_then(Value::as_f64);
        let color = stop.get("color").and_then(Value::as_str).unwrap_or("#000");
        let _ = write!(
            out,
            r#"<stop offset="{}" stop-color="{}" stop-opacity="{}"/>"#,
            number("offset").unwrap_or(0.0),
            escape_attr(color),
            number("opacity").unwrap_or(1.0)
        );
    }
    let _ = write!(out, "</{tag}>");
    out
}

/// Render a `shape` layer with `geometry.kind == "paths"` via `resvg`.
#[allow(clippy::too_many_arguments)]
pub fn render_svg_paths(
    pixmap: &mut Pixmap,
    geom: &Value,
    layer: &Value,
    colors: &ColorContext,
    w: f32,
    h: f32,
    transform: Transform,
    layer_opacity: f32,
) {
    fn flat<'a>(paint: Option<&'a Value>, colors: &'a ColorContext) -> Option<&'a str> {
        let paint = paint.filter(|p| p.get("kind").and_then(Value::as_str) == Some("color"))?;
        colors.resolve_str(paint.get("value")?)
    }
    let first = |key: &str| layer.get(key).and_then(Value::as_array).and_then(|list| list.first());
    let (fill, stroke) = (
        flat(first("fills"), colors),
        flat(first("strokes").and_then(|s| s.get("paint")), colors),
    );
    let ink = (fill.or(stroke).unwrap_or("none"), stroke.or(fill).unwrap_or("none"));
    let Some(svg) = paths_svg(geom, ink, w, h, layer_opacity) else {
        return;
    };

    let opt = resvg::usvg::Options::default();
    if let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &opt) {
        // Clip SVG to its viewport (matching browser `<svg overflow="hidden">`)
        let scale = (transform.sx.hypot(transform.ky)).max(0.01);
        let pw = ((w * scale).ceil().clamp(1.0, 4096.0)) as u32;
        let ph = ((h * scale).ceil().clamp(1.0, 4096.0)) as u32;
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

/// Render any shape geometry (`rect`, `ellipse`, `polygon`, `star`, `preset`, or single-path `paths`)
/// into a canvas-sized alpha `Mask` (white inside the figure, transparent outside).
pub fn build_geometry_mask(
    geom: &Value,
    corners: Option<&Value>,
    w: f32,
    h: f32,
    canvas_w: u32,
    canvas_h: u32,
    transform: Transform,
) -> Option<Mask> {
    if let Some(path) = build_shape_path(geom, corners, w, h) {
        let mut mask = Mask::new(canvas_w, canvas_h)?;
        mask.fill_path(&path, FillRule::Winding, true, transform);
        return Some(mask);
    }

    // Single-path SVG silhouette (`marco-svg`)
    let svg_doc = match geom.get("kind").and_then(Value::as_str) {
        Some("paths") => {
            let paths = geom.get("paths").and_then(Value::as_array)?;
            let first = paths.first()?;
            let d = first.get("d").and_then(Value::as_str)?;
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
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{} {} {} {}" preserveAspectRatio="none"><path d="{}" fill="#ffffff"/></svg>"##,
                vb[0],
                vb[1],
                vb[2],
                vb[3],
                escape_attr(d)
            )
        }
        _ => return None,
    };

    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(&svg_doc, &opt).ok()?;
    let mut tmp = Pixmap::new(canvas_w, canvas_h)?;
    let mut pmut = tmp.as_mut();
    resvg::render(&tree, transform, &mut pmut);
    Some(Mask::from_pixmap(tmp.as_ref(), tiny_skia::MaskType::Alpha))
}

/// Paint a single-path frame (`marco-svg`) with image/gradient/color fills.
#[allow(clippy::too_many_arguments)]
pub fn paint_shape_masked(
    pixmap: &mut Pixmap,
    geom: &Value,
    layer: &Value,
    colors: &ColorContext,
    resources: Option<&Value>,
    w: f32,
    h: f32,
    transform: Transform,
    layer_opacity: f32,
    time_ms: Option<f64>,
) {
    let blend = parse_blend_mode(layer.get("blend").and_then(Value::as_str));
    let Some(mask) = build_geometry_mask(
        geom,
        layer.get("corners"),
        w,
        h,
        pixmap.width(),
        pixmap.height(),
        transform,
    ) else {
        return;
    };

    if let Some(fills) = layer.get("fills").and_then(Value::as_array)
        && let Some(mut tmp) = Pixmap::new(pixmap.width(), pixmap.height())
        && let Some(rect) = Rect::from_xywh(0.0, 0.0, w, h)
    {
        let rect_path = PathBuilder::from_rect(rect);
        for fill in painting_order(fills, resources) {
            if fill.get("kind").and_then(Value::as_str) == Some("image") {
                paint_image_fill(&mut tmp, fill, w, h, transform, layer_opacity);
            } else {
                let normal = BlendMode::SourceOver;
                paint_fill(&mut tmp, &rect_path, fill, colors, (w, h), transform, layer_opacity, normal, None, time_ms);
            }
        }
        let pp = PixmapPaint {
            blend_mode: blend,
            ..PixmapPaint::default()
        };
        pixmap.draw_pixmap(0, 0, tmp.as_ref(), &pp, Transform::identity(), Some(&mask));
    }
}

/// Apply an OIM 2.0 `mask` layer (`mode: "window"` default, or `mode: "cutout"`).
#[allow(clippy::too_many_arguments)]
pub fn apply_mask_layer(
    pixmap: &mut Pixmap,
    layer: &Value,
    colors: &ColorContext,
    resources: Option<&Value>,
    canvas_w: f32,
    canvas_h: f32,
    w: f32,
    h: f32,
    root_tf: Transform,
    layer_tf: Transform,
    layer_opacity: f32,
    time_ms: Option<f64>,
) {
    let Some(geom) = layer.get("geometry") else {
        return;
    };
    let mode = layer
        .get("mask")
        .and_then(|m| m.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("window");

    let Some(mut hole_mask) = (if let Some(mpath) = build_mask_outline_path(geom, layer.get("corners"), w, h) {
        let mut mask = Mask::new(pixmap.width(), pixmap.height());
        if let Some(m) = mask.as_mut() {
            m.fill_path(&mpath, FillRule::Winding, true, layer_tf);
        }
        mask
    } else {
        build_geometry_mask(
            geom,
            layer.get("corners"),
            w,
            h,
            pixmap.width(),
            pixmap.height(),
            layer_tf,
        )
    }) else {
        return;
    };

    if mode == "cutout" {
        // Cutout: keep pixels outside the mask's box and inside its figure; clear inside box & outside figure.
        let Some(box_rect) = Rect::from_xywh(0.0, 0.0, w, h) else {
            return;
        };
        let box_path = PathBuilder::from_rect(box_rect);
        let Some(mut box_mask) = Mask::new(pixmap.width(), pixmap.height()) else {
            return;
        };
        box_mask.fill_path(&box_path, FillRule::Winding, true, layer_tf);

        // Effective keep alpha = (not in box) OR (in figure)
        let box_data = box_mask.data();
        let fig_data = hole_mask.data();
        let dst = pixmap.data_mut();
        for ((&b, &f), px) in box_data
            .iter()
            .zip(fig_data.iter())
            .zip(dst.as_chunks_mut::<4>().0.iter_mut())
        {
            if b == 0 {
                continue;
            }
            let keep = ((255u16 - b as u16) + ((b as u16 * f as u16 + 127) / 255)).min(255);
            if keep < 255 {
                px[0] = ((px[0] as u16 * keep + 127) / 255) as u8;
                px[1] = ((px[1] as u16 * keep + 127) / 255) as u8;
                px[2] = ((px[2] as u16 * keep + 127) / 255) as u8;
                px[3] = ((px[3] as u16 * keep + 127) / 255) as u8;
            }
        }
        return;
    }

    // Window mode: paint layer.fills over the full canvas (only over the mask's own box with the scope `group`),
    // cutting out `hole_mask`, then draw strokes on outline.
    hole_mask.invert();
    if layer.get("mask").and_then(|m| m.get("scope")).and_then(Value::as_str) == Some("group")
        && let Some(own_box) = Rect::from_xywh(0.0, 0.0, w, h)
    {
        hole_mask.intersect_path(&PathBuilder::from_rect(own_box), FillRule::Winding, true, layer_tf);
    }
    if let Some(fills) = layer.get("fills").and_then(Value::as_array)
        && let Some(canvas_rect) = Rect::from_xywh(0.0, 0.0, canvas_w, canvas_h)
    {
        let canvas_path = PathBuilder::from_rect(canvas_rect);
        for fill in painting_order(fills, resources) {
            let (size, normal) = ((canvas_w, canvas_h), BlendMode::SourceOver);
            paint_fill(pixmap, &canvas_path, fill, colors, size, root_tf, layer_opacity, normal, Some(&hole_mask), time_ms);
        }
    }

    // Draw stroke around the window outline (unclipped)
    if let Some(path) = build_mask_outline_path(geom, layer.get("corners"), w, h)
        && let Some(strokes) = layer.get("strokes").and_then(Value::as_array)
    {
        for st in strokes {
            let width = st.get("width").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            if width <= 0.0 {
                continue;
            }
            if let Some(paint_val) = st.get("paint")
                && let Some(paint) = build_paint(paint_val, colors, w, h, layer_opacity)
            {
                let stroke = Stroke {
                    width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, layer_tf, None);
            }
        }
    }
}

/// Filter what is already painted behind the shape, inside its outline (`backdrop` effects).
pub fn paint_backdrop(pixmap: &mut Pixmap, layer: &Value, w: f32, h: f32, transform: Transform) {
    let Some(path) = layer
        .get("geometry")
        .and_then(|g| build_shape_path(g, layer.get("corners"), w, h))
    else {
        return;
    };
    let path = &path;
    if let Some(effects) = layer.get("effects").and_then(Value::as_array) {
        let scale = (transform.sx.hypot(transform.ky)).max(0.01);
        for fx in effects {
            if fx.get("kind").and_then(Value::as_str) == Some("backdrop") {
                // Only what the shape covers, plus what the blur pulls in from around it.
                let blur = fx.get("blur").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let Some((left, top, mut bg)) =
                    clone_around(pixmap, path, transform, (blur * scale * 3.0).ceil())
                else {
                    continue;
                };
                apply_image_filters(&mut bg, fx, scale, true);
                let mut mask = Mask::new(pixmap.width(), pixmap.height());
                if let Some(m) = mask.as_mut() {
                    let clip_path = layer
                        .get("geometry")
                        .and_then(|g| build_mask_outline_path(g, layer.get("corners"), w, h));
                    m.fill_path(
                        clip_path.as_ref().unwrap_or(path),
                        FillRule::Winding,
                        true,
                        transform,
                    );
                }
                pixmap.draw_pixmap(
                    left,
                    top,
                    bg.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    mask.as_ref(),
                );
            }
        }
    }
}

/// Paint fills and strokes for a geometric `Path`.
#[allow(clippy::too_many_arguments)]
pub fn paint_shape(
    pixmap: &mut Pixmap,
    path: &Path,
    layer: &Value,
    colors: &ColorContext,
    resources: Option<&Value>,
    w: f32,
    h: f32,
    transform: Transform,
    layer_opacity: f32,
    time_ms: Option<f64>,
) {
    let blend = parse_blend_mode(layer.get("blend").and_then(Value::as_str));
    if let Some(fills) = layer.get("fills").and_then(Value::as_array) {
        for fill in painting_order(fills, resources) {
            if fill.get("kind").and_then(Value::as_str) == Some("image") {
                if let Some(mut tmp) = Pixmap::new(pixmap.width(), pixmap.height()) {
                    paint_image_fill(&mut tmp, fill, w, h, transform, layer_opacity);
                    let mut mask = Mask::new(pixmap.width(), pixmap.height());
                    if let Some(m) = mask.as_mut() {
                        m.fill_path(path, FillRule::Winding, true, transform);
                    }
                    let pp = PixmapPaint {
                        blend_mode: blend,
                        ..PixmapPaint::default()
                    };
                    pixmap.draw_pixmap(
                        0,
                        0,
                        tmp.as_ref(),
                        &pp,
                        Transform::identity(),
                        mask.as_ref(),
                    );
                }
            } else {
                paint_fill(pixmap, path, fill, colors, (w, h), transform, layer_opacity, blend, None, time_ms);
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

/// The pixels under `path` with `margin` more on each side, and where they start;
/// `None` when the shape is outside the pixmap.
fn clone_around(
    pixmap: &Pixmap,
    path: &Path,
    transform: Transform,
    margin: f32,
) -> Option<(i32, i32, Pixmap)> {
    let b = path.bounds().transform(transform)?;
    let clamp = |v: f32, max: u32| v.clamp(0.0, max as f32) as i32;
    let left = clamp((b.left() - margin).floor(), pixmap.width());
    let top = clamp((b.top() - margin).floor(), pixmap.height());
    let right = clamp((b.right() + margin).ceil(), pixmap.width());
    let bottom = clamp((b.bottom() + margin).ceil(), pixmap.height());
    let rect = tiny_skia::IntRect::from_ltrb(left, top, right, bottom)?;
    Some((left, top, pixmap.clone_rect(rect)?))
}

/// Trim the box `(0..w, 0..h)` of a picture to the rounded corners of its layer.
pub fn round_corners(
    pixmap: &mut Pixmap,
    corners: Option<&Value>,
    w: f32,
    h: f32,
    transform: Transform,
) {
    let radii = parse_corners(corners, w, h);
    if radii == [0.0; 4] {
        return;
    }
    if let Some(path) = rounded_rect_path(0.0, 0.0, w, h, radii)
        && let Some(mut mask) = Mask::new(pixmap.width(), pixmap.height())
    {
        mask.fill_path(&path, FillRule::Winding, true, transform);
        pixmap.apply_mask(&mask);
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

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_figure_keeps_its_stroke_in_the_box() {
        let bounds = |geometry: Value, layer: Value| {
            let b = build_layer_path(&geometry, &layer, 200.0, 100.0).expect("path").compute_tight_bounds().expect("bounds");
            [b.left(), b.top(), b.right(), b.bottom()].map(|v| (v * 10.0).round() / 10.0)
        };
        let preset = |name: &str| json!({ "kind": "preset", "name": name });
        let stroked = |width: f64| json!({ "strokes": [{ "width": width, "paint": { "kind": "color", "value": "#ffffff" } }] });
        let line = json!({ "kind": "line" });
        assert_eq!(bounds(line.clone(), json!({})), [0.0, 50.0, 200.0, 50.0]);
        assert_eq!(bounds(line, stroked(4.0)), [2.0, 50.0, 198.0, 50.0]);
        for figure in ["blob", "heart", "burst", "arch"].map(preset).into_iter().chain([json!({ "kind": "ellipse" })]) {
            assert_eq!(bounds(figure.clone(), json!({})), [0.0, 0.0, 200.0, 100.0], "{figure}");
            assert_eq!(bounds(figure.clone(), stroked(8.0)), [4.0, 4.0, 196.0, 96.0], "{figure}");
            // At most a quarter of the short side.
            assert_eq!(bounds(figure.clone(), stroked(90.0)), [25.0, 25.0, 175.0, 75.0], "{figure}");
            let mut aligned = stroked(8.0);
            aligned["strokes"][0]["align"] = json!("outside");
            assert_eq!(bounds(figure, aligned), [0.0, 0.0, 200.0, 100.0]);
        }
        // The stroke of a rectangle is centred on the edge of its box.
        for figure in [json!({ "kind": "rect" }), preset("rect")] {
            assert_eq!(bounds(figure, stroked(8.0)), [0.0, 0.0, 200.0, 100.0]);
        }
    }

    #[test]
    fn a_window_mask_scoped_to_its_group_frames_only_its_box() {
        let alpha_outside = |mask: Value| {
            let layer = json!({ "geometry": { "kind": "ellipse" }, "mask": mask, "fills": [{ "kind": "color", "value": "#111111" }] });
            let colors = ColorContext::from_document(&Value::Null, None);
            let mut pm = Pixmap::new(200, 200).expect("pixmap");
            let own = Transform::from_translate(50.0, 50.0);
            apply_mask_layer(&mut pm, &layer, &colors, None, 200.0, 200.0, 100.0, 100.0, Transform::identity(), own, 1.0, None);
            let alpha = |x, y| pm.pixel(x, y).map(|p| p.alpha());
            // The corner of its box is painted and its figure is a hole either way.
            assert_eq!((alpha(52, 52), alpha(100, 100)), (Some(255), Some(0)));
            alpha(10, 10)
        };
        assert_eq!(alpha_outside(json!({ "scope": "group" })), Some(0));
        assert_eq!(alpha_outside(json!({})), Some(255));
    }

    #[test]
    fn a_gradient_stroke_spans_its_figure_and_stays_in_the_box() {
        let geometry = json!({ "kind": "ellipse" });
        let gradient = json!({ "type": "linear", "angle": 90, "stops": [{ "color": "#ff0000", "at": 0 }, { "color": "#0000ff", "at": 1 }] });
        let layer = json!({ "geometry": geometry, "strokes": [{ "width": 8, "paint": { "kind": "gradient", "gradient": gradient } }] });
        let path = build_layer_path(&geometry, &layer, 100.0, 100.0).expect("path");
        assert_eq!(path.compute_tight_bounds().map(|b| b.left().round()), Some(4.0));
        let colors = ColorContext::from_document(&Value::Null, None);
        let mut pm = Pixmap::new(100, 100).expect("pixmap");
        paint_shape(&mut pm, &path, &layer, &colors, None, 100.0, 100.0, Transform::identity(), 1.0, None);
        let at = |x| pm.pixel(x, 50).map_or((0, 0, 0), |p| (p.red(), p.blue(), p.alpha()));
        assert!(at(4).0 > 230 && at(95).1 > 230 && at(50).2 == 0);
    }

    #[test]
    fn the_stroke_of_a_curved_preset_is_as_wide_as_it_says() {
        let geometry = json!({ "kind": "preset", "name": "blob" });
        let layer = json!({ "geometry": geometry, "strokes": [{ "width": 6, "paint": { "kind": "color", "value": "#ffffff" } }] });
        let colors = ColorContext::from_document(&Value::Null, None);
        let mut pm = Pixmap::new(400, 400).expect("pixmap");
        let path = build_layer_path(&geometry, &layer, 400.0, 400.0).expect("path");
        paint_shape(&mut pm, &path, &layer, &colors, None, 400.0, 400.0, Transform::identity(), 1.0, None);
        let row = (0..200).filter(|x| pm.pixel(*x, 200).is_some_and(|p| p.alpha() > 127)).count();
        assert_eq!(row, 6);
    }

    #[test]
    fn a_picture_takes_the_corners_of_its_layer() {
        let mut pm = Pixmap::new(100, 100).expect("pixmap");
        pm.fill(tiny_skia::Color::BLACK);
        let half = Transform::from_scale(0.5, 0.5);
        round_corners(&mut pm, Some(&serde_json::json!([40, 0, 0, 0])), 200.0, 200.0, half);
        let alpha = |x, y| pm.pixel(x, y).map(|p| p.alpha());
        assert_eq!((alpha(1, 1), alpha(98, 1), alpha(50, 50)), (Some(0), Some(255), Some(255)));
    }
}
