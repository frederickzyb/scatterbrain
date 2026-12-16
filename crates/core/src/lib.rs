//! Data layer: the model, every operation on it, and the on-disk store with
//! atomic writes, rolling backups, corrupt file recovery and schema migration.
//! No UI dependencies, so it is unit tested on its own.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SCHEMA: u32 = 2;
pub const ITEM_CAP: usize = 3;
pub const BACKUPS: usize = 5;
pub const SAVE_DEBOUNCE: Duration = Duration::from_millis(300);
pub const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// First run topics, each with one example step that teaches a gesture.
/// (title, colour, step, detail, note)
pub const DEFAULT_TOPICS: [(&str, &str, &str, &str, &str); 3] = [
    ("Work", "#3a7bd5", "Swipe right to finish", "", ""),
    (
        "Home",
        "#d9822b",
        "Hover me for details",
        "Details show up like this. Add one with Shift+Enter or the plus next to the entry line.",
        "",
    ),
    (
        "Side project",
        "#2a9d8f",
        "Click the pen for notes",
        "",
        "Notes live here. Good for ideas that are not next steps yet.",
    ),
];

pub const PALETTE: [&str; 10] = [
    "#7c5cf0", "#d9534f", "#2a9d8f", "#3a7bd5", "#d9822b", "#c2417d", "#5a9e3a", "#2bb0c9",
    "#8a6d3b", "#6b7280",
];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this topic already has three next steps")]
    TopicFull,
    #[error("no such topic")]
    NoSuchTopic,
    #[error("no such item")]
    NoSuchItem,
    #[error("{0}")]
    Invalid(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Days since 1970-01-01 of a calendar date.
pub fn day_number(year: i32, month: u32, day: u32) -> i32 {
    // years start in March, so the leap day comes last
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((month as i32 + 9) % 12) + 2) / 5 + day as i32 - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// The first day after `today` whose weekday is in `repeat`.
fn next_due(repeat: u8, today: i32) -> i32 {
    (today + 1..=today + 7)
        .find(|d| repeat >> (d + 3).rem_euclid(7) & 1 == 1) // day 0 was a Thursday
        .unwrap_or(today + 1)
}

fn is_zero<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Item {
    pub id: u64,
    pub text: String,
    #[serde(default)]
    pub detail: String,
    pub created: i64,
    /// Weekdays the step comes back on, one bit each from Monday (1) to
    /// Sunday (64). 0 is an ordinary step.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub repeat: u8,
    /// Day number from which a finished repeating step is listed again.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub due: i32,
}

impl Item {
    /// Listed on the card today. More than a week ahead means the clock was
    /// wrong when the step was finished, so it counts as due.
    pub fn is_due(&self, today: i32) -> bool {
        self.due <= today || self.due > today + 7
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Done {
    pub id: u64,
    pub text: String,
    #[serde(default)]
    pub detail: String,
    pub created: i64,
    pub completed: i64,
    /// The repeating step this completion belongs to, 0 for ordinary steps.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub repeat_of: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Topic {
    pub id: u64,
    pub title: String,
    pub colour: String,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub history: Vec<Done>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub position: Option<Position>,
}

impl Topic {
    /// The most recently completed step, shown as the "Last" line.
    pub fn last_done(&self) -> Option<&Done> {
        self.history.iter().max_by_key(|d| d.completed)
    }

    /// The steps on the card today.
    pub fn due_items(&self, today: i32) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(move |i| i.is_due(today))
    }

    /// Three ordinary steps; repeating ones do not count.
    pub fn is_full(&self) -> bool {
        self.items.iter().filter(|i| i.repeat == 0).count() >= ITEM_CAP
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    #[default]
    Desktop,
    Top,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Font {
    #[default]
    Segoe,
    Atkinson,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Celebration {
    Minimal,
    #[default]
    Normal,
    Lively,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub opacity: u8,
    pub scale: u16,
    pub font: Font,
    pub layer: Layer,
    pub lock_positions: bool,
    pub speed: f32,
    pub reduce_motion: bool,
    pub autostart: bool,
    pub hotkey: String,
    pub celebration: Celebration,
    pub sound: bool,
    pub volume: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: Theme::System,
            opacity: 100,
            scale: 100,
            font: Font::Segoe,
            layer: Layer::Desktop,
            lock_positions: false,
            speed: 1.0,
            reduce_motion: false,
            autostart: true,
            hotkey: "Ctrl+Alt+Space".into(),
            celebration: Celebration::Normal,
            sound: true,
            volume: 40,
        }
    }
}

impl Settings {
    /// Clamp every field into its allowed range so a hand edited or imported
    /// file can never put the UI into an odd state.
    pub fn sanitised(mut self) -> Self {
        self.opacity = self.opacity.clamp(70, 100);
        if ![90, 100, 115, 130].contains(&self.scale) {
            self.scale = 100;
        }
        if !self.speed.is_finite() {
            self.speed = 1.0;
        }
        self.speed = self.speed.clamp(0.25, 2.0);
        if self.hotkey.trim().is_empty() {
            self.hotkey = "Ctrl+Alt+Space".into();
        }
        self.volume = self.volume.min(100);
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Data {
    pub schema: u32,
    pub next_id: u64,
    pub topics: Vec<Topic>,
    pub settings: Settings,
}

impl Default for Data {
    fn default() -> Self {
        let mut d = Data {
            schema: SCHEMA,
            next_id: 1,
            topics: Vec::new(),
            settings: Settings::default(),
        };
        let now = now_ms();
        for (title, colour, step, detail, note) in DEFAULT_TOPICS {
            let id = d.add_topic(title, colour);
            d.add_item(id, step, detail, now)
                .expect("fresh topic takes a step");
            d.set_note(id, note).expect("fresh topic takes a note");
        }
        d
    }
}

impl Data {
    fn fresh_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn topic(&self, id: u64) -> Result<&Topic> {
        self.topics
            .iter()
            .find(|t| t.id == id)
            .ok_or(Error::NoSuchTopic)
    }

    pub fn topic_mut(&mut self, id: u64) -> Result<&mut Topic> {
        self.topics
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or(Error::NoSuchTopic)
    }

    pub fn active_topics(&self) -> impl Iterator<Item = &Topic> {
        self.topics.iter().filter(|t| !t.archived)
    }

    pub fn add_topic(&mut self, title: &str, colour: &str) -> u64 {
        let id = self.fresh_id();
        self.topics.push(Topic {
            id,
            title: title.trim().to_string(),
            colour: normalise_colour(colour).unwrap_or_else(|| PALETTE[0].to_string()),
            archived: false,
            items: Vec::new(),
            history: Vec::new(),
            note: String::new(),
            position: None,
        });
        id
    }

    pub fn rename_topic(&mut self, id: u64, title: &str) -> Result<()> {
        let title = title.trim();
        if title.is_empty() {
            return Err(Error::Invalid("title cannot be empty".into()));
        }
        self.topic_mut(id)?.title = title.to_string();
        Ok(())
    }

    pub fn recolour_topic(&mut self, id: u64, colour: &str) -> Result<()> {
        let colour = normalise_colour(colour)
            .ok_or_else(|| Error::Invalid("colour must be a hex value like #3a7bd5".into()))?;
        self.topic_mut(id)?.colour = colour;
        Ok(())
    }

    /// Reorder topics; ids missing from `order` keep their relative order at the end.
    pub fn reorder_topics(&mut self, order: &[u64]) {
        self.topics
            .sort_by_key(|t| order.iter().position(|&o| o == t.id).unwrap_or(usize::MAX));
    }

    pub fn archive_topic(&mut self, id: u64) -> Result<()> {
        self.topic_mut(id)?.archived = true;
        Ok(())
    }

    pub fn restore_topic(&mut self, id: u64) -> Result<()> {
        self.topic_mut(id)?.archived = false;
        Ok(())
    }

    pub fn set_position(&mut self, id: u64, pos: Option<Position>) -> Result<()> {
        self.topic_mut(id)?.position = pos;
        Ok(())
    }

    pub fn set_note(&mut self, id: u64, note: &str) -> Result<()> {
        self.topic_mut(id)?.note = note.trim_end().to_string();
        Ok(())
    }

    pub fn add_item(&mut self, topic: u64, text: &str, detail: &str, now: i64) -> Result<u64> {
        self.add_repeating(topic, text, detail, 0, now)
    }

    /// Add a step that comes back on the weekdays in `repeat`. It is listed at
    /// once, above the ordinary steps.
    pub fn add_repeating(
        &mut self,
        topic: u64,
        text: &str,
        detail: &str,
        repeat: u8,
        now: i64,
    ) -> Result<u64> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Error::Invalid("step cannot be empty".into()));
        }
        let id = self.fresh_id();
        let t = self.topic_mut(topic)?;
        if repeat == 0 && t.is_full() {
            return Err(Error::TopicFull);
        }
        let at = if repeat == 0 { t.items.len() } else { 0 };
        t.items.insert(
            at,
            Item {
                id,
                text: text.to_string(),
                detail: detail.trim().to_string(),
                created: now,
                repeat,
                due: 0,
            },
        );
        Ok(id)
    }

    pub fn edit_item(
        &mut self,
        topic: u64,
        item: u64,
        text: &str,
        detail: &str,
        repeat: u8,
    ) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Error::Invalid("step cannot be empty".into()));
        }
        let t = self.topic_mut(topic)?;
        let full = t.is_full();
        let it = t
            .items
            .iter_mut()
            .find(|i| i.id == item)
            .ok_or(Error::NoSuchItem)?;
        if full && it.repeat != 0 && repeat == 0 {
            return Err(Error::TopicFull);
        }
        it.text = text.to_string();
        it.detail = detail.trim().to_string();
        it.repeat = repeat;
        Ok(())
    }

    /// Complete a step: it leaves the list and becomes the newest history
    /// entry. A repeating step stays stored and is listed again when next due.
    pub fn complete_item(&mut self, topic: u64, item: u64, now: i64, today: i32) -> Result<Done> {
        let fresh = self.fresh_id();
        let t = self.topic_mut(topic)?;
        let idx = t
            .items
            .iter()
            .position(|i| i.id == item)
            .ok_or(Error::NoSuchItem)?;
        let repeats = t.items[idx].repeat != 0;
        let it = if repeats {
            let it = &mut t.items[idx];
            it.due = next_due(it.repeat, today);
            it.clone()
        } else {
            t.items.remove(idx)
        };
        let done = Done {
            id: if repeats { fresh } else { it.id },
            text: it.text,
            detail: it.detail,
            created: it.created,
            completed: now,
            repeat_of: if repeats { it.id } else { 0 },
        };
        t.history.push(done.clone());
        Ok(done)
    }

    /// Undo a completion: the history entry goes back to the list at `index`
    /// (its old place), as long as the list has room. A repeating step is
    /// simply listed again.
    pub fn undo_complete(&mut self, topic: u64, done: u64, index: usize) -> Result<()> {
        let t = self.topic_mut(topic)?;
        let pos = t
            .history
            .iter()
            .position(|d| d.id == done)
            .ok_or(Error::NoSuchItem)?;
        let repeat_of = t.history[pos].repeat_of;
        if repeat_of != 0 {
            t.items
                .iter_mut()
                .find(|i| i.id == repeat_of)
                .ok_or(Error::NoSuchItem)?
                .due = 0;
            t.history.remove(pos);
            return Ok(());
        }
        if t.is_full() {
            return Err(Error::TopicFull);
        }
        let d = t.history.remove(pos);
        let at = index.min(t.items.len());
        t.items.insert(
            at,
            Item {
                id: d.id,
                text: d.text,
                detail: d.detail,
                created: d.created,
                repeat: 0,
                due: 0,
            },
        );
        Ok(())
    }

    pub fn reorder_items(&mut self, topic: u64, order: &[u64]) -> Result<()> {
        let t = self.topic_mut(topic)?;
        t.items
            .sort_by_key(|i| order.iter().position(|&o| o == i.id).unwrap_or(usize::MAX));
        Ok(())
    }

    /// Everything completed in the last seven days, grouped by topic in topic
    /// order, newest first inside each group. Topics with nothing are skipped.
    pub fn done_this_week(&self, now: i64) -> Vec<(&Topic, Vec<&Done>)> {
        let since = now - WEEK_MS;
        self.topics
            .iter()
            .filter_map(|t| {
                let mut v: Vec<&Done> = t.history.iter().filter(|d| d.completed >= since).collect();
                if v.is_empty() {
                    return None;
                }
                v.sort_by_key(|d| std::cmp::Reverse(d.completed));
                Some((t, v))
            })
            .collect()
    }
}

