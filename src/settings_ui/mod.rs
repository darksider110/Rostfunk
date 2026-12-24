use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::thread;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    IsDialogMessageW, LoadIconW, PostMessageW, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage, BS_OWNERDRAW, CB_ADDSTRING,
    CB_GETCURSEL, CB_SETCURSEL, CB_SETITEMHEIGHT, CBS_DROPDOWNLIST, CBS_HASSTRINGS,
    CBS_OWNERDRAWFIXED, ES_AUTOHSCROLL, GWLP_USERDATA, GWLP_WNDPROC, HMENU,
    IDI_APPLICATION, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, WM_APP, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
    WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND, WM_KEYDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCPAINT, WM_PAINT, WM_SETFONT, WM_VSCROLL, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN,
    WS_EX_APPWINDOW, WS_EX_CONTROLPARENT, WS_EX_DLGMODALFRAME, WS_POPUP, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL, WINDOW_EX_STYLE, WINDOW_STYLE,
};

use crate::config::Settings;
use crate::i18n::{Language, Strings};
use crate::updater::{self, StagedUpdate, UpdateInfo, UpdateProgress};

mod controls;
mod theme;

use self::theme::*;

const SETTINGS_CLASS_NAME: &str = "RostfunkSettingsWindowClass";

pub(crate) const ID_DEVICE_EDIT: i32 = 101;
pub(crate) const ID_FOCUS_CHECK: i32 = 102;
pub(crate) const ID_MAXIMIZED_CHECK: i32 = 103;
pub(crate) const ID_CHANNEL_COMBO: i32 = 105;
pub(crate) const ID_OPEN_CONFIG_BUTTON: i32 = 106;
pub(crate) const ID_AUTOSTART_CHECK: i32 = 107;
pub(crate) const ID_UPDATE_BUTTON: i32 = 108;
pub(crate) const ID_LANGUAGE_COMBO: i32 = 109;
pub(crate) const ID_DONE_BUTTON: i32 = 110;
pub(crate) const ID_AUDIO_COMBO: i32 = 111;
pub(crate) const ID_UPDATE_PROGRESS: i32 = 112;
pub(crate) const ID_UPDATE_MODE_COMBO: i32 = 113;
pub(crate) const ID_LOG_LEVEL_COMBO: i32 = 114;
const LOG_LEVEL_ITEMS: [&str; 5] = ["off", "error", "warn", "info", "debug"];
const LOG_LEVEL_DEFAULT_INDEX: usize = 3;
pub(super) const AUDIO_COMBO_VISIBLE_ROWS: usize = 5;

const WM_APP_UPDATE_RESULT: u32 = WM_APP + 50;
const WM_MOUSELEAVE: u32 = 0x02A3;

const EM_SETMARGINS: u32 = 0x00D3;
const EC_LEFTMARGIN: u32 = 0x0001;
const EC_RIGHTMARGIN: u32 = 0x0002;
const SS_CENTERIMAGE: u32 = 0x0200;
const SS_ENDELLIPSIS: u32 = 0x4000;
const SS_OWNERDRAW: u32 = 0x0000_000D;

const TME_LEAVE: u32 = 0x0002;
const CBN_SELCHANGE: u32 = 1;
const CB_RESETCONTENT: u32 = 0x014B;
const CB_GETDROPPEDSTATE: u32 = 0x0157;
const CB_SETMINVISIBLE: u32 = 0x1701;
const EN_CHANGE: u32 = 0x0300;
const EN_KILLFOCUS: u32 = 0x0200;
const WM_TIMER: u32 = 0x0113;
const DEVICE_NAME_TIMER_ID: usize = 1;
const PROGRESS_TIMER_ID: usize = 2;
const DEVICE_NAME_DEBOUNCE_MS: u32 = 600;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(module_name: *const u16) -> *mut c_void;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(window_class: *const WndClassW) -> u16;
    fn EnableWindow(hwnd: HWND, b_enable: i32) -> i32;
    fn GetSysColorBrush(n_index: i32) -> *mut c_void;
    fn InvalidateRect(hwnd: HWND, rect: *const RECT, erase: i32) -> i32;
    fn BeginPaint(hwnd: HWND, paint: *mut PaintStruct) -> *mut c_void;
    fn EndPaint(hwnd: HWND, paint: *const PaintStruct) -> i32;
    fn SetTimer(hwnd: HWND, id_event: usize, elapse: u32, timer_func: *const c_void) -> usize;
    fn KillTimer(hwnd: HWND, id_event: usize) -> i32;
    fn GetDpiForWindow(hwnd: HWND) -> u32;
    fn TrackMouseEvent(event: *mut TrackMouseEventStruct) -> i32;
    fn CallWindowProcW(
        prev: isize,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        dw_attribute: u32,
        pv_attribute: *const c_void,
        cb_attribute: u32,
    ) -> i32;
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
struct PaintStruct {
    hdc: *mut c_void,
    f_erase: i32,
    rc_paint: RECT,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
struct TrackMouseEventStruct {
    cb_size: u32,
    dw_flags: u32,
    hwnd_track: HWND,
    dw_hover_time: u32,
}

enum UpdateThreadResult {
    Check(Result<Option<UpdateInfo>, String>),
    Progress(UpdateProgress),
    Download(Result<StagedUpdate, String>),
}

#[derive(Debug, Clone)]
enum UpdateUiStatus {
    Idle,
    Searching,
    UpToDate,
    Available(String),
    CheckError(String),
    Downloading { downloaded: u64, total: Option<u64> },
    Verifying,
    InstallError(String),
    Downloaded(String),
}

struct DialogContext {
    dpi: u32,
    font: *mut c_void,
    header_font: *mut c_void,
    check_font: *mut c_void,
    bg_brush: *mut c_void,
    surface_brush: *mut c_void,
    card_brush: *mut c_void,
    edit: HWND,
    focus_check: HWND,
    max_check: HWND,
    autostart_check: HWND,
    combo: HWND,
    combo_old_proc: isize,
    language_combo: HWND,
    language_combo_old_proc: isize,
    log_level_combo: HWND,
    log_level_combo_old_proc: isize,
    update_mode_combo: HWND,
    update_mode_combo_old_proc: isize,
    audio_combo: HWND,
    audio_combo_old_proc: isize,
    audio_device_ids: Vec<String>,
    audio_device_labels: Vec<String>,
    audio_combo_scroll: usize,
    language: Language,
    update_status: UpdateUiStatus,
    status_label: HWND,
    update_button: HWND,
    update_old_proc: isize,
    progress_bar: HWND,
    done_button: HWND,
    done_old_proc: isize,
    open_config_button: HWND,
    open_config_old_proc: isize,
    hovered_button: HWND,
    status_color: u32,
    focus_on_connect: bool,
    start_maximized: bool,
    auto_install_updates: bool,
    autostart: bool,
    device_name: String,
    device_timer_active: bool,
    on_change_data: *mut c_void,
    on_change: unsafe fn(*mut c_void, &Settings),
    pending_update: Option<UpdateInfo>,
    staged_update: Option<StagedUpdate>,
    update_busy: bool,
    progress_phase: u64,
    done: bool,
    install_finished: bool,
}

impl DialogContext {
    fn s(&self, value: i32) -> i32 {
        scale(self.dpi, value)
    }

