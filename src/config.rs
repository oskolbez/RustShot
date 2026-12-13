use chrono::Local;
use crate::hotkeys::{Hotkey, HotkeyAction};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use windows::core::{PCWSTR, w};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ, RegCloseKey, RegDeleteValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};

fn default_last_color() -> [u8; 4] {
    [232, 33, 39, 255] // Classic Lightshot red
}

fn default_stroke_width() -> f32 {
    3.0
}

fn default_font_size() -> f32 {
    22.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_screenshots_dir")]
    pub save_dir: PathBuf,
    #[serde(default = "default_last_color")]
    pub last_color: [u8; 4],
    #[serde(default = "default_stroke_width")]
    pub stroke_width: f32,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    /// Optional freeimage.host API key. Can also be provided via the
    /// `RUSTSHOT_FREEIMAGE_KEY` environment variable (which takes precedence).
    #[serde(default)]
    pub freeimage_api_key: Option<String>,
    /// Global hotkeys as text (e.g. "PrintScreen", "Shift+PrintScreen").
    #[serde(default = "default_hotkey_capture")]
    pub hotkey_capture: String,
    #[serde(default = "default_hotkey_fullscreen")]
    pub hotkey_fullscreen: String,
    #[serde(default = "default_hotkey_window")]
    pub hotkey_window: String,
}

fn default_hotkey_capture() -> String {
    HotkeyAction::Capture.default_hotkey().display()
}

fn default_hotkey_fullscreen() -> String {
    HotkeyAction::Fullscreen.default_hotkey().display()
}

fn default_hotkey_window() -> String {
    HotkeyAction::Window.default_hotkey().display()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            save_dir: default_screenshots_dir(),
            last_color: [232, 33, 39, 255], // Classic Lightshot red
            stroke_width: 3.0,
            font_size: 22.0,
            freeimage_api_key: None,
            hotkey_capture: default_hotkey_capture(),
            hotkey_fullscreen: default_hotkey_fullscreen(),
            hotkey_window: default_hotkey_window(),
        }
    }
}

pub fn default_screenshots_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        PathBuf::from(profile).join("Pictures").join("Screenshots")
    } else {
        PathBuf::from("Screenshots")
    }
}

pub fn config_file_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata).join("RustShot").join("config.json")
    } else {
        PathBuf::from("rustshot_config.json")
    }
}

