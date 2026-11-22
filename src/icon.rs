//! The app icon (title bars, taskbar, Alt+Tab), drawn in code so there is no image file to
//! ship: a slide on a stand, on a rounded square in the app's blue. The Windows .exe icon
//! (Explorer) comes with packaging (step 51).

use winit::window::Icon;

/// Edge length of the window icon in pixels.
pub const SIZE: u32 = 64;

/// The window icon (`None` only if winit refuses the pixels, which it doesn't).
pub fn window_icon() -> Option<Icon> {
    Icon::from_rgba(rgba(SIZE), SIZE, SIZE).ok()
}

/// The icon as RGBA pixels, `size` × `size`, smoothed by 4 × 4 samples per pixel.
pub fn rgba(size: u32) -> Vec<u8> {
    const SAMPLES: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // Premultiplied sum of the samples.
            let mut sum = [0.0_f32; 4];
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let u = (x as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    if let Some([r, g, b]) = colour_at(u, v) {
                        sum[0] += r;
                        sum[1] += g;
                        sum[2] += b;
                        sum[3] += 1.0;
                    }
                }
            }
            let coverage = sum[3];
            if coverage == 0.0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let channel = |c: f32| (c / coverage * 255.0).round() as u8;
                let alpha = (coverage / (SAMPLES * SAMPLES) as f32 * 255.0).round() as u8;
                out.extend_from_slice(&[channel(sum[0]), channel(sum[1]), channel(sum[2]), alpha]);
            }
        }
    }
    out
}

const BLUE: [f32; 3] = [0x2d as f32 / 255.0, 0x6a as f32 / 255.0, 0xa8 as f32 / 255.0];
const LIGHT_BLUE: [f32; 3] = [0x40 as f32 / 255.0, 0x8c as f32 / 255.0, 0xd9 as f32 / 255.0];
const WHITE: [f32; 3] = [1.0, 1.0, 1.0];
const GREY: [f32; 3] = [0.74, 0.78, 0.83];

/// The colour at `(u, v)` (0..1 across and down), `None` outside the icon.
fn colour_at(u: f32, v: f32) -> Option<[f32; 3]> {
    let inside = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| rounded(u, v, (x0, y0, x1, y1), r);
    if !inside(0.03, 0.03, 0.97, 0.97, 0.2) {
        return None;
    }
    if inside(0.15, 0.18, 0.85, 0.62, 0.04) {
        // The slide: a title and two lines of text.
        return Some(if inside(0.23, 0.26, 0.60, 0.34, 0.03) {
            LIGHT_BLUE
        } else if inside(0.23, 0.41, 0.77, 0.45, 0.02) || inside(0.23, 0.50, 0.66, 0.54, 0.02) {
            GREY
        } else {
            WHITE
        });
    }
    // The stand: a post and a foot.
    if inside(0.465, 0.6, 0.535, 0.8, 0.0) || inside(0.33, 0.77, 0.67, 0.83, 0.03) {
        return Some(WHITE);
    }
    Some(BLUE)
}

/// Whether `(u, v)` is inside the rectangle `(x0, y0, x1, y1)` with corner radius `r`.
fn rounded(u: f32, v: f32, (x0, y0, x1, y1): (f32, f32, f32, f32), r: f32) -> bool {
    if u < x0 || u > x1 || v < y0 || v > y1 {
        return false;
    }
    let dx = (x0 + r - u).max(u - (x1 - r)).max(0.0);
    let dy = (y0 + r - v).max(v - (y1 - r)).max(0.0);
    dx * dx + dy * dy <= r * r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_pixels() {
        let px = rgba(SIZE);
        assert_eq!(px.len(), (SIZE * SIZE * 4) as usize);
        let at = |x: u32, y: u32| {
            let i = ((y * SIZE + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!(at(0, 0)[3], 0, "corner transparent");
        assert_eq!(at(SIZE / 2, SIZE * 20 / 100), [255, 255, 255, 255], "slide white");
        assert_eq!(at(4, SIZE / 2), [0x2d, 0x6a, 0xa8, 255], "blue background");
        assert!(window_icon().is_some());
    }
}
