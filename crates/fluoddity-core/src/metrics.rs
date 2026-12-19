//! How alive a run looks, measured: the instruments for finding creatures
//! and for ranking presets.
//!
//! Two kinds, both cheap and headless:
//!
//! - **Frame verdicts** on a small luminance probe of a rendered frame:
//!   fill, blowout, motion, spatial structure, a verdict (dead, blown out,
//!   frozen, sparse, boiling, alive) and a score. The formulas and
//!   thresholds are those of mino.mobi's Fluoddity breeder (as described
//!   in its `descriptors.js`; reimplemented, not copied), a tested gate for
//!   this very simulation, to retune on our presets.
//! - **Bodies** in the particle positions: a density grid, connected
//!   regions of high density (wrapping on a torus world), each region's
//!   mass, compactness and size, and between two samples its speed and its
//!   **membership persistence** J, the share of its particles that are
//!   still in it. J near 1 is an organism (the same particles travel
//!   together); J near 0 with a lasting region is a pattern particles flow
//!   through, like a flame.

/// A luminance image, values 0..1, row-major.
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// Luminance per pixel.
    pub luma: Vec<f32>,
}

impl Probe {
    /// The luminance of an RGBA8 image of `width`×`height`, box-averaged
    /// down by `factor` in each direction (Rec. 709 weights on the stored
    /// values: the frame is display-referred already).
    ///
    /// # Panics
    /// If `rgba` is not `width·height·4` bytes or `factor` is 0.
    pub fn from_rgba(rgba: &[u8], width: usize, height: usize, factor: usize) -> Probe {
        assert_eq!(rgba.len(), width * height * 4, "rgba size");
        assert!(factor > 0);
        let (w, h) = (width / factor, height / factor);
        let mut luma = vec![0.0; w * h];
        for (y, row) in luma.chunks_exact_mut(w.max(1)).enumerate().take(h) {
            for (x, l) in row.iter_mut().enumerate() {
                let mut sum = 0.0;
                for dy in 0..factor {
                    let at = ((y * factor + dy) * width + x * factor) * 4;
                    for p in rgba[at..at + factor * 4].as_chunks::<4>().0 {
                        sum += 0.2126 * f32::from(p[0])
                            + 0.7152 * f32::from(p[1])
                            + 0.0722 * f32::from(p[2]);
                    }
                }
                *l = sum / (255.0 * (factor * factor) as f32);
            }
        }
        Probe {
            width: w,
            height: h,
            luma,
        }
    }
}

/// Luminance above which a pixel counts as lit.
pub const LIT: f32 = 0.08;
/// Luminance above which a pixel counts as saturated.
pub const SATURATED: f32 = 0.95;

/// What a frame looks like, in a word (mino.mobi's verdicts, checked in
/// this order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Almost nothing lit (fill < 0.012).
    Dead,
    /// Too much saturated (blowout > 0.4).
    BlownOut,
    /// Lit but not moving (motion < 0.0015, fill > 0.03).
    Frozen,
    /// Very little lit (fill < 0.05).
    Sparse,
    /// No spatial structure: noise (struct < 0.5).
    Boiling,
    /// None of the above.
    Alive,
}

/// The frame measures (§7.1 of the prior-art report).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameStats {
    /// Share of lit pixels.
    pub fill: f32,
    /// Share of saturated pixels.
    pub blowout: f32,
    /// Mean absolute luminance change from the previous probe (0 without
    /// one).
    pub motion: f32,
    /// Lag-1 spatial correlation of luminance (right and down neighbours).
    pub structure: f32,
    /// Mean absolute luminance change from a probe some seconds earlier,
    /// on 4×4 blocks (shimmer averages out), over the lit share (0 without
    /// one): slow change of shape that `motion` misses.
    pub drift: f32,
    /// The verdict.
    pub verdict: Verdict,
    /// mino.mobi's score: 0 to 1.
    pub score: f32,
}

/// Pearson correlation of the pairs.
fn pearson(pairs: impl Iterator<Item = (f32, f32)>) -> f32 {
    let (mut n, mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0f64, 0f64, 0f64, 0f64, 0f64, 0f64);
    for (x, y) in pairs {
        let (x, y) = (f64::from(x), f64::from(y));
        n += 1.0;
        sx += x;
        sy += y;
        sxx += x * x;
        syy += y * y;
        sxy += x * y;
    }
    if n < 2.0 {
        return 0.0;
    }
    let cov = sxy - sx * sy / n;
    let vx = sxx - sx * sx / n;
    let vy = syy - sy * sy / n;
    if vx <= 0.0 || vy <= 0.0 {
        return 0.0;
    }
    (cov / (vx * vy).sqrt()) as f32
}

/// A smooth bump: 0 outside `[lo, hi]`, 1 at the middle.
fn bump(x: f32, lo: f32, hi: f32) -> f32 {
    if x <= lo || x >= hi {
        return 0.0;
    }
    let t = (x - lo) / (hi - lo);
    4.0 * t * (1.0 - t)
}

/// Drift (over about 5 seconds) up to which a frame that barely moves
/// frame to frame counts as frozen. Measured on the shipped presets: the
/// static grids drift 0.014-0.023 (TheWeave, Q-tips), slow organisms 0.034
/// and up (Glyphy, NegativeSpace 0.044, Chainlink, Starcrossed 0.2).
pub const FROZEN_DRIFT: f32 = 0.03;

