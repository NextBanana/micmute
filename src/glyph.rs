//! Pure software rasteriser for the microphone glyph. No Windows dependency,
//! so it can be tested in isolation and checked on other platforms.

/// Image with straight (non-premultiplied) alpha, laid out as 0xAARRGGBB.
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

const COLOR_ON: (f32, f32, f32) = (0.235, 0.784, 0.431);
const COLOR_OFF: (f32, f32, f32) = (0.898, 0.294, 0.294);
const COLOR_OUTLINE: (f32, f32, f32) = (0.063, 0.078, 0.094);

fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (pax, pay) = (px - ax, py - ay);
    let (bax, bay) = (bx - ax, by - ay);
    let denom = bax * bax + bay * bay;
    let h = if denom > 0.0 { ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0) } else { 0.0 };
    let (dx, dy) = (pax - bax * h, pay - bay * h);
    (dx * dx + dy * dy).sqrt()
}

fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let ax = qx.max(0.0);
    let ay = qy.max(0.0);
    (ax * ax + ay * ay).sqrt() + qx.max(qy).min(0.0) - r
}

/// Signed distance to the microphone glyph within the unit square 0..1.
fn mic_sdf(px: f32, py: f32, muted: bool, min_r: f32) -> f32 {
    let body = sd_segment(px, py, 0.5, 0.245, 0.5, 0.455) - 0.115f32.max(min_r);

    let dx = px - 0.5;
    let dy = py - 0.435;
    let ring = ((dx * dx + dy * dy).sqrt() - 0.225).abs() - 0.036f32.max(min_r);
    let cradle = ring.max(0.435 - py); // lower arc only

    let stand = sd_segment(px, py, 0.5, 0.665, 0.5, 0.775) - 0.030f32.max(min_r);
    let base = sd_segment(px, py, 0.365, 0.790, 0.635, 0.790) - 0.032f32.max(min_r);

    let mut d = body.min(cradle).min(stand).min(base);

    if muted {
        let raw = sd_segment(px, py, 0.205, 0.190, 0.795, 0.810);
        let slash = raw - 0.052f32.max(min_r);
        let gap = raw - (0.052f32.max(min_r) + 0.034);
        d = d.max(-gap); // carve a gap around the bar
        d = d.min(slash);
    }
    d
}

#[inline]
fn coverage(d_px: f32) -> f32 {
    (0.5 - d_px).clamp(0.0, 1.0)
}

/// Renders the glyph. `backdrop` draws a dimmed panel underneath (for the
/// overlay), `outline` a dark contour (for the tray icon, so it stays legible
/// on light and dark taskbars alike).
pub fn render(size: i32, muted: bool, backdrop: bool, outline: bool) -> Image {
    let size = size.max(8);
    let s = size as f32;
    let min_r = 0.55 / s;
    let tint = if muted { COLOR_OFF } else { COLOR_ON };
    let mut px = vec![0u32; (size * size) as usize];

    for y in 0..size {
        for x in 0..size {
            let fx = (x as f32 + 0.5) / s;
            let fy = (y as f32 + 0.5) / s;

            let mut acc = (0.0f32, 0.0f32, 0.0f32, 0.0f32); // r,g,b,a (straight alpha)

            if backdrop {
                let d = sd_rounded_box(fx, fy, 0.5, 0.5, 0.48, 0.48, 0.20);
                let a = coverage(d * s) * 0.42;
                acc = (0.0, 0.0, 0.0, a);
            }

            let glyph = mic_sdf(fx, fy, muted, min_r);

            if outline {
                // Keep the contour about a pixel wide, otherwise it smears
                // small icons and vanishes on large ones.
                let width = (1.0 / s).max(0.014);
                let a = coverage((glyph - width) * s) * 0.65;
                acc = over(COLOR_OUTLINE, a, acc);
            }

            let a = coverage(glyph * s);
            acc = over(tint, a, acc);

            px[(y * size + x) as usize] = pack(acc);
        }
    }

    Image { w: size, h: size, px }
}

/// "source over" compositing with straight alpha.
fn over(src: (f32, f32, f32), sa: f32, dst: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    if sa <= 0.0 {
        return dst;
    }
    let out_a = sa + dst.3 * (1.0 - sa);
    if out_a <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let f = |s: f32, d: f32| (s * sa + d * dst.3 * (1.0 - sa)) / out_a;
    (f(src.0, dst.0), f(src.1, dst.1), f(src.2, dst.2), out_a)
}

fn pack(c: (f32, f32, f32, f32)) -> u32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    (q(c.3) << 24) | (q(c.0) << 16) | (q(c.1) << 8) | q(c.2)
}

impl Image {
    /// Premultiplied copy, required by UpdateLayeredWindow.
    pub fn premultiplied(&self) -> Vec<u32> {
        self.px
            .iter()
            .map(|&p| {
                let a = (p >> 24) & 0xFF;
                let m = |c: u32| (c * a + 127) / 255;
                (a << 24)
                    | (m((p >> 16) & 0xFF) << 16)
                    | (m((p >> 8) & 0xFF) << 8)
                    | m(p & 0xFF)
            })
            .collect()
    }
}
