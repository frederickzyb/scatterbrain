#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dialogs;
mod glow;
mod intro;
mod platform;
mod snap;
mod sound;
mod text;
mod tray;
mod update;
mod win;

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use platform::{AppEvent, WindowKind, WindowSpec, ZMode};
use scatterbrain_core::{self as sb, Data, Position, Saver};
use slint::{ComponentHandle, Model, ModelRc, Timer, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, PostMessageW, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST,
};

slint::include_modules!();

/// Opt-in event trace for diagnosing input problems: create a file named
/// trace.on in the data folder and lines are appended to trace.txt beside it.
pub fn trace(line: impl FnOnce() -> String) {
    use std::sync::OnceLock;
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    let Some(p) = PATH.get_or_init(|| {
        let dir = data_dir();
        dir.join("trace.on").exists().then(|| dir.join("trace.txt"))
    }) else {
        return;
    };
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)
    {
        let _ = writeln!(f, "{}", line());
    }
}

pub const CARD_W: i32 = 280;
pub const CARD_H: i32 = 248;
pub const GAP: i32 = 8;
/// Transparent margin around the visible card, in logical px; topic.slint uses the same number.
pub const MARGIN: i32 = 24;

struct Drag {
    hwnd: HWND,
    cursor: (i32, i32),
    origin: (i32, i32),
}

struct Undo {
    topic: u64,
    item: u64,
    done: u64,
    index: usize,
}

fn item_data(i: &sb::Item) -> ItemData {
    ItemData {
        id: i.id as i32,
        text: i.text.as_str().into(),
        detail: i.detail.as_str().into(),
        repeat: i.repeat as i32,
    }
}

struct App {
    data: Data,
    saver: Saver,
    dir: PathBuf,
    path: PathBuf,
    windows: HashMap<u64, TopicWindow>,
    settings: Option<SettingsWindow>,
    week: Option<WeekWindow>,
    tray: Option<tray::Tray>,
    hotkeys: Option<GlobalHotKeyManager>,
    hotkey: Option<HotKey>,
    hotkey_status: String,
    drag_armed: bool,
    drag: Option<Drag>,
    undo: Option<Undo>,
    undo_timer: Timer,
    raised: bool,
    desktop_raised: bool,
    dark: bool,
    import_candidate: Option<Data>,
    intro_playing: bool,
    // the light-up of a login start is still waiting for a calm moment
    intro_waiting: bool,
    // the day the cards show, to notice midnight
    day: i32,
    combo: u32,
    combo_at: Instant,
    streak: u32,
    note: usize,
    // each topic's chord tones until the next quiet spell
    chords: HashMap<u64, Vec<f32>>,
    key: u32,
    chord_base: usize,
    /// Counts rewards so a halo release only runs for the latest one.
    reward_gen: u64,
    rng: u64,
}

type Shared = Rc<RefCell<App>>;

impl App {
    fn save(&self) {
        self.saver.schedule(self.data.clone());
    }

    fn scale(&self) -> f32 {
        self.data.settings.scale as f32 / 100.0 * win::system_scale()
    }

    fn card_size(&self) -> (i32, i32) {
        let s = self.scale();
        ((CARD_W as f32 * s) as i32, (CARD_H as f32 * s) as i32)
    }

    /// The visible card inside the window: inset from the window edge, width, height.
    fn card_box(&self) -> (i32, i32, i32) {
        let (w, h) = self.card_size();
        let i = (MARGIN as f32 * self.scale()) as i32;
        (i, w - 2 * i, h - 2 * i)
    }

    /// Height of the card of `t`: its slot, or more when repeating steps make
    /// the list longer. 117 is everything around the rows in topic.slint.
    fn card_height(&self, t: &sb::Topic) -> i32 {
        let rows = t.due_items(self.day).count() as i32;
        self.card_box()
            .2
            .max(((117 + 24 * rows) as f32 * self.scale()) as i32)
    }

    /// Move every window to its stored position, adjusted to the monitors that
    /// are there and to cards that need more room. The stored position stays,
    /// so cards return to it when the reason has gone.
    fn place(&self) {
        if self.drag.is_some() {
            return;
        }
        let areas = win::work_areas();
        let (ins, cw, ch) = self.card_box();
        let (mut windows, mut slots, mut heights) = (Vec::new(), Vec::new(), Vec::new());
        for t in self.data.active_topics() {
            let (Some(p), Some(w)) = (t.position, self.windows.get(&t.id)) else {
                continue;
            };
            let (left, top) = snap::keep_visible(p.x + ins, p.y + ins, cw, ch, &areas);
            windows.push(w);
            slots.push(win::Rect {
                left,
                top,
                right: left + cw,
                bottom: top + ch,
            });
            heights.push(self.card_height(t));
        }
        let tops = snap::make_room(&slots, &heights, &areas, GAP);
        for ((w, slot), top) in windows.iter().zip(&slots).zip(tops) {
            let corner = slint::PhysicalPosition::new(slot.left - ins, top - ins);
            w.window()
                .set_position(slint::WindowPosition::Physical(corner));
        }
    }

    // xorshift, plenty for particle variation
    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    fn topic_of_hwnd(&self, hwnd: HWND) -> Option<u64> {
        self.windows
            .iter()
            .find(|(_, w)| platform::adapter_of(w.window()).is_some_and(|a| a.hwnd() == hwnd))
            .map(|(id, _)| *id)
    }

    fn topic_hwnds(&self) -> Vec<HWND> {
        self.windows
            .values()
            .filter_map(|w| platform::adapter_of(w.window()))
            .map(|a| a.hwnd())
            .collect()
    }

    fn effective_dark(&self) -> bool {
        match self.data.settings.theme {
            sb::Theme::System => !win::system_is_light(),
            sb::Theme::Light => false,
            sb::Theme::Dark => true,
        }
    }

    fn timing(&self) -> intro::Timing {
        intro::Timing {
            speed: self.data.settings.speed,
            reduce_motion: self.data.settings.reduce_motion || !win::system_animations_enabled(),
        }
    }

    fn apply_theme_to(&self, theme: Theme<'_>) {
        let s = &self.data.settings;
        theme.set_dark(self.dark);
        theme.set_opacity(s.opacity as f32 / 100.0);
        theme.set_scale(s.scale as f32 / 100.0);
        theme.set_speed(s.speed);
        theme.set_reduce_motion(s.reduce_motion || !win::system_animations_enabled());
        theme.set_celebration(match s.celebration {
            sb::Celebration::Minimal => 0,
            sb::Celebration::Normal => 1,
            sb::Celebration::Lively => 2,
        });
        theme.set_font(
            match s.font {
                sb::Font::Segoe => "Segoe UI Variable Text",
                sb::Font::Atkinson => "Atkinson Hyperlegible",
            }
            .into(),
        );
    }

