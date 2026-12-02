//! Redpoint's logo, drawn from the same shapes as assets/icon.svg: four keys and the red TrackPoint nub.

use super::canvas::{Canvas, Rect};

const BACK: u32 = 0x101010;
const KEY: u32 = 0x2c2c2c;
const RED: u32 = 0xe1251b;

/// The logo at `size` pixels square, as 0xRRGGBB with a separate alpha for the rounded corners.
pub fn draw(size: usize) -> (Vec<u32>, Vec<u8>) {
    let mut px = vec![0u32; size * size];
    let k = size as f32 / 64.0;
    let s = |n: f32| (n * k).round() as i32;
    {
        let mut c = Canvas::new(&mut px, size, size);
        c.round(Rect::new(0, 0, size as i32, size as i32), s(15.0), BACK, 255);
        for (x, y) in [(8.0, 8.0), (35.0, 8.0), (8.0, 35.0), (35.0, 35.0)] {
            c.round(Rect::new(s(x), s(y), s(21.0), s(21.0)), s(4.5), KEY, 255);
        }
        c.dot(32.0 * k, 32.0 * k, 7.5 * k, BACK, 255);
        c.dot(32.0 * k, 32.0 * k, 5.5 * k, RED, 255);
    }
    // The corners are see-through: draw the background's shape again into an alpha mask.
    let mut mask = vec![0u32; size * size];
    Canvas::new(&mut mask, size, size).round(Rect::new(0, 0, size as i32, size as i32), s(15.0), 0xffffff, 255);
    (px, mask.iter().map(|m| (m & 0xff) as u8).collect())
}

/// RGBA bytes, for the window icon.
pub fn rgba(size: usize) -> Vec<u8> {
    let (px, alpha) = draw(size);
    px.iter().zip(alpha).flat_map(|(p, a)| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, a]).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn corners_are_clear_and_the_nub_is_red() {
        let (px, alpha) = super::draw(64);
        assert_eq!(alpha[0], 0, "rounded corner");
        assert_eq!(alpha[32 * 64 + 32], 255);
        assert_eq!(px[32 * 64 + 32], super::RED);
        assert_eq!(super::rgba(16).len(), 16 * 16 * 4);
    }
}
