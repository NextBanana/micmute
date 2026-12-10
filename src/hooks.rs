//! Global keyboard and mouse hooks.
//!
//! The hook callbacks work purely on atomics and post messages to the main
//! window. They touch no shared state and take no locks, so the message
//! pumping done by TrackPopupMenu cannot deadlock against them.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hotkey::{
    MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN, VK_MOUSE_MIDDLE, VK_MOUSE_X1, VK_MOUSE_X2,
};

pub const MSG_TOGGLE: u32 = WM_APP + 1;
pub const MSG_PTT_DOWN: u32 = WM_APP + 2;
pub const MSG_PTT_UP: u32 = WM_APP + 3;
pub const MSG_CAPTURED: u32 = WM_APP + 4;
pub const MSG_TRAY: u32 = WM_APP + 5;
pub const MSG_MENU: u32 = WM_APP + 6;
pub const MSG_OVERLAY_MOVED: u32 = WM_APP + 7;
pub const MSG_TOPMOST: u32 = WM_APP + 8;
pub const MSG_AUDIO_CHANGED: u32 = WM_APP + 9;
pub const MSG_AUDIO_DEVICE: u32 = WM_APP + 10;

pub static HK_VK: AtomicU32 = AtomicU32::new(0);
pub static HK_MODS: AtomicU32 = AtomicU32::new(0);
pub static PTT_MODE: AtomicBool = AtomicBool::new(false);
pub static SUPPRESS: AtomicBool = AtomicBool::new(false);
pub static CAPTURING: AtomicBool = AtomicBool::new(false);

static HK_DOWN: AtomicBool = AtomicBool::new(false);
static SWALLOWED: AtomicBool = AtomicBool::new(false);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static MOUSE_HOOK: AtomicIsize = AtomicIsize::new(0);

pub fn set_target(hwnd: HWND) {
    TARGET.store(hwnd.0 as isize, Relaxed);
}

pub fn post_to_main(msg: u32, w: usize, l: isize) {
    post(msg, w, l);
}

fn post(msg: u32, w: usize, l: isize) {
    let t = TARGET.load(Relaxed);
    if t != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(t as *mut _)), msg, WPARAM(w), LPARAM(l));
        }
    }
}

fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0xA0..=0xA5 | 0x5B | 0x5C)
}

fn current_mods() -> u32 {
    unsafe {
        let held = |vk: VIRTUAL_KEY| (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0;
        let mut m = 0;
        if held(VK_CONTROL) {
            m |= MOD_CTRL;
        }
        if held(VK_MENU) {
            m |= MOD_ALT;
        }
        if held(VK_SHIFT) {
            m |= MOD_SHIFT;
        }
        if held(VK_LWIN) || held(VK_RWIN) {
            m |= MOD_WIN;
        }
        m
    }
}

/// Returns whether the event should be swallowed.
fn handle(vk: u32, down: bool, up: bool) -> bool {
    if CAPTURING.load(Relaxed) {
        if down && !is_modifier(vk) {
            post(MSG_CAPTURED, vk as usize, current_mods() as isize);
            return true;
        }
        // Pass modifiers through so combinations can be captured.
        return false;
    }

    let target_vk = HK_VK.load(Relaxed);
    if target_vk == 0 || vk != target_vk {
        return false;
    }

    if down {
        // Only check modifiers on press. On release the modifier may already
        // be gone, otherwise push-to-talk would get stuck.
        let need = HK_MODS.load(Relaxed);
        if need != 0 && current_mods() != need {
            return false;
        }
        if !HK_DOWN.swap(true, Relaxed) {
            if PTT_MODE.load(Relaxed) {
                post(MSG_PTT_DOWN, 0, 0);
            } else {
                post(MSG_TOGGLE, 0, 0);
            }
        }
        let swallow = SUPPRESS.load(Relaxed);
        SWALLOWED.store(swallow, Relaxed);
        swallow
    } else if up {
        if HK_DOWN.swap(false, Relaxed) {
            if PTT_MODE.load(Relaxed) {
                post(MSG_PTT_UP, 0, 0);
            }
            return SWALLOWED.swap(false, Relaxed);
        }
        false
    } else {
        false
    }
}

/// Reports that the key is no longer physically held, which happens when the
/// release event went missing (focus change, locked screen).
pub fn hotkey_stuck() -> bool {
    if !HK_DOWN.load(Relaxed) {
        return false;
    }
    let vk = HK_VK.load(Relaxed);
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) == 0 }
}

/// Whether the hooks currently consider the hotkey to be held down.
pub fn hotkey_down() -> bool {
    HK_DOWN.load(Relaxed)
}

pub fn clear_hotkey_down() {
    HK_DOWN.store(false, Relaxed);
    SWALLOWED.store(false, Relaxed);
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        if (down || up) && handle(kb.vkCode, down, up) {
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        let hit = match msg {
            WM_MBUTTONDOWN => Some((VK_MOUSE_MIDDLE, true, false)),
            WM_MBUTTONUP => Some((VK_MOUSE_MIDDLE, false, true)),
            WM_XBUTTONDOWN | WM_XBUTTONUP => {
                let vk = if (ms.mouseData >> 16) as u16 == 1 {
                    VK_MOUSE_X1
                } else {
                    VK_MOUSE_X2
                };
                Some((vk, msg == WM_XBUTTONDOWN, msg == WM_XBUTTONUP))
            }
            _ => None,
        };
        if let Some((vk, down, up)) = hit {
            if handle(vk, down, up) {
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

pub fn install_keyboard() -> Option<HHOOK> {
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(module.into()), 0).ok()
    }
}

/// The mouse hook only runs when a mouse button is actually bound or while a
/// key is being captured. A global mouse hook otherwise sees every single
/// mouse movement.
pub fn set_mouse_hook(active: bool) {
    unsafe {
        let current = MOUSE_HOOK.load(Relaxed);
        if active && current == 0 {
            if let Ok(module) = GetModuleHandleW(None) {
                if let Ok(h) =
                    SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(module.into()), 0)
                {
                    MOUSE_HOOK.store(h.0 as isize, Relaxed);
                }
            }
        } else if !active && current != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(current as *mut _));
            MOUSE_HOOK.store(0, Relaxed);
        }
    }
}