    /// Push theme, scale, layer and lock to every open window.
    fn apply_settings(&mut self) {
        self.dark = self.effective_dark();
        for w in self.windows.values() {
            self.apply_theme_to(w.global::<Theme>());
            w.set_locked(self.data.settings.lock_positions);
        }
        if let Some(s) = &self.settings {
            self.apply_theme_to(s.global::<Theme>());
            if let Some(a) = platform::adapter_of(s.window()) {
                win::set_dark_title_bar(a.hwnd(), self.dark);
            }
        }
        if let Some(wk) = &self.week {
            self.apply_theme_to(wk.global::<Theme>());
            if let Some(a) = platform::adapter_of(wk.window()) {
                win::set_dark_title_bar(a.hwnd(), self.dark);
            }
        }
        if let Some(t) = &self.tray {
            t.set_lock(self.data.settings.lock_positions);
            t.set_autostart(self.data.settings.autostart);
        }
        self.apply_layer();
    }

    /// The card windows, the lowest on the screen first. Stacked in this order
    /// a card that opens an editor or a detail covers the one below it and is
    /// never covered by it.
    fn cards_from_below(&self) -> Vec<Rc<platform::Win32Window>> {
        let mut cards: Vec<_> = self
            .data
            .active_topics()
            .filter_map(|t| platform::adapter_of(self.windows.get(&t.id)?.window()))
            .collect();
        cards.sort_by_key(|a| std::cmp::Reverse(a.outer_rect().top));
        cards
    }

    /// On desktop: pinned to the bottom of the z-order, or just above the
    /// desktop while "Show desktop" has raised it. On top: topmost.
    fn apply_layer(&self) {
        if self.raised {
            return;
        }
        let bottom = self.data.settings.layer == sb::Layer::Desktop;
        let mut cards = self.cards_from_below();
        if bottom && !self.desktop_raised {
            // each one goes below the others, so the highest card is set first
            cards.reverse();
        }
        for a in cards {
            if bottom {
                a.z_mode.set(ZMode::Free);
                a.set_z(HWND_NOTOPMOST);
                if self.desktop_raised {
                    a.set_z(HWND_TOP);
                } else {
                    a.set_z(HWND_BOTTOM);
                    a.z_mode.set(ZMode::Pinned);
                }
            } else {
                a.z_mode.set(ZMode::Free);
                a.set_z(HWND_TOPMOST);
            }
        }
    }

    fn bind_topic(&self, id: u64) {
        let (Some(w), Ok(t)) = (self.windows.get(&id), self.data.topic(id)) else {
            return;
        };
        w.set_topic_title(t.title.as_str().into());
        w.set_accent(colour(&t.colour));
        let items: Vec<ItemData> = t.due_items(self.day).map(item_data).collect();
        w.set_items(ModelRc::new(VecModel::from(items)));
        w.set_full(t.is_full());
        w.set_note(t.note.as_str().into());
        glow::item_ring(w, (CARD_W - 2 * MARGIN - 28) as usize, 24);
        self.bind_last(id);
        self.place();
    }

    /// After midnight: list the repeating steps that have come due. They are
    /// inserted into the rows already there, so an edit in progress survives.
    fn new_day(&mut self) {
        let today = win::today();
        if today == self.day {
            return;
        }
        self.day = today;
        for (id, w) in &self.windows {
            let Ok(t) = self.data.topic(*id) else {
                continue;
            };
            let rows = w.get_items();
            let Some(rows) = rows.as_any().downcast_ref::<VecModel<ItemData>>() else {
                continue;
            };
            // only a clock set back takes rows away
            if rows
                .iter()
                .any(|r| t.due_items(today).all(|i| i.id as i32 != r.id))
            {
                self.bind_topic(*id);
                continue;
            }
            for (n, i) in t.due_items(today).enumerate() {
                if rows.row_data(n).is_none_or(|r| r.id != i.id as i32) {
                    rows.insert(n, item_data(i));
                }
            }
        }
        trace(|| format!("new day {today}"));
        self.place();
    }

    fn bind_last(&self, id: u64) {
        let (Some(w), Ok(t)) = (self.windows.get(&id), self.data.topic(id)) else {
            return;
        };
        let now = sb::now_ms();
        let max = if self.undo.as_ref().is_some_and(|u| u.topic == id) {
            12
        } else {
            22
        };
        w.set_last_line(
            t.last_done()
                .map(|d| text::last_line(&d.text, now - d.completed, max))
                .unwrap_or_default()
                .into(),
        );
    }

    fn refresh_times(&self) {
        for id in self.windows.keys() {
            self.bind_last(*id);
        }
        self.bind_week();
    }

    fn bind_week(&self) {
        let Some(wk) = &self.week else {
            return;
        };
        let now = sb::now_ms();
        let groups: Vec<WeekGroup> = self
            .data
            .done_this_week(now)
            .into_iter()
            .map(|(t, done)| WeekGroup {
                title: t.title.as_str().into(),
                colour: colour(&t.colour),
                count: done.len() as i32,
                entries: ModelRc::new(VecModel::from(
                    done.iter()
                        .map(|d| WeekEntry {
                            text: d.text.as_str().into(),
                            when: text::relative(now - d.completed).into(),
                        })
                        .collect::<Vec<_>>(),
                )),
            })
            .collect();
        wk.set_groups(ModelRc::new(VecModel::from(groups)));
    }

    fn bind_settings(&self) {
        let Some(s) = &self.settings else {
            return;
        };
        let st = &self.data.settings;
        let rows: Vec<TopicRow> = self
            .data
            .topics
            .iter()
            .map(|t| TopicRow {
                id: t.id as i32,
                title: t.title.as_str().into(),
                colour: colour(&t.colour),
                colour_hex: t.colour.as_str().into(),
                archived: t.archived,
            })
            .collect();
        s.set_topics(ModelRc::new(VecModel::from(rows)));
        s.set_palette(ModelRc::new(VecModel::from(
            sb::PALETTE
                .iter()
                .map(|h| PaletteEntry {
                    hex: (*h).into(),
                    colour: colour(h),
                })
                .collect::<Vec<_>>(),
        )));
        s.set_theme_index(match st.theme {
            sb::Theme::System => 0,
            sb::Theme::Light => 1,
            sb::Theme::Dark => 2,
        });
        s.set_opacity_value(st.opacity as f32);
        s.set_scale_index(match st.scale {
            90 => 0,
            115 => 2,
            130 => 3,
            _ => 1,
        });
        s.set_font_index(match st.font {
            sb::Font::Segoe => 0,
            sb::Font::Atkinson => 1,
        });
        s.set_layer_index(match st.layer {
            sb::Layer::Desktop => 0,
            sb::Layer::Top => 1,
        });
        s.set_lock(st.lock_positions);
        s.set_speed(st.speed);
        s.set_reduce(st.reduce_motion);
        s.set_celebration_index(match st.celebration {
            sb::Celebration::Minimal => 0,
            sb::Celebration::Normal => 1,
            sb::Celebration::Lively => 2,
        });
        s.set_sound(st.sound);
        s.set_volume(st.volume as f32);
        s.set_autostart(st.autostart);
        s.set_hotkey(st.hotkey.as_str().into());
        s.set_hotkey_status(self.hotkey_status.as_str().into());
        s.set_data_path(self.path.display().to_string().into());
        s.set_version(env!("CARGO_PKG_VERSION").into());
    }

