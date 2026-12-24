use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use windows::core::{Error, PCWSTR};

use crate::i18n::{Language, Strings};
use crate::settings_ui::theme::{
    COLOR_ACCENT, COLOR_ACCENT_SOFT, COLOR_CARD_BG, COLOR_CARD_BORDER, COLOR_DIVIDER,
    COLOR_TEXT_MUTED, COLOR_TEXT_PRIMARY, COLOR_TEXT_SECONDARY, COLOR_TOAST_BG,
    COLOR_TOAST_BODY, COLOR_TOAST_BORDER, COLOR_TOAST_TITLE,
};
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, E_FAIL,
    HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, ShellExecuteW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, LoadIconW, PostMessageW, SetCursor, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, GWLP_USERDATA, HICON, HTCLIENT,
    HWND_MESSAGE, HWND_TOPMOST, IDC_ARROW, IDI_APPLICATION, MSG, SW_HIDE, SW_SHOW,
    SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOACTIVATE, WA_INACTIVE, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_ACTIVATE, WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR,
    WM_TIMER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const TRAY_ID: u32 = 1;
const WM_TRAY_ICON: u32 = WM_APP + 10;
const WM_SHOW_TOAST: u32 = WM_APP + 11;
const TRAY_WINDOW_CLASS: &str = "RostfunkTrayWindowClass";
const TRAY_WINDOW_TITLE: &str = "RostfunkTray";
const TOAST_WINDOW_CLASS: &str = "RostfunkToastWindowClass";
const TOOLTIP: &str = "Rostfunk";
const TOAST_TIMER_ID: usize = 1;
const TOAST_WIDTH: i32 = 380;
const TOAST_MARGIN: i32 = 16;

const POPUP_WINDOW_CLASS: &str = "RostfunkTrayPopupClass";
const POPUP_WIDTH: i32 = 248;
const POPUP_PAD_Y: i32 = 6;
const POPUP_ITEM_HEIGHT: i32 = 34;
const POPUP_HEADER_HEIGHT: i32 = 30;
const POPUP_SEPARATOR_HEIGHT: i32 = 9;
const VK_ESCAPE: u32 = 0x1B;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_ROUND: i32 = 2;

const DT_LEFT: u32 = 0x0000;
const DT_VCENTER: u32 = 0x0004;
const DT_WORDBREAK: u32 = 0x0010;
const DT_SINGLELINE: u32 = 0x0020;
const DT_CALCRECT: u32 = 0x0400;
const DT_NOPREFIX: u32 = 0x0800;
const DT_END_ELLIPSIS: u32 = 0x8000;
const TRANSPARENT: i32 = 1;
const SPI_GETWORKAREA: u32 = 48;

static TOAST_HWND: AtomicIsize = AtomicIsize::new(0);
static TOAST_CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);
static POPUP_CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);
static TOAST_TITLE: Mutex<String> = Mutex::new(String::new());
static TOAST_BODY: Mutex<String> = Mutex::new(String::new());

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const AUTOSTART_NAME: &str = "Rostfunk";

