use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, Weak};

use windows::core::{Error, PCWSTR};

use crate::i18n::{Language, Strings};
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, E_FAIL,
    HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM,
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
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetCursorPos,
    LoadIconW, PostMessageW, SetForegroundWindow, TrackPopupMenu, HMENU, HWND_MESSAGE,
    IDI_APPLICATION, MENU_ITEM_FLAGS, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU,
    SW_SHOWNORMAL, WM_NULL, WM_RBUTTONUP, WS_POPUP,
};

const TRAY_ID: u32 = 1;
const WM_TRAY_ICON: u32 = WM_APP + 10;
const TRAY_WINDOW_CLASS: &str = "RostfunkTrayWindowClass";
const TRAY_WINDOW_TITLE: &str = "RostfunkTray";
const TOOLTIP: &str = "Rostfunk";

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

fn add_icon(hwnd: HWND) -> Result<(), Error> {
    let instance = HINSTANCE(unsafe { GetModuleHandleW(ptr::null()) });
    let icon = unsafe { LoadIconW(Some(instance), PCWSTR(1usize as *const u16)) }
        .or_else(|_| unsafe { LoadIconW(None, IDI_APPLICATION) })?;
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

    let menu = match unsafe { CreatePopupMenu() } {
        Ok(menu) => menu,
        Err(_) => return,
    };

    let built = build_menu(menu, connected, update_version.as_deref(), language);
    if built.is_err() {
        let _ = unsafe { DestroyMenu(menu) };
        return;
    }

    let mut point = POINT::default();
    let _ = unsafe { GetCursorPos(&mut point) };
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }

    let command = unsafe {
        TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            None,
            hwnd,
            None,
        )
    }
    .0 as u32;

    let _ = unsafe { DestroyMenu(menu) };
    let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };

    match command {
        ID_DISCONNECT => {
            if connected {
                let _ = state.sender.send(TrayAction::Disconnect);
            }
        }
        ID_OPEN_SETTINGS => {
            let _ = state.sender.send(TrayAction::OpenSettings);
        }
        ID_INSTALL_UPDATE => {
            let _ = state.sender.send(TrayAction::InstallUpdate);
        }
        ID_QUIT => {
            let _ = state.sender.send(TrayAction::Quit);
        }
        _ => {}
    }
}

fn build_menu(
    menu: HMENU,
    connected: bool,
    update_version: Option<&str>,
    language: Language,
) -> Result<(), Error> {
    let strings = Strings::for_language(language);
    append_menu(
        menu,
        MF_STRING | MF_GRAYED,
        ID_STATUS,
        strings.status(connected),
    )?;
    append_separator(menu)?;

    let disconnect_flags = if connected {
        MF_STRING
    } else {
        MF_STRING | MF_GRAYED
    };
    append_menu(
        menu,
        disconnect_flags,
        ID_DISCONNECT,
        strings.disconnect,
    )?;
    append_separator(menu)?;
    append_menu(menu, MF_STRING, ID_OPEN_SETTINGS, strings.open_settings)?;
    if let Some(version) = update_version {
        let label = strings.install_update(version);
        append_menu(menu, MF_STRING, ID_INSTALL_UPDATE, &label)?;
    }
    append_separator(menu)?;
    append_menu(menu, MF_STRING, ID_QUIT, strings.quit)?;

    Ok(())
}

fn append_menu(menu: HMENU, flags: MENU_ITEM_FLAGS, id: u32, text: &str) -> Result<(), Error> {
    let text = wide(text);
    unsafe { AppendMenuW(menu, flags, id as usize, PCWSTR(text.as_ptr())) }
}

fn append_separator(menu: HMENU) -> Result<(), Error> {
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR(ptr::null())) }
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
