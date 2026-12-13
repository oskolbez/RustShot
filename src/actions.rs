use crate::capture::save_png_to_file;
use crate::config::{Config, generate_screenshot_filename};
use std::path::{Path, PathBuf};
use windows::core::{PCWSTR, PWSTR, w};
use windows::Win32::Foundation::{COLORREF, GlobalFree, HANDLE, HWND};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteDC, GetDeviceCaps, HORZRES,
    SRCCOPY, StretchDIBits, VERTRES,
};
use windows::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IBindCtx,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows::Win32::UI::Controls::Dialogs::{
    CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW, GetSaveFileNameW, OFN_NOCHANGEDIR,
    OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW, PD_NOPAGENUMS, PD_NOSELECTION,
    PD_RETURNDC, PRINTDLGW, PrintDlgW,
};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IShellItem, IFileOpenDialog,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;

/// Copies plain text into the Windows clipboard as CF_UNICODETEXT.
pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len)
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(hmem);
            return Err("GlobalLock failed".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);

        if OpenClipboard(None).is_err() {
            let _ = GlobalFree(hmem);
            return Err("OpenClipboard failed".into());
        }
        let _ = EmptyClipboard();
        let res = SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0));
        let _ = CloseClipboard();

        if res.is_err() {
            let _ = GlobalFree(hmem);
            return Err("SetClipboardData failed".into());
        }
    }
    Ok(())
}

/// Copies an RGBA8 image into the Windows clipboard as CF_DIB (32-bit bottom-up BGRA).
pub fn copy_rgba_to_clipboard(width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("Empty image".into());
    }
    let header_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let pixel_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or("Image dimensions are too large")?;
    if rgba.len() < pixel_bytes {
        return Err("Pixel buffer is smaller than the image".into());
    }
    let total_size = header_size + pixel_bytes;

    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, total_size)
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(hmem);
            return Err("GlobalLock failed".into());
        }

        let header = BITMAPINFOHEADER {
            biSize: header_size as u32,
            biWidth: width as i32,
            biHeight: height as i32, // bottom-up DIB for maximum app compatibility
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: pixel_bytes as u32,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        std::ptr::copy_nonoverlapping(
            &header as *const BITMAPINFOHEADER as *const u8,
            ptr,
            header_size,
        );

        let dst_pixels = std::slice::from_raw_parts_mut(ptr.add(header_size), pixel_bytes);
        let row_bytes = (width as usize) * 4;
        for y in 0..height as usize {
            let src_row = (height as usize - 1 - y) * row_bytes;
            let dst_row = y * row_bytes;
            for x in 0..width as usize {
                let s = src_row + x * 4;
                let d = dst_row + x * 4;
                dst_pixels[d] = rgba[s + 2]; // B
                dst_pixels[d + 1] = rgba[s + 1]; // G
                dst_pixels[d + 2] = rgba[s]; // R
                dst_pixels[d + 3] = 255; // A
            }
        }

        let _ = GlobalUnlock(hmem);

        if OpenClipboard(None).is_err() {
            let _ = GlobalFree(hmem);
            return Err("OpenClipboard failed".into());
        }
        let _ = EmptyClipboard();
        let res = SetClipboardData(CF_DIB, HANDLE(hmem.0));
        let _ = CloseClipboard();

        if res.is_err() {
            let _ = GlobalFree(hmem);
            return Err("SetClipboardData failed".into());
        }
    }
    Ok(())
}

/// Opens the native Windows Save As dialog and saves the image as lossless PNG.
/// Returns `Ok(Some(path))` if saved, `Ok(None)` if user cancelled.
pub fn save_with_dialog(
    owner: HWND,
    config: &Config,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<Option<PathBuf>, String> {
    std::fs::create_dir_all(&config.save_dir).map_err(|e| {
        format!(
            "Не удалось создать папку сохранения {}: {e}",
            config.save_dir.display()
        )
    })?;
    let default_name = generate_screenshot_filename();
    let mut file_buf = vec![0u16; 1024];
    let name_wide: Vec<u16> = default_name.encode_utf16().collect();
    let copy_len = name_wide.len().min(file_buf.len() - 1);
    file_buf[..copy_len].copy_from_slice(&name_wide[..copy_len]);

    let initial_dir: Vec<u16> = config
        .save_dir
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let filter: Vec<u16> = "PNG Image (*.png)\0*.png\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrInitialDir: PCWSTR(initial_dir.as_ptr()),
        lpstrTitle: w!("Сохранить скриншот"),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        lpstrDefExt: w!("png"),
        ..Default::default()
    };

    let accepted = unsafe { GetSaveFileNameW(&mut ofn).as_bool() };
    if !accepted {
        return Ok(None);
    }

    let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let path_str = String::from_utf16_lossy(&file_buf[..end]);
    let mut path = PathBuf::from(path_str);
    if path.extension().is_none() {
        path.set_extension("png");
    }

    save_png_to_file(&path, width, height, rgba)?;
    Ok(Some(path))
}

