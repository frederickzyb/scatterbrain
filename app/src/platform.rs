//! Win32 platform for Slint's software renderer. One HWND per Slint window,
//! layered windows with per-pixel alpha for the topic cards, and a plain
//! message loop that blocks whenever nothing animates, so idle CPU is zero.

use slint::platform::software_renderer::{
    PremultipliedRgbaColor, RepaintBufferType, SoftwareRenderer, TargetPixel,
};
use slint::platform::{
    Clipboard, EventLoopProxy, Key, Platform, PlatformError, PointerEventButton, WindowAdapter,
    WindowEvent, WindowProperties,
};
use slint::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize, SharedString};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, INFINITE};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS_NAME: &[u16] = &[
    b'S' as u16,
    b'c' as u16,
    b'a' as u16,
    b't' as u16,
    b't' as u16,
    b'e' as u16,
    b'r' as u16,
    b'b' as u16,
    b'r' as u16,
    b'a' as u16,
    b'i' as u16,
    b'n' as u16,
    0,
];
pub const WM_APP_WAKE: u32 = WM_APP + 1;
pub const WM_APP_SHOW_ALL: u32 = WM_APP + 2;
pub const WM_APP_OPEN_SETTINGS: u32 = WM_APP + 3;
pub const WM_APP_OPEN_WEEK: u32 = WM_APP + 4;
pub const WM_APP_REPLAY: u32 = WM_APP + 5;
pub const WM_APP_QUIT: u32 = WM_APP + 6;
const WM_MOUSELEAVE: u32 = 0x02A3;

type Queue = Arc<Mutex<VecDeque<Box<dyn FnOnce() + Send>>>>;
type Handler = Box<dyn FnMut(AppEvent)>;
const CF_UNICODETEXT: u32 = 13;

/// Premultiplied BGRA, the layout GDI expects for a 32 bit DIB.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Bgra {
    pub b: u8,
    pub g: u8,
    pub r: u8,
    pub a: u8,
}

impl TargetPixel for Bgra {
    fn blend(&mut self, c: PremultipliedRgbaColor) {
        let a = (u8::MAX - c.alpha) as u16;
        self.r = (self.r as u16 * a / 255) as u8 + c.red;
        self.g = (self.g as u16 * a / 255) as u8 + c.green;
        self.b = (self.b as u16 * a / 255) as u8 + c.blue;
        self.a = (self.a as u16 + c.alpha as u16 - (self.a as u16 * c.alpha as u16) / 255) as u8;
    }
    fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Bgra { b, g, r, a: 255 }
    }
    fn background() -> Self {
        Bgra::default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WindowKind {
    /// Frameless, transparent, hidden from the taskbar.
    Widget,
    /// A normal decorated, non resizable window.
    Normal,
}

/// Z-order policy enforced in WM_WINDOWPOSCHANGING.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ZMode {
    /// Stays where the app put it, whatever Windows asks for.
    Pinned,
    Free,
}

#[derive(Clone, Debug)]
pub struct WindowSpec {
    pub kind: WindowKind,
    pub position: Option<PhysicalPosition>,
}

/// What the message loop hands to the application after each batch of messages.
#[derive(Clone, Debug)]
pub enum AppEvent {
    SettingsChanged,
    DisplayChanged,
    Focus(HWND, bool),
    PointerDown(HWND, i32, i32),
    PointerMove(HWND, i32, i32),
    PointerUp(HWND),
    ShowAll,
    OpenSettings,
    OpenWeek,
    Replay,
    Foreground,
    /// Messages were processed; a chance to drain tray and hotkey channels.
    Wake,
}

struct Dib {
    hdc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut Bgra,
    w: i32,
    h: i32,
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.hdc, self.old);
            DeleteObject(self.bmp as HGDIOBJ);
            DeleteDC(self.hdc);
        }
    }
}

pub struct Win32Window {
    window: slint::Window,
    renderer: SoftwareRenderer,
    pub kind: WindowKind,
    hwnd: Cell<HWND>,
    size: Cell<PhysicalSize>,
    dirty: Cell<bool>,
    visible: Cell<bool>,
    scale: Cell<f32>,
    dib: RefCell<Option<Dib>>,
    tracking: Cell<bool>,
    high_surrogate: Cell<Option<u16>>,
    pub z_mode: Cell<ZMode>,
}

