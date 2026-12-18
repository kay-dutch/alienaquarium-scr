//! Where the cohorts of a grid-start preset begin: upstream's grid of
//! cells, or our honeycomb.
//!
//! The honeycomb tiles the whole world (a screen is not square) with
//! hexagonal cells, one cohort in each: a triangular lattice of homes,
//! alternate rows offset by half a cell, centred and symmetric about the
//! middle, its spacing the largest that holds every cohort. Fenced presets
//! then grow in hexagonal dishes that just touch.
//!
//! Computed here once per preset and handed to the shader as a table of
//! homes (`entityUpdate.wgsl` reads it; marked `fluoddity-scr:` there), so
//! the layout has one implementation.

/// How the cohorts of a grid-start preset are placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    /// Upstream's grid: one roughly square cell per cohort, in rows.
    Grid,
    /// Our honeycomb over the whole world.
    #[default]
    Hex,
}

/// A honeycomb for some cohorts.
#[derive(Debug, Clone, PartialEq)]
pub struct Honeycomb {
    /// Each cohort's home, in world units, in reading order (top row
    /// first, left to right).
    pub homes: Vec<[f32; 2]>,
    /// Distance between neighbouring homes.
    pub spacing: f32,
}

/// The lattice points of a honeycomb of `spacing` whose cells fit inside
/// the world of half size `extent`, centred on the origin.
fn lattice(spacing: f32, extent: [f32; 2]) -> Vec<[f32; 2]> {
    let row = spacing * 3f32.sqrt() / 2.0;
    let mut points = Vec::new();
    // A cell reaches half a spacing across and half a row height down.
    let (max_x, max_y) = (extent[0] - spacing / 2.0, extent[1] - row / 2.0);
    let rows = (max_y / row).floor() as i32;
    for k in -rows..=rows {
        let y = k as f32 * row;
        let offset = if k.rem_euclid(2) == 1 { 0.5 } else { 0.0 };
        let cols = ((max_x / spacing) - offset).floor() as i32;
        for j in -cols - 1..=cols {
            let x = (j as f32 + offset) * spacing;
            if x.abs() <= max_x + 1e-6 {
                points.push([x, y]);
            }
        }
    }
    points
}

/// The honeycomb for `cohorts` cohorts in a world of half size `extent`:
/// the largest spacing whose lattice holds them all. When it holds more,
/// the cohorts take the homes nearest the centre (so the empty cells are
/// at the edges, symmetrically as far as ties allow).
pub fn honeycomb(cohorts: usize, extent: [f32; 2]) -> Honeycomb {
    let n = cohorts.max(1);
    if n == 1 {
        return Honeycomb {
            homes: vec![[0.0, 0.0]],
            spacing: 2.0 * extent[0].min(extent[1]),
        };
    }
    // A hexagonal cell of spacing s has area s²·√3/2: start where n cells
    // would exactly cover the world, and shrink until they fit.
    let area = 4.0 * extent[0] * extent[1];
    let mut spacing = (area / (n as f32 * 3f32.sqrt() / 2.0)).sqrt();
    let mut points = lattice(spacing, extent);
    while points.len() < n {
        spacing *= 0.99;
        points = lattice(spacing, extent);
    }
    // Nearest the centre first; ties by angle, for a stable choice.
    points.sort_by(|a, b| {
        let (da, db) = (a[0].hypot(a[1]), b[0].hypot(b[1]));
        da.total_cmp(&db)
            .then(a[1].atan2(a[0]).total_cmp(&b[1].atan2(b[0])))
    });
    points.truncate(n);
    // Reading order: top row first (world y up), then left to right.
    points.sort_by(|a, b| b[1].total_cmp(&a[1]).then(a[0].total_cmp(&b[0])));
    Honeycomb {
        homes: points,
        spacing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16:9 world, as a 1920×1080 screen gives.
    const WIDE: [f32; 2] = [4.0 / 3.0, 3.0 / 4.0];

    #[test]
    fn every_cohort_gets_a_home_inside_the_world() {
        for n in [1, 4, 9, 16, 25, 36, 64] {
            let h = honeycomb(n, WIDE);
            assert_eq!(h.homes.len(), n);
            for p in &h.homes {
                assert!(p[0].abs() <= WIDE[0] && p[1].abs() <= WIDE[1], "{n}: {p:?}");
            }
        }
    }

    #[test]
    fn neighbours_are_a_spacing_apart() {
        for n in [4, 16, 25, 36, 64] {
            let h = honeycomb(n, WIDE);
            let mut nearest = f32::MAX;
            for (i, a) in h.homes.iter().enumerate() {
                for b in &h.homes[i + 1..] {
                    nearest = nearest.min((a[0] - b[0]).hypot(a[1] - b[1]));
                }
            }
            assert!(
                (nearest - h.spacing).abs() < 1e-4,
                "{n}: {nearest} vs {}",
                h.spacing
            );
        }
    }

    /// The point of the honeycomb: it covers the screen as the grid does,
    /// not a blob in the middle.
    #[test]
    fn it_covers_the_wide_world() {
        for n in [9, 16, 25, 36, 64] {
            let h = honeycomb(n, WIDE);
            let width = h.homes.iter().map(|p| p[0]).fold(f32::MIN, f32::max)
                - h.homes.iter().map(|p| p[0]).fold(f32::MAX, f32::min);
            let height = h.homes.iter().map(|p| p[1]).fold(f32::MIN, f32::max)
                - h.homes.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
            // Homes span most of the world: centre to centre, a cell less
            // than the full size at most.
            assert!(
                width + 2.0 * h.spacing >= 2.0 * WIDE[0] * 0.9,
                "{n}: width {width}"
            );
            assert!(
                height + 2.0 * h.spacing >= 2.0 * WIDE[1] * 0.9,
                "{n}: height {height}"
            );
            // And the cells are about as large as the grid's would be.
            let grid_cell = (4.0 * WIDE[0] * WIDE[1] / n as f32).sqrt();
            assert!(
                h.spacing > 0.75 * grid_cell,
                "{n}: {} vs {grid_cell}",
                h.spacing
            );
        }
    }

    #[test]
    fn rows_alternate_offset_and_read_top_down() {
        let h = honeycomb(25, WIDE);
        let row = h.spacing * 3f32.sqrt() / 2.0;
        // Every home sits on a row k·row, offset by half a spacing on odd rows.
        for p in &h.homes {
            let k = (p[1] / row).round();
            assert!((p[1] - k * row).abs() < 1e-4);
            let offset = if (k as i32).rem_euclid(2) == 1 {
                0.5
            } else {
                0.0
            };
            let j = p[0] / h.spacing - offset;
            assert!((j - j.round()).abs() < 1e-3, "{p:?}");
        }
        assert!(h.homes.windows(2).all(|w| w[0][1] >= w[1][1] - 1e-6));
    }
}