/// The frame measures of `probe`, with `previous` (same size, the frame
/// before) for motion and `earlier` (seconds before) for drift.
pub fn frame_stats(probe: &Probe, previous: Option<&Probe>, earlier: Option<&Probe>) -> FrameStats {
    let n = probe.luma.len().max(1) as f32;
    let fill = probe.luma.iter().filter(|&&l| l > LIT).count() as f32 / n;
    let blowout = probe.luma.iter().filter(|&&l| l > SATURATED).count() as f32 / n;
    let motion = previous
        .filter(|p| p.luma.len() == probe.luma.len())
        .map_or(0.0, |p| {
            p.luma
                .iter()
                .zip(&probe.luma)
                .map(|(a, b)| (a - b).abs())
                .sum::<f32>()
                / n
        });
    // On 4×4 blocks of the probe: particles shimmering inside a shape that
    // stays put average out; a shape that changes does not.
    let coarse = |p: &Probe| {
        let (cw, ch) = (p.width / 4, p.height / 4);
        let mut out = vec![0f32; cw * ch];
        for (i, o) in out.iter_mut().enumerate() {
            let (cx, cy) = (i % cw, i / cw);
            for dy in 0..4 {
                for dx in 0..4 {
                    *o += p.luma[(cy * 4 + dy) * p.width + cx * 4 + dx] / 16.0;
                }
            }
        }
        out
    };
    let drift = earlier
        .filter(|p| p.luma.len() == probe.luma.len())
        .map_or(0.0, |p| {
            let (a, b) = (coarse(p), coarse(probe));
            a.iter().zip(&b).map(|(x, y)| (x - y).abs()).sum::<f32>()
                / a.len().max(1) as f32
                / fill.max(0.02)
        });
    let (w, h) = (probe.width, probe.height);
    let at = |x: usize, y: usize| probe.luma[y * w + x];
    let right = (0..h).flat_map(|y| (0..w.saturating_sub(1)).map(move |x| (x, y)));
    let down = (0..h.saturating_sub(1)).flat_map(|y| (0..w).map(move |x| (x, y)));
    let structure = pearson(
        right
            .map(|(x, y)| (at(x, y), at(x + 1, y)))
            .chain(down.map(|(x, y)| (at(x, y), at(x, y + 1)))),
    );
    let verdict = if fill < 0.012 {
        Verdict::Dead
    } else if blowout > 0.4 {
        Verdict::BlownOut
    } else if motion < 0.0015 && fill > 0.03 && previous.is_some() && drift <= FROZEN_DRIFT {
        Verdict::Frozen
    } else if fill < 0.05 {
        Verdict::Sparse
    } else if structure < 0.5 {
        Verdict::Boiling
    } else {
        Verdict::Alive
    };
    let score = bump(fill, 0.04, 0.55)
        * (0.35 + 0.65 * (motion / 0.003).min(1.0))
        * (0.2 + 0.8 * structure.max(0.0).powi(2))
        * (1.0 - blowout / 0.4).max(0.0);
    FrameStats {
        fill,
        blowout,
        motion,
        structure,
        drift,
        verdict,
        score,
    }
}

/// Particle counts on a grid over the world.
#[derive(Debug, Clone, PartialEq)]
pub struct Density {
    /// Cells across.
    pub width: usize,
    /// Cells down.
    pub height: usize,
    /// Particles per cell, row-major.
    pub count: Vec<u32>,
    /// The cell of each particle (index into `count`).
    pub cell_of: Vec<u32>,
}

/// Bin `positions` (world units, the world spanning ±`half_extent`) on a
/// `width`×`height` grid. Positions outside the world are clamped in.
pub fn density(
    positions: &[[f32; 2]],
    half_extent: [f32; 2],
    width: usize,
    height: usize,
) -> Density {
    let mut count = vec![0u32; width * height];
    let cell_of = positions
        .iter()
        .map(|p| {
            let u = ((p[0] / half_extent[0]) * 0.5 + 0.5).clamp(0.0, 0.999_999);
            let v = ((p[1] / half_extent[1]) * 0.5 + 0.5).clamp(0.0, 0.999_999);
            let cell = (v * height as f32) as usize * width + (u * width as f32) as usize;
            count[cell] += 1;
            cell as u32
        })
        .collect();
    Density {
        width,
        height,
        count,
        cell_of,
    }
}

/// A region of high density.
#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    /// Particles in it.
    pub mass: u32,
    /// Cells in it.
    pub area: u32,
    /// Cell edges on its boundary.
    pub perimeter: u32,
    /// 4πA/P², 1 for a disk (on a grid, a square of cells gives π/4).
    pub compactness: f32,
    /// Mass-weighted centre, in cells (unwrapped near the seam).
    pub centroid: [f32; 2],
    /// Radius of gyration, in cells.
    pub radius: f32,
    /// Dense knots inside it: connected regions where its 3×3-smoothed
    /// density reaches 1.5 times its smoothed mean (nuclei, organelles).
    pub nuclei: u32,
    /// Spread of density inside it: standard deviation over mean (0 for a
    /// uniform blob).
    pub variation: f32,
    /// Its area over its convex hull's (cells unwrapped round the seed): 1
    /// for a disc or a square, low for limbs, tentacles and branches.
    /// Structure as the eye sees it; compactness rewards plain discs.
    pub solidity: f32,
}

/// The regions of `d` and the region of each cell (`u32::MAX` for none).
#[derive(Debug, Clone, PartialEq)]
pub struct Segmentation {
    /// The bodies, by label.
    pub bodies: Vec<Body>,
    /// The label of each cell.
    pub label: Vec<u32>,
}