impl Win32Window {
    pub fn hwnd(&self) -> HWND {
        self.hwnd.get()
    }

    pub fn outer_rect(&self) -> RECT {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe { GetWindowRect(self.hwnd.get(), &mut r) };
        r
    }

    pub fn move_to(&self, x: i32, y: i32) {
        unsafe {
            SetWindowPos(
                self.hwnd.get(),
                std::ptr::null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub fn set_z(&self, insert_after: HWND) {
        unsafe {
            SetWindowPos(
                self.hwnd.get(),
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn focus(&self) {
        unsafe {
            SetForegroundWindow(self.hwnd.get());
            SetFocus(self.hwnd.get());
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible.get()
    }

    fn create_hwnd(&self, spec: &WindowSpec) {
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let (style, ex) = match spec.kind {
                WindowKind::Widget => (WS_POPUP, WS_EX_LAYERED | WS_EX_TOOLWINDOW),
                WindowKind::Normal => (
                    WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
                    WS_EX_APPWINDOW,
                ),
            };
            let (x, y) = spec
                .position
                .map(|p| (p.x, p.y))
                .unwrap_or((CW_USEDEFAULT, CW_USEDEFAULT));
            let hwnd = CreateWindowExW(
                ex,
                CLASS_NAME.as_ptr(),
                CLASS_NAME.as_ptr(),
                style,
                x,
                y,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            assert!(!hwnd.is_null(), "CreateWindowExW failed");
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, self as *const Self as isize);
            self.hwnd.set(hwnd);
            let dpi = GetDpiForWindow(hwnd);
            let scale = dpi as f32 / 96.0;
            self.scale.set(scale);
            self.window.dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        }
    }

    /// Resize the HWND so its client area is `logical` at the current scale.
    fn apply_logical_size(&self, logical: LogicalSize) {
        let scale = self.scale.get();
        let phys = logical.to_physical(scale);
        if phys == self.size.get() || phys.width == 0 || phys.height == 0 {
            return;
        }
        unsafe {
            let (w, h) = self.outer_size_for(phys);
            SetWindowPos(
                self.hwnd.get(),
                std::ptr::null_mut(),
                0,
                0,
                w,
                h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        self.size.set(phys);
        *self.dib.borrow_mut() = None;
        self.dirty.set(true);
        if self.visible.get() {
            self.window
                .dispatch_event(WindowEvent::Resized { size: logical });
        }
    }

    fn outer_size_for(&self, client: PhysicalSize) -> (i32, i32) {
        if self.kind == WindowKind::Widget {
            return (client.width as i32, client.height as i32);
        }
        unsafe {
            let mut r = RECT {
                left: 0,
                top: 0,
                right: client.width as i32,
                bottom: client.height as i32,
            };
            let hwnd = self.hwnd.get();
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            AdjustWindowRectExForDpi(&mut r, style, 0, ex, GetDpiForWindow(hwnd));
            (r.right - r.left, r.bottom - r.top)
        }
    }

    fn ensure_dib(&self) -> bool {
        let size = self.size.get();
        let (w, h) = (size.width as i32, size.height as i32);
        if w == 0 || h == 0 {
            return false;
        }
        let mut dib = self.dib.borrow_mut();
        if dib.as_ref().is_some_and(|d| d.w == w && d.h == h) {
            return true;
        }
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let hdc = CreateCompatibleDC(screen);
            ReleaseDC(std::ptr::null_mut(), screen);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(
                hdc,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            assert!(!bmp.is_null(), "CreateDIBSection failed");
            let old = SelectObject(hdc, bmp as HGDIOBJ);
            *dib = Some(Dib {
                hdc,
                bmp,
                old,
                bits: bits as *mut Bgra,
                w,
                h,
            });
        }
        // the buffer is new, so the renderer must not assume previous content
        self.renderer
            .set_repaint_buffer_type(RepaintBufferType::NewBuffer);
        true
    }

    /// The next frame redraws everything, after the renderer drew something else.
    pub fn repaint_all(&self) {
        self.renderer
            .set_repaint_buffer_type(RepaintBufferType::NewBuffer);
        self.dirty.set(true);
    }

    pub fn render_if_dirty(&self) {
        if !self.dirty.replace(false) || !self.visible.get() {
            return;
        }
        if !self.ensure_dib() {
            return;
        }
        let dib = self.dib.borrow();
        let d = dib.as_ref().unwrap();
        let buf = unsafe { std::slice::from_raw_parts_mut(d.bits, (d.w * d.h) as usize) };
        self.renderer.render(buf, d.w as usize);
        self.renderer
            .set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
        self.present(d);
    }

    fn present(&self, d: &Dib) {
        unsafe {
            let hwnd = self.hwnd.get();
            if self.kind == WindowKind::Widget {
                let size = SIZE { cx: d.w, cy: d.h };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(
                    hwnd,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    &size,
                    d.hdc,
                    &src,
                    0,
                    &blend,
                    ULW_ALPHA,
                );
            } else {
                let dc = GetDC(hwnd);
                BitBlt(dc, 0, 0, d.w, d.h, d.hdc, 0, 0, SRCCOPY);
                ReleaseDC(hwnd, dc);
            }
        }
    }

    fn blit_on_paint(&self) {
        unsafe {
            let hwnd = self.hwnd.get();
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            if let Some(d) = self.dib.borrow().as_ref() {
                BitBlt(dc, 0, 0, d.w, d.h, d.hdc, 0, 0, SRCCOPY);
            }
            EndPaint(hwnd, &ps);
        }
    }

    fn logical(&self, lparam: LPARAM) -> LogicalPosition {
        let x = (lparam & 0xffff) as i16 as f32;
        let y = ((lparam >> 16) & 0xffff) as i16 as f32;
        let s = self.scale.get();
        LogicalPosition::new(x / s, y / s)
    }

    fn handle(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let hwnd = self.hwnd.get();
        match msg {
            WM_MOUSEMOVE => {
                if !self.tracking.replace(true) {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut t) };
                }
                let p = self.logical(lparam);
                self.window
                    .dispatch_event(WindowEvent::PointerMoved { position: p });
                let (x, y) = cursor_pos();
                push_event(AppEvent::PointerMove(hwnd, x, y));
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.tracking.set(false);
                self.window.dispatch_event(WindowEvent::PointerExited);
                Some(0)
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                unsafe {
                    SetCapture(hwnd);
                    if self.kind == WindowKind::Widget {
                        SetFocus(hwnd);
                    }
                }
                let p = self.logical(lparam);
                crate::trace(|| format!("wm-buttondown {:?} {:?}", hwnd, p));
                self.window.dispatch_event(WindowEvent::PointerPressed {
                    position: p,
                    button: button_of(msg),
                });
                if msg == WM_LBUTTONDOWN {
                    let (x, y) = cursor_pos();
                    push_event(AppEvent::PointerDown(hwnd, x, y));
                }
                Some(0)
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                unsafe { ReleaseCapture() };
                let p = self.logical(lparam);
                crate::trace(|| format!("wm-buttonup {:?} {:?}", hwnd, p));
                self.window.dispatch_event(WindowEvent::PointerReleased {
                    position: p,
                    button: button_of(msg),
                });
                if msg == WM_LBUTTONUP {
                    push_event(AppEvent::PointerUp(hwnd));
                }
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) & 0xffff) as i16 as f32 / 120.0;
                let mut pt = POINT {
                    x: (lparam & 0xffff) as i16 as i32,
                    y: ((lparam >> 16) & 0xffff) as i16 as i32,
                };
                unsafe { ScreenToClient(hwnd, &mut pt) };
                let s = self.scale.get();
                self.window.dispatch_event(WindowEvent::PointerScrolled {
                    position: LogicalPosition::new(pt.x as f32 / s, pt.y as f32 / s),
                    delta_x: 0.0,
                    delta_y: delta * 48.0,
                });
                Some(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = wparam as u16;
                if vk == VK_F4 && key_down(VK_MENU) && self.kind == WindowKind::Normal {
                    self.window.dispatch_event(WindowEvent::CloseRequested);
                    return Some(0);
                }
                if let Some(text) = key_text(vk) {
                    let repeat = lparam & (1 << 30) != 0;
                    let ev = if repeat {
                        WindowEvent::KeyPressRepeated { text }
                    } else {
                        WindowEvent::KeyPressed { text }
                    };
                    self.window.dispatch_event(ev);
                }
                Some(0)
            }
            WM_KEYUP | WM_SYSKEYUP => {
                if let Some(text) = key_text(wparam as u16) {
                    self.window
                        .dispatch_event(WindowEvent::KeyReleased { text });
                }
                Some(0)
            }
            WM_CHAR => {
                let unit = wparam as u16;
                let ch = match unit {
                    0xD800..=0xDBFF => {
                        self.high_surrogate.set(Some(unit));
                        return Some(0);
                    }
                    0xDC00..=0xDFFF => match self.high_surrogate.take() {
                        Some(hi) => char::decode_utf16([hi, unit]).next().and_then(|r| r.ok()),
                        None => None,
                    },
                    _ => char::from_u32(unit as u32),
                };
                if let Some(ch) = ch.filter(|c| !c.is_control()) {
                    let mut text = SharedString::new();
                    text.push_str(ch.encode_utf8(&mut [0; 4]));
                    self.window
                        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                    self.window
                        .dispatch_event(WindowEvent::KeyReleased { text });
                }
                Some(0)
            }
            WM_SETFOCUS => {
                self.window
                    .dispatch_event(WindowEvent::WindowActiveChanged(true));
                push_event(AppEvent::Focus(hwnd, true));
                Some(0)
            }
            WM_KILLFOCUS => {
                self.window
                    .dispatch_event(WindowEvent::WindowActiveChanged(false));
                push_event(AppEvent::Focus(hwnd, false));
                Some(0)
            }
            WM_CLOSE => {
                self.window.dispatch_event(WindowEvent::CloseRequested);
                Some(0)
            }
            WM_PAINT => {
                if self.kind == WindowKind::Normal {
                    self.blit_on_paint();
                } else {
                    unsafe { ValidateRect(hwnd, std::ptr::null()) };
                }
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            // the margin only carries glows and the shadow, so a click there
            // belongs to whichever card lies underneath
            WM_NCHITTEST if self.kind == WindowKind::Widget => {
                let x = (lparam & 0xffff) as i16 as i32;
                let y = ((lparam >> 16) & 0xffff) as i16 as i32;
                let r = self.outer_rect();
                let m = (crate::MARGIN as f32 * self.scale.get()) as i32;
                if x < r.left + m || x >= r.right - m || y < r.top + m || y >= r.bottom - m {
                    Some(HTTRANSPARENT as LRESULT)
                } else {
                    Some(HTCLIENT as LRESULT)
                }
            }
            WM_SETCURSOR => {
                if (lparam & 0xffff) as u32 == HTCLIENT {
                    unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_ARROW)) };
                    Some(1)
                } else {
                    None
                }
            }
            WM_DPICHANGED => {
                let dpi = (wparam & 0xffff) as u32;
                let scale = dpi as f32 / 96.0;
                let logical = self.size.get().to_logical(self.scale.get());
                self.scale.set(scale);
                self.window.dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: scale,
                });
                let r = unsafe { &*(lparam as *const RECT) };
                unsafe {
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        r.left,
                        r.top,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                self.size.set(PhysicalSize::new(0, 0));
                self.apply_logical_size(logical);
                Some(0)
            }
            WM_WINDOWPOSCHANGING => {
                // a click would raise the card over other windows
                if self.z_mode.get() == ZMode::Pinned {
                    let wp = unsafe { &mut *(lparam as *mut WINDOWPOS) };
                    wp.flags |= SWP_NOZORDER;
                }
                None
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                push_event(AppEvent::SettingsChanged);
                // the taskbar appeared, moved or changed its size
                if msg == WM_SETTINGCHANGE && wparam == SPI_SETWORKAREA as usize {
                    push_event(AppEvent::DisplayChanged);
                }
                None
            }
            WM_DISPLAYCHANGE => {
                push_event(AppEvent::DisplayChanged);
                None
            }
            WM_APP_SHOW_ALL => {
                push_event(AppEvent::ShowAll);
                Some(0)
            }
            WM_APP_OPEN_SETTINGS => {
                push_event(AppEvent::OpenSettings);
                Some(0)
            }
            WM_APP_OPEN_WEEK => {
                push_event(AppEvent::OpenWeek);
                Some(0)
            }
            WM_APP_REPLAY => {
                push_event(AppEvent::Replay);
                Some(0)
            }
            WM_APP_QUIT => {
                slint::quit_event_loop().ok();
                Some(0)
            }
            _ => None,
        }
    }
}

impl WindowAdapter for Win32Window {
    fn window(&self) -> &slint::Window {
        &self.window
    }

    fn size(&self) -> PhysicalSize {
        self.size.get()
    }

    fn renderer(&self) -> &dyn slint::platform::Renderer {
        &self.renderer
    }

    fn set_visible(&self, visible: bool) -> Result<(), PlatformError> {
        let hwnd = self.hwnd.get();
        if visible && !self.visible.get() {
            self.visible.set(true);
            self.dirty.set(true);
            // a layered window shows nothing until its first UpdateLayeredWindow
            self.render_if_dirty();
            unsafe {
                ShowWindow(
                    hwnd,
                    if self.kind == WindowKind::Widget {
                        SW_SHOWNA
                    } else {
                        SW_SHOW
                    },
                );
            }
        } else if !visible && self.visible.get() {
            self.visible.set(false);
            unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
        Ok(())
    }

    fn position(&self) -> Option<PhysicalPosition> {
        let r = self.outer_rect();
        Some(PhysicalPosition::new(r.left, r.top))
    }

    fn set_position(&self, position: slint::WindowPosition) {
        let p = position.to_physical(self.scale.get());
        self.move_to(p.x, p.y);
    }

    fn set_size(&self, size: slint::WindowSize) {
        self.apply_logical_size(size.to_logical(self.scale.get()));
    }

    fn request_redraw(&self) {
        self.dirty.set(true);
    }

    fn update_window_properties(&self, props: WindowProperties<'_>) {
        if self.kind == WindowKind::Normal {
            let title: Vec<u16> = props
                .title()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            unsafe { SetWindowTextW(self.hwnd.get(), title.as_ptr()) };
        }
        let c = props.layout_constraints();
        let preferred = c.preferred;
        if preferred.width > 0.0 && preferred.height > 0.0 {
            self.apply_logical_size(preferred);
        }
    }
}

fn button_of(msg: u32) -> PointerEventButton {
    match msg {
        WM_LBUTTONDOWN | WM_LBUTTONUP => PointerEventButton::Left,
        WM_RBUTTONDOWN | WM_RBUTTONUP => PointerEventButton::Right,
        _ => PointerEventButton::Middle,
    }
}

fn key_down(vk: u16) -> bool {
    unsafe { GetKeyState(vk as i32) as u16 & 0x8000 != 0 }
}

/// Non printable keys come from WM_KEYDOWN; letters and digits with Control
/// held come from here too, since WM_CHAR would turn them into control codes.
fn key_text(vk: u16) -> Option<SharedString> {
    let key = match vk {
        VK_RETURN => Key::Return,
        VK_TAB => {
            if key_down(VK_SHIFT) {
                Key::Backtab
            } else {
                Key::Tab
            }
        }
        VK_ESCAPE => Key::Escape,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_SHIFT => Key::Shift,
        VK_CONTROL => Key::Control,
        VK_MENU => Key::Alt,
        VK_LEFT => Key::LeftArrow,
        VK_RIGHT => Key::RightArrow,
        VK_UP => Key::UpArrow,
        VK_DOWN => Key::DownArrow,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_INSERT => Key::Insert,
        VK_F1 => Key::F1,
        VK_F2 => Key::F2,
        VK_F3 => Key::F3,
        VK_F4 => Key::F4,
        VK_F5 => Key::F5,
        VK_F6 => Key::F6,
        VK_F7 => Key::F7,
        VK_F8 => Key::F8,
        VK_F9 => Key::F9,
        VK_F10 => Key::F10,
        VK_F11 => Key::F11,
        VK_F12 => Key::F12,
        0x30..=0x39 | 0x41..=0x5A if key_down(VK_CONTROL) && !key_down(VK_MENU) => {
            let c = (vk as u8 as char).to_ascii_lowercase();
            let mut s = SharedString::new();
            s.push_str(c.encode_utf8(&mut [0; 4]));
            return Some(s);
        }
        _ => return None,
    };
    Some(key.into())
}

pub fn cursor_pos() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

struct Inner {
    windows: RefCell<Vec<Rc<Win32Window>>>,
    next_spec: RefCell<Option<WindowSpec>>,
    events: RefCell<VecDeque<AppEvent>>,
    queue: Queue,
    handler: RefCell<Option<Handler>>,
    thread_id: u32,
    start: Instant,
    // the clock behind timers and animations; see `steady`
    steady: Cell<u32>,
    clock: Cell<Duration>,
    stepped: Cell<Instant>,
    skipped: Cell<Duration>,
}

/// The longest step an animation makes per frame while the clock is steady.
const MAX_STEP: Duration = Duration::from_millis(40);

impl Inner {
    fn now(&self) -> Duration {
        if self.steady.get() > 0 {
            self.clock.get()
        } else {
            self.start.elapsed().saturating_sub(self.skipped.get())
        }
    }

    /// Advance the steady clock after a loop pass that meant to wait `waited`.
    fn step(&self, waited: Duration) {
        let now = Instant::now();
        let real = now - self.stepped.replace(now);
        self.clock
            .set(self.clock.get() + real.min(waited + MAX_STEP));
    }
}

/// While any part of the app holds the clock steady, a frame that takes long
/// slows timers and animations down instead of making them jump ahead.
pub fn steady(on: bool) {
    with_inner(|i| {
        if on {
            if i.steady.get() == 0 {
                i.clock.set(i.now());
                i.stepped.set(Instant::now());
            }
            i.steady.set(i.steady.get() + 1);
        } else {
            i.steady.set(i.steady.get() - 1);
            if i.steady.get() == 0 {
                i.skipped
                    .set(i.start.elapsed().saturating_sub(i.clock.get()));
            }
        }
    });
}

thread_local! {
    static INNER: RefCell<Option<Rc<Inner>>> = const { RefCell::new(None) };
}

fn with_inner<R>(f: impl FnOnce(&Rc<Inner>) -> R) -> R {
    INNER.with(|i| f(i.borrow().as_ref().expect("platform not set")))
}

fn push_event(e: AppEvent) {
    with_inner(|i| i.events.borrow_mut().push_back(e));
}

pub struct Win32Platform {
    inner: Rc<Inner>,
}

struct Proxy {
    queue: Queue,
    thread_id: u32,
}

impl EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        Ok(())
    }
    fn invoke_from_event_loop(
        &self,
        event: Box<dyn FnOnce() + Send>,
    ) -> Result<(), slint::EventLoopError> {
        self.queue.lock().unwrap().push_back(event);
        unsafe { PostThreadMessageW(self.thread_id, WM_APP_WAKE, 0, 0) };
        Ok(())
    }
}

unsafe extern "system" fn foreground_hook(
    _hook: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    push_event(AppEvent::Foreground);
}

/// Install the platform. Call once, before any Slint component is created.
pub fn install() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: LoadIconW(hinst, std::ptr::without_provenance(1)),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: CLASS_NAME.as_ptr(),
        };
        RegisterClassW(&class);
    }
    let inner = Rc::new(Inner {
        windows: RefCell::new(Vec::new()),
        next_spec: RefCell::new(None),
        events: RefCell::new(VecDeque::new()),
        queue: Arc::new(Mutex::new(VecDeque::new())),
        handler: RefCell::new(None),
        thread_id: unsafe { GetCurrentThreadId() },
        start: Instant::now(),
        steady: Cell::new(0),
        clock: Cell::new(Duration::ZERO),
        stepped: Cell::new(Instant::now()),
        skipped: Cell::new(Duration::ZERO),
    });
    INNER.with(|i| *i.borrow_mut() = Some(inner.clone()));
    slint::platform::set_platform(Box::new(Win32Platform { inner })).expect("set platform");
    unsafe {
        use windows_sys::Win32::UI::Accessibility::SetWinEventHook;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT,
        };
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            std::ptr::null_mut(),
            Some(foreground_hook),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
    }
}

