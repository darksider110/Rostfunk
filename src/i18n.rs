#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    De,
    En,
}

impl Language {
    pub fn from_code(value: &str) -> Option<Self> {
        if value.trim().eq_ignore_ascii_case("de") {
            Some(Self::De)
        } else if value.trim().eq_ignore_ascii_case("en") {
            Some(Self::En)
        } else {
            None
        }
    }

    pub fn detect_system() -> Self {
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        if lang_id & 0x3FF == 0x07 {
            Self::De
        } else {
            Self::En
        }
    }

}

pub struct Strings {
    // Shared / main window
    pub main_settings_title: &'static str,
    pub save_error_prefix: &'static str,
    pub save_error_suffix: &'static str,
    pub tray_already_initialized: &'static str,

    // Settings window
    pub settings_title: &'static str,
    pub section_connection: &'static str,
    pub section_general: &'static str,
    pub section_updates: &'static str,
    pub device_name_label: &'static str,
    pub focus_check: &'static str,
    pub maximize_check: &'static str,
    pub language_label: &'static str,
    pub language_auto: &'static str,
    pub language_de: &'static str,
    pub language_en: &'static str,
    pub channel_label: &'static str,
    pub log_level_label: &'static str,
    pub audio_output_label: &'static str,
    pub audio_output_default: &'static str,
    pub audio_output_unavailable: &'static str,
    pub update_mode_label: &'static str,
    pub update_mode_manual: &'static str,
    pub update_mode_auto: &'static str,
    pub autostart_check: &'static str,
    pub update_search_button: &'static str,
    pub update_searching_button: &'static str,
    pub update_searching_status: &'static str,
    pub update_downloading_status: &'static str,
    pub update_downloading_button: &'static str,
    pub update_verifying_status: &'static str,
    pub update_verifying_button: &'static str,
    pub update_download_prefix: &'static str,
    pub update_download_suffix: &'static str,
    pub update_install_now_prefix: &'static str,
    pub update_install_now_suffix: &'static str,
    pub update_up_to_date_prefix: &'static str,
    pub update_up_to_date_suffix: &'static str,
    pub update_available_prefix: &'static str,
    pub update_available_suffix: &'static str,
    pub update_error_prefix: &'static str,
    pub update_error_suffix: &'static str,
    pub update_ready_status: &'static str,
    pub open_config_button: &'static str,
    pub done_button: &'static str,
    pub notify_title: &'static str,
    pub notify_alac_body: &'static str,
    pub notify_short_stream_body: &'static str,
    pub toast_updated_prefix: &'static str,
    pub toast_updated_suffix: &'static str,

    // Tray
    pub status_ready: &'static str,
    pub status_connected: &'static str,
    pub disconnect: &'static str,
    pub open_settings: &'static str,
    pub install_update_prefix: &'static str,
    pub install_update_suffix: &'static str,
    pub quit: &'static str,
}

impl Strings {
    pub fn for_language(language: Language) -> &'static Self {
        match language {
            Language::De => &DE,
            Language::En => &EN,
        }
    }

    pub fn save_error(&self, error: &str) -> String {
        format!("{}{}{}", self.save_error_prefix, error, self.save_error_suffix)
    }

    pub fn update_up_to_date(&self, version: &str) -> String {
        format!(
            "{}{}{}",
            self.update_up_to_date_prefix, version, self.update_up_to_date_suffix
        )
    }

    pub fn update_available(&self, version: &str) -> String {
        format!(
            "{}{}{}",
            self.update_available_prefix, version, self.update_available_suffix
        )
    }

    pub fn update_error(&self, error: &str) -> String {
        format!(
            "{}{}{}",
            self.update_error_prefix, error, self.update_error_suffix
        )
    }

    pub fn install_update(&self, version: &str) -> String {
        format!(
            "{}{}{}",
            self.install_update_prefix, version, self.install_update_suffix
        )
    }

    pub fn download_update(&self, version: &str) -> String {
        format!(
            "{}{}{}",
            self.update_download_prefix, version, self.update_download_suffix
        )
    }

    pub fn install_now(&self, version: &str) -> String {
        format!(
            "{}{}{}",
            self.update_install_now_prefix, version, self.update_install_now_suffix
        )
    }

    pub fn updated_toast(&self, version: &str) -> String {
        format!(
            "{}{}{}",
            self.toast_updated_prefix, version, self.toast_updated_suffix
        )
    }

    pub fn status(&self, connected: bool) -> &'static str {
        if connected {
            self.status_connected
        } else {
            self.status_ready
        }
    }
}