/// Connected regions (4-neighbours; across the edges when `wrap`) of cells
/// at or above `enter` particles, grown through cells at or above `stay`
/// (hysteresis), keeping those of at least `min_mass` particles.
pub fn segment(d: &Density, enter: u32, stay: u32, min_mass: u32, wrap: bool) -> Segmentation {
    let (w, h) = (d.width, d.height);
    let mut label = vec![u32::MAX; w * h];
    let mut bodies = Vec::new();
    let mut stack = Vec::new();
    let mut members = Vec::new();
    // Density summed over each cell's 3×3 neighbourhood: peaks of this are
    // knots of particles, not the noise of single cells.
    let smooth: Vec<u32> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            let mut sum = 0;
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    let (nx, ny) = (x + dx, y + dy);
                    let (nx, ny) = if wrap {
                        (nx.rem_euclid(w as isize), ny.rem_euclid(h as isize))
                    } else if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                        continue;
                    } else {
                        (nx, ny)
                    };
                    sum += d.count[ny as usize * w + nx as usize];
                }
            }
            sum
        })
        .collect();
    let neighbours = |i: usize| {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
            .into_iter()
            .filter_map(move |(nx, ny)| {
                let (nx, ny) = if wrap {
                    (nx.rem_euclid(w as isize), ny.rem_euclid(h as isize))
                } else if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                    return None;
                } else {
                    (nx, ny)
                };
                Some(ny as usize * w + nx as usize)
            })
    };
    for seed in 0..w * h {
        if label[seed] != u32::MAX || d.count[seed] < enter {
            continue;
        }
        let id = bodies.len() as u32;
        members.clear();
        label[seed] = id;
        stack.push(seed);
        while let Some(i) = stack.pop() {
            members.push(i);
            for n in neighbours(i) {
                if label[n] == u32::MAX && d.count[n] >= stay {
                    label[n] = id;
                    stack.push(n);
                }
            }
        }
        let mass: u32 = members.iter().map(|&i| d.count[i]).sum();
        if mass < min_mass {
            for &i in &members {
                label[i] = u32::MAX - 1;
            }
            continue;
        }
        let perimeter = members
            .iter()
            .map(|&i| {
                let inside = neighbours(i).filter(|&n| label[n] == id).count();
                // Edges of the grid count as boundary when not wrapping.
                4 - inside as u32
            })
            .sum::<u32>();
        // The centroid unwrapped around the seed, so a body across the seam
        // is not averaged to the middle of the world.
        let (sx, sy) = ((seed % w) as f32, (seed / w) as f32);
        let unwrap = |c: f32, s: f32, size: usize| {
            if !wrap {
                return c;
            }
            let size = size as f32;
            let mut c = c;
            while c - s > size / 2.0 {
                c -= size;
            }
            while s - c > size / 2.0 {
                c += size;
            }
            c
        };
        let (mut cx, mut cy) = (0f64, 0f64);
        for &i in &members {
            let m = f64::from(d.count[i]);
            cx += m * f64::from(unwrap((i % w) as f32 + 0.5, sx, w));
            cy += m * f64::from(unwrap((i / w) as f32 + 0.5, sy, h));
        }
        let centroid = [(cx / f64::from(mass)) as f32, (cy / f64::from(mass)) as f32];
        let mut r2 = 0f64;
        for &i in &members {
            let dx = unwrap((i % w) as f32 + 0.5, sx, w) - centroid[0];
            let dy = unwrap((i / w) as f32 + 0.5, sy, h) - centroid[1];
            r2 += f64::from(d.count[i]) * f64::from(dx * dx + dy * dy);
        }
        let area = members.len() as u32;
        // The hull of the member cells' corners.
        let mut corners: Vec<[f32; 2]> = Vec::with_capacity(members.len() * 4);
        for &i in &members {
            let (x, y) = (unwrap((i % w) as f32, sx, w), unwrap((i / w) as f32, sy, h));
            corners.extend([[x, y], [x + 1.0, y], [x, y + 1.0], [x + 1.0, y + 1.0]]);
        }
        let solidity = (area as f32 / hull_area(&mut corners).max(1.0)).min(1.0);
        let mean = mass as f32 / area as f32;
        let var = members
            .iter()
            .map(|&i| (d.count[i] as f32 - mean).powi(2))
            .sum::<f32>()
            / area as f32;
        let smooth_mean = members.iter().map(|&i| smooth[i] as f32).sum::<f32>() / area as f32;
        // Nuclei: connected regions of the body where the smoothed density
        // reaches 1.5 times its mean (one region per knot, however bumpy its
        // top: counting peaks counts the noise on a plateau).
        let high = |i: usize| smooth[i] as f32 >= 1.5 * smooth_mean;
        let mut seen = std::collections::HashSet::new();
        let mut nuclei = 0u32;
        for &start in &members {
            if !high(start) || !seen.insert(start) {
                continue;
            }
            nuclei += 1;
            let mut todo = vec![start];
            while let Some(i) = todo.pop() {
                for n in neighbours(i) {
                    if label[n] == id && high(n) && seen.insert(n) {
                        todo.push(n);
                    }
                }
            }
        }
        bodies.push(Body {
            mass,
            area,
            perimeter,
            compactness: 4.0 * std::f32::consts::PI * area as f32
                / (perimeter.max(1) as f32).powi(2),
            centroid,
            radius: (r2 / f64::from(mass)).sqrt() as f32,
            nuclei,
            variation: var.sqrt() / mean.max(1e-6),
            solidity,
        });
        // Relabel compactly is not needed: ids follow `bodies`.
    }
    for l in &mut label {
        if *l == u32::MAX - 1 {
            *l = u32::MAX;
        }
    }
    Segmentation { bodies, label }
}