const ID_STATUS: u32 = 1000;
const ID_DISCONNECT: u32 = 1002;
const ID_QUIT: u32 = 1003;
const ID_INSTALL_UPDATE: u32 = 1005;
const ID_OPEN_SETTINGS: u32 = 1006;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(module_name: *const u16) -> *mut c_void;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(window_class: *const WndClassW) -> u16;
    fn GetDC(hwnd: HWND) -> *mut c_void;
    fn ReleaseDC(hwnd: HWND, hdc: *mut c_void) -> i32;
    fn GetDpiForWindow(hwnd: HWND) -> u32;
    fn SetTimer(hwnd: HWND, id_event: usize, elapse: u32, timer_func: *const c_void) -> usize;
    fn KillTimer(hwnd: HWND, id_event: usize) -> i32;
    fn InvalidateRect(hwnd: HWND, rect: *const RECT, erase: i32) -> i32;
    fn BeginPaint(hwnd: HWND, paint: *mut PaintStruct) -> *mut c_void;
    fn EndPaint(hwnd: HWND, paint: *const PaintStruct) -> i32;
    fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> i32;
    fn SystemParametersInfoW(
        uiaction: u32,
        uiparam: u32,
        pvparam: *mut c_void,
        fwinini: u32,
    ) -> i32;
    fn DrawIconEx(
        hdc: *mut c_void,
        x: i32,
        y: i32,
        hicon: *mut c_void,
        cx: i32,
        cy: i32,
        istep: u32,
        hbrflickerfree: *mut c_void,
        flags: u32,
    ) -> i32;
    fn MonitorFromPoint(point: POINT, flags: u32) -> *mut c_void;
    fn GetMonitorInfoW(monitor: *mut c_void, info: *mut MonitorInfo) -> i32;
    fn SetFocus(hwnd: HWND) -> HWND;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        attribute: u32,
        value: *const c_void,
        size: u32,
    ) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateFontW(
        c_height: i32,
        c_width: i32,
        c_escapement: i32,
        c_orientation: i32,
        c_weight: i32,
        b_italic: u32,
        b_underline: u32,
        b_strike_out: u32,
        i_char_set: u32,
        i_out_precision: u32,
        i_clip_precision: u32,
        i_quality: u32,
        i_pitch_and_family: u32,
        psz_face_name: *const u16,
    ) -> *mut c_void;
    fn CreateSolidBrush(color: u32) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn FillRect(hdc: *mut c_void, rect: *const RECT, brush: *mut c_void) -> i32;
    fn FrameRect(hdc: *mut c_void, rect: *const RECT, brush: *mut c_void) -> i32;
    fn CreatePen(style: i32, width: i32, color: u32) -> *mut c_void;
    fn RoundRect(
        hdc: *mut c_void,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn DrawTextW(
        hdc: *mut c_void,
        text: *const u16,
        count: i32,
        rect: *mut RECT,
        format: u32,
    ) -> i32;
}

#[repr(C)]
struct PaintStruct {
    hdc: *mut c_void,
    f_erase: i32,
    rc_paint: RECT,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
struct WndClassW {
    style: u32,
    window_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    class_extra: i32,
    window_extra: i32,
    instance: HINSTANCE,
    icon: *mut c_void,
    cursor: *mut c_void,
    background_brush: *mut c_void,
    menu_name: *const u16,
    class_name: *const u16,
}

#[repr(C)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: RECT,
    rc_work: RECT,
    dw_flags: u32,
}

struct PopupItem {
    id: u32,
    text: String,
    enabled: bool,
    separator: bool,
    header: bool,
}

struct PopupState {
    items: Vec<PopupItem>,
    rects: Vec<RECT>,
    hover: Option<usize>,
    chosen: Option<u32>,
    dismissed: bool,
    dpi: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayStatus {
    Ready,
    Connected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Disconnect,
    OpenSettings,
    InstallUpdate,
    Quit,
}

struct SharedState {
    sender: mpsc::Sender<TrayAction>,
    receiver: Mutex<Option<mpsc::Receiver<TrayAction>>>,
    connected: AtomicBool,
    update_version: Mutex<Option<String>>,
    language: Mutex<Language>,
    last_notification: Mutex<Option<Instant>>,
    pending_toast: Mutex<Option<(String, String)>>,
}

static TRAY_STATE: OnceLock<Weak<SharedState>> = OnceLock::new();

#[derive(Clone)]
pub struct Tray {
    hwnd: HWND,
    state: Arc<SharedState>,
}

// The HWND is only used with thread-safe window messages and Shell_NotifyIconW.
unsafe impl Send for Tray {}
unsafe impl Sync for Tray {}

impl Tray {
    pub fn new(_owner: HWND, language: Language) -> Result<Self, Error> {
        let (sender, receiver) = mpsc::channel();
        let state = Arc::new(SharedState {
            sender,
            receiver: Mutex::new(Some(receiver)),
            connected: AtomicBool::new(false),
            update_version: Mutex::new(None),
            language: Mutex::new(language),
            last_notification: Mutex::new(None),
            pending_toast: Mutex::new(None),
        });

        TRAY_STATE
            .set(Arc::downgrade(&state))
            .map_err(|_| {
                Error::new(
                    E_FAIL,
                    Strings::for_language(language).tray_already_initialized,
                )
            })?;

        let hwnd = create_tray_window()?;
        add_icon(hwnd)?;

        Ok(Self { hwnd, state })
    }

    pub fn actions(&self) -> mpsc::Receiver<TrayAction> {
        let mut receiver = self
            .state
            .receiver
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match receiver.take() {
            Some(receiver) => receiver,
            None => {
                let (_sender, receiver) = mpsc::channel();
                receiver
            }
        }
    }