/// Accept `#rgb` or `#rrggbb`, return lowercase `#rrggbb`.
pub fn normalise_colour(s: &str) -> Option<String> {
    let s = s.trim().trim_start_matches('#');
    let hex: String = match s.len() {
        3 => s.chars().flat_map(|c| [c, c]).collect(),
        6 => s.to_string(),
        _ => return None,
    };
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("#{}", hex.to_ascii_lowercase()))
}

/// Parse any supported file version into the current `Data`.
pub fn migrate(value: serde_json::Value) -> Result<Data> {
    let schema = value.get("schema").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let value = match schema {
        0 => migrate_v0(value)?,
        1 => shift_positions(value, -16),
        2 => value,
        n => {
            return Err(Error::Invalid(format!(
                "file schema {n} is newer than this app"
            )))
        }
    };
    let mut data: Data = serde_json::from_value(value)?;
    data.schema = SCHEMA;
    data.settings = data.settings.sanitised();
    for t in &mut data.topics {
        t.colour = normalise_colour(&t.colour).unwrap_or_else(|| PALETTE[0].to_string());
        for i in &mut t.items {
            i.repeat &= 127;
            if i.repeat == 0 {
                i.due = 0;
            }
        }
        // only the pre-release layout could hold more
        if schema == 0 && t.items.len() > ITEM_CAP {
            let extra = t.items.split_off(ITEM_CAP);
            // keep every step: the overflow is treated as done so nothing is dropped
            let now = now_ms();
            t.history.extend(extra.into_iter().map(|i| Done {
                id: i.id,
                text: i.text,
                detail: i.detail,
                created: i.created,
                completed: now,
                repeat_of: 0,
            }));
        }
    }
    let max_id = data
        .topics
        .iter()
        .flat_map(|t| {
            std::iter::once(t.id)
                .chain(t.items.iter().map(|i| i.id))
                .chain(t.history.iter().map(|d| d.id))
        })
        .max()
        .unwrap_or(0);
    data.next_id = data.next_id.max(max_id + 1);
    Ok(data)
}

