use std::ffi::c_void;

use windows::Win32::Foundation::RECT;

// COLORREF values are 0x00BBGGRR.
pub(crate) const COLOR_WINDOW_BG: u32 = 0x001D_1916; // #16191D
pub(crate) const COLOR_CARD: u32 = 0x0026_201C; // #1C2026
pub(crate) const COLOR_CARD_BORDER: u32 = 0x003A_312B; // #2B313A
pub(crate) const COLOR_INPUT: u32 = 0x0030_2823; // #232830
pub(crate) const COLOR_INPUT_PRESSED: u32 = 0x0036_2E29; // #292E35
pub(crate) const COLOR_INPUT_HOVER: u32 = 0x003B_312B; // #2B313B
pub(crate) const COLOR_COMBO_BORDER: u32 = 0x0046_3B34; // #343B46
pub(crate) const COLOR_DIVIDER: u32 = 0x0034_2C26; // #262C34
pub(crate) const COLOR_TEXT_MUTED: u32 = 0x009E_948B; // #8B949E
pub(crate) const COLOR_TEXT_SECONDARY: u32 = 0x00AF_A39A; // #9AA3AF
pub(crate) const COLOR_TEXT_PRIMARY: u32 = 0x00EF_ECEA; // #EAECEF
pub(crate) const COLOR_ACCENT: u32 = 0x0039_5DD9; // #D95D39
pub(crate) const COLOR_ACCENT_HOVER: u32 = 0x0047_6BE4; // #E46B47
pub(crate) const COLOR_ACCENT_PRESSED: u32 = 0x002E_4EBF; // #BF4E2E
pub(crate) const COLOR_CHECK_BORDER: u32 = 0x0060_524A; // #4A5260
pub(crate) const COLOR_HIGHLIGHT: u32 = 0x003F_352E; // #2E353F
pub(crate) const COLOR_STATUS_OK: u32 = 0x00B7_E76E; // #6EE7B7
pub(crate) const COLOR_STATUS_UPDATE: u32 = 0x0074_BAFD; // #FDBA74
pub(crate) const COLOR_STATUS_ERROR: u32 = 0x00A5_A5FC; // #FCA5A5
pub(crate) const COLOR_WHITE: u32 = 0x00FF_FFFF;

pub(crate) const COLOR_BTNFACE: i32 = 15;

pub(crate) const DT_LEFT: u32 = 0x0000;
pub(crate) const DT_CENTER: u32 = 0x0001;
pub(crate) const DT_RIGHT: u32 = 0x0002;
pub(crate) const DT_VCENTER: u32 = 0x0004;
pub(crate) const DT_SINGLELINE: u32 = 0x0020;
pub(crate) const DT_NOPREFIX: u32 = 0x0800;
pub(crate) const DT_END_ELLIPSIS: u32 = 0x8000;

pub(crate) const TRANSPARENT: i32 = 1;

#[link(name = "gdi32")]
unsafe extern "system" {
    pub(crate) fn CreateFontW(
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
    pub(crate) fn CreateSolidBrush(color: u32) -> *mut c_void;
    pub(crate) fn CreatePen(style: i32, width: i32, color: u32) -> *mut c_void;
    pub(crate) fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
    pub(crate) fn DeleteObject(ho: *mut c_void) -> i32;
    pub(crate) fn FillRect(hdc: *mut c_void, rect: *const RECT, brush: *mut c_void) -> i32;
    pub(crate) fn RoundRect(
        hdc: *mut c_void,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
    pub(crate) fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    pub(crate) fn SetBkColor(hdc: *mut c_void, color: u32) -> u32;
    pub(crate) fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    pub(crate) fn DrawTextW(
        hdc: *mut c_void,
        text: *const u16,
        count: i32,
        rect: *mut RECT,
        format: u32,
    ) -> i32;
    pub(crate) fn MoveToEx(hdc: *mut c_void, x: i32, y: i32, old: *mut c_void) -> i32;
    pub(crate) fn LineTo(hdc: *mut c_void, x: i32, y: i32) -> i32;
}


pub(crate) fn create_dialog_fonts(dpi: u32) -> (*mut c_void, *mut c_void, *mut c_void) {
    let s = |value: i32| scale(dpi, value);
    let face_ui = wide("Segoe UI");
    let face_symbol = wide("Segoe UI Symbol");
    let font = unsafe {
        CreateFontW(
            -s(15), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face_ui.as_ptr(),
        )
    };
    let header_font = unsafe {
        CreateFontW(
            -s(11), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, face_ui.as_ptr(),
        )
    };
    let check_font = unsafe {
        CreateFontW(
            -s(13), 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, face_symbol.as_ptr(),
        )
    };
    (font, header_font, check_font)
}

pub(crate) fn scale(dpi: u32, value: i32) -> i32 {
    ((value as f64) * (dpi as f64) / 96.0).round() as i32
}

pub(crate) fn fill_round_rect(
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

pub(crate) fn draw_text_font(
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

pub(crate) fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
