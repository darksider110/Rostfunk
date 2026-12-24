#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod config;
mod i18n;
mod logging;
mod settings_ui;
mod tray;
mod updater;
mod video;
mod window;

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rust_airplay::{
    AudioCodec, AudioConfig, AudioStream, Config, RemoteControlCallback, RenderError, Renderer,
    VideoConfig, VideoFrame, VideoStream, Volume,
};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use crate::i18n::Strings;
use crate::tray::{Tray, TrayAction, TrayStatus};
use crate::updater::{StagedUpdate, UpdateInfo};
use crate::video::VideoRenderer;
use crate::window::{Window, WindowEvent};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONWARNING, MB_OK, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE,
};

const RECEIVER_SEED: [u8; 32] = [0x52; 32];

enum AirPlayCommand {
    Disconnect,
    Quit,
}

enum SessionOutcome {
    Restart,
    Quit,
}

fn log(message: impl AsRef<str>) {
    println!("[Rostfunk] {}", message.as_ref());
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let settings = config::Settings::load();
    logging::set_level(logging::LogLevel::parse(&settings.log_level));
    logging::info(format!(
        "Startup: version={} channel={} log_level={} log_file={}",
        env!("CARGO_PKG_VERSION"),
        settings.update_channel,
        logging::level().as_str(),
        logging::log_file_path().display()
    ));
    audio::set_output_device(Some(settings.audio_output_device.clone()));
    let device_name = Arc::new(Mutex::new(settings.device_name.clone()));
    let window = Window::create()?;
    window.set_stream_window_behavior(settings.focus_on_connect, settings.start_maximized);
    let tray = Tray::new(window.hwnd(), settings.resolved_language())?;

    let (command_tx, command_rx) = mpsc::unbounded_channel::<AirPlayCommand>();
    let available_update: Arc<Mutex<Option<UpdateInfo>>> = Arc::new(Mutex::new(None));
    let staged_update: Arc<Mutex<Option<StagedUpdate>>> = Arc::new(Mutex::new(None));
    if std::env::args().any(|arg| arg == "--updated") {
        let strings = Strings::for_language(settings.resolved_language());
        tray.notify_info(
            strings.notify_title,
            &strings.updated_toast(env!("CARGO_PKG_VERSION")),
        );
    }

    spawn_airplay_thread(
        window.clone(),
        tray.clone(),
        command_rx,
        command_tx.clone(),
        Arc::clone(&device_name),
    )?;
    spawn_tray_action_thread(
        window.clone(),
        tray.clone(),
        command_tx.clone(),
        Arc::clone(&available_update),
        Arc::clone(&staged_update),
        settings.clone(),
        Arc::clone(&device_name),
    );
    spawn_startup_update_check(
        window.clone(),
        tray,
        command_tx,
        available_update,
        staged_update,
        settings,
    );

    window.run_message_loop();

    log("Fenster-Nachrichtenschleife beendet");
    Ok(())
}

fn spawn_airplay_thread(
    window: Window,
    tray: Tray,
    commands: UnboundedReceiver<AirPlayCommand>,
    command_tx: UnboundedSender<AirPlayCommand>,
    device_name: Arc<Mutex<String>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let builder = thread::Builder::new().name("rostfunk-airplay".to_owned());
    builder.spawn(move || {
        let mut commands = commands;
        let video = Arc::new(Mutex::new(None));
        let last_content_size = Arc::new(Mutex::new(None));
        let active_session = Arc::new(AtomicBool::new(false));

        loop {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("rostfunk-runtime")
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    eprintln!("[Rostfunk] Tokio-Runtime konnte nicht gestartet werden: {error}");
                    let _ = window.send_event(WindowEvent::Quit);
                    break;
                }
            };

            let current_device_name = device_name
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            let outcome = runtime.block_on(run_airplay_session(
                window.clone(),
                tray.clone(),
                &mut commands,
                command_tx.clone(),
                current_device_name,
                Arc::clone(&video),
                Arc::clone(&last_content_size),
                Arc::clone(&active_session),
            ));

            {
                let mut renderer = video
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                *renderer = None;
            }
            runtime.shutdown_background();

            match outcome {
                Ok(SessionOutcome::Restart) => {
                    eprintln!("[Rostfunk] Session-Runtime neu gestartet (Disconnect)");
                    tray.set_status(TrayStatus::Ready);
                    let _ = window.send_event(WindowEvent::StreamStopped);
                }
                Ok(SessionOutcome::Quit) => break,
                Err(error) => {
                    eprintln!("[Rostfunk] AirPlay-Dienst beendet: {error}");
                    let _ = window.send_event(WindowEvent::Quit);
                    break;
                }
            }
        }
    })?;
    Ok(())
}

