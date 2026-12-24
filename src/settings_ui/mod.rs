use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use slint::{CloseRequestResponse, ComponentHandle, ModelRc, SharedString, VecModel};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindow, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
};

use crate::config::Settings;
use crate::i18n::{Language, Strings};
use crate::logging;
use crate::updater::{self, StagedUpdate, UpdateInfo, UpdateProgress};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcessId() -> u32;
}

pub(crate) mod theme;

slint::include_modules!();

const DEVICE_NAME_DEBOUNCE_MS: u64 = 600;
const LOG_LEVEL_ITEMS: [&str; 5] = ["off", "error", "warn", "info", "debug"];
const LOG_LEVEL_DEFAULT_INDEX: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingAction {
    None,
    Open,
    Focus,
}

struct UiSlot {
    visible: bool,
    pending: PendingAction,
    scheduled: bool,
    hwnd: isize,
    pending_request: Option<OpenRequest>,
}

static UI_SLOT: Mutex<UiSlot> = Mutex::new(UiSlot {
    visible: false,
    pending: PendingAction::None,
    scheduled: false,
    hwnd: 0,
    pending_request: None,
});
static NEXT_UI_GENERATION: AtomicU64 = AtomicU64::new(1);
static UI_THREAD: Mutex<Option<thread::JoinHandle<()>>> = Mutex::new(None);
static UI_INIT_ERROR: Mutex<Option<String>> = Mutex::new(None);

thread_local! {
    static UI_RUNTIME: RefCell<Option<UiRuntime>> = const { RefCell::new(None) };
}

struct OpenRequest {
    generation: u64,
    settings: Settings,
    language: Language,
    audio_device_ids: Vec<String>,
    audio_device_labels: Vec<String>,
    audio_index: usize,
    autostart: bool,
    initial_update: Option<UpdateInfo>,
    initial_staged: Option<StagedUpdate>,
    events: Sender<UiEvent>,
}

struct UiRuntime {
    ui_weak: slint::Weak<SettingsWindow>,
    state: Rc<RefCell<UiState>>,
}

enum UiCommand {
    Focus,
}

enum UiEvent {
    Changed(Settings),
    Close { install_finished: bool },
}

enum WorkerMessage {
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

struct UiState {
    generation: u64,
    settings: Settings,
    language: Language,
    last_emitted_device_name: String,
    device_name_pending: bool,
    device_name_deadline: Option<Instant>,
    audio_device_ids: Vec<String>,
    audio_device_labels: Vec<String>,
    pending_update: Option<UpdateInfo>,
    staged_update: Option<StagedUpdate>,
    update_status: UpdateUiStatus,
    update_busy: bool,
    update_phase: f32,
    worker_tx: Sender<WorkerMessage>,
    worker_rx: Receiver<WorkerMessage>,
    session: Option<Sender<UiEvent>>,
    closed: bool,
    install_finished: bool,
}

fn current_process_id() -> u32 {
    unsafe { GetCurrentProcessId() }
}

fn hwnd_from_isize(hwnd: isize) -> HWND {
    HWND(hwnd as *mut core::ffi::c_void)
}

fn window_belongs_to_current_process(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let mut process_id = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut process_id));
    }
    process_id == current_process_id()
}

fn bring_to_front(hwnd: HWND) {
    if !window_belongs_to_current_process(hwnd) {
        logging::warn(format!(
            "Settings focus skipped: hwnd=0x{:x} does not belong to current process",
            hwnd.0 as usize
        ));
        return;
    }
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        logging::debug(format!(
            "Settings focus skipped: hwnd=0x{:x} is no longer valid",
            hwnd.0 as usize
        ));
        return;
    }
    let iconic = unsafe { IsIconic(hwnd) }.as_bool();
    if iconic {
        let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
    }
    let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
    logging::debug(format!(
        "Settings focus/restore: hwnd=0x{:x} iconic={iconic}",
        hwnd.0 as usize
    ));
}

struct FindWindowContext {
    process_id: u32,
    titles: Vec<Vec<u16>>,
    found: Option<HWND>,
}

unsafe extern "system" fn find_settings_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam.0 as *mut FindWindowContext) };
    if ctx.found.is_some() {
        return BOOL(0);
    }
    let mut process_id = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut process_id));
    }
    if process_id != ctx.process_id {
        return BOOL(1);
    }
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return BOOL(1);
    }
    let mut buffer = vec![0u16; len as usize + 1];
    let copied = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if copied <= 0 {
        return BOOL(1);
    }
    let text = &buffer[..copied as usize];
    if ctx.titles.iter().any(|title| title.as_slice() == text) {
        ctx.found = Some(hwnd);
        BOOL(0)
    } else {
        BOOL(1)
    }
}