    pub fn set_status(&self, status: TrayStatus) {
        self.state.connected.store(
            matches!(status, TrayStatus::Connected),
            Ordering::SeqCst,
        );
    }

    pub fn set_update_version(&self, version: Option<String>) {
        let mut guard = self
            .state
            .update_version
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = version;
    }

    pub fn set_language(&self, language: Language) {
        let mut guard = self
            .state
            .language
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = language;
    }

    pub fn language(&self) -> Language {
        *self
            .state
            .language
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn notify_info(&self, title: &str, body: &str) {
        const COOLDOWN: Duration = Duration::from_secs(15);
        {
            let mut last = self
                .state
                .last_notification
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let now = Instant::now();
            if let Some(previous) = *last {
                if now.duration_since(previous) < COOLDOWN {
                    return;
                }
            }
            *last = Some(now);
        }
        {
            let mut pending = self
                .state
                .pending_toast
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *pending = Some((title.to_string(), body.to_string()));
        }
        let _ = unsafe { PostMessageW(Some(self.hwnd), WM_SHOW_TOAST, WPARAM(0), LPARAM(0)) };
    }
}

fn show_pending_toast() {
    let Some(state) = TRAY_STATE.get().and_then(Weak::upgrade) else {
        return;
    };
    let Some((title, body)) = state
        .pending_toast
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
    else {
        return;
    };
    show_toast(title, body);
}

fn ensure_toast_window() -> Option<HWND> {
    let existing = TOAST_HWND.load(Ordering::SeqCst);
    if existing != 0 {
        return Some(HWND(existing as *mut c_void));
    }
    if !TOAST_CLASS_REGISTERED.load(Ordering::SeqCst) {
        let class_name = wide(TOAST_WINDOW_CLASS);
        let instance = HINSTANCE(unsafe { GetModuleHandleW(ptr::null()) });
        let window_class = WndClassW {
            style: 0,
            window_proc: toast_window_proc,
            class_extra: 0,
            window_extra: 0,
            instance,
            icon: ptr::null_mut(),
            cursor: ptr::null_mut(),
            background_brush: ptr::null_mut(),
            menu_name: ptr::null(),
            class_name: class_name.as_ptr(),
        };
        unsafe {
            let atom = RegisterClassW(&window_class);
            if atom == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                eprintln!("[Rostfunk] Toast-Fensterklasse konnte nicht registriert werden");
                return None;
            }
        }
        TOAST_CLASS_REGISTERED.store(true, Ordering::SeqCst);
    }
    let class_name = wide(TOAST_WINDOW_CLASS);
    let title = wide("Rostfunk");
    let instance = HINSTANCE(unsafe { GetModuleHandleW(ptr::null()) });
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            TOAST_WIDTH,
            120,
            None,
            None,
            Some(instance),
            None,
        )
    };
    match created {
        Ok(hwnd) => {
            TOAST_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
            Some(hwnd)
        }
        Err(error) => {
            eprintln!("[Rostfunk] Toast-Fenster konnte nicht erstellt werden: {error:?}");
            None
        }
    }
}

fn create_toast_font(height: i32, weight: i32) -> *mut c_void {
    let face = wide("Segoe UI");
    unsafe {
        CreateFontW(
            -height, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr(),
        )
    }
}

fn show_toast(title: String, body: String) {
    {
        *TOAST_TITLE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = title;
        *TOAST_BODY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = body;
    }
    let Some(hwnd) = ensure_toast_window() else {
        return;
    };
    let raw_dpi = unsafe { GetDpiForWindow(hwnd) };
    let dpi = if raw_dpi == 0 { 96 } else { raw_dpi };
    let s = |value: i32| ((value as f64) * (dpi as f64) / 96.0).round() as i32;
    let width = s(TOAST_WIDTH);
    let margin = s(TOAST_MARGIN);
    let padding = s(16);
    let icon_offset = s(34);
    let title_height = s(24);
    let gap = s(6);

    let body = TOAST_BODY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let body_wide = wide(&body);
    let hdc = unsafe { GetDC(HWND::default()) };
    let mut body_height = s(18);
    if !hdc.is_null() {
        let font = create_toast_font(s(14), 400);
        unsafe {
            let old_font = SelectObject(hdc, font);
            SetBkMode(hdc, TRANSPARENT);
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: width - padding * 2 - icon_offset,
                bottom: 0,
            };
            DrawTextW(
                hdc,
                body_wide.as_ptr(),
                -1,
                &mut rect,
                DT_LEFT | DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX,
            );
            SelectObject(hdc, old_font);
            DeleteObject(font);
            ReleaseDC(HWND::default(), hdc);
            body_height = rect.bottom.max(s(18));
        }
    }
    let height = s(14) + title_height + gap + body_height + s(14);

    let mut work = RECT::default();
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut work as *mut RECT as *mut c_void,
            0,
        );
    }
    let x = (work.right - width - margin).max(work.left);
    let y = (work.bottom - height - margin).max(work.top);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE,
        );
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = InvalidateRect(hwnd, ptr::null(), 1);
        let _ = KillTimer(hwnd, TOAST_TIMER_ID);
        SetTimer(hwnd, TOAST_TIMER_ID, 5000, ptr::null());
    }
}