    fn register_hotkey(&mut self) {
        let Some(m) = &self.hotkeys else {
            return;
        };
        if let Some(old) = self.hotkey.take() {
            let _ = m.unregister(old);
        }
        let spec = self.data.settings.hotkey.clone();
        match spec.parse::<HotKey>() {
            Ok(hk) => match m.register(hk) {
                Ok(()) => {
                    self.hotkey = Some(hk);
                    self.hotkey_status.clear();
                }
                Err(e) => {
                    self.hotkey_status = format!(
                        "{spec} could not be registered ({e}). Another app may own it; the hotkey is off until you pick another."
                    );
                }
            },
            Err(e) => self.hotkey_status = format!("{spec} is not a valid hotkey ({e})."),
        }
    }

    /// Raise every card above everything while one of them has focus.
    fn raise_all(&mut self) {
        self.raised = true;
        let cards = self.cards_from_below();
        for a in &cards {
            a.z_mode.set(ZMode::Free);
            a.set_z(HWND_TOPMOST);
        }
        if let Some(a) = cards.last() {
            a.focus();
        }
    }

    fn maybe_lower(&mut self) {
        if !self.raised {
            return;
        }
        let fg = unsafe { GetForegroundWindow() };
        if self.topic_hwnds().contains(&fg) {
            return;
        }
        self.raised = false;
        self.apply_layer();
    }

    fn complete(&mut self, topic: u64, item: u64) {
        // just after midnight the cards may still show yesterday
        self.new_day();
        let index = self
            .data
            .topic(topic)
            .ok()
            .and_then(|t| t.items.iter().position(|i| i.id == item))
            .unwrap_or(0);
        let row = self.row_of(topic, item);
        if let Ok(done) = self
            .data
            .complete_item(topic, item, sb::now_ms(), win::today())
        {
            self.undo = Some(Undo {
                topic,
                item,
                done: done.id,
                index,
            });
            self.save();
            self.enter(topic, 1, row);
            self.bind_topic(topic);
            self.bind_week();
            if let Some(w) = self.windows.get(&topic) {
                w.set_undo_visible(true);
            }
        }
    }

    /// Where an item stands among the listed rows; stored ones that are not
    /// due are not counted.
    fn row_of(&self, topic: u64, item: u64) -> usize {
        self.data
            .topic(topic)
            .ok()
            .and_then(|t| t.due_items(self.day).position(|i| i.id == item))
            .unwrap_or(0)
    }

    // How the rows appear after the next rebind: 1 slides the rows from
    // `index` up, 2 slides the row at `index` in from the right.
    fn enter(&self, topic: u64, mode: i32, index: usize) {
        if let Some(w) = self.windows.get(&topic) {
            w.set_enter_from(index as i32);
            w.set_enter_mode(mode);
            let weak = w.as_weak();
            Timer::single_shot(Duration::from_millis(100), move || {
                if let Some(w) = weak.upgrade() {
                    w.set_enter_mode(0);
                }
            });
        }
    }

    /// The reward for a completed step: sound, particles and a card glow,
    /// scaled by the celebration level and by completions in quick succession.
    fn celebrate(&mut self, topic: u64, cleared: bool) {
        let now = Instant::now();
        let idle = now.duration_since(self.combo_at) >= Duration::from_secs(180);
        // after a quiet spell every card draws a fresh chord in a fresh key;
        // a few random numbers per completion, nothing runs in between
        if idle || self.chords.is_empty() {
            self.chords.clear();
            self.key = (self.rand() * 12.0) as u32 % 12;
            self.chord_base = (self.rand() * sound::DEGREE_COUNT as f32) as usize;
        }
        if !self.chords.contains_key(&topic) {
            let degree = self.chord_base + self.chords.len();
            self.chords
                .insert(topic, sound::chord_tones(self.key, degree));
        }
        self.combo = if !idle { (self.combo + 1).min(5) } else { 1 };
        self.combo_at = now;
        let s = self.data.settings.clone();
        let combo = (self.combo - 1) as f32;
        let lively = s.celebration == sb::Celebration::Lively;
        // one chord tone per completion, rising; a run of five or a cleared card rings the chord
        self.streak = if self.combo == 1 { 1 } else { self.streak + 1 };
        let chord = cleared || self.streak == 5;
        if chord {
            self.streak = 0;
            self.combo = 0;
        }
        if s.sound {
            let volume = s.volume as f32 / 100.0;
            let tones = &self.chords[&topic];
            if chord {
                sound::chord(tones, volume);
            } else {
                sound::note(tones, self.note, volume);
            }
        }
        if !chord {
            self.note += 1;
        }
        let motion = s.celebration != sb::Celebration::Minimal
            && !s.reduce_motion
            && win::system_animations_enabled();
        if !self.windows.contains_key(&topic) {
            return;
        }
        if !motion {
            self.windows[&topic]
                .set_particles(ModelRc::new(VecModel::from(Vec::<Particle>::new())));
            return;
        }
        let n = (if cleared { 18 } else { 8 }) + self.combo as usize + (if lively { 3 } else { 0 });
        let sparks = 1 + (self.rand() > 0.5) as usize;
        let mut ps = Vec::with_capacity(n);
        for i in 0..n {
            let (a, b, c, d) = (self.rand(), self.rand(), self.rand(), self.rand());
            ps.push(Particle {
                a: -150.0 + a * 120.0,
                v: 18.0 + b * 26.0,
                s: 2.0 + c * 3.0,
                g: 4.0 + d * 8.0,
                light: i < sparks,
            });
        }
        self.reward_gen += 1;
        let generation = self.reward_gen;
        let w = &self.windows[&topic];
        w.set_particles(ModelRc::new(VecModel::from(ps)));
        w.set_reward_gen(generation as i32);
        let strength = (0.45 + combo * 0.06 + if lively { 0.12 } else { 0.0 }).min(0.9);
        let weak = w.as_weak();
        if cleared {
            let mut t = self.timing();
            t.speed *= 1.6;
            intro::light_up(vec![weak], t, || {});
        } else {
            glow::prepare(w, glow::BORDER, move || {
                let Some(w) = weak.upgrade() else {
                    return;
                };
                w.set_flash_on(false);
                w.set_flash(strength);
                w.set_flash_on(true);
                w.set_flash(0.0);
                let weak = w.as_weak();
                Timer::single_shot(Duration::from_millis(600), move || {
                    if let Some(w) = weak.upgrade() {
                        if w.get_reward_gen() == generation as i32 {
                            glow::release(&w);
                        }
                    }
                });
            });
        }
    }