fn find_settings_hwnd() -> Option<HWND> {
    let mut titles: Vec<Vec<u16>> = Vec::new();
    for language in [Language::De, Language::En] {
        let title = Strings::for_language(language).settings_title;
        let encoded = title.encode_utf16().collect::<Vec<u16>>();
        if !titles.contains(&encoded) {
            titles.push(encoded);
        }
    }
    let mut ctx = FindWindowContext {
        process_id: current_process_id(),
        titles,
        found: None,
    };
    let _ = unsafe {
        EnumWindows(
            Some(find_settings_window_proc),
            LPARAM(&mut ctx as *mut FindWindowContext as isize),
        )
    };
    ctx.found
}

fn update_slot_hwnd(hwnd: isize) {
    let mut slot = UI_SLOT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if slot.visible {
        slot.hwnd = hwnd;
    }
}

fn clear_slot_on_close() -> Option<OpenRequest> {
    let request = {
        let mut slot = UI_SLOT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.visible = false;
        slot.pending = PendingAction::None;
        slot.hwnd = 0;
        slot.pending_request.take()
    };
    if let Some(request) = request.as_ref() {
        logging::info(format!(
            "Settings pending open discarded on close: generation={}",
            request.generation
        ));
    }
    request
}

fn fail_pending_open(prefix: &str) {
    let request = {
        let mut slot = UI_SLOT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.visible = false;
        slot.pending = PendingAction::None;
        slot.scheduled = false;
        slot.hwnd = 0;
        slot.pending_request.take()
    };
    if let Some(request) = request {
        logging::error(format!("{prefix}: generation={}", request.generation));
        let _ = request.events.send(UiEvent::Close {
            install_finished: false,
        });
    } else {
        logging::error(prefix);
    }
}

fn normalize_device_name(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        "Rostfunk".to_string()
    } else {
        trimmed.to_string()
    }
}

fn emit_change(state: &mut UiState) {
    if let Some(events) = state.session.as_ref() {
        let _ = events.send(UiEvent::Changed(state.settings.clone()));
    }
}

fn flush_device_name(state: &mut UiState) {
    state.device_name_pending = false;
    state.device_name_deadline = None;
    let normalized = normalize_device_name(&state.settings.device_name);
    state.settings.device_name = normalized.clone();
    if normalized != state.last_emitted_device_name {
        state.last_emitted_device_name = normalized;
        if let Some(events) = state.session.as_ref() {
            let _ = events.send(UiEvent::Changed(state.settings.clone()));
        }
    }
}

fn status_kind(status: &UpdateUiStatus) -> i32 {
    match status {
        UpdateUiStatus::UpToDate | UpdateUiStatus::Downloaded(_) => 1,
        UpdateUiStatus::Available(_) | UpdateUiStatus::Downloading { .. } => 2,
        UpdateUiStatus::CheckError(_) | UpdateUiStatus::InstallError(_) => 3,
        UpdateUiStatus::Idle | UpdateUiStatus::Searching | UpdateUiStatus::Verifying => 0,
    }
}

fn update_progress_value(state: &UiState) -> f32 {
    match &state.update_status {
        UpdateUiStatus::Downloading { downloaded, total } => match total {
            Some(total) if *total > 0 => (*downloaded as f32 / *total as f32).clamp(0.0, 1.0),
            _ => state.update_phase,
        },
        UpdateUiStatus::Verifying => state.update_phase,
        UpdateUiStatus::Downloaded(_) => 1.0,
        _ => 0.0,
    }
}

fn apply_strings_and_options(ui: &SettingsWindow, state: &UiState) {
    let strings = Strings::for_language(state.language);
    ui.set_window_title(strings.settings_title.into());
    ui.set_section_connection(strings.section_connection.into());
    ui.set_section_general(strings.section_general.into());
    ui.set_section_updates(strings.section_updates.into());
    ui.set_device_name_label(strings.device_name_label.into());
    ui.set_focus_check(strings.focus_check.into());
    ui.set_maximize_check(strings.maximize_check.into());
    ui.set_language_label(strings.language_label.into());
    ui.set_channel_label(strings.channel_label.into());
    ui.set_log_level_label(strings.log_level_label.into());
    ui.set_audio_output_label(strings.audio_output_label.into());
    ui.set_update_mode_label(strings.update_mode_label.into());
    ui.set_autostart_check(strings.autostart_check.into());
    ui.set_open_config_button(strings.open_config_button.into());
    ui.set_done_button(strings.done_button.into());
    ui.set_app_version(env!("CARGO_PKG_VERSION").into());

    let language_options = vec![
        SharedString::from(strings.language_auto),
        SharedString::from(strings.language_de),
        SharedString::from(strings.language_en),
    ];
    ui.set_language_options(ModelRc::new(VecModel::from(language_options)));

    let channel_options = vec![
        SharedString::from("stable"),
        SharedString::from("prerelease"),
    ];
    ui.set_channel_options(ModelRc::new(VecModel::from(channel_options)));

    let log_level_options = LOG_LEVEL_ITEMS
        .iter()
        .map(|item| SharedString::from(*item))
        .collect::<Vec<_>>();
    ui.set_log_level_options(ModelRc::new(VecModel::from(log_level_options)));

    let update_mode_options = vec![
        SharedString::from(strings.update_mode_manual),
        SharedString::from(strings.update_mode_auto),
    ];
    ui.set_update_mode_options(ModelRc::new(VecModel::from(update_mode_options)));

    let audio_options = state
        .audio_device_labels
        .iter()
        .map(|label| SharedString::from(label.as_str()))
        .collect::<Vec<_>>();
    ui.set_audio_options(ModelRc::new(VecModel::from(audio_options)));
}

