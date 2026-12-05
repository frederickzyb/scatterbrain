//! Soft halos for the intro and the completion reward. The software renderer
//! cannot blur, so each card's title and frame are drawn once in the topic
//! colour, blurred with a real Gaussian on a worker thread and handed back as
//! images that sit behind the sharp text and outline. The window-sized buffers
//! are dropped again when the effect ends; the small item ring stays.

use crate::TopicWindow;
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;
use std::collections::HashMap;

const TITLE_SIGMA: f32 = 3.0;
const BORDER_SIGMA: f32 = 4.0;
const HEAD_SIGMA: f32 = 2.5;
const ITEM_SIGMA: f32 = 3.0;
/// Transparent pixels kept around the item ring image.
pub const ITEM_PAD: usize = 12;

#[derive(Clone, Copy)]
pub struct Parts {
    pub title: bool,
    pub border: bool,
    pub head: bool,
}

pub const ALL: Parts = Parts {
    title: true,
    border: true,
    head: true,
};
pub const BORDER: Parts = Parts {
    title: false,
    border: true,
    head: false,
};

thread_local! {
    static PENDING: RefCell<HashMap<u64, Box<dyn FnOnce()>>> = RefCell::new(HashMap::new());
    static NEXT: RefCell<u64> = const { RefCell::new(0) };
}

struct Mask {
    data: Vec<f32>,
    w: usize,
    h: usize,
}

/// Render the requested halos of one card, blur them off the UI thread, store
/// them on the window and then run `then` on the UI thread.
pub fn prepare(w: &TopicWindow, parts: Parts, then: impl FnOnce() + 'static) {
    let accent = w.get_accent();
    let rgb = (accent.red(), accent.green(), accent.blue());
    let title = parts.title.then(|| snapshot(w, 1)).flatten();
    let border = parts.border.then(|| snapshot(w, 2)).flatten();
    let token = NEXT.with(|n| {
        let mut n = n.borrow_mut();
        *n += 1;
        *n
    });
    PENDING.with(|p| p.borrow_mut().insert(token, Box::new(then)));
    let weak = w.as_weak();
    std::thread::spawn(move || {
        let title = title.map(|m| halo(m, TITLE_SIGMA, 0.9, rgb));
        let border = border.map(|m| halo(m, BORDER_SIGMA, 0.85, rgb));
        let head = parts.head.then(|| head_halo(rgb));
        weak.upgrade_in_event_loop(move |w| {
            if let Some(i) = title {
                w.set_title_halo(Image::from_rgba8_premultiplied(i));
            }
            if let Some(i) = border {
                w.set_border_halo(Image::from_rgba8_premultiplied(i));
            }
            if let Some(i) = head {
                w.set_head_halo(Image::from_rgba8_premultiplied(i));
            }
            if let Some(then) = PENDING.with(|p| p.borrow_mut().remove(&token)) {
                then();
            }
        })
        .ok();
    });
}

/// Drop the window-sized halo images so memory returns to the idle level.
pub fn release(w: &TopicWindow) {
    w.set_title_halo(Image::default());
    w.set_border_halo(Image::default());
    w.set_head_halo(Image::default());
}

/// The soft ring an item shows while it is dragged: a blurred rounded
/// rectangle outline of the item's size, tinted in the topic colour.
pub fn item_ring(w: &TopicWindow, width: usize, height: usize) {
    let accent = w.get_accent();
    let rgb = (accent.red(), accent.green(), accent.blue());
    let (bw, bh) = (width + 2 * ITEM_PAD, height + 2 * ITEM_PAD);
    let r = 4.0f32;
    let (cx, cy) = (bw as f32 / 2.0, bh as f32 / 2.0);
    let (hx, hy) = (width as f32 / 2.0 - r, height as f32 / 2.0 - r);
    let data = (0..bw * bh)
        .map(|i| {
            let (x, y) = ((i % bw) as f32 + 0.5, (i / bw) as f32 + 0.5);
            // distance to the rounded rectangle outline, one pixel wide ring
            let (dx, dy) = (
                ((x - cx).abs() - hx).max(0.0),
                ((y - cy).abs() - hy).max(0.0),
            );
            let d = (dx * dx + dy * dy).sqrt() - r;
            if d.abs() < 1.0 {
                1.0
            } else {
                0.0
            }
        })
        .collect();
    let m = Mask {
        data,
        w: bw,
        h: bh,
    };
    w.set_item_halo(Image::from_rgba8_premultiplied(halo(m, ITEM_SIGMA, 0.8, rgb)));
}

fn head_halo(rgb: (u8, u8, u8)) -> SharedPixelBuffer<Rgba8Pixel> {
    let n = 32usize;
    let data = (0..n * n)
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
    halo(Mask { data, w: n, h: n }, HEAD_SIGMA, 1.0, white)
}

// `mode` 1 draws only the title, 2 only the outline, both in the accent colour.
fn snapshot(w: &TopicWindow, mode: i32) -> Option<Mask> {
    w.set_glow_source(mode);
    let shot = w.window().take_snapshot();
    w.set_glow_source(0);
    // the snapshot rendered a different scene, so the next frame must be full
    if let Some(a) = crate::platform::adapter_of(w.window()) {
        a.repaint_all();
    }
    let shot = shot.ok()?;
    Some(Mask {
        data: shot.as_slice().iter().map(|p| p.a as f32 / 255.0).collect(),
        w: shot.width() as usize,
        h: shot.height() as usize,
    })
}

fn halo(m: Mask, sigma: f32, peak: f32, rgb: (u8, u8, u8)) -> SharedPixelBuffer<Rgba8Pixel> {
    let (w, h) = (m.w, m.h);
    pixels(blur(m.data, w, h, sigma), w, h, peak, rgb)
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
// writes premultiplied pixels.
fn pixels(
    mask: Vec<f32>,
    w: usize,
    h: usize,
    peak: f32,
    rgb: (u8, u8, u8),
) -> SharedPixelBuffer<Rgba8Pixel> {
    let max = mask.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w as u32, h as u32);
    for (px, m) in buf.make_mut_slice().iter_mut().zip(&mask) {
        let a = (m / max * peak).clamp(0.0, 1.0);
        *px = Rgba8Pixel {
            r: (rgb.0 as f32 * a).round() as u8,
            g: (rgb.1 as f32 * a).round() as u8,
            b: (rgb.2 as f32 * a).round() as u8,
            a: (a * 255.0).round() as u8,
        };
    }
    buf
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