/// Schema 2 widened the transparent margin around a card from 8 to 24 px,
/// so a stored window position moves by 16 px to keep the card where it was.
fn shift_positions(mut v: serde_json::Value, by: i64) -> serde_json::Value {
    if let Some(topics) = v.get_mut("topics").and_then(|t| t.as_array_mut()) {
        for t in topics {
            if let Some(p) = t.get_mut("position").and_then(|p| p.as_object_mut()) {
                for k in ["x", "y"] {
                    if let Some(n) = p.get(k).and_then(|n| n.as_i64()) {
                        p.insert(k.into(), (n + by).into());
                    }
                }
            }
        }
    }
    v
}

/// The pre-release layout: no `schema`, no ids, items as plain strings, no
/// history or note. Ids are assigned on the way through.
fn migrate_v0(v: serde_json::Value) -> Result<serde_json::Value> {
    use serde_json::{json, Value};
    let topics = v
        .get("topics")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Invalid("no topics array".into()))?;
    let mut next_id = 1u64;
    let now = now_ms();
    let mut out = Vec::new();
    for t in topics {
        let title = t.get("title").and_then(Value::as_str).unwrap_or("Topic");
        let colour = t
            .get("colour")
            .and_then(Value::as_str)
            .unwrap_or(PALETTE[0]);
        let tid = next_id;
        next_id += 1;
        let items: Vec<Value> = t
            .get("items")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|i| match i {
                        Value::String(s) => Some((s.clone(), String::new())),
                        Value::Object(o) => o.get("text").and_then(Value::as_str).map(|s| {
                            (
                                s.to_string(),
                                o.get("detail")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                            )
                        }),
                        _ => None,
                    })
                    .map(|(text, detail)| {
                        let id = next_id;
                        next_id += 1;
                        json!({ "id": id, "text": text, "detail": detail, "created": now })
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(json!({
            "id": tid, "title": title, "colour": colour, "archived": false,
            "items": items, "history": [], "note": "", "position": null
        }));
    }
    Ok(json!({
        "schema": SCHEMA, "next_id": next_id, "topics": out,
        "settings": v.get("settings").cloned().unwrap_or(json!({}))
    }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadSource {
    /// A fresh install: no data file existed.
    Fresh,
    /// The data file loaded normally.
    File,
    /// The data file was unreadable; this backup was used instead.
    Backup(PathBuf),
    /// The data file was unreadable and no backup was valid; the broken file
    /// was moved aside to this path and defaults were used.
    MovedAside(PathBuf),
}

pub fn backup_path(path: &Path, n: usize) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(format!(".{n}"));
    PathBuf::from(p)
}

fn read_data(path: &Path) -> Result<Data> {
    let bytes = std::fs::read(path)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)?;
    migrate(value)
}

/// Load the data file, falling back to the newest valid backup. Nothing is
/// ever deleted: a broken file with no usable backup is renamed, not replaced.
pub fn load(path: &Path) -> (Data, LoadSource) {
    if !path.exists() {
        return (Data::default(), LoadSource::Fresh);
    }
    if let Ok(d) = read_data(path) {
        return (d, LoadSource::File);
    }
    for n in 1..=BACKUPS {
        let bp = backup_path(path, n);
        if let Ok(d) = read_data(&bp) {
            return (d, LoadSource::Backup(bp));
        }
    }
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".corrupt-{}", now_ms()));
    let aside = PathBuf::from(aside);
    let _ = std::fs::rename(path, &aside);
    (Data::default(), LoadSource::MovedAside(aside))
}