fn refresh_status(ui: &SettingsWindow, state: &UiState) {
    let strings = Strings::for_language(state.language);
    let (status, button): (String, String) = match &state.update_status {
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
            let button = state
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
    ui.set_update_status_text(status.into());
    ui.set_update_button_text(button.into());
    ui.set_update_busy(state.update_busy);
    ui.set_status_kind(status_kind(&state.update_status));
    let progress_visible = matches!(
        state.update_status,
        UpdateUiStatus::Downloading { .. }
            | UpdateUiStatus::Verifying
            | UpdateUiStatus::Downloaded(_)
    );
    ui.set_update_progress_visible(progress_visible);
    ui.set_update_progress(update_progress_value(state));
}

fn apply_language(ui: &SettingsWindow, state: &UiState) {
    apply_strings_and_options(ui, state);
    refresh_status(ui, state);
}

fn finish_close(state: &Rc<RefCell<UiState>>) {
    let mut st = state.borrow_mut();
    if st.closed {
        return;
    }
    flush_device_name(&mut st);
    st.closed = true;
    let generation = st.generation;
    let install_finished = st.install_finished;
    let session = st.session.take();
    let discarded = clear_slot_on_close();
    logging::info(format!(
        "Settings UI close requested: generation={generation} install_finished={install_finished}"
    ));
    if let Some(events) = session {
        let _ = events.send(UiEvent::Close { install_finished });
    }
    if let Some(request) = discarded {
        let _ = request.events.send(UiEvent::Close {
            install_finished: false,
        });
    }
    drop(st);
    UI_RUNTIME.with(|slot| {
        if let Some(runtime) = slot.borrow().as_ref() {
            if let Some(ui) = runtime.ui_weak.upgrade() {
                let _ = ui.hide();
            }
        }
    });
}

fn ensure_ui_thread() -> Result<bool, String> {
    if let Some(error) = UI_INIT_ERROR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
    {
        return Err(error);
    }
    let mut guard = UI_THREAD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.is_some() {
        return Ok(false);
    }
    let handle = thread::Builder::new()
        .name("rostfunk-settings-ui".to_owned())
        .spawn(run_ui_thread)
        .map_err(|error| error.to_string())?;
    *guard = Some(handle);
    Ok(true)
}

fn schedule_drain_invoke() -> bool {
    let result = slint::invoke_from_event_loop(drain_ui_action);
    if result.is_err() {
        let mut slot = UI_SLOT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.scheduled = false;
        false
    } else {
        true
    }
}

fn drain_ui_action() {
    let (action, hwnd, request) = {
        let mut slot = UI_SLOT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let action = std::mem::replace(&mut slot.pending, PendingAction::None);
        slot.scheduled = false;
        let hwnd = slot.hwnd;
        let request = if action == PendingAction::Open {
            slot.pending_request.take()
        } else {
            None
        };
        (action, hwnd, request)
    };
    match action {
        PendingAction::None => {}
        PendingAction::Focus => {
            let command = UiCommand::Focus;
            match command {
                UiCommand::Focus => focus_settings_window_ui(hwnd),
            }
        }
        PendingAction::Open => process_pending_open_ui(request),
    }
}

fn focus_settings_window_ui(hwnd: isize) {
    let visible = {
        let slot = UI_SLOT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.visible
    };
    if !visible {
        logging::debug("Settings focus skipped: window no longer visible");
        return;
    }
    let runtime = UI_RUNTIME.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|runtime| (runtime.ui_weak.clone(), Rc::clone(&runtime.state)))
    });
    let Some((ui_weak, state)) = runtime else {
        return;
    };
    let Some(ui) = ui_weak.upgrade() else {
        return;
    };
    if state.borrow().closed {
        logging::debug("Settings focus skipped: logical window is closed");
        return;
    }
    let _ = ui.show();
    ui.window().request_redraw();
    let mut target_hwnd = hwnd;
    if target_hwnd == 0
        || !unsafe { IsWindow(Some(hwnd_from_isize(target_hwnd))) }.as_bool()
    {
        target_hwnd = find_settings_hwnd()
            .map(|found| found.0 as isize)
            .unwrap_or(0);
        if target_hwnd != 0 {
            update_slot_hwnd(target_hwnd);
        }
    }
    if target_hwnd != 0 {
        bring_to_front(hwnd_from_isize(target_hwnd));
    } else {
        logging::debug("Settings focus skipped: no live HWND available");
    }
    logging::debug(format!(
        "Settings focus handled on UI thread: hwnd=0x{:x}",
        target_hwnd as usize
    ));
}

