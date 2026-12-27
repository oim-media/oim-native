// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Pattern tiles (`patterns.ts` of `@oim-media/core`) and the painting of every fill of a layer.

use crate::artistic::{base_system_svg_fontdb, escape_xml};
use crate::color::{ColorContext, is_markup_color};
use crate::generative::generative_svg;
use crate::geometry::paths_svg;
use crate::paint::build_paint;
use resvg::usvg;
use serde_json::Value;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, Mask, Paint, Path, Pattern, Pixmap, PixmapPaint, SpreadMode,
    Transform,
};

/// The side of a tile, in canvas units, before the pattern's scale.
const TILE: f64 = 160.0;
const DEFAULT_COUNT: f64 = 15.0;
const DEFAULT_DISPERSION: f64 = 0.5;
/// Figures of a drawing. Core holds the spread layout to it; here it is the limit of all.
const MAX_FIGURES: f64 = 600.0;
const MAX_FIGURE_MARKUP: usize = 8000;
const MAX_LETTERS: usize = 64;
/// The schema's own limit.
const MAX_KINDS: usize = 16;
/// What a figure that travels in the file may be made of: nothing that loads or multiplies.
const FIGURE_TAGS: [&str; 14] = [
    "svg", "g", "path", "circle", "ellipse", "rect", "line", "polyline", "polygon", "title", "defs",
    "linearGradient", "radialGradient", "stop",
];

fn seeded_random(seed: f64) -> f64 {
    let x = seed.sin() * 10000.0;
    x - x.floor()
}

