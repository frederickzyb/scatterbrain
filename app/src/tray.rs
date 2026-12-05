//! Tray icon and its menu. Events are drained from the crate's channel by the
//! application whenever the message loop has processed messages.

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub const SHOW: &str = "show";
pub const HIDE: &str = "hide";
pub const NEW: &str = "new";
pub const WEEK: &str = "week";
pub const REPLAY: &str = "replay";
pub const LOCK: &str = "lock";
pub const SETTINGS: &str = "settings";
pub const AUTOSTART: &str = "autostart";
pub const QUIT: &str = "quit";

pub struct Tray {
    _icon: TrayIcon,
    lock: CheckMenuItem,
    autostart: CheckMenuItem,
}

impl Tray {
    pub fn new(lock: bool, autostart: bool) -> Self {
        let menu = Menu::new();
        let lock_item = CheckMenuItem::with_id(LOCK, "Lock positions", true, lock, None);
        let autostart_item =
            CheckMenuItem::with_id(AUTOSTART, "Start with Windows", true, autostart, None);
        menu.append_items(&[
            &MenuItem::with_id(SHOW, "Show all", true, None),
            &MenuItem::with_id(HIDE, "Hide all", true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(NEW, "New topic", true, None),
            &MenuItem::with_id(WEEK, "Done this week", true, None),
            &MenuItem::with_id(REPLAY, "Replay intro", true, None),
            &PredefinedMenuItem::separator(),
            &lock_item,
            &MenuItem::with_id(SETTINGS, "Settings", true, None),
            &autostart_item,
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(QUIT, "Quit", true, None),
        ])
        .expect("tray menu");
        let rgba = include_bytes!("../assets/tray32.rgba").to_vec();
        let icon = Icon::from_rgba(rgba, 32, 32).expect("tray icon");
        let tray = TrayIconBuilder::new()
            .with_tooltip("Scatterbrain")
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .build()
            .expect("tray");
        Tray {
            _icon: tray,
            lock: lock_item,
            autostart: autostart_item,
        }
    }

    pub fn set_lock(&self, on: bool) {
        self.lock.set_checked(on);
    }

    pub fn set_autostart(&self, on: bool) {
        self.autostart.set_checked(on);
    }

    pub fn lock_checked(&self) -> bool {
        self.lock.is_checked()
    }

    pub fn autostart_checked(&self) -> bool {
        self.autostart.is_checked()
    }

    pub fn drain() -> Vec<MenuId> {
        let mut v = Vec::new();
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            v.push(e.id);
        }
        v
    }
}
