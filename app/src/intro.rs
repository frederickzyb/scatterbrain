//! The boot sequence conductor. Windows appear one after another, then each
//! card traces its border and lights its title, strictly in order, and at
//! the end everything dims together. Timings scale with the speed setting.

use crate::TopicWindow;
use slint::{ComponentHandle, Timer, TimerMode, Weak};
use std::time::Duration;

#[derive(Clone, Copy)]
pub struct Timing {
    pub speed: f32,
    pub reduce_motion: bool,
}

impl Timing {
    fn d(&self, base_ms: u64) -> Duration {
        if self.reduce_motion {
            Duration::from_millis(120)
        } else {
            Duration::from_millis((base_ms as f32 / self.speed.max(0.05)) as u64)
        }
    }
}

fn after(d: Duration, f: impl FnOnce() + 'static) {
    Timer::single_shot(d, f);
}

/// Fade and rise the windows in, 60 ms apart, then run the light-up.
pub fn boot(windows: Vec<Weak<TopicWindow>>, t: Timing, on_done: impl FnOnce() + 'static) {
    let gap = t.d(60);
    for (i, w) in windows.iter().enumerate() {
        let w = w.clone();
        after(gap * i as u32, move || {
            if let Some(w) = w.upgrade() {
                w.set_shown(true);
            }
        });
    }
    let total = gap * windows.len() as u32 + t.d(220);
    after(total, move || light_up(windows, t, on_done));
}

/// Border trace then title glow, one window at a time, then a shared dim.
pub fn light_up(windows: Vec<Weak<TopicWindow>>, t: Timing, on_done: impl FnOnce() + 'static) {
    for w in windows.iter().filter_map(|w| w.upgrade()) {
        w.set_dimming(true);
        w.set_trace(0.0);
        w.set_glow(0.0);
        w.set_title_glow(0.0);
        w.set_dimming(false);
        crate::glow::prepare(&w);
    }
    step(windows, 0, t, Box::new(on_done));
}

fn step(windows: Vec<Weak<TopicWindow>>, i: usize, t: Timing, on_done: Box<dyn FnOnce()>) {
    let Some(w) = windows.get(i).and_then(|w| w.upgrade()) else {
        if i < windows.len() {
            return step(windows, i + 1, t, on_done);
        }
        return finale(windows, t, on_done);
    };
    w.set_glow(1.0);
    w.set_trace(1.0);
    let weak = w.as_weak();
    after(t.d(550), move || {
        if let Some(w) = weak.upgrade() {
            w.set_title_glow(1.0);
        }
        after(t.d(200), move || step(windows, i + 1, t, on_done));
    });
}

fn finale(windows: Vec<Weak<TopicWindow>>, t: Timing, on_done: Box<dyn FnOnce()>) {
    after(t.d(300), move || {
        for w in windows.iter().filter_map(|w| w.upgrade()) {
            w.set_dimming(true);
            w.set_glow(0.0);
            w.set_title_glow(0.0);
        }
        after(t.d(600) + Duration::from_millis(20), move || {
            for w in windows.iter().filter_map(|w| w.upgrade()) {
                w.set_dimming(false);
                w.set_trace(0.0);
                crate::glow::release(&w);
            }
            on_done();
        });
    });
}

/// Once a minute, so relative times such as "2 days ago" stay honest.
pub fn minute_timer(f: impl FnMut() + 'static) -> Timer {
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_secs(60), f);
    timer
}