fn store_update(
    tray: &Tray,
    available_update: &Arc<Mutex<Option<UpdateInfo>>>,
    info: UpdateInfo,
) {
    tray.set_update_version(Some(info.version.clone()));
    let mut guard = available_update
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = Some(info);
}

fn spawn_startup_update_check(
    window: Window,
    tray: Tray,
    commands: UnboundedSender<AirPlayCommand>,
    available_update: Arc<Mutex<Option<UpdateInfo>>>,
    staged_update: Arc<Mutex<Option<StagedUpdate>>>,
    settings: config::Settings,
) {
    if cfg!(debug_assertions) {
        logging::info("skipping automatic startup update check in debug build");
        return;
    }
    if !(settings.auto_check_updates || settings.auto_install_updates) {
        return;
    }
    let update_channel = settings.update_channel.clone();
    let auto_install = settings.auto_install_updates;
    let _ = thread::Builder::new()
        .name("rostfunk-update-startup".to_owned())
        .spawn(move || {
            thread::sleep(Duration::from_secs(2));
            logging::info("Startup update check: checking for updates");
            let checked = updater::check_for_update(&update_channel);
            match &checked {
                Ok(Some(info)) => logging::info(format!(
                    "Startup update check: update available (version={})",
                    info.version
                )),
                Ok(None) => logging::info("Startup update check: no update available"),
                Err(error) => logging::warn(format!("Startup update check failed: {error}")),
            }
            let Ok(Some(info)) = checked else {
                return;
            };
            if !auto_install {
                logging::info("Startup update: auto-install disabled, notifying user");
                store_update(&tray, &available_update, info);
                return;
            }
            logging::info(format!(
                "Startup update: downloading version {}",
                info.version
            ));
            match updater::download_and_verify_update(&info, |_| {}) {
                Ok(staged) => {
                    logging::info(format!(
                        "Startup update: download and verification succeeded (version={})",
                        staged.version
                    ));
                    *staged_update
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(staged.clone());
                    match updater::schedule_replace(&staged) {
                        Ok(()) => {
                            logging::info("Startup update: replacement scheduled, quitting");
                            let _ = commands.send(AirPlayCommand::Quit);
                            let _ = window.send_event(WindowEvent::Quit);
                        }
                        Err(error) => {
                            logging::error(format!(
                                "Startup update: could not schedule replacement: {error}"
                            ));
                            eprintln!(
                                "[Rostfunk] Update konnte nicht installiert werden: {error}"
                            );
                            store_update(&tray, &available_update, info);
                            let strings = Strings::for_language(tray.language());
                            tray.notify_info(
                                strings.notify_title,
                                &strings.update_error(&error),
                            );
                        }
                    }
                }
                Err(error) => {
                    logging::error(format!(
                        "Startup update: download failed: {error}"
                    ));
                    eprintln!("[Rostfunk] Update konnte nicht geladen werden: {error}");
                    store_update(&tray, &available_update, info);
                    let strings = Strings::for_language(tray.language());
                    tray.notify_info(strings.notify_title, &strings.update_error(&error));
                }
            }
        });
}

fn message_box(
    hwnd: HWND,
    title: &str,
    text: &str,
    style: MESSAGEBOX_STYLE,
) -> MESSAGEBOX_RESULT {
    let title = title.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let text = text.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
        )
    }
}