/// Write to a temp file, rotate the last five versions, then rename into place.
pub fn write_atomic(path: &Path, data: &Data) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let bytes = serde_json::to_vec_pretty(data)?;
    {
        let mut f = std::fs::File::create(&tmp)?;
        use std::io::Write;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    if path.exists() {
        for n in (1..BACKUPS).rev() {
            let from = backup_path(path, n);
            if from.exists() {
                std::fs::rename(&from, backup_path(path, n + 1))?;
            }
        }
        std::fs::rename(path, backup_path(path, 1))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Debounced saver: the latest snapshot is written 300 ms after the last
/// change. No thread exists while nothing is pending.
#[derive(Clone)]
pub struct Saver {
    path: PathBuf,
    pending: Arc<Mutex<Option<Data>>>,
}

impl Saver {
    pub fn new(path: PathBuf) -> Self {
        Saver {
            path,
            pending: Arc::new(Mutex::new(None)),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn schedule(&self, snapshot: Data) {
        let mut p = self.pending.lock().unwrap();
        let was_pending = p.is_some();
        *p = Some(snapshot);
        drop(p);
        if !was_pending {
            let me = self.clone();
            std::thread::spawn(move || {
                std::thread::sleep(SAVE_DEBOUNCE);
                me.flush();
            });
        }
    }

    /// Write whatever is pending right now (used on quit).
    pub fn flush(&self) {
        let snapshot = self.pending.lock().unwrap().take();
        if let Some(d) = snapshot {
            if let Err(e) = write_atomic(&self.path, &d) {
                eprintln!("save failed: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Defaults without the example steps, so item tests start from empty topics.
    fn data() -> Data {
        let mut d = Data::default();
        for t in &mut d.topics {
            t.items.clear();
            t.note.clear();
        }
        d
    }

    #[test]
    fn defaults_are_three_generic_topics_with_one_example_each() {
        let d = Data::default();
        let titles: Vec<&str> = d.topics.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Work", "Home", "Side project"]);
        assert!(d.topics.iter().all(|t| t.items.len() == 1));
        assert!(!d.topics[1].items[0].detail.is_empty());
        assert!(!d.topics[2].note.is_empty());
        assert!(d.settings.autostart);
    }

    #[test]
    fn existing_file_wins_over_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scatterbrain.json");
        let mut mine = Data::default();
        mine.topics.clear();
        let id = mine.add_topic("Garden", "#5a9e3a");
        mine.add_item(id, "water the tomatoes", "", 5).unwrap();
        mine.settings.autostart = false;
        write_atomic(&path, &mine).unwrap();
        let (loaded, src) = load(&path);
        assert_eq!(src, LoadSource::File);
        assert_eq!(loaded, mine);
    }

    #[test]
    fn add_caps_at_three() {
        let mut d = data();
        let t = d.topics[0].id;
        for i in 0..3 {
            d.add_item(t, &format!("step {i}"), "", 10).unwrap();
        }
        assert!(matches!(
            d.add_item(t, "four", "", 10),
            Err(Error::TopicFull)
        ));
        assert!(matches!(
            d.add_item(t, "   ", "", 10),
            Err(Error::Invalid(_))
        ));
        assert_eq!(d.topics[0].items.len(), 3);
    }

    #[test]
    fn complete_moves_to_history_and_undo_restores_place() {
        let mut d = data();
        let t = d.topics[0].id;
        let a = d.add_item(t, "a", "", 1).unwrap();
        let b = d.add_item(t, "b", "detail", 2).unwrap();
        let c = d.add_item(t, "c", "", 3).unwrap();
        let done = d.complete_item(t, b, 100, 0).unwrap();
        assert_eq!(done.completed, 100);
        assert_eq!(
            d.topics[0].items.iter().map(|i| i.id).collect::<Vec<_>>(),
            [a, c]
        );
        assert_eq!(d.topics[0].last_done().unwrap().text, "b");
        d.undo_complete(t, b, 1).unwrap();
        assert_eq!(
            d.topics[0].items.iter().map(|i| i.id).collect::<Vec<_>>(),
            [a, b, c]
        );
        assert_eq!(d.topics[0].items[1].detail, "detail");
        assert!(d.topics[0].history.is_empty());
    }

    #[test]
    fn undo_refuses_when_list_refilled() {
        let mut d = data();
        let t = d.topics[0].id;
        let ids: Vec<u64> = (0..3)
            .map(|i| d.add_item(t, &format!("{i}"), "", 1).unwrap())
            .collect();
        d.complete_item(t, ids[0], 5, 0).unwrap();
        d.add_item(t, "new", "", 6).unwrap();
        assert!(matches!(
            d.undo_complete(t, ids[0], 0),
            Err(Error::TopicFull)
        ));
        assert_eq!(d.topics[0].history.len(), 1);
    }

    #[test]
    fn reorder_and_edit() {
        let mut d = data();
        let t = d.topics[0].id;
        let a = d.add_item(t, "a", "", 1).unwrap();
        let b = d.add_item(t, "b", "", 1).unwrap();
        let c = d.add_item(t, "c", "", 1).unwrap();
        d.reorder_items(t, &[c, a, b]).unwrap();
        assert_eq!(
            d.topics[0].items.iter().map(|i| i.id).collect::<Vec<_>>(),
            [c, a, b]
        );
        d.edit_item(t, a, " A ", " more ", 0).unwrap();
        assert_eq!(d.topics[0].items[1].text, "A");
        assert_eq!(d.topics[0].items[1].detail, "more");
        assert!(matches!(
            d.edit_item(t, 999, "x", "", 0),
            Err(Error::NoSuchItem)
        ));
    }

    #[test]
    fn archive_keeps_history_and_note() {
        let mut d = data();
        let t = d.topics[1].id;
        let a = d.add_item(t, "a", "", 1).unwrap();
        d.complete_item(t, a, 2, 0).unwrap();
        d.set_note(t, "ideas\n").unwrap();
        d.archive_topic(t).unwrap();
        assert_eq!(d.active_topics().count(), 2);
        assert_eq!(d.topic(t).unwrap().history.len(), 1);
        assert_eq!(d.topic(t).unwrap().note, "ideas");
        d.restore_topic(t).unwrap();
        assert_eq!(d.active_topics().count(), 3);
    }

    #[test]
    fn topics_reorder_rename_recolour() {
        let mut d = data();
        let ids: Vec<u64> = d.topics.iter().map(|t| t.id).collect();
        d.reorder_topics(&[ids[2], ids[0]]);
        assert_eq!(d.topics[0].id, ids[2]);
        assert_eq!(d.topics[1].id, ids[0]);
        assert_eq!(d.topics[2].id, ids[1]);
        d.rename_topic(ids[0], "Garden").unwrap();
        assert!(d.rename_topic(ids[0], " ").is_err());
        d.recolour_topic(ids[0], "ABC").unwrap();
        assert_eq!(d.topic(ids[0]).unwrap().colour, "#aabbcc");
        assert!(d.recolour_topic(ids[0], "#12345").is_err());
    }

    #[test]
    fn week_groups_newest_first() {
        let mut d = data();
        let t0 = d.topics[0].id;
        let t2 = d.topics[2].id;
        let now = 100 * WEEK_MS;
        let a = d.add_item(t2, "old", "", 1).unwrap();
        d.complete_item(t2, a, now - WEEK_MS - 1, 0).unwrap();
        let b = d.add_item(t0, "b", "", 1).unwrap();
        d.complete_item(t0, b, now - 1000, 0).unwrap();
        let c = d.add_item(t0, "c", "", 1).unwrap();
        d.complete_item(t0, c, now - 10, 0).unwrap();
        let week = d.done_this_week(now);
        assert_eq!(week.len(), 1);
        assert_eq!(week[0].0.id, t0);
        assert_eq!(
            week[0]
                .1
                .iter()
                .map(|x| x.text.as_str())
                .collect::<Vec<_>>(),
            ["c", "b"]
        );
    }

    #[test]
    fn atomic_write_rotates_five_backups() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scatterbrain.json");
        let mut d = data();
        for i in 0..8 {
            d.settings.opacity = 70 + i;
            write_atomic(&path, &d).unwrap();
        }
        assert!(path.exists());
        assert!(!backup_path(&path, 6).exists());
        for n in 1..=5 {
            let b = read_data(&backup_path(&path, n)).unwrap();
            assert_eq!(b.settings.opacity, 77 - n as u8);
        }
        assert!(!dir.path().join("scatterbrain.json.tmp").exists());
    }

    #[test]
    fn corrupt_file_falls_back_to_newest_valid_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scatterbrain.json");
        let mut d = data();
        d.settings.opacity = 80;
        write_atomic(&path, &d).unwrap();
        d.settings.opacity = 90;
        write_atomic(&path, &d).unwrap();
        // the corrupt write bypasses rotation, so backup 1 still holds 80
        std::fs::write(&path, b"{ not json").unwrap();
        let (loaded, src) = load(&path);
        assert_eq!(loaded.settings.opacity, 80);
        assert_eq!(src, LoadSource::Backup(backup_path(&path, 1)));
    }

    #[test]
    fn corrupt_file_without_backups_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scatterbrain.json");
        std::fs::write(&path, b"garbage").unwrap();
        let (loaded, src) = load(&path);
        assert_eq!(loaded.topics.len(), 3);
        match src {
            LoadSource::MovedAside(p) => {
                assert!(p.exists());
                assert!(!path.exists());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn fresh_when_missing() {
        let dir = tempfile::tempdir().unwrap();
        let (_, src) = load(&dir.path().join("none.json"));
        assert_eq!(src, LoadSource::Fresh);
    }

    #[test]
    fn migrates_v0_layout() {
        let v: serde_json::Value = serde_json::from_str(
            r##"{"topics":[{"title":"Old","colour":"#abc","items":["one",{"text":"two","detail":"d"},"three","four"]}],
                "settings":{"opacity":200,"scale":77}}"##,
        )
        .unwrap();
        let d = migrate(v).unwrap();
        assert_eq!(d.schema, SCHEMA);
        assert_eq!(d.topics[0].title, "Old");
        assert_eq!(d.topics[0].colour, "#aabbcc");
        assert_eq!(d.topics[0].items.len(), 3);
        assert_eq!(d.topics[0].items[1].detail, "d");
        assert_eq!(d.topics[0].history.len(), 1, "fourth item kept as history");
        assert_eq!(d.settings.opacity, 100);
        assert_eq!(d.settings.scale, 100);
    }

    #[test]
    fn schema_one_positions_move_with_the_wider_margin() {
        let v: serde_json::Value = serde_json::from_str(
            r##"{"schema":1,"next_id":3,"topics":[{"id":1,"title":"A","colour":"#aabbcc","position":{"x":768,"y":8}},
                {"id":2,"title":"B","colour":"#aabbcc"}],"settings":{}}"##,
        )
        .unwrap();
        let d = migrate(v).unwrap();
        assert_eq!(d.schema, 2);
        assert_eq!(d.topics[0].position, Some(Position { x: 752, y: -8 }));
        assert_eq!(d.topics[1].position, None);
        assert!(d.settings.sound);
        assert_eq!(d.settings.volume, 40);
        assert_eq!(d.settings.celebration, Celebration::Normal);
        assert_eq!(d.next_id, 3);
    }

    // 2026-12-16, a Wednesday
    const WED: i32 = 20_803;
    const MON_AND_WED: u8 = 1 | 4;

    #[test]
    fn day_numbers_match_the_calendar() {
        assert_eq!(day_number(1970, 1, 1), 0);
        assert_eq!(day_number(2000, 3, 1), 11_017);
        assert_eq!(day_number(2026, 12, 16), WED);
        assert_eq!(day_number(2028, 3, 1) - day_number(2028, 2, 28), 2);
        assert_eq!(day_number(2027, 1, 1) - day_number(2026, 12, 31), 1);
    }

    #[test]
    fn next_due_finds_the_next_chosen_weekday() {
        assert_eq!(next_due(127, WED), WED + 1);
        assert_eq!(next_due(4, WED), WED + 7, "weekly on the same day");
        assert_eq!(next_due(MON_AND_WED, WED), WED + 5, "Monday comes first");
        assert_eq!(next_due(64, WED), WED + 4, "Sunday");
    }

    #[test]
    fn repeating_step_comes_back_once() {
        let mut d = data();
        let t = d.topics[0].id;
        let a = d.add_repeating(t, "stretch", "", 127, 1).unwrap();
        let listed = |d: &Data, day| d.topics[0].due_items(day).count();
        assert_eq!(listed(&d, WED), 1);
        // left undone for days it is still one step
        assert_eq!(listed(&d, WED + 3), 1);
        d.complete_item(t, a, 10, WED).unwrap();
        assert_eq!(listed(&d, WED), 0);
        assert_eq!(listed(&d, WED + 1), 1);
        d.complete_item(t, a, 20, WED + 1).unwrap();
        assert_eq!(listed(&d, WED + 1), 0);
        let h = &d.topics[0].history;
        assert_eq!(h.len(), 2);
        assert_ne!(h[0].id, h[1].id);
        // a clock set back by weeks does not hide it until then
        assert_eq!(listed(&d, WED - 30), 1);
    }

    #[test]
    fn repeating_steps_sit_on_top_and_do_not_count() {
        let mut d = data();
        let t = d.topics[0].id;
        for i in 0..3 {
            d.add_item(t, &format!("{i}"), "", 1).unwrap();
        }
        let a = d.add_repeating(t, "a", "", 1, 1).unwrap();
        let b = d.add_repeating(t, "b", "", 1, 1).unwrap();
        assert_eq!(d.topics[0].items.len(), 5);
        assert_eq!(d.topics[0].items[0].id, b);
        assert!(matches!(
            d.add_item(t, "four", "", 1),
            Err(Error::TopicFull)
        ));
        // it can only become an ordinary step when there is room
        assert!(matches!(
            d.edit_item(t, a, "a", "", 0),
            Err(Error::TopicFull)
        ));
        let first = d.topics[0].items[2].id;
        d.complete_item(t, first, 5, WED).unwrap();
        d.edit_item(t, a, "a", "", 0).unwrap();
        let back = migrate(serde_json::to_value(&d).unwrap()).unwrap();
        assert_eq!(back, d);
    }

    #[test]
    fn undo_lists_a_repeating_step_again() {
        let mut d = data();
        let t = d.topics[0].id;
        let a = d.add_repeating(t, "a", "x", 4, 1).unwrap();
        for i in 0..3 {
            d.add_item(t, &format!("{i}"), "", 1).unwrap();
        }
        let before = d.topics[0].clone();
        let done = d.complete_item(t, a, 10, WED).unwrap();
        d.undo_complete(t, done.id, 0).unwrap();
        assert_eq!(d.topics[0], before);
    }

    #[test]
    fn files_without_repeats_load_and_are_written_the_same() {
        let v: serde_json::Value = serde_json::from_str(
            r##"{"schema":2,"next_id":4,"topics":[{"id":1,"title":"A","colour":"#aabbcc",
                "items":[{"id":2,"text":"x","detail":"","created":5}],
                "history":[{"id":3,"text":"y","detail":"","created":5,"completed":6}]}],"settings":{}}"##,
        )
        .unwrap();
        let d = migrate(v.clone()).unwrap();
        assert_eq!(d.topics[0].items[0].repeat, 0);
        let out = serde_json::to_value(&d).unwrap();
        for k in ["items", "history"] {
            assert_eq!(out["topics"][0][k], v["topics"][0][k]);
        }
    }

    #[test]
    fn newer_schema_is_rejected() {
        let v = serde_json::json!({"schema": 99, "topics": []});
        assert!(matches!(migrate(v), Err(Error::Invalid(_))));
    }

    #[test]
    fn roundtrip_json() {
        let mut d = data();
        let t = d.topics[0].id;
        d.add_item(t, "x", "y", 1).unwrap();
        d.set_note(t, "n").unwrap();
        d.set_position(t, Some(Position { x: 10, y: -5 })).unwrap();
        let v = serde_json::to_value(&d).unwrap();
        let back = migrate(v).unwrap();
        assert_eq!(back, d);
    }

    #[test]
    fn saver_debounces_and_flushes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.json");
        let s = Saver::new(path.clone());
        let mut d = data();
        d.settings.opacity = 71;
        s.schedule(d.clone());
        d.settings.opacity = 72;
        s.schedule(d.clone());
        assert!(!path.exists(), "not written before the debounce window");
        for _ in 0..100 {
            if path.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(read_data(&path).unwrap().settings.opacity, 72);
        assert!(!backup_path(&path, 1).exists(), "one write, not two");
    }

    #[test]
    fn colour_normalisation() {
        assert_eq!(normalise_colour(" #ABC ").as_deref(), Some("#aabbcc"));
        assert_eq!(normalise_colour("123456").as_deref(), Some("#123456"));
        assert_eq!(normalise_colour("#12345g"), None);
        assert_eq!(normalise_colour(""), None);
    }
}