static DE: Strings = Strings {
    main_settings_title: "Rostfunk – Einstellungen",
    save_error_prefix: "Einstellungen konnten nicht gespeichert werden: ",
    save_error_suffix: "",
    tray_already_initialized: "Tray wurde bereits initialisiert",

    settings_title: "Einstellungen",
    section_connection: "VERBINDUNG & FENSTER",
    section_general: "ALLGEMEIN",
    section_updates: "UPDATES",
    device_name_label: "Empfängername (AirPlay)",
    focus_check: "Bei Verbindung automatisch in den Vordergrund",
    maximize_check: "Spiegelung maximiert starten",
    language_label: "Sprache",
    language_auto: "auto",
    language_de: "Deutsch",
    language_en: "English",
    channel_label: "Update-Kanal",
    log_level_label: "Log-Level",
    audio_output_label: "Audio-Ausgabe",
    audio_output_default: "Systemstandard",
    audio_output_unavailable: "Nicht verfügbar",
    update_mode_label: "Update-Modus",
    update_mode_manual: "Manuell",
    update_mode_auto: "Automatisch",
    autostart_check: "Mit Windows starten",
    update_search_button: "Jetzt nach Updates suchen",
    update_searching_button: "Suche...",
    update_searching_status: "Suche nach Updates...",
    update_downloading_status: "Update wird heruntergeladen...",
    update_downloading_button: "Lädt herunter...",
    update_verifying_status: "Update wird überprüft...",
    update_verifying_button: "Überprüfe...",
    update_download_prefix: "Update herunterladen (v",
    update_download_suffix: ")",
    update_install_now_prefix: "Jetzt installieren (v",
    update_install_now_suffix: ")",
    update_up_to_date_prefix: "Rostfunk ist aktuell (v",
    update_up_to_date_suffix: ").",
    update_available_prefix: "Update verfügbar: v",
    update_available_suffix: "",
    update_error_prefix: "Fehler: ",
    update_error_suffix: "",
    update_ready_status: "Update heruntergeladen und überprüft.",
    open_config_button: "config.ini öffnen",
    done_button: "Fertig",
    notify_title: "Rostfunk",
    notify_alac_body: "Reines AirPlay-Audio (ALAC) wird nicht unterstützt. Bitte Bildschirmspiegelung nutzen.",
    notify_short_stream_body: "Verbindung vom Sender beendet – bei geschützten Inhalten (FairPlay DRM, z. B. Apple Music / YouTube) wird die Wiedergabe blockiert.",
    toast_updated_prefix: "Rostfunk wurde auf v",
    toast_updated_suffix: " aktualisiert",

    status_ready: "Status: Bereit",
    status_connected: "Status: Verbunden",
    disconnect: "Verbindung trennen",
    open_settings: "Einstellungen...",
    install_update_prefix: "Update installieren (v",
    install_update_suffix: ")",
    quit: "Beenden",
};

static EN: Strings = Strings {
    main_settings_title: "Rostfunk – Settings",
    save_error_prefix: "Could not save settings: ",
    save_error_suffix: "",
    tray_already_initialized: "Tray is already initialized",

    settings_title: "Settings",
    section_connection: "CONNECTION & WINDOW",
    section_general: "GENERAL",
    section_updates: "UPDATES",
    device_name_label: "Receiver name (AirPlay)",
    focus_check: "Bring to foreground automatically when connected",
    maximize_check: "Start mirroring maximized",
    language_label: "Language",
    language_auto: "auto",
    language_de: "Deutsch",
    language_en: "English",
    channel_label: "Update channel",
    log_level_label: "Log level",
    audio_output_label: "Audio output",
    audio_output_default: "System default",
    audio_output_unavailable: "Unavailable",
    update_mode_label: "Update mode",
    update_mode_manual: "Manual",
    update_mode_auto: "Automatic",
    autostart_check: "Start with Windows",
    update_search_button: "Check for updates now",
    update_searching_button: "Checking...",
    update_searching_status: "Checking for updates...",
    update_downloading_status: "Downloading update...",
    update_downloading_button: "Downloading...",
    update_verifying_status: "Verifying update...",
    update_verifying_button: "Verifying...",
    update_download_prefix: "Download update (v",
    update_download_suffix: ")",
    update_install_now_prefix: "Install now (v",
    update_install_now_suffix: ")",
    update_up_to_date_prefix: "Rostfunk is up to date (v",
    update_up_to_date_suffix: ").",
    update_available_prefix: "Update available: v",
    update_available_suffix: "",
    update_error_prefix: "Error: ",
    update_error_suffix: "",
    update_ready_status: "Update downloaded and verified.",
    open_config_button: "Open config.ini",
    done_button: "Done",
    notify_title: "Rostfunk",
    notify_alac_body: "Audio-only AirPlay (ALAC) is not supported. Please use Screen Mirroring.",
    notify_short_stream_body: "Stream ended by sender – protected content (FairPlay DRM, e.g. Apple Music / YouTube) blocks playback.",
    toast_updated_prefix: "Rostfunk updated to v",
    toast_updated_suffix: "",

    status_ready: "Status: Ready",
    status_connected: "Status: Connected",
    disconnect: "Disconnect",
    open_settings: "Settings...",
    install_update_prefix: "Install update (v",
    install_update_suffix: ")",
    quit: "Quit",
};
