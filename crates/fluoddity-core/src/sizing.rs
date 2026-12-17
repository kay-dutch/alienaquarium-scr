//! Entity count and canvas size: Fluoddity-Web's `particleSystem/sizing.ts`.

/// Entities per unit of world size (600 000 at world size 1).
pub const ENTITIES_PER_WORLD_UNIT: f64 = 600_000.0;
/// Canvas side at world size 1 and aspect 1.
pub const BASE_CANVAS_DIM: f64 = 1024.0;

/// (entities, square canvas side) for a world size (`sizingFor`).
pub fn sizing_for(world_size: f64) -> (u32, u32) {
    (
        (ENTITIES_PER_WORLD_UNIT * world_size).trunc().max(1.0) as u32,
        (BASE_CANVAS_DIM * world_size.sqrt()).trunc().max(16.0) as u32,
    )
}

/// The canvas for an aspect (width / height) at side `dim`, area kept
/// (`canvasDimensions`; JavaScript's `Math.round`, half up).
pub fn canvas_dimensions(aspect: f64, dim: u32) -> [u32; 2] {
    let s = aspect.sqrt();
    let round = |x: f64| (x + 0.5).floor().max(1.0) as u32;
    [round(f64::from(dim) * s), round(f64::from(dim) / s)]
}

/// √(world size) for a system of `entities` (`ParticleSystem`'s default
/// `sqrtWorldSize`): what scales every distance and force per texel.
pub fn sqrt_world_size(entities: u32) -> f64 {
    (f64::from(entities) / ENTITIES_PER_WORLD_UNIT).sqrt()
}

/// Half the world's width and height for a canvas: the world is
/// area-preserving, (√a, 1/√a) for aspect a (`world_half_extent_from_res`).
pub fn world_half_extent(canvas: [u32; 2]) -> [f64; 2] {
    let s = (f64::from(canvas[0]) / f64::from(canvas[1])).sqrt();
    [s, 1.0 / s]
}

/// The world for a desk of `points` (logical width and height) at
/// `points_per_texel`: the canvas covers the desk, and the entities keep
/// upstream's density (600 000 per 1024² texels). Returns (canvas,
/// entities).
pub fn for_desk(points: [f64; 2], points_per_texel: f64) -> ([u32; 2], u32) {
    let canvas = points.map(|p| (p / points_per_texel).round().max(16.0) as u32);
    let world_size =
        f64::from(canvas[0]) * f64::from(canvas[1]) / (BASE_CANVAS_DIM * BASE_CANVAS_DIM);
    (canvas, sizing_for(world_size).0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::parity;

    #[test]
    fn matches_the_python() {
        let s = &parity()["sizing"];
        for case in s["sizingFor"].as_array().unwrap() {
            let ws = case["worldSize"].as_f64().unwrap();
            let out = &case["out"];
            assert_eq!(
                sizing_for(ws),
                (
                    out[0].as_u64().unwrap() as u32,
                    out[1].as_u64().unwrap() as u32
                ),
                "world size {ws}"
            );
        }
        for case in s["canvasDimensions"].as_array().unwrap() {
            let aspect = case["aspect"].as_f64().unwrap();
            let dim = case["dim"].as_u64().map_or(1024, |d| d as u32);
            let out = &case["out"];
            assert_eq!(
                canvas_dimensions(aspect, dim),
                [
                    out[0].as_u64().unwrap() as u32,
                    out[1].as_u64().unwrap() as u32
                ],
                "aspect {aspect} dim {dim}"
            );
        }
    }

    #[test]
    fn half_extent_matches_the_python() {
        for case in parity()["coords"]["worldHalfExtent"].as_array().unwrap() {
            let c = &case["canvasSize"];
            let canvas = [c[0].as_u64().unwrap() as u32, c[1].as_u64().unwrap() as u32];
            let out = world_half_extent(canvas);
            for (k, o) in out.iter().enumerate() {
                let want = case["out"][k].as_f64().unwrap();
                assert!((o - want).abs() < 1e-12, "{canvas:?}: {out:?}");
            }
        }
        assert_eq!(sqrt_world_size(600_000), 1.0);
        // A square desk of 2048 points at 2 points a texel is world size 1.
        assert_eq!(for_desk([2048.0, 2048.0], 2.0), ([1024, 1024], 600_000));
        // 1920×1080 at 2: 960×540 texels, world size 0.494.
        assert_eq!(for_desk([1920.0, 1080.0], 2.0), ([960, 540], 296_630));
        assert_eq!(sqrt_world_size(150_000), 0.5);
    }
}
