#![windows_subsystem = "windows"]

//! MicMute: a lean tool for muting the microphone with a hotkey.

mod audio;
mod config;
mod glyph;
mod hooks;
mod hotkey;
mod icon;
mod overlay;
mod sound;
mod util;

use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering::Relaxed};

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use audio::Audio;
use config::{autostart_enabled, set_autostart, Config, Mode, OverlayMode};
use hooks::*;
use hotkey::Hotkey;
use overlay::Overlay;
use util::{wide, wide_into};

const CLASS_NAME: &str = "MicMuteMainWnd";
const TRAY_ID: u32 = 1;
const TIMER_FLASH: usize = 2;
const TIMER_CAPTURE: usize = 3;
const TIMER_TRAY_RETRY: usize = 4;
const TIMER_KEY: usize = 5;
const TIMER_TOPMOST: usize = 6;
const TIMER_POLL: usize = 7;
/// Key watchdog interval; runs only while the hotkey is held down.
const KEY_WATCH_MS: u32 = 500;
/// Infrequent z-order top-up, only while the overlay is visible.
const TOPMOST_MS: u32 = 5000;
/// How long "Change hotkey" waits for a keypress before giving up.
const CAPTURE_TIMEOUT_MS: u32 = 10_000;
const TRAY_RETRY_MAX: u32 = 10;
const VK_ESCAPE_CODE: u32 = 0x1B;

const ID_TOGGLE: usize = 1001;
const ID_MODE_TOGGLE: usize = 1002;
const ID_MODE_PTT: usize = 1003;
const ID_SET_HOTKEY: usize = 1004;
const ID_SUPPRESS: usize = 1005;
const ID_ALL_DEVICES: usize = 1006;
const ID_SOUND: usize = 1007;
const ID_OVL_LOCK: usize = 1009;
const ID_OVL_BIGGER: usize = 1010;
const ID_OVL_SMALLER: usize = 1011;
const ID_OVL_OPAQUE: usize = 1012;
const ID_OVL_TRANSPARENT: usize = 1013;
const ID_OVL_RESET: usize = 1014;
const ID_AUTOSTART: usize = 1015;
const ID_EXIT: usize = 1016;
const ID_OVL_MODE_ALWAYS: usize = 1017;
const ID_OVL_MODE_CHANGE: usize = 1018;
const ID_OVL_MODE_OFF: usize = 1019;
const ID_OVL_MODE_MUTED: usize = 1020;
const ID_OVL_MODE_UNMUTED: usize = 1021;

static APP: AtomicPtr<App> = AtomicPtr::new(std::ptr::null_mut());

/// Guard against re-entering the window procedure.
static IN_WND_PROC: AtomicBool = AtomicBool::new(false);

unsafe fn app<'a>() -> Option<&'a mut App> {
    let p = APP.load(Relaxed);
    if p.is_null() {
        None
    } else {
        Some(&mut *p)
    }
}

struct App {
    hwnd: HWND,
    cfg: Config,
    audio: Option<Audio>,
    overlay: Option<Overlay>,
    icon_on: HICON,
    icon_off: HICON,
    muted: bool,
    taskbar_created: u32,
    saved_mouse_hook: bool,
    tray_retries: u32,
}

// --------------------------------------------------------------- Entry point