    fn strings(&self) -> &'static Strings {
        Strings::for_language(self.language)
    }
}

fn scale(dpi: u32, value: i32) -> i32 {
    ((value as f64) * (dpi as f64) / 96.0).round() as i32
}

pub fn show_settings_dialog<F>(
    owner: HWND,
    current: &Settings,
    initial_update: Option<UpdateInfo>,
    initial_staged: Option<StagedUpdate>,
    mut on_change: F,
) -> bool
where
    F: FnMut(&Settings),
{
    let on_change_data = (&mut on_change as *mut F).cast::<c_void>();
    let language = current.resolved_language();
    let strings = Strings::for_language(language);
    let class_name = wide(SETTINGS_CLASS_NAME);
    let title = wide(strings.settings_title);
    let instance = HINSTANCE(unsafe { GetModuleHandleW(ptr::null()) });
    let icon = unsafe { LoadIconW(Some(instance), PCWSTR(1usize as *const u16)) }
        .or_else(|_| unsafe { LoadIconW(None, IDI_APPLICATION) })
        .map(|icon| icon.0)
        .unwrap_or(ptr::null_mut());

    let window_class = WndClassW {
        style: 0,
        window_proc: settings_window_proc,
        class_extra: 0,
        window_extra: 0,
        instance,
        icon,
        cursor: ptr::null_mut(),
        background_brush: unsafe { GetSysColorBrush(COLOR_BTNFACE) },
        menu_name: ptr::null(),
        class_name: class_name.as_ptr(),
    };
    unsafe {
        let atom = RegisterClassW(&window_class);
        if atom == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return false;
        }
    }

    let raw_dpi = unsafe { GetDpiForWindow(owner) };
    let dpi = if raw_dpi == 0 { 96 } else { raw_dpi };
    let s = |value: i32| scale(dpi, value);

    let (font, header_font, check_font) = create_dialog_fonts(dpi);

    let dlg_width = s(512);
    let dlg_height = s(720);
    let mut owner_rect = RECT::default();
    let mut pos_x = (unsafe { GetSystemMetrics(SM_CXSCREEN) } - dlg_width) / 2;
    let mut pos_y = (unsafe { GetSystemMetrics(SM_CYSCREEN) } - dlg_height) / 2;
    if unsafe { GetWindowRect(owner, &mut owner_rect) }.is_ok() {
        pos_x = owner_rect.left + ((owner_rect.right - owner_rect.left) - dlg_width) / 2;
        pos_y = owner_rect.top + ((owner_rect.bottom - owner_rect.top) - dlg_height) / 2;
    }

    let dlg = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(
                WS_EX_APPWINDOW.0 | WS_EX_DLGMODALFRAME.0 | WS_EX_CONTROLPARENT.0,
            ),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE(
                WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_CLIPCHILDREN.0,
            ),
            pos_x,
            pos_y,
            dlg_width,
            dlg_height,
            None,
            None,
            Some(instance),
            None,
        )
    } {
        Ok(hwnd) => hwnd,
        Err(_) => {
            unsafe {
                DeleteObject(font);
                DeleteObject(header_font);
                DeleteObject(check_font);
            }
            return false;
        }
    };

    let dark: i32 = 1;
    unsafe {
        let _ = DwmSetWindowAttribute(
            dlg,
            20,
            &dark as *const i32 as *const c_void,
            size_of::<i32>() as u32,
        );
    }

    let bg_brush = unsafe { CreateSolidBrush(COLOR_WINDOW_BG) };
    let surface_brush = unsafe { CreateSolidBrush(COLOR_INPUT) };
    let card_brush = unsafe { CreateSolidBrush(COLOR_CARD) };

    let edit_style = WINDOW_STYLE(
        WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
    );
    let owner_draw_style =
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_OWNERDRAW as u32);
    let combo_style = WINDOW_STYLE(
        WS_CHILD.0
            | WS_VISIBLE.0
            | WS_TABSTOP.0
            | CBS_DROPDOWNLIST as u32
            | CBS_OWNERDRAWFIXED as u32
            | CBS_HASSTRINGS as u32,
    );
    let status_style = WINDOW_STYLE(
        WS_CHILD.0 | WS_VISIBLE.0 | SS_CENTERIMAGE | SS_ENDELLIPSIS,
    );

    let edit = create_control(
        "EDIT",
        "",
        edit_style,
        s(38),
        s(80),
        s(420),
        s(28),
        dlg,
        ID_DEVICE_EDIT,
        instance,
        font,
    );
    let pad = s(10) as isize;
    unsafe {
        SendMessageW(
            edit,
            EM_SETMARGINS,
            Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)),
            Some(LPARAM((pad & 0xFFFF) | ((pad & 0xFFFF) << 16))),
        );
    }

    let combo = create_control(
        "COMBOBOX",
        "",
        combo_style,
        s(38),
        s(494),
        s(202),
        s(170),
        dlg,
        ID_CHANNEL_COMBO,
        instance,
        font,
    );
    unsafe {
        SendMessageW(
            combo,
            CB_SETITEMHEIGHT,
            Some(WPARAM((-1isize) as usize)),
            Some(LPARAM(s(30) as isize)),
        );
        SendMessageW(
            combo,
            CB_SETITEMHEIGHT,
            Some(WPARAM(0)),
            Some(LPARAM(s(28) as isize)),
        );
    }

    let language_combo = create_control(
        "COMBOBOX",
        "",
        combo_style,
        s(38),
        s(338),
        s(202),
        s(170),
        dlg,
        ID_LANGUAGE_COMBO,
        instance,
        font,
    );
    unsafe {
        SendMessageW(
            language_combo,
            CB_SETITEMHEIGHT,
            Some(WPARAM((-1isize) as usize)),
            Some(LPARAM(s(30) as isize)),
        );
        SendMessageW(
            language_combo,
            CB_SETITEMHEIGHT,
            Some(WPARAM(0)),
            Some(LPARAM(s(28) as isize)),
        );
    }

    let log_level_combo = create_control(
        "COMBOBOX",
        "",
        combo_style,
        s(256),
        s(338),
        s(202),
        s(170),
        dlg,
        ID_LOG_LEVEL_COMBO,
        instance,
        font,
    );
    unsafe {
        SendMessageW(
            log_level_combo,
            CB_SETITEMHEIGHT,
            Some(WPARAM((-1isize) as usize)),
            Some(LPARAM(s(30) as isize)),
        );
        SendMessageW(
            log_level_combo,
            CB_SETITEMHEIGHT,
            Some(WPARAM(0)),
            Some(LPARAM(s(28) as isize)),
        );
    }

    let audio_combo = create_control(
        "COMBOBOX",
        "",
        WINDOW_STYLE(combo_style.0 | WS_VSCROLL.0),
        s(38),
        s(144),
        s(420),
        s(30 + 28 * AUDIO_COMBO_VISIBLE_ROWS as i32),
        dlg,
        ID_AUDIO_COMBO,
        instance,
        font,
    );
    unsafe {
        SendMessageW(
            audio_combo,
            CB_SETITEMHEIGHT,
            Some(WPARAM((-1isize) as usize)),
            Some(LPARAM(s(30) as isize)),
        );
        SendMessageW(
            audio_combo,
            CB_SETITEMHEIGHT,
            Some(WPARAM(0)),
            Some(LPARAM(s(28) as isize)),
        );
        SendMessageW(
            audio_combo,
            CB_SETMINVISIBLE,
            Some(WPARAM(AUDIO_COMBO_VISIBLE_ROWS)),
            None,
        );
    }

    let focus_check = create_control(
        "BUTTON",
        strings.focus_check,
        owner_draw_style,
        s(38),
        s(190),
        s(420),
        s(24),
        dlg,
        ID_FOCUS_CHECK,
        instance,
        font,
    );
    let max_check = create_control(
        "BUTTON",
        strings.maximize_check,
        owner_draw_style,
        s(38),
        s(220),
        s(420),
        s(24),
        dlg,
        ID_MAXIMIZED_CHECK,
        instance,
        font,
    );
    let autostart_check = create_control(
        "BUTTON",
        strings.autostart_check,
        owner_draw_style,
        s(38),
        s(382),
        s(420),
        s(24),
        dlg,
        ID_AUTOSTART_CHECK,
        instance,
        font,
    );
    let update_mode_combo = create_control(
        "COMBOBOX",
        "",
        combo_style,
        s(256),
        s(494),
        s(202),
        s(170),
        dlg,
        ID_UPDATE_MODE_COMBO,
        instance,
        font,
    );
    unsafe {
        SendMessageW(
            update_mode_combo,
            CB_SETITEMHEIGHT,
            Some(WPARAM((-1isize) as usize)),
            Some(LPARAM(s(30) as isize)),
        );
        SendMessageW(
            update_mode_combo,
            CB_SETITEMHEIGHT,
            Some(WPARAM(0)),
            Some(LPARAM(s(28) as isize)),
        );
    }
    let update_button = create_control(
        "BUTTON",
        strings.update_search_button,
        owner_draw_style,
        s(38),
        s(540),
        s(190),
        s(30),
        dlg,
        ID_UPDATE_BUTTON,
        instance,
        font,
    );
    let status_label = create_control(
        "STATIC",
        "",
        status_style,
        s(238),
        s(540),
        s(220),
        s(30),
        dlg,
        0,
        instance,
        font,
    );
    let progress_bar = create_control(
        "STATIC",
        "",
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | SS_OWNERDRAW),
        s(38),
        s(578),
        s(420),
        s(14),
        dlg,
        ID_UPDATE_PROGRESS,
        instance,
        font,
    );
    let open_config_button = create_control(
        "BUTTON",
        strings.open_config_button,
        owner_draw_style,
        s(20),
        s(642),
        s(150),
        s(28),
        dlg,
        ID_OPEN_CONFIG_BUTTON,
        instance,
        font,
    );
    let done_button = create_control(
        "BUTTON",
        strings.done_button,
        owner_draw_style,
        s(370),
        s(642),
        s(88),
        s(28),
        dlg,
        ID_DONE_BUTTON,
        instance,
        font,
    );

    let device_name_wide = wide(&current.device_name);
    unsafe {
        let _ = SetWindowTextW(edit, PCWSTR(device_name_wide.as_ptr()));
    }

    let stable = wide("stable");
    let prerelease = wide("prerelease");
    unsafe {
        SendMessageW(
            combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(stable.as_ptr() as isize)),
        );
        SendMessageW(
            combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(prerelease.as_ptr() as isize)),
        );
        let index = if current.update_channel.eq_ignore_ascii_case("prerelease") {
            1
        } else {
            0
        };
        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);

        let auto = wide(strings.language_auto);
        let german = wide(strings.language_de);
        let english = wide(strings.language_en);
        SendMessageW(
            language_combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(auto.as_ptr() as isize)),
        );
        SendMessageW(
            language_combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(german.as_ptr() as isize)),
        );
        SendMessageW(
            language_combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(english.as_ptr() as isize)),
        );
        let language_index = if current.language.trim().eq_ignore_ascii_case("de") {
            1
        } else if current.language.trim().eq_ignore_ascii_case("en") {
            2
        } else {
            0
        };
        SendMessageW(
            language_combo,
            CB_SETCURSEL,
            Some(WPARAM(language_index)),
            None,
        );

        let mut log_level_index = LOG_LEVEL_DEFAULT_INDEX;
        for (index, item) in LOG_LEVEL_ITEMS.iter().enumerate() {
            let wide_item = wide(item);
            SendMessageW(
                log_level_combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide_item.as_ptr() as isize)),
            );
            if current.log_level.trim().eq_ignore_ascii_case(item) {
                log_level_index = index;
            }
        }
        SendMessageW(
            log_level_combo,
            CB_SETCURSEL,
            Some(WPARAM(log_level_index)),
            None,
        );

        let manual = wide(strings.update_mode_manual);
        let automatic = wide(strings.update_mode_auto);
        SendMessageW(
            update_mode_combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(manual.as_ptr() as isize)),
        );
        SendMessageW(
            update_mode_combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(automatic.as_ptr() as isize)),
        );
        let update_mode_index = if current.auto_install_updates { 1 } else { 0 };
        SendMessageW(
            update_mode_combo,
            CB_SETCURSEL,
            Some(WPARAM(update_mode_index)),
            None,
        );
    }

    let mut audio_device_ids = vec![String::new()];
    let mut audio_device_labels = vec![strings.audio_output_default.to_string()];
    for device in crate::audio::list_output_devices() {
        audio_device_ids.push(device.id);
        audio_device_labels.push(device.name);
    }
    let saved_audio_device = current.audio_output_device.trim().to_string();
    let audio_index = if saved_audio_device.is_empty() {
        0
    } else if let Some(index) = audio_device_ids
        .iter()
        .position(|id| id == &saved_audio_device)
    {
        index
    } else {
        audio_device_ids.push(saved_audio_device);
        audio_device_labels.push(strings.audio_output_unavailable.to_string());
        audio_device_ids.len() - 1
    };
    unsafe {
        for label in &audio_device_labels {
            let wide_label = wide(label);
            SendMessageW(
                audio_combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide_label.as_ptr() as isize)),
            );
        }
        SendMessageW(
            audio_combo,
            CB_SETCURSEL,
            Some(WPARAM(audio_index)),
            None,
        );
    }
    let audio_combo_scroll = audio_index.min(
        audio_device_labels
            .len()
            .saturating_sub(AUDIO_COMBO_VISIBLE_ROWS),
    );

    let autostart = crate::tray::is_autostart_enabled();
    let (initial_status, initial_status_color) = if let Some(staged) = &initial_staged {
        (
            UpdateUiStatus::Downloaded(staged.version.clone()),
            COLOR_STATUS_OK,
        )
    } else if let Some(info) = &initial_update {
        (
            UpdateUiStatus::Available(info.version.clone()),
            COLOR_STATUS_UPDATE,
        )
    } else {
        (UpdateUiStatus::Idle, COLOR_TEXT_SECONDARY)
    };
    let mut ctx = Box::new(DialogContext {
        dpi,
        font,
        header_font,
        check_font,
        bg_brush,
        surface_brush,
        card_brush,
        edit,
        focus_check,
        max_check,
        autostart_check,
        combo,
        combo_old_proc: 0,
        language_combo,
        language_combo_old_proc: 0,
        log_level_combo,
        log_level_combo_old_proc: 0,
        update_mode_combo,
        update_mode_combo_old_proc: 0,
        audio_combo,
        audio_combo_old_proc: 0,
        audio_device_ids,
        audio_device_labels,
        audio_combo_scroll,
        language,
        update_status: initial_status,
        status_label,
        update_button,
        update_old_proc: 0,
        progress_bar,
        done_button,
        done_old_proc: 0,
        open_config_button,
        open_config_old_proc: 0,
        hovered_button: HWND::default(),
        status_color: initial_status_color,
        focus_on_connect: current.focus_on_connect,
        start_maximized: current.start_maximized,
        auto_install_updates: current.auto_install_updates,
        autostart,
        device_name: current.device_name.clone(),
        device_timer_active: false,
        on_change_data,
        on_change: invoke_change::<F>,
        pending_update: initial_update,
        staged_update: initial_staged,
        update_busy: false,
        progress_phase: 0,
        done: false,
        install_finished: false,
    });
    let ctx_ptr = &mut *ctx as *mut DialogContext;
    unsafe {
        SetWindowLongPtrW(dlg, GWLP_USERDATA, ctx_ptr as isize);
        SetWindowLongPtrW(combo, GWLP_USERDATA, ctx_ptr as isize);
        ctx.combo_old_proc =
            SetWindowLongPtrW(combo, GWLP_WNDPROC, combo_subclass_proc as *const () as isize);
        SetWindowLongPtrW(language_combo, GWLP_USERDATA, ctx_ptr as isize);
        ctx.language_combo_old_proc = SetWindowLongPtrW(
            language_combo,
            GWLP_WNDPROC,
            combo_subclass_proc as *const () as isize,
        );
        SetWindowLongPtrW(log_level_combo, GWLP_USERDATA, ctx_ptr as isize);
        ctx.log_level_combo_old_proc = SetWindowLongPtrW(
            log_level_combo,
            GWLP_WNDPROC,
            combo_subclass_proc as *const () as isize,
        );
        SetWindowLongPtrW(update_mode_combo, GWLP_USERDATA, ctx_ptr as isize);
        ctx.update_mode_combo_old_proc = SetWindowLongPtrW(
            update_mode_combo,
            GWLP_WNDPROC,
            combo_subclass_proc as *const () as isize,
        );
        SetWindowLongPtrW(audio_combo, GWLP_USERDATA, ctx_ptr as isize);
        ctx.audio_combo_old_proc = SetWindowLongPtrW(
            audio_combo,
            GWLP_WNDPROC,
            combo_subclass_proc as *const () as isize,
        );
        for button in [done_button, open_config_button, update_button] {
            SetWindowLongPtrW(button, GWLP_USERDATA, ctx_ptr as isize);
        }
        ctx.done_old_proc =
            SetWindowLongPtrW(done_button, GWLP_WNDPROC, button_subclass_proc as *const () as isize);
        ctx.open_config_old_proc = SetWindowLongPtrW(
            open_config_button,
            GWLP_WNDPROC,
            button_subclass_proc as *const () as isize,
        );
        ctx.update_old_proc = SetWindowLongPtrW(
            update_button,
            GWLP_WNDPROC,
            button_subclass_proc as *const () as isize,
        );
        EnableWindow(owner, 0);
        let _ = ShowWindow(dlg, SW_SHOW);
        let _ = SetForegroundWindow(dlg);
    }

    let mut message = MSG::default();
    while !ctx.done {
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 <= 0 {
            break;
        }
        if unsafe { IsDialogMessageW(dlg, &message) }.as_bool() {
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    unsafe {
        let _ = DestroyWindow(dlg);
        EnableWindow(owner, 1);
        DeleteObject(ctx.font);
        DeleteObject(ctx.header_font);
        DeleteObject(ctx.check_font);
        DeleteObject(ctx.bg_brush);
        DeleteObject(ctx.surface_brush);
        DeleteObject(ctx.card_brush);
        let _ = SetForegroundWindow(owner);
    }

    ctx.install_finished
}

fn create_control(
    class: &str,
    text: &str,
    style: WINDOW_STYLE,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: HWND,
    id: i32,
    instance: HINSTANCE,
    font: *mut c_void,
) -> HWND {
    let class = wide(class);
    let text = wide(text);
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(text.as_ptr()),
            style,
            x,
            y,
            width,
            height,
            Some(parent),
            Some(HMENU(id as *mut c_void)),
            Some(instance),
            None,
        )
    };
    match hwnd {
        Ok(hwnd) => {
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_SETFONT,
                    Some(WPARAM(font as usize)),
                    Some(LPARAM(1)),
                );
            }
            hwnd
        }
        Err(_) => HWND::default(),
    }
}

