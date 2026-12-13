use std::fs;
use std::path::Path;
use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC,
    GetDIBits, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowRect, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

#[derive(Clone)]
pub struct ScreenCapture {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    /// Unpremultiplied RGBA8 pixels, row-major top-down.
    pub rgba: Vec<u8>,
}

impl ScreenCapture {
    /// Test-only helper: production code crops from the overlay's BGRA
    /// buffers instead of keeping the RGBA frame around.
    #[cfg(test)]
    pub fn crop(&self, x: i32, y: i32, w: u32, h: u32) -> Option<ScreenCapture> {
        if w == 0 || h == 0 {
            return None;
        }
        let x0 = x.clamp(0, self.width as i32) as u32;
        let y0 = y.clamp(0, self.height as i32) as u32;
        let x1 = x0.saturating_add(w).min(self.width);
        let y1 = y0.saturating_add(h).min(self.height);
        let cw = x1.saturating_sub(x0);
        let ch = y1.saturating_sub(y0);
        if cw == 0 || ch == 0 {
            return None;
        }
        // A capture whose pixel buffer does not match its dimensions would
        // panic on slicing below; treat it as "nothing to crop" instead.
        let src_len = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|n| n.checked_mul(4));
        match src_len {
            Some(n) if self.rgba.len() >= n => {}
            _ => return None,
        }
        let out_len = (cw as usize)
            .checked_mul(ch as usize)
            .and_then(|n| n.checked_mul(4))?;

        let mut out = vec![0u8; out_len];
        let src_stride = (self.width * 4) as usize;
        let dst_stride = (cw * 4) as usize;
        for row in 0..ch as usize {
            let src_start = (y0 as usize + row) * src_stride + (x0 as usize) * 4;
            let dst_start = row * dst_stride;
            out[dst_start..dst_start + dst_stride]
                .copy_from_slice(&self.rgba[src_start..src_start + dst_stride]);
        }

        Some(ScreenCapture {
            origin_x: self.origin_x + x0 as i32,
            origin_y: self.origin_y + y0 as i32,
            width: cw,
            height: ch,
            rgba: out,
        })
    }
}

/// One physical monitor, in capture coordinates (virtual-screen origin
/// subtracted), so overlay layout can keep toolbars inside a real display
/// instead of the virtual bounding box (which contains dead zones between
/// differently-sized/arranged monitors).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub primary: bool,
}

struct MonitorEnumCtx {
    origin_x: i32,
    origin_y: i32,
    out: Vec<MonitorRect>,
}

unsafe extern "system" fn monitor_enum_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    data: LPARAM,
) -> BOOL {
    if data.0 == 0 {
        return BOOL(1);
    }
    let ctx = &mut *(data.0 as *mut MonitorEnumCtx);
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut mi.monitorInfo as *mut _).as_bool() {
        let r = mi.monitorInfo.rcMonitor;
        ctx.out.push(MonitorRect {
            x: r.left - ctx.origin_x,
            y: r.top - ctx.origin_y,
            w: r.right - r.left,
            h: r.bottom - r.top,
            primary: mi.monitorInfo.dwFlags == 1, // MONITORINFOF_PRIMARY
        });
    }
    BOOL(1)
}

/// Enumerates physical monitors in capture coordinates for the given
/// virtual-screen origin. Empty when enumeration fails (callers fall back
/// to the whole virtual screen).
pub fn enum_monitors(origin_x: i32, origin_y: i32) -> Vec<MonitorRect> {
    let mut ctx = MonitorEnumCtx {
        origin_x,
        origin_y,
        out: Vec::new(),
    };
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(monitor_enum_proc),
            LPARAM(&mut ctx as *mut MonitorEnumCtx as isize),
        );
    }
    ctx.out
}

/// Bounding rectangle of the foreground window in virtual-screen coordinates.
pub fn foreground_window_rect() -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w <= 0 || h <= 0 {
            return None;
        }
        Some((rect.left, rect.top, w, h))
    }
}

pub fn capture_virtual_screen() -> Result<ScreenCapture, String> {
    unsafe {
        let origin_x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let origin_y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);

        if width <= 0 || height <= 0 {
            return Err("Invalid virtual screen dimensions".into());
        }

        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err("GetDC(NULL) failed".into());
        }

        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_invalid() {
            ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleDC failed".into());
        }

        let hbmp = CreateCompatibleBitmap(screen_dc, width, height);
        if hbmp.is_invalid() {
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleBitmap failed".into());
        }

        let old_obj = SelectObject(mem_dc, hbmp);
        // If the bitmap could not be selected, BitBlt would target the DC's
        // default 1x1 bitmap; skip it and report failure via `blit_ok`.
        let blit_ok = !old_obj.is_invalid()
            && BitBlt(
            mem_dc,
            0,
            0,
            width,
            height,
            screen_dc,
            origin_x,
            origin_y,
            SRCCOPY | CAPTUREBLT,
            )
            .is_ok();

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [Default::default()],
        };

        let pixel_count = (width as usize) * (height as usize);
        let mut buf = vec![0u8; pixel_count * 4];

        let scanlines = if blit_ok {
            GetDIBits(
                mem_dc,
                hbmp,
                0,
                height as u32,
                Some(buf.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);

        // A partial GetDIBits result would leave uninitialised rows in the
        // buffer; only a complete frame counts as a successful capture.
        if !blit_ok || scanlines != height {
            return Err("Screen capture BitBlt/GetDIBits failed".into());
        }

        // Convert BGRA -> RGBA (opaque)
        for chunk in buf.chunks_exact_mut(4) {
            chunk.swap(0, 2);
            chunk[3] = 255;
        }

        Ok(ScreenCapture {
            origin_x,
            origin_y,
            width: width as u32,
            height: height as u32,
            rgba: buf,
        })
    }
}

pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or("Image dimensions are too large")?;
    if rgba.len() < expected {
        return Err(format!(
            "Pixel buffer is smaller than {width}x{height} RGBA image"
        ));
    }
    // The compressed PNG is usually far smaller than the raw frame; don't
    // pre-allocate the whole raw size for very large virtual screens.
    let mut out = Vec::with_capacity(expected.min(1 << 20));
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::default());
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG header error: {e}"))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| format!("PNG write error: {e}"))?;
    }
    Ok(out)
}

pub fn save_png_to_file(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create directory {}: {e}", parent.display()))?;
        }
    }
    let bytes = encode_png(width, height, rgba)?;
    fs::write(path, bytes).map_err(|e| format!("Failed to write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_png_roundtrip() {
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, //
            0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let encoded = encode_png(2, 2, &rgba).expect("encode_png failed");
        assert!(encoded.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));

        let decoder = png::Decoder::new(std::io::Cursor::new(encoded.as_slice()));
        let mut reader = decoder.read_info().expect("read_info failed");
        let mut decoded = vec![0u8; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut decoded).expect("next_frame failed");
        assert_eq!(info.width, 2);
        assert_eq!(info.height, 2);
        assert_eq!(&decoded[..rgba.len()], rgba.as_slice());
    }

    #[test]
    fn crop_extracts_exact_subregion() {
        let cap = ScreenCapture {
            origin_x: 0,
            origin_y: 0,
            width: 2,
            height: 2,
            rgba: vec![
                1, 2, 3, 255, 4, 5, 6, 255, //
                7, 8, 9, 255, 10, 11, 12, 255,
            ],
        };
        let cropped = cap.crop(1, 1, 1, 1).unwrap();
        assert_eq!(cropped.width, 1);
        assert_eq!(cropped.height, 1);
        assert_eq!(cropped.rgba, vec![10, 11, 12, 255]);
    }
}
