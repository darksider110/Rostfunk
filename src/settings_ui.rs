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
    CBS_OWNERDRAWFIXED, ES_AUTOHSCROLL, GWLP_USERDATA, GWLP_WNDPROC, HMENU, IDCANCEL,
    IDI_APPLICATION, IDOK, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, WM_APP, WM_COMMAND, WM_CLOSE,
    WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
    WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND, WM_KEYDOWN, WM_MOUSEMOVE, WM_NCPAINT, WM_PAINT, WM_SETFONT,
    WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_EX_APPWINDOW,
    WS_EX_CONTROLPARENT, WS_EX_DLGMODALFRAME, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    WINDOW_EX_STYLE, WINDOW_STYLE,
};

use crate::config::Settings;
use crate::updater::{self, UpdateInfo};

const SETTINGS_CLASS_NAME: &str = "RostfunkSettingsWindowClass";
const SETTINGS_WINDOW_TITLE: &str = "Einstellungen";

const ID_DEVICE_EDIT: i32 = 101;
const ID_FOCUS_CHECK: i32 = 102;
const ID_MAXIMIZED_CHECK: i32 = 103;
const ID_AUTO_CHECK: i32 = 104;
const ID_CHANNEL_COMBO: i32 = 105;
const ID_OPEN_CONFIG_BUTTON: i32 = 106;
const ID_AUTOSTART_CHECK: i32 = 107;
const ID_UPDATE_BUTTON: i32 = 108;

const WM_APP_UPDATE_RESULT: u32 = WM_APP + 50;
const WM_APP_QUIT: u32 = WM_APP + 3;
const WM_MOUSELEAVE: u32 = 0x02A3;

const EM_SETMARGINS: u32 = 0x00D3;
const EC_LEFTMARGIN: u32 = 0x0001;
const EC_RIGHTMARGIN: u32 = 0x0002;
const SS_CENTERIMAGE: u32 = 0x0200;
const SS_ENDELLIPSIS: u32 = 0x4000;

const TME_LEAVE: u32 = 0x0002;

// COLORREF values are 0x00BBGGRR.
const COLOR_WINDOW_BG: u32 = 0x001D_1916; // #16191D
const COLOR_CARD: u32 = 0x0026_201C; // #1C2026
const COLOR_CARD_BORDER: u32 = 0x003A_312B; // #2B313A
const COLOR_INPUT: u32 = 0x0030_2823; // #232830
const COLOR_INPUT_PRESSED: u32 = 0x0036_2E29; // #292E35
const COLOR_INPUT_HOVER: u32 = 0x003B_312B; // #2B313B
const COLOR_COMBO_BORDER: u32 = 0x0046_3B34; // #343B46
const COLOR_DIVIDER: u32 = 0x0034_2C26; // #262C34
const COLOR_TEXT_MUTED: u32 = 0x009E_948B; // #8B949E
const COLOR_TEXT_SECONDARY: u32 = 0x00AF_A39A; // #9AA3AF
const COLOR_TEXT_PRIMARY: u32 = 0x00EF_ECEA; // #EAECEF
const COLOR_ACCENT: u32 = 0x0039_5DD9; // #D95D39
const COLOR_ACCENT_HOVER: u32 = 0x0047_6BE4; // #E46B47
const COLOR_ACCENT_PRESSED: u32 = 0x002E_4EBF; // #BF4E2E
const COLOR_CHECK_BORDER: u32 = 0x0060_524A; // #4A5260
const COLOR_HIGHLIGHT: u32 = 0x003F_352E; // #2E353F
const COLOR_STATUS_OK: u32 = 0x00B7_E76E; // #6EE7B7
const COLOR_STATUS_UPDATE: u32 = 0x0074_BAFD; // #FDBA74
const COLOR_STATUS_ERROR: u32 = 0x00A5_A5FC; // #FCA5A5
const COLOR_WHITE: u32 = 0x00FF_FFFF;

const COLOR_BTNFACE: i32 = 15;

const ODS_SELECTED: u32 = 0x0001;

const DT_LEFT: u32 = 0x0000;
const DT_CENTER: u32 = 0x0001;
const DT_RIGHT: u32 = 0x0002;
const DT_VCENTER: u32 = 0x0004;
const DT_SINGLELINE: u32 = 0x0020;
const DT_NOPREFIX: u32 = 0x0800;
const DT_END_ELLIPSIS: u32 = 0x8000;

