use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config;

const MAX_LOG_BYTES: u64 = 1_048_576;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Off = 0,
    Error = 1,
    Warn = 2,
    Info = 3,
    Debug = 4,
}

impl LogLevel {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" => LogLevel::Off,
            "error" => LogLevel::Error,
            "warn" => LogLevel::Warn,
            "info" => LogLevel::Info,
            "debug" => LogLevel::Debug,
            _ => LogLevel::Info,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Off => "off",
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
        }
    }

    fn label(self) -> &'static str {
        match self {
            LogLevel::Off => "OFF",
            LogLevel::Error => "ERROR",
            LogLevel::Warn => "WARN",
            LogLevel::Info => "INFO",
            LogLevel::Debug => "DEBUG",
        }
    }
}

static ACTIVE_LEVEL: AtomicU8 = AtomicU8::new(LogLevel::Info as u8);
static FILE_LOCK: Mutex<()> = Mutex::new(());

fn trace_env_enabled() -> bool {
    std::env::var("ROSTFUNK_TRACE").as_deref() == Ok("1")
}

pub fn set_level(level: LogLevel) {
    ACTIVE_LEVEL.store(level as u8, Ordering::SeqCst);
}

pub fn level() -> LogLevel {
    let stored = match ACTIVE_LEVEL.load(Ordering::SeqCst) {
        0 => LogLevel::Off,
        1 => LogLevel::Error,
        2 => LogLevel::Warn,
        3 => LogLevel::Info,
        _ => LogLevel::Debug,
    };
    if trace_env_enabled() {
        LogLevel::Debug
    } else {
        stored
    }
}

pub fn log_file_path() -> PathBuf {
    let config = config::config_path();
    match config.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("rostfunk.log"),
        _ => PathBuf::from("rostfunk.log"),
    }
}

fn unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn rotate_if_needed(path: &Path, line_len: u64, max_bytes: u64) -> io::Result<()> {
    let current_size = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    if current_size == 0 || current_size.saturating_add(line_len) <= max_bytes {
        return Ok(());
    }
    let mut backup = path.as_os_str().to_os_string();
    backup.push(".old");
    let backup = PathBuf::from(backup);
    let _ = fs::remove_file(&backup);
    if fs::rename(path, &backup).is_err() {
        let _ = fs::remove_file(path);
    }
    let _ = OpenOptions::new().create(true).append(true).open(path)?;
    Ok(())
}

fn append_line(line: &str) -> io::Result<()> {
    let path = log_file_path();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let _guard = FILE_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    rotate_if_needed(&path, line.len() as u64, MAX_LOG_BYTES)?;
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(line.as_bytes())
}

fn emit(level: LogLevel, message: &str) {
    if level == LogLevel::Off || level > self::level() {
        return;
    }
    let line = format!(
        "[{}] [{}] {}\n",
        unix_millis(),
        level.label(),
        message.trim_end()
    );
    let _ = append_line(&line);
    if io::stderr().is_terminal() {
        eprint!("{line}");
    }
}

pub fn error(message: impl AsRef<str>) {
    emit(LogLevel::Error, message.as_ref());
}

pub fn warn(message: impl AsRef<str>) {
    emit(LogLevel::Warn, message.as_ref());
}

pub fn info(message: impl AsRef<str>) {
    emit(LogLevel::Info, message.as_ref());
}

pub fn debug(message: impl AsRef<str>) {
    emit(LogLevel::Debug, message.as_ref());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_levels() {
        assert_eq!(LogLevel::parse("off"), LogLevel::Off);
        assert_eq!(LogLevel::parse(" ERROR "), LogLevel::Error);
        assert_eq!(LogLevel::parse("Warn"), LogLevel::Warn);
        assert_eq!(LogLevel::parse("info"), LogLevel::Info);
        assert_eq!(LogLevel::parse("debug"), LogLevel::Debug);
        assert_eq!(LogLevel::parse("verbose"), LogLevel::Info);
        assert_eq!(LogLevel::parse(""), LogLevel::Info);
        assert_eq!(LogLevel::Off.as_str(), "off");
        assert_eq!(LogLevel::Error.as_str(), "error");
        assert_eq!(LogLevel::Warn.as_str(), "warn");
        assert_eq!(LogLevel::Info.as_str(), "info");
        assert_eq!(LogLevel::Debug.as_str(), "debug");
    }

    #[test]
    fn rotate_if_needed_rotates_when_threshold_exceeded() {
        let dir = std::env::temp_dir().join(format!(
            "rostfunk-log-test-{}-{}",
            std::process::id(),
            unix_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rostfunk.log");
        fs::write(&path, b"first line\n").unwrap();

        rotate_if_needed(&path, 5, 1024).unwrap();
        assert!(path.exists());
        assert!(!dir.join("rostfunk.log.old").exists());

        rotate_if_needed(&path, 4, 12).unwrap();
        let backup = dir.join("rostfunk.log.old");
        assert!(backup.exists());
        assert_eq!(fs::read_to_string(&backup).unwrap(), "first line\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), "");

        fs::write(&path, b"second line\n").unwrap();
        rotate_if_needed(&path, 1, 12).unwrap();
        assert_eq!(fs::read_to_string(&backup).unwrap(), "second line\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), "");

        let _ = fs::remove_dir_all(&dir);
    }
}