fn process_pending_open_ui(request: Option<OpenRequest>) {
    let Some(request) = request else {
        logging::debug("Settings open skipped: no pending request");
        return;
    };
    let generation = request.generation;
    let runtime = UI_RUNTIME.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|runtime| (runtime.ui_weak.clone(), Rc::clone(&runtime.state)))
    });
    let Some((ui_weak, state)) = runtime else {
        logging::error(format!(
            "Settings UI runtime unavailable while processing open: generation={generation}"
        ));
        let _ = request.events.send(UiEvent::Close {
            install_finished: false,
        });
        return;
    };
    let Some(ui) = ui_weak.upgrade() else {
        logging::error(format!(
            "Settings UI component unavailable while processing open: generation={generation}"
        ));
        let _ = request.events.send(UiEvent::Close {
            install_finished: false,
        });
        return;
    };

    let language = request.language;
    let strings = Strings::for_language(language);
    let mut settings = request.settings;
    let normalized_initial = normalize_device_name(&settings.device_name);
    settings.device_name = normalized_initial.clone();
    let language_index = match settings.language.trim().to_ascii_lowercase().as_str() {
        "de" => 1,
        "en" => 2,
        _ => 0,
    };
    let log_level_index = LOG_LEVEL_ITEMS
        .iter()
        .position(|item| item.eq_ignore_ascii_case(settings.log_level.trim()))
        .unwrap_or(LOG_LEVEL_DEFAULT_INDEX) as i32;
    let channel_index = if settings
        .update_channel
        .trim()
        .eq_ignore_ascii_case("prerelease")
    {
        1
    } else {
        0
    };
    let update_mode_index = if settings.auto_install_updates { 1 } else { 0 };
    let initial_status = if let Some(staged) = &request.initial_staged {
        UpdateUiStatus::Downloaded(staged.version.clone())
    } else if let Some(info) = &request.initial_update {
        UpdateUiStatus::Available(info.version.clone())
    } else {
        UpdateUiStatus::Idle
    };
    let mut audio_device_labels = request.audio_device_labels;
    if let Some(first) = audio_device_labels.first_mut() {
        *first = strings.audio_output_default.to_string();
    }

    {
        let mut st = state.borrow_mut();
        while st.worker_rx.try_recv().is_ok() {}
        st.generation = generation;
        st.settings = settings;
        st.language = language;
        st.last_emitted_device_name = normalized_initial.clone();
        st.device_name_pending = false;
        st.device_name_deadline = None;
        st.audio_device_ids = request.audio_device_ids;
        st.audio_device_labels = audio_device_labels;
        st.pending_update = request.initial_update;
        st.staged_update = request.initial_staged;
        st.update_status = initial_status;
        st.update_busy = false;
        st.update_phase = 0.0;
        st.session = Some(request.events);
        st.closed = false;
        st.install_finished = false;
    }

    {
        let st = state.borrow();
        ui.set_device_name(normalized_initial.into());
        ui.set_audio_index(request.audio_index as i32);
        ui.set_focus_on_connect(st.settings.focus_on_connect);
        ui.set_start_maximized(st.settings.start_maximized);
        ui.set_language_index(language_index);
        ui.set_log_level_index(log_level_index);
        ui.set_autostart(request.autostart);
        ui.set_update_channel_index(channel_index);
        ui.set_update_mode_index(update_mode_index);
        apply_strings_and_options(&ui, &st);
        refresh_status(&ui, &st);
    }

    if let Err(error) = ui.show() {
        logging::error(format!(
            "Settings UI show failed: generation={generation}: {error}"
        ));
        finish_close(&state);
        return;
    }
    ui.window().request_redraw();
    let resolved_hwnd = find_settings_hwnd()
        .map(|hwnd| hwnd.0 as isize)
        .unwrap_or(0);
    {
        let mut slot = UI_SLOT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.visible = true;
        slot.hwnd = resolved_hwnd;
    }
    logging::info(format!(
        "Settings UI open applied: generation={generation} hwnd=0x{:x}",
        resolved_hwnd as usize
    ));
    if resolved_hwnd != 0 {
        bring_to_front(hwnd_from_isize(resolved_hwnd));
    } else {
        logging::debug(format!(
            "Settings UI hwnd not yet resolved after show: generation={generation}"
        ));
    }
}

