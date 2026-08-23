//! Small helpers for UTF-16 strings and paths.

use std::path::PathBuf;

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{SHGetKnownFolderPath, FOLDERID_RoamingAppData, KF_FLAG_DEFAULT};

/// Converts a Rust string into a null-terminated UTF-16 buffer.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Writes a string into a fixed-size field (tooltip, balloon text).
///
/// Truncates when the space runs out without leaving half a surrogate pair
/// behind, which would produce an invalid UTF-16 sequence.
pub fn wide_into(dst: &mut [u16], s: &str) {
    if dst.is_empty() {
        return;
    }
    let capacity = dst.len() - 1;
    let mut written = 0;
    for unit in s.encode_utf16() {
        if written >= capacity {
            break;
        }
        dst[written] = unit;
        written += 1;
    }
    if written > 0 && (0xD800..0xDC00).contains(&dst[written - 1]) {
        written -= 1; // drop a severed high surrogate
    }
    dst[written] = 0;
}

/// Directory holding the configuration.
///
/// Asks Windows for the roaming profile instead of trusting %APPDATA%. Only
/// if both fail does it fall back to the temp directory, never to the current
/// working directory, which can be anywhere depending on how the program was
/// started.
pub fn config_dir() -> PathBuf {
    if let Some(roaming) = known_folder_roaming() {
        return roaming.join("MicMute");
    }
    match std::env::var("APPDATA") {
        Ok(v) if !v.is_empty() => PathBuf::from(v).join("MicMute"),
        _ => std::env::temp_dir().join("MicMute"),
    }
}

fn known_folder_roaming() -> Option<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_RoamingAppData, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const core::ffi::c_void));
        let text = text?;
        (!text.is_empty()).then(|| PathBuf::from(text))
    }
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.ini")
}
