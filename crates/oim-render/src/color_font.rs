// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! The glyphs a font paints with colours and gradients (`COLR` version 1). The text engine only
//! knows the flat ones (version 0), so these are drawn by `usvg`.

use std::collections::HashMap;

/// The steps a glyph may take to paint, counting each time a shared part is used. The richest
/// fonts take a few hundred; a font can point to its own parts so that they multiply without end.
const MAX_STEPS: u64 = 20_000;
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

    /// Whether every glyph paints in a bounded number of steps.
    fn is_bounded(&self) -> bool {
        let mut known = HashMap::new();
        (0..self.count)
            .map_while(|n| self.record(n))
            .all(|(_, paint)| self.steps(paint, 0, &mut known) <= MAX_STEPS)
    }

    fn steps(&self, at: usize, depth: usize, known: &mut HashMap<usize, u64>) -> u64 {
        if depth > MAX_DEPTH {
            return MAX_STEPS + 1;
        }
        if let Some(steps) = known.get(&at) {
            return *steps;
        }
        // Meanwhile, one that comes back to itself ends there, as the painter does.
        known.insert(at, 0);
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
            Some(10 | 12..=31) => vec![next(1)],
            Some(11) => vec![number(self.table, at + 1, 2).and_then(|glyph| self.paint_of(glyph))],
            Some(32) => vec![next(1), next(5)],
            _ => Vec::new(),
        };
        let parts = parts.into_iter().flatten();
        let steps = parts.fold(1, |n: u64, part| n.saturating_add(self.steps(part, depth + 1, known)));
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
        .filter_map(ColorGlyphs::new)
        .all(|glyphs| glyphs.is_bounded())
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
        // One that only has letters is fine.
        assert!(has_bounded_colors(include_bytes!("../tests/data/fraunces.ttf")));
    }
}