// Retained for API compatibility; callers should use `open_settings_dialog`.
#[allow(dead_code)]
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
    let _ = owner;
    let language = current.resolved_language();
    let strings = Strings::for_language(language);
    let mut audio_device_ids = vec![String::new()];
    let mut audio_device_labels = vec![strings.audio_output_default.to_string()];
    for device in crate::audio::list_output_devices() {
        audio_device_ids.push(device.id);
        audio_device_labels.push(device.name);
    }
    let saved_audio_device = current.audio_output_device.trim().to_string();
    let audio_index = if saved_audio_device.is_empty() {
        0
    } else if let Some(index) = audio_device_ids.iter().position(|id| id == &saved_audio_device) {
        index
    } else {
        audio_device_ids.push(saved_audio_device);
        audio_device_labels.push(strings.audio_output_unavailable.to_string());
        audio_device_ids.len() - 1
    };
    let autostart = crate::tray::is_autostart_enabled();
    let current_settings = current.clone();
    let generation = NEXT_UI_GENERATION.fetch_add(1, Ordering::Relaxed);

    let mut focus_hwnd = 0isize;
    let mut need_schedule = false;
    let mut event_rx_opt = None;

    {
        let mut slot = UI_SLOT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        logging::info(format!(
            "Settings open request: generation={generation} visible={} pending={:?} scheduled={} hwnd=0x{:x}",
            slot.visible,
            slot.pending,
            slot.scheduled,
            slot.hwnd as usize
        ));
        if slot.visible {
            if slot.pending == PendingAction::None {
                slot.pending = PendingAction::Focus;
            }
            focus_hwnd = slot.hwnd;
            if !slot.scheduled {
                slot.scheduled = true;
                need_schedule = true;
            }
        } else {
            let (event_tx, event_rx) = mpsc::channel::<UiEvent>();
            event_rx_opt = Some(event_rx);
            let request = OpenRequest {
                generation,
                settings: current_settings.clone(),
                language,
                audio_device_ids: audio_device_ids.clone(),
                audio_device_labels: audio_device_labels.clone(),
                audio_index,
                autostart,
                initial_update: initial_update.clone(),
                initial_staged: initial_staged.clone(),
                events: event_tx,
            };
            slot.pending = PendingAction::Open;
            slot.pending_request = Some(request);
            if !slot.scheduled {
                slot.scheduled = true;
                need_schedule = true;
            }
        }
    }

    let Some(event_rx) = event_rx_opt else {
        if focus_hwnd == 0 {
            if let Some(hwnd) = find_settings_hwnd() {
                focus_hwnd = hwnd.0 as isize;
                update_slot_hwnd(focus_hwnd);
            }
        }
        if focus_hwnd != 0 {
            bring_to_front(hwnd_from_isize(focus_hwnd));
        } else {
            logging::debug("Settings focus requested but no live HWND was found yet");
        }
        if need_schedule && !schedule_drain_invoke() {
            logging::debug("Settings focus dispatch skipped: Slint event loop unavailable");
        }
        return false;
    };

    let spawned = match ensure_ui_thread() {
        Ok(spawned) => spawned,
        Err(error) => {
            logging::error(format!(
                "Settings UI thread unavailable: generation={generation}: {error}"
            ));
            fail_pending_open("Settings UI thread unavailable");
            return false;
        }
    };
    if !spawned && need_schedule && !schedule_drain_invoke() {
        logging::error(format!(
            "Settings UI open dispatch failed: generation={generation}"
        ));
        fail_pending_open("Settings UI open dispatch failed");
        return false;
    }

    loop {
        match event_rx.recv() {
            Ok(UiEvent::Changed(settings)) => on_change(&settings),
            Ok(UiEvent::Close { install_finished }) => {
                logging::info(format!(
                    "Settings dialog closed: generation={generation} install_finished={install_finished}"
                ));
                return install_finished;
            }
            Err(_) => {
                logging::error(format!(
                    "Settings UI event channel closed unexpectedly: generation={generation}"
                ));
                return false;
            }
        }
    }
}

