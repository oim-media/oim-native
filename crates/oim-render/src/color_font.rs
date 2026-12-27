// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! The glyphs a font paints with colours and gradients (`COLR` version 1). The text engine only
//! knows the flat ones (version 0), so these are drawn by `usvg`.

use std::collections::HashMap;

/// The steps a glyph may take to paint, counting each time a shared part is used. The richest
/// fonts take a few hundred; a font can point to its own parts so that they multiply without end.
const MAX_STEPS: u64 = 5_000;
const REFUSED: u64 = MAX_STEPS + 1;
const MAX_DEPTH: usize = 64;

/// The version 1 part of a `COLR` table.
pub struct ColorGlyphs<'a> {
    table: &'a [u8],
    glyphs: usize,
    count: usize,
    layers: usize,
}

fn number(data: &[u8], at: usize, bytes: usize) -> Option<usize> {
    let part = data.get(at..at.checked_add(bytes)?)?;
    Some(part.iter().fold(0, |n, b| n << 8 | usize::from(*b)))
}

impl<'a> ColorGlyphs<'a> {
    pub fn new(table: &'a [u8]) -> Option<Self> {
        if number(table, 0, 2)? != 1 {
            return None;
        }
        let glyphs = number(table, 14, 4).filter(|at| *at > 0)?;
        Some(Self { table, glyphs, count: number(table, glyphs, 4)?, layers: number(table, 18, 4)? })
    }

    /// Where the paint of the n-th glyph starts, and which glyph it is.
    fn record(&self, n: usize) -> Option<(usize, usize)> {
        let at = self.glyphs + 4 + n * 6;
        Some((number(self.table, at, 2)?, self.glyphs + number(self.table, at + 2, 4)?))
    }

    fn paint_of(&self, glyph: usize) -> Option<usize> {
        // They are written in order.
        let (mut low, mut high) = (0, self.count);
        while low < high {
            let mid = (low + high) / 2;
            let (id, paint) = self.record(mid)?;
            match id.cmp(&glyph) {
                std::cmp::Ordering::Equal => return Some(paint),
                std::cmp::Ordering::Less => low = mid + 1,
                std::cmp::Ordering::Greater => high = mid,
            }
        }
        None
    }

    pub fn contains(&self, glyph: u16) -> bool {
        self.paint_of(usize::from(glyph)).is_some()
    }

    /// Whether every glyph paints in a bounded number of steps. The glyphs have to be in order:
    /// if not, the painter could find another paint than the one counted here.
    fn is_bounded(&self) -> bool {
        let mut known = HashMap::new();
        let mut last = None;
        (0..self.count).all(|n| {
            self.record(n).is_some_and(|(glyph, paint)| {
                let ordered = last.replace(glyph).is_none_or(|before| before < glyph);
                ordered && self.steps(paint, 0, &mut known) <= MAX_STEPS
            })
        })
    }

    fn steps(&self, at: usize, depth: usize, known: &mut HashMap<usize, u64>) -> u64 {
        if depth > MAX_DEPTH {
            return REFUSED;
        }
        if let Some(steps) = known.get(&at) {
            return *steps;
        }
        // Meanwhile: a paint that comes back to itself is refused.
        known.insert(at, REFUSED);
        let mut own = 1;
        let next = |offset: usize| number(self.table, at + offset, 3).map(|n| at + n);
        let parts: Vec<Option<usize>> = match number(self.table, at, 1) {
            Some(1) => {
                let count = number(self.table, at + 1, 1).unwrap_or(0);
                let first = number(self.table, at + 2, 4).unwrap_or(0);
                let layer = |n: usize| {
                    Some(self.layers + number(self.table, self.layers + 4 + (first + n) * 4, 4)?)
                };
                (0..count).map(layer).collect()
            }
            // Each colour of a gradient.
            Some(4..=9) => {
                own += next(1).and_then(|line| number(self.table, line + 1, 2)).unwrap_or(0) as u64;
                Vec::new()
            }
            Some(10 | 12..=31) => vec![next(1)],
            Some(11) => match number(self.table, at + 1, 2).and_then(|glyph| self.paint_of(glyph)) {
                Some(paint) => vec![Some(paint)],
                None => return REFUSED,
            },
            Some(32) => vec![next(1), next(5)],
            _ => Vec::new(),
        };
        let parts = parts.into_iter().flatten();
        let steps = parts.fold(own, |n: u64, part| n.saturating_add(self.steps(part, depth + 1, known)));
        known.insert(at, steps);
        steps
    }
}

/// Whether the colour glyphs of a font can be painted in a bounded time. One without them can.
pub fn has_bounded_colors(sfnt: &[u8]) -> bool {
    let tables = number(sfnt, 4, 2).unwrap_or(0);
    let colors = (0..tables).map(|n| 12 + n * 16).filter(|at| sfnt.get(*at..at + 4) == Some(b"COLR"));
    colors
        .filter_map(|at| sfnt.get(number(sfnt, at + 8, 4)?..))
        .all(|table| {
            // A table of version 1 that is not understood here could still be painted.
            let flat = number(table, 0, 2) == Some(0);
            has_bounded_layers(table) && (flat || ColorGlyphs::new(table).is_some_and(|g| g.is_bounded()))
        })
}