pub(crate) fn read_text(hwnd: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(hwnd) };
    if length <= 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; (length + 1) as usize];
    let copied = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..copied as usize])
}

fn set_text(hwnd: HWND, text: &str) {
    let wide = wide(text);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

fn read_channel(combo: HWND) -> String {
    let selection = unsafe { SendMessageW(combo, CB_GETCURSEL, None, None) }.0;
    if selection == 1 {
        "prerelease".to_string()
    } else {
        "stable".to_string()
    }
}

fn read_language(combo: HWND) -> String {
    let selection = unsafe { SendMessageW(combo, CB_GETCURSEL, None, None) }.0;
    match selection {
        1 => "de".to_string(),
        2 => "en".to_string(),
        _ => "auto".to_string(),
    }
}

fn read_log_level(ctx: &DialogContext) -> String {
    let selection = unsafe { SendMessageW(ctx.log_level_combo, CB_GETCURSEL, None, None) }.0;
    if selection < 0 {
        return LOG_LEVEL_ITEMS[LOG_LEVEL_DEFAULT_INDEX].to_string();
    }
    LOG_LEVEL_ITEMS
        .get(selection as usize)
        .copied()
        .unwrap_or(LOG_LEVEL_ITEMS[LOG_LEVEL_DEFAULT_INDEX])
        .to_string()
}

fn read_update_mode(ctx: &DialogContext) -> bool {
    let selection = unsafe { SendMessageW(ctx.update_mode_combo, CB_GETCURSEL, None, None) }.0;
    match selection {
        0 => false,
        1 => true,
        _ => ctx.auto_install_updates,
    }
}

fn read_audio_device(ctx: &DialogContext) -> String {
    let selection = unsafe { SendMessageW(ctx.audio_combo, CB_GETCURSEL, None, None) }.0;
    if selection < 0 {
        return String::new();
    }
    ctx.audio_device_ids
        .get(selection as usize)
        .cloned()
        .unwrap_or_default()
}

fn refresh_update_texts(ctx: &mut DialogContext) {
    let strings = Strings::for_language(ctx.language);
    let (status, button): (String, String) = match &ctx.update_status {
        UpdateUiStatus::Idle => (
            String::new(),
            strings.update_search_button.to_string(),
        ),
        UpdateUiStatus::Searching => (
            strings.update_searching_status.to_string(),
            strings.update_searching_button.to_string(),
        ),
        UpdateUiStatus::UpToDate => (
            strings.update_up_to_date(env!("CARGO_PKG_VERSION")),
            strings.update_search_button.to_string(),
        ),
        UpdateUiStatus::Available(version) => (
            strings.update_available(version),
            strings.download_update(version),
        ),
        UpdateUiStatus::CheckError(error) => (
            strings.update_error(error),
            strings.update_search_button.to_string(),
        ),
        UpdateUiStatus::Downloading { .. } => (
            strings.update_downloading_status.to_string(),
            strings.update_downloading_button.to_string(),
        ),
        UpdateUiStatus::Verifying => (
            strings.update_verifying_status.to_string(),
            strings.update_verifying_button.to_string(),
        ),
        UpdateUiStatus::InstallError(error) => {
            let button = ctx
                .pending_update
                .as_ref()
                .map(|info| strings.download_update(&info.version))
                .unwrap_or_else(|| strings.update_search_button.to_string());
            (strings.update_error(error), button)
        }
        UpdateUiStatus::Downloaded(version) => (
            strings.update_ready_status.to_string(),
            strings.install_now(version),
        ),
    };
    set_text(ctx.status_label, &status);
    set_text(ctx.update_button, &button);
    invalidate(ctx.status_label);
    invalidate(ctx.update_button);
    invalidate(ctx.progress_bar);
}

fn apply_language(ctx: &mut DialogContext, dlg: HWND) {
    let strings = Strings::for_language(ctx.language);
    if let Some(first) = ctx.audio_device_labels.first_mut() {
        *first = strings.audio_output_default.to_string();
    }
    set_text(dlg, strings.settings_title);
    set_text(ctx.focus_check, strings.focus_check);
    set_text(ctx.max_check, strings.maximize_check);
    set_text(ctx.autostart_check, strings.autostart_check);
    let update_mode_selection =
        unsafe { SendMessageW(ctx.update_mode_combo, CB_GETCURSEL, None, None) }.0;
    unsafe {
        SendMessageW(ctx.update_mode_combo, CB_RESETCONTENT, None, None);
        let manual = wide(strings.update_mode_manual);
        let automatic = wide(strings.update_mode_auto);
        SendMessageW(
            ctx.update_mode_combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(manual.as_ptr() as isize)),
        );
        SendMessageW(
            ctx.update_mode_combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(automatic.as_ptr() as isize)),
        );
        let index = if update_mode_selection == 1 { 1 } else { 0 };
        SendMessageW(
            ctx.update_mode_combo,
            CB_SETCURSEL,
            Some(WPARAM(index)),
            None,
        );
    }
    set_text(ctx.open_config_button, strings.open_config_button);
    set_text(ctx.done_button, strings.done_button);
    refresh_update_texts(ctx);
    for hwnd in [
        dlg,
        ctx.focus_check,
        ctx.max_check,
        ctx.autostart_check,
        ctx.update_button,
        ctx.open_config_button,
        ctx.done_button,
        ctx.status_label,
        ctx.progress_bar,
        ctx.combo,
        ctx.language_combo,
        ctx.log_level_combo,
        ctx.update_mode_combo,
        ctx.audio_combo,
    ] {
        invalidate(hwnd);
    }
}