impl Config {
    pub fn load() -> Self {
        let path = config_file_path();
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<Config>(&content) {
                cfg.normalize_loaded();
                return cfg;
            }
        }
        Self::default()
    }

    /// Repairs values that a hand-edited or older config file may contain:
    /// empty save dir, non-finite sizes, a transparent annotation colour and
    /// duplicate hotkeys (whose second registration would silently fail).
    fn normalize_loaded(&mut self) {
        if self.save_dir.as_os_str().is_empty() {
            self.save_dir = default_screenshots_dir();
        }
        self.stroke_width = if self.stroke_width.is_finite() {
            self.stroke_width.clamp(1.0, 24.0)
        } else {
            default_stroke_width()
        };
        self.font_size = if self.font_size.is_finite() {
            self.font_size.clamp(10.0, 72.0)
        } else {
            default_font_size()
        };
        self.last_color[3] = 255;

        let mut seen: Vec<Hotkey> = Vec::new();
        for action in HotkeyAction::ALL {
            // Disabled (empty) hotkeys are legitimate and never "duplicates".
            let Some(hk) = self.hotkey_opt(action) else {
                continue;
            };
            if seen.contains(&hk) {
                let fallback = action.default_hotkey();
                if !seen.contains(&fallback) {
                    self.set_hotkey(action, fallback);
                    seen.push(fallback);
                    continue;
                }
            }
            seen.push(hk);
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_file_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create config dir: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize config: {e}"))?;

        // Write to a temp file first and rename it over the real one, so a crash
        // or failed write can never leave a truncated config behind.
        let tmp_path = path.with_extension(format!("json.tmp-{}", std::process::id()));
        fs::write(&tmp_path, json).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            format!("Failed to write config: {e}")
        })?;
        fs::rename(&tmp_path, &path).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            format!("Failed to replace config: {e}")
        })
    }

    /// Returns the configured hotkey for `action`, or `None` when the action
    /// has been explicitly disabled (empty stored text). Invalid non-empty
    /// text (e.g. a hand-edited config) falls back to the default hotkey.
    pub fn hotkey_opt(&self, action: HotkeyAction) -> Option<Hotkey> {
        let text = match action {
            HotkeyAction::Capture => &self.hotkey_capture,
            HotkeyAction::Fullscreen => &self.hotkey_fullscreen,
            HotkeyAction::Window => &self.hotkey_window,
        };
        if text.trim().is_empty() {
            return None;
        }
        Some(Hotkey::parse(text).unwrap_or_else(|_| action.default_hotkey()))
    }

    pub fn set_hotkey(&mut self, action: HotkeyAction, hotkey: Hotkey) {
        let text = hotkey.display();
        match action {
            HotkeyAction::Capture => self.hotkey_capture = text,
            HotkeyAction::Fullscreen => self.hotkey_fullscreen = text,
            HotkeyAction::Window => self.hotkey_window = text,
        }
    }

    /// Disables the global hotkey for `action` (stored as empty text).
    pub fn clear_hotkey(&mut self, action: HotkeyAction) {
        match action {
            HotkeyAction::Capture => self.hotkey_capture = String::new(),
            HotkeyAction::Fullscreen => self.hotkey_fullscreen = String::new(),
            HotkeyAction::Window => self.hotkey_window = String::new(),
        }
    }

    pub fn reset_hotkeys(&mut self) {
        for action in HotkeyAction::ALL {
            self.set_hotkey(action, action.default_hotkey());
        }
    }
}