fn spawn_tray_action_thread(
    window: Window,
    tray: Tray,
    commands: UnboundedSender<AirPlayCommand>,
    available_update: Arc<Mutex<Option<UpdateInfo>>>,
    staged_update: Arc<Mutex<Option<StagedUpdate>>>,
    settings: config::Settings,
    device_name: Arc<Mutex<String>>,
) {
    let actions = tray.actions();
    let _ = thread::Builder::new()
        .name("rostfunk-tray".to_owned())
        .spawn(move || {
            let settings_state = Arc::new(Mutex::new(settings));
            while let Ok(action) = actions.recv() {
                match action {
                    TrayAction::Disconnect => {
                        let _ = commands.send(AirPlayCommand::Disconnect);
                        let _ = window.send_event(WindowEvent::StreamStopped);
                        tray.set_status(TrayStatus::Ready);
                    }
                    TrayAction::OpenSettings => {
                        let current = settings_state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .clone();
                        let initial_update = available_update
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .clone();
                        let initial_staged = staged_update
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .clone();
                        let change_settings = Arc::clone(&settings_state);
                        let change_window = window.clone();
                        let change_tray = tray.clone();
                        let change_commands = commands.clone();
                        let change_device_name = Arc::clone(&device_name);
                        let on_change = move |updated: &config::Settings| {
                            if let Err(error) = updated.save() {
                                let strings =
                                    Strings::for_language(updated.resolved_language());
                                let text = strings.save_error(&error.to_string());
                                let _ = message_box(
                                    change_window.hwnd(),
                                    strings.main_settings_title,
                                    &text,
                                    MB_OK | MB_ICONWARNING,
                                );
                            }
                            logging::set_level(logging::LogLevel::parse(&updated.log_level));
                            change_tray.set_language(updated.resolved_language());
                            change_window.set_stream_window_behavior(
                                updated.focus_on_connect,
                                updated.start_maximized,
                            );
                            let old_device_name;
                            let new_device_name = updated.device_name.clone();
                            {
                                let mut settings = change_settings
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                if updated.audio_output_device != settings.audio_output_device {
                                    audio::set_output_device(Some(
                                        updated.audio_output_device.clone(),
                                    ));
                                }
                                old_device_name = settings.device_name.clone();
                                *settings = updated.clone();
                            }
                            if new_device_name != old_device_name {
                                *change_device_name
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                    new_device_name;
                                let _ = change_commands.send(AirPlayCommand::Disconnect);
                                let _ = change_window.send_event(WindowEvent::StreamStopped);
                                change_tray.set_status(TrayStatus::Ready);
                            }
                        };
                        let close_window = window.clone();
                        let close_commands = commands.clone();
                        let on_close = move |install_finished: bool| {
                            logging::info(format!(
                                "Tray settings close outcome: install_finished={install_finished}"
                            ));
                            if install_finished {
                                let _ = close_commands.send(AirPlayCommand::Quit);
                                let _ = close_window.send_event(WindowEvent::Quit);
                            }
                        };
                        logging::info(
                            "Tray action OpenSettings: dispatching non-blocking settings open",
                        );
                        let accepted = settings_ui::open_settings_dialog(
                            window.hwnd(),
                            &current,
                            initial_update,
                            initial_staged,
                            on_change,
                            on_close,
                        );
                        if !accepted {
                            logging::debug(
                                "Tray action OpenSettings: request coalesced or rejected",
                            );
                        }
                    }
                    TrayAction::InstallUpdate => {
                        let staged = staged_update
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .clone();
                        if let Some(staged) = staged {
                            logging::info(format!(
                                "Tray install update: scheduling replacement for version {}",
                                staged.version
                            ));
                            match updater::schedule_replace(&staged) {
                                Ok(()) => {
                                    logging::info(
                                        "Tray install update: replacement scheduled, quitting",
                                    );
                                    let _ = commands.send(AirPlayCommand::Quit);
                                    let _ = window.send_event(WindowEvent::Quit);
                                    break;
                                }
                                Err(error) => {
                                    logging::error(format!(
                                        "Tray install update: could not schedule replacement: {error}"
                                    ));
                                    eprintln!(
                                        "[Rostfunk] Update konnte nicht installiert werden: {error}"
                                    );
                                    let strings = Strings::for_language(tray.language());
                                    tray.notify_info(
                                        strings.notify_title,
                                        &strings.update_error(&error),
                                    );
                                }
                            }
                        } else {
                            let info = available_update
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .clone();
                            if let Some(info) = info {
                                let window = window.clone();
                                let commands = commands.clone();
                                let tray = tray.clone();
                                let staged_update = Arc::clone(&staged_update);
                                let _ = thread::Builder::new()
                                    .name("rostfunk-update-install".to_owned())
                                    .spawn(move || {
                                        logging::info(format!(
                                            "Tray install update: downloading version {}",
                                            info.version
                                        ));
                                        match updater::download_and_verify_update(&info, |_| {}) {
                                            Ok(staged) => {
                                                logging::info(format!(
                                                    "Tray install update: download succeeded (version={})",
                                                    staged.version
                                                ));
                                                *staged_update
                                                    .lock()
                                                    .unwrap_or_else(
                                                        std::sync::PoisonError::into_inner,
                                                    ) = Some(staged.clone());
                                                match updater::schedule_replace(&staged) {
                                                    Ok(()) => {
                                                        logging::info(
                                                            "Tray install update: replacement scheduled, quitting",
                                                        );
                                                        let _ =
                                                            commands.send(AirPlayCommand::Quit);
                                                        let _ = window
                                                            .send_event(WindowEvent::Quit);
                                                    }
                                                    Err(error) => {
                                                        logging::error(format!(
                                                            "Tray install update: could not schedule replacement: {error}"
                                                        ));
                                                        eprintln!(
                                                            "[Rostfunk] Update konnte nicht installiert werden: {error}"
                                                        );
                                                        let strings = Strings::for_language(
                                                            tray.language(),
                                                        );
                                                        tray.notify_info(
                                                            strings.notify_title,
                                                            &strings.update_error(&error),
                                                        );
                                                    }
                                                }
                                            }
                                            Err(error) => {
                                                logging::error(format!(
                                                    "Tray install update: download failed: {error}"
                                                ));
                                                eprintln!(
                                                    "[Rostfunk] Update konnte nicht geladen werden: {error}"
                                                );
                                                let strings =
                                                    Strings::for_language(tray.language());
                                                tray.notify_info(
                                                    strings.notify_title,
                                                    &strings.update_error(&error),
                                                );
                                            }
                                        }
                                    });
                            }
                        }
                    }

                    TrayAction::Quit => {
                        let _ = commands.send(AirPlayCommand::Quit);
                        let _ = window.send_event(WindowEvent::Quit);
                        break;
                    }
                }
            }
        });
}