fn invalidate(hwnd: HWND) {
    unsafe {
        InvalidateRect(hwnd, ptr::null(), 1);
    }
}

fn dialog_context(hwnd: HWND) -> Option<&'static mut DialogContext> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut DialogContext;
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { &mut *ptr })
    }
}

fn post_update_result(dlg: HWND, result: UpdateThreadResult) {
    let boxed = Box::new(result);
    let ptr = Box::into_raw(boxed) as isize;
    if unsafe { PostMessageW(Some(dlg), WM_APP_UPDATE_RESULT, WPARAM(0), LPARAM(ptr)) }.is_err() {
        unsafe {
            drop(Box::from_raw(ptr as *mut UpdateThreadResult));
        }
    }
}

fn start_update_search(ctx: &mut DialogContext, dlg: HWND) {
    if ctx.update_busy {
        return;
    }
    ctx.update_busy = true;
    ctx.pending_update = None;
    ctx.staged_update = None;
    ctx.progress_phase = 0;
    unsafe {
        KillTimer(dlg, PROGRESS_TIMER_ID);
    }
    ctx.status_color = COLOR_TEXT_SECONDARY;
    ctx.update_status = UpdateUiStatus::Searching;
    refresh_update_texts(ctx);
    let channel = read_channel(ctx.combo);
    let dlg_addr = dlg.0 as isize;
    let _ = thread::Builder::new()
        .name("rostfunk-settings-update-check".to_owned())
        .spawn(move || {
            let result = updater::check_for_update(&channel);
            post_update_result(
                HWND(dlg_addr as *mut c_void),
                UpdateThreadResult::Check(result),
            );
        });
}

