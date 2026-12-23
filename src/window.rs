use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use windows::core::{Error, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect,
    GetMessageW, GetWindowLongPtrW, GetWindowLongW, IsIconic, IsZoomed, LoadIconW, PostMessageW,
    PostQuitMessage, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    ShowWindowAsync, TranslateMessage, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA,
    GWL_EXSTYLE, GWL_STYLE, HWND_NOTOPMOST, HWND_TOPMOST, IDI_APPLICATION, MSG, SW_HIDE, SW_SHOW,
    SW_SHOWMAXIMIZED, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_SIZE, WINDOW_EX_STYLE, WINDOW_STYLE, WS_OVERLAPPEDWINDOW,
};

const WINDOW_TITLE: &str = "Rostfunk";
const WINDOW_CLASS_NAME: &str = "RostfunkWindowClass";

const WM_APP_STREAM_STARTED: u32 = WM_APP + 1;
const WM_APP_STREAM_STOPPED: u32 = WM_APP + 2;
const WM_APP_QUIT: u32 = WM_APP + 3;

static CLIENT_SIZE: AtomicU64 = AtomicU64::new(0);
static CLOSE_REQUESTED: AtomicBool = AtomicBool::new(false);

const MONITOR_DEFAULTTONEAREST: u32 = 2;

#[repr(C)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: RECT,
    rc_work: RECT,
    dw_flags: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(module_name: *const u16) -> *mut c_void;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(window_class: *const WndClassW) -> u16;
    fn SetFocus(window: HWND) -> HWND;
    fn MonitorFromWindow(window: HWND, flags: u32) -> *mut c_void;
    fn GetMonitorInfoW(monitor: *mut c_void, info: *mut MonitorInfo) -> i32;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowEvent {
    StreamStarted,
    StreamStopped,
    Quit,
}

#[derive(Debug)]
struct StreamWindowBehavior {
    focus_on_connect: AtomicBool,
    start_maximized: AtomicBool,
}

#[derive(Debug, Clone)]
pub struct Window {
    hwnd: HWND,
    behavior: Arc<StreamWindowBehavior>,
}

// The HWND is only used as a destination for PostMessageW, which is thread-safe.
unsafe impl Send for Window {}
unsafe impl Sync for Window {}