const TRANSPARENT: i32 = 1;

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
    fn CreatePen(style: i32, width: i32, color: u32) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn FillRect(hdc: *mut c_void, rect: *const RECT, brush: *mut c_void) -> i32;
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
    fn SetBkColor(hdc: *mut c_void, color: u32) -> u32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn DrawTextW(
        hdc: *mut c_void,
        text: *const u16,
        count: i32,
        rect: *mut RECT,
        format: u32,
    ) -> i32;
    fn MoveToEx(hdc: *mut c_void, x: i32, y: i32, old: *mut c_void) -> i32;
    fn LineTo(hdc: *mut c_void, x: i32, y: i32) -> i32;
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

enum UpdateThreadResult {
    Check(Result<Option<UpdateInfo>, String>),
    Install(Result<(), String>),
}

#[derive(Clone, Copy)]
enum ButtonKind {
    Primary,
    Accent,
    Secondary,
    Subtle,
}

struct DialogContext {
    owner: HWND,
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
    auto_check: HWND,
    autostart_check: HWND,
    combo: HWND,
    combo_old_proc: isize,
    status_label: HWND,
    update_button: HWND,
    update_old_proc: isize,
    cancel_button: HWND,
    cancel_old_proc: isize,
    open_config_button: HWND,
    open_config_old_proc: isize,
    save_button: HWND,
    save_old_proc: isize,
    hovered_button: HWND,
    status_color: u32,
    focus_on_connect: bool,
    start_maximized: bool,
    auto_check_updates: bool,
    autostart: bool,
    pending_update: Option<UpdateInfo>,
    update_busy: bool,
    result: Option<Settings>,
    done: bool,
}

impl DialogContext {
    fn s(&self, value: i32) -> i32 {
        scale(self.dpi, value)
    }
}

fn scale(dpi: u32, value: i32) -> i32 {
    ((value as f64) * (dpi as f64) / 96.0).round() as i32
}