fn start_update_download(ctx: &mut DialogContext, dlg: HWND, info: UpdateInfo) {
    if ctx.update_busy {
        return;
    }
    ctx.update_busy = true;
    ctx.pending_update = Some(info.clone());
    ctx.staged_update = None;
    ctx.progress_phase = 0;
    ctx.status_color = COLOR_STATUS_UPDATE;
    ctx.update_status = UpdateUiStatus::Downloading {
        downloaded: 0,
        total: info.size,
    };
    refresh_update_texts(ctx);
    unsafe {
        SetTimer(
            dlg,
            PROGRESS_TIMER_ID,
            40,
            ptr::null(),
        );
    }
    let dlg_addr = dlg.0 as isize;
    let _ = thread::Builder::new()
        .name("rostfunk-settings-update-download".to_owned())
        .spawn(move || {
            let hwnd = HWND(dlg_addr as *mut c_void);
            let result = updater::download_and_verify_update(&info, |progress| {
                post_update_result(hwnd, UpdateThreadResult::Progress(progress));
            });
            post_update_result(hwnd, UpdateThreadResult::Download(result));
        });
}

unsafe fn invoke_change<F>(data: *mut c_void, settings: &Settings)
where
    F: FnMut(&Settings),
{
    let callback = unsafe { &mut *(data as *mut F) };
    callback(settings);
}