fn main() {
    unsafe {
        // Take dynamically loaded DLLs from System32 only. The program
        // directory and the working directory drop out as search locations,
        // so a DLL planted there is no longer found.
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);

        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // Allow a single instance only.
        let mutex_name = wide("Local\\MicMute.{D40F70C8-8665-4918-82D2-EF54B7250F36}");
        let _mutex = CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr()));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let text = wide("MicMute is already running.");
            let caption = wide("MicMute");
            MessageBoxW(
                None,
                PCWSTR(text.as_ptr()),
                PCWSTR(caption.as_ptr()),
                MB_OK | MB_ICONINFORMATION,
            );
            return;
        }

        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let instance: HINSTANCE = module.into();

        let class = wide(CLASS_NAME);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let title = wide("MicMute");
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        ) else {
            return;
        };

        // Must come before Audio::new: the COM callbacks post their
        // notifications to this window.
        hooks::set_target(hwnd);

        let cfg = Config::load();
        if !util::config_path().exists() {
            cfg.save();
        }
        let icon_size = GetSystemMetrics(SM_CXSMICON).max(16);
        // If rendering fails, a stock icon beats none at all: a tray entry
        // without an icon is practically invisible.
        let fallback = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        let icon_on =
            icon::create_hicon(&glyph::render(icon_size, false, false, true)).unwrap_or(fallback);
        let icon_off =
            icon::create_hicon(&glyph::render(icon_size, true, false, true)).unwrap_or(fallback);

        let overlay = Overlay::create(instance);
        let taskbar_msg = {
            let name = wide("TaskbarCreated");
            RegisterWindowMessageW(PCWSTR(name.as_ptr()))
        };

        let mut state = App {
            hwnd,
            cfg,
            audio: Audio::new().ok(),
            overlay,
            icon_on,
            icon_off,
            muted: false,
            taskbar_created: taskbar_msg,
            saved_mouse_hook: false,
            tray_retries: 0,
        };
        state.muted = state
            .audio
            .as_ref()
            .and_then(|a| a.is_muted())
            .unwrap_or(false);

        let boxed = Box::into_raw(Box::new(state));
        APP.store(boxed, Relaxed);

        let state = &mut *boxed;
        state.push_hook_state();
        state.add_tray_icon();
        state.apply_overlay_settings();

        // Push-to-talk always starts muted.
        if state.cfg.mode == Mode::PushToTalk {
            state.set_muted(true, false);
        } else {
            state.refresh_ui();
        }

        if hooks::install_keyboard().is_none() {
            state.balloon(
                "MicMute",
                "The keyboard hook could not be installed. \
                 Hotkeys will not work.",
            );
        }
        if state.audio.is_none() {
            state.balloon(
                "MicMute",
                "No access to the audio devices. The microphone cannot be switched.",
            );
        }

        // Reports every focus change so the overlay can return to the very
        // top afterwards; otherwise a clicked taskbar covers it.
        let _ = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );

        // Only when explicitly configured: additional polling as a fallback
        // in case the event notifications never arrive.
        if state.cfg.poll_ms > 0 {
            let interval = state.cfg.poll_ms;
            if SetCoalescableTimer(Some(hwnd), TIMER_POLL, interval, None, interval / 2) == 0 {
                SetTimer(Some(hwnd), TIMER_POLL, interval, None);
            }
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// --------------------------------------------------------------------- State

impl App {
    /// Mirrors the configuration into the atomics the hooks read.
    fn push_hook_state(&mut self) {
        HK_VK.store(self.cfg.hotkey.vk, Relaxed);
        HK_MODS.store(self.cfg.hotkey.mods, Relaxed);
        PTT_MODE.store(self.cfg.mode == Mode::PushToTalk, Relaxed);
        SUPPRESS.store(self.cfg.suppress, Relaxed);
        let needs_mouse = self.cfg.hotkey.is_mouse();
        self.saved_mouse_hook = needs_mouse;
        hooks::set_mouse_hook(needs_mouse || CAPTURING.load(Relaxed));
    }

    fn set_muted(&mut self, muted: bool, feedback: bool) {
        let all_devices = self.cfg.all_devices;
        if let Some(audio) = self.audio.as_mut() {
            audio.set_muted(all_devices, muted);
        }
        let changed = self.muted != muted;
        self.muted = muted;
        if feedback && changed && self.cfg.sound {
            sound::play(muted);
        }
        self.refresh_ui();
        if changed {
            self.flash_overlay();
        }
    }

    /// Whether the overlay should be visible for this mode and state.
    /// `None` means time driven, which `flash_overlay` takes care of.
    fn overlay_visible_for_state(&self) -> Option<bool> {
        match self.cfg.overlay_mode {
            OverlayMode::Always => Some(true),
            OverlayMode::WhenMuted => Some(self.muted),
            OverlayMode::WhenUnmuted => Some(!self.muted),
            OverlayMode::Off => Some(false),
            OverlayMode::OnChange => None,
        }
    }

    /// Keeps the z-order timer running only while the overlay is actually
    /// visible. With the overlay off or hidden, no recurring timer runs in the
    /// program at all.
    fn update_topmost_timer(&self) {
        unsafe {
            let visible = self
                .overlay
                .as_ref()
                .map(|ov| IsWindowVisible(ov.hwnd).as_bool())
                .unwrap_or(false);
            if visible {
                if SetCoalescableTimer(
                    Some(self.hwnd),
                    TIMER_TOPMOST,
                    TOPMOST_MS,
                    None,
                    TOPMOST_MS / 2,
                ) == 0
                {
                    SetTimer(Some(self.hwnd), TIMER_TOPMOST, TOPMOST_MS, None);
                }
            } else {
                let _ = KillTimer(Some(self.hwnd), TIMER_TOPMOST);
            }
        }
    }

    /// Starts watching the held key.
    ///
    /// If the release event goes missing (focus change, locked screen),
    /// push-to-talk would otherwise leave the microphone open, and in toggle
    /// mode the next keypress would do nothing.
    fn start_key_watchdog(&self) {
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_KEY, KEY_WATCH_MS, None);
        }
    }

    fn watch_hotkey(&mut self) {
        if !hooks::hotkey_down() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_KEY);
            }
            return;
        }
        if hooks::hotkey_stuck() {
            hooks::clear_hotkey_down();
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_KEY);
            }
            if self.cfg.mode == Mode::PushToTalk && !self.muted {
                self.set_muted(true, false);
            }
        }
    }

    /// Briefly shows the overlay while in `OnChange` mode.
    fn flash_overlay(&mut self) {
        if self.cfg.overlay_mode != OverlayMode::OnChange {
            return;
        }
        unsafe {
            if let Some(ov) = &self.overlay {
                ov.set_visible(true);
            }
            let _ = KillTimer(Some(self.hwnd), TIMER_FLASH);
            SetTimer(
                Some(self.hwnd),
                TIMER_FLASH,
                self.cfg.overlay_flash_ms,
                None,
            );
        }
        self.update_topmost_timer();
    }

    /// Picks up changes made elsewhere (Windows settings, a headset button,
    /// other programs).
    fn sync_from_system(&mut self) {
        let mut current = self.audio.as_ref().and_then(|a| a.is_muted());
        if current.is_none() {
            // Endpoint no longer valid: resolve it once more.
            if let Some(audio) = self.audio.as_mut() {
                audio.bind_default();
            }
            current = self.audio.as_ref().and_then(|a| a.is_muted());
        }
        let Some(current) = current else {
            return;
        };
        if current != self.muted {
            self.muted = current;
            self.refresh_ui();
            self.flash_overlay();
        }
    }

    fn refresh_ui(&mut self) {
        unsafe {
            let mut nid = self.tray_base();
            nid.uFlags = NIF_ICON | NIF_TIP;
            nid.hIcon = if self.muted {
                self.icon_off
            } else {
                self.icon_on
            };
            let status = if self.muted { "muted" } else { "live" };
            let mode = if self.cfg.mode == Mode::PushToTalk {
                "Push-to-talk"
            } else {
                "Toggle"
            };
            let tip = format!(
                "MicMute \u{2014} microphone {status}\n{mode}: {}",
                self.cfg.hotkey.display()
            );
            wide_into(&mut nid.szTip, &tip);
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);

            if self.cfg.overlay_mode != OverlayMode::Off {
                if let Some(ov) = &self.overlay {
                    let (x, y) = self.overlay_origin();
                    ov.redraw(
                        self.muted,
                        x,
                        y,
                        self.cfg.overlay_size,
                        self.cfg.overlay_alpha as u8,
                    );
                }
            }

            if let Some(visible) = self.overlay_visible_for_state() {
                if let Some(ov) = &self.overlay {
                    ov.set_visible(visible);
                }
            }
        }
        self.update_topmost_timer();
    }

    fn overlay_origin(&self) -> (i32, i32) {
        let stored = self.cfg.overlay_x != i32::MIN && self.cfg.overlay_y != i32::MIN;
        unsafe {
            let (x, y) = if stored {
                (self.cfg.overlay_x, self.cfg.overlay_y)
            } else {
                let mut work = RECT::default();
                let _ = SystemParametersInfoW(
                    SPI_GETWORKAREA,
                    0,
                    Some(&mut work as *mut _ as *mut _),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                );
                (work.right - self.cfg.overlay_size - 24, work.top + 24)
            };
            clamp_to_screen(x, y, self.cfg.overlay_size)
        }
    }

    fn apply_overlay_settings(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_FLASH);
            if let Some(ov) = &self.overlay {
                ov.set_locked(self.cfg.overlay_locked);
                // In the time-driven mode hide it for now; the next state
                // change will flash it back up.
                if self.cfg.overlay_mode == OverlayMode::OnChange {
                    ov.set_visible(false);
                }
            }
        }
        self.refresh_ui();
    }

    // ------------------------------------------------------------- Tray icon

    fn tray_base(&self) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            ..Default::default()
        };
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        nid
    }

    /// Registers the tray icon.
    ///
    /// On autostart the program may launch before Explorer is ready; NIM_ADD
    /// then fails and is retried shortly afterwards.
    fn add_tray_icon(&mut self) {
        unsafe {
            let mut nid = self.tray_base();
            nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            nid.uCallbackMessage = MSG_TRAY;
            nid.hIcon = if self.muted {
                self.icon_off
            } else {
                self.icon_on
            };
            wide_into(&mut nid.szTip, "MicMute");

            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
                self.tray_retries = 0;
                let _ = KillTimer(Some(self.hwnd), TIMER_TRAY_RETRY);
            } else if self.tray_retries < TRAY_RETRY_MAX {
                self.tray_retries += 1;
                SetTimer(Some(self.hwnd), TIMER_TRAY_RETRY, 1000, None);
            }
        }
    }

    fn balloon(&self, title: &str, text: &str) {
        unsafe {
            let mut nid = self.tray_base();
            nid.uFlags = NIF_INFO;
            wide_into(&mut nid.szInfoTitle, title);
            wide_into(&mut nid.szInfo, text);
            nid.dwInfoFlags = NIIF_INFO;
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    // ------------------------------------------------------------------ Menu

    fn show_menu(&mut self) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let Ok(ovl_menu) = CreatePopupMenu() else {
                let _ = DestroyMenu(menu);
                return;
            };

            // The text buffers must stay alive until TrackPopupMenu returns.
            let mut keep: Vec<Vec<u16>> = Vec::new();
            let check = |on: bool| {
                if on {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING | MF_UNCHECKED
                }
            };

            let mut items: Vec<(HMENU, MENU_ITEM_FLAGS, usize, String)> = Vec::new();
            items.push((
                menu,
                MF_STRING,
                ID_TOGGLE,
                if self.muted {
                    "Unmute microphone"
                } else {
                    "Mute microphone"
                }
                .to_string(),
            ));
            items.push((menu, MF_SEPARATOR, 0, String::new()));
            items.push((
                menu,
                check(self.cfg.mode == Mode::Toggle),
                ID_MODE_TOGGLE,
                "Mode: Toggle".into(),
            ));
            items.push((
                menu,
                check(self.cfg.mode == Mode::PushToTalk),
                ID_MODE_PTT,
                "Mode: Push-to-talk".into(),
            ));
            items.push((
                menu,
                MF_STRING,
                ID_SET_HOTKEY,
                format!("Change hotkey \u{2026}\t{}", self.cfg.hotkey.display()),
            ));
            items.push((
                menu,
                check(self.cfg.suppress),
                ID_SUPPRESS,
                "Swallow the key".into(),
            ));
            items.push((
                menu,
                check(self.cfg.all_devices),
                ID_ALL_DEVICES,
                "Switch all microphones".into(),
            ));
            items.push((menu, MF_SEPARATOR, 0, String::new()));
            items.push((
                menu,
                check(self.cfg.sound),
                ID_SOUND,
                "Notification tone".into(),
            ));

            items.push((
                ovl_menu,
                check(self.cfg.overlay_mode == OverlayMode::Always),
                ID_OVL_MODE_ALWAYS,
                "Always show".into(),
            ));
            items.push((
                ovl_menu,
                check(self.cfg.overlay_mode == OverlayMode::WhenMuted),
                ID_OVL_MODE_MUTED,
                "Only while muted".into(),
            ));
            items.push((
                ovl_menu,
                check(self.cfg.overlay_mode == OverlayMode::WhenUnmuted),
                ID_OVL_MODE_UNMUTED,
                "Only while live".into(),
            ));
            items.push((
                ovl_menu,
                check(self.cfg.overlay_mode == OverlayMode::OnChange),
                ID_OVL_MODE_CHANGE,
                "Only when switching".into(),
            ));
            items.push((
                ovl_menu,
                check(self.cfg.overlay_mode == OverlayMode::Off),
                ID_OVL_MODE_OFF,
                "Off".into(),
            ));
            items.push((ovl_menu, MF_SEPARATOR, 0, String::new()));
            items.push((
                ovl_menu,
                check(self.cfg.overlay_locked),
                ID_OVL_LOCK,
                "Lock position".into(),
            ));
            items.push((ovl_menu, MF_STRING, ID_OVL_BIGGER, "Larger".into()));
            items.push((ovl_menu, MF_STRING, ID_OVL_SMALLER, "Smaller".into()));
            items.push((ovl_menu, MF_STRING, ID_OVL_OPAQUE, "More opaque".into()));
            items.push((
                ovl_menu,
                MF_STRING,
                ID_OVL_TRANSPARENT,
                "More transparent".into(),
            ));
            items.push((ovl_menu, MF_STRING, ID_OVL_RESET, "Reset position".into()));

            for (target, flags, id, text) in &items {
                let w = wide(text);
                let _ = AppendMenuW(*target, *flags, *id, PCWSTR(w.as_ptr()));
                keep.push(w);
            }

            let sub = wide("Overlay");
            let _ = AppendMenuW(menu, MF_POPUP, ovl_menu.0 as usize, PCWSTR(sub.as_ptr()));
            keep.push(sub);

            let tail: Vec<(MENU_ITEM_FLAGS, usize, String)> = vec![
                (MF_SEPARATOR, 0, String::new()),
                (
                    check(autostart_enabled()),
                    ID_AUTOSTART,
                    "Start with Windows".into(),
                ),
                (MF_SEPARATOR, 0, String::new()),
                (MF_STRING, ID_EXIT, "Exit".into()),
            ];
            for (flags, id, text) in &tail {
                let w = wide(text);
                let _ = AppendMenuW(menu, *flags, *id, PCWSTR(w.as_ptr()));
                keep.push(w);
            }

            let _ = SetMenuDefaultItem(menu, ID_TOGGLE as u32, 0);

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            // TPM_RETURNCMD hands back the selection as a return value
            // instead of posting WM_COMMAND into the still-running menu loop.
            // The window procedure is therefore not re-entered here and the
            // state is modified from one place only.
            let choice = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RIGHTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                None,
                self.hwnd,
                None,
            );
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            drop(keep);

            if choice.0 != 0 {
                self.on_command(choice.0 as usize);
            }
        }
    }

    fn on_command(&mut self, id: usize) {
        match id {
            ID_TOGGLE => {
                let target = !self.muted;
                self.set_muted(target, true);
            }
            ID_MODE_TOGGLE => {
                self.cfg.mode = Mode::Toggle;
                self.push_hook_state();
                self.cfg.save();
                self.refresh_ui();
            }
            ID_MODE_PTT => {
                self.cfg.mode = Mode::PushToTalk;
                self.push_hook_state();
                self.cfg.save();
                self.set_muted(true, false);
            }
            ID_SET_HOTKEY => {
                CAPTURING.store(true, Relaxed);
                hooks::set_mouse_hook(true);
                unsafe {
                    // Without a time limit the capture would stay open and
                    // eventually swallow some unrelated keypress.
                    SetTimer(Some(self.hwnd), TIMER_CAPTURE, CAPTURE_TIMEOUT_MS, None);
                }
                self.balloon(
                    "Change hotkey",
                    "Now press the key or mouse button you want.\nEsc cancels.",
                );
            }
            ID_SUPPRESS => {
                self.cfg.suppress = !self.cfg.suppress;
                self.push_hook_state();
                self.cfg.save();
            }
            ID_ALL_DEVICES => {
                self.cfg.all_devices = !self.cfg.all_devices;
                self.cfg.save();
                let current = self.muted;
                self.set_muted(current, false);
            }
            ID_SOUND => {
                self.cfg.sound = !self.cfg.sound;
                self.cfg.save();
            }
            ID_OVL_MODE_ALWAYS | ID_OVL_MODE_MUTED | ID_OVL_MODE_UNMUTED | ID_OVL_MODE_CHANGE
            | ID_OVL_MODE_OFF => {
                self.cfg.overlay_mode = match id {
                    ID_OVL_MODE_ALWAYS => OverlayMode::Always,
                    ID_OVL_MODE_MUTED => OverlayMode::WhenMuted,
                    ID_OVL_MODE_UNMUTED => OverlayMode::WhenUnmuted,
                    ID_OVL_MODE_CHANGE => OverlayMode::OnChange,
                    _ => OverlayMode::Off,
                };
                self.cfg.save();
                self.apply_overlay_settings();
            }
            ID_OVL_LOCK => {
                self.cfg.overlay_locked = !self.cfg.overlay_locked;
                self.cfg.save();
                self.apply_overlay_settings();
            }
            ID_OVL_BIGGER | ID_OVL_SMALLER => {
                let delta = if id == ID_OVL_BIGGER { 12 } else { -12 };
                self.cfg.overlay_size = (self.cfg.overlay_size + delta).clamp(24, 256);
                self.cfg.save();
                self.refresh_ui();
            }
            ID_OVL_OPAQUE | ID_OVL_TRANSPARENT => {
                let delta: i32 = if id == ID_OVL_OPAQUE { 25 } else { -25 };
                self.cfg.overlay_alpha =
                    (self.cfg.overlay_alpha as i32 + delta).clamp(40, 255) as u32;
                self.cfg.save();
                self.refresh_ui();
            }
            ID_OVL_RESET => {
                self.cfg.overlay_x = i32::MIN;
                self.cfg.overlay_y = i32::MIN;
                self.cfg.overlay_size = 64;
                self.cfg.overlay_alpha = 210;
                self.cfg.save();
                self.refresh_ui();
            }
            ID_AUTOSTART => set_autostart(!autostart_enabled()),
            ID_EXIT => unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            _ => {}
        }
    }

    fn on_captured(&mut self, vk: u32, mods: u32) {
        CAPTURING.store(false, Relaxed);
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_CAPTURE);
        }
        if vk == VK_ESCAPE_CODE {
            hooks::set_mouse_hook(self.saved_mouse_hook);
            self.balloon("Change hotkey", "Cancelled.");
            return;
        }
        self.cfg.hotkey = Hotkey { vk, mods };
        self.cfg.save();
        self.push_hook_state();
        let name = self.cfg.hotkey.display();
        let mut text = format!("New hotkey: {name}");
        if is_bare_typing_key(vk, mods) {
            text.push_str(
                "\n\nNote: a key without a modifier will also switch while \
                 you are simply typing.",
            );
        }
        self.balloon("Hotkey changed", &text);
        self.refresh_ui();
    }

    /// Aborts a hotkey capture that is still running.
    fn cancel_capture(&mut self) {
        if !CAPTURING.swap(false, Relaxed) {
            return;
        }
        hooks::set_mouse_hook(self.saved_mouse_hook);
        self.balloon("Change hotkey", "Timed out, hotkey unchanged.");
    }

    fn cleanup(&mut self) {
        // Unregister the COM callbacks first, otherwise the audio system
        // keeps references to objects that are about to disappear.
        if let Some(audio) = self.audio.as_mut() {
            audio.shutdown();
        }
        unsafe {
            let nid = self.tray_base();
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            hooks::set_mouse_hook(false);
            // Only free icons we created ourselves; a borrowed system icon
            // must not be destroyed.
            let shared = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
            for icon in [self.icon_on, self.icon_off] {
                if !icon.is_invalid() && icon != shared {
                    let _ = DestroyIcon(icon);
                }
            }
        }
    }
}