fn paint_toast(hwnd: HWND) {
    let mut paint: PaintStruct = unsafe { std::mem::zeroed() };
    let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
    if hdc.is_null() {
        return;
    }
    let mut rect = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut rect);
        let bg = CreateSolidBrush(COLOR_TOAST_BG);
        FillRect(hdc, &rect, bg);
        DeleteObject(bg);
        let border = CreateSolidBrush(COLOR_TOAST_BORDER);
        FrameRect(hdc, &rect, border);
        DeleteObject(border);
    }
    let raw_dpi = unsafe { GetDpiForWindow(hwnd) };
    let dpi = if raw_dpi == 0 { 96 } else { raw_dpi };
    let s = |value: i32| ((value as f64) * (dpi as f64) / 96.0).round() as i32;
    unsafe {
        let accent = CreateSolidBrush(COLOR_ACCENT);
        let accent_rect = RECT {
            left: rect.left,
            top: rect.top,
            right: rect.left + s(3),
            bottom: rect.bottom,
        };
        FillRect(hdc, &accent_rect, accent);
        DeleteObject(accent);
    }
    let title_font = create_toast_font(s(16), 600);
    let body_font = create_toast_font(s(14), 400);
    let title = TOAST_TITLE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let body = TOAST_BODY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let title_wide = wide(&title);
    let body_wide = wide(&body);
    let icon = load_app_icon().ok();
    unsafe {
        if let Some(icon) = icon {
            DrawIconEx(
                hdc,
                rect.left + s(16),
                rect.top + s(14),
                icon.0,
                s(24),
                s(24),
                0,
                ptr::null_mut(),
                3, // DI_NORMAL
            );
        }
        SetBkMode(hdc, TRANSPARENT);
        let old_font = SelectObject(hdc, title_font);
        SetTextColor(hdc, COLOR_TOAST_TITLE);
        let mut title_rect = RECT {
            left: rect.left + s(16) + s(34),
            top: rect.top + s(14),
            right: rect.right - s(16),
            bottom: rect.top + s(14) + s(24),
        };
        DrawTextW(
            hdc,
            title_wide.as_ptr(),
            -1,
            &mut title_rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(hdc, body_font);
        SetTextColor(hdc, COLOR_TOAST_BODY);
        let mut body_rect = RECT {
            left: rect.left + s(16) + s(34),
            top: rect.top + s(14) + s(24) + s(6),
            right: rect.right - s(16),
            bottom: rect.bottom - s(14),
        };
        DrawTextW(
            hdc,
            body_wide.as_ptr(),
            -1,
            &mut body_rect,
            DT_LEFT | DT_WORDBREAK | DT_NOPREFIX,
        );
        SelectObject(hdc, old_font);
        EndPaint(hwnd, &paint);
        DeleteObject(title_font);
        DeleteObject(body_font);
    }
}