/// The area of the convex hull of `points` (Andrew's monotone chain; sorts
/// them in place). Under three points: 0.
pub fn hull_area(points: &mut [[f32; 2]]) -> f32 {
    if points.len() < 3 {
        return 0.0;
    }
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut hull: Vec<[f32; 2]> = Vec::with_capacity(points.len() / 2 + 2);
    for pass in 0..2 {
        let start = hull.len();
        let chain = |p: [f32; 2], hull: &mut Vec<[f32; 2]>| {
            while hull.len() >= start + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
            {
                hull.pop();
            }
            hull.push(p);
        };
        if pass == 0 {
            points.iter().for_each(|&p| chain(p, &mut hull));
        } else {
            points.iter().rev().for_each(|&p| chain(p, &mut hull));
        }
        hull.pop();
    }
    let n = hull.len();
    (0..n)
        .map(|k| {
            let (a, b) = (hull[k], hull[(k + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f32>()
        .abs()
        / 2.0
}

/// A body followed from one sample to the next.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// Its label at the first sample.
    pub from: u32,
    /// The label holding most of its particles at the second, if any.
    pub to: Option<u32>,
    /// Membership persistence: |A∩B| / |A∪B| of the two particle sets.
    pub persistence: f32,
    /// Centroid displacement, in cells (shortest way round when wrapping).
    pub displacement: f32,
}

/// Follow every body of `a` to `b` by its particles: `cells_a`, `cells_b`
/// are each particle's cell at the two samples (same order), so a body's
/// successor is the one most of its particles are in.
pub fn track(
    a: &Segmentation,
    cells_a: &[u32],
    b: &Segmentation,
    cells_b: &[u32],
    grid: [usize; 2],
    wrap: bool,
) -> Vec<Track> {
    let na = a.bodies.len();
    let nb = b.bodies.len();
    // Overlap counts: particles in body i at a and body j at b.
    let mut overlap = std::collections::HashMap::<(u32, u32), u32>::new();
    let mut size_b = vec![0u32; nb];
    for (&ca, &cb) in cells_a.iter().zip(cells_b) {
        let lb = b.label[cb as usize];
        if lb != u32::MAX {
            size_b[lb as usize] += 1;
        }
        let la = a.label[ca as usize];
        if la != u32::MAX && lb != u32::MAX {
            *overlap.entry((la, lb)).or_default() += 1;
        }
    }
    (0..na as u32)
        .map(|i| {
            let best = overlap
                .iter()
                .filter(|((x, _), _)| *x == i)
                .max_by_key(|(_, n)| **n)
                .map(|((_, j), n)| (*j, *n));
            let mass_a = a.bodies[i as usize].mass;
            match best {
                None => Track {
                    from: i,
                    to: None,
                    persistence: 0.0,
                    displacement: 0.0,
                },
                Some((j, shared)) => {
                    let union = mass_a + size_b[j as usize] - shared;
                    let (ca, cb) = (a.bodies[i as usize].centroid, b.bodies[j as usize].centroid);
                    let mut d = [cb[0] - ca[0], cb[1] - ca[1]];
                    if wrap {
                        for (k, size) in [grid[0], grid[1]].into_iter().enumerate() {
                            let size = size as f32;
                            d[k] -= size * (d[k] / size).round();
                        }
                    }
                    Track {
                        from: i,
                        to: Some(j),
                        persistence: shared as f32 / union.max(1) as f32,
                        displacement: (d[0] * d[0] + d[1] * d[1]).sqrt(),
                    }
                }
            }
        })
        .collect()
}

/// A summary of the bodies at one moment, for ranking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyStats {
    /// Bodies in the mass range.
    pub bodies: u32,
    /// Share of all particles that are in bodies.
    pub bound: f32,
    /// Share of all particles in the largest body.
    pub largest: f32,
    /// Mass-weighted mean membership persistence of the bodies.
    pub persistence: f32,
    /// Mass-weighted mean speed, in cells per second.
    pub speed: f32,
    /// Mass-weighted mean compactness.
    pub compactness: f32,
    /// Mass-weighted mean [`Body::solidity`] of the bodies the taste score
    /// counts (1 when there are none): low for limbs and branches.
    pub solidity: f32,
    /// The creature score: bodies of creature size that are compact,
    /// persistent and moving, per 1 000 cells; 0 for a monolith (one body
    /// with over half the particles) or a soup (under a tenth bound).
    pub score: f32,
    /// Bodies of at least [`Taste::big`] of the particles.
    pub big: u32,
    /// Mean nuclei of the bodies the taste score counts.
    pub nuclei: f32,
    /// The single-organism score, 0 to 1: the largest body alone, by its
    /// share of the world, its knots and persistence (see [`Taste`]).
    pub organism: f32,
    /// The taste score, 0 to 1: the better of the zoo (the largest few
    /// bodies, by size, inner detail and persistence) and the single
    /// organism (see [`Taste`]).
    pub taste: f32,
}

/// The owner's taste, as numbers: "the big ones with rich detail", not
/// small ones in rows, and the big single slowly evolving creatures too.
/// Two ways to score, the better one counts: a zoo (the few largest
/// bodies, each by its size up to [`Taste::full`] of the particles, its
/// knots and how much it holds together) and a single organism (the
/// largest body alone, sized against the whole world up to
/// [`Taste::giant_full`]). Averaging over a zoo alone held one giant
/// creature to a sixth of the score.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Taste {
    /// Smallest body counted, as a share of the particles.
    pub big: f32,
    /// Body size counted as fully big, as a share of the particles.
    pub full: f32,
    /// Bodies counted (the largest).
    pub top: usize,
    /// Nuclei counted as fully detailed.
    pub nuclei: f32,
    /// Smallest single organism, as a share of the particles.
    pub giant: f32,
    /// Single organism counted as fully big, as a share of the particles.
    pub giant_full: f32,
    /// Knots counted as a fully detailed single organism.
    pub giant_nuclei: f32,
}

impl Default for Taste {
    fn default() -> Taste {
        Taste {
            big: 0.005,
            full: 0.04,
            top: 6,
            nuclei: 4.0,
            giant: 0.08,
            giant_full: 0.25,
            giant_nuclei: 8.0,
        }
    }
}

/// Body counts in `[min, max]` particles count as creatures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreatureSize {
    /// Fewest particles.
    pub min: u32,
    /// Most particles.
    pub max: u32,
    /// Speed (cells per second) counted as fully moving.
    pub moving: f32,
}

/// Summarise the bodies of `a`, followed to the next sample `dt` seconds
/// later by `tracks`, out of `total` particles on `cells` grid cells.
pub fn body_stats(
    a: &Segmentation,
    tracks: &[Track],
    dt: f32,
    total: u32,
    cells: usize,
    size: CreatureSize,
) -> BodyStats {
    let total_f = total.max(1) as f32;
    let bound: u32 = a.bodies.iter().map(|b| b.mass).sum();
    let largest = a.bodies.iter().map(|b| b.mass).max().unwrap_or(0);
    let (mut m, mut j, mut v, mut c, mut score, mut n) = (0f32, 0f32, 0f32, 0f32, 0f32, 0u32);
    for (body, t) in a.bodies.iter().zip(tracks) {
        if body.mass < size.min || body.mass > size.max {
            continue;
        }
        let w = body.mass as f32;
        let speed = t.displacement / dt.max(1e-6);
        m += w;
        j += w * t.persistence;
        v += w * speed;
        c += w * body.compactness;
        n += 1;
        score += body.compactness.min(1.0).sqrt()
            * (0.3 + 0.7 * (speed / size.moving).min(1.0))
            * t.persistence;
    }
    let mean = |x: f32| if m > 0.0 { x / m } else { 0.0 };
    // The taste score over the largest bodies.
    let taste_of = Taste::default();
    let mut order: Vec<usize> = (0..a.bodies.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(a.bodies[i].mass));
    let big_min = (taste_of.big * total_f) as u32;
    let big = a.bodies.iter().filter(|b| b.mass >= big_min).count() as u32;
    let (mut taste, mut nuclei, mut counted) = (0f32, 0f32, 0usize);
    let (mut solid, mut solid_mass) = (0f32, 0f32);
    for &i in order.iter().take(taste_of.top) {
        let body = &a.bodies[i];
        if body.mass < big_min {
            break;
        }
        solid += body.mass as f32 * body.solidity;
        solid_mass += body.mass as f32;
        let persistence = tracks.get(i).map_or(0.0, |t| t.persistence);
        let size = (body.mass as f32 / (taste_of.full * total_f))
            .min(1.0)
            .sqrt();
        // Knots inside count; a plain body still counts half. (Density
        // variation alone also rewards a smooth blob with a dense core:
        // detail as the eye sees it is measured on the frame, `detail`.)
        let detail = 0.5 + 0.5 * (body.nuclei as f32 / taste_of.nuclei).min(1.0);
        taste += size * detail * (0.4 + 0.6 * persistence);
        nuclei += body.nuclei as f32;
        counted += 1;
    }
    // The single organism: the largest body alone, sized against the
    // whole world (one giant creature, not a sixth of a zoo).
    let organism = order.first().map_or(0.0, |&i| {
        let body = &a.bodies[i];
        let share = body.mass as f32 / total_f;
        if share < taste_of.giant {
            return 0.0;
        }
        let persistence = tracks.get(i).map_or(0.0, |t| t.persistence);
        (share / taste_of.giant_full).min(1.0).sqrt()
            * (0.5 + 0.5 * (body.nuclei as f32 / taste_of.giant_nuclei).min(1.0))
            * (0.4 + 0.6 * persistence)
    });
    let monolith = largest as f32 / total_f > 0.5;
    let soup = (bound as f32 / total_f) < 0.1;
    BodyStats {
        bodies: n,
        bound: bound as f32 / total_f,
        largest: largest as f32 / total_f,
        persistence: mean(j),
        speed: mean(v),
        compactness: mean(c),
        solidity: if solid_mass > 0.0 {
            solid / solid_mass
        } else {
            1.0
        },
        score: if monolith || soup {
            0.0
        } else {
            score * 1000.0 / cells.max(1) as f32
        },
        big,
        nuclei: if counted > 0 {
            nuclei / counted as f32
        } else {
            0.0
        },
        // Out of the best possible (all `top` bodies full and detailed);
        // a near-empty world (under a twentieth bound) scores nothing.
        organism,
        taste: if (bound as f32 / total_f) < 0.05 {
            0.0
        } else {
            (taste / taste_of.top as f32).max(organism)
        },
    }
}

/// Colourfulness of an RGBA8 image over its lit pixels (Hasler and
/// Süsstrunk's measure on the stored values: about 0 for grey, 50 for
/// clearly coloured, over 100 for vivid).
pub fn colourfulness(rgba: &[u8]) -> f32 {
    let (mut n, mut srg, mut syb, mut srg2, mut syb2) = (0f64, 0f64, 0f64, 0f64, 0f64);
    for p in rgba.as_chunks::<4>().0 {
        let (r, g, b) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        if 0.2126 * r + 0.7152 * g + 0.0722 * b < f64::from(LIT) * 255.0 {
            continue;
        }
        let rg = r - g;
        let yb = 0.5 * (r + g) - b;
        n += 1.0;
        srg += rg;
        syb += yb;
        srg2 += rg * rg;
        syb2 += yb * yb;
    }
    if n < 1.0 {
        return 0.0;
    }
    let (mrg, myb) = (srg / n, syb / n);
    let sd = ((srg2 / n - mrg * mrg).max(0.0) + (syb2 / n - myb * myb).max(0.0)).sqrt();
    let mean = (mrg * mrg + myb * myb).sqrt();
    (sd + 0.3 * mean) as f32
}

/// Fine detail in an RGBA8 image of `width`×`height`: the mean
/// luminance gradient over the lit pixels, divided by their mean
/// luminance. Smooth glowing blobs score low, textured or finely
/// structured bodies high, whatever their brightness.
pub fn detail(rgba: &[u8], width: usize, height: usize) -> f32 {
    let luma = |x: usize, y: usize| {
        let p = &rgba[(y * width + x) * 4..];
        (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])) / 255.0
    };
    let (mut grad, mut lit, mut n) = (0f64, 0f64, 0u64);
    for y in 1..height.saturating_sub(1) {
        for x in 1..width.saturating_sub(1) {
            let l = luma(x, y);
            if l < LIT {
                continue;
            }
            let gx = luma(x + 1, y) - luma(x - 1, y);
            let gy = luma(x, y + 1) - luma(x, y - 1);
            grad += f64::from((gx * gx + gy * gy).sqrt() * 0.5);
            lit += f64::from(l);
            n += 1;
        }
    }
    if n == 0 || lit <= 0.0 {
        return 0.0;
    }
    (grad / lit) as f32
}

