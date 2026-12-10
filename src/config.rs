//! Configuration: a plain INI file at %APPDATA%\MicMute\config.ini plus the
//! autostart entry in the registry.

use crate::hotkey::Hotkey;
use crate::util::{config_dir, config_path, wide};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Toggle,
    PushToTalk,
}

/// When the overlay should be visible.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverlayMode {
    /// Shown permanently.
    Always,
    /// Only while the microphone is muted.
    WhenMuted,
    /// Only while the microphone is live.
    WhenUnmuted,
    /// Only briefly whenever the state changes.
    OnChange,
    /// Never.
    Off,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub mode: Mode,
    pub hotkey: Hotkey,
    /// Swallow the hotkey so it never reaches other programs.
    pub suppress: bool,
    /// Switch every active capture device instead of only the default one.
    pub all_devices: bool,
    pub sound: bool,
    pub overlay_mode: OverlayMode,
    /// How long `OnChange` keeps the overlay up, in milliseconds.
    pub overlay_flash_ms: u32,
    pub overlay_locked: bool,
    /// Fallback switch: 0 means event driven, which is the normal case. Any
    /// higher value additionally polls the state at that interval, in case the
    /// COM notifications never arrive on a given system.
    pub poll_ms: u32,
    pub overlay_x: i32,
    pub overlay_y: i32,
    pub overlay_size: i32,
    pub overlay_alpha: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            mode: Mode::Toggle,
            hotkey: Hotkey::default(),
            suppress: false,
            all_devices: false,
            sound: true,
            overlay_mode: OverlayMode::Always,
            overlay_flash_ms: 1800,
            overlay_locked: false,
            poll_ms: 0,
            overlay_x: i32::MIN, // MIN = never positioned -> default corner
            overlay_y: i32::MIN,
            overlay_size: 64,
            overlay_alpha: 210,
        }
    }
}

impl Config {
    /// Upper bound when reading. The file is a few hundred bytes; anything
    /// larger is never pulled into memory in the first place.
    const MAX_BYTES: u64 = 64 * 1024;

    pub fn load() -> Config {
        let mut cfg = Config::default();
        let path = config_path();
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() <= Self::MAX_BYTES => {}
            _ => return cfg,
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            return cfg;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((key, val)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let val = val.trim();
            match key {
                "mode" => {
                    cfg.mode = if val == "ptt" {
                        Mode::PushToTalk
                    } else {
                        Mode::Toggle
                    }
                }
                "hotkey" => {
                    if let Some(h) = Hotkey::from_config(val) {
                        cfg.hotkey = h;
                    }
                }
                "suppress" => cfg.suppress = val == "1",
                "all_devices" => cfg.all_devices = val == "1",
                "sound" => cfg.sound = val == "1",
                // Legacy key from version 2.0: overlay=0/1
                "overlay" => {
                    cfg.overlay_mode = if val == "1" {
                        OverlayMode::Always
                    } else {
                        OverlayMode::Off
                    }
                }
                "overlay_mode" => {
                    cfg.overlay_mode = match val {
                        "muted" => OverlayMode::WhenMuted,
                        "unmuted" => OverlayMode::WhenUnmuted,
                        "change" => OverlayMode::OnChange,
                        "off" => OverlayMode::Off,
                        _ => OverlayMode::Always,
                    }
                }
                "overlay_flash_ms" => {
                    cfg.overlay_flash_ms = val.parse().unwrap_or(1800).clamp(300, 10_000)
                }
                "overlay_locked" => cfg.overlay_locked = val == "1",
                "poll_ms" => {
                    let raw: u32 = val.parse().unwrap_or(0);
                    cfg.poll_ms = if raw == 0 { 0 } else { raw.clamp(250, 60_000) };
                }
                "overlay_x" => cfg.overlay_x = val.parse().unwrap_or(i32::MIN),
                "overlay_y" => cfg.overlay_y = val.parse().unwrap_or(i32::MIN),
                "overlay_size" => cfg.overlay_size = val.parse().unwrap_or(64).clamp(24, 256),
                "overlay_alpha" => cfg.overlay_alpha = val.parse().unwrap_or(210).clamp(40, 255),
                _ => {}
            }
        }
        cfg
    }

    pub fn save(&self) {
        let text = format!(
            "# MicMute configuration\n\
             mode={}\n\
             hotkey={}\n\
             suppress={}\n\
             all_devices={}\n\
             sound={}\n\
             overlay_mode={}\n\
             overlay_flash_ms={}\n\
             overlay_locked={}\n\
             poll_ms={}\n\
             overlay_x={}\n\
             overlay_y={}\n\
             overlay_size={}\n\
             overlay_alpha={}\n",
            if self.mode == Mode::PushToTalk {
                "ptt"
            } else {
                "toggle"
            },
            self.hotkey.to_config(),
            self.suppress as u8,
            self.all_devices as u8,
            self.sound as u8,
            match self.overlay_mode {
                OverlayMode::Always => "always",
                OverlayMode::WhenMuted => "muted",
                OverlayMode::WhenUnmuted => "unmuted",
                OverlayMode::OnChange => "change",
                OverlayMode::Off => "off",
            },
            self.overlay_flash_ms,
            self.overlay_locked as u8,
            self.poll_ms,
            self.overlay_x,
            self.overlay_y,
            self.overlay_size,
            self.overlay_alpha,
        );
        let _ = std::fs::create_dir_all(config_dir());
        let _ = std::fs::write(config_path(), text);
    }
}

// ---------------------------------------------------------------- Autostart

use windows::core::PCWSTR;
use windows::Win32::System::Registry::*;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "MicMute";

pub fn autostart_enabled() -> bool {
    unsafe {
        let sub = wide(RUN_KEY);
        let name = wide(RUN_VALUE);
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            None,
            KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return false;
        }
        let mut size = 0u32;
        let found = RegQueryValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            None,
            None,
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(key);
        found
    }
}

pub fn set_autostart(enable: bool) {
    unsafe {
        let sub = wide(RUN_KEY);
        let name = wide(RUN_VALUE);
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            None,
            KEY_WRITE,
            &mut key,
        )
        .is_err()
        {
            return;
        }
        if enable {
            let exe = std::env::current_exe().unwrap_or_default();
            let quoted = format!("\"{}\"", exe.to_string_lossy());
            let data = wide(&quoted);
            let bytes = std::slice::from_raw_parts(
                data.as_ptr() as *const u8,
                data.len() * std::mem::size_of::<u16>(),
            );
            let _ = RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
        }
        let _ = RegCloseKey(key);
    }
}