fn current_settings(ctx: &DialogContext) -> Settings {
    Settings {
        device_name: ctx.device_name.clone(),
        focus_on_connect: ctx.focus_on_connect,
        start_maximized: ctx.start_maximized,
        auto_check_updates: read_update_mode(ctx),
        auto_install_updates: read_update_mode(ctx),
        update_channel: read_channel(ctx.combo),
        language: read_language(ctx.language_combo),
        audio_output_device: read_audio_device(ctx),
        log_level: read_log_level(ctx),
    }
}

fn emit_change(ctx: &DialogContext) {
    let settings = current_settings(ctx);
    unsafe {
        (ctx.on_change)(ctx.on_change_data, &settings);
    }
}

fn flush_device_name(ctx: &mut DialogContext, dlg: HWND) {
    if ctx.device_timer_active {
        unsafe {
            KillTimer(dlg, DEVICE_NAME_TIMER_ID);
        }
        ctx.device_timer_active = false;
    }
    let raw_name = read_text(ctx.edit);
    let trimmed = raw_name.trim();
    let device_name = if trimmed.is_empty() {
        "Rostfunk".to_string()
    } else {
        trimmed.to_string()
    };
    if device_name != ctx.device_name {
        ctx.device_name = device_name;
        emit_change(ctx);
    }
}

fn schedule_device_name_save(ctx: &mut DialogContext, dlg: HWND) {
    if ctx.device_timer_active {
        unsafe {
            KillTimer(dlg, DEVICE_NAME_TIMER_ID);
        }
        ctx.device_timer_active = false;
    }
    let timer = unsafe {
        SetTimer(
            dlg,
            DEVICE_NAME_TIMER_ID,
            DEVICE_NAME_DEBOUNCE_MS,
            ptr::null(),
        )
    };
    if timer == 0 {
        flush_device_name(ctx, dlg);
    } else {
        ctx.device_timer_active = true;
    }
}

unsafe extern "system" fn button_subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(ctx) = dialog_context(hwnd) else {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    let old_proc = if hwnd == ctx.done_button {
        ctx.done_old_proc
    } else if hwnd == ctx.open_config_button {
        ctx.open_config_old_proc
    } else {
        ctx.update_old_proc
    };
    match message {
        WM_MOUSEMOVE => {
            if ctx.hovered_button != hwnd {
                let previous = ctx.hovered_button;
                ctx.hovered_button = hwnd;
                if !previous.0.is_null() {
                    invalidate(previous);
                }
                invalidate(hwnd);
            }
            let mut event = TrackMouseEventStruct {
                cb_size: size_of::<TrackMouseEventStruct>() as u32,
                dw_flags: TME_LEAVE,
                hwnd_track: hwnd,
                dw_hover_time: 0,
            };
            unsafe {
                TrackMouseEvent(&mut event);
                CallWindowProcW(old_proc, hwnd, message, wparam, lparam)
            }
        }
        WM_MOUSELEAVE => {
            if ctx.hovered_button == hwnd {
                ctx.hovered_button = HWND::default();
                invalidate(hwnd);
            }
            unsafe { CallWindowProcW(old_proc, hwnd, message, wparam, lparam) }
        }
        _ => unsafe { CallWindowProcW(old_proc, hwnd, message, wparam, lparam) },
    }
}

#[repr(C)]
struct DrawItemStruct {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    hwnd_item: HWND,
    hdc: *mut c_void,
    rc_item: RECT,
    item_data: usize,
}

fn log_level_for_item(item: u32) -> &'static str {
    LOG_LEVEL_ITEMS
        .get(item as usize)
        .copied()
        .unwrap_or(LOG_LEVEL_ITEMS[LOG_LEVEL_DEFAULT_INDEX])
}

fn draw_log_level_combo_closed(ctx: &DialogContext, combo: HWND, hdc: *mut c_void) {
    let mut rect = RECT::default();
    if unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(combo, &mut rect) }.is_err()
    {
        return;
    }
    unsafe {
        FillRect(hdc, &rect, ctx.card_brush);
    }
    fill_round_rect(hdc, &rect, ctx.s(6), COLOR_INPUT, COLOR_COMBO_BORDER);
    let selection = unsafe { SendMessageW(combo, CB_GETCURSEL, None, None) }.0;
    let label = if selection >= 0 {
        log_level_for_item(selection as u32)
    } else {
        LOG_LEVEL_ITEMS[LOG_LEVEL_DEFAULT_INDEX]
    };
    let mut text_rect = RECT {
        left: rect.left + ctx.s(12),
        top: rect.top,
        right: rect.right - ctx.s(32),
        bottom: rect.bottom,
    };
    draw_text_font(
        hdc,
        label,
        &mut text_rect,
        COLOR_TEXT_PRIMARY,
        ctx.font,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    controls::draw_combo_chevron(ctx, hdc, &rect);
}

