// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Pattern tiles (`patterns.ts` of `@oim-media/core`) and the painting of every fill of a layer.

use crate::artistic::{base_system_svg_fontdb, escape_xml};
use crate::color::{ColorContext, is_markup_color};
use crate::generative::generative_svg;
use crate::geometry::paths_svg;
use crate::paint::{build_paint, gradient_stops};
use resvg::usvg;
use serde_json::Value;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint, Path, Pattern, Pixmap,
    PixmapPaint, Point, RadialGradient, Rect, SpreadMode, Transform,
};

/// The side of a tile, in canvas units, before the pattern's scale.
const TILE: f64 = 160.0;
/// The most pixels a side of a drawn tile. Noise, worked out pixel by pixel, has a lower limit.
const MAX_TILE: f32 = 2048.0;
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

/// Noise in the colour `ink` over the whole drawing.
pub fn noise(ink: &str, frequency: &str, octaves: u8) -> String {
    format!(
        r#"<filter id="t" x="0" y="0" width="100%" height="100%"><feTurbulence type="fractalNoise" baseFrequency="{frequency}" numOctaves="{octaves}" stitchTiles="stitch" result="n"/><feColorMatrix in="n" type="luminanceToAlpha" result="a"/><feFlood flood-color="{ink}"/><feComposite in2="a" operator="in"/></filter><rect width="100%" height="100%" filter="url(#t)"/>"#
    )
}

type DrawnKey = (String, u32, u32, [u32; 6]);
static DRAWN: Mutex<Vec<(DrawnKey, Arc<Pixmap>)>> = Mutex::new(Vec::new());