/// Immediately saves a full-screen capture to `config.save_dir` as lossless PNG.
pub fn quick_save_screenshot(
    config: &Config,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<PathBuf, String> {
    // Never silently overwrite an earlier quick screenshot: if the
    // timestamped name is taken, append a counter before the extension.
    let base = generate_screenshot_filename();
    let stem = base.strip_suffix(".png").unwrap_or(&base).to_string();
    let mut path = config.save_dir.join(&base);
    let mut counter = 1u32;
    while path.exists() {
        path = config.save_dir.join(format!("{stem}_{counter}.png"));
        counter += 1;
    }
    save_png_to_file(&path, width, height, rgba)?;
    Ok(path)
}

/// Opens the native Windows Print dialog and prints the image scaled to fit the page.
pub fn print_rgba(owner: HWND, width: u32, height: u32, rgba: &[u8]) -> Result<bool, String> {
    if width == 0 || height == 0 {
        return Err("Empty image".into());
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or("Image dimensions are too large")?;
    if rgba.len() < expected {
        return Err("Pixel buffer is smaller than the image".into());
    }

    unsafe {
        let mut pd = PRINTDLGW {
            lStructSize: std::mem::size_of::<PRINTDLGW>() as u32,
            hwndOwner: owner,
            Flags: PD_RETURNDC | PD_NOPAGENUMS | PD_NOSELECTION,
            nCopies: 1,
            ..Default::default()
        };

        if !PrintDlgW(&mut pd).as_bool() {
            return Ok(false);
        }

        let hdc = pd.hDC;
        if hdc.is_invalid() {
            return Err("Printer DC invalid".into());
        }

        let page_w = GetDeviceCaps(hdc, HORZRES);
        let page_h = GetDeviceCaps(hdc, VERTRES);
        let margin_x = (page_w as f64 * 0.04) as i32;
        let margin_y = (page_h as f64 * 0.04) as i32;
        let avail_w = (page_w - margin_x * 2).max(1) as f64;
        let avail_h = (page_h - margin_y * 2).max(1) as f64;

        let scale = (avail_w / width as f64).min(avail_h / height as f64);
        let draw_w = ((width as f64 * scale).round() as i32).max(1);
        let draw_h = ((height as f64 * scale).round() as i32).max(1);
        let draw_x = (page_w - draw_w) / 2;
        let draw_y = margin_y;

        // Convert RGBA -> BGRA top-down
        let mut bgra = vec![0u8; rgba.len()];
        for (s, d) in rgba.chunks_exact(4).zip(bgra.chunks_exact_mut(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = 255;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            bmiColors: [Default::default()],
        };

        let doc_info = DOCINFOW {
            cbSize: std::mem::size_of::<DOCINFOW>() as i32,
            lpszDocName: w!("RustShot Screenshot"),
            ..Default::default()
        };

        if StartDocW(hdc, &doc_info) <= 0 {
            let _ = DeleteDC(hdc);
            return Err("StartDocW failed: не удалось начать печать документа".into());
        }

        let mut result: Result<(), String> = Ok(());

        if StartPage(hdc) <= 0 {
            result = Err("StartPage failed: не удалось начать страницу".into());
        } else {
            let drawn = StretchDIBits(
                hdc,
                draw_x,
                draw_y,
                draw_w,
                draw_h,
                0,
                0,
                width as i32,
                height as i32,
                Some(bgra.as_ptr() as *const _),
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            if drawn <= 0 {
                result = Err("StretchDIBits failed: не удалось отправить изображение на принтер".into());
            } else if EndPage(hdc) <= 0 {
                result = Err("EndPage failed: не удалось завершить страницу".into());
            }
        }

        if result.is_ok() {
            if EndDoc(hdc) <= 0 {
                result = Err("EndDoc failed: не удалось завершить документ".into());
            }
        } else {
            // Never leave a half-started print job in the spooler.
            let _ = AbortDoc(hdc);
        }

        let _ = DeleteDC(hdc);
        result.map(|_| true)
    }
}

/// Opens the native Windows color picker dialog.
pub fn pick_custom_color(owner: HWND, current: [u8; 4]) -> Option<[u8; 4]> {
    let mut custom = [COLORREF(0x00FFFFFF); 16];
    let init = COLORREF(
        (current[0] as u32) | ((current[1] as u32) << 8) | ((current[2] as u32) << 16),
    );
    let mut cc = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: owner,
        rgbResult: init,
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    unsafe {
        if ChooseColorW(&mut cc).as_bool() {
            let v = cc.rgbResult.0;
            let r = (v & 0xFF) as u8;
            let g = ((v >> 8) & 0xFF) as u8;
            let b = ((v >> 16) & 0xFF) as u8;
            Some([r, g, b, 255])
        } else {
            None
        }
    }
}

/// Opens the modern Windows folder picker dialog.
pub fn pick_folder_dialog(owner: HWND, current: &Path) -> Option<PathBuf> {
    unsafe {
        // CoInitializeEx may return RPC_E_CHANGED_MODE when COM was already initialized
        // on this thread with a different apartment model. In that case WE did not
        // initialize COM and must not call CoUninitialize.
        let com_initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
                .ok()?;
            dialog.SetTitle(w!("Выберите папку для сохранения скриншотов")).ok()?;
            // Start the picker in the currently configured folder when it
            // exists (best effort: failure just falls back to the default).
            if current.is_dir() {
                let wide: Vec<u16> = current
                    .to_string_lossy()
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                    PCWSTR(wide.as_ptr()),
                    None::<&IBindCtx>,
                ) {
                    let _ = dialog.SetDefaultFolder(&item);
                }
            }
            dialog.Show(owner).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path_str = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            path_str.map(PathBuf::from)
        })();
        if com_initialized {
            CoUninitialize();
        }
        result
    }
}