pub fn show_settings_dialog(owner: HWND, current: &Settings) -> Option<Settings> {
    let class_name = wide(SETTINGS_CLASS_NAME);
    let title = wide(SETTINGS_WINDOW_TITLE);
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
            return None;
        }
    }

    let raw_dpi = unsafe { GetDpiForWindow(owner) };
    let dpi = if raw_dpi == 0 { 96 } else { raw_dpi };
    let s = |value: i32| scale(dpi, value);

    let face_ui = wide("Segoe UI");
    let face_symbol = wide("Segoe UI Symbol");
    let font = unsafe {
        CreateFontW(
            -s(15),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            face_ui.as_ptr(),
        )
    };
    let header_font = unsafe {
        CreateFontW(
            -s(11),
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            face_ui.as_ptr(),
        )
    };
    let check_font = unsafe {
        CreateFontW(
            -s(13),
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            face_symbol.as_ptr(),
        )
    };

    let dlg_width = s(496);
    let dlg_height = s(517);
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
            return None;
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
        s(34),
        s(77),
        s(412),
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
        s(32),
        s(257),
        s(220),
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

    let focus_check = create_control(
        "BUTTON",
        "Bei Verbindung automatisch in den Vordergrund",
        owner_draw_style,
        s(32),
        s(119),
        s(416),
        s(24),
        dlg,
        ID_FOCUS_CHECK,
        instance,
        font,
    );
    let max_check = create_control(
        "BUTTON",
        "Spiegelung maximiert starten",
        owner_draw_style,
        s(32),
        s(149),
        s(416),
        s(24),
        dlg,
        ID_MAXIMIZED_CHECK,
        instance,
        font,
    );
    let auto_check = create_control(
        "BUTTON",
        "Beim Start automatisch nach Updates suchen",
        owner_draw_style,
        s(32),
        s(303),
        s(416),
        s(24),
        dlg,
        ID_AUTO_CHECK,
        instance,
        font,
    );
    let autostart_check = create_control(
        "BUTTON",
        "Mit Windows starten",
        owner_draw_style,
        s(32),
        s(333),
        s(416),
        s(24),
        dlg,
        ID_AUTOSTART_CHECK,
        instance,
        font,
    );
    let update_button = create_control(
        "BUTTON",
        "Jetzt nach Updates suchen",
        owner_draw_style,
        s(32),
        s(373),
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
        s(232),
        s(373),
        s(216),
        s(30),
        dlg,
        0,
        instance,
        font,
    );
    let open_config_button = create_control(
        "BUTTON",
        "config.ini öffnen",
        owner_draw_style,
        s(16),
        s(443),
        s(150),
        s(28),
        dlg,
        ID_OPEN_CONFIG_BUTTON,
        instance,
        font,
    );
    let cancel_button = create_control(
        "BUTTON",
        "Abbrechen",
        owner_draw_style,
        s(280),
        s(443),
        s(88),
        s(28),
        dlg,
        IDCANCEL.0,
        instance,
        font,
    );
    let save_button = create_control(
        "BUTTON",
        "Speichern",
        owner_draw_style,
        s(376),
        s(443),
        s(88),
        s(28),
        dlg,
        IDOK.0,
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
    }

    let autostart = crate::tray::is_autostart_enabled();
    let mut ctx = Box::new(DialogContext {
        owner,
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
        auto_check,
        autostart_check,
        combo,
        combo_old_proc: 0,
        status_label,
        update_button,
        update_old_proc: 0,
        cancel_button,
        cancel_old_proc: 0,
        open_config_button,
        open_config_old_proc: 0,
        save_button,
        save_old_proc: 0,
        hovered_button: HWND::default(),
        status_color: COLOR_TEXT_SECONDARY,
        focus_on_connect: current.focus_on_connect,
        start_maximized: current.start_maximized,
        auto_check_updates: current.auto_check_updates,
        autostart,
        pending_update: None,
        update_busy: false,
        result: None,
        done: false,
    });
    let ctx_ptr = &mut *ctx as *mut DialogContext;
    unsafe {
        SetWindowLongPtrW(dlg, GWLP_USERDATA, ctx_ptr as isize);
        SetWindowLongPtrW(combo, GWLP_USERDATA, ctx_ptr as isize);
        ctx.combo_old_proc =
            SetWindowLongPtrW(combo, GWLP_WNDPROC, combo_subclass_proc as *const () as isize);
        for button in [save_button, cancel_button, open_config_button, update_button] {
            SetWindowLongPtrW(button, GWLP_USERDATA, ctx_ptr as isize);
        }
        ctx.save_old_proc =
            SetWindowLongPtrW(save_button, GWLP_WNDPROC, button_subclass_proc as *const () as isize);
        ctx.cancel_old_proc = SetWindowLongPtrW(
            cancel_button,
            GWLP_WNDPROC,
            button_subclass_proc as *const () as isize,
        );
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

    ctx.result.take()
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

fn read_text(hwnd: HWND) -> String {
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
    let channel = read_channel(ctx.combo);
    ctx.update_busy = true;
    ctx.pending_update = None;
    ctx.status_color = COLOR_TEXT_SECONDARY;
    set_text(ctx.status_label, "Suche nach Updates...");
    set_text(ctx.update_button, "Suche...");
    invalidate(ctx.update_button);
    invalidate(ctx.status_label);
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

fn start_update_install(ctx: &mut DialogContext, dlg: HWND, info: UpdateInfo) {
    if ctx.update_busy {
        return;
    }
    ctx.update_busy = true;
    ctx.status_color = COLOR_STATUS_UPDATE;
    set_text(ctx.status_label, "Update wird heruntergeladen...");
    set_text(ctx.update_button, "Wird installiert...");
    invalidate(ctx.update_button);
    invalidate(ctx.status_label);
    let dlg_addr = dlg.0 as isize;
    let _ = thread::Builder::new()
        .name("rostfunk-settings-update-install".to_owned())
        .spawn(move || {
            let result = updater::download_and_schedule_replace(&info);
            post_update_result(
                HWND(dlg_addr as *mut c_void),
                UpdateThreadResult::Install(result),
            );
        });
}

fn save_from_controls(ctx: &mut DialogContext) {
    let raw_name = read_text(ctx.edit);
    let trimmed = raw_name.trim();
    let device_name = if trimmed.is_empty() {
        "Rostfunk".to_string()
    } else {
        trimmed.to_string()
    };
    let update_channel = read_channel(ctx.combo);
    let autostart_result = if ctx.autostart {
        crate::tray::enable_autostart()
    } else {
        crate::tray::disable_autostart()
    };
    if let Err(error) = autostart_result {
        eprintln!("[Rostfunk] Autostart konnte nicht angepasst werden: {error}");
    }
    ctx.result = Some(Settings {
        device_name,
        focus_on_connect: ctx.focus_on_connect,
        start_maximized: ctx.start_maximized,
        auto_check_updates: ctx.auto_check_updates,
        update_channel,
    });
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
    let old_proc = if hwnd == ctx.save_button {
        ctx.save_old_proc
    } else if hwnd == ctx.cancel_button {
        ctx.cancel_old_proc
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

unsafe extern "system" fn combo_subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(ctx) = dialog_context(hwnd) else {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    match message {
        WM_ERASEBKGND => LRESULT(1),
        WM_NCPAINT => LRESULT(0),
        WM_PAINT => {
            let mut paint: PaintStruct = unsafe { std::mem::zeroed() };
            let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
            if !hdc.is_null() {
                draw_combo_closed(ctx, hwnd, hdc);
                unsafe {
                    EndPaint(hwnd, &paint);
                }
            }
            LRESULT(0)
        }
        _ => unsafe { CallWindowProcW(ctx.combo_old_proc, hwnd, message, wparam, lparam) },
    }
}

fn draw_combo_closed(ctx: &DialogContext, combo: HWND, hdc: *mut c_void) {
    let mut rect = RECT::default();
    if unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetClientRect(combo, &mut rect)
    }
    .is_err()
    {
        return;
    }
    unsafe {
        FillRect(hdc, &rect, ctx.card_brush);
    }
    fill_round_rect(
        hdc,
        &rect,
        ctx.s(6),
        COLOR_INPUT,
        COLOR_COMBO_BORDER,
    );
    let selection = unsafe { SendMessageW(combo, CB_GETCURSEL, None, None) }.0;
    let label = if selection == 1 { "prerelease" } else { "stable" };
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

    let cx = rect.right - ctx.s(19);
    let cy = (rect.top + rect.bottom) / 2;
    let half_w = ctx.s(4);
    let half_h = ctx.s(2);
    unsafe {
        let pen = CreatePen(0, ctx.s(2).max(1), COLOR_TEXT_SECONDARY);
        let old_pen = SelectObject(hdc, pen);
        MoveToEx(hdc, cx - half_w, cy - half_h, ptr::null_mut());
        LineTo(hdc, cx, cy + half_h);
        LineTo(hdc, cx + half_w, cy - half_h);
        SelectObject(hdc, old_pen);
        DeleteObject(pen);
    }
}

fn fill_round_rect(
    hdc: *mut c_void,
    rect: &RECT,
    radius: i32,
    fill: u32,
    border: u32,
) {
    unsafe {
        let brush = CreateSolidBrush(fill);
        let pen = CreatePen(0, 1, border);
        let old_brush = SelectObject(hdc, brush);
        let old_pen = SelectObject(hdc, pen);
        RoundRect(
            hdc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            radius * 2,
            radius * 2,
        );
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        DeleteObject(pen);
        DeleteObject(brush);
    }
}

fn draw_text_font(
    hdc: *mut c_void,
    text: &str,
    rect: &mut RECT,
    color: u32,
    font: *mut c_void,
    format: u32,
) {
    let wide = wide(text);
    unsafe {
        let old_font = SelectObject(hdc, font);
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, color);
        DrawTextW(hdc, wide.as_ptr(), -1, rect, format);
        SelectObject(hdc, old_font);
    }
}

fn draw_checkbox(ctx: &DialogContext, dis: &DrawItemStruct, checked: bool) {
    let hdc = dis.hdc;
    let rect = dis.rc_item;
    unsafe {
        FillRect(hdc, &rect, ctx.card_brush);
    }

    let box_size = ctx.s(16);
    let box_left = rect.left;
    let box_top = rect.top + ((rect.bottom - rect.top) - box_size) / 2;
    let box_right = box_left + box_size;
    let box_bottom = box_top + box_size;
    let (fill_color, border_color) = if checked {
        (COLOR_ACCENT, COLOR_ACCENT)
    } else {
        (COLOR_INPUT, COLOR_CHECK_BORDER)
    };
    fill_round_rect(
        hdc,
        &RECT {
            left: box_left,
            top: box_top,
            right: box_right,
            bottom: box_bottom,
        },
        ctx.s(4),
        fill_color,
        border_color,
    );

    if checked {
        let mut glyph_rect = RECT {
            left: box_left,
            top: box_top,
            right: box_right,
            bottom: box_bottom,
        };
        draw_text_font(
            hdc,
            "✓",
            &mut glyph_rect,
            COLOR_WHITE,
            ctx.check_font,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }

    let label = read_text(dis.hwnd_item);
    let mut text_rect = RECT {
        left: box_right + ctx.s(10),
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    };
    draw_text_font(
        hdc,
        &label,
        &mut text_rect,
        COLOR_TEXT_PRIMARY,
        ctx.font,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}

fn draw_button(
    ctx: &DialogContext,
    dis: &DrawItemStruct,
    kind: ButtonKind,
    hovered: bool,
    background: *mut c_void,
) {
    let hdc = dis.hdc;
    let mut rect = dis.rc_item;
    let pressed = (dis.item_state & ODS_SELECTED) != 0;
    unsafe {
        FillRect(hdc, &rect, background);
    }

    let (fill_color, border_color, text_color) = match kind {
        ButtonKind::Primary => {
            let fill = if pressed {
                COLOR_ACCENT_PRESSED
            } else if hovered {
                COLOR_ACCENT_HOVER
            } else {
                COLOR_ACCENT
            };
            (fill, fill, COLOR_WHITE)
        }
        ButtonKind::Accent => {
            let fill = if pressed {
                COLOR_ACCENT_PRESSED
            } else if hovered {
                COLOR_ACCENT_HOVER
            } else {
                COLOR_ACCENT
            };
            (fill, fill, COLOR_WHITE)
        }
        ButtonKind::Secondary => {
            let fill = if pressed {
                COLOR_INPUT_PRESSED
            } else if hovered {
                COLOR_INPUT_HOVER
            } else {
                COLOR_INPUT
            };
            (fill, COLOR_COMBO_BORDER, COLOR_TEXT_PRIMARY)
        }
        ButtonKind::Subtle => {
            let fill = if pressed {
                COLOR_INPUT_PRESSED
            } else if hovered {
                COLOR_INPUT_HOVER
            } else {
                COLOR_INPUT
            };
            let text = if hovered {
                COLOR_TEXT_PRIMARY
            } else {
                COLOR_TEXT_SECONDARY
            };
            (fill, COLOR_COMBO_BORDER, text)
        }
    };

    fill_round_rect(hdc, &rect, ctx.s(6), fill_color, border_color);
    let label = read_text(dis.hwnd_item);
    draw_text_font(
        hdc,
        &label,
        &mut rect,
        text_color,
        ctx.font,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}

fn draw_combo_item(ctx: &DialogContext, dis: &DrawItemStruct) {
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
    let label = if dis.item_id == 1 {
        "prerelease"
    } else if dis.item_id == 0 {
        "stable"
    } else if dis.item_id == u32::MAX {
        let selection = unsafe { SendMessageW(ctx.combo, CB_GETCURSEL, None, None) }.0;
        if selection == 1 { "prerelease" } else { "stable" }
    } else {
        "stable"
    };
    let mut text_rect = RECT {
        left: rect.left + ctx.s(12),
        top: rect.top,
        right: rect.right - ctx.s(8),
        bottom: rect.bottom,
    };
    draw_text_font(
        hdc,
        label,
        &mut text_rect,
        COLOR_TEXT_PRIMARY,
        ctx.font,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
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
                    let mut client = RECT::default();
                    if unsafe {
                        windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client)
                    }
                    .is_ok()
                    {
                        unsafe {
                            FillRect(hdc, &client, ctx.bg_brush);
                        }
                        let card1 = RECT {
                            left: ctx.s(16),
                            top: ctx.s(16),
                            right: ctx.s(464),
                            bottom: ctx.s(188),
                        };
                        let card2 = RECT {
                            left: ctx.s(16),
                            top: ctx.s(200),
                            right: ctx.s(464),
                            bottom: ctx.s(416),
                        };
                        fill_round_rect(
                            hdc,
                            &card1,
                            ctx.s(10),
                            COLOR_CARD,
                            COLOR_CARD_BORDER,
                        );
                        fill_round_rect(
                            hdc,
                            &card2,
                            ctx.s(10),
                            COLOR_CARD,
                            COLOR_CARD_BORDER,
                        );

                        let mut header1 = RECT {
                            left: ctx.s(32),
                            top: ctx.s(27),
                            right: ctx.s(448),
                            bottom: ctx.s(43),
                        };
                        draw_text_font(
                            hdc,
                            "VERBINDUNG & FENSTER",
                            &mut header1,
                            COLOR_TEXT_MUTED,
                            ctx.header_font,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                        );
                        let mut header2 = RECT {
                            left: ctx.s(32),
                            top: ctx.s(211),
                            right: ctx.s(448),
                            bottom: ctx.s(227),
                        };
                        draw_text_font(
                            hdc,
                            "SYSTEM & UPDATES",
                            &mut header2,
                            COLOR_TEXT_MUTED,
                            ctx.header_font,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                        );
                        let mut version_label = RECT {
                            left: ctx.s(320),
                            top: ctx.s(211),
                            right: ctx.s(448),
                            bottom: ctx.s(227),
                        };
                        draw_text_font(
                            hdc,
                            concat!("v", env!("CARGO_PKG_VERSION")),
                            &mut version_label,
                            COLOR_TEXT_MUTED,
                            ctx.header_font,
                            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                        );

                        let mut name_label = RECT {
                            left: ctx.s(32),
                            top: ctx.s(55),
                            right: ctx.s(448),
                            bottom: ctx.s(73),
                        };
                        draw_text_font(
                            hdc,
                            "Empfängername (AirPlay)",
                            &mut name_label,
                            COLOR_TEXT_SECONDARY,
                            ctx.font,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                        );
                        let edit_frame = RECT {
                            left: ctx.s(32),
                            top: ctx.s(75),
                            right: ctx.s(448),
                            bottom: ctx.s(107),
                        };
                        fill_round_rect(
                            hdc,
                            &edit_frame,
                            ctx.s(6),
                            COLOR_INPUT,
                            COLOR_COMBO_BORDER,
                        );
                        let mut channel_label = RECT {
                            left: ctx.s(32),
                            top: ctx.s(237),
                            right: ctx.s(448),
                            bottom: ctx.s(255),
                        };
                        draw_text_font(
                            hdc,
                            "Update-Kanal",
                            &mut channel_label,
                            COLOR_TEXT_SECONDARY,
                            ctx.font,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                        );

                        let divider = RECT {
                            left: ctx.s(16),
                            top: ctx.s(431),
                            right: ctx.s(464),
                            bottom: ctx.s(432),
                        };
                        unsafe {
                            let brush = CreateSolidBrush(COLOR_DIVIDER);
                            FillRect(hdc, &divider, brush);
                            DeleteObject(brush);
                        }
                    }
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
                    || control == ctx.auto_check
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
            let dis = unsafe { &*(lparam.0 as *const DrawItemStruct) };
            if let Some(ctx) = dialog_context(hwnd) {
                match dis.ctl_id as i32 {
                    ID_FOCUS_CHECK => draw_checkbox(ctx, dis, ctx.focus_on_connect),
                    ID_MAXIMIZED_CHECK => draw_checkbox(ctx, dis, ctx.start_maximized),
                    ID_AUTO_CHECK => draw_checkbox(ctx, dis, ctx.auto_check_updates),
                    ID_AUTOSTART_CHECK => draw_checkbox(ctx, dis, ctx.autostart),
                    ID_CHANNEL_COMBO => draw_combo_item(ctx, dis),
                    id if id == IDOK.0 => {
                        let hovered = ctx.hovered_button == dis.hwnd_item;
                        draw_button(ctx, dis, ButtonKind::Primary, hovered, ctx.bg_brush)
                    }
                    id if id == IDCANCEL.0 => {
                        let hovered = ctx.hovered_button == dis.hwnd_item;
                        draw_button(ctx, dis, ButtonKind::Secondary, hovered, ctx.bg_brush)
                    }
                    ID_OPEN_CONFIG_BUTTON => {
                        let hovered = ctx.hovered_button == dis.hwnd_item;
                        draw_button(ctx, dis, ButtonKind::Subtle, hovered, ctx.bg_brush)
                    }
                    ID_UPDATE_BUTTON => {
                        let kind = if ctx.pending_update.is_some() && !ctx.update_busy {
                            ButtonKind::Accent
                        } else {
                            ButtonKind::Secondary
                        };
                        let hovered = ctx.hovered_button == dis.hwnd_item;
                        draw_button(ctx, dis, kind, hovered, ctx.card_brush)
                    }
                    _ => {}
                }
            }
            LRESULT(1)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let Some(ctx) = dialog_context(hwnd) else {
                return LRESULT(0);
            };
            match id {
                id if id == IDOK.0 => {
                    save_from_controls(ctx);
                    ctx.done = true;
                }
                id if id == IDCANCEL.0 => {
                    ctx.result = None;
                    ctx.done = true;
                }
                ID_OPEN_CONFIG_BUTTON => {
                    let _ = crate::tray::open_in_default_editor(&crate::config::config_path());
                }
                ID_FOCUS_CHECK => {
                    ctx.focus_on_connect = !ctx.focus_on_connect;
                    invalidate(ctx.focus_check);
                }
                ID_MAXIMIZED_CHECK => {
                    ctx.start_maximized = !ctx.start_maximized;
                    invalidate(ctx.max_check);
                }
                ID_AUTO_CHECK => {
                    ctx.auto_check_updates = !ctx.auto_check_updates;
                    invalidate(ctx.auto_check);
                }
                ID_AUTOSTART_CHECK => {
                    ctx.autostart = !ctx.autostart;
                    invalidate(ctx.autostart_check);
                }
                ID_UPDATE_BUTTON => {
                    if let Some(info) = ctx.pending_update.clone() {
                        start_update_install(ctx, hwnd, info);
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
                            set_text(
                                ctx.status_label,
                                &format!(
                                    "Rostfunk ist aktuell (v{}).",
                                    env!("CARGO_PKG_VERSION")
                                ),
                            );
                            set_text(ctx.update_button, "Jetzt nach Updates suchen");
                            invalidate(ctx.update_button);
                            invalidate(ctx.status_label);
                        }
                        UpdateThreadResult::Check(Ok(Some(info))) => {
                            ctx.update_busy = false;
                            let version = info.version.clone();
                            ctx.pending_update = Some(info);
                            ctx.status_color = COLOR_STATUS_UPDATE;
                            set_text(
                                ctx.status_label,
                                &format!("Update verfügbar: v{version}"),
                            );
                            set_text(ctx.update_button, "Update installieren");
                            invalidate(ctx.update_button);
                            invalidate(ctx.status_label);
                        }
                        UpdateThreadResult::Check(Err(error)) => {
                            ctx.update_busy = false;
                            ctx.pending_update = None;
                            ctx.status_color = COLOR_STATUS_ERROR;
                            set_text(ctx.status_label, &format!("Fehler: {error}"));
                            set_text(ctx.update_button, "Jetzt nach Updates suchen");
                            invalidate(ctx.update_button);
                            invalidate(ctx.status_label);
                        }
                        UpdateThreadResult::Install(Ok(())) => {
                            ctx.update_busy = false;
                            ctx.status_color = COLOR_STATUS_OK;
                            set_text(
                                ctx.status_label,
                                "Update heruntergeladen. Rostfunk wird beendet...",
                            );
                            let _ = unsafe {
                                PostMessageW(Some(ctx.owner), WM_APP_QUIT, WPARAM(0), LPARAM(0))
                            };
                            ctx.result = None;
                            ctx.done = true;
                        }
                        UpdateThreadResult::Install(Err(error)) => {
                            ctx.update_busy = false;
                            ctx.status_color = COLOR_STATUS_ERROR;
                            set_text(ctx.status_label, &format!("Fehler: {error}"));
                            set_text(ctx.update_button, "Update installieren");
                            invalidate(ctx.update_button);
                            invalidate(ctx.status_label);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Some(ctx) = dialog_context(hwnd) {
                ctx.result = None;
                ctx.done = true;
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u32;
            if key == 0x1B {
                if let Some(ctx) = dialog_context(hwnd) {
                    ctx.result = None;
                    ctx.done = true;
                }
            } else if key == 0x0D {
                if let Some(ctx) = dialog_context(hwnd) {
                    save_from_controls(ctx);
                    ctx.done = true;
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Some(ctx) = dialog_context(hwnd) {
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
