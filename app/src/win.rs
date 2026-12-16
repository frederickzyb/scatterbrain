//! Small Win32 helpers: monitors, theme, autostart, shell.

use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.left < o.right && o.left < self.right && self.top < o.bottom && o.top < self.bottom
    }
}

impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

/// Work areas (desktop minus taskbar) of every monitor, primary first.
pub fn work_areas() -> Vec<Rect> {
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let out = &mut *(data as *mut Vec<(bool, Rect)>);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(m, &mut info) != 0 {
            out.push((info.dwFlags & MONITORINFOF_PRIMARY != 0, info.rcWork.into()));
        }
        1
    }
    let mut v: Vec<(bool, Rect)> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(cb),
            &mut v as *mut _ as LPARAM,
        );
    }
    v.sort_by_key(|(primary, _)| !primary);
    let mut areas: Vec<Rect> = v.into_iter().map(|(_, r)| r).collect();
    if areas.is_empty() {
        areas.push(Rect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        });
    }
    areas
}

/// Display scale of the primary monitor, 1.0 at 96 dpi.
pub fn system_scale() -> f32 {
    unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForSystem() as f32 / 96.0 }
}

/// Windows "apps use light theme" setting.
pub fn system_is_light() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .map(|v| v != 0)
        .unwrap_or(true)
}

/// Windows "animation effects" accessibility setting.
pub fn system_animations_enabled() -> bool {
    let mut on: BOOL = 1;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            &mut on as *mut BOOL as *mut core::ffi::c_void,
            0,
        );
    }
    on != 0
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
// where Task Manager notes which Run entries are switched off
const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const RUN_NAME: &str = "Scatterbrain";

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

/// Task names are shared by every user of the PC, so it carries the user name.
/// The uninstaller builds the same name.
fn task_name() -> String {
    format!("Scatterbrain-{}", env("USERNAME"))
}

// Runs schtasks without a console window; what it printed, if it succeeded.
fn schtasks(args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(format!(r"{}\System32\schtasks.exe", env("SystemRoot")))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;")
}

// The task exists and starts this copy. schtasks prints in the console's code
// page, so a path with other letters cannot be compared and counts as right.
fn task_is_ours(exe: &str) -> bool {
    schtasks(&["/query", "/tn", &task_name(), "/xml"])
        .is_some_and(|xml| !exe.is_ascii() || xml.contains(&escape(exe)))
}

/// A task that starts the app when this user logs in. Explorer holds back the
/// programs in the Run key for a while after login, Task Scheduler does not.
/// A trigger for one's own logon needs no admin rights.
fn task_xml(exe: &str, user: &str) -> String {
    let (exe, user) = (escape(exe), escape(user));
    // priority 5 is normal, the default for tasks is below normal
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts Scatterbrain at login.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author">
    <UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel>
  </Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>--login</Arguments></Exec></Actions>
</Task>"#
    )
}

fn create_task(exe: &str) -> bool {
    let xml = task_xml(exe, &format!(r"{}\{}", env("USERDOMAIN"), env("USERNAME")));
    let file = std::env::temp_dir().join(format!("scatterbrain-task-{}.xml", std::process::id()));
    let bytes: Vec<u8> = std::iter::once(0xFEFF)
        .chain(xml.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let path = file.display().to_string();
    let ok = std::fs::write(&file, bytes).is_ok()
        && schtasks(&["/create", "/tn", &task_name(), "/xml", &path, "/f"]).is_some();
    std::fs::remove_file(&file).ok();
    ok
}

/// Make Windows start the app at login, or not. Runs on a worker thread; the
/// latest wish wins. A task that already exists is left as it is, and the Run
/// key only stays in use where Windows refuses the task.
pub fn set_autostart(on: bool) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;
    static WANTED: AtomicBool = AtomicBool::new(false);
    static BUSY: Mutex<()> = Mutex::new(());
    WANTED.store(on, Ordering::SeqCst);
    std::thread::spawn(|| {
        let _one_at_a_time = BUSY.lock().unwrap();
        if let Err(e) = apply_autostart(WANTED.load(Ordering::SeqCst)) {
            crate::trace(|| format!("autostart: {e}"));
        }
    });
}

fn apply_autostart(on: bool) -> std::io::Result<()> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let exe = std::env::current_exe()?.display().to_string();
    let task = on && (task_is_ours(&exe) || create_task(&exe));
    crate::trace(|| format!("autostart wanted={on} task={task}"));
    if !on {
        schtasks(&["/delete", "/tn", &task_name(), "/f"]);
    }
    let user = RegKey::predef(HKEY_CURRENT_USER);
    // a fresh profile may not have the Run key yet, so create it rather than open it
    let (run, _) = user.create_subkey(RUN_KEY)?;
    if on && !task {
        return run.set_value(RUN_NAME, &format!("\"{exe}\" --login"));
    }
    run.delete_value(RUN_NAME).ok();
    if let Ok(k) = user.open_subkey_with_flags(APPROVED_KEY, winreg::enums::KEY_SET_VALUE) {
        k.delete_value(RUN_NAME).ok();
    }
    Ok(())
}

/// The Run entry was switched off in Task Manager. The task must not bring it
/// back when it replaces that entry.
pub fn autostart_off_in_task_manager() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(APPROVED_KEY)
        .and_then(|k| k.get_raw_value(RUN_NAME))
        .is_ok_and(|v| v.bytes.first().is_some_and(|b| b & 1 == 1))
}

/// Today in local time, as a day number.
pub fn today() -> i32 {
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    scatterbrain_core::day_number(t.wYear as i32, t.wMonth as u32, t.wDay as u32)
}

/// Explorer has put up the desktop and the taskbar.
pub fn desktop_ready() -> bool {
    let tray = wide("Shell_TrayWnd");
    unsafe {
        !GetShellWindow().is_null() && !FindWindowW(tray.as_ptr(), std::ptr::null()).is_null()
    }
}

/// Processor time since boot over all cores, idle and total.
pub fn cpu_times() -> (u64, u64) {
    use windows_sys::Win32::System::Threading::GetSystemTimes;
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut idle, mut kernel, mut user) = (zero, zero, zero);
    unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    let n = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    // kernel time includes the idle time
    (n(idle), n(kernel) + n(user))
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Open a folder or a web address with whatever Windows uses for it.
pub fn open(target: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let op = wide("open");
    let p = wide(target);
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            p.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// True while "Show desktop" (Win+D) has raised the desktop over every window.
pub fn desktop_is_foreground() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_null() {
        return false;
    }
    matches!(class_name(fg).as_str(), "Progman" | "WorkerW")
}

pub fn set_dark_title_bar(hwnd: HWND, dark: bool) {
    use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
    let v: BOOL = dark as BOOL;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &v as *const BOOL as *const core::ffi::c_void,
            4,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_escapes_names() {
        let xml = task_xml(r"C:\Users\R&D\scatterbrain.exe", r"PC\R&D");
        assert!(xml.contains(r"<Command>C:\Users\R&amp;D\scatterbrain.exe</Command>"));
        assert_eq!(xml.matches(r"<UserId>PC\R&amp;D</UserId>").count(), 2);
    }
}
