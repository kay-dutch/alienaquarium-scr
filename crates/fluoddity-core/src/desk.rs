//! The desk: every screen of the desktop as a window onto one world.
//!
//! Screens are rectangles in logical points (y down, as the desktop has
//! them). The world spans their bounding box: its canvas has the box's
//! aspect, and each screen shows its own part of it (the Matrix Dreams
//! principle). Areas of the box no screen covers simulate unseen.

use crate::display::View;
use crate::sizing::{for_desk, world_half_extent};

/// A rectangle in logical points, y down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

impl Rect {
    /// A rectangle from its corner and size.
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }
}

/// The screens and the world over them.
#[derive(Debug, Clone, PartialEq)]
pub struct Desk {
    /// The screens, in points.
    pub screens: Vec<Rect>,
    /// Their bounding box.
    pub bounds: Rect,
    /// The world's canvas, in texels.
    pub canvas: [u32; 2],
    /// The world's particles.
    pub entities: u32,
}

impl Desk {
    /// The desk of `screens` at `points_per_texel` (see
    /// [`crate::sizing::for_desk`]).
    ///
    /// # Panics
    /// With no screens.
    pub fn new(screens: Vec<Rect>, points_per_texel: f64) -> Desk {
        assert!(!screens.is_empty(), "a desk needs a screen");
        let x0 = screens.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
        let y0 = screens.iter().map(|r| r.y).fold(f64::INFINITY, f64::min);
        let x1 = screens
            .iter()
            .map(|r| r.x + r.w)
            .fold(f64::NEG_INFINITY, f64::max);
        let y1 = screens
            .iter()
            .map(|r| r.y + r.h)
            .fold(f64::NEG_INFINITY, f64::max);
        let bounds = Rect::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0));
        let (canvas, entities) = for_desk([bounds.w, bounds.h], points_per_texel);
        Desk {
            screens,
            bounds,
            canvas,
            entities,
        }
    }

    /// The world rectangle (centre, half size; world units, y up) that the
    /// desk rectangle `r` covers.
    pub fn world_rect(&self, r: Rect) -> ([f64; 2], [f64; 2]) {
        let e = world_half_extent(self.canvas);
        let b = self.bounds;
        let centre = [
            ((r.x + r.w / 2.0 - b.x) / b.w * 2.0 - 1.0) * e[0],
            -((r.y + r.h / 2.0 - b.y) / b.h * 2.0 - 1.0) * e[1],
        ];
        let half = [r.w / b.w * e[0], r.h / b.h * e[1]];
        (centre, half)
    }

    /// The view that shows screen `i` on a target of `pixels`.
    pub fn view(&self, i: usize, pixels: [u32; 2]) -> View {
        let (centre, half) = self.world_rect(self.screens[i]);
        View::of_rect(
            self.canvas,
            pixels,
            centre.map(|c| c as f32),
            half.map(|h| h as f32),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_screen_is_the_whole_world() {
        let desk = Desk::new(vec![Rect::new(0.0, 0.0, 1920.0, 1080.0)], 2.0);
        assert_eq!(desk.canvas, [960, 540]);
        let (c, h) = desk.world_rect(desk.screens[0]);
        let e = world_half_extent(desk.canvas);
        assert!(c[0].abs() < 1e-12 && c[1].abs() < 1e-12);
        assert!((h[0] - e[0]).abs() < 1e-12 && (h[1] - e[1]).abs() < 1e-12);
        let v = desk.view(0, [3840, 2160]);
        assert!((v.zoom - 1.0).abs() < 1e-6, "{v:?}");
    }

    /// A laptop under the middle of two monitors: the screens tile the
    /// world where they sit, the left one's right edge meeting the right
    /// one's left edge, and y pointing up.
    #[test]
    fn screens_tile_the_world() {
        let left = Rect::new(-1920.0, -1080.0, 1920.0, 1080.0);
        let right = Rect::new(0.0, -1080.0, 1920.0, 1080.0);
        let laptop = Rect::new(-756.0, 0.0, 1512.0, 982.0);
        let desk = Desk::new(vec![left, right, laptop], 2.0);
        assert_eq!(desk.bounds, Rect::new(-1920.0, -1080.0, 3840.0, 2062.0));
        let e = world_half_extent(desk.canvas);
        let (cl, hl) = desk.world_rect(left);
        let (cr, hr) = desk.world_rect(right);
        assert!((cl[0] + hl[0] - (cr[0] - hr[0])).abs() < 1e-12);
        assert!(
            (cl[0] - hl[0] + e[0]).abs() < 1e-12,
            "left edge of the world"
        );
        assert!(
            (cr[0] + hr[0] - e[0]).abs() < 1e-12,
            "right edge of the world"
        );
        assert!((cl[1] + hl[1] - e[1]).abs() < 1e-12, "monitors at the top");
        let (cb, hb) = desk.world_rect(laptop);
        assert!(cb[1] < cl[1], "the laptop is below");
        assert!((cb[1] - hb[1] + e[1]).abs() < 1e-12, "and at the bottom");
        assert!(cb[0].abs() < 1e-12, "and centred");
    }
}