unsafe extern "system" fn toast_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            paint_toast(hwnd);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TOAST_TIMER_ID {
                unsafe {
                    let _ = KillTimer(hwnd, TOAST_TIMER_ID);
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            unsafe {
                let _ = KillTimer(hwnd, TOAST_TIMER_ID);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

pub fn open_in_default_editor(path: &std::path::Path) -> Result<(), Error> {
    let operation = wide("open");
    let file = wide(&path.to_string_lossy());
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(operation.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(ptr::null()),
            PCWSTR(ptr::null()),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(Error::from_thread())
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if Arc::strong_count(&self.state) == 1 {
            remove_icon(self.hwnd);
        }
    }
}

fn create_tray_window() -> Result<HWND, Error> {
    let class_name = wide(TRAY_WINDOW_CLASS);
    let title = wide(TRAY_WINDOW_TITLE);

    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(ptr::null()));
        let window_class = WndClassW {
            style: 0,
            window_proc: tray_window_proc,
            class_extra: 0,
            window_extra: 0,
            instance,
            icon: ptr::null_mut(),
            cursor: ptr::null_mut(),
            background_brush: ptr::null_mut(),
            menu_name: ptr::null(),
            class_name: class_name.as_ptr(),
        };

        let atom = RegisterClassW(&window_class);
        if atom == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Error::from_thread());
        }

        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance),
            None,
        )
    }
}

fn load_app_icon() -> Result<HICON, Error> {
    let instance = HINSTANCE(unsafe { GetModuleHandleW(ptr::null()) });
    unsafe { LoadIconW(Some(instance), PCWSTR(1usize as *const u16)) }
        .or_else(|_| unsafe { LoadIconW(None, IDI_APPLICATION) })
}

fn add_icon(hwnd: HWND) -> Result<(), Error> {
    let icon = load_app_icon()?;
    let mut data = NOTIFYICONDATAW::default();
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = TRAY_ID;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = WM_TRAY_ICON;
    data.hIcon = icon;
    set_tooltip(&mut data.szTip, TOOLTIP);

    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
    if added.0 == 0 {
        Err(Error::from_thread())
    } else {
        Ok(())
    }
}

