//! Tiny zero-dependency INI config in `%APPDATA%\backlight\config.ini`.

use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// Hide the window at launch and live only in the tray.
    pub start_minimized: bool,
    /// Show the on-screen display when brightness, contrast or volume changes from a hotkey or the tray.
    pub osd: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self { start_minimized: false, osd: true }
    }
}

impl Config {
    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData").join("Roaming")))?;
        Some(base.join("backlight").join("config.ini"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Self {
        let mut cfg = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') || line.starts_with('[') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            let Some(on) = parse_bool(value) else {
                continue;
            };
            match key {
                "start_minimized" => cfg.start_minimized = on,
                "osd" => cfg.osd = on,
                _ => {}
            }
        }
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = Self::path() else {
            return Err("no config directory".into());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
        let body = format!(
            "; Backlight settings\nstart_minimized={}\nosd={}\n",
            if self.start_minimized { "true" } else { "false" },
            if self.osd { "true" } else { "false" },
        );
        fs::write(&path, body).map_err(|e| format!("write {}: {e}", path.display()))
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn parses_known_keys_and_ignores_the_rest() {
        let cfg = Config::parse("; c\nstart_minimized = yes\nosd=0\nunknown=1\ngarbage\n");
        assert!(cfg.start_minimized);
        assert!(!cfg.osd);
    }

    #[test]
    fn defaults_when_empty() {
        let cfg = Config::parse("");
        assert_eq!(cfg, Config::default());
    }
}