/// The markup drawn on a pixmap of that size. The last ones are kept: a background is the same
/// in every frame of an animation.
pub fn draw(svg: String, width: u32, height: u32, tf: Transform) -> Option<Arc<Pixmap>> {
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

/// The direction and the seconds per lap of a pattern that moves.
fn pattern_motion(fill: &Value) -> Option<(&str, f64)> {
    let motion = fill.get("pattern")?.get("motion")?;
    let period = motion.get("period")?.as_f64().filter(|p| p.is_finite() && *p > 0.0)?;
    let direction = motion.get("direction").map_or(Some("right"), Value::as_str)?;
    ["right", "left", "up", "down", "zoom-in", "zoom-out", "pulse"]
        .contains(&direction)
        .then_some((direction, period))
}

/// Whether any of the fills is a pattern that moves.
pub fn moves(fills: &[Value], resources: Option<&Value>) -> bool {
    fills.iter().any(|f| pattern_motion(crate::paint::resolve_resource(f, resources)).is_some())
}

/// Where a pattern is at `time_ms`: how far it has gone, in tiles, its zoom and its opacity.
fn pattern_at(fill: &Value, time_ms: Option<f64>) -> ((f64, f64), f64, f64) {
    let still = ((0.0, 0.0), 1.0, 1.0);
    let (Some((direction, period)), Some(time)) = (pattern_motion(fill), time_ms) else { return still };
    let laps = time / 1000.0 / period;
    if !laps.is_finite() {
        return still;
    }
    // From 0 to 1 and back in a lap.
    let swing = 1.0 - (laps.rem_euclid(1.0) * 2.0 - 1.0).abs();
    match direction {
        "right" => ((laps, 0.0), 1.0, 1.0),
        "left" => ((-laps, 0.0), 1.0, 1.0),
        "up" => ((0.0, -laps), 1.0, 1.0),
        "down" => ((0.0, laps), 1.0, 1.0),
        "zoom-in" => ((0.0, 0.0), 1.0 + 0.15 * swing, 1.0),
        "zoom-out" => ((0.0, 0.0), 1.15 - 0.15 * swing, 1.0),
        _ => ((0.0, 0.0), 1.0, 1.0 - 0.35 * swing),
    }
}

/// Paint a conic gradient: tiny-skia has none, so each pixel looks its colour up by its angle.
/// shortcut: a hard stop has no soft edge, and strokes and texts take a linear gradient instead.
#[allow(clippy::too_many_arguments)]
fn paint_conic(
    pixmap: &mut Pixmap,
    path: &Path,
    gradient: &Value,
    stops: Vec<GradientStop>,
    (w, h): (f32, f32),
    transform: Transform,
    blend: BlendMode,
    mask: Option<&Mask>,
) -> Option<()> {
    const STEPS: u32 = 4096;
    let ends = (Point::from_xy(0.0, 0.0), Point::from_xy(STEPS as f32, 0.0));
    let shader = LinearGradient::new(ends.0, ends.1, stops, SpreadMode::Pad, Transform::identity())?;
    let mut turn = Pixmap::new(STEPS, 1)?;
    let row = Rect::from_xywh(0.0, 0.0, STEPS as f32, 1.0)?;
    turn.fill_rect(row, &Paint { shader, ..Paint::default() }, Transform::identity(), None);

    let seen = path.bounds().transform(transform)?;
    let left = seen.left().floor().max(0.0);
    let top = seen.top().floor().max(0.0);
    let right = seen.right().ceil().min(pixmap.width() as f32);
    let bottom = seen.bottom().ceil().min(pixmap.height() as f32);
    if right <= left || bottom <= top {
        return None;
    }
    let mut drawn = Pixmap::new((right - left) as u32, (bottom - top) as u32)?;
    let back = transform.invert()?;
    let from = gradient.get("angle").and_then(Value::as_f64).unwrap_or(0.0) as f32 / 360.0;
    let width = drawn.width() as usize;
    for (i, px) in drawn.pixels_mut().iter_mut().enumerate() {
        let mut at = Point::from_xy(left + (i % width) as f32 + 0.5, top + (i / width) as f32 + 0.5);
        back.map_point(&mut at);
        // CSS: from the top, clockwise.
        let part = (at.x - w * 0.5).atan2(h * 0.5 - at.y) / std::f32::consts::TAU;
        let step = ((part - from).rem_euclid(1.0) * STEPS as f32) as usize;
        *px = turn.pixels()[step.min(STEPS as usize - 1)];
    }
    let to_box = back.pre_translate(left, top);
    let paint = Paint {
        shader: Pattern::new(drawn.as_ref(), SpreadMode::Pad, FilterQuality::Nearest, 1.0, to_box),
        blend_mode: blend,
        anti_alias: true,
        ..Paint::default()
    };
    pixmap.fill_path(path, &paint, FillRule::Winding, transform, mask);
    Some(())
}

/// Repeat a drawing of `drawn_side` over `path`, as tiles of `side` from the corner of `at`.
#[allow(clippy::too_many_arguments)]
fn paint_tile(
    pixmap: &mut Pixmap,
    path: &Path,
    svg: String,
    (drawn_side, side): (f32, f32),
    max_pixels: f32,
    at: Transform,
    opacity: f32,
    transform: Transform,
    blend: BlendMode,
    mask: Option<&Mask>,
) {
    // Drawn at the size it is seen, so it is not blurred when it repeats.
    let pixels = (side * transform.sx.hypot(transform.ky)).round().clamp(1.0, max_pixels);
    let k = pixels / drawn_side;
    let Some(tile) = draw(svg, pixels as u32, pixels as u32, Transform::from_scale(k, k)) else { return };
    let k = side / pixels;
    let paint = Paint {
        shader: Pattern::new(
            tile.as_ref().as_ref(),
            SpreadMode::Repeat,
            FilterQuality::Bilinear,
            opacity,
            at.pre_scale(k, k),
        ),
        blend_mode: blend,
        anti_alias: true,
        ..Paint::default()
    };
    pixmap.fill_path(path, &paint, FillRule::Winding, transform, mask);
}

/// Paint a drawn texture: dots, lines, rings or grain (`v2/texture-css.ts` of `@oim-media/core`).
/// The files of the 1.x editor name them in Spanish.
#[allow(clippy::too_many_arguments)]
fn paint_texture(
    pixmap: &mut Pixmap,
    path: &Path,
    texture: &Value,
    colors: &ColorContext,
    (w, h): (f32, f32),
    transform: Transform,
    alpha: f32,
    blend: BlendMode,
    mask: Option<&Mask>,
) -> Option<()> {
    let number = |key: &str| texture.get(key).and_then(Value::as_f64).map(|v| v as f32);
    let ink = texture.get("color").and_then(|c| colors.resolve_str(c)).filter(|c| is_markup_color(c));
    let ink = ink.unwrap_or("#ffffff");
    let size = number("size").filter(|s| *s != 0.0).unwrap_or(20.0).max(2.0);
    let thickness = |usual| number("thickness").unwrap_or(usual).max(0.5);
    let mut tile = |figure: String, side: f32, max_pixels: f32| {
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}">{figure}</svg>"#);
        paint_tile(pixmap, path, svg, (side, side), max_pixels, Transform::identity(), alpha, transform, blend, mask);
        Some(())
    };
    let drawn = crate::color::parse_css_color(ink).unwrap_or(Color::WHITE);
    let mut color = drawn;
    color.set_alpha(drawn.alpha() * alpha);
    let mut clear = drawn;
    clear.set_alpha(0.0);
    let centre = Point::from_xy(w * 0.5, h * 0.5);
    let shaders = match texture.get("type").and_then(Value::as_str)? {
        "dots" | "puntos" => {
            let (middle, r) = (size * 0.5, thickness(2.0));
            return tile(format!(r#"<circle cx="{middle}" cy="{middle}" r="{r}" fill="{ink}"/>"#), size, MAX_TILE);
        }
        "grain" | "grano" => return tile(noise(ink, "0.8", 3), 128.0, crate::texture::MAX_SIDE),
        "rings" | "anillos" => {
            // One unit after the ring it is gone, and the next lap begins.
            let lap = size + 1.0;
            let at = |radius: f32, color| GradientStop::new(radius / lap, color);
            let from = (size - thickness(1.0)).max(0.0);
            let stops = vec![at(0.0, clear), at(from, clear), at(from, color), at(size, color), at(lap, clear)];
            [RadialGradient::new(centre, centre, lap, stops, SpreadMode::Repeat, Transform::identity()), None]
        }
        "lines" | "lineas" => {
            let part = (thickness(1.0) / size).min(1.0);
            let lines = |angle: f32| {
                // The web writes 0 as 180, so that it starts at an edge that is seen.
                let turn = angle.rem_euclid(180.0);
                let (x, y) = if turn == 0.0 { (0.0, 1.0) } else { (turn.to_radians().sin(), -turn.to_radians().cos()) };
                let half = (w * x.abs() + h * y.abs()) * 0.5;
                let from = Point::from_xy(centre.x - x * half, centre.y - y * half);
                let to = Point::from_xy(from.x + x * size, from.y + y * size);
                let stops = [(0.0, color), (part, color), (part, clear), (1.0, clear)];
                let stops = stops.map(|(at, color)| GradientStop::new(at, color)).to_vec();
                LinearGradient::new(from, to, stops, SpreadMode::Repeat, Transform::identity())
            };
            let angle = number("angle").unwrap_or(0.0);
            let crossed = texture.get("crossed").and_then(Value::as_bool) == Some(true);
            [lines(angle), crossed.then(|| lines(angle + 90.0)).flatten()]
        }
        _ => return None,
    };
    for shader in shaders.into_iter().flatten() {
        let paint = Paint { shader, blend_mode: blend, anti_alias: true, ..Paint::default() };
        pixmap.fill_path(path, &paint, FillRule::Winding, transform, mask);
    }
    Some(())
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
    time_ms: Option<f64>,
) {
    let alpha = fill.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32 * opacity;
    let alpha = alpha.clamp(0.0, 1.0);
    match fill.get("kind").and_then(Value::as_str) {
        Some("pattern") => {
            let Some(pat) = fill.get("pattern") else { return };
            let (svg, drawn_side, side) = pattern_svg(pat, colors);
            let ((right, down), zoom, fade) = pattern_at(fill, time_ms);
            // A lap goes one tile of 160 units, also when the drawing spreads over several.
            let step = TILE * pat.get("scale").and_then(Value::as_f64).filter(|s| *s > 0.0).unwrap_or(1.0);
            let gone = |tiles: f64| (tiles * step).rem_euclid(side) as f32;
            let at = Transform::from_translate(gone(right), gone(down)).pre_scale(zoom as f32, zoom as f32);
            let sides = (drawn_side as f32, side as f32);
            paint_tile(pixmap, path, svg, sides, MAX_TILE, at, alpha * fade as f32, transform, blend, mask);
        }
        Some("texture") => {
            let alpha = if fill.get("opacity").is_some() { alpha } else { 0.2 * alpha };
            if let Some(texture) = fill.get("texture") {
                paint_texture(pixmap, path, texture, colors, (w, h), transform, alpha, blend, mask);
            }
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
            if let Some(gradient) = fill.get("gradient")
                && gradient.get("type").and_then(Value::as_str) == Some("conic")
                && let Some(stops) = gradient_stops(gradient, colors, alpha)
            {
                paint_conic(pixmap, path, gradient, stops, (w, h), transform, blend, mask);
            } else if let Some(mut paint) = build_paint(fill, colors, w, h, opacity) {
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

    /// Where a texture on a box of 100 x 80 leaves ink of half alpha or more.
    fn texture(texture: Value) -> Vec<(u32, u32)> {
        let colors = ColorContext::from_document(&Value::Null, None);
        let mut pixmap = Pixmap::new(120, 120).unwrap();
        let path = tiny_skia::PathBuilder::from_rect(Rect::from_xywh(0.0, 0.0, 100.0, 80.0).unwrap());
        let fill = json!({ "kind": "texture", "opacity": 1, "texture": texture });
        paint_fill(&mut pixmap, &path, &fill, &colors, (100.0, 80.0), Transform::identity(), 1.0, BlendMode::SourceOver, None, None);
        let inked = pixmap.pixels().iter().enumerate().filter(|(_, p)| p.alpha() > 127);
        inked.map(|(i, _)| (i as u32 % 120, i as u32 / 120)).collect()
    }

    #[test]
    fn a_texture_of_lines_goes_from_edge_to_edge() {
        // Each tenth row from the top, two units tall.
        let rows = texture(json!({ "type": "lines", "size": 10, "thickness": 2 }));
        let expected: Vec<_> = (0..80).filter(|y| y % 10 < 2).flat_map(|y| (0..100).map(move |x| (x, y))).collect();
        assert_eq!(rows, expected);
        assert_eq!(rows, texture(json!({ "type": "lineas", "size": 10, "thickness": 2, "angle": 180 })));
        // At 90 degrees the first is at the left.
        let columns = texture(json!({ "type": "lines", "size": 10, "thickness": 2, "angle": 90 }));
        assert!(columns.iter().all(|(x, _)| x % 10 < 2) && columns.len() == 20 * 80);
        assert_eq!(columns, texture(json!({ "type": "lines", "size": 10, "thickness": 2, "angle": 270 })));
        let both = texture(json!({ "type": "lines", "size": 10, "thickness": 2, "crossed": true }));
        assert_eq!(both.len(), rows.len() + columns.len() - 16 * 20);
        // At 45 degrees they begin in the corner of the lower left.
        let slanted = texture(json!({ "type": "lines", "size": 10, "thickness": 3, "angle": 45 }));
        assert!(slanted.contains(&(1, 78)) && !slanted.contains(&(5, 74)));
    }

    #[test]
    fn a_texture_of_dots_or_rings_is_placed_as_on_the_web() {
        // Each dot in the middle of its tile.
        let dots = texture(json!({ "type": "puntos", "size": 20, "thickness": 4 }));
        assert!(dots.contains(&(10, 10)) && dots.contains(&(90, 70)) && !dots.contains(&(0, 0)));
        assert!((20 * 48..20 * 54).contains(&dots.len()), "{}", dots.len());
        // The rings, around the middle of the box; a lap is one unit more than the size.
        let rings = texture(json!({ "type": "rings", "size": 20, "thickness": 3 }));
        let right: Vec<_> = rings.iter().filter(|(x, y)| *y == 40 && *x >= 50).map(|(x, _)| x - 50).collect();
        assert_eq!(right, [17, 18, 19, 38, 39, 40]);
        // Without a thickness, dots of radius 2 and rings of 1, each 20 units.
        assert_eq!(texture(json!({ "type": "dots" })), texture(json!({ "type": "dots", "size": 20, "thickness": 2 })));
        assert_eq!(texture(json!({ "type": "anillos" })), texture(json!({ "type": "rings", "size": 20, "thickness": 1 })));
        assert!(!texture(json!({ "type": "grain", "color": "#ffffff" })).is_empty());
        assert!(texture(json!({ "type": "waves" })).is_empty());
    }

    #[test]
    fn a_grain_seen_very_large_is_not_worked_out_at_that_size() {
        let colors = ColorContext::from_document(&Value::Null, None);
        let mut pixmap = Pixmap::new(8, 8).unwrap();
        let path = tiny_skia::PathBuilder::from_rect(Rect::from_xywh(0.0, 0.0, 8.0, 8.0).unwrap());
        // A colour of its own, to find its drawing among the kept ones.
        let fill = json!({ "kind": "texture", "opacity": 1, "texture": { "type": "grain", "color": "#a1b2c3" } });
        paint_fill(&mut pixmap, &path, &fill, &colors, (8.0, 8.0), Transform::from_scale(100.0, 100.0), 1.0, BlendMode::SourceOver, None, None);
        let kept = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
        let sides: Vec<_> = kept.iter().filter(|((svg, ..), _)| svg.contains("#a1b2c3")).map(|((_, w, h, _), _)| (*w, *h)).collect();
        assert_eq!(sides, [(512, 512)]);
    }

    #[test]
    fn a_texture_has_its_colour_and_its_usual_opacity() {
        let colors = ColorContext::from_document(&Value::Null, None);
        let path = tiny_skia::PathBuilder::from_rect(Rect::from_xywh(0.0, 0.0, 20.0, 20.0).unwrap());
        for kind in ["lines", "dots"] {
            let first = |fill: Value| {
                let mut pixmap = Pixmap::new(20, 20).unwrap();
                paint_fill(&mut pixmap, &path, &fill, &colors, (20.0, 20.0), Transform::identity(), 1.0, BlendMode::SourceOver, None, None);
                let p = pixmap.pixels().iter().max_by_key(|p| p.alpha()).copied().unwrap();
                (p.red(), p.green(), p.alpha())
            };
            let texture = json!({ "type": kind, "size": 20, "thickness": 5, "color": "#ff0000" });
            assert_eq!(first(json!({ "kind": "texture", "texture": texture })), (51, 0, 51));
            assert_eq!(first(json!({ "kind": "texture", "opacity": 0.6, "texture": texture })), (153, 0, 153));
            let unsafe_ink = json!({ "type": kind, "thickness": 5, "color": "\"/><rect/>" });
            assert_eq!(first(json!({ "kind": "texture", "opacity": 1, "texture": unsafe_ink })), (255, 255, 255));
        }
    }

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
        painted_at(fills, document, None, [(80, 80), (240, 80), (5, 5)])
    }

    fn painted_at<const N: usize>(
        fills: Value,
        document: &Value,
        time: Option<f64>,
        places: [(u32, u32); N],
    ) -> Vec<(u8, u8, u8)> {
        let colors = ColorContext::from_document(document, None);
        let mut pixmap = Pixmap::new(320, 320).unwrap();
        let rect = tiny_skia::Rect::from_xywh(0.0, 0.0, 320.0, 320.0).unwrap();
        let path = tiny_skia::PathBuilder::from_rect(rect);
        let none = Transform::identity();
        for fill in painting_order(fills.as_array().unwrap(), None) {
            let blend = BlendMode::SourceOver;
            paint_fill(&mut pixmap, &path, fill, &colors, (320.0, 320.0), none, 1.0, blend, None, time);
        }
        places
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

    /// A white dot of 40 units in the middle of a black tile, which moves.
    fn moving(direction: &str, scale: f64) -> Value {
        json!([{ "kind": "pattern", "pattern": {
            "scale": scale, "motion": { "direction": direction, "period": 4 },
            "tile": { "viewBox": [0, 0, 160, 160], "paths": [
                { "d": "M0 0H160V160H0Z", "fill": "#000000" }, { "d": "M60 60H100V100H60Z", "fill": "#ffffff" },
            ] },
        } }])
    }

    #[test]
    fn a_moving_pattern_goes_one_tile_a_lap_and_rests_without_a_time() {
        let level = |fills: &Value, time, at| painted_at(fills.clone(), &Value::Null, time, [at])[0].0;
        let dot_at = |fills: &Value, time, at| level(fills, time, at) > 250;
        // A quarter of a lap: 40 units from the centre of a tile, 80.
        for (direction, at) in [("right", (120, 80)), ("left", (40, 80)), ("up", (80, 40)), ("down", (80, 120))] {
            let fills = moving(direction, 1.0);
            assert!(moves(fills.as_array().unwrap(), None));
            assert!(dot_at(&fills, None, (80, 80)) && !dot_at(&fills, None, at), "{direction}");
            assert!(dot_at(&fills, Some(1000.0), at), "{direction}");
            assert!(!dot_at(&fills, Some(1000.0), (80, 80)), "{direction}");
            assert!(dot_at(&fills, Some(400_004_000.0), (80, 80)), "{direction}");
        }
        // Twice the scale, twice the way.
        assert!(dot_at(&moving("right", 2.0), Some(1000.0), (240, 160)));

        // The dot of the second tile, centred at 240, goes out to 276 and back.
        let zoom = |direction, time| dot_at(&moving(direction, 1.0), Some(time), (285, 285));
        assert!(!zoom("zoom-in", 0.0) && zoom("zoom-in", 2000.0) && !zoom("zoom-in", 4000.0));
        assert!(zoom("zoom-out", 0.0) && !zoom("zoom-out", 2000.0));
        let pulse = |time| level(&moving("pulse", 1.0), Some(time), (80, 80));
        assert!(pulse(0.0) == 255 && pulse(2000.0).abs_diff(166) < 2, "{}", pulse(2000.0));

        for odd in [json!({ "period": 0 }), json!({ "period": 4, "direction": "sideways" }), json!({})] {
            let mut fills = moving("right", 1.0);
            fills[0]["pattern"]["motion"] = odd;
            assert!(!moves(fills.as_array().unwrap(), None));
            assert!(dot_at(&fills, Some(1000.0), (80, 80)));
        }
        for direction in ["right", "zoom-in", "pulse"] {
            let mut fast = moving(direction, 1.0);
            fast[0]["pattern"]["motion"]["period"] = json!(1e-320);
            assert!(dot_at(&fast, Some(1000.0), (80, 80)), "{direction}");
        }
    }

    #[test]
    fn a_pattern_that_spreads_keeps_the_speed_of_one_tile() {
        let fills = |spread| {
            json!([{ "kind": "pattern", "pattern": {
                "preset": "clouds", "colors": ["#ffffff"], "bg": "#000000", "spread": spread,
                "motion": { "period": 2 },
            } }])
        };
        let places: [(u32, u32); 600] = std::array::from_fn(|i| (i as u32 % 30 * 5, i as u32 / 30 * 16));
        let later = places.map(|(x, y)| (x + 80, y));
        for spread in [1, 2] {
            let still = painted_at(fills(spread), &Value::Null, None, places);
            assert!(painted_at(fills(spread), &Value::Null, Some(1000.0), later) == still, "{spread}");
            assert!(painted_at(fills(spread), &Value::Null, Some(1000.0), places) != still, "{spread}");
        }
    }

    #[test]
    fn a_conic_gradient_turns_clockwise_from_the_top() {
        let quarters = |angle: Option<f64>| {
            let stop = |at: f64, color: &str| json!({ "at": at, "color": color });
            let mut gradient = json!({ "type": "conic", "stops": [
                stop(0.0, "#ff0000"), stop(0.25, "#ff0000"), stop(0.25, "#00ff00"), stop(0.5, "#00ff00"),
                stop(0.5, "#0000ff"), stop(0.75, "#0000ff"), stop(0.75, "#ffffff"), stop(1.0, "#ffffff"),
            ] });
            if let Some(angle) = angle {
                gradient["angle"] = json!(angle);
            }
            let corners = [(300, 20), (300, 300), (20, 300), (20, 20)];
            painted_at(json!([{ "kind": "gradient", "gradient": gradient }]), &Value::Null, None, corners)
        };
        let (red, green, blue, white) = ((255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 255));
        assert_eq!(quarters(None), [red, green, blue, white]);
        assert_eq!(quarters(Some(90.0)), [white, red, green, blue]);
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