// -------------------------------------------------------------------- Helpers

/// Keeps the overlay position within the visible area across all monitors.
///
/// A stored position can point nowhere after a monitor is unplugged, leaving
/// the overlay invisible and impossible to retrieve.
unsafe fn clamp_to_screen(x: i32, y: i32, size: i32) -> (i32, i32) {
    let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    if vw <= 0 || vh <= 0 {
        return (x, y);
    }
    // At least this much of the glyph has to stay on screen.
    let margin = (size / 3).max(16);
    (
        x.clamp(vx - size + margin, vx + vw - margin),
        y.clamp(vy - size + margin, vy + vh - margin),
    )
}

/// A key that, without a modifier, also occurs during ordinary typing.
fn is_bare_typing_key(vk: u32, mods: u32) -> bool {
    mods == 0
        && matches!(vk,
            0x20                    // space
            | 0x30..=0x39           // 0-9
            | 0x41..=0x5A           // A-Z
            | 0xBA..=0xC0           // OEM characters
            | 0xDB..=0xDF)
}

// ------------------------------------------------------------ Window procedure

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Modal loops such as the context menu's keep pumping messages. Without
    // this guard the window procedure could be re-entered while it is already
    // modifying program state, giving two concurrent mutable accesses to the
    // same data.
    if IN_WND_PROC.swap(true, Relaxed) {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let result = dispatch(hwnd, msg, wp, lp);
    IN_WND_PROC.store(false, Relaxed);
    result
}

