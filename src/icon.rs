//! Windows side of the glyph rasteriser: DIB creation and HICON.

use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

use crate::glyph::Image;

/// Creates a top-down 32-bit DIB and copies the pixels into it.
pub unsafe fn create_dib(w: i32, h: i32, pixels: &[u32]) -> Option<HBITMAP> {
    // The copy below writes exactly w*h values; a mismatched length would
    // overflow the buffer.
    if w <= 0 || h <= 0 || pixels.len() != (w as usize) * (h as usize) {
        return None;
    }
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h; // negative = top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB.0;

    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let hbm = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
    if bits.is_null() {
        let _ = DeleteObject(hbm.into());
        return None;
    }
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
    Some(hbm)
}

/// Builds an HICON from a rendered image.
pub unsafe fn create_hicon(img: &Image) -> Option<HICON> {
    let color = create_dib(img.w, img.h, &img.px)?;

    // 1-bit mask, all zeroes: the colour bitmap's alpha channel decides.
    let stride = ((img.w + 31) / 32) * 4;
    let zeros = vec![0u8; (stride * img.h) as usize];
    let mask = CreateBitmap(img.w, img.h, 1, 1, Some(zeros.as_ptr() as *const _));

    let info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    let icon = CreateIconIndirect(&info).ok();

    let _ = DeleteObject(color.into());
    let _ = DeleteObject(mask.into());
    icon
}