pub fn open_settings_dialog<F, C>(
    owner: HWND,
    current: &Settings,
    initial_update: Option<UpdateInfo>,
    initial_staged: Option<StagedUpdate>,
    mut on_change: F,
    on_close: C,
) -> bool
where
    F: FnMut(&Settings) + Send + 'static,
    C: FnOnce(bool) + Send + 'static,
{
    let _ = owner;
    let language = current.resolved_language();
    let strings = Strings::for_language(language);
    let mut audio_device_ids = vec![String::new()];
    let mut audio_device_labels = vec![strings.audio_output_default.to_string()];
    for device in crate::audio::list_output_devices() {
        audio_device_ids.push(device.id);
        audio_device_labels.push(device.name);
    }
    let saved_audio_device = current.audio_output_device.trim().to_string();
    let audio_index = if saved_audio_device.is_empty() {
        0
    } else if let Some(index) = audio_device_ids.iter().position(|id| id == &saved_audio_device) {
        index
    } else {
        audio_device_ids.push(saved_audio_device);
        audio_device_labels.push(strings.audio_output_unavailable.to_string());
        audio_device_ids.len() - 1
    };
    let autostart = crate::tray::is_autostart_enabled();
    let generation = NEXT_UI_GENERATION.fetch_add(1, Ordering::Relaxed);
    let (event_tx, event_rx) = mpsc::channel::<UiEvent>();

    let mut focus_hwnd = 0isize;
    let mut need_schedule = false;
    let mut open_new = false;
    {
        let mut slot = UI_SLOT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        logging::info(format!(
            "Settings open request (non-blocking): generation={generation} visible={} pending={:?} scheduled={} hwnd=0x{:x}",
            slot.visible,
            slot.pending,
            slot.scheduled,
            slot.hwnd as usize
        ));
        if slot.visible {
            if slot.pending == PendingAction::None {
                slot.pending = PendingAction::Focus;
            }
            focus_hwnd = slot.hwnd;
            if !slot.scheduled {
                slot.scheduled = true;
                need_schedule = true;
            }
        } else if slot.pending == PendingAction::Open && slot.pending_request.is_some() {
            logging::debug(format!(
                "Settings open request coalesced with pending open: generation={generation}"
            ));
            return false;
        } else {
            let request = OpenRequest {
                generation,
                settings: current.clone(),
                language,
                audio_device_ids,
                audio_device_labels,
                audio_index,
                autostart,
                initial_update,
                initial_staged,
                events: event_tx,
            };
            slot.pending = PendingAction::Open;
            slot.pending_request = Some(request);
            if !slot.scheduled {
                slot.scheduled = true;
                need_schedule = true;
            }
            open_new = true;
        }
    }

    if !open_new {
        if focus_hwnd == 0 {
            if let Some(hwnd) = find_settings_hwnd() {
                focus_hwnd = hwnd.0 as isize;
                update_slot_hwnd(focus_hwnd);
            }
        }
        if focus_hwnd != 0 {
            bring_to_front(hwnd_from_isize(focus_hwnd));
        } else {
            logging::debug("Settings focus requested but no live HWND was found yet");
        }
        if need_schedule && !schedule_drain_invoke() {
            logging::debug("Settings focus dispatch skipped: Slint event loop unavailable");
        }
        return true;
    }

    let spawned = match ensure_ui_thread() {
        Ok(spawned) => spawned,
        Err(error) => {
            logging::error(format!(
                "Settings UI thread unavailable: generation={generation}: {error}"
            ));
            fail_pending_open("Settings UI thread unavailable");
            return false;
        }
    };

    let pump = thread::Builder::new()
        .name("rostfunk-settings-session".to_owned())
        .spawn(move || loop {
            match event_rx.recv() {
                Ok(UiEvent::Changed(settings)) => on_change(&settings),
                Ok(UiEvent::Close { install_finished }) => {
                    logging::info(format!(
                        "Settings session closed: generation={generation} install_finished={install_finished}"
                    ));
                    on_close(install_finished);
                    return;
                }
                Err(_) => {
                    logging::error(format!(
                        "Settings UI event channel closed unexpectedly: generation={generation}"
                    ));
                    on_close(false);
                    return;
                }
            }
        });
    if let Err(error) = pump {
        logging::error(format!(
            "Settings session pump spawn failed: generation={generation}: {error}"
        ));
        fail_pending_open("Settings session pump spawn failed");
        return false;
    }

    if !spawned && need_schedule && !schedule_drain_invoke() {
        logging::error(format!(
            "Settings UI open dispatch failed: generation={generation}"
        ));
        fail_pending_open("Settings UI open dispatch failed");
        return false;
    }
    true
}