async fn run_airplay_session(
    window: Window,
    tray: Tray,
    commands: &mut UnboundedReceiver<AirPlayCommand>,
    command_tx: UnboundedSender<AirPlayCommand>,
    device_name: String,
    video: Arc<Mutex<Option<VideoRenderer>>>,
    last_content_size: Arc<Mutex<Option<(u32, u32)>>>,
    active_session: Arc<AtomicBool>,
) -> Result<SessionOutcome, Box<dyn std::error::Error + Send + Sync>> {
    let user_disconnect = Arc::new(AtomicBool::new(false));
    let renderer: Arc<dyn Renderer> = Arc::new(AirPlayRenderer {
        window: window.clone(),
        tray: tray.clone(),
        video: Arc::clone(&video),
        last_content_size,
        active_session: Arc::clone(&active_session),
        commands: command_tx,
        user_disconnect: Arc::clone(&user_disconnect),
    });

    let mut config = Config::new(&device_name, RECEIVER_SEED, renderer);
    let on_remote_control: RemoteControlCallback = Arc::new(|dacp_id, active_remote| {
        log(format!(
            "Eingehende Verbindung (DACP-ID: {dacp_id}, Active-Remote: {active_remote})"
        ));
    });
    config.on_remote_control = Some(on_remote_control);
    config.trace_log = if std::env::var("ROSTFUNK_TRACE").as_deref() == Ok("1") {
        Some(std::path::PathBuf::from("rostfunk-trace.log"))
    } else {
        None
    };

    let service = rust_airplay::run(config);
    tokio::pin!(service);
    let mut ticker = tokio::time::interval(Duration::from_millis(16));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_window_size = (0u32, 0u32);

    loop {
        tokio::select! {
            result = &mut service => {
                if let Err(error) = result {
                    eprintln!("[Rostfunk] rust-airplay::run Fehler: {error}");
                    return Err(error.into());
                }
                return Ok(SessionOutcome::Quit);
            }
            command = commands.recv() => {
                match command {
                    Some(AirPlayCommand::Disconnect) => {
                        user_disconnect.store(true, Ordering::SeqCst);
                        return Ok(SessionOutcome::Restart);
                    }
                    Some(AirPlayCommand::Quit) | None => return Ok(SessionOutcome::Quit),
                }
            }
            _ = ticker.tick() => {
                let current_size = window.client_size();
                if current_size.0 != 0
                    && current_size.1 != 0
                    && current_size != last_window_size
                {
                    let mut guard = video
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(renderer) = guard.as_mut() {
                        match renderer.resize(current_size.0, current_size.1) {
                            Ok(()) => last_window_size = current_size,
                            Err(error) => eprintln!(
                                "[Rostfunk] resize({}x{}) fehlgeschlagen: {error}",
                                current_size.0, current_size.1
                            ),
                        }
                    }
                }

                if active_session.load(Ordering::SeqCst) && window.take_close_requested() {
                    user_disconnect.store(true, Ordering::SeqCst);
                    let _ = window.send_event(WindowEvent::StreamStopped);
                    tray.set_status(TrayStatus::Ready);
                    return Ok(SessionOutcome::Restart);
                }
            }
        }
    }
}

