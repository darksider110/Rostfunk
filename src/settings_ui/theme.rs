#![allow(dead_code)]
// COLORREF values are 0x00BBGGRR, mirrored from ui/theme.slint and derived from assets/AppIcon.svg.
pub(crate) const COLOR_WINDOW_BG: u32 = 0x000F_1114; // #14110F
pub(crate) const COLOR_CARD_BG: u32 = 0x0017_1B20; // #201B17
pub(crate) const COLOR_CARD_BORDER: u32 = 0x0029_303A; // #3A3029
pub(crate) const COLOR_INPUT_BG: u32 = 0x001E_232A; // #2A231E
pub(crate) const COLOR_INPUT_BORDER: u32 = 0x0034_3D4A; // #4A3D34
pub(crate) const COLOR_INPUT_HOVER: u32 = 0x0024_2A33; // #332A24
pub(crate) const COLOR_DIVIDER: u32 = 0x0021_262E; // #2E2621
pub(crate) const COLOR_TEXT_PRIMARY: u32 = 0x00E7_ECF2; // #F2ECE7
pub(crate) const COLOR_TEXT_SECONDARY: u32 = 0x00AB_B6C4; // #C4B6AB
pub(crate) const COLOR_TEXT_MUTED: u32 = 0x0090_9AA8; // #A89A90
pub(crate) const COLOR_ACCENT: u32 = 0x0038_5DD3; // #D35D38
pub(crate) const COLOR_ACCENT_HOVER: u32 = 0x0045_6BE0; // #E06B45
pub(crate) const COLOR_ACCENT_PRESSED: u32 = 0x002B_4BB9; // #B94B2B
pub(crate) const COLOR_ACCENT_SOFT: u32 = 0x001B_243A; // #3A241B
pub(crate) const COLOR_CHECKBOX_BORDER: u32 = 0x0041_4A5A; // #5A4A41
pub(crate) const COLOR_STATUS_OK: u32 = 0x008A_C07F; // #7FC08A
pub(crate) const COLOR_STATUS_UPDATE: u32 = 0x005F_A0F2; // #F2A05F
pub(crate) const COLOR_STATUS_ERROR: u32 = 0x005C_6BE0; // #E06B5C
pub(crate) const COLOR_PROGRESS_TRACK: u32 = 0x0024_2A33; // #332A24
pub(crate) const COLOR_WHITE: u32 = 0x00FF_FFFF; // #FFFFFF

// Toast aliases reuse the same surfaces/accent family as the Slint window.
pub(crate) const COLOR_TOAST_BG: u32 = COLOR_CARD_BG;
pub(crate) const COLOR_TOAST_BORDER: u32 = COLOR_CARD_BORDER;
pub(crate) const COLOR_TOAST_TITLE: u32 = COLOR_TEXT_PRIMARY;
pub(crate) const COLOR_TOAST_BODY: u32 = COLOR_TEXT_SECONDARY;