fn pattern_preset_svg(name: &str) -> Option<&'static str> {
    match name {
        "clouds" => Some(r#"<path d="M17.5 19A5.5 5.5 0 0 0 18 8.02a7.5 7.5 0 0 0-14.93 2.1A5.5 5.5 0 0 0 4.5 21h13a1 1 0 0 0 0-2z" />"#),
        "stars" => Some(r#"<path d="M12 2l3.09 6.26L22 9.27l-5 4.87 1.18 6.88L12 17.77l-6.18 3.25L7 14.14 2 9.27l6.91-1.01L12 2z" />"#),
        "heart" => Some(r#"<path d="M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z" />"#),
        "bubbles" => Some(r#"<circle cx="12" cy="12" r="8" fill="none" stroke="currentColor" stroke-width="2" /><circle cx="15" cy="9" r="2" />"#),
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

fn is_line(name: &str) -> bool {
    matches!(name, "waves" | "grid" | "stripes" | "zigzags")
}

/// An attribute of a tag, read as loosely as the core's expression does.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    tag.match_indices(name).find_map(|(at, _)| {
        if !tag[..at].is_empty() && !tag[..at].ends_with(char::is_whitespace) {
            return None;
        }
        let rest = tag[at + name.len()..].trim_start().strip_prefix('=')?.trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        rest[1..].split(quote).next()
    })
}

/// A drawing of the file in the 24-unit box every figure is placed by, with the paint its root said.
fn custom_figure(item: &str) -> Option<String> {
    let known = |tag: &str| {
        let name = tag.trim_start_matches('/');
        FIGURE_TAGS.contains(&name.split(|c: char| c.is_whitespace() || matches!(c, '/' | '>')).next().unwrap_or(""))
    };
    if !item.split('<').skip(1).all(known) {
        return None;
    }
    let (root, inner) = match item.find("<svg") {
        Some(at) => {
            let (tag, rest) = item[at + 4..].split_once('>')?;
            (tag, &rest[..rest.rfind("</svg>")?])
        }
        None => ("", item),
    };
    let mut out = String::from("<g");
    for name in ["fill", "fill-rule", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin"] {
        // The tile's group sets stroke-width 0; SVG's own default is 1.
        let default = (name == "stroke-width").then_some("1");
        if let Some(value) = attribute(root, name).or(default).filter(|v| !v.contains(['<', '"'])) {
            let _ = write!(out, r#" {name}="{value}""#);
        }
    }
    let side = |name| attribute(root, name)?.trim_end_matches("px").parse::<f64>().ok();
    let view: Vec<f64> = match attribute(root, "viewBox") {
        Some(v) => v
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|n| !n.is_empty())
            .filter_map(|n| n.parse().ok())
            .collect(),
        None => [Some(0.0), Some(0.0), side("width"), side("height")].into_iter().flatten().collect(),
    };
    if let [x, y, w, h] = view[..]
        && w > 0.0
        && h > 0.0
        && [x, y, w, h].iter().all(|v| v.is_finite())
    {
        let k = 24.0 / w.max(h);
        let (tx, ty) = ((24.0 - w * k) / 2.0 - x * k, (24.0 - h * k) / 2.0 - y * k);
        let _ = write!(out, r#" transform="translate({tx}, {ty}) scale({k})""#);
    }
    let _ = write!(out, ">{inner}</g>");
    Some(out)
}

/// One figure's markup.
fn figure_markup(item: &str) -> Option<String> {
    if let Some(preset) = pattern_preset_svg(item) {
        return Some(preset.to_string());
    }
    if item.contains('<') {
        return custom_figure(item);
    }
    let safe = escape_xml(item);
    if item.starts_with(['M', 'm']) {
        return Some(format!(r#"<path d="{safe}"/>"#));
    }
    // A long text drawn hundreds of times would take too long.
    if item.chars().count() > MAX_LETTERS {
        return None;
    }
    // Letters or an emoji, with the font of the system. The web counts UTF-16 units.
    let size = match item.encode_utf16().count() {
        0..=2 => 16,
        3..=4 => 11,
        _ => 8,
    };
    Some(format!(
        r#"<text x="12" y="12" font-size="{size}" font-family="system-ui, 'Segoe UI', sans-serif" text-anchor="middle" dominant-baseline="central">{safe}</text>"#
    ))
}

struct Layout<'a> {
    kinds: usize,
    scale: f64,
    sizes: &'a [f64],
    counts: &'a [f64],
    dispersions: &'a [f64],
    count: f64,
    dispersion: f64,
    spread: usize,
}

struct Figure {
    kind: usize,
    /// Its turn, for the patterns whose colours take turns.
    index: usize,
    x: f64,
    y: f64,
    scale: f64,
    rotation: f64,
}

impl Layout<'_> {
    fn at(list: &[f64], i: usize, default: f64) -> f64 {
        list.get(i).copied().unwrap_or(default)
    }

    fn share(&self, kind: usize) -> f64 {
        let even = (self.count / self.kinds as f64 + 0.5).floor().max(1.0);
        Self::at(self.counts, kind, even).clamp(0.0, MAX_FIGURES)
    }

    /// Each kind of figure has its own colour, instead of taking turns.
    fn own_colors(&self) -> bool {
        !self.counts.is_empty() || !self.dispersions.is_empty() || (self.spread > 1 && self.kinds > 1)
    }

    /// How many tiles a side it covers before it repeats: a crowded pattern gets fewer.
    fn bounded_spread(&self) -> usize {
        let per_tile: f64 = (0..self.kinds).map(|k| self.share(k).floor()).sum();
        let mut spread = self.spread.clamp(1, 4);
        while spread > 1 && per_tile * (spread * spread) as f64 > MAX_FIGURES {
            spread -= 1;
        }
        spread
    }

    /// The figures of a tile, with the copies that cross its edges.
    fn figures(&self) -> Vec<Figure> {
        if self.spread > 1 {
            return self.spread_figures();
        }
        let mut out = Vec::new();
        let own = self.own_colors();
        let mut left = MAX_FIGURES;
        for group in 0..if own { self.kinds } else { 1 } {
            let n = if own { self.share(group) } else { self.count }.min(left);
            left -= n;
            let cols = n.sqrt().ceil().max(1.0);
            let grid = TILE / cols;
            for idx in 0..n.ceil() as usize {
                let (row, col) = ((idx as f64 / cols).floor(), idx as f64 % cols);
                let kind = if own { group } else { idx % self.kinds };
                let dispersion = if own {
                    Self::at(self.dispersions, group, self.dispersion)
                } else {
                    self.dispersion
                };
                let seed = (group * 100 + idx) as f64 * 23.456 + 1.23;
                let place = |cell: f64, seed: f64| {
                    let off = (seeded_random(seed) - 0.5) * grid * dispersion * 1.5;
                    (cell * grid + grid / 2.0 + off).clamp(5.0, TILE - 5.0)
                };
                let (x, y) = (place(col, seed), place(row, seed + 7.4));
                let size = Self::at(self.sizes, kind, 1.0) * self.scale;
                let figure = (x, y, seed, dispersion, size);
                self.copies(&mut out, kind, idx, figure, |_| 30.0);
            }
        }
        out
    }

    fn copies(
        &self,
        out: &mut Vec<Figure>,
        kind: usize,
        index: usize,
        (x, y, seed, dispersion, size): (f64, f64, f64, f64, f64),
        reach: impl Fn(f64) -> f64,
    ) {
        let side = TILE * self.spread as f64;
        let scale = (0.8 + (seeded_random(seed + 13.9) - 0.5) * 0.7 * dispersion) * size;
        let rotation = seeded_random(seed + 19.3) * 360.0 * dispersion;
        let reach = reach(scale);
        let inside = |v: f64| v > -reach && v < side + reach;
        for dx in [-side, 0.0, side] {
            for dy in [-side, 0.0, side] {
                if inside(x + dx) && inside(y + dy) {
                    out.push(Figure { kind, index, x: x + dx, y: y + dy, scale, rotation });
                }
            }
        }
    }

    /// Every figure shares one grid, dealt in random order, and moves inside its own cell.
    fn spread_figures(&self) -> Vec<Figure> {
        let side = TILE * self.spread as f64;
        let tiles = self.spread * self.spread;
        let mut dealt: Vec<usize> = (0..self.kinds)
            .flat_map(|kind| std::iter::repeat_n(kind, self.share(kind).floor() as usize * tiles))
            .collect();
        for i in (1..dealt.len()).rev() {
            let j = seeded_random(i as f64 * 17.137 + 3.71) * (i as f64 + 1.0);
            dealt.swap(i, j as usize);
        }
        let total = dealt.len();
        let rows = ((total as f64).sqrt().round() as usize).max(1);
        let mut placed: Vec<(f64, f64)> = Vec::with_capacity(total);
        let mut out = Vec::new();
        for row in 0..rows {
            let first = row * total / rows;
            let in_row = (row + 1) * total / rows - first;
            for col in 0..in_row {
                let index = first + col;
                let kind = dealt[index];
                let dispersion = Self::at(self.dispersions, kind, self.dispersion).clamp(0.0, 1.0);
                let seed = index as f64 * 23.456 + 1.23;
                // Of a few random spots in its cell, the farthest from the figures already placed.
                let (mut x, mut y, mut best) = (0.0, 0.0, -1.0);
                for t in 0..8 {
                    let spot = |cell: usize, seed: f64, cells: usize| {
                        (cell as f64 + 0.5 + (seeded_random(seed) - 0.5) * dispersion) * side
                            / cells as f64
                    };
                    let px = spot(col, seed + t as f64 * 3.17, in_row);
                    let py = spot(row, seed + 7.4 + t as f64 * 5.71, rows);
                    let near = |a: f64, b: f64| (a - b).abs().min(side - (a - b).abs());
                    let gap = placed
                        .iter()
                        .map(|(ox, oy)| near(*ox, px).powi(2) + near(*oy, py).powi(2))
                        .fold(f64::INFINITY, f64::min);
                    if gap > best {
                        (x, y, best) = (px, py, gap);
                    }
                }
                placed.push((x, y));
                let size = Self::at(self.sizes, kind, 1.0) * self.scale;
                self.copies(&mut out, kind, index, (x, y, seed, dispersion, size), |s| {
                    17.0 * s + 2.0
                });
            }
        }
        out
    }
}

/// A colour of the file that is safe inside markup.
fn css<'a>(value: Option<&'a Value>, colors: &'a ColorContext) -> Option<&'a str> {
    colors.resolve_str(value?).filter(|s| is_markup_color(s))
}

/// The tile of a pattern as SVG, the side it is drawn with and the one it is seen with, in canvas units.
fn pattern_svg(pat: &Value, colors: &ColorContext) -> (String, f64, f64) {
    let numbers = |key: &str| -> Vec<f64> {
        let list = pat.get(key).and_then(Value::as_array);
        list.into_iter().flatten().filter_map(Value::as_f64).collect()
    };
    let scale = pat.get("scale").and_then(Value::as_f64).filter(|s| *s > 0.0).unwrap_or(1.0);
    let bg = css(pat.get("bg"), colors).unwrap_or("none");
    let inks = pat.get("colors").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);

    // A stored drawing: the colours it was drawn with become the ones of the palette.
    if let Some(tile) = pat.get("tile") {
        let mut tile = tile.clone();
        let swaps: Vec<(&str, &str)> = [(pat.get("bg"), bg)]
            .into_iter()
            .chain(inks.first().map(|ink| (Some(ink), css(Some(ink), colors).unwrap_or("none"))))
            .filter_map(|(raw, now)| Some((written_color(raw?)?, now)))
            .collect();
        for path in tile.get_mut("paths").and_then(Value::as_array_mut).into_iter().flatten() {
            for key in ["fill", "stroke"] {
                if let Some(ink) = path.get_mut(key)
                    && let Some((_, now)) =
                        swaps.iter().find(|(raw, _)| ink.as_str().is_some_and(|c| c.eq_ignore_ascii_case(raw)))
                {
                    *ink = (*now).into();
                }
            }
        }
        let side = TILE as f32;
        return (paths_svg(&tile, ("none", "none"), side, side, 1.0).unwrap_or_default(), TILE, TILE * scale);
    }

    let mut inks: Vec<&str> = inks.iter().filter_map(|c| css(Some(c), colors)).collect();
    if inks.is_empty() {
        inks.push("#000000");
    }
    let fits = |s: &&str| s.len() <= MAX_FIGURE_MARKUP;
    let preset = pat.get("preset").and_then(Value::as_str).filter(fits).unwrap_or("clouds");
    let mut items: Vec<&str> = pat
        .get("svgs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(MAX_KINDS)
        .map(|s| if s.is_empty() || !fits(&s) { preset } else { s })
        .collect();
    if items.is_empty() {
        items.push(preset);
    }
    let (sizes, counts, dispersions) = (numbers("sizes"), numbers("counts"), numbers("dispersions"));
    let mut layout = Layout {
        kinds: items.len(),
        scale,
        sizes: &sizes,
        counts: &counts,
        dispersions: &dispersions,
        count: DEFAULT_COUNT,
        dispersion: DEFAULT_DISPERSION,
        spread: pat.get("spread").and_then(Value::as_f64).unwrap_or(1.0) as usize,
    };
    layout.spread = layout.bounded_spread();

    // Each figure is written once and used many times.
    let mut defs = String::new();
    let mut body = String::new();
    let mut written = std::collections::HashSet::new();
    for f in layout.figures() {
        let ink = if layout.own_colors() {
            inks.get(f.kind).copied().unwrap_or(inks[0])
        } else {
            inks[f.index % inks.len()]
        };
        let id = format!("f{}-{}", f.kind, inks.iter().position(|c| *c == ink).unwrap_or(0));
        if written.insert(id.clone()) {
            let item = items[f.kind];
            let (fill, stroke, width) =
                if is_line(item) { ("none", ink, "1.5") } else { (ink, "none", "0") };
            let markup = figure_markup(item).unwrap_or_default().replace("currentColor", ink);
            let _ = write!(
                defs,
                r#"<g id="{id}" fill="{fill}" stroke="{stroke}" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round">{markup}</g>"#
            );
        }
        let _ = write!(
            body,
            r##"<use href="#{id}" transform="translate({}, {}) scale({}) rotate({}) translate(-12, -12)"/>"##,
            f.x, f.y, f.scale, f.rotation
        );
    }
    let side = TILE * layout.spread as f64;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}" viewBox="0 0 {side} {side}"><defs>{defs}</defs><rect width="100%" height="100%" fill="{bg}"/>{body}</svg>"#
    );
    (svg, side, side * scale)
}

/// The colour a tile was drawn with: the one written next to its role or its modes.
fn written_color(value: &Value) -> Option<&str> {
    value.as_str().or_else(|| value.get("fallback").or(value.get("value"))?.as_str())
}

type DrawnKey = (String, u32, u32, [u32; 6]);

/// The markup drawn on a pixmap of that size. The last ones are kept: a background is the same
/// in every frame of an animation.
fn draw(svg: String, width: u32, height: u32, tf: Transform) -> Option<Arc<Pixmap>> {
    static DRAWN: Mutex<Vec<(DrawnKey, Arc<Pixmap>)>> = Mutex::new(Vec::new());
    const KEPT: usize = 8;
    let place = [tf.sx, tf.kx, tf.ky, tf.sy, tf.tx, tf.ty].map(f32::to_bits);
    let key = (svg, width, height, place);
    let lock = || DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, hit)) = lock().iter().find(|(k, _)| *k == key) {
        return Some(Arc::clone(hit));
    }
    let mut options = usvg::Options::default();
    // A picture the markup names is not loaded: it could be any file of the computer.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options.image_href_resolver.resolve_data = Box::new(|_, _, _| None);
    if key.0.contains("<text ") {
        options.fontdb = Arc::clone(base_system_svg_fontdb());
    }
    let tree = usvg::Tree::from_str(&key.0, &options).ok()?;
    let mut drawn = Pixmap::new(width, height)?;
    resvg::render(&tree, tf, &mut drawn.as_mut());
    let drawn = Arc::new(drawn);
    let mut kept = lock();
    if kept.len() == KEPT {
        kept.remove(0);
    }
    kept.push((key, Arc::clone(&drawn)));
    Some(drawn)
}