/// A trapezoid: 0 below `a`, rising to 1 at `b`, 1 to `c`, falling to 0
/// at `d`.
fn band(x: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    if x <= a || x >= d {
        0.0
    } else if x < b {
        (x - a) / (b - a)
    } else if x <= c {
        1.0
    } else {
        (d - x) / (d - c)
    }
}

/// One number for ranking a run by the owner's taste: the bodies' taste
/// score (big, persistent, with knots inside), held back by a bad frame
/// verdict (dead, blown out or boiling give 0; frozen halves it), by
/// greyness (full at colourfulness 60), by detail outside the band of
/// structure (smooth blobs below 0.2, noise and mush above 0.45: values
/// read off the shipped presets) and by fill outside the band of bodies on
/// dark (mush covers the screen).
pub fn taste_score(frame: &FrameStats, bodies: &BodyStats, colour: f32, detail: f32) -> f32 {
    let gate = match frame.verdict {
        Verdict::Dead | Verdict::BlownOut | Verdict::Boiling => 0.0,
        Verdict::Frozen => 0.5,
        Verdict::Sparse | Verdict::Alive => 1.0,
    };
    bodies.taste
        * gate
        * (0.5 + 0.5 * (colour / 60.0).min(1.0))
        * band(detail, 0.05, 0.2, 0.45, 0.65)
        * band(frame.fill, 0.01, 0.06, 0.5, 0.75)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solidity_is_low_for_limbs() {
        // A filled square of cells, and a plus sign of the same span.
        let mut square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0], [2.0, 2.0]];
        assert!((hull_area(&mut square) - 16.0).abs() < 1e-4);
        let grid = |cells: &[(usize, usize)]| {
            let mut count = vec![0u32; 16 * 16];
            for &(x, y) in cells {
                count[y * 16 + x] = 10;
            }
            Density {
                width: 16,
                height: 16,
                count,
                cell_of: Vec::new(),
            }
        };
        let blob: Vec<(usize, usize)> = (4..9).flat_map(|y| (4..9).map(move |x| (x, y))).collect();
        let plus: Vec<(usize, usize)> = (2..11)
            .map(|x| (x, 6))
            .chain((2..11).filter(|&y| y != 6).map(|y| (6, y)))
            .collect();
        let s = |cells| segment(&grid(cells), 5, 5, 1, true).bodies[0].solidity;
        assert_eq!(s(&blob), 1.0);
        // 17 cells in a hull of half a 9x9 square's diagonal box plus arms.
        assert!(s(&plus) < 0.5, "{}", s(&plus));
        // Across the seam it is the same body, the same solidity.
        let seam: Vec<(usize, usize)> = blob.iter().map(|&(x, y)| ((x + 10) % 16, y)).collect();
        assert_eq!(s(&seam), 1.0);
    }

    fn probe(w: usize, h: usize, f: impl Fn(usize, usize) -> f32) -> Probe {
        Probe {
            width: w,
            height: h,
            luma: (0..h)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .map(|(x, y)| f(x, y))
                .collect(),
        }
    }

    #[test]
    fn verdicts_tell_the_cases_apart() {
        let black = probe(64, 64, |_, _| 0.0);
        assert_eq!(frame_stats(&black, None, None).verdict, Verdict::Dead);
        let white = probe(64, 64, |_, _| 1.0);
        assert_eq!(frame_stats(&white, None, None).verdict, Verdict::BlownOut);
        // A smooth blob covering about a fifth of the frame.
        let blob = |dx: f32| {
            probe(64, 64, move |x, y| {
                let (u, v) = (x as f32 - 32.0 - dx, y as f32 - 32.0);
                (0.8 * (-(u * u + v * v) / 200.0).exp()).min(0.9)
            })
        };
        let still = frame_stats(&blob(0.0), Some(&blob(0.0)), Some(&blob(0.0)));
        assert_eq!(still.verdict, Verdict::Frozen);
        // The same frame-to-frame stillness, but the shape has moved over
        // the seconds before: slow, not frozen.
        let slow = frame_stats(&blob(0.0), Some(&blob(0.0)), Some(&blob(8.0)));
        assert!(slow.drift > FROZEN_DRIFT, "{slow:?}");
        assert_eq!(slow.verdict, Verdict::Alive);
        let moving = frame_stats(&blob(2.0), Some(&blob(0.0)), None);
        assert_eq!(moving.verdict, Verdict::Alive, "{moving:?}");
        assert!(moving.score > still.score);
        // Salt and pepper: lit but no structure.
        let hash = |x: usize, y: usize| {
            let mut s = (x * 7919 + y * 104_729) as u32;
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            s ^= s >> 15;
            s.wrapping_mul(2_246_822_519)
        };
        let noise = probe(64, 64, |x, y| if hash(x, y) >> 31 == 1 { 0.5 } else { 0.0 });
        assert_eq!(
            frame_stats(&noise, Some(&black), None).verdict,
            Verdict::Boiling
        );
        // A thin lit speck.
        let speck = probe(64, 64, |x, y| if x < 8 && y < 8 { 0.5 } else { 0.0 });
        assert_eq!(
            frame_stats(&speck, Some(&black), None).verdict,
            Verdict::Sparse
        );
    }

    /// One body of `n` particles at `centre` (world units), uniform or in
    /// `clumps` dense knots.
    fn body(n: usize, centre: [f32; 2], radius: f32, clumps: usize) -> Vec<[f32; 2]> {
        (0..n)
            .map(|i| {
                let t = i as f32 * 2.399_963;
                if clumps == 0 {
                    let r = radius * ((i as f32 + 0.5) / n as f32).sqrt();
                    [centre[0] + r * t.cos(), centre[1] + r * t.sin()]
                } else {
                    // Knots on a ring, each a small dense disc.
                    let k = (i % clumps) as f32 * std::f32::consts::TAU / clumps as f32;
                    let r = 0.15 * radius * ((i / clumps) as f32 / (n / clumps) as f32).sqrt();
                    [
                        centre[0] + 0.6 * radius * k.cos() + r * t.cos(),
                        centre[1] + 0.6 * radius * k.sin() + r * t.sin(),
                    ]
                }
            })
            .collect()
    }

    fn taste_of(positions: &[[f32; 2]]) -> BodyStats {
        let d = density(positions, [1.0, 1.0], 128, 128);
        let mean = positions.len() as f32 / (128.0 * 128.0);
        let s = segment(
            &d,
            (3.0 * mean).ceil() as u32,
            (2.0 * mean).ceil() as u32,
            20,
            true,
        );
        let tracks = track(&s, &d.cell_of, &s, &d.cell_of, [128, 128], true);
        body_stats(
            &s,
            &tracks,
            0.5,
            positions.len() as u32,
            128 * 128,
            CreatureSize {
                min: 20,
                max: 1_000_000,
                moving: 2.0,
            },
        )
    }

    /// A big body with inner detail beats both a plain blob of the same
    /// mass and a swarm of small ones: the owner's taste.
    #[test]
    fn taste_prefers_big_detailed_bodies() {
        // A background so bodies are a fraction of all particles.
        // An even, unstructured haze (a hash, not a low-discrepancy
        // sequence, whose points line up into dense streaks).
        let hash = |mut x: u32| {
            x ^= x >> 16;
            x = x.wrapping_mul(0x7feb_352d);
            x ^= x >> 15;
            x = x.wrapping_mul(0x846c_a68b);
            x ^= x >> 16;
            x as f32 / u32::MAX as f32
        };
        let haze: Vec<[f32; 2]> = (0..8_000u32)
            .map(|i| [hash(2 * i) * 2.0 - 1.0, hash(2 * i + 1) * 2.0 - 1.0])
            .collect();
        let with = |bodies: Vec<Vec<[f32; 2]>>| {
            let mut p = haze.clone();
            for b in bodies {
                p.extend(b);
            }
            p
        };
        // A disc with six dense knots inside it, and a plain disc of the
        // same mass.
        let detailed = taste_of(&with(vec![
            body(6000, [0.0, 0.0], 0.4, 0),
            body(2400, [0.0, 0.0], 0.4, 6),
        ]));
        let plain = taste_of(&with(vec![body(8400, [0.0, 0.0], 0.4, 0)]));
        let swarm = taste_of(&with(
            (0..30)
                .map(|i| {
                    let (x, y) = ((i % 6) as f32, (i / 6) as f32);
                    // Each under half a percent of all the particles, as a
                    // small creature is in a real world.
                    body(25, [-0.75 + 0.3 * x, -0.6 + 0.3 * y], 0.02, 0)
                })
                .collect(),
        ));
        assert!((5.0..=12.0).contains(&detailed.nuclei), "{detailed:?}");
        assert!(plain.nuclei <= 2.0, "{plain:?}");
        assert!(
            detailed.taste > 1.5 * plain.taste,
            "{detailed:?} vs {plain:?}"
        );
        assert!(
            detailed.taste > 2.0 * swarm.taste,
            "{detailed:?} vs {swarm:?}"
        );
        assert_eq!(swarm.big, 0, "{swarm:?}");
    }

    #[test]
    fn detail_tells_blobs_from_structure() {
        let (w, h) = (128usize, 128usize);
        let image = |f: &dyn Fn(f32, f32) -> f32| -> Vec<u8> {
            (0..h)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .flat_map(|(x, y)| {
                    let v = (f(x as f32 - 64.0, y as f32 - 64.0).clamp(0.0, 1.0) * 255.0) as u8;
                    [v, v, v, 255]
                })
                .collect()
        };
        // A smooth glowing blob, and the same blob with fine rings in it.
        let blob = image(&|x, y| (-(x * x + y * y) / 800.0).exp());
        let rings = image(&|x, y| {
            let r = (x * x + y * y).sqrt();
            (-(r * r) / 800.0).exp() * (0.6 + 0.4 * (r * 1.2).cos())
        });
        let (b, r) = (detail(&blob, w, h), detail(&rings, w, h));
        assert!(r > 2.0 * b, "{b} {r}");
        assert_eq!(detail(&vec![0; w * h * 4], w, h), 0.0);
        assert_eq!(band(0.3, 0.05, 0.2, 0.45, 0.65), 1.0);
        assert_eq!(band(0.7, 0.05, 0.2, 0.45, 0.65), 0.0);
    }

    /// One big organism with many knots scores at least as well as a zoo
    /// of six medium detailed bodies: the owner's "big single slow
    /// evolving creatures".
    #[test]
    fn a_giant_organism_is_not_a_sixth_of_a_zoo() {
        let haze: Vec<[f32; 2]> = (0..8_000u32)
            .map(|i| {
                let t = i as f32 * 0.754_877_7;
                [t.fract() * 2.0 - 1.0, (t * 0.569_840_3).fract() * 2.0 - 1.0]
            })
            .collect();
        let with = |bodies: Vec<Vec<[f32; 2]>>| {
            let mut p = haze.clone();
            for b in bodies {
                p.extend(b);
            }
            p
        };
        let giant = taste_of(&with(vec![
            body(20_000, [0.0, 0.0], 0.5, 0),
            body(4_000, [0.0, 0.0], 0.5, 8),
        ]));
        let zoo = taste_of(&with(
            (0..6)
                .map(|k| {
                    let a = k as f32 * std::f32::consts::TAU / 6.0;
                    // Each a few percent of the world, as a zoo's creatures are.
                    body(600, [0.6 * a.cos(), 0.6 * a.sin()], 0.12, 0)
                })
                .collect(),
        ));
        assert!(giant.organism > 0.5, "{giant:?}");
        assert!(giant.taste >= zoo.taste, "{giant:?} vs {zoo:?}");
        assert_eq!(zoo.organism, 0.0, "{zoo:?}");
    }

    #[test]
    fn colourfulness_tells_grey_from_colour() {
        let grey: Vec<u8> = (0..100).flat_map(|_| [128, 128, 128, 255]).collect();
        let colour: Vec<u8> = (0..100)
            .flat_map(|i| {
                if i % 2 == 0 {
                    [255, 40, 40, 255]
                } else {
                    [40, 80, 255, 255]
                }
            })
            .collect();
        let black = vec![0u8; 400];
        assert!(colourfulness(&grey) < 1.0);
        assert!(colourfulness(&colour) > 100.0);
        assert_eq!(colourfulness(&black), 0.0);
    }

    #[test]
    fn probe_averages_rgba() {
        // 4×2 RGBA: left half white, right half black; factor 2 → 2×1.
        let mut rgba = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 0..2 {
                rgba[(y * 4 + x) * 4..(y * 4 + x) * 4 + 3].fill(255);
            }
        }
        let p = Probe::from_rgba(&rgba, 4, 2, 2);
        assert_eq!((p.width, p.height), (2, 1));
        assert!((p.luma[0] - 1.0).abs() < 1e-6 && p.luma[1] == 0.0);
    }

    /// Particles in two clumps, one straddling the world's left/right seam.
    fn clumps(shift: f32) -> Vec<[f32; 2]> {
        let mut p = Vec::new();
        for i in 0..400 {
            let a = i as f32 * 0.7;
            let r = 0.05 * ((i % 20) as f32 / 20.0);
            // Clump A in the middle, moving right by `shift`.
            p.push([0.0 + shift + r * a.cos(), 0.2 + r * a.sin()]);
            // Clump B across the seam at x = ±1.
            let x = 0.99 + r * a.cos();
            p.push([if x > 1.0 { x - 2.0 } else { x }, -0.3 + r * a.sin()]);
        }
        p
    }

    #[test]
    fn bodies_are_found_and_wrap() {
        let d = density(&clumps(0.0), [1.0, 1.0], 64, 64);
        let wrapped = segment(&d, 3, 1, 50, true);
        assert_eq!(wrapped.bodies.len(), 2, "{:?}", wrapped.bodies);
        assert!(wrapped.bodies.iter().all(|b| b.mass == 400));
        let flat = segment(&d, 3, 1, 50, false);
        assert_eq!(flat.bodies.len(), 3, "the seam splits clump B");
        // The seam clump's centroid sits at the seam, not mid-world.
        let seam = wrapped
            .bodies
            .iter()
            .find(|b| b.centroid[1] < 32.0)
            .unwrap();
        let x = seam.centroid[0].rem_euclid(64.0);
        assert!(!(8.0..56.0).contains(&x), "{x}");
    }

    #[test]
    fn persistence_tells_bodies_from_patterns() {
        let grid = [64, 64];
        let a = clumps(0.0);
        let b = clumps(0.1);
        let (da, db) = (
            density(&a, [1.0, 1.0], 64, 64),
            density(&b, [1.0, 1.0], 64, 64),
        );
        let (sa, sb) = (segment(&da, 3, 1, 50, true), segment(&db, 3, 1, 50, true));
        let tracks = track(&sa, &da.cell_of, &sb, &db.cell_of, grid, true);
        // Same particles, clump A moved 0.1 world = 3.2 cells: a body.
        let moved = tracks
            .iter()
            .max_by(|x, y| x.displacement.total_cmp(&y.displacement))
            .unwrap();
        assert!((moved.persistence - 1.0).abs() < 1e-6);
        assert!((moved.displacement - 3.2).abs() < 0.3, "{moved:?}");
        // The same shapes, but half of each clump's particles traded with
        // the other clump's (particles flowing through): J = 200 / 600.
        let mut c = b.clone();
        for i in (0..c.len()).step_by(4) {
            c.swap(i, i + 1);
        }
        let dc = density(&c, [1.0, 1.0], 64, 64);
        let sc = segment(&dc, 3, 1, 50, true);
        let mixed = track(&sa, &da.cell_of, &sc, &dc.cell_of, grid, true);
        assert!(
            mixed
                .iter()
                .all(|t| (t.persistence - 1.0 / 3.0).abs() < 0.01),
            "{mixed:?}"
        );

        let stats = body_stats(
            &sa,
            &tracks,
            0.5,
            a.len() as u32,
            64 * 64,
            CreatureSize {
                min: 100,
                max: 5000,
                moving: 4.0,
            },
        );
        assert_eq!(stats.bodies, 2);
        assert!((stats.bound - 1.0).abs() < 1e-6);
        assert!(stats.score > 0.0);
        let soupy = body_stats(
            &sa,
            &mixed,
            0.5,
            100 * a.len() as u32,
            64 * 64,
            CreatureSize {
                min: 100,
                max: 5000,
                moving: 4.0,
            },
        );
        assert_eq!(soupy.score, 0.0, "under a tenth bound is soup");
    }
}
