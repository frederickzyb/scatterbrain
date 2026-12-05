//! Soft halos for the intro. The software renderer cannot blur, so each
//! card's title and frame are drawn once in the topic colour, blurred here
//! with a real Gaussian and handed back as images that sit behind the sharp
//! text and outline. The buffers are dropped again when the intro ends.

use crate::TopicWindow;
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

const TITLE_SIGMA: f32 = 3.0;
const BORDER_SIGMA: f32 = 4.0;
// small enough that the head halo stays inside the 8 px window margin
const HEAD_SIGMA: f32 = 2.5;

/// Render and blur the three halos of one card and store them on the window.
pub fn prepare(w: &TopicWindow) {
    let accent = w.get_accent();
    let rgb = (accent.red(), accent.green(), accent.blue());
    if let Some(src) = snapshot(w, 1) {
        w.set_title_halo(halo(&src, TITLE_SIGMA, 0.9, rgb));
    }
    if let Some(src) = snapshot(w, 2) {
        w.set_border_halo(halo(&src, BORDER_SIGMA, 0.85, rgb));
    }
    let n = 32usize;
    let disc: Vec<f32> = (0..n * n)
        .map(|i| {
            let (x, y) = ((i % n) as f32 - 15.5, (i / n) as f32 - 15.5);
            if x * x + y * y <= 4.0 {
                1.0
            } else {
                0.0
            }
        })
        .collect();
    let white = (128 + rgb.0 / 2, 128 + rgb.1 / 2, 128 + rgb.2 / 2);
    w.set_head_halo(image(blur(disc, n, n, HEAD_SIGMA), n, n, 1.0, white, false));
}

/// Drop the halo images so memory returns to the idle level.
pub fn release(w: &TopicWindow) {
    w.set_title_halo(Image::default());
    w.set_border_halo(Image::default());
    w.set_head_halo(Image::default());
}

// `mode` 1 draws only the title, 2 only the outline, both in the accent colour.
fn snapshot(w: &TopicWindow, mode: i32) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    w.set_glow_source(mode);
    let shot = w.window().take_snapshot();
    w.set_glow_source(0);
    // the snapshot rendered a different scene, so the next frame must be full
    if let Some(a) = crate::platform::adapter_of(w.window()) {
        a.repaint_all();
    }
    shot.ok()
}

fn halo(src: &SharedPixelBuffer<Rgba8Pixel>, sigma: f32, peak: f32, rgb: (u8, u8, u8)) -> Image {
    let (w, h) = (src.width() as usize, src.height() as usize);
    let mask: Vec<f32> = src.as_slice().iter().map(|p| p.a as f32 / 255.0).collect();
    image(blur(mask, w, h, sigma), w, h, peak, rgb, true)
}

/// Separable Gaussian blur of a coverage mask, kernel cut at three sigma.
fn blur(mask: Vec<f32>, w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let r = (sigma * 3.0).ceil() as usize;
    let kernel: Vec<f32> = (0..=2 * r)
        .map(|i| {
            let d = i as f32 - r as f32;
            (-d * d / (2.0 * sigma * sigma)).exp()
        })
        .collect();
    let sum: f32 = kernel.iter().sum();
    let kernel: Vec<f32> = kernel.iter().map(|k| k / sum).collect();
    let pass = |src: &[f32], stride_x: usize, stride_y: usize, nx: usize, ny: usize| {
        let mut out = vec![0.0; src.len()];
        for y in 0..ny {
            for x in 0..nx {
                let mut acc = 0.0;
                for (i, k) in kernel.iter().enumerate() {
                    let sx = x as isize + i as isize - r as isize;
                    if sx >= 0 && (sx as usize) < nx {
                        acc += k * src[sx as usize * stride_x + y * stride_y];
                    }
                }
                out[x * stride_x + y * stride_y] = acc;
            }
        }
        out
    };
    let horizontal = pass(&mask, 1, w, w, h);
    pass(&horizontal, w, 1, h, w)
}

// Scales the blurred mask so its brightest point reaches `peak`, tints it and
// writes premultiplied pixels. With `taper` the alpha fades to zero over the
// outer six pixels of the buffer.
// shortcut: the 8 px window margin is narrower than the border blur, the taper
// hides that; widen the margin if the halo should ever extend further.
fn image(mask: Vec<f32>, w: usize, h: usize, peak: f32, rgb: (u8, u8, u8), taper: bool) -> Image {
    let max = mask.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w as u32, h as u32);
    for (i, (px, m)) in buf.make_mut_slice().iter_mut().zip(&mask).enumerate() {
        let (x, y) = ((i % w) as f32, (i / w) as f32);
        let edge = x.min(y).min(w as f32 - 1.0 - x).min(h as f32 - 1.0 - y);
        let fade = if taper {
            let t = (edge / 6.0).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        } else {
            1.0
        };
        let a = (m / max * peak * fade).clamp(0.0, 1.0);
        *px = Rgba8Pixel {
            r: (rgb.0 as f32 * a).round() as u8,
            g: (rgb.1 as f32 * a).round() as u8,
            b: (rgb.2 as f32 * a).round() as u8,
            a: (a * 255.0).round() as u8,
        };
    }
    Image::from_rgba8_premultiplied(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_keeps_coverage_and_spreads_it() {
        let mut mask = vec![0.0; 21 * 21];
        mask[10 * 21 + 10] = 1.0;
        let out = blur(mask, 21, 21, 2.0);
        let sum: f32 = out.iter().sum();
        assert!((sum - 1.0).abs() < 1e-3, "sum {sum}");
        assert!(out[10 * 21 + 10] < 0.05);
        assert!(out[10 * 21 + 13] > out[10 * 21 + 16]);
        assert!(out[10 * 21 + 16] > 0.0);
    }
}
