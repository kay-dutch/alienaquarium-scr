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

/// The frame measures of `probe`, with `previous` (same size) for motion.
pub fn frame_stats(probe: &Probe, previous: Option<&Probe>) -> FrameStats {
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
    } else if motion < 0.0015 && fill > 0.03 && previous.is_some() {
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
        bodies.push(Body {
            mass,
            area,
            perimeter,
            compactness: 4.0 * std::f32::consts::PI * area as f32
                / (perimeter.max(1) as f32).powi(2),
            centroid,
            radius: (r2 / f64::from(mass)).sqrt() as f32,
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
    /// The creature score: bodies of creature size that are compact,
    /// persistent and moving, per 1 000 cells; 0 for a monolith (one body
    /// with over half the particles) or a soup (under a tenth bound).
    pub score: f32,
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
    let monolith = largest as f32 / total_f > 0.5;
    let soup = (bound as f32 / total_f) < 0.1;
    BodyStats {
        bodies: n,
        bound: bound as f32 / total_f,
        largest: largest as f32 / total_f,
        persistence: mean(j),
        speed: mean(v),
        compactness: mean(c),
        score: if monolith || soup {
            0.0
        } else {
            score * 1000.0 / cells.max(1) as f32
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(frame_stats(&black, None).verdict, Verdict::Dead);
        let white = probe(64, 64, |_, _| 1.0);
        assert_eq!(frame_stats(&white, None).verdict, Verdict::BlownOut);
        // A smooth blob covering about a fifth of the frame.
        let blob = |dx: f32| {
            probe(64, 64, move |x, y| {
                let (u, v) = (x as f32 - 32.0 - dx, y as f32 - 32.0);
                (0.8 * (-(u * u + v * v) / 200.0).exp()).min(0.9)
            })
        };
        let still = frame_stats(&blob(0.0), Some(&blob(0.0)));
        assert_eq!(still.verdict, Verdict::Frozen);
        let moving = frame_stats(&blob(2.0), Some(&blob(0.0)));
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
        assert_eq!(frame_stats(&noise, Some(&black)).verdict, Verdict::Boiling);
        // A thin lit speck.
        let speck = probe(64, 64, |x, y| if x < 8 && y < 8 { 0.5 } else { 0.0 });
        assert_eq!(frame_stats(&speck, Some(&black)).verdict, Verdict::Sparse);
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