fn remove_icon(hwnd: HWND) {
    let mut data = NOTIFYICONDATAW::default();
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = TRAY_ID;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

fn copy_to_buffer(buffer: &mut [u16], text: &str) {
    let mut index = 0;
    for unit in text.encode_utf16() {
        if index + 1 >= buffer.len() {
            break;
        }
        buffer[index] = unit;
        index += 1;
    }
    buffer[index] = 0;
}

fn set_tooltip(tooltip: &mut [u16; 128], text: &str) {
    copy_to_buffer(tooltip, text);
}

unsafe extern "system" fn tray_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TRAY_ICON => {
            let notification = lparam.0 as u32;
            if notification == WM_RBUTTONUP || notification == WM_CONTEXTMENU {
                show_context_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_SHOW_TOAST => {
            show_pending_toast();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn show_context_menu(hwnd: HWND) {
    let Some(state) = TRAY_STATE.get().and_then(Weak::upgrade) else {
        return;
    };

    let connected = state.connected.load(Ordering::SeqCst);
    let update_version = state
        .update_version
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let language = *state
        .language
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let raw_dpi = unsafe { GetDpiForWindow(hwnd) };
    let dpi = if raw_dpi == 0 { 96 } else { raw_dpi };
    let s = |value: i32| scale_dpi(dpi, value);

    let items = build_popup_items(connected, update_version.as_deref(), language);
    let width = s(POPUP_WIDTH);
    let mut rects = Vec::with_capacity(items.len());
    let mut cursor_y = s(POPUP_PAD_Y);
    for item in &items {
        let item_height = if item.separator {
            s(POPUP_SEPARATOR_HEIGHT)
        } else if item.header {
            s(POPUP_HEADER_HEIGHT)
        } else {
            s(POPUP_ITEM_HEIGHT)
        };
        rects.push(RECT {
            left: 0,
            top: cursor_y,
            right: width,
            bottom: cursor_y + item_height,
        });
        cursor_y += item_height;
    }
    let height = cursor_y + s(POPUP_PAD_Y);

    let mut point = POINT::default();
    let _ = unsafe { GetCursorPos(&mut point) };
    let mut work = RECT::default();
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut work as *mut RECT as *mut c_void,
            0,
        );
    }
    let monitor = unsafe { MonitorFromPoint(point, 2) };
    if !monitor.is_null() {
        let mut info = MonitorInfo {
            cb_size: size_of::<MonitorInfo>() as u32,
            rc_monitor: RECT::default(),
            rc_work: RECT::default(),
            dw_flags: 0,
        };
        let monitor_ok = unsafe { GetMonitorInfoW(monitor, &mut info) };
        let _ = (info.cb_size, info.rc_monitor, info.dw_flags);
        if monitor_ok != 0 {
            work = info.rc_work;
        }
    }
    let margin = s(4);
    let min_x = work.left + margin;
    let max_x = (work.right - width - margin).max(min_x);
    let min_y = work.top + margin;
    let max_y = (work.bottom - height - margin).max(min_y);
    let x = point.x.clamp(min_x, max_x);
    let y = point.y.clamp(min_y, max_y);

    if !POPUP_CLASS_REGISTERED.load(Ordering::SeqCst) {
        let class_name = wide(POPUP_WINDOW_CLASS);
        let instance = HINSTANCE(unsafe { GetModuleHandleW(ptr::null()) });
        let arrow_cursor = unsafe { LoadCursorW(None, IDC_ARROW) }
            .map(|cursor| cursor.0)
            .unwrap_or(ptr::null_mut());
        let window_class = WndClassW {
            style: 0,
            window_proc: popup_window_proc,
            class_extra: 0,
            window_extra: 0,
            instance,
            icon: ptr::null_mut(),
            cursor: arrow_cursor,
            background_brush: ptr::null_mut(),
            menu_name: ptr::null(),
            class_name: class_name.as_ptr(),
        };
        unsafe {
            let atom = RegisterClassW(&window_class);
            if atom == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return;
            }
        }
        POPUP_CLASS_REGISTERED.store(true, Ordering::SeqCst);
    }

    let class_name = wide(POPUP_WINDOW_CLASS);
    let title = wide("Rostfunk");
    let instance = HINSTANCE(unsafe { GetModuleHandleW(ptr::null()) });
    let popup = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE(WS_POPUP.0),
            x,
            y,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )
    } {
        Ok(popup) => popup,
        Err(_) => return,
    };

    let mut popup_state = Box::new(PopupState {
        items,
        rects,
        hover: None,
        chosen: None,
        dismissed: false,
        dpi,
    });
    let state_ptr = (&mut *popup_state) as *mut PopupState;
    unsafe {
        SetWindowLongPtrW(popup, GWLP_USERDATA, state_ptr as isize);
        let corner_preference = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            popup,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner_preference as *const i32 as *const c_void,
            size_of::<i32>() as u32,
        );
        let _ = ShowWindow(popup, SW_SHOW);
        let _ = SetForegroundWindow(popup);
        let _ = SetFocus(popup);
        if let Ok(cursor) = LoadCursorW(None, IDC_ARROW) {
            let _ = SetCursor(Some(cursor));
        }
        let _ = InvalidateRect(popup, ptr::null(), 0);
    }

    let mut message = MSG::default();
    loop {
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if popup_state.dismissed {
            break;
        }
    }
    if !popup_state.dismissed {
        popup_state.dismissed = true;
        let _ = unsafe { DestroyWindow(popup) };
    }
    let chosen = popup_state.chosen;
    drop(popup_state);

    match chosen {
        Some(ID_DISCONNECT) => {
            if connected {
                let _ = state.sender.send(TrayAction::Disconnect);
            }
        }
        Some(ID_OPEN_SETTINGS) => {
            crate::logging::info("Tray menu: OpenSettings clicked");
            let _ = state.sender.send(TrayAction::OpenSettings);
        }
        Some(ID_INSTALL_UPDATE) => {
            let _ = state.sender.send(TrayAction::InstallUpdate);
        }
        Some(ID_QUIT) => {
            let _ = state.sender.send(TrayAction::Quit);
        }
        _ => {}
    }
}

fn build_popup_items(
    connected: bool,
    update_version: Option<&str>,
    language: Language,
) -> Vec<PopupItem> {
    let strings = Strings::for_language(language);
    let mut items = vec![
        PopupItem {
            id: ID_STATUS,
            text: strings.status(connected).to_string(),
            enabled: false,
            separator: false,
            header: true,
        },
        PopupItem {
            id: 0,
            text: String::new(),
            enabled: false,
            separator: true,
            header: false,
        },
        PopupItem {
            id: ID_DISCONNECT,
            text: strings.disconnect.to_string(),
            enabled: connected,
            separator: false,
            header: false,
        },
        PopupItem {
            id: 0,
            text: String::new(),
            enabled: false,
            separator: true,
            header: false,
        },
        PopupItem {
            id: ID_OPEN_SETTINGS,
            text: strings.open_settings.to_string(),
            enabled: true,
            separator: false,
            header: false,
        },
    ];
    if let Some(version) = update_version {
        items.push(PopupItem {
            id: ID_INSTALL_UPDATE,
            text: strings.install_update(version),
            enabled: true,
            separator: false,
            header: false,
        });
    }
    items.push(PopupItem {
        id: 0,
        text: String::new(),
        enabled: false,
        separator: true,
        header: false,
    });
    items.push(PopupItem {
        id: ID_QUIT,
        text: strings.quit.to_string(),
        enabled: true,
        separator: false,
        header: false,
    });
    items
}

