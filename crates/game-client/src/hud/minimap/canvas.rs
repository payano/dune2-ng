//! The minimap's pixel buffer ([`Canvas`]) and how shapes are drawn into it.

use bevy::prelude::*;

/// A pixel buffer to draw the minimap's layers into. Coordinates are pixels from the top left:
/// whole pixels as [`IVec2`] ([`Canvas::blend`], [`Canvas::fill`]), points between them as
/// [`Vec2`] ([`Canvas::line`], [`Canvas::circle`]).
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl Canvas {
    fn index(&self, px: IVec2) -> Option<usize> {
        let w = i32::try_from(self.width).ok()?;
        let h = i32::try_from(self.height).ok()?;
        if !(0..w).contains(&px.x) || !(0..h).contains(&px.y) {
            return None;
        }
        usize::try_from(px.y * w + px.x).ok()
    }

    /// Blends `colour` (its alpha as opacity) into the pixel, if on the canvas.
    pub fn blend(&mut self, px: IVec2, colour: [u8; 4]) {
        let Some(i) = self.index(px) else {
            return;
        };
        let a = u32::from(colour[3]);
        let px = &mut self.pixels[i];
        for c in 0..3 {
            let mixed = (u32::from(colour[c]) * a + u32::from(px[c]) * (255 - a)) / 255;
            px[c] = u8::try_from(mixed).unwrap_or(255);
        }
    }

    /// Fills the pixels from `from` to `to`, both included.
    pub fn fill(&mut self, from: IVec2, to: IVec2, colour: [u8; 4]) {
        for y in from.y..=to.y {
            for x in from.x..=to.x {
                self.blend(IVec2::new(x, y), colour);
            }
        }
    }

    /// A one-pixel line from `a` to `b` (pixel coordinates).
    pub fn line(&mut self, a: Vec2, b: Vec2, colour: [u8; 4]) {
        let steps = (b - a).abs().max_element().ceil().max(1.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a pixel count"
        )]
        for i in 0..=steps as u32 {
            #[expect(clippy::cast_precision_loss, reason = "a pixel count")]
            self.blend(to_px(a.lerp(b, i as f32 / steps)), colour);
        }
    }

    /// A filled disc around `centre` (pixels): the pixels whose middles lie within `radius`.
    pub fn disc(&mut self, centre: Vec2, radius: f32, colour: [u8; 4]) {
        let (from, to) = (to_px(centre - radius), to_px(centre + radius));
        for y in from.y..=to.y {
            for x in from.x..=to.x {
                let px = IVec2::new(x, y);
                if (px.as_vec2() + 0.5).distance(centre) <= radius {
                    self.blend(px, colour);
                }
            }
        }
    }

    /// A one-pixel circle around `centre` (pixels).
    pub fn circle(&mut self, centre: Vec2, radius: f32, colour: [u8; 4]) {
        let steps = (radius * std::f32::consts::TAU).ceil().max(8.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a pixel count"
        )]
        for i in 0..steps as u32 {
            #[expect(clippy::cast_precision_loss, reason = "a pixel count")]
            let angle = i as f32 / steps * std::f32::consts::TAU;
            self.blend(to_px(centre + Vec2::from_angle(angle) * radius), colour);
        }
    }

    pub(super) fn bytes(&self) -> Vec<u8> {
        self.pixels.iter().flatten().copied().collect()
    }
}

/// The pixel a point lies in.
pub(super) fn to_px(p: Vec2) -> IVec2 {
    p.floor().as_ivec2()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_canvas_blends_and_clips() {
        let mut canvas = Canvas {
            width: 4,
            height: 4,
            pixels: vec![[0, 0, 0, 255]; 16],
        };
        canvas.blend(IVec2::new(1, 1), [255, 255, 255, 255]);
        canvas.blend(IVec2::new(2, 1), [200, 100, 0, 128]);
        canvas.blend(IVec2::new(-1, 0), [255, 255, 255, 255]);
        canvas.blend(IVec2::new(4, 0), [255, 255, 255, 255]);
        assert_eq!(canvas.pixels[5], [255, 255, 255, 255]);
        assert_eq!(canvas.pixels[6], [100, 50, 0, 255]);
        canvas.line(Vec2::new(0.5, 3.5), Vec2::new(3.5, 3.5), [9, 9, 9, 255]);
        assert!(canvas.pixels[12..16].iter().all(|p| *p == [9, 9, 9, 255]));
        canvas.fill(IVec2::ZERO, IVec2::new(1, 0), [7, 7, 7, 255]);
        assert_eq!(canvas.pixels[0], [7, 7, 7, 255]);
        assert_eq!(canvas.pixels[1], [7, 7, 7, 255]);
        assert_eq!(canvas.bytes().len(), 64);
    }

    #[test]
    fn a_disc_fills_the_pixels_within_its_radius() {
        let mut canvas = Canvas {
            width: 5,
            height: 5,
            pixels: vec![[0, 0, 0, 255]; 25],
        };
        canvas.disc(Vec2::splat(2.5), 1.2, [9, 9, 9, 255]);
        let filled: Vec<usize> = (0..25).filter(|&i| canvas.pixels[i][0] == 9).collect();
        assert_eq!(
            filled,
            [7, 11, 12, 13, 17],
            "the middle and its four neighbours"
        );
    }
}