struct AirPlayRenderer {
    window: Window,
    tray: Tray,
    video: Arc<Mutex<Option<VideoRenderer>>>,
    last_content_size: Arc<Mutex<Option<(u32, u32)>>>,
    active_session: Arc<AtomicBool>,
    commands: UnboundedSender<AirPlayCommand>,
    user_disconnect: Arc<AtomicBool>,
}

impl fmt::Debug for AirPlayRenderer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AirPlayRenderer")
            .field("window", &self.window)
            .finish_non_exhaustive()
    }
}

impl Renderer for AirPlayRenderer {
    fn open_audio(&self, config: AudioConfig) -> Result<Box<dyn AudioStream>, RenderError> {
        eprintln!(
            "[Rostfunk] open_audio: codec={} sample_rate={} channels={} samples_per_frame={}",
            config.codec.name(),
            config.sample_rate,
            config.channels,
            config.samples_per_frame
        );
        if config.codec == AudioCodec::Alac {
            let strings = Strings::for_language(self.tray.language());
            eprintln!("[Rostfunk] open_audio: ALAC (Audio-only) wird nicht unterstützt");
            self.tray.notify_info(strings.notify_title, strings.notify_alac_body);
            return Err(RenderError::Unavailable(
                "ALAC audio-only stream is not supported".into(),
            ));
        }
        match audio::open_stream(config, audio::output_device()) {
            Ok(stream) => Ok(stream),
            Err(err) => {
                eprintln!("[Rostfunk] open_audio fehlgeschlagen: {err}");
                Err(err)
            }
        }
    }

    fn open_video(&self, config: VideoConfig) -> Result<Box<dyn VideoStream>, RenderError> {
        eprintln!(
            "[Rostfunk] open_video: codec={} width={:?} height={:?}",
            config.codec.name(),
            config.width,
            config.height
        );

        logging::info(format!(
            "AirPlay stream opened: video codec={} width={:?} height={:?}",
            config.codec.name(),
            config.width,
            config.height
        ));
        let _ = self.window.send_event(WindowEvent::StreamStarted);
        eprintln!("[Rostfunk] WindowEvent::StreamStarted gesendet");
        self.active_session.store(true, Ordering::SeqCst);
        self.tray.set_status(TrayStatus::Connected);

        let mut video = self
            .video
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if video.is_none() {
            match VideoRenderer::new(self.window.hwnd()) {
                Ok(renderer) => {
                    eprintln!("[Rostfunk] VideoRenderer::new: Ok");
                    *video = Some(renderer);
                }
                Err(error) => {
                    eprintln!("[Rostfunk] VideoRenderer::new: Fehler: {error}");
                    return Err(RenderError::Unavailable(error.to_string()));
                }
            }
        }

        let mut active_content = None;
        if let Some(renderer) = video.as_mut() {
            if let (Some(width), Some(height)) = (config.width, config.height) {
                if width > 0 && height > 0 {
                    renderer.set_content_size(width, height);
                    eprintln!(
                        "[Rostfunk] open_video: content_size={}x{}",
                        width, height
                    );
                }
            }
            active_content = Some(renderer.content_size());
        }
        drop(video);

        if let Some((width, height)) = active_content {
            fit_if_changed(&self.window, &self.last_content_size, width, height);
        }

        Ok(Box::new(VideoStreamBridge {
            window: self.window.clone(),
            tray: self.tray.clone(),
            video: Arc::clone(&self.video),
            last_content_size: Arc::clone(&self.last_content_size),
            active_session: Arc::clone(&self.active_session),
            commands: self.commands.clone(),
            user_disconnect: Arc::clone(&self.user_disconnect),
            started_at: Instant::now(),
            closed: AtomicBool::new(false),
            frames: AtomicU64::new(0),
        }))
    }

    fn set_volume(&self, volume: Volume) -> Result<(), RenderError> {
        audio::set_volume(volume.fraction() as f32);
        Ok(())
    }
}

struct VideoStreamBridge {
    window: Window,
    tray: Tray,
    video: Arc<Mutex<Option<VideoRenderer>>>,
    last_content_size: Arc<Mutex<Option<(u32, u32)>>>,
    active_session: Arc<AtomicBool>,
    commands: UnboundedSender<AirPlayCommand>,
    user_disconnect: Arc<AtomicBool>,
    started_at: Instant,
    closed: AtomicBool,
    frames: AtomicU64,
}