unsafe fn dispatch(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(state) = app() {
        if state.taskbar_created != 0 && msg == state.taskbar_created {
            state.add_tray_icon();
            state.refresh_ui();
            return LRESULT(0);
        }

        match msg {
            MSG_TRAY => {
                match (lp.0 as u32) & 0xFFFF {
                    WM_LBUTTONUP => {
                        let target = !state.muted;
                        state.set_muted(target, true);
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => state.show_menu(),
                    _ => {}
                }
                return LRESULT(0);
            }
            MSG_MENU => {
                state.show_menu();
                return LRESULT(0);
            }
            MSG_AUDIO_CHANGED => {
                state.sync_from_system();
                return LRESULT(0);
            }
            MSG_AUDIO_DEVICE => {
                // Default device changed, or a device arrived or left:
                // rebind the volume control and re-read the state.
                if let Some(audio) = state.audio.as_mut() {
                    audio.bind_default();
                }
                state.sync_from_system();
                return LRESULT(0);
            }
            MSG_TOPMOST => {
                if let Some(ov) = &state.overlay {
                    if IsWindowVisible(ov.hwnd).as_bool() {
                        ov.bring_to_top();
                    }
                }
                return LRESULT(0);
            }
            MSG_TOGGLE => {
                let target = !state.muted;
                state.set_muted(target, true);
                state.start_key_watchdog();
                return LRESULT(0);
            }
            MSG_PTT_DOWN => {
                state.set_muted(false, true);
                state.start_key_watchdog();
                return LRESULT(0);
            }
            MSG_PTT_UP => {
                let _ = KillTimer(Some(hwnd), TIMER_KEY);
                state.set_muted(true, true);
                return LRESULT(0);
            }
            MSG_CAPTURED => {
                state.on_captured(wp.0 as u32, lp.0 as u32);
                return LRESULT(0);
            }
            MSG_OVERLAY_MOVED => {
                if let Some(ov) = &state.overlay {
                    let (x, y) = ov.position();
                    state.cfg.overlay_x = x;
                    state.cfg.overlay_y = y;
                    state.cfg.save();
                }
                return LRESULT(0);
            }
            WM_COMMAND => {
                state.on_command(wp.0 & 0xFFFF);
                return LRESULT(0);
            }
            WM_TIMER => {
                match wp.0 {
                    TIMER_CAPTURE => {
                        let _ = KillTimer(Some(hwnd), TIMER_CAPTURE);
                        state.cancel_capture();
                    }
                    TIMER_TRAY_RETRY => {
                        let _ = KillTimer(Some(hwnd), TIMER_TRAY_RETRY);
                        state.add_tray_icon();
                        state.refresh_ui();
                    }
                    TIMER_FLASH => {
                        let _ = KillTimer(Some(hwnd), TIMER_FLASH);
                        if state.cfg.overlay_mode == OverlayMode::OnChange {
                            if let Some(ov) = &state.overlay {
                                ov.set_visible(false);
                            }
                        }
                        state.update_topmost_timer();
                    }
                    TIMER_KEY => state.watch_hotkey(),
                    TIMER_POLL => state.sync_from_system(),
                    TIMER_TOPMOST => {
                        if let Some(ov) = &state.overlay {
                            if IsWindowVisible(ov.hwnd).as_bool() {
                                ov.bring_to_top();
                            } else {
                                state.update_topmost_timer();
                            }
                        }
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            WM_DESTROY => {
                state.cleanup();
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Invoked on every focus change in the system.
unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    hooks::post_to_main(MSG_TOPMOST, 0, 0);
}