/// The same for the flat glyphs of version 0, that any version may bring: a list of layers each.
fn has_bounded_layers(table: &[u8]) -> bool {
    let (count, first) = (number(table, 2, 2).unwrap_or(0), number(table, 4, 4).unwrap_or(0));
    let mut layers = (0..count).filter_map(|n| number(table, first + n * 6 + 4, 2));
    layers.all(|layers| layers as u64 <= MAX_STEPS)
}

/// Hide the glyphs drawn with SVG: `usvg` would load from the disk the pictures they name. The new
/// name keeps the tables in order.
pub fn hide_svg_glyphs(sfnt: &mut [u8]) {
    let tables = number(sfnt, 4, 2).unwrap_or(0);
    for at in (0..tables).map(|n| 12 + n * 16) {
        if let Some(tag) = sfnt.get_mut(at..at + 4).filter(|tag| **tag == *b"SVG ") {
            tag.copy_from_slice(b"SVG!");
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A font with three colour glyphs (7, 9 and 12) that share a paint: that part, so many times.
    fn font(part: &[u8], times: usize) -> Vec<u8> {
        let mut colr = vec![0u8; 34];
        colr[1] = 1;
        colr[17] = 34;
        colr.extend([0, 0, 0, 3, 0, 7, 0, 0, 0, 22, 0, 9, 0, 0, 0, 22, 0, 12, 0, 0, 0, 22]);
        (0..times).for_each(|_| colr.extend(part));
        colr.extend([2, 0, 0, 0x40, 0]);
        let mut font = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        font.extend(*b"COLR");
        font.extend([0, 0, 0, 0, 0, 0, 0, 28]);
        font.extend((colr.len() as u32).to_be_bytes());
        font.extend(colr);
        font
    }

    /// Both sides of each composite are the paint right after it, 8 bytes away.
    fn doubling(levels: usize) -> Vec<u8> {
        font(&[32, 0, 0, 8, 3, 0, 0, 8], levels)
    }

    #[test]
    fn it_knows_which_glyphs_have_colours() {
        let font = doubling(1);
        let glyphs = ColorGlyphs::new(&font[28..]).unwrap();
        let with: Vec<u16> = (0..20).filter(|glyph| glyphs.contains(*glyph)).collect();
        assert_eq!(with, [7, 9, 12]);
    }

    #[test]
    fn a_font_whose_parts_multiply_is_refused() {
        assert!(has_bounded_colors(&doubling(10)));
        assert!(!has_bounded_colors(&doubling(20)));
        assert!(!has_bounded_colors(&doubling(60)));
        assert!(!has_bounded_colors(&doubling(5000)));
        // So is one that never stops going deeper: here, a move inside a move.
        assert!(has_bounded_colors(&font(&[14, 0, 0, 8, 0, 0, 0, 0], 20)));
        assert!(!has_bounded_colors(&font(&[14, 0, 0, 8, 0, 0, 0, 0], 100)));
        // Or that comes back to itself: a composite with its own glyph inside.
        assert!(!has_bounded_colors(&font(&[32, 0, 0, 8, 3, 0, 0, 8, 11, 0, 7, 0, 0, 0, 0, 0], 1)));
        // Or that names a glyph without a paint of its own.
        assert!(!has_bounded_colors(&font(&[11, 0, 8], 1)));
        // Or with the glyphs out of order.
        let mut unordered = doubling(1);
        assert!(has_bounded_colors(&unordered));
        unordered[28 + 39] = 10;
        assert!(!has_bounded_colors(&unordered));
        // Or that does not say where its glyphs are.
        let mut lost = doubling(1);
        lost[28 + 17] = 0;
        assert!(!has_bounded_colors(&lost));
        // One that only has letters is fine.
        assert!(has_bounded_colors(include_bytes!("../tests/data/fraunces.ttf")));
    }

    #[test]
    fn the_colours_of_a_gradient_and_the_flat_layers_count() {
        let gradient = |colors: u16| {
            let [a, b] = colors.to_be_bytes();
            has_bounded_colors(&font(&[4, 0, 0, 4, 0, a, b], 1))
        };
        assert!(gradient(4000) && !gradient(6000));
        let flat = |layers: u16| {
            // One record of version 0, 200 bytes into the table.
            let mut font = doubling(1);
            font[28 + 3] = 1;
            font[28 + 7] = 200;
            font.resize(28 + 204, 0);
            font.extend(layers.to_be_bytes());
            has_bounded_colors(&font)
        };
        assert!(flat(4000) && !flat(6000));
    }
}