impl Window {
    pub fn create() -> Result<Self, Error> {
        let class_name = wide(WINDOW_CLASS_NAME);
        let title = wide(WINDOW_TITLE);
        let instance = HINSTANCE(unsafe { GetModuleHandleW(ptr::null()) });
        let icon = unsafe { LoadIconW(Some(instance), PCWSTR(1usize as *const u16)) }
            .or_else(|_| unsafe { LoadIconW(None, IDI_APPLICATION) })
            .map(|icon| icon.0)
            .unwrap_or(ptr::null_mut());

        let window_class = WndClassW {
            style: CS_HREDRAW.0 | CS_VREDRAW.0,
            window_proc,
            class_extra: 0,
            window_extra: 0,
            instance,
            icon,
            cursor: ptr::null_mut(),
            background_brush: ptr::null_mut(),
            menu_name: ptr::null(),
            class_name: class_name.as_ptr(),
        };

        let atom = unsafe { RegisterClassW(&window_class) };
        if atom == 0 && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Error::from_thread());
        }

        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                None,
                None,
                Some(instance),
                None,
            )
        }?;

        let behavior = Arc::new(StreamWindowBehavior {
            focus_on_connect: AtomicBool::new(true),
            start_maximized: AtomicBool::new(false),
        });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Arc::as_ptr(&behavior) as isize);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }

        Ok(Self { hwnd, behavior })
    }

    pub fn set_stream_window_behavior(&self, focus_on_connect: bool, start_maximized: bool) {
        self.behavior
            .focus_on_connect
            .store(focus_on_connect, Ordering::SeqCst);
        self.behavior
            .start_maximized
            .store(start_maximized, Ordering::SeqCst);
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn client_size(&self) -> (u32, u32) {
        let size = CLIENT_SIZE.load(Ordering::SeqCst);
        ((size >> 32) as u32, (size & 0xFFFF_FFFF) as u32)
    }

    pub fn take_close_requested(&self) -> bool {
        CLOSE_REQUESTED.swap(false, Ordering::AcqRel)
    }

    pub fn fit_to_aspect(&self, video_width: u32, video_height: u32) {
        if video_width == 0 || video_height == 0 {
            return;
        }

        unsafe {
            if IsZoomed(self.hwnd).as_bool() || IsIconic(self.hwnd).as_bool() {
                return;
            }
        }

        let mut client_rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe { GetClientRect(self.hwnd, &mut client_rect) }.is_err() {
            return;
        }
        let current_height = client_rect.bottom - client_rect.top;
        if current_height <= 0 {
            return;
        }

        let mut work_height = current_height;
        let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        if !monitor.is_null() {
            let mut info = MonitorInfo {
                cb_size: size_of::<MonitorInfo>() as u32,
                rc_monitor: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                rc_work: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                dw_flags: 0,
            };
            if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
                let height = info.rc_work.bottom - info.rc_work.top;
                if height > 0 {
                    work_height = height;
                }
            }
        }

        let min_height = 360;
        let max_height = work_height.max(min_height);
        let client_height = current_height.clamp(min_height, max_height);
        let target_client_width = ((client_height as f64)
            * (video_width as f64 / video_height as f64))
            .round() as i32;
        let target_client_width = target_client_width.max(1);

        let style = unsafe { GetWindowLongW(self.hwnd, GWL_STYLE) } as u32;
        let ex_style = unsafe { GetWindowLongW(self.hwnd, GWL_EXSTYLE) } as u32;
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: target_client_width,
            bottom: client_height,
        };
        if unsafe {
            AdjustWindowRectEx(
                &mut frame,
                WINDOW_STYLE(style),
                false,
                WINDOW_EX_STYLE(ex_style),
            )
        }
        .is_err()
        {
            return;
        }

        let outer_width = (frame.right - frame.left).max(1);
        let outer_height = (frame.bottom - frame.top).max(1);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                outer_width,
                outer_height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub fn send_event(&self, event: WindowEvent) -> Result<(), Error> {
        let message = match event {
            WindowEvent::StreamStarted => WM_APP_STREAM_STARTED,
            WindowEvent::StreamStopped => WM_APP_STREAM_STOPPED,
            WindowEvent::Quit => WM_APP_QUIT,
        };

        unsafe { PostMessageW(Some(self.hwnd), message, WPARAM(0), LPARAM(0)) }
    }

    pub fn run_message_loop(&self) {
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
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn show_stream_window(hwnd: HWND, focus_on_connect: bool, start_maximized: bool) {
    unsafe {
        if focus_on_connect {
            if start_maximized {
                let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE,
            );
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE,
            );
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(hwnd);
        } else {
            let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
            if start_maximized {
                let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
            }
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_APP_STREAM_STARTED => {
            let behavior_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }
                as *const StreamWindowBehavior;
            let (focus_on_connect, start_maximized) = if behavior_ptr.is_null() {
                (true, false)
            } else {
                let behavior = unsafe { &*behavior_ptr };
                (
                    behavior.focus_on_connect.load(Ordering::SeqCst),
                    behavior.start_maximized.load(Ordering::SeqCst),
                )
            };
            show_stream_window(hwnd, focus_on_connect, start_maximized);
            LRESULT(0)
        }
        WM_APP_STREAM_STOPPED => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            CLOSE_REQUESTED.store(true, Ordering::Release);
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let raw = lparam.0 as usize;
            let width = (raw & 0xFFFF) as u32;
            let height = ((raw >> 16) & 0xFFFF) as u32;
            CLIENT_SIZE.store((u64::from(width) << 32) | u64::from(height), Ordering::SeqCst);
            LRESULT(0)
        }
        WM_APP_QUIT | WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
