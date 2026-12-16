//! The boot sequence conductor. Windows appear one after another, then each
//! card traces its border and lights its title, strictly in order, and at
//! the end everything dims together. Timings scale with the speed setting.

use crate::TopicWindow;
use slint::{ComponentHandle, Timer, TimerMode, Weak};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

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

/// Ask `ready` every `every` until it agrees, then go on.
fn when(
    mut ready: impl FnMut() -> bool + 'static,
    every: Duration,
    then: impl FnOnce() + 'static,
) {
    if ready() {
        then()
    } else {
        after(every, move || when(ready, every, then));
    }
}

/// How long a login start waits at most, for the desktop and again for calm.
const PATIENCE: Duration = Duration::from_secs(60);
const PROBE: Duration = Duration::from_millis(500);

/// Right after a login there may be no desktop to draw on yet.
pub fn when_desktop_ready(then: impl FnOnce() + 'static) {
    let start = Instant::now();
    when(
        move || crate::win::desktop_ready() || start.elapsed() > PATIENCE,
        Duration::from_millis(100),
        then,
    );
}

/// Wait until the PC has been calm for three seconds in a row.
pub fn when_settled(then: impl FnOnce() + 'static) {
    let start = Instant::now();
    let (mut asked, mut cpu, mut row) = (start, crate::win::cpu_times(), 0);
    when(
        move || {
            let late = asked.elapsed().saturating_sub(PROBE);
            let now = crate::win::cpu_times();
            let (idle, total) = (now.0 - cpu.0, now.1 - cpu.1);
            (asked, cpu) = (Instant::now(), now);
            row = if calm(idle, total, late) { row + 1 } else { 0 };
            crate::trace(|| format!("settling idle={idle} of {total} late={late:?} row={row}"));
            row >= 6 || start.elapsed() > PATIENCE
        },
        PROBE,
        then,
    );
}

// Mostly idle, and quick enough to answer a timer on time.
fn calm(idle: u64, total: u64, late: Duration) -> bool {
    total > 0 && idle * 10 >= total * 6 && late < Duration::from_millis(100)
}

/// Fade and rise the windows in, 60 ms apart, then go on with `then`.
pub fn appear(windows: &[Weak<TopicWindow>], t: Timing, then: impl FnOnce() + 'static) {
    crate::platform::steady(true);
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
    after(total, move || {
        crate::platform::steady(false);
        then();
    });
}

/// Border trace then title glow, one window at a time, then a shared dim.
/// The halos are blurred on worker threads first; the trace starts when
/// every card has them.
pub fn light_up(windows: Vec<Weak<TopicWindow>>, t: Timing, on_done: impl FnOnce() + 'static) {
    crate::platform::steady(true);
    let on_done = move || {
        crate::platform::steady(false);
        on_done();
    };
    let alive: Vec<TopicWindow> = windows.iter().filter_map(|w| w.upgrade()).collect();
    for w in &alive {
        w.set_dimming(true);
        w.set_trace(0.0);
        w.set_glow(0.0);
        w.set_title_glow(0.0);
        w.set_dimming(false);
    }
    let waiting = Rc::new(Cell::new(alive.len()));
    let start: Box<dyn FnOnce()> = Box::new(move || step(windows, 0, t, Box::new(on_done)));
    if alive.is_empty() {
        return start();
    }
    let start = Rc::new(RefCell::new(Some(start)));
    for w in &alive {
        let (waiting, start) = (waiting.clone(), start.clone());
        crate::glow::prepare(w, crate::glow::ALL, move || {
            waiting.set(waiting.get() - 1);
            if waiting.get() == 0 {
                if let Some(go) = start.borrow_mut().take() {
                    go();
                }
            }
        });
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calm_needs_idle_cores_and_timers_on_time() {
        let ms = Duration::from_millis;
        assert!(calm(70, 100, ms(5)));
        assert!(!calm(40, 100, ms(5)), "busy");
        assert!(!calm(95, 100, ms(300)), "idle but stalling");
        assert!(!calm(0, 0, ms(0)), "nothing measured yet");
    }
}