pub fn generate_screenshot_filename() -> String {
    // Millisecond precision: two quick screenshots within the same second
    // must not silently overwrite each other.
    let now = Local::now();
    format!("Screenshot_{}.png", now.format("%Y-%m-%d_%H-%M-%S%.3f"))
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APP_VALUE_NAME: PCWSTR = w!("RustShot");

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let mut data_type = 0u32;
        let mut data_len = 0u32;
        let exists = RegQueryValueExW(
            hkey,
            APP_VALUE_NAME,
            None,
            Some(&mut data_type as *mut u32 as *mut _),
            None,
            Some(&mut data_len),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_WRITE, &mut hkey)
            .ok()
            .map_err(|e| format!("Failed to open Run registry key: {e}"))?;

        let result = if enabled {
            let exe_path = std::env::current_exe()
                .map_err(|e| format!("Failed to get current exe path: {e}"))?;
            let quoted = format!("\"{}\"", exe_path.to_string_lossy());
            let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            RegSetValueExW(hkey, APP_VALUE_NAME, 0, REG_SZ, Some(bytes))
                .ok()
                .map_err(|e| format!("Failed to set autostart value: {e}"))
        } else {
            // Deleting an absent value is fine (ERROR_FILE_NOT_FOUND);
            // any other failure must be reported, not silently swallowed.
            match RegDeleteValueW(hkey, APP_VALUE_NAME) {
                err if err.is_ok() => Ok(()),
                err if err.0 == 2 => Ok(()), // ERROR_FILE_NOT_FOUND: already absent
                err => Err(format!(
                    "Failed to remove autostart value (Win32 error {})",
                    err.0
                )),
            }
        };

        let _ = RegCloseKey(hkey);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip() {
        let cfg = Config {
            save_dir: PathBuf::from(r"C:\Temp\Shots"),
            last_color: [10, 20, 30, 255],
            stroke_width: 5.0,
            font_size: 28.0,
            freeimage_api_key: Some("test-key".into()),
            ..Config::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let parsed: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.save_dir, cfg.save_dir);
        assert_eq!(parsed.last_color, cfg.last_color);
        assert_eq!(parsed.stroke_width, cfg.stroke_width);
        assert_eq!(parsed.font_size, cfg.font_size);
        assert_eq!(parsed.hotkey_capture, cfg.hotkey_capture);
    }

    #[test]
    fn missing_hotkey_fields_fall_back_to_defaults() {
        let json = r#"{
            "save_dir": "C:\\Shots",
            "last_color": [1, 2, 3, 255],
            "stroke_width": 3.0,
            "font_size": 22.0
        }"#;
        let cfg: Config = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.hotkey_capture, "PrintScreen");
        assert_eq!(cfg.hotkey_fullscreen, "Shift+PrintScreen");
        assert_eq!(cfg.hotkey_window, "Alt+PrintScreen");
    }

    #[test]
    fn empty_object_falls_back_to_all_defaults() {
        let cfg: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(cfg.stroke_width, 3.0);
        assert_eq!(cfg.font_size, 22.0);
        assert_eq!(cfg.last_color, [232, 33, 39, 255]);
        assert!(!cfg.save_dir.as_os_str().is_empty());
    }

    #[test]
    fn normalize_loaded_repairs_duplicates_and_bad_values() {
        let mut cfg: Config = serde_json::from_str(
            r#"{
                "save_dir": "",
                "last_color": [1, 2, 3, 0],
                "stroke_width": 3.0,
                "font_size": 22.0,
                "hotkey_capture": "Ctrl+Q",
                "hotkey_fullscreen": "Ctrl+Q",
                "hotkey_window": "Ctrl+Q"
            }"#,
        )
        .unwrap();
        cfg.stroke_width = f32::NAN;
        cfg.normalize_loaded();
        assert!(!cfg.save_dir.as_os_str().is_empty());
        assert_eq!(cfg.last_color[3], 255);
        assert_eq!(cfg.stroke_width, 3.0);
        let keys: Vec<_> = HotkeyAction::ALL.iter().map(|a| cfg.hotkey_opt(*a)).collect();
        assert_eq!(keys[0], Hotkey::parse("Ctrl+Q").ok());
        assert_ne!(keys[0], keys[1]);
        assert_ne!(keys[0], keys[2]);
        assert_ne!(keys[1], keys[2]);
    }

    #[test]
    fn invalid_hotkey_text_falls_back_to_default() {
        let mut cfg = Config::default();
        cfg.hotkey_capture = "not a hotkey".into();
        assert_eq!(
            cfg.hotkey_opt(HotkeyAction::Capture),
            Some(HotkeyAction::Capture.default_hotkey())
        );
    }

    #[test]
    fn disabled_hotkeys_stay_disabled() {
        let mut cfg = Config::default();
        cfg.clear_hotkey(HotkeyAction::Capture);
        cfg.hotkey_fullscreen = "  ".into();
        cfg.normalize_loaded();
        assert_eq!(cfg.hotkey_opt(HotkeyAction::Capture), None);
        assert_eq!(cfg.hotkey_opt(HotkeyAction::Fullscreen), None);
        assert_eq!(
            cfg.hotkey_opt(HotkeyAction::Window),
            Some(HotkeyAction::Window.default_hotkey())
        );
        // Resetting restores defaults even for disabled actions.
        cfg.reset_hotkeys();
        assert!(cfg.hotkey_opt(HotkeyAction::Capture).is_some());
    }

    #[test]
    fn reset_hotkeys_restores_defaults() {
        let mut cfg = Config::default();
        cfg.set_hotkey(
            HotkeyAction::Window,
            Hotkey::parse("Ctrl+Alt+W").unwrap(),
        );
        assert_eq!(cfg.hotkey_window, "Ctrl+Alt+W");
        cfg.reset_hotkeys();
        assert_eq!(cfg.hotkey_window, "Alt+PrintScreen");
    }

    #[test]
    fn filename_has_png_extension() {
        let name = generate_screenshot_filename();
        assert!(name.starts_with("Screenshot_"));
        assert!(name.ends_with(".png"));
    }
}
