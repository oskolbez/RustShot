use crate::canvas::Canvas;
use crate::config::is_autostart_enabled;
use std::path::Path;
use windows::core::{PCSTR, PCWSTR, w};
use windows::Win32::Foundation::{FreeLibrary, HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, HBITMAP,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR, NIIF_INFO, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    HICON, ICONINFO, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SW_SHOWNORMAL,
    SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TrackPopupMenu, WM_APP,
};

pub const WM_TRAY_ICON: u32 = WM_APP + 1;
pub const WM_TRIGGER_CAPTURE: u32 = WM_APP + 2;
pub const WM_TRIGGER_FULLSCREEN: u32 = WM_APP + 3;
pub const WM_TRAY_NOTIFY: u32 = WM_APP + 4;
pub const WM_TRIGGER_WINDOW: u32 = WM_APP + 6;

pub const MENU_CAPTURE: usize = 1001;
pub const MENU_FULLSCREEN: usize = 1002;
pub const MENU_OPEN_FOLDER: usize = 1003;
pub const MENU_CHANGE_FOLDER: usize = 1004;
pub const MENU_AUTOSTART: usize = 1005;
pub const MENU_EXIT: usize = 1006;
pub const MENU_WINDOW: usize = 1007;
pub const MENU_HOTKEYS: usize = 1008;

const TRAY_UID: u32 = 1;

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Result<Self, String> {
        let hicon = create_app_icon()?;
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_UID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: hicon,
            ..Default::default()
        };
        write_wide_buf(&mut nid.szTip, "RustShot — скриншоты");

        unsafe {
            enable_dark_menus(hwnd);
            if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                let _ = DestroyIcon(hicon);
                return Err("Shell_NotifyIconW(NIM_ADD) failed".into());
            }
        }
        Ok(Self { hwnd, hicon })
    }

    pub fn notify(&self, title: &str, message: &str, is_error: bool) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            uFlags: NIF_INFO,
            dwInfoFlags: if is_error { NIIF_ERROR } else { NIIF_INFO },
            ..Default::default()
        };
        write_wide_buf(&mut nid.szInfoTitle, title);
        write_wide_buf(&mut nid.szInfo, message);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn show_context_menu(&self) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let _ = AppendMenuW(menu, MF_STRING, MENU_CAPTURE, w!("Сделать скриншот"));
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                MENU_FULLSCREEN,
                w!("Скриншот всего экрана"),
            );
            let _ = AppendMenuW(menu, MF_STRING, MENU_WINDOW, w!("Скриншот окна"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_HOTKEYS, w!("Горячие клавиши..."));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN_FOLDER, w!("Открыть папку скриншотов"));
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                MENU_CHANGE_FOLDER,
                w!("Выбрать папку сохранения..."),
            );
            let autostart_flag = if is_autostart_enabled() {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let _ = AppendMenuW(menu, autostart_flag, MENU_AUTOSTART, w!("Автозапуск с Windows"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Выход"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_UID,
                ..Default::default()
            };
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            if !self.hicon.is_invalid() {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}

pub fn open_folder_in_explorer(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", path.display()))?;
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        Err(format!("Не удалось открыть папку {}", path.display()))
    } else {
        Ok(())
    }
}

fn write_wide_buf(buf: &mut [u16], text: &str) {
    buf.fill(0);
    let max_len = buf.len().saturating_sub(1);
    let mut written = 0usize;
    for (dst, src) in buf.iter_mut().take(max_len).zip(text.encode_utf16()) {
        *dst = src;
        written += 1;
    }
    // Never leave half of a surrogate pair at the truncation boundary.
    if written > 0 && (0xD800..0xDC00).contains(&buf[written - 1]) {
        buf[written - 1] = 0;
    }
}

/// Generates a crisp 32x32 camera-shutter / viewfinder icon in memory (zero external files).
fn create_app_icon() -> Result<HICON, String> {
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    if let Some(mut canvas) = Canvas::from_rgba(&mut rgba, size, size) {
        canvas.fill_circle(16.0, 16.0, 14.5, [32, 37, 48, 255]);
        canvas.stroke_circle(16.0, 16.0, 10.0, 2.6, [232, 65, 72, 255]);
        canvas.fill_circle(16.0, 16.0, 4.0, [245, 247, 250, 255]);
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            bmiColors: [Default::default()],
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbm_color: HBITMAP =
            CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| format!("CreateDIBSection for icon failed: {e}"))?;
        if bits.is_null() {
            let _ = DeleteObject(hbm_color);
            return Err("CreateDIBSection for icon returned no bits".into());
        }

        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (size * size * 4) as usize);
        for (s, d) in rgba.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            d[0] = s[2]; // B
            d[1] = s[1]; // G
            d[2] = s[0]; // R
            d[3] = s[3]; // A
        }

        let mask_bytes = vec![0u8; ((size * size) / 8) as usize];
        let hbm_mask = CreateBitmap(size as i32, size as i32, 1, 1, Some(mask_bytes.as_ptr() as _));

        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&info).map_err(|e| format!("CreateIconIndirect failed: {e}"));
        let _ = DeleteObject(hbm_color);
        let _ = DeleteObject(hbm_mask);
        icon
    }
}

/// Opts the tray host window and Win32 popup menus into Windows dark mode via uxtheme ordinals.
unsafe fn enable_dark_menus(hwnd: HWND) {
    const FORCE_DARK: i32 = 2;
    let Ok(hmod) = LoadLibraryW(w!("uxtheme.dll")) else {
        return;
    };
    if !hmod.is_invalid() {
        if let Some(proc_addr) = GetProcAddress(hmod, PCSTR(135usize as *const u8)) {
            let set_preferred_app_mode: extern "system" fn(i32) -> i32 =
                std::mem::transmute(proc_addr);
            let _ = set_preferred_app_mode(FORCE_DARK);
        }
        if let Some(proc_addr) = GetProcAddress(hmod, PCSTR(133usize as *const u8)) {
            let allow_dark_mode_for_window: extern "system" fn(HWND, i32) -> i32 =
                std::mem::transmute(proc_addr);
            let _ = allow_dark_mode_for_window(hwnd, 1);
        }
        if let Some(proc_addr) = GetProcAddress(hmod, PCSTR(136usize as *const u8)) {
            let flush_menu_themes: extern "system" fn() = std::mem::transmute(proc_addr);
            flush_menu_themes();
        }
        let _ = FreeLibrary(hmod);
    }
}