/// Paint one fill of a layer or of the canvas, except a picture, inside `path` (and `mask`).
#[allow(clippy::too_many_arguments)]
pub fn paint_fill(
    pixmap: &mut Pixmap,
    path: &Path,
    fill: &Value,
    colors: &ColorContext,
    (w, h): (f32, f32),
    transform: Transform,
    opacity: f32,
    blend: BlendMode,
    mask: Option<&Mask>,
) {
    let alpha = fill.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32 * opacity;
    let alpha = alpha.clamp(0.0, 1.0);
    match fill.get("kind").and_then(Value::as_str) {
        Some("pattern") => {
            let Some(pat) = fill.get("pattern") else { return };
            let (svg, drawn_side, side) = pattern_svg(pat, colors);
            // Drawn at the size it is seen, so it is not blurred when it repeats.
            let seen = side as f32 * transform.sx.hypot(transform.ky);
            let pixels = seen.round().clamp(1.0, 2048.0);
            let k = pixels / drawn_side as f32;
            let at = Transform::from_scale(k, k);
            let Some(tile) = draw(svg, pixels as u32, pixels as u32, at) else { return };
            let k = side as f32 / pixels;
            let paint = Paint {
                shader: Pattern::new(
                    tile.as_ref().as_ref(),
                    SpreadMode::Repeat,
                    FilterQuality::Bilinear,
                    alpha,
                    Transform::from_scale(k, k),
                ),
                blend_mode: blend,
                anti_alias: true,
                ..Paint::default()
            };
            pixmap.fill_path(path, &paint, FillRule::Winding, transform, mask);
        }
        Some("generative") => {
            let Some(config) = fill.get("generative") else { return };
            // The drawing is one unit taller than the box: centred, as `background-size: cover`.
            let (svg, at) = (generative_svg(config, colors, w, h), transform.pre_translate(0.0, -0.5));
            let Some(drawn) = draw(svg, pixmap.width(), pixmap.height(), at) else { return };
            let mut clip = Mask::new(pixmap.width(), pixmap.height());
            if let Some(clip) = clip.as_mut() {
                clip.fill_path(path, FillRule::Winding, true, transform);
            }
            let paint = PixmapPaint { opacity: alpha, blend_mode: blend, ..PixmapPaint::default() };
            let mask = mask.or(clip.as_ref());
            pixmap.draw_pixmap(0, 0, drawn.as_ref().as_ref(), &paint, Transform::identity(), mask);
        }
        _ => {
            if let Some(mut paint) = build_paint(fill, colors, w, h, opacity) {
                paint.blend_mode = blend;
                pixmap.fill_path(path, &paint, FillRule::Winding, transform, mask);
            }
        }
    }
}

