/// Configurable global hotkeys: parsing, canonical formatting and the action set
/// registered through `RegisterHotKey` by the tray host window.

// Virtual-key codes used here are stable Win32 values. Keeping them local lets
// the parsing/formatting logic (and its tests) stay platform-independent.
pub const VK_SHIFT: u32 = 0x10;
pub const VK_CONTROL: u32 = 0x11;
pub const VK_MENU: u32 = 0x12;
pub const VK_LWIN: u32 = 0x5B;
pub const VK_RWIN: u32 = 0x5C;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub vk: u32,
}

impl Hotkey {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut hk = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            vk: 0,
        };
        let mut key: Option<u32> = None;

        for raw in text.split('+') {
            let token = raw.trim();
            if token.is_empty() {
                continue;
            }
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => hk.ctrl = true,
                "alt" => hk.alt = true,
                "shift" => hk.shift = true,
                "win" | "windows" | "meta" | "super" => hk.win = true,
                other => {
                    if key.is_some() {
                        return Err(format!("Лишняя клавиша: {token}"));
                    }
                    key = Some(
                        vk_from_name(other)
                            .ok_or_else(|| format!("Неизвестная клавиша: {token}"))?,
                    );
                }
            }
        }

        let Some(vk) = key else {
            return Err("Не указана основная клавиша".into());
        };
        if is_modifier_vk(vk) {
            return Err("Назначьте основную клавишу, а не модификатор".into());
        }
        hk.vk = vk;
        Ok(hk)
    }

    /// Canonical form: `Ctrl+Alt+Shift+Win+Key` (modifiers omitted when unused).
    pub fn display(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.win {
            parts.push("Win");
        }
        let mut out = parts.join("+");
        if !out.is_empty() {
            out.push('+');
        }
        out.push_str(&vk_name(self.vk));
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    Capture,
    Fullscreen,
    Window,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 3] = [
        HotkeyAction::Capture,
        HotkeyAction::Fullscreen,
        HotkeyAction::Window,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HotkeyAction::Capture => "Скриншот региона",
            HotkeyAction::Fullscreen => "Скриншот всего экрана",
            HotkeyAction::Window => "Скриншот окна",
        }
    }

    pub fn default_hotkey(self) -> Hotkey {
        let text = match self {
            HotkeyAction::Capture => "PrintScreen",
            HotkeyAction::Fullscreen => "Shift+PrintScreen",
            HotkeyAction::Window => "Alt+PrintScreen",
        };
        Hotkey::parse(text).expect("default hotkey must parse")
    }
}

pub fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk,
        VK_SHIFT
            | VK_CONTROL
            | VK_MENU
            | VK_LWIN
            | VK_RWIN
            | 0xA0..=0xA5 // L/R Shift, Ctrl, Alt
            | 0x5D // Apps
    )
}

fn vk_from_name(name: &str) -> Option<u32> {
    let upper = name.to_ascii_uppercase();
    if upper.len() == 1 {
        let ch = upper.chars().next()?;
        if ch.is_ascii_alphanumeric() {
            return Some(ch as u32);
        }
        return oem_vk_from_char(ch);
    }
    if let Some(num) = upper.strip_prefix('F') {
        if let Ok(n) = num.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(0x70 + n - 1);
            }
        }
    }
    // `vk_name` renders keys without a friendly name as e.g. "VKAD"
    // (browser/media keys); accept that form so such hotkeys round-trip
    // instead of silently falling back to the default on the next start.
    if let Some(hex) = upper.strip_prefix("VK") {
        if let Ok(vk) = u32::from_str_radix(hex, 16) {
            if (1..=0xFF).contains(&vk) {
                return Some(vk);
            }
        }
    }
    let vk = match upper.as_str() {
        "PRINTSCREEN" | "PRTSC" | "PRTSCN" | "SNAPSHOT" | "PRINT" => 0x2C,
        "ESC" | "ESCAPE" => 0x1B,
        "SPACE" | "SPACEBAR" => 0x20,
        "TAB" => 0x09,
        "ENTER" | "RETURN" => 0x0D,
        "BACKSPACE" | "BACK" => 0x08,
        "INSERT" | "INS" => 0x2D,
        "DELETE" | "DEL" => 0x2E,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" | "PGUP" => 0x21,
        "PAGEDOWN" | "PGDN" => 0x22,
        "LEFT" => 0x25,
        "UP" => 0x26,
        "RIGHT" => 0x27,
        "DOWN" => 0x28,
        "PAUSE" => 0x13,
        "CAPSLOCK" => 0x14,
        "NUMLOCK" => 0x90,
        "SCROLLLOCK" => 0x91,
        "SEMICOLON" => 0xBA,
        "EQUALS" | "PLUS" => 0xBB,
        "COMMA" => 0xBC,
        "MINUS" => 0xBD,
        "PERIOD" | "DOT" => 0xBE,
        "SLASH" => 0xBF,
        "BACKTICK" | "TILDE" => 0xC0,
        "LBRACKET" | "LEFTBRACKET" => 0xDB,
        "BACKSLASH" => 0xDC,
        "RBRACKET" | "RIGHTBRACKET" => 0xDD,
        "QUOTE" | "APOSTROPHE" => 0xDE,
        "NUMPAD0" => 0x60,
        "NUMPAD1" => 0x61,
        "NUMPAD2" => 0x62,
        "NUMPAD3" => 0x63,
        "NUMPAD4" => 0x64,
        "NUMPAD5" => 0x65,
        "NUMPAD6" => 0x66,
        "NUMPAD7" => 0x67,
        "NUMPAD8" => 0x68,
        "NUMPAD9" => 0x69,
        "NUMPADMULTIPLY" => 0x6A,
        "NUMPADADD" => 0x6B,
        "NUMPADSUBTRACT" => 0x6D,
        "NUMPADDECIMAL" => 0x6E,
        "NUMPADDIVIDE" => 0x6F,
        _ => return None,
    };
    Some(vk)
}