fn scale_dpi(dpi: u32, value: i32) -> i32 {
    ((value as f64) * (dpi as f64) / 96.0).round() as i32
}

fn mouse_position(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

fn popup_hit_test(state: &PopupState, x: i32, y: i32) -> Option<usize> {
    state
        .rects
        .iter()
        .position(|rect| x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom)
        .filter(|&index| {
            let item = &state.items[index];
            !item.separator && !item.header && item.enabled
        })
}

fn dismiss_popup(hwnd: HWND, state: &mut PopupState) {
    if state.dismissed {
        return;
    }
    state.dismissed = true;
    let _ = unsafe { DestroyWindow(hwnd) };
}

fn paint_popup(hwnd: HWND, state: &PopupState) {
    let mut paint: PaintStruct = unsafe { std::mem::zeroed() };
    let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
    if hdc.is_null() {
        return;
    }
    let mut rect = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
    }
    let s = |value: i32| scale_dpi(state.dpi, value);

    unsafe {
        let background = CreateSolidBrush(COLOR_CARD_BG);
        FillRect(hdc, &rect, background);
        DeleteObject(background);
    }
    let border_rects = [
        RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.top + 1,
        },
        RECT {
            left: rect.left,
            top: rect.bottom - 1,
            right: rect.right,
            bottom: rect.bottom,
        },
        RECT {
            left: rect.left,
            top: rect.top,
            right: rect.left + 1,
            bottom: rect.bottom,
        },
        RECT {
            left: rect.right - 1,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        },
    ];
    unsafe {
        let border = CreateSolidBrush(COLOR_CARD_BORDER);
        for border_rect in &border_rects {
            FillRect(hdc, border_rect, border);
        }
        DeleteObject(border);
    }

    for (index, item) in state.items.iter().enumerate() {
        let item_rect = state.rects[index];
        if item.separator {
            let line_y = (item_rect.top + item_rect.bottom) / 2;
            let separator_rect = RECT {
                left: item_rect.left + s(12),
                top: line_y,
                right: item_rect.right - s(12),
                bottom: line_y + 1,
            };
            unsafe {
                let divider = CreateSolidBrush(COLOR_DIVIDER);
                FillRect(hdc, &separator_rect, divider);
                DeleteObject(divider);
            }
            continue;
        }
        let hovered = state.hover == Some(index);
        if hovered {
            let pill = RECT {
                left: item_rect.left + s(4),
                top: item_rect.top + s(2),
                right: item_rect.right - s(4),
                bottom: item_rect.bottom - s(2),
            };
            unsafe {
                let brush = CreateSolidBrush(COLOR_ACCENT_SOFT);
                let pen = CreatePen(0, 1, COLOR_ACCENT_SOFT);
                let old_brush = SelectObject(hdc, brush);
                let old_pen = SelectObject(hdc, pen);
                RoundRect(
                    hdc,
                    pill.left,
                    pill.top,
                    pill.right,
                    pill.bottom,
                    s(12),
                    s(12),
                );
                SelectObject(hdc, old_pen);
                SelectObject(hdc, old_brush);
                DeleteObject(pen);
                DeleteObject(brush);
            }
        }

        let text_color = if !item.enabled || item.header {
            COLOR_TEXT_MUTED
        } else if hovered {
            COLOR_TEXT_PRIMARY
        } else {
            COLOR_TEXT_SECONDARY
        };
        let weight = if item.header || hovered { 600 } else { 400 };
        let font = create_toast_font(s(13), weight);
        let text = wide(&item.text);
        let text_margin = s(14);
        let mut text_rect = RECT {
            left: item_rect.left + text_margin,
            top: item_rect.top,
            right: item_rect.right - text_margin,
            bottom: item_rect.bottom,
        };
        unsafe {
            let old_font = SelectObject(hdc, font);
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, text_color);
            DrawTextW(
                hdc,
                text.as_ptr(),
                -1,
                &mut text_rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            SelectObject(hdc, old_font);
            DeleteObject(font);
        }
    }
    unsafe {
        EndPaint(hwnd, &paint);
    }
}