impl fmt::Debug for VideoStreamBridge {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VideoStreamBridge")
            .field("window", &self.window)
            .finish_non_exhaustive()
    }
}

impl VideoStreamBridge {
    fn finish(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        eprintln!(
            "[Rostfunk] Video-Stream beendet ({} Frames)",
            self.frames.load(Ordering::SeqCst)
        );
        let elapsed = self.started_at.elapsed();
        logging::info(format!(
            "AirPlay stream closed after {} ms ({} frames, user_disconnect={})",
            elapsed.as_millis(),
            self.frames.load(Ordering::SeqCst),
            self.user_disconnect.load(Ordering::SeqCst)
        ));
        if !self.user_disconnect.load(Ordering::SeqCst) {
            let strings = Strings::for_language(self.tray.language());
            eprintln!(
                "[Rostfunk] Verbindung vom Sender beendet nach {} ms – möglicher DRM-Schutz",
                elapsed.as_millis()
            );
            self.tray.notify_info(strings.notify_title, strings.notify_short_stream_body);
        }
        self.active_session.store(false, Ordering::SeqCst);
        let _ = self.window.send_event(WindowEvent::StreamStopped);
        self.tray.set_status(TrayStatus::Ready);
    }
}

impl VideoStream for VideoStreamBridge {
    fn push(&self, frame: VideoFrame) -> Result<(), RenderError> {
        if self.closed.load(Ordering::SeqCst) {
            return Ok(());
        }

        if self.window.take_close_requested() {
            self.user_disconnect.store(true, Ordering::SeqCst);
            let _ = self.commands.send(AirPlayCommand::Disconnect);
            let _ = self.window.send_event(WindowEvent::StreamStopped);
            self.tray.set_status(TrayStatus::Ready);
            return Ok(());
        }

        let count = self.frames.fetch_add(1, Ordering::SeqCst) + 1;
        let pts_hns = ntp_to_hns(frame.timestamp);

        if count == 1 {
            eprintln!(
                "[Rostfunk] erster Video-Frame: {} Bytes, pts={} (hns)",
                frame.data.len(),
                pts_hns
            );
        } else if count % 60 == 0 {
            eprintln!(
                "[Rostfunk] Video-Frame {}: {} Bytes, pts={} (hns)",
                count,
                frame.data.len(),
                pts_hns
            );
        }

        let mut video = self
            .video
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(renderer) = video.as_mut() else {
            eprintln!("[Rostfunk] push_annex_b: kein VideoRenderer initialisiert");
            return Err(RenderError::Unavailable(
                "kein VideoRenderer initialisiert".to_owned(),
            ));
        };

        let (width, height) = self.window.client_size();
        if width != 0 && height != 0 {
            if let Err(error) = renderer.resize(width, height) {
                eprintln!("[Rostfunk] resize({width}x{height}) fehlgeschlagen: {error}");
                return Err(RenderError::Failed(error.to_string()));
            }
        }

        if let Err(error) = renderer.push_annex_b(&frame.data, pts_hns) {
            eprintln!(
                "[Rostfunk] push_annex_b Fehler (Frame {count}, {} Bytes, pts={pts_hns}): {error}",
                frame.data.len()
            );
            return Err(RenderError::Failed(error.to_string()));
        }
        let content_size = renderer.content_size();
        drop(video);
        fit_if_changed(
            &self.window,
            &self.last_content_size,
            content_size.0,
            content_size.1,
        );
        Ok(())
    }

    fn flush(&self) -> Result<(), RenderError> {
        Ok(())
    }

    fn close(&self) -> Result<(), RenderError> {
        eprintln!("[Rostfunk] Video-Stream close() aufgerufen");
        self.finish();
        Ok(())
    }
}

impl Drop for VideoStreamBridge {
    fn drop(&mut self) {
        eprintln!("[Rostfunk] Video-Stream Drop");
        self.finish();
    }
}

fn fit_if_changed(
    window: &Window,
    last_content_size: &Mutex<Option<(u32, u32)>>,
    width: u32,
    height: u32,
) {
    if width == 0 || height == 0 {
        return;
    }
    let mut last = last_content_size
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *last == Some((width, height)) {
        return;
    }
    *last = Some((width, height));
    drop(last);
    window.fit_to_aspect(width, height);
}

fn ntp_to_hns(timestamp: u64) -> i64 {
    let seconds = timestamp >> 32;
    let fraction = timestamp & 0xFFFF_FFFF;
    (seconds as i64) * 10_000_000 + ((fraction as i64 * 10_000_000) >> 32)
}