    fn undo(&mut self) {
        let Some(u) = self.undo.take() else {
            return;
        };
        if self.data.undo_complete(u.topic, u.done, u.index).is_ok() {
            self.save();
            self.enter(u.topic, 2, self.row_of(u.topic, u.item));
            self.bind_topic(u.topic);
            self.bind_week();
        }
        if let Some(w) = self.windows.get(&u.topic) {
            w.set_undo_visible(false);
        }
    }

    fn clear_undo(&mut self) {
        if let Some(u) = self.undo.take() {
            if let Some(w) = self.windows.get(&u.topic) {
                w.set_undo_visible(false);
            }
            self.bind_last(u.topic);
        }
    }

    fn is_open(&self, w: &TopicWindow) -> bool {
        platform::adapter_of(w.window()).is_some_and(|a| a.is_visible())
    }
}

fn colour(hex: &str) -> slint::Color {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x7c5cf0);
    slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Scatterbrain")
}

/// Launch flags: a shortcut can open a window straight away, and a second
/// launch forwards them to the running copy.
#[derive(Default, Clone, Copy)]
struct Flags {
    settings: bool,
    week: bool,
    replay: bool,
    // sent by the installer: close the running copy cleanly so it saves first
    quit: bool,
    // started by Windows at login
    login: bool,
}

fn flags() -> Flags {
    let mut f = Flags::default();
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--settings" => f.settings = true,
            "--week" => f.week = true,
            "--replay" => f.replay = true,
            "--quit" => f.quit = true,
            "--login" => f.login = true,
            _ => {}
        }
    }
    f
}

/// Only one copy runs; a second launch asks the first to show its windows.
fn single_instance(f: Flags) -> bool {
    let name = win::wide("Local\\ScatterbrainSingleInstance");
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if !h.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            let other = platform::find_existing();
            if !other.is_null() && f.quit {
                PostMessageW(other, platform::WM_APP_QUIT, 0, 0);
            } else if !other.is_null() {
                PostMessageW(other, platform::WM_APP_SHOW_ALL, 0, 0);
                if f.settings {
                    PostMessageW(other, platform::WM_APP_OPEN_SETTINGS, 0, 0);
                }
                if f.week {
                    PostMessageW(other, platform::WM_APP_OPEN_WEEK, 0, 0);
                }
                if f.replay {
                    PostMessageW(other, platform::WM_APP_REPLAY, 0, 0);
                }
            }
            return false;
        }
    }
    true
}

/// Create (or reuse) the window of a topic and show it at its position.
fn ensure_window(app: &Shared, id: u64, shown: bool) {
    let exists = app.borrow().windows.contains_key(&id);
    if !exists {
        let pos = app.borrow().data.topic(id).ok().and_then(|t| t.position);
        platform::next_window(WindowSpec {
            kind: WindowKind::Widget,
            position: pos.map(|p| slint::PhysicalPosition::new(p.x, p.y)),
        });
        let w = TopicWindow::new().expect("topic window");
        wire_topic(app, id, &w);
        {
            let a = app.borrow();
            a.apply_theme_to(w.global::<Theme>());
            w.set_locked(a.data.settings.lock_positions);
        }
        w.set_shown(shown);
        app.borrow_mut().windows.insert(id, w);
    }
    let a = app.borrow();
    a.bind_topic(id);
    let w = &a.windows[&id];
    w.show().expect("show");
    if shown {
        w.set_shown(true);
    }
}

/// Make the open windows match the active topics: new ones appear, archived
/// ones hide, new ones get a free slot.
fn sync_windows(app: &Shared) {
    let (active, areas, (ins, cw, ch)) = {
        let a = app.borrow();
        (
            a.data.active_topics().map(|t| t.id).collect::<Vec<_>>(),
            win::work_areas(),
            a.card_box(),
        )
    };
    {
        let mut a = app.borrow_mut();
        // placement works on the visible cards, positions are window corners
        let taken: Vec<win::Rect> = a
            .data
            .active_topics()
            .filter_map(|t| t.position)
            .map(|p| snap::keep_visible(p.x + ins, p.y + ins, cw, ch, &areas))
            .map(|(left, top)| win::Rect {
                left,
                top,
                right: left + cw,
                bottom: top + ch,
            })
            .collect();
        let mut slots =
            snap::first_run_positions(&areas[0], active.len() + taken.len() + 1, cw, ch, GAP)
                .into_iter();
        for id in &active {
            let t = a.data.topic_mut(*id).unwrap();
            if t.position.is_some() {
                continue;
            }
            let pos = slots
                .by_ref()
                .find(|(x, y)| {
                    let r = win::Rect {
                        left: *x,
                        top: *y,
                        right: x + cw,
                        bottom: y + ch,
                    };
                    !taken.iter().any(|o| o.intersects(&r))
                })
                .unwrap_or((areas[0].left, areas[0].top));
            t.position = Some(Position {
                x: pos.0 - ins,
                y: pos.1 - ins,
            });
        }
    }
    for id in &active {
        ensure_window(app, *id, true);
    }
    let hidden: Vec<u64> = {
        let a = app.borrow();
        a.windows
            .keys()
            .filter(|id| !active.contains(id))
            .copied()
            .collect()
    };
    for id in hidden {
        let a = app.borrow();
        a.windows[&id].hide().ok();
    }
    app.borrow().apply_layer();
}