fn run_ui_thread() {
    logging::info("Settings UI thread starting (persistent Slint event loop)");
    let ui = match SettingsWindow::new() {
        Ok(ui) => ui,
        Err(error) => {
            let message = format!("Settings UI create failed on persistent UI thread: {error}");
            logging::error(&message);
            *UI_INIT_ERROR
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(message);
            fail_pending_open("Pending settings open failed: UI creation failed");
            return;
        }
    };

    let (worker_tx, worker_rx) = mpsc::channel::<WorkerMessage>();
    let state = Rc::new(RefCell::new(UiState {
        generation: 0,
        settings: Settings::default(),
        language: Language::detect_system(),
        last_emitted_device_name: normalize_device_name(&Settings::default().device_name),
        device_name_pending: false,
        device_name_deadline: None,
        audio_device_ids: Vec::new(),
        audio_device_labels: Vec::new(),
        pending_update: None,
        staged_update: None,
        update_status: UpdateUiStatus::Idle,
        update_busy: false,
        update_phase: 0.0,
        worker_tx,
        worker_rx,
        session: None,
        closed: true,
        install_finished: false,
    }));
    let ui_weak = ui.as_weak();

    ui.on_device_name_edited({
        let state = Rc::clone(&state);
        move |value| {
            let mut st = state.borrow_mut();
            st.settings.device_name = value.to_string();
            st.device_name_pending = true;
            st.device_name_deadline =
                Some(Instant::now() + Duration::from_millis(DEVICE_NAME_DEBOUNCE_MS));
        }
    });

    ui.on_audio_changed({
        let state = Rc::clone(&state);
        move |index| {
            let mut st = state.borrow_mut();
            st.settings.audio_output_device = st
                .audio_device_ids
                .get(index.max(0) as usize)
                .cloned()
                .unwrap_or_default();
            emit_change(&mut st);
        }
    });

    ui.on_focus_changed({
        let state = Rc::clone(&state);
        move |value| {
            let mut st = state.borrow_mut();
            st.settings.focus_on_connect = value;
            emit_change(&mut st);
        }
    });

    ui.on_maximized_changed({
        let state = Rc::clone(&state);
        move |value| {
            let mut st = state.borrow_mut();
            st.settings.start_maximized = value;
            emit_change(&mut st);
        }
    });

    ui.on_language_changed({
        let state = Rc::clone(&state);
        let weak = ui_weak.clone();
        move |index| {
            let mut st = state.borrow_mut();
            st.settings.language = match index {
                1 => "de",
                2 => "en",
                _ => "auto",
            }
            .to_string();
            st.language = st.settings.resolved_language();
            let strings = Strings::for_language(st.language);
            if let Some(first) = st.audio_device_labels.first_mut() {
                *first = strings.audio_output_default.to_string();
            }
            emit_change(&mut st);
            if let Some(ui) = weak.upgrade() {
                apply_language(&ui, &st);
            }
        }
    });

    ui.on_log_level_changed({
        let state = Rc::clone(&state);
        move |index| {
            let mut st = state.borrow_mut();
            let value = LOG_LEVEL_ITEMS
                .get(index.max(0) as usize)
                .copied()
                .unwrap_or("info");
            st.settings.log_level = value.to_string();
            crate::logging::set_level(crate::logging::LogLevel::parse(value));
            emit_change(&mut st);
        }
    });

    ui.on_autostart_changed({
        let weak = ui_weak.clone();
        move |value| {
            let result = if value {
                crate::tray::enable_autostart()
            } else {
                crate::tray::disable_autostart()
            };
            if let Err(error) = result {
                eprintln!("[Rostfunk] Autostart konnte nicht angepasst werden: {error}");
                let actual = crate::tray::is_autostart_enabled();
                if let Some(ui) = weak.upgrade() {
                    ui.set_autostart(actual);
                }
            }
        }
    });

    ui.on_update_channel_changed({
        let state = Rc::clone(&state);
        move |index| {
            let mut st = state.borrow_mut();
            st.settings.update_channel = if index == 1 {
                "prerelease".to_string()
            } else {
                "stable".to_string()
            };
            emit_change(&mut st);
        }
    });

    ui.on_update_mode_changed({
        let state = Rc::clone(&state);
        move |index| {
            let auto = index == 1;
            let mut st = state.borrow_mut();
            st.settings.auto_check_updates = auto;
            st.settings.auto_install_updates = auto;
            emit_change(&mut st);
        }
    });

    ui.on_open_config_clicked(move || {
        let _ = crate::tray::open_in_default_editor(&crate::config::config_path());
    });

    ui.on_update_clicked({
        let state = Rc::clone(&state);
        let weak = ui_weak.clone();
        move || {
            let (should_close, should_refresh) = {
                let mut st = state.borrow_mut();
                if st.update_busy {
                    (false, false)
                } else if let Some(staged) = st.staged_update.clone() {
                    match updater::schedule_replace(&staged) {
                        Ok(()) => {
                            st.install_finished = true;
                            (true, false)
                        }
                        Err(error) => {
                            st.update_status = UpdateUiStatus::InstallError(error);
                            (false, true)
                        }
                    }
                } else if let Some(info) = st.pending_update.clone() {
                    st.update_busy = true;
                    st.staged_update = None;
                    st.update_phase = 0.0;
                    st.update_status = UpdateUiStatus::Downloading {
                        downloaded: 0,
                        total: info.size,
                    };
                    let tx = st.worker_tx.clone();
                    let _ = thread::Builder::new()
                        .name("rostfunk-settings-update-download".to_owned())
                        .spawn(move || {
                            let progress_tx = tx.clone();
                            let result = updater::download_and_verify_update(&info, |progress| {
                                let _ = progress_tx.send(WorkerMessage::Progress(progress));
                            });
                            let _ = tx.send(WorkerMessage::Download(result));
                        });
                    (false, true)
                } else {
                    st.update_busy = true;
                    st.pending_update = None;
                    st.staged_update = None;
                    st.update_phase = 0.0;
                    st.update_status = UpdateUiStatus::Searching;
                    let channel = st.settings.update_channel.clone();
                    let tx = st.worker_tx.clone();
                    let _ = thread::Builder::new()
                        .name("rostfunk-settings-update-check".to_owned())
                        .spawn(move || {
                            let result = updater::check_for_update(&channel);
                            let _ = tx.send(WorkerMessage::Check(result));
                        });
                    (false, true)
                }
            };
            if should_close {
                finish_close(&state);
            } else if should_refresh {
                if let Some(ui) = weak.upgrade() {
                    let st = state.borrow();
                    refresh_status(&ui, &st);
                }
            }
        }
    });

    ui.on_close_clicked({
        let state = Rc::clone(&state);
        let weak = ui_weak.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                let _ = ui.hide();
            }
            finish_close(&state);
        }
    });

    ui.on_poll({
        let state = Rc::clone(&state);
        let weak = ui_weak.clone();
        move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            {
                let mut st = state.borrow_mut();
                if st.device_name_pending
                    && st
                        .device_name_deadline
                        .map(|deadline| Instant::now() >= deadline)
                        .unwrap_or(false)
                {
                    flush_device_name(&mut st);
                }
                while let Ok(message) = st.worker_rx.try_recv() {
                    match message {
                        WorkerMessage::Check(Ok(None)) => {
                            st.update_busy = false;
                            st.pending_update = None;
                            st.update_status = UpdateUiStatus::UpToDate;
                        }
                        WorkerMessage::Check(Ok(Some(info))) => {
                            st.update_busy = false;
                            let version = info.version.clone();
                            st.pending_update = Some(info);
                            st.update_status = UpdateUiStatus::Available(version);
                        }
                        WorkerMessage::Check(Err(error)) => {
                            st.update_busy = false;
                            st.pending_update = None;
                            st.update_status = UpdateUiStatus::CheckError(error);
                        }
                        WorkerMessage::Progress(UpdateProgress::Downloading {
                            downloaded,
                            total,
                        }) => {
                            if st.update_busy {
                                st.update_status =
                                    UpdateUiStatus::Downloading { downloaded, total };
                            }
                        }
                        WorkerMessage::Progress(UpdateProgress::Verifying) => {
                            if st.update_busy {
                                st.update_status = UpdateUiStatus::Verifying;
                            }
                        }
                        WorkerMessage::Download(Ok(staged)) => {
                            st.update_busy = false;
                            st.pending_update = None;
                            let version = staged.version.clone();
                            st.staged_update = Some(staged);
                            st.update_status = UpdateUiStatus::Downloaded(version);
                        }
                        WorkerMessage::Download(Err(error)) => {
                            st.update_busy = false;
                            st.update_status = UpdateUiStatus::InstallError(error);
                        }
                    }
                }
                if matches!(
                    st.update_status,
                    UpdateUiStatus::Downloading { total: None, .. } | UpdateUiStatus::Verifying
                ) {
                    st.update_phase += 0.06;
                    if st.update_phase > 1.0 {
                        st.update_phase -= 1.0;
                    }
                }
            }
            let closed = {
                let st = state.borrow();
                refresh_status(&ui, &st);
                st.closed
            };
            if !closed {
                let needs_resolve = {
                    let slot = UI_SLOT
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    slot.visible
                        && (slot.hwnd == 0
                            || !unsafe { IsWindow(Some(hwnd_from_isize(slot.hwnd))) }.as_bool())
                };
                if needs_resolve {
                    if let Some(hwnd) = find_settings_hwnd() {
                        update_slot_hwnd(hwnd.0 as isize);
                        bring_to_front(hwnd);
                    }
                }
            }
        }
    });

    ui.window().on_close_requested({
        let state = Rc::clone(&state);
        move || {
            finish_close(&state);
            CloseRequestResponse::HideWindow
        }
    });

    UI_RUNTIME.with(|slot| {
        *slot.borrow_mut() = Some(UiRuntime {
            ui_weak: ui_weak.clone(),
            state: Rc::clone(&state),
        });
    });

    if !schedule_drain_invoke() {
        drain_ui_action();
    }

    if let Err(error) = slint::run_event_loop_until_quit() {
        logging::error(format!(
            "Settings UI persistent event loop failed: {error}"
        ));
    }
    logging::warn("Settings UI event loop exited unexpectedly");

    let active_state = UI_RUNTIME
        .with(|slot| slot.borrow_mut().take())
        .map(|runtime| runtime.state);
    if let Some(state) = active_state {
        if !state.borrow().closed {
            finish_close(&state);
        }
    }
}