unsafe extern "system" fn popup_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PopupState;
    let mut state = if state_ptr.is_null() {
        None
    } else {
        Some(unsafe { &mut *state_ptr })
    };
    match message {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            if let Some(st) = state.as_deref() {
                paint_popup(hwnd, st);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Ok(cursor) = unsafe { LoadCursorW(None, IDC_ARROW) } {
                let _ = unsafe { SetCursor(Some(cursor)) };
            }
            if let Some(st) = state.as_deref_mut() {
                let (x, y) = mouse_position(lparam);
                let new_hover = popup_hit_test(st, x, y);
                if st.hover != new_hover {
                    st.hover = new_hover;
                    let _ = unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
                }
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                if let Ok(cursor) = unsafe { LoadCursorW(None, IDC_ARROW) } {
                    let _ = unsafe { SetCursor(Some(cursor)) };
                }
                LRESULT(1)
            } else {
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
        }
        WM_LBUTTONUP => {
            if let Some(st) = state.as_deref_mut() {
                let (x, y) = mouse_position(lparam);
                if let Some(index) = popup_hit_test(st, x, y) {
                    let id = st.items[index].id;
                    st.chosen = Some(id);
                    dismiss_popup(hwnd, st);
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u32 == VK_ESCAPE {
                if let Some(st) = state.as_deref_mut() {
                    dismiss_popup(hwnd, st);
                }
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            if let Some(st) = state.as_deref_mut() {
                dismiss_popup(hwnd, st);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                if let Some(st) = state.as_deref_mut() {
                    dismiss_popup(hwnd, st);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Some(st) = state.as_deref_mut() {
                st.dismissed = true;
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

pub fn is_autostart_enabled() -> bool {
    let subkey = wide(RUN_KEY);
    let name = wide(AUTOSTART_NAME);
    let mut key = HKEY::default();

    unsafe {
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_QUERY_VALUE,
            &mut key,
        );
        if status != ERROR_SUCCESS {
            return false;
        }

        let mut size = 0u32;
        let query = RegQueryValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            None,
            None,
            Some(&mut size),
        );
        let _ = RegCloseKey(key);
        query == ERROR_SUCCESS && size > 0
    }
}

pub fn enable_autostart() -> Result<(), Error> {
    let executable = std::env::current_exe()
        .map_err(|error| Error::new(E_FAIL, format!("current_exe: {error}")))?;
    let command = format!("\"{}\"", executable.display());

    let subkey = wide(RUN_KEY);
    let name = wide(AUTOSTART_NAME);
    let value = wide(&command);
    let mut key = HKEY::default();

    unsafe {
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_SET_VALUE,
            &mut key,
        );
        if status != ERROR_SUCCESS {
            return Err(Error::new(
                E_FAIL,
                format!("RegOpenKeyExW fehlgeschlagen: {}", status.0),
            ));
        }

        let bytes = std::slice::from_raw_parts(
            value.as_ptr().cast::<u8>(),
            value.len() * size_of::<u16>(),
        );
        let result = RegSetValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            REG_SZ,
            Some(bytes),
        );
        let _ = RegCloseKey(key);

        if result != ERROR_SUCCESS {
            Err(Error::new(
                E_FAIL,
                format!("RegSetValueExW fehlgeschlagen: {}", result.0),
            ))
        } else {
            Ok(())
        }
    }
}

pub fn disable_autostart() -> Result<(), Error> {
    let subkey = wide(RUN_KEY);
    let name = wide(AUTOSTART_NAME);
    let mut key = HKEY::default();

    unsafe {
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_SET_VALUE,
            &mut key,
        );
        if status != ERROR_SUCCESS {
            return Err(Error::new(
                E_FAIL,
                format!("RegOpenKeyExW fehlgeschlagen: {}", status.0),
            ));
        }

        let result = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
        let _ = RegCloseKey(key);

        if result != ERROR_SUCCESS && result != ERROR_FILE_NOT_FOUND {
            Err(Error::new(
                E_FAIL,
                format!("RegDeleteValueW fehlgeschlagen: {}", result.0),
            ))
        } else {
            Ok(())
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