fn oem_vk_from_char(ch: char) -> Option<u32> {
    let vk = match ch {
        ';' => 0xBA,
        '=' => 0xBB,
        ',' => 0xBC,
        '-' => 0xBD,
        '.' => 0xBE,
        '/' => 0xBF,
        '`' => 0xC0,
        '[' => 0xDB,
        '\\' => 0xDC,
        ']' => 0xDD,
        '\'' => 0xDE,
        _ => return None,
    };
    Some(vk)
}

pub fn vk_name(vk: u32) -> String {
    if (0x60..=0x69).contains(&vk) {
        return format!("NumPad{}", vk - 0x60);
    }
    let named = match vk {
        0x2C => Some("PrintScreen"),
        0x1B => Some("Escape"),
        0x20 => Some("Space"),
        0x09 => Some("Tab"),
        0x0D => Some("Enter"),
        0x08 => Some("Backspace"),
        0x2D => Some("Insert"),
        0x2E => Some("Delete"),
        0x24 => Some("Home"),
        0x23 => Some("End"),
        0x21 => Some("PageUp"),
        0x22 => Some("PageDown"),
        0x25 => Some("Left"),
        0x26 => Some("Up"),
        0x27 => Some("Right"),
        0x28 => Some("Down"),
        0x13 => Some("Pause"),
        0x14 => Some("CapsLock"),
        0x90 => Some("NumLock"),
        0x91 => Some("ScrollLock"),
        0xBA => Some(";"),
        0xBB => Some("="),
        0xBC => Some(","),
        0xBD => Some("-"),
        0xBE => Some("."),
        0xBF => Some("/"),
        0xC0 => Some("`"),
        0xDB => Some("["),
        0xDC => Some("\\"),
        0xDD => Some("]"),
        0xDE => Some("'"),
        0x6A => Some("NumPadMultiply"),
        0x6B => Some("NumPadAdd"),
        0x6D => Some("NumPadSubtract"),
        0x6E => Some("NumPadDecimal"),
        0x6F => Some("NumPadDivide"),
        _ => None,
    };
    if let Some(name) = named {
        return name.to_string();
    }
    if (0x70..=0x87).contains(&vk) {
        return format!("F{}", vk - 0x70 + 1);
    }
    if (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk) {
        return char::from_u32(vk).unwrap_or('?').to_string();
    }
    format!("VK{vk:02X}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_normalizes_combinations() {
        let hk = Hotkey::parse("shift+ctrl+s").unwrap();
        assert!(hk.ctrl && hk.shift && !hk.alt && !hk.win);
        assert_eq!(hk.vk, 'S' as u32);
        assert_eq!(hk.display(), "Ctrl+Shift+S");

        let prt = Hotkey::parse("PrintScreen").unwrap();
        assert_eq!(prt.vk, 0x2C);
        assert_eq!(prt.display(), "PrintScreen");

        let alt = Hotkey::parse("alt+prtsc").unwrap();
        assert!(alt.alt);
        assert_eq!(alt.vk, 0x2C);

        let f12 = Hotkey::parse("F12").unwrap();
        assert_eq!(f12.vk, 0x7B);
        assert_eq!(f12.display(), "F12");
    }

    #[test]
    fn display_parse_round_trip() {
        for text in ["Ctrl+Alt+Shift+Win+K", "PrintScreen", "Shift+PrintScreen", "F5", "Ctrl+VKAD"] {
            let hk = Hotkey::parse(text).unwrap();
            let again = Hotkey::parse(&hk.display()).unwrap();
            assert_eq!(hk, again);
        }
    }

    #[test]
    fn rejects_invalid_combinations() {
        assert!(Hotkey::parse("").is_err());
        assert!(Hotkey::parse("Ctrl+").is_err());
        assert!(Hotkey::parse("Ctrl+Shift").is_err());
        assert!(Hotkey::parse("Ctrl").is_err());
        assert!(Hotkey::parse("Ctrl+NotAKey").is_err());
        assert!(Hotkey::parse("A+B").is_err());
    }

    #[test]
    fn default_hotkeys_parse_and_are_distinct() {
        let mut seen = Vec::new();
        for action in HotkeyAction::ALL {
            let hk = action.default_hotkey();
            assert!(!seen.contains(&hk), "duplicate default for {action:?}");
            seen.push(hk);
        }
    }
}