unsafe fn draw_log_level_item(ctx: &DialogContext, lparam: LPARAM) {
    const ODS_SELECTED: u32 = 0x0001;
    let dis = unsafe { &*(lparam.0 as *const DrawItemStruct) };
    let hdc = dis.hdc;
    let rect = dis.rc_item;
    let selected = (dis.item_state & ODS_SELECTED) != 0;
    unsafe {
        let brush = CreateSolidBrush(if selected {
            COLOR_HIGHLIGHT
        } else {
            COLOR_INPUT
        });
        FillRect(hdc, &rect, brush);
        DeleteObject(brush);
    }
    let item = if dis.item_id == u32::MAX {
        let selection = unsafe { SendMessageW(ctx.log_level_combo, CB_GETCURSEL, None, None) }.0;
        if selection >= 0 {
            selection as u32
        } else {
            LOG_LEVEL_DEFAULT_INDEX as u32
        }
    } else {
        dis.item_id
    };
    let mut text_rect = RECT {
        left: rect.left + ctx.s(12),
        top: rect.top,
        right: rect.right - ctx.s(8),
        bottom: rect.bottom,
    };
    draw_text_font(
        hdc,
        log_level_for_item(item),
        &mut text_rect,
        COLOR_TEXT_PRIMARY,
        ctx.font,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
}

unsafe extern "system" fn combo_subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(ctx) = dialog_context(hwnd) else {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    let old_proc = if hwnd == ctx.language_combo {
        ctx.language_combo_old_proc
    } else if hwnd == ctx.log_level_combo {
        ctx.log_level_combo_old_proc
    } else if hwnd == ctx.update_mode_combo {
        ctx.update_mode_combo_old_proc
    } else if hwnd == ctx.audio_combo {
        ctx.audio_combo_old_proc
    } else {
        ctx.combo_old_proc
    };
    match message {
        WM_ERASEBKGND => LRESULT(1),
        WM_NCPAINT => LRESULT(0),
        WM_PAINT => {
            let mut paint: PaintStruct = unsafe { std::mem::zeroed() };
            let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
            if !hdc.is_null() {
                if hwnd == ctx.log_level_combo {
                    draw_log_level_combo_closed(ctx, hwnd, hdc);
                } else {
                    controls::draw_combo_closed(ctx, hwnd, hdc);
                }
                unsafe {
                    EndPaint(hwnd, &paint);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL if hwnd == ctx.audio_combo => {
            let delta = ((wparam.0 >> 16) as i16) as i32;
            let step = if delta > 0 {
                -1isize
            } else if delta < 0 {
                1isize
            } else {
                0isize
            };
            let len = ctx.audio_device_labels.len();
            if len > 0 && step != 0 {
                let current =
                    unsafe { SendMessageW(hwnd, CB_GETCURSEL, None, None) }.0;
                let next = (current + step).clamp(0, (len - 1) as isize);
                unsafe {
                    SendMessageW(hwnd, CB_SETCURSEL, Some(WPARAM(next as usize)), None);
                }
                ctx.audio_combo_scroll = controls::clamp_audio_scroll(ctx, next);
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_VSCROLL if hwnd == ctx.audio_combo => {
            let code = (wparam.0 & 0xFFFF) as u32;
            if code == 4 || code == 5 {
                let position = ((wparam.0 >> 16) & 0xFFFF) as isize;
                ctx.audio_combo_scroll = controls::clamp_audio_scroll(ctx, position);
            } else {
                let delta = match code {
                    0 => -1isize,
                    1 => 1isize,
                    2 => -(AUDIO_COMBO_VISIBLE_ROWS as isize),
                    3 => AUDIO_COMBO_VISIBLE_ROWS as isize,
                    _ => 0,
                };
                let current = ctx.audio_combo_scroll as isize;
                ctx.audio_combo_scroll = controls::clamp_audio_scroll(ctx, current + delta);
            }
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN if hwnd == ctx.audio_combo => {
            let key = wparam.0 as u32;
            if key == 0x26 || key == 0x28 || key == 0x21 || key == 0x22 {
                let dropped =
                    unsafe { SendMessageW(hwnd, CB_GETDROPPEDSTATE, None, None) }.0 != 0;
                if dropped {
                    let delta = match key {
                        0x26 => -1isize,
                        0x28 => 1isize,
                        0x21 => -(AUDIO_COMBO_VISIBLE_ROWS as isize),
                        0x22 => AUDIO_COMBO_VISIBLE_ROWS as isize,
                        _ => 0,
                    };
                    let current = ctx.audio_combo_scroll as isize;
                    ctx.audio_combo_scroll = controls::clamp_audio_scroll(ctx, current + delta);
                    invalidate(hwnd);
                    LRESULT(0)
                } else {
                    let result =
                        unsafe { CallWindowProcW(old_proc, hwnd, message, wparam, lparam) };
                    let selection =
                        unsafe { SendMessageW(hwnd, CB_GETCURSEL, None, None) }.0;
                    if selection >= 0 {
                        ctx.audio_combo_scroll = controls::clamp_audio_scroll(ctx, selection);
                    }
                    result
                }
            } else {
                unsafe { CallWindowProcW(old_proc, hwnd, message, wparam, lparam) }
            }
        }
        _ => unsafe { CallWindowProcW(old_proc, hwnd, message, wparam, lparam) },
    }
}

unsafe extern "system" fn settings_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            if let Some(ctx) = dialog_context(hwnd) {
                let mut paint: PaintStruct = unsafe { std::mem::zeroed() };
                let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
                if !hdc.is_null() {
                    controls::paint_dialog(ctx, hwnd, hdc);
                    unsafe {
                        EndPaint(hwnd, &paint);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CTLCOLORDLG => {
            if let Some(ctx) = dialog_context(hwnd) {
                LRESULT(ctx.bg_brush as isize)
            } else {
                LRESULT(0)
            }
        }
        WM_CTLCOLORSTATIC => {
            if let Some(ctx) = dialog_context(hwnd) {
                let hdc = wparam.0 as *mut c_void;
                unsafe {
                    SetBkMode(hdc, 2);
                    SetBkColor(hdc, COLOR_CARD);
                    SetTextColor(hdc, ctx.status_color);
                }
                LRESULT(ctx.card_brush as isize)
            } else {
                LRESULT(0)
            }
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            if let Some(ctx) = dialog_context(hwnd) {
                let hdc = wparam.0 as *mut c_void;
                unsafe {
                    SetBkMode(hdc, 2);
                    SetBkColor(hdc, COLOR_INPUT);
                    SetTextColor(hdc, COLOR_TEXT_PRIMARY);
                }
                LRESULT(ctx.surface_brush as isize)
            } else {
                LRESULT(0)
            }
        }
        WM_CTLCOLORBTN => {
            if let Some(ctx) = dialog_context(hwnd) {
                let hdc = wparam.0 as *mut c_void;
                let control = HWND(lparam.0 as *mut c_void);
                let on_card = control == ctx.focus_check
                    || control == ctx.max_check
                    || control == ctx.autostart_check
                    || control == ctx.update_button;
                unsafe {
                    SetBkColor(hdc, if on_card { COLOR_CARD } else { COLOR_WINDOW_BG });
                    SetTextColor(hdc, COLOR_TEXT_PRIMARY);
                }
                LRESULT(if on_card {
                    ctx.card_brush as isize
                } else {
                    ctx.bg_brush as isize
                })
            } else {
                LRESULT(0)
            }
        }
        WM_DRAWITEM => {
            if let Some(ctx) = dialog_context(hwnd) {
                let ctl_id = unsafe {
                    (*(lparam.0 as *const DrawItemStruct)).ctl_id as i32
                };
                if ctl_id == ID_LOG_LEVEL_COMBO {
                    unsafe {
                        draw_log_level_item(ctx, lparam);
                    }
                } else {
                    unsafe {
                        controls::handle_draw_item(ctx, lparam);
                    }
                }
            }
            LRESULT(1)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let notification = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let Some(ctx) = dialog_context(hwnd) else {
                return LRESULT(0);
            };
            match id {
                ID_DONE_BUTTON => {
                    flush_device_name(ctx, hwnd);
                    ctx.done = true;
                }
                ID_DEVICE_EDIT => match notification {
                    EN_CHANGE => schedule_device_name_save(ctx, hwnd),
                    EN_KILLFOCUS => flush_device_name(ctx, hwnd),
                    _ => {}
                },
                ID_OPEN_CONFIG_BUTTON => {
                    let _ = crate::tray::open_in_default_editor(&crate::config::config_path());
                }
                ID_FOCUS_CHECK => {
                    ctx.focus_on_connect = !ctx.focus_on_connect;
                    invalidate(ctx.focus_check);
                    emit_change(ctx);
                }
                ID_MAXIMIZED_CHECK => {
                    ctx.start_maximized = !ctx.start_maximized;
                    invalidate(ctx.max_check);
                    emit_change(ctx);
                }
                ID_UPDATE_MODE_COMBO => {
                    if notification == CBN_SELCHANGE {
                        ctx.auto_install_updates = read_update_mode(ctx);
                        invalidate(ctx.update_mode_combo);
                        emit_change(ctx);
                    }
                }
                ID_AUTOSTART_CHECK => {
                    ctx.autostart = !ctx.autostart;
                    invalidate(ctx.autostart_check);
                    let autostart_result = if ctx.autostart {
                        crate::tray::enable_autostart()
                    } else {
                        crate::tray::disable_autostart()
                    };
                    if let Err(error) = autostart_result {
                        eprintln!("[Rostfunk] Autostart konnte nicht angepasst werden: {error}");
                    }
                }
                ID_CHANNEL_COMBO => {
                    if notification == CBN_SELCHANGE {
                        emit_change(ctx);
                    }
                }
                ID_LANGUAGE_COMBO => {
                    if notification == CBN_SELCHANGE {
                        let selection =
                            unsafe { SendMessageW(ctx.language_combo, CB_GETCURSEL, None, None) }.0;
                        ctx.language = match selection {
                            1 => Language::De,
                            2 => Language::En,
                            _ => Language::detect_system(),
                        };
                        apply_language(ctx, hwnd);
                        emit_change(ctx);
                    }
                }
                ID_AUDIO_COMBO => {
                    if notification == CBN_SELCHANGE {
                        emit_change(ctx);
                    }
                }
                ID_LOG_LEVEL_COMBO => {
                    if notification == CBN_SELCHANGE {
                        invalidate(ctx.log_level_combo);
                        emit_change(ctx);
                    }
                }
                ID_UPDATE_BUTTON => {
                    if ctx.update_busy {
                        // ignore while a check or download is running
                    } else if let Some(staged) = ctx.staged_update.clone() {
                        match updater::schedule_replace(&staged) {
                            Ok(()) => {
                                flush_device_name(ctx, hwnd);
                                ctx.install_finished = true;
                                ctx.done = true;
                            }
                            Err(error) => {
                                ctx.status_color = COLOR_STATUS_ERROR;
                                ctx.update_status = UpdateUiStatus::InstallError(error);
                                refresh_update_texts(ctx);
                            }
                        }
                    } else if let Some(info) = ctx.pending_update.clone() {
                        start_update_download(ctx, hwnd, info);
                    } else {
                        start_update_search(ctx, hwnd);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_UPDATE_RESULT => {
            let ptr = lparam.0 as *mut UpdateThreadResult;
            if !ptr.is_null() {
                let message = unsafe { *Box::from_raw(ptr) };
                if let Some(ctx) = dialog_context(hwnd) {
                    match message {
                        UpdateThreadResult::Check(Ok(None)) => {
                            ctx.update_busy = false;
                            ctx.pending_update = None;
                            ctx.status_color = COLOR_STATUS_OK;
                            ctx.update_status = UpdateUiStatus::UpToDate;
                            refresh_update_texts(ctx);
                        }
                        UpdateThreadResult::Check(Ok(Some(info))) => {
                            ctx.update_busy = false;
                            let version = info.version.clone();
                            ctx.pending_update = Some(info);
                            ctx.status_color = COLOR_STATUS_UPDATE;
                            ctx.update_status = UpdateUiStatus::Available(version);
                            refresh_update_texts(ctx);
                        }
                        UpdateThreadResult::Check(Err(error)) => {
                            ctx.update_busy = false;
                            ctx.pending_update = None;
                            ctx.status_color = COLOR_STATUS_ERROR;
                            ctx.update_status = UpdateUiStatus::CheckError(error);
                            refresh_update_texts(ctx);
                        }
                        UpdateThreadResult::Progress(progress) => match progress {
                            UpdateProgress::Downloading { downloaded, total } => {
                                if ctx.update_busy {
                                    ctx.update_status =
                                        UpdateUiStatus::Downloading { downloaded, total };
                                    refresh_update_texts(ctx);
                                }
                            }
                            UpdateProgress::Verifying => {
                                if ctx.update_busy {
                                    ctx.update_status = UpdateUiStatus::Verifying;
                                    refresh_update_texts(ctx);
                                }
                            }
                        },
                        UpdateThreadResult::Download(Ok(staged)) => {
                            ctx.update_busy = false;
                            unsafe {
                                KillTimer(hwnd, PROGRESS_TIMER_ID);
                            }
                            ctx.pending_update = None;
                            let version = staged.version.clone();
                            ctx.staged_update = Some(staged);
                            ctx.status_color = COLOR_STATUS_OK;
                            ctx.update_status = UpdateUiStatus::Downloaded(version);
                            refresh_update_texts(ctx);
                        }
                        UpdateThreadResult::Download(Err(error)) => {
                            ctx.update_busy = false;
                            unsafe {
                                KillTimer(hwnd, PROGRESS_TIMER_ID);
                            }
                            ctx.status_color = COLOR_STATUS_ERROR;
                            ctx.update_status = UpdateUiStatus::InstallError(error);
                            refresh_update_texts(ctx);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == DEVICE_NAME_TIMER_ID {
                if let Some(ctx) = dialog_context(hwnd) {
                    flush_device_name(ctx, hwnd);
                }
            } else if wparam.0 == PROGRESS_TIMER_ID {
                if let Some(ctx) = dialog_context(hwnd) {
                    if matches!(
                        ctx.update_status,
                        UpdateUiStatus::Downloading { .. } | UpdateUiStatus::Verifying
                    ) {
                        ctx.progress_phase = ctx.progress_phase.wrapping_add(1);
                        invalidate(ctx.progress_bar);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Some(ctx) = dialog_context(hwnd) {
                flush_device_name(ctx, hwnd);
                ctx.done = true;
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u32;
            if key == 0x1B || key == 0x0D {
                if let Some(ctx) = dialog_context(hwnd) {
                    flush_device_name(ctx, hwnd);
                    ctx.done = true;
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, PROGRESS_TIMER_ID);
            }
            if let Some(ctx) = dialog_context(hwnd) {
                flush_device_name(ctx, hwnd);
                if ctx.device_timer_active {
                    unsafe {
                        KillTimer(hwnd, DEVICE_NAME_TIMER_ID);
                    }
                    ctx.device_timer_active = false;
                }
                ctx.done = true;
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