fn wire_topic(app: &Shared, id: u64, w: &TopicWindow) {
    let a = app.clone();
    w.on_drag_start(move || {
        trace(|| format!("drag-start topic {id}"));
        a.borrow_mut().drag_armed = true
    });

    let a = app.clone();
    w.on_add(move |t, d, repeat| {
        let mut app = a.borrow_mut();
        let added = app
            .data
            .add_repeating(id, &t, &d, repeat as u8, sb::now_ms())
            .is_ok();
        if added {
            app.save();
            app.bind_topic(id);
        }
        added
    });

    let a = app.clone();
    w.on_press(move || {
        let app = a.borrow();
        let s = &app.data.settings;
        if s.sound && s.volume > 0 {
            sound::wake();
        }
    });

    let a = app.clone();
    w.on_complete(move |item| {
        let mut app = a.borrow_mut();
        app.clear_undo();
        app.complete(id, item as u64);
        let a2 = a.clone();
        app.undo_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_secs(5),
            move || a2.borrow_mut().clear_undo(),
        );
    });

    let a = app.clone();
    w.on_reward(move || {
        let mut app = a.borrow_mut();
        let day = app.day;
        let cleared = app
            .data
            .topic(id)
            .is_ok_and(|t| t.due_items(day).count() == 1);
        app.celebrate(id, cleared);
    });
    let a = app.clone();
    w.on_undo(move || a.borrow_mut().undo());

    let a = app.clone();
    w.on_edit(move |item, t, d, repeat| {
        let mut app = a.borrow_mut();
        let edited = app.data.edit_item(id, item as u64, &t, &d, repeat as u8);
        if edited.is_ok() {
            app.save();
            app.bind_topic(id);
        }
        !matches!(edited, Err(sb::Error::TopicFull))
    });

    let a = app.clone();
    w.on_reorder(move |from, to| {
        let mut app = a.borrow_mut();
        let Ok(t) = app.data.topic(id) else {
            return;
        };
        let mut ids: Vec<u64> = t.due_items(app.day).map(|i| i.id).collect();
        let (from, to) = (from as usize, to as usize);
        if from < ids.len() && to < ids.len() && from != to {
            let moved = ids.remove(from);
            ids.insert(to, moved);
            // repeating steps that are not due stay on top of the list
            let hidden = t.items.iter().filter(|i| !i.is_due(app.day));
            let order: Vec<u64> = hidden.map(|i| i.id).chain(ids).collect();
            app.data.reorder_items(id, &order).ok();
            app.save();
        }
        app.bind_topic(id);
    });

    let a = app.clone();
    w.on_note_changed(move |n| {
        let mut app = a.borrow_mut();
        if app.data.set_note(id, &n).is_ok() {
            app.save();
        }
    });
}

fn open_settings(app: &Shared) {
    let exists = app.borrow().settings.is_some();
    if !exists {
        platform::next_window(WindowSpec {
            kind: WindowKind::Normal,
            position: None,
        });
        let s = SettingsWindow::new().expect("settings window");
        wire_settings(app, &s);
        app.borrow_mut().settings = Some(s);
    }
    let a = app.borrow();
    let s = a.settings.as_ref().unwrap();
    a.apply_theme_to(s.global::<Theme>());
    a.bind_settings();
    center(s.window(), 420.0, 520.0, a.scale());
    s.show().expect("show settings");
    if let Some(ad) = platform::adapter_of(s.window()) {
        win::set_dark_title_bar(ad.hwnd(), a.dark);
        if a.data.settings.layer == sb::Layer::Top {
            ad.set_z(HWND_TOPMOST);
        }
        ad.focus();
    }
}

fn center(w: &slint::Window, lw: f32, lh: f32, scale: f32) {
    let area = win::work_areas()[0];
    let (pw, ph) = ((lw * scale) as i32, (lh * scale) as i32);
    w.set_position(slint::WindowPosition::Physical(
        slint::PhysicalPosition::new(
            area.left + (area.width() - pw) / 2,
            area.top + (area.height() - ph) / 2,
        ),
    ));
}

fn open_week(app: &Shared) {
    let exists = app.borrow().week.is_some();
    if !exists {
        platform::next_window(WindowSpec {
            kind: WindowKind::Normal,
            position: None,
        });
        let w = WeekWindow::new().expect("week window");
        app.borrow_mut().week = Some(w);
    }
    let a = app.borrow();
    let w = a.week.as_ref().unwrap();
    a.apply_theme_to(w.global::<Theme>());
    a.bind_week();
    center(w.window(), 360.0, 440.0, a.scale());
    w.show().expect("show week");
    if let Some(ad) = platform::adapter_of(w.window()) {
        win::set_dark_title_bar(ad.hwnd(), a.dark);
        if a.data.settings.layer == sb::Layer::Top {
            ad.set_z(HWND_TOPMOST);
        }
        ad.focus();
    }
}

fn after_settings_change(app: &Shared) {
    let mut a = app.borrow_mut();
    a.save();
    a.apply_settings();
    a.bind_settings();
}

fn settings_hwnd(app: &Shared) -> HWND {
    app.borrow()
        .settings
        .as_ref()
        .and_then(|s| platform::adapter_of(s.window()))
        .map(|ad| ad.hwnd())
        .unwrap_or(std::ptr::null_mut())
}