// Test hook: extra milliseconds per animated frame, to act like a busy PC.
fn slow_frames() -> Duration {
    let ms = std::env::var("SCATTERBRAIN_SLOW_FRAMES").ok();
    Duration::from_millis(ms.and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// The first top-level window of this app's class, from any process.
pub fn find_existing() -> HWND {
    unsafe { FindWindowW(CLASS_NAME.as_ptr(), std::ptr::null()) }
}

/// Describe the next window that Slint will ask the platform to create.
pub fn next_window(spec: WindowSpec) {
    with_inner(|i| *i.next_spec.borrow_mut() = Some(spec));
}

/// The application's handler for loop events, called between message batches.
pub fn set_handler(h: impl FnMut(AppEvent) + 'static) {
    with_inner(|i| *i.handler.borrow_mut() = Some(Box::new(h)));
}

pub fn adapter_of(window: &slint::Window) -> Option<Rc<Win32Window>> {
    with_inner(|i| {
        i.windows
            .borrow()
            .iter()
            .find(|w| std::ptr::eq(&w.window, window))
            .cloned()
    })
}

pub fn adapter_by_hwnd(hwnd: HWND) -> Option<Rc<Win32Window>> {
    with_inner(|i| {
        i.windows
            .borrow()
            .iter()
            .find(|w| w.hwnd.get() == hwnd)
            .cloned()
    })
}

impl Platform for Win32Platform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let spec = self
            .inner
            .next_spec
            .borrow_mut()
            .take()
            .unwrap_or(WindowSpec {
                kind: WindowKind::Normal,
                position: None,
            });
        let w = Rc::new_cyclic(|weak: &std::rc::Weak<Win32Window>| Win32Window {
            window: slint::Window::new(weak.clone()),
            renderer: SoftwareRenderer::new_with_repaint_buffer_type(RepaintBufferType::NewBuffer),
            kind: spec.kind,
            hwnd: Cell::new(std::ptr::null_mut()),
            size: Cell::new(PhysicalSize::new(0, 0)),
            dirty: Cell::new(false),
            visible: Cell::new(false),
            scale: Cell::new(1.0),
            dib: RefCell::new(None),
            tracking: Cell::new(false),
            high_surrogate: Cell::new(None),
            z_mode: Cell::new(ZMode::Free),
        });
        w.create_hwnd(&spec);
        self.inner.windows.borrow_mut().push(w.clone());
        Ok(w)
    }

    fn run_event_loop(&self) -> Result<(), PlatformError> {
        let inner = &self.inner;
        let slow = slow_frames();
        let mut timeout = 0;
        loop {
            inner.step(Duration::from_millis(timeout as u64));
            slint::platform::update_timers_and_animations();
            let mut any = false;
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_QUIT {
                        return Ok(());
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                    any = true;
                }
            }
            if any {
                push_event(AppEvent::Wake);
            }
            // thread-safe invocations, then app-level events
            loop {
                let job = inner.queue.lock().unwrap().pop_front();
                match job {
                    Some(job) => job(),
                    None => break,
                }
            }
            let mut pending: Vec<AppEvent> = inner.events.borrow_mut().drain(..).collect();
            if !pending.is_empty() {
                if let Some(h) = inner.handler.borrow_mut().as_mut() {
                    for e in pending.drain(..) {
                        h(e);
                    }
                }
            }
            slint::platform::update_timers_and_animations();
            let windows: Vec<Rc<Win32Window>> = inner.windows.borrow().clone();
            for w in &windows {
                w.render_if_dirty();
            }
            let animating = windows
                .iter()
                .any(|w| w.visible.get() && w.window.has_active_animations());
            if animating && !slow.is_zero() {
                std::thread::sleep(slow);
            }
            timeout = if animating {
                8
            } else {
                slint::platform::duration_until_next_timer_update()
                    .map(|d| d.as_millis().min(u32::MAX as u128 - 1) as u32)
                    .unwrap_or(INFINITE)
            };
            unsafe {
                MsgWaitForMultipleObjectsEx(
                    0,
                    std::ptr::null(),
                    timeout,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            }
        }
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Proxy {
            queue: self.inner.queue.clone(),
            thread_id: self.inner.thread_id,
        }))
    }

    fn duration_since_start(&self) -> std::time::Duration {
        self.inner.now()
    }

    fn set_clipboard_text(&self, text: &str, _clipboard: Clipboard) {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return;
            }
            EmptyClipboard();
            let bytes = wide.len() * 2;
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if !h.is_null() {
                let p = GlobalLock(h) as *mut u16;
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                GlobalUnlock(h);
                SetClipboardData(CF_UNICODETEXT, h as HANDLE);
            }
            CloseClipboard();
        }
    }

    fn clipboard_text(&self, _clipboard: Clipboard) -> Option<String> {
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return None;
            }
            let h = GetClipboardData(CF_UNICODETEXT);
            let mut out = None;
            if !h.is_null() {
                let p = GlobalLock(h as HGLOBAL) as *const u16;
                if !p.is_null() {
                    let mut len = 0;
                    while *p.add(len) != 0 {
                        len += 1;
                    }
                    out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)));
                    GlobalUnlock(h as HGLOBAL);
                }
            }
            CloseClipboard();
            out
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Win32Window;
    if !ptr.is_null() {
        if let Some(r) = (*ptr).handle(msg, wparam, lparam) {
            return r;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
