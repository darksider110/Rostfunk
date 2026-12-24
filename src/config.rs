use std::fs;
use std::io;
use std::path::PathBuf;

const DEFAULT_DEVICE_NAME: &str = "Rostfunk";
const DEFAULT_UPDATE_CHANNEL: &str = "stable";
const DEFAULT_LANGUAGE: &str = "auto";
pub const DEFAULT_LOG_LEVEL: &str = "info";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub device_name: String,
    pub focus_on_connect: bool,
    pub start_maximized: bool,
    pub auto_check_updates: bool,
    pub auto_install_updates: bool,
    pub update_channel: String,
    pub language: String,
    pub audio_output_device: String,
    pub log_level: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            device_name: DEFAULT_DEVICE_NAME.to_string(),
            focus_on_connect: true,
            start_maximized: false,
            auto_check_updates: true,
            auto_install_updates: true,
            update_channel: DEFAULT_UPDATE_CHANNEL.to_string(),
            language: DEFAULT_LANGUAGE.to_string(),
            audio_output_device: String::new(),
            log_level: DEFAULT_LOG_LEVEL.to_string(),
        }
    }
}

pub fn config_path() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(appdata) if !appdata.is_empty() => {
            PathBuf::from(appdata).join("Rostfunk").join("config.ini")
        }
        _ => PathBuf::from("config.ini"),
    }
}

fn parse_bool(value: &str, default: bool) -> bool {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => true,
        "false" | "0" | "no" | "off" => false,
        _ => default,
    }
}

fn parse_channel(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "prerelease" => "prerelease".to_string(),
        _ => DEFAULT_UPDATE_CHANNEL.to_string(),
    }
}

fn parse_language(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "de" => "de".to_string(),
        "en" => "en".to_string(),
        _ => DEFAULT_LANGUAGE.to_string(),
    }
}

fn parse_log_level(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "off" => "off".to_string(),
        "error" => "error".to_string(),
        "warn" => "warn".to_string(),
        "info" => "info".to_string(),
        "debug" => "debug".to_string(),
        _ => DEFAULT_LOG_LEVEL.to_string(),
    }
}

fn normalize_device_name(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        DEFAULT_DEVICE_NAME.to_string()
    } else {
        trimmed.to_string()
    }
}

impl Settings {
    pub fn load() -> Self {
        let path = config_path();
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(_) => {
                let defaults = Settings::default();
                let _ = defaults.save();
                return defaults;
            }
        };

        let mut settings = Settings::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            match key {
                "device_name" => settings.device_name = normalize_device_name(value),
                "focus_on_connect" => {
                    settings.focus_on_connect = parse_bool(value, settings.focus_on_connect)
                }
                "start_maximized" => {
                    settings.start_maximized = parse_bool(value, settings.start_maximized)
                }
                "auto_check_updates" => {
                    settings.auto_check_updates = parse_bool(value, settings.auto_check_updates)
                }
                "auto_install_updates" => {
                    settings.auto_install_updates =
                        parse_bool(value, settings.auto_install_updates)
                }
                "update_channel" => settings.update_channel = parse_channel(value),
                "language" => settings.language = parse_language(value),
                "audio_output_device" => settings.audio_output_device = value.trim().to_string(),
                "log_level" => settings.log_level = parse_log_level(value),
                _ => {}
            }
        }
        settings.device_name = normalize_device_name(&settings.device_name);
        settings.update_channel = parse_channel(&settings.update_channel);
        settings.language = parse_language(&settings.language);
        settings.log_level = parse_log_level(&settings.log_level);
        settings
    }

    pub fn resolved_language(&self) -> crate::i18n::Language {
        crate::i18n::Language::from_code(&self.language)
            .unwrap_or_else(crate::i18n::Language::detect_system)
    }

    pub fn save(&self) -> io::Result<()> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let device_name = normalize_device_name(&self.device_name);
        let update_channel = parse_channel(&self.update_channel);
        let language = parse_language(&self.language);
        let log_level = parse_log_level(&self.log_level);
        let content = format!(
            "device_name={}\nfocus_on_connect={}\nstart_maximized={}\nauto_check_updates={}\nauto_install_updates={}\n# stable or prerelease\nupdate_channel={}\n# auto, de, or en\nlanguage={}\n# empty = Windows default output device\naudio_output_device={}\n# off, error, warn, info, or debug\nlog_level={}\n",
            device_name,
            self.focus_on_connect,
            self.start_maximized,
            self.auto_check_updates,
            self.auto_install_updates,
            update_channel,
            language,
            self.audio_output_device.trim(),
            log_level,
        );
        fs::write(path, content)
    }
}