/// Fills in the order they are painted: as listed, first at the bottom, and the pictures on top.
pub fn painting_order<'a>(fills: &'a [Value], resources: Option<&'a Value>) -> Vec<&'a Value> {
    let mut out: Vec<&Value> =
        fills.iter().map(|f| crate::paint::resolve_resource(f, resources)).collect();
    out.sort_by_key(|f| f.get("kind").and_then(Value::as_str) == Some("image"));
    out
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn places_the_figures_where_the_cases_shared_with_the_other_players_say() {
        let cases: Value =
            serde_json::from_str(include_str!("../tests/data/pattern-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let options = &case["options"];
            let name = &case["name"];
            let list = |key: &str| -> Vec<f64> {
                options[key].as_array().into_iter().flatten().filter_map(Value::as_f64).collect()
            };
            let number = |key: &str, default| options[key].as_f64().unwrap_or(default);
            let (sizes, counts, dispersions) = (list("sizes"), list("counts"), list("dispersions"));
            let layout = Layout {
                kinds: options["svgs"].as_array().map_or(1, Vec::len),
                scale: number("scale", 1.0),
                sizes: &sizes,
                counts: &counts,
                dispersions: &dispersions,
                count: number("count", DEFAULT_COUNT),
                dispersion: number("dispersion", DEFAULT_DISPERSION),
                spread: number("spread", 1.0) as usize,
            };
            let mut got: Vec<[f64; 4]> =
                layout.figures().iter().map(|f| [f.x, f.y, f.scale, f.rotation]).collect();
            let mut want: Vec<[f64; 4]> = case["figures"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| ["x", "y", "scale", "rotation"].map(|k| f[k].as_f64().unwrap()))
                .collect();
            assert_eq!(got.len(), want.len(), "{name}");
            let order = |a: &[f64; 4], b: &[f64; 4]| {
                a[3].total_cmp(&b[3]).then(a[0].total_cmp(&b[0])).then(a[1].total_cmp(&b[1]))
            };
            got.sort_by(order);
            want.sort_by(order);
            for (a, b) in got.iter().zip(&want) {
                for (a, b) in a.iter().zip(b) {
                    assert!((a - b).abs() < 0.011, "{name}: {a} is not {b}");
                }
            }
        }
    }

    fn painted(fills: Value, document: &Value) -> Vec<(u8, u8, u8)> {
        let colors = ColorContext::from_document(document, None);
        let mut pixmap = Pixmap::new(320, 320).unwrap();
        let rect = tiny_skia::Rect::from_xywh(0.0, 0.0, 320.0, 320.0).unwrap();
        let path = tiny_skia::PathBuilder::from_rect(rect);
        let none = Transform::identity();
        for fill in painting_order(fills.as_array().unwrap(), None) {
            let blend = BlendMode::SourceOver;
            paint_fill(&mut pixmap, &path, fill, &colors, (320.0, 320.0), none, 1.0, blend, None);
        }
        [(80, 80), (240, 80), (5, 5)]
            .map(|(x, y)| pixmap.pixel(x, y).map_or((0, 0, 0), |p| (p.red(), p.green(), p.blue())))
            .to_vec()
    }

    #[test]
    fn a_stored_tile_repeats_and_the_last_fill_is_on_top() {
        let red = json!({ "kind": "color", "value": "#ff0000" });
        let tile = json!({ "kind": "pattern", "pattern": {
            "colors": [{ "var": "accent", "fallback": "#00ff00" }],
            "tile": { "viewBox": [0, 0, 160, 160], "paths": [{ "d": "M60 60H100V100H60Z", "fill": "#00FF00" }] },
        } });
        let dots = [(0, 255, 0), (0, 255, 0), (255, 0, 0)];
        assert_eq!(painted(json!([red, tile]), &Value::Null), dots);
        assert_eq!(painted(json!([tile, red]), &Value::Null), [(255, 0, 0); 3]);

        // A palette recolours what the tile was drawn with.
        let blue = json!({ "variables": { "values": { "accent": "#0000ff" } } });
        assert_eq!(painted(json!([red, tile]), &blue)[0], (0, 0, 255));
    }

    #[test]
    fn a_figure_of_the_file_fits_its_box_and_loads_nothing() {
        let icon = r#"<svg width="100%" viewBox="0 0 512 256" fill="none" stroke='currentColor'><path d="M0 0H9"/></svg>"#;
        let got = figure_markup(icon).unwrap();
        assert!(got.contains("translate(0, 6) scale(0.046875)"), "{got}");
        assert!(got.contains(r#"fill="none" stroke="currentColor" stroke-width="1""#), "{got}");
        for bad in [
            "<svg><image href='a.png'/></svg>",
            "<!DOCTYPE a><svg></svg>",
            "<g><x:use href='#a'/></g>",
            "<svg><svg:use href='#a'/></svg>",
            "<svg><style>a{}</style></svg>",
        ] {
            assert_eq!(figure_markup(bad), None, "{bad}");
        }
        let crowd = json!({ "counts": vec![1e300; 40], "svgs": vec!["dots"; 40], "spread": 4 });
        let colors = ColorContext::from_document(&Value::Null, None);
        let (svg, ..) = pattern_svg(&crowd, &colors);
        // Each figure is written up to four times: the copies across the edges.
        assert!(svg.matches("<use").count() <= 4 * MAX_FIGURES as usize);

        let ink = json!({ "bg": "rgba(0,0,0,1,\"/><image/>)", "colors": ["rgb(0,0,0,1,\"/><image/>)"] });
        assert!(!pattern_svg(&ink, &colors).0.contains("image"));

        let long = format!("rgb(0,0,0,1,{})", "0".repeat(100_000));
        let figure = format!("<svg><path d=\"{}\"/></svg>", "M0 0".repeat(30_000));
        for huge in [json!({ "bg": long, "colors": [long] }), json!({ "preset": figure })] {
            assert!(pattern_svg(&huge, &colors).0.len() < 100_000);
        }
    }

    #[test]
    fn a_figure_of_letters_is_a_text_of_the_size_the_web_gives_it() {
        let size = |item: &str| {
            let got = figure_markup(item)?;
            attribute(&got, "font-size").map(str::to_string)
        };
        assert_eq!(size("\u{25cf}").as_deref(), Some("16"));
        assert_eq!(size("\u{1f384}").as_deref(), Some("16"));
        assert_eq!(size("\u{2744}\u{fe0f}!").as_deref(), Some("11"));
        // A flag: two characters, four units.
        assert_eq!(size("\u{1f1ea}\u{1f1f8}").as_deref(), Some("11"));
        assert_eq!(size("hello").as_deref(), Some("8"));
        assert!(figure_markup("&\"").unwrap().ends_with(">&amp;&quot;</text>"));
        assert_eq!(figure_markup(&"a".repeat(MAX_LETTERS + 1)), None);
    }
}
