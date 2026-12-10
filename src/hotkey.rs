//! Hotkey representation (keyboard or mouse) including its display name.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const MOD_CTRL: u32 = 1;
pub const MOD_ALT: u32 = 2;
pub const MOD_SHIFT: u32 = 4;
pub const MOD_WIN: u32 = 8;

/// Virtual key codes we treat as mouse buttons.
pub const VK_MOUSE_MIDDLE: u32 = 0x04;
pub const VK_MOUSE_X1: u32 = 0x05;
pub const VK_MOUSE_X2: u32 = 0x06;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hotkey {
    pub vk: u32,
    pub mods: u32,
}

impl Default for Hotkey {
    fn default() -> Self {
        // Default: Ctrl + Shift + M
        Hotkey {
            vk: 0x4D,
            mods: MOD_CTRL | MOD_SHIFT,
        }
    }
}

impl Hotkey {
    pub fn is_mouse(&self) -> bool {
        matches!(self.vk, VK_MOUSE_MIDDLE | VK_MOUSE_X1 | VK_MOUSE_X2)
    }

    /// Serialisation for the configuration file: numeric, so it stays valid
    /// regardless of keyboard layout or language.
    pub fn to_config(self) -> String {
        format!("{}:{}", self.mods, self.vk)
    }

    pub fn from_config(s: &str) -> Option<Hotkey> {
        let (m, v) = s.split_once(':')?;
        Some(Hotkey {
            mods: m.trim().parse().ok()?,
            vk: v.trim().parse().ok()?,
        })
    }

    /// Display name. The key itself is named by Windows and therefore follows
    /// the system's keyboard layout language.
    pub fn display(&self) -> String {
        let mut out = String::new();
        if self.mods & MOD_CTRL != 0 {
            out.push_str("Ctrl + ");
        }
        if self.mods & MOD_ALT != 0 {
            out.push_str("Alt + ");
        }
        if self.mods & MOD_SHIFT != 0 {
            out.push_str("Shift + ");
        }
        if self.mods & MOD_WIN != 0 {
            out.push_str("Win + ");
        }
        out.push_str(&key_name(self.vk));
        out
    }
}

fn key_name(vk: u32) -> String {
    match vk {
        VK_MOUSE_MIDDLE => return "Middle mouse".into(),
        VK_MOUSE_X1 => return "Mouse 4".into(),
        VK_MOUSE_X2 => return "Mouse 5".into(),
        _ => {}
    }

    // Extended keys need the extended bit in lParam, otherwise
    // GetKeyNameTextW reports the numpad name for keys such as Home.
    let extended = matches!(
        VIRTUAL_KEY(vk as u16),
        VK_INSERT
            | VK_DELETE
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_LEFT
            | VK_RIGHT
            | VK_UP
            | VK_DOWN
            | VK_NUMLOCK
            | VK_DIVIDE
            | VK_RCONTROL
            | VK_RMENU
    );

    unsafe {
        let scan = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
        if scan != 0 {
            let lparam = ((scan as i32) << 16) | if extended { 1 << 24 } else { 0 };
            let mut buf = [0u16; 64];
            let len = GetKeyNameTextW(lparam, &mut buf);
            if len > 0 {
                return String::from_utf16_lossy(&buf[..len as usize]);
            }
        }
    }
    format!("VK 0x{vk:02X}")
}
