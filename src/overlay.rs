//! Freely placeable overlay showing the current microphone state.
//!
//! Implemented as a layered window with true per-pixel transparency via
//! UpdateLayeredWindow: no WM_PAINT, no colour key, no fringing.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::glyph;
use crate::hooks::{MSG_MENU, MSG_OVERLAY_MOVED};
use crate::icon;
use crate::util::wide;

const CLASS_NAME: &str = "MicMuteOverlayWnd";

pub struct Overlay {
    pub hwnd: HWND,
}

impl Overlay {
    pub unsafe fn create(instance: windows::Win32::Foundation::HINSTANCE) -> Option<Overlay> {
        let class = wide(CLASS_NAME);
        let empty = wide("");

        let wc = WNDCLASSW {
            lpfnWndProc: Some(overlay_proc),
            hInstance: instance,
            lpszClassName: PCWSTR(class.as_ptr()),
            hCursor: LoadCursorW(None, IDC_SIZEALL).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class.as_ptr()),
            PCWSTR(empty.as_ptr()),
            WS_POPUP,
            0,
            0,
            64,
            64,
            None,
            None,
            Some(instance),
            None,
        )
        .ok()?;

        Some(Overlay { hwnd })
    }

    /// Locked means click-through, so the overlay stops getting in the way.
    pub unsafe fn set_locked(&self, locked: bool) {
        let mut ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
        if locked {
            ex |= WS_EX_TRANSPARENT.0;
        } else {
            ex &= !WS_EX_TRANSPARENT.0;
        }
        SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex as isize);
    }

    pub unsafe fn set_visible(&self, visible: bool) {
        let _ = ShowWindow(self.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        if visible {
            self.bring_to_top();
        }
    }

    /// Push back to the very top.
    ///
    /// WS_EX_TOPMOST alone is not enough: the taskbar is topmost as well, and
    /// whoever was raised last wins. Clicking the taskbar therefore puts it
    /// above the overlay, so the z-order is reasserted on every focus change.
    pub unsafe fn bring_to_top(&self) {
        let _ = SetWindowPos(
            self.hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }

    pub unsafe fn position(&self) -> (i32, i32) {
        let mut rc = RECT::default();
        let _ = GetWindowRect(self.hwnd, &mut rc);
        (rc.left, rc.top)
    }

    /// Draws the glyph and sets position and size in the same call.
    pub unsafe fn redraw(&self, muted: bool, x: i32, y: i32, size: i32, alpha: u8) {
        let image = glyph::render(size, muted, true, false);
        let pixels = image.premultiplied();

        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        if let Some(bitmap) = icon::create_dib(size, size, &pixels) {
            let old = SelectObject(mem, bitmap.into());

            let dst = POINT { x, y };
            let dim = SIZE { cx: size, cy: size };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            let _ = UpdateLayeredWindow(
                self.hwnd,
                Some(screen),
                Some(&dst),
                Some(&dim),
                Some(mem),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );

            SelectObject(mem, old);
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
}

unsafe extern "system" fn overlay_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // Dragging with the left mouse button as long as it is unlocked.
        WM_NCHITTEST => LRESULT(HTCAPTION as isize),
        WM_EXITSIZEMOVE => {
            crate::hooks::post_to_main(MSG_OVERLAY_MOVED, 0, 0);
            LRESULT(0)
        }
        // Because WM_NCHITTEST returns HTCAPTION, clicks arrive as
        // non-client messages. Catch both variants.
        WM_RBUTTONUP | WM_NCRBUTTONUP => {
            crate::hooks::post_to_main(MSG_MENU, 0, 0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