fn wire_settings(app: &Shared, s: &SettingsWindow) {
    let a = app.clone();
    s.on_add_topic(move |title| {
        let next = {
            let app = a.borrow();
            sb::PALETTE[app.data.topics.len() % sb::PALETTE.len()]
        };
        a.borrow_mut().data.add_topic(&title, next);
        sync_windows(&a);
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_rename_topic(move |id, title| {
        let mut app = a.borrow_mut();
        if app.data.rename_topic(id as u64, &title).is_ok() {
            app.save();
            app.bind_topic(id as u64);
            app.bind_week();
        }
    });
    let a = app.clone();
    s.on_recolour_topic(move |id, hex| {
        let mut app = a.borrow_mut();
        if app.data.recolour_topic(id as u64, &hex).is_ok() {
            app.save();
            app.bind_topic(id as u64);
            app.bind_settings();
            app.bind_week();
        }
    });
    let a = app.clone();
    s.on_move_topic(move |id, delta| {
        let mut app = a.borrow_mut();
        let mut ids: Vec<u64> = app.data.topics.iter().map(|t| t.id).collect();
        if let Some(i) = ids.iter().position(|&x| x == id as u64) {
            let j = (i as i32 + delta).clamp(0, ids.len() as i32 - 1) as usize;
            let moved = ids.remove(i);
            ids.insert(j, moved);
            app.data.reorder_topics(&ids);
            app.save();
            app.bind_settings();
        }
    });
    let a = app.clone();
    s.on_archive_topic(move |id| {
        a.borrow_mut().data.archive_topic(id as u64).ok();
        sync_windows(&a);
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_restore_topic(move |id| {
        a.borrow_mut().data.restore_topic(id as u64).ok();
        sync_windows(&a);
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_set_theme(move |i| {
        a.borrow_mut().data.settings.theme = match i {
            1 => sb::Theme::Light,
            2 => sb::Theme::Dark,
            _ => sb::Theme::System,
        };
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_set_opacity(move |v| {
        a.borrow_mut().data.settings.opacity = (v.round() as u8).clamp(70, 100);
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_set_scale(move |i| {
        a.borrow_mut().data.settings.scale = [90, 100, 115, 130][i.clamp(0, 3) as usize];
        after_settings_change(&a);
        sync_windows(&a);
    });
    let a = app.clone();
    s.on_set_font(move |i| {
        a.borrow_mut().data.settings.font = if i == 1 {
            sb::Font::Atkinson
        } else {
            sb::Font::Segoe
        };
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_set_layer(move |i| {
        a.borrow_mut().data.settings.layer = if i == 1 {
            sb::Layer::Top
        } else {
            sb::Layer::Desktop
        };
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_set_lock(move |on| {
        a.borrow_mut().data.settings.lock_positions = on;
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_set_speed(move |v| {
        a.borrow_mut().data.settings.speed = v.clamp(0.25, 2.0);
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_preview_intro(move || replay_intro(&a));
    let a = app.clone();
    s.on_set_reduce(move |on| {
        a.borrow_mut().data.settings.reduce_motion = on;
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_set_celebration(move |i| {
        a.borrow_mut().data.settings.celebration = match i {
            0 => sb::Celebration::Minimal,
            2 => sb::Celebration::Lively,
            _ => sb::Celebration::Normal,
        };
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_set_sound(move |on| {
        a.borrow_mut().data.settings.sound = on;
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_set_volume(move |v| {
        a.borrow_mut().data.settings.volume = v.round().clamp(0.0, 100.0) as u8;
        after_settings_change(&a);
    });
    let a = app.clone();
    s.on_set_autostart(move |on| set_autostart(&a, on));
    let a = app.clone();
    s.on_set_hotkey(move |spec| {
        let mut app = a.borrow_mut();
        app.data.settings.hotkey = spec.trim().to_string();
        app.register_hotkey();
        app.save();
        app.bind_settings();
    });
    let a = app.clone();
    s.on_export_data(move || {
        let hwnd = settings_hwnd(&a);
        let data = a.borrow().data.clone();
        if let Some(path) = dialogs::save_json(hwnd, "scatterbrain-export.json") {
            if let Ok(json) = serde_json::to_vec_pretty(&data) {
                std::fs::write(path, json).ok();
            }
        }
    });
    let a = app.clone();
    s.on_import_data(move || {
        let hwnd = settings_hwnd(&a);
        let Some(path) = dialogs::open_json(hwnd) else {
            return;
        };
        let parsed = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|b| {
                serde_json::from_slice::<serde_json::Value>(&b).map_err(|e| e.to_string())
            })
            .and_then(|v| sb::migrate(v).map_err(|e| e.to_string()));
        let mut app = a.borrow_mut();
        let summary = match &parsed {
            Ok(d) => {
                let steps: usize = d.topics.iter().map(|t| t.items.len()).sum();
                let done: usize = d.topics.iter().map(|t| t.history.len()).sum();
                let notes = d.topics.iter().filter(|t| !t.note.is_empty()).count();
                format!(
                    "{}: {} topics ({} archived), {} next steps, {} completed, {} notes.",
                    path.file_name()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or_default(),
                    d.topics.len(),
                    d.topics.iter().filter(|t| t.archived).count(),
                    steps,
                    done,
                    notes
                )
            }
            Err(e) => format!("That file could not be imported: {e}"),
        };
        app.import_candidate = parsed.ok();
        if let Some(s) = &app.settings {
            s.set_import_summary(summary.into());
        }
    });
    let a = app.clone();
    s.on_confirm_import(move || {
        let candidate = a.borrow_mut().import_candidate.take();
        let Some(mut d) = candidate else {
            return;
        };
        {
            let mut app = a.borrow_mut();
            // the file being replaced is kept by the normal backup rotation
            let (path, current) = (app.path.clone(), app.data.clone());
            sb::write_atomic(&path, &current).ok();
            d.settings.autostart = app.data.settings.autostart;
            app.data = d;
            app.clear_undo();
            let old: Vec<TopicWindow> = app.windows.drain().map(|(_, w)| w).collect();
            for w in old {
                w.hide().ok();
            }
            app.register_hotkey();
        }
        sync_windows(&a);
        after_settings_change(&a);
        if let Some(s) = &a.borrow().settings {
            s.set_import_summary("".into());
        }
    });
    let a = app.clone();
    s.on_cancel_import(move || {
        let mut app = a.borrow_mut();
        app.import_candidate = None;
        if let Some(s) = &app.settings {
            s.set_import_summary("".into());
        }
    });
    let a = app.clone();
    s.on_open_folder(move || {
        let dir = a.borrow().dir.clone();
        win::open(&dir.display().to_string());
    });
    // the release found by the last check, kept for the update button
    let found: Arc<Mutex<Option<update::Latest>>> = Arc::default();
    let weak = s.as_weak();
    let f = found.clone();
    s.on_check_updates(move || {
        let Some(s) = weak.upgrade() else {
            return;
        };
        s.set_update_status("Checking\u{2026}".into());
        s.set_update_version("".into());
        let weak = weak.clone();
        let f = f.clone();
        // one request on a worker thread, then back to the UI thread with the answer
        std::thread::spawn(move || {
            let result = update::fetch_latest();
            let _ = weak.upgrade_in_event_loop(move |s| match result {
                Ok(latest) if update::is_newer(&latest.version, &update::current_version()) => {
                    s.set_update_status(format!("Version {} is available.", latest.version).into());
                    s.set_update_version(latest.version.clone().into());
                    *f.lock().unwrap() = Some(latest);
                }
                Ok(_) => s.set_update_status("You have the latest version.".into()),
                Err(e) => s.set_update_status(format!("Could not check: {e}.").into()),
            });
        });
    });
    let weak = s.as_weak();
    s.on_install_update(move || {
        // taken, so a second click or check cannot start a second install
        let (Some(s), Some(latest)) = (weak.upgrade(), found.lock().unwrap().take()) else {
            return;
        };
        s.set_update_version("".into());
        s.set_update_status(format!("Downloading version {}\u{2026}", latest.version).into());
        let weak = weak.clone();
        let found = found.clone();
        std::thread::spawn(move || {
            let result = update::install(&latest);
            let _ = weak.upgrade_in_event_loop(move |s| match result {
                Ok(()) => s.set_update_status(
                    "Installing. Scatterbrain closes and opens again in a moment.".into(),
                ),
                Err(e) => {
                    s.set_update_status(format!("Could not update: {e}.").into());
                    s.set_update_version(latest.version.clone().into());
                    *found.lock().unwrap() = Some(latest);
                }
            });
        });
    });
}

fn set_autostart(app: &Shared, on: bool) {
    {
        let mut a = app.borrow_mut();
        a.data.settings.autostart = on;
        win::set_autostart(on);
    }
    after_settings_change(app);
}

fn replay_intro(app: &Shared) {
    let (windows, timing, playing) = {
        let a = app.borrow();
        let order: Vec<u64> = a.data.active_topics().map(|t| t.id).collect();
        (
            order
                .iter()
                .filter_map(|id| a.windows.get(id))
                .filter(|w| a.is_open(w))
                .map(|w| w.as_weak())
                .collect::<Vec<_>>(),
            a.timing(),
            a.intro_playing,
        )
    };
    if playing || windows.is_empty() {
        return;
    }
    {
        let mut a = app.borrow_mut();
        a.intro_playing = true;
        a.intro_waiting = false;
    }
    let a = app.clone();
    trace(|| format!("light-up {}", sb::now_ms()));
    intro::light_up(windows, timing, move || {
        trace(|| format!("light-up done {}", sb::now_ms()));
        a.borrow_mut().intro_playing = false
    });
}

/// The start of the app: the cards appear, then light up one after another.
/// At login the cards wait for the desktop and the light-up for a calm PC,
/// unless it is replayed by hand before that.
fn play_intro(app: &Shared, login: bool) {
    let cards = {
        let a = app.clone();
        move || {
            let a = a.borrow();
            a.place();
            a.apply_layer();
            let order = a.data.active_topics().filter_map(|t| a.windows.get(&t.id));
            let order: Vec<slint::Weak<TopicWindow>> = order.map(|w| w.as_weak()).collect();
            (order, a.timing())
        }
    };
    if !login {
        let (order, timing) = cards();
        app.borrow_mut().intro_playing = true;
        let a = app.clone();
        intro::appear(&order, timing, move || {
            a.borrow_mut().intro_playing = false;
            replay_intro(&a);
        });
        return;
    }
    app.borrow_mut().intro_waiting = true;
    let a = app.clone();
    intro::when_desktop_ready(move || {
        trace(|| format!("desktop ready {}", sb::now_ms()));
        let (order, timing) = cards();
        intro::appear(&order, timing, move || {
            trace(|| format!("cards shown {}", sb::now_ms()));
            intro::when_settled(move || {
                if a.borrow().intro_waiting {
                    replay_intro(&a);
                }
            });
        });
    });
}

fn show_all(app: &Shared) {
    sync_windows(app);
    let a = app.borrow();
    for w in a.windows.values() {
        w.set_shown(true);
    }
}

fn handle_menu(app: &Shared, id: &str) {
    match id {
        tray::SHOW => show_all(app),
        tray::HIDE => {
            let a = app.borrow();
            for w in a.windows.values() {
                w.hide().ok();
            }
        }
        tray::NEW => {
            {
                let mut a = app.borrow_mut();
                let next = sb::PALETTE[a.data.topics.len() % sb::PALETTE.len()];
                a.data.add_topic("New topic", next);
                a.save();
            }
            sync_windows(app);
            open_settings(app);
            if let Some(s) = &app.borrow().settings {
                s.set_section(0);
            }
        }
        tray::WEEK => open_week(app),
        tray::REPLAY => replay_intro(app),
        tray::LOCK => {
            let on = app
                .borrow()
                .tray
                .as_ref()
                .map(|t| t.lock_checked())
                .unwrap_or(false);
            app.borrow_mut().data.settings.lock_positions = on;
            after_settings_change(app);
        }
        tray::SETTINGS => open_settings(app),
        tray::AUTOSTART => {
            let on = app
                .borrow()
                .tray
                .as_ref()
                .map(|t| t.autostart_checked())
                .unwrap_or(true);
            set_autostart(app, on);
        }
        tray::QUIT => {
            slint::quit_event_loop().ok();
        }
        _ => {}
    }
}

fn handle_event(app: &Shared, ev: AppEvent) {
    match ev {
        AppEvent::Wake => {
            for id in tray::Tray::drain() {
                handle_menu(app, id.as_ref());
            }
            let mut pressed = false;
            while let Ok(e) = GlobalHotKeyEvent::receiver().try_recv() {
                if e.state == HotKeyState::Pressed {
                    pressed = true;
                }
            }
            if pressed {
                app.borrow_mut().raise_all();
            }
        }
        AppEvent::ShowAll => show_all(app),
        AppEvent::OpenSettings => open_settings(app),
        AppEvent::OpenWeek => open_week(app),
        AppEvent::Replay => replay_intro(app),
        AppEvent::PointerDown(hwnd, x, y) => {
            let mut a = app.borrow_mut();
            trace(|| {
                format!(
                    "pointer-down {hwnd:?} {x},{y} armed={} drag={}",
                    a.drag_armed,
                    a.drag.is_some()
                )
            });
            if a.drag_armed && !a.data.settings.lock_positions {
                if let Some(ad) = platform::adapter_by_hwnd(hwnd) {
                    let r = ad.outer_rect();
                    a.drag = Some(Drag {
                        hwnd,
                        cursor: (x, y),
                        origin: (r.left, r.top),
                    });
                }
            }
            a.drag_armed = false;
        }
        AppEvent::PointerMove(hwnd, x, y) => {
            let a = app.borrow();
            let Some(d) = a.drag.as_ref().filter(|d| d.hwnd == hwnd) else {
                return;
            };
            let Some(ad) = platform::adapter_by_hwnd(hwnd) else {
                return;
            };
            let r = ad.outer_rect();
            // a click with an unsteady hand is not a drag, and snapping would make it one
            if (r.left, r.top) == d.origin
                && (x - d.cursor.0).abs() < 4
                && (y - d.cursor.1).abs() < 4
            {
                return;
            }
            let (ins, cw, ch) = a.card_box();
            let nx = d.origin.0 + (x - d.cursor.0);
            let ny = d.origin.1 + (y - d.cursor.1);
            let areas = win::work_areas();
            let area = areas
                .iter()
                .find(|ar| ar.intersects(&win::Rect::from(r)))
                .copied()
                .unwrap_or(areas[0]);
            let others: Vec<win::Rect> = a
                .data
                .active_topics()
                .filter_map(|t| Some((t, platform::adapter_of(a.windows.get(&t.id)?.window())?)))
                .filter(|(_, o)| o.hwnd() != hwnd && o.is_visible())
                .map(|(t, o)| {
                    let r = o.outer_rect();
                    win::Rect {
                        left: r.left + ins,
                        top: r.top + ins,
                        right: r.left + ins + cw,
                        bottom: r.top + ins + a.card_height(t),
                    }
                })
                .collect();
            let (sx, sy) = snap::snap(nx + ins, ny + ins, cw, ch, &area, &others);
            trace(|| format!("pointer-move {hwnd:?} {x},{y} -> {nx},{ny} snap {sx},{sy}"));
            ad.move_to(sx - ins, sy - ins);
        }
        AppEvent::PointerUp(hwnd) => {
            let mut a = app.borrow_mut();
            trace(|| format!("pointer-up {hwnd:?} drag={}", a.drag.is_some()));
            if let Some(d) = a.drag.take_if(|d| d.hwnd == hwnd) {
                if let Some(ad) = platform::adapter_by_hwnd(hwnd) {
                    let r = ad.outer_rect();
                    // a plain click must not store a spot the card was only pushed to
                    let moved = (r.left, r.top) != d.origin;
                    if let Some(id) = a.topic_of_hwnd(hwnd).filter(|_| moved) {
                        a.data
                            .set_position(
                                id,
                                Some(Position {
                                    x: r.left,
                                    y: r.top,
                                }),
                            )
                            .ok();
                        a.save();
                    }
                }
                a.place();
                a.apply_layer();
            }
        }
        AppEvent::Focus(hwnd, focused) => {
            if focused {
                return;
            }
            // closing the note fires note-changed, which needs the app, so let go of it first
            let w = {
                let a = app.borrow();
                a.topic_of_hwnd(hwnd)
                    .and_then(|id| a.windows.get(&id).map(|w| w.clone_strong()))
            };
            if let Some(w) = w {
                w.invoke_close_note();
            }
            // let the new foreground window settle before deciding
            let a2 = app.clone();
            Timer::single_shot(Duration::from_millis(80), move || {
                a2.borrow_mut().maybe_lower()
            });
        }
        AppEvent::Foreground => {
            let raised = win::desktop_is_foreground();
            let mut a = app.borrow_mut();
            if raised != a.desktop_raised {
                a.desktop_raised = raised;
                a.apply_layer();
                if raised {
                    // the shell is still lifting the desktop; assert again once it has settled
                    for ms in [120, 500] {
                        let a2 = app.clone();
                        Timer::single_shot(Duration::from_millis(ms), move || {
                            let a = a2.borrow();
                            if a.desktop_raised {
                                a.apply_layer();
                            }
                        });
                    }
                }
            }
        }
        AppEvent::SettingsChanged => {
            let mut a = app.borrow_mut();
            if a.effective_dark() != a.dark {
                a.apply_settings();
            }
        }
        AppEvent::DisplayChanged => {
            let a = app.borrow();
            a.place();
            a.apply_layer();
        }
    }
}

fn main() {
    let started = Instant::now();
    let f = flags();
    if !single_instance(f) || f.quit {
        return;
    }
    // an update that found the exe locked moved it aside; it is free now
    if let Ok(exe) = std::env::current_exe() {
        std::fs::remove_file(exe.with_file_name("scatterbrain.old.exe")).ok();
    }
    platform::install();

    let dir = data_dir();
    std::fs::create_dir_all(&dir).ok();
    let path = dir.join("scatterbrain.json");
    let (mut data, source) = sb::load(&path);
    let first_run = source == sb::LoadSource::Fresh;
    if let sb::LoadSource::MovedAside(p) = &source {
        eprintln!("data file was unreadable and moved to {}", p.display());
    }
    let saver = Saver::new(path.clone());
    let dark = match data.settings.theme {
        sb::Theme::System => !win::system_is_light(),
        sb::Theme::Light => false,
        sb::Theme::Dark => true,
    };
    let switched_off = data.settings.autostart && win::autostart_off_in_task_manager();
    data.settings.autostart &= !switched_off;
    let autostart = data.settings.autostart;

    let app: Shared = Rc::new(RefCell::new(App {
        data,
        saver,
        dir: dir.clone(),
        path,
        windows: HashMap::new(),
        settings: None,
        week: None,
        tray: None,
        hotkeys: GlobalHotKeyManager::new().ok(),
        hotkey: None,
        hotkey_status: String::new(),
        drag_armed: false,
        drag: None,
        undo: None,
        undo_timer: Timer::default(),
        raised: false,
        desktop_raised: false,
        dark,
        import_candidate: None,
        intro_playing: false,
        intro_waiting: false,
        day: win::today(),
        combo: 0,
        combo_at: Instant::now(),
        streak: 0,
        note: 0,
        chords: HashMap::new(),
        key: 0,
        chord_base: 0,
        reward_gen: 0,
        rng: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1)
            | 1,
    }));

    // a start by Windows proves the entry works, and login is busy enough
    if !(f.login && autostart) {
        if switched_off {
            app.borrow().save();
        }
        win::set_autostart(autostart);
    }

    {
        let mut a = app.borrow_mut();
        a.register_hotkey();
        a.tray = Some(tray::Tray::new(
            a.data.settings.lock_positions,
            a.data.settings.autostart,
        ));
    }

    // windows are created with shown = false and faded in by the intro
    {
        let (active, areas, (ins, cw, ch)) = {
            let a = app.borrow();
            (
                a.data.active_topics().map(|t| t.id).collect::<Vec<_>>(),
                win::work_areas(),
                a.card_box(),
            )
        };
        let defaults = snap::first_run_positions(&areas[0], active.len(), cw, ch, GAP);
        let mut a = app.borrow_mut();
        for (i, id) in active.iter().enumerate() {
            let t = a.data.topic_mut(*id).unwrap();
            t.position.get_or_insert(Position {
                x: defaults[i].0 - ins,
                y: defaults[i].1 - ins,
            });
        }
        if first_run {
            let (path, data) = (a.path.clone(), a.data.clone());
            sb::write_atomic(&path, &data).ok();
        }
        drop(a);
        for id in &active {
            ensure_window(&app, *id, false);
        }
        app.borrow().apply_layer();
    }

    std::fs::write(
        dir.join("last-start.txt"),
        format!("{}\n", started.elapsed().as_millis()),
    )
    .ok();

    trace(|| format!("started login={} {}", f.login, sb::now_ms()));
    play_intro(&app, f.login);

    let a2 = app.clone();
    let _minute = intro::minute_timer(move || {
        let mut a = a2.borrow_mut();
        a.new_day();
        a.refresh_times();
    });

    let a2 = app.clone();
    platform::set_handler(move |ev| handle_event(&a2, ev));
    if f.settings {
        open_settings(&app);
    }
    if f.week {
        open_week(&app);
    }

    slint::run_event_loop().expect("event loop");
    app.borrow().saver.flush();
}
