use std::ffi::c_void;
use std::ptr;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, CB_GETCURSEL};

use crate::i18n::Strings;

use super::theme::*;
use super::{
    read_text, DialogContext, UpdateUiStatus, ID_AUDIO_COMBO, ID_AUTO_CHECK,
    ID_AUTO_INSTALL_CHECK, ID_AUTOSTART_CHECK, ID_CHANNEL_COMBO, ID_DONE_BUTTON, ID_FOCUS_CHECK,
    ID_LANGUAGE_COMBO, ID_MAXIMIZED_CHECK, ID_OPEN_CONFIG_BUTTON, ID_UPDATE_BUTTON,
    ID_UPDATE_PROGRESS,
};

const COLOR_PROGRESS_TRACK: u32 = 0x003C_312B;

const ODS_SELECTED: u32 = 0x0001;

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

#[derive(Clone, Copy)]
enum ButtonKind {
    Accent,
    Secondary,
    Subtle,
}

pub(super) fn clamp_audio_scroll(ctx: &DialogContext, offset: isize) -> usize {
    let max_scroll = ctx
        .audio_device_labels
        .len()
        .saturating_sub(super::AUDIO_COMBO_VISIBLE_ROWS);
    offset.clamp(0, max_scroll as isize) as usize
}

pub(super) fn draw_combo_closed(ctx: &DialogContext, combo: HWND, hdc: *mut c_void) {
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
    let label = if combo == ctx.language_combo {
        let strings = Strings::for_language(ctx.language);
        match selection {
            1 => strings.language_de,
            2 => strings.language_en,
            _ => strings.language_auto,
        }
    } else if combo == ctx.audio_combo {
        if selection >= 0 {
            ctx.audio_device_labels
                .get(selection as usize)
                .map(String::as_str)
                .unwrap_or(ctx.strings().audio_output_default)
        } else {
            ctx.strings().audio_output_default
        }
    } else if selection == 1 {
        "prerelease"
    } else {
        "stable"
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
    let label = if dis.hwnd_item == ctx.language_combo {
        let strings = Strings::for_language(ctx.language);
        let item = if dis.item_id == u32::MAX {
            unsafe { SendMessageW(ctx.language_combo, CB_GETCURSEL, None, None) }.0 as u32
        } else {
            dis.item_id
        };
        match item {
            1 => strings.language_de,
            2 => strings.language_en,
            _ => strings.language_auto,
        }
    } else if dis.hwnd_item == ctx.audio_combo {
        let item = if dis.item_id == u32::MAX {
            let selection = unsafe { SendMessageW(ctx.audio_combo, CB_GETCURSEL, None, None) }.0;
            if selection >= 0 { selection as u32 } else { 0 }
        } else {
            dis.item_id
        };
        ctx.audio_device_labels
            .get(item as usize)
            .map(String::as_str)
            .unwrap_or(ctx.strings().audio_output_default)
    } else if dis.item_id == 1 {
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

fn draw_progress_bar(ctx: &DialogContext, dis: &DrawItemStruct) {
    let hdc = dis.hdc;
    let rect = dis.rc_item;
    unsafe {
        FillRect(hdc, &rect, ctx.card_brush);
    }
    let width = (rect.right - rect.left).max(0);
    if width <= 0 {
        return;
    }
    let height = (rect.bottom - rect.top).max(0);
    fill_round_rect(
        hdc,
        &rect,
        (height / 2).max(1),
        COLOR_PROGRESS_TRACK,
        COLOR_PROGRESS_TRACK,
    );
    let mut percent: Option<i32> = None;
    let fill_rect = match &ctx.update_status {
        UpdateUiStatus::Downloading { downloaded, total } => {
            if let Some(total) = total.filter(|total| *total > 0) {
                let ratio = (*downloaded as f64 / total as f64).clamp(0.0, 1.0);
                let fill_width = (width as f64 * ratio).round() as i32;
                percent = Some((ratio * 100.0).round() as i32);
                Some(RECT {
                    left: rect.left,
                    top: rect.top,
                    right: rect.left + fill_width,
                    bottom: rect.bottom,
                })
            } else {
                let segment = ((width * 35) / 100).max(ctx.s(24)).min(width);
                let travel = width + segment;
                let phase = (ctx.progress_phase as i32).wrapping_mul(ctx.s(8).max(1));
                let offset = (phase % travel) - segment;
                let left = rect.left + offset.clamp(0, width - segment);
                Some(RECT {
                    left,
                    top: rect.top,
                    right: left + segment,
                    bottom: rect.bottom,
                })
            }
        }
        UpdateUiStatus::Verifying => Some(rect),
        _ => None,
    };
    if let Some(fill) = fill_rect {
        if fill.right > fill.left {
            fill_round_rect(
                hdc,
                &fill,
                (height / 2).max(1),
                COLOR_STATUS_UPDATE,
                COLOR_STATUS_UPDATE,
            );
        }
    }
    if let Some(percent) = percent {
        let label = format!("{percent}%");
        let mut text_rect = rect;
        draw_text_font(
            hdc,
            &label,
            &mut text_rect,
            COLOR_WHITE,
            ctx.font,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

pub(super) unsafe fn handle_draw_item(ctx: &DialogContext, lparam: LPARAM) {
    let dis = unsafe { &*(lparam.0 as *const DrawItemStruct) };
    match dis.ctl_id as i32 {
        ID_FOCUS_CHECK => draw_checkbox(ctx, dis, ctx.focus_on_connect),
        ID_MAXIMIZED_CHECK => draw_checkbox(ctx, dis, ctx.start_maximized),
        ID_AUTO_CHECK => draw_checkbox(ctx, dis, ctx.auto_check_updates),
        ID_AUTO_INSTALL_CHECK => draw_checkbox(ctx, dis, ctx.auto_install_updates),
        ID_AUTOSTART_CHECK => draw_checkbox(ctx, dis, ctx.autostart),
        ID_CHANNEL_COMBO | ID_LANGUAGE_COMBO | ID_AUDIO_COMBO => draw_combo_item(ctx, dis),
        ID_DONE_BUTTON => {
            let hovered = ctx.hovered_button == dis.hwnd_item;
            draw_button(ctx, dis, ButtonKind::Secondary, hovered, ctx.bg_brush)
        }
        ID_OPEN_CONFIG_BUTTON => {
            let hovered = ctx.hovered_button == dis.hwnd_item;
            draw_button(ctx, dis, ButtonKind::Subtle, hovered, ctx.bg_brush)
        }
        ID_UPDATE_BUTTON => {
            let kind = if (ctx.pending_update.is_some() || ctx.staged_update.is_some())
                && !ctx.update_busy
            {
                ButtonKind::Accent
            } else {
                ButtonKind::Secondary
            };
            let hovered = ctx.hovered_button == dis.hwnd_item;
            draw_button(ctx, dis, kind, hovered, ctx.card_brush)
        }
        ID_UPDATE_PROGRESS => draw_progress_bar(ctx, dis),
        _ => {}
    }
}

pub(super) fn paint_dialog(ctx: &DialogContext, hwnd: HWND, hdc: *mut c_void) {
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
        bottom: ctx.s(243),
    };
    let card2 = RECT {
        left: ctx.s(16),
        top: ctx.s(255),
        right: ctx.s(464),
        bottom: ctx.s(526),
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
        ctx.strings().section_connection,
        &mut header1,
        COLOR_TEXT_MUTED,
        ctx.header_font,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    let mut header2 = RECT {
        left: ctx.s(32),
        top: ctx.s(266),
        right: ctx.s(448),
        bottom: ctx.s(282),
    };
    draw_text_font(
        hdc,
        ctx.strings().section_system,
        &mut header2,
        COLOR_TEXT_MUTED,
        ctx.header_font,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    let mut version_label = RECT {
        left: ctx.s(320),
        top: ctx.s(266),
        right: ctx.s(448),
        bottom: ctx.s(282),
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
        ctx.strings().device_name_label,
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
    let mut audio_label = RECT {
        left: ctx.s(32),
        top: ctx.s(117),
        right: ctx.s(448),
        bottom: ctx.s(135),
    };
    draw_text_font(
        hdc,
        ctx.strings().audio_output_label,
        &mut audio_label,
        COLOR_TEXT_SECONDARY,
        ctx.font,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    let mut channel_label = RECT {
        left: ctx.s(32),
        top: ctx.s(292),
        right: ctx.s(270),
        bottom: ctx.s(310),
    };
    draw_text_font(
        hdc,
        ctx.strings().channel_label,
        &mut channel_label,
        COLOR_TEXT_SECONDARY,
        ctx.font,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    let mut language_label = RECT {
        left: ctx.s(282),
        top: ctx.s(292),
        right: ctx.s(448),
        bottom: ctx.s(310),
    };
    draw_text_font(
        hdc,
        ctx.strings().language_label,
        &mut language_label,
        COLOR_TEXT_SECONDARY,
        ctx.font,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );

    let divider = RECT {
        left: ctx.s(16),
        top: ctx.s(542),
        right: ctx.s(464),
        bottom: ctx.s(543),
    };
    unsafe {
        let brush = CreateSolidBrush(COLOR_DIVIDER);
        FillRect(hdc, &divider, brush);
        DeleteObject(brush);
    }
}


}
