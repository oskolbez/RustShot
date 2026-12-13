use crate::actions::{
    copy_rgba_to_clipboard, copy_text_to_clipboard, pick_custom_color, print_rgba,
    save_with_dialog,
};
use crate::annotations::{
    Annotation, Tool, draw_text, load_system_font, measure_text_width, render_annotations,
    render_rgba_with_annotations, snap_angle_45,
};
use crate::canvas::Canvas;
use crate::capture::{ScreenCapture, enum_monitors};
use crate::config::Config;
use crate::history::History;
use crate::hotkeys::{Hotkey, HotkeyAction, is_modifier_vk};
use crate::qr::decode_qr_rgba;
use crate::search::start_reverse_image_search;
use crate::toolbar::{
    ActionButton, PALETTE_COLORS, RectI, SearchEngine, SettingsRow, ToolButton, ToolbarHit,
    ToolbarLayout, ToolbarView, fill_rounded_rect, render_toolbars, stroke_rounded_rect,
};
use ab_glyph::FontArc;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, HBITMAP, HDC,
    InvalidateRect, PAINTSTRUCT, SRCCOPY, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_BACK, VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_LWIN,
    VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    GWLP_USERDATA, GetWindowLongPtrW, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL,
    IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, KillTimer, LoadCursorW, PostMessageW,
    RegisterClassW, SW_SHOW, SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    ShowWindow, WM_CHAR, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR,
    WM_SYSKEYDOWN, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragMode {
    None,
    Creating { start_x: i32, start_y: i32 },
    Moving { offset_x: i32, offset_y: i32 },
    Resizing { handle: ResizeHandle },
    Drawing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeHandle {
    NW,
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
}

#[derive(Debug, Clone)]
pub enum OverlayNotification {
    Info(String),
    Error(String),
    /// Global hotkeys were edited and must be re-registered by the host window.
    HotkeysChanged,
}

type NotifyCallback = Arc<dyn Fn(OverlayNotification) + Send + Sync>;

struct OverlayState {
    hwnd: HWND,
    capture: ScreenCapture,
    /// Physical monitors in capture coordinates (empty on enumeration
    /// failure — layout then falls back to the whole virtual screen).
    monitors: Vec<RectI>,
    primary_monitor: Option<RectI>,
    /// Precomputed native Win32 BGRA buffer for zero-swizzle 180Hz rendering.
    /// The dimmed background is derived from it on the fly during paint, and
    /// `capture.rgba` is released after this buffer is built (export/QR crop
    /// from here), so the overlay holds two full-screen buffers, not four.
    bright_bgra: Vec<u8>,
    /// Reusable Win32 DIB section (drawn directly in BGRA)
    mem_dc: HDC,
    dib_bmp: HBITMAP,
    dib_bits: *mut u8,
    initialized_dib: bool,
    prev_dirty: Option<RectI>,

    config: Rc<RefCell<Config>>,
    notify: NotifyCallback,
    font: Option<FontArc>,

    selection: Option<RectI>,
    drag_mode: DragMode,
    active_tool: Tool,
    annotations: Vec<Annotation>,
    active_annotation: Option<Annotation>,
    editing_text: bool,
    history: History<Vec<Annotation>>,

    show_palette: bool,
    show_search: bool,
    show_settings: bool,
    hotkey_capture: Option<HotkeyAction>,
    hotkey_error: Option<String>,
    qr_text: Option<String>,
    hovered_hit: Option<ToolbarHit>,
    mouse_pos: (i32, i32),
    cursor_kind: CursorKind,
    /// A wheel/toolbar change is waiting to be flushed to disk by the debounce timer.
    config_save_pending: bool,
    /// A selection-move drag has started but not moved yet; the undo snapshot
    /// is recorded lazily on the first actual move so a plain click inside
    /// the selection does not create a no-op undo step.
    move_snapshot_pending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CursorKind {
    Cross,
    Arrow,
    Hand,
    Move,
    IBeam,
    SizeNWSE,
    SizeNESW,
    SizeNS,
    SizeWE,
}

impl Drop for OverlayState {
    fn drop(&mut self) {
        unsafe {
            // Delete the DC first: the DIB bitmap is selected into it, and
            // DeleteObject on a selected bitmap fails (leaking the GDI
            // handle and its backing store on every screenshot). Deleting
            // the DC deselects the bitmap, after which it can be freed.
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
            }
            if !self.dib_bmp.is_invalid() {
                let _ = DeleteObject(self.dib_bmp);
            }
        }
    }
}

const OVERLAY_CLASS: PCWSTR = w!("RustShotOverlayWindow");
/// Debounce delay before persisting wheel/toolbar config changes to disk.
const CONFIG_SAVE_DEBOUNCE_MS: u32 = 500;
const CONFIG_SAVE_TIMER_ID: usize = 1;
/// Maximum number of undo steps kept for annotation edits.
const HISTORY_LIMIT: usize = 50;

pub fn open_overlay(
    mut capture: ScreenCapture,
    config: Rc<RefCell<Config>>,
    initial_selection: Option<RectI>,
    initial_show_settings: bool,
    notify: impl Fn(OverlayNotification) + Send + Sync + 'static,
) -> Result<HWND, String> {
    unsafe {
        // The paint path slices the BGRA buffers by width*height; a capture
        // that does not match its dimensions would panic there.
        let expected_len = (capture.width as usize)
            .checked_mul(capture.height as usize)
            .and_then(|n| n.checked_mul(4));
        match expected_len {
            Some(n) if capture.width > 0 && capture.height > 0 && capture.rgba.len() == n => {}
            _ => return Err("Пустое или повреждённое изображение экрана".into()),
        }

        let hinst: HINSTANCE = GetModuleHandleW(None)
            .map_err(|e| format!("GetModuleHandleW failed: {e}"))?
            .into();

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
            lpszClassName: OVERLAY_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        // Precompute the bright native Win32 BGRA buffer once (zero-swizzle
        // rendering); the dimmed variant is derived from it during paint.
        let mut bright_bgra = vec![0u8; capture.rgba.len()];
        for (s, b) in capture
            .rgba
            .chunks_exact(4)
            .zip(bright_bgra.chunks_exact_mut(4))
        {
            b[0] = s[2];
            b[1] = s[1];
            b[2] = s[0];
            b[3] = 255;
        }
        // The RGBA frame is no longer needed: export and QR recognition crop
        // from `bright_bgra`. Dropping it halves the overlay's idle memory.
        capture.rgba = Vec::new();

        // Create DIB section for fast blitting
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return Err("CreateCompatibleDC failed".into());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: capture.width as i32,
                biHeight: -(capture.height as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            bmiColors: [Default::default()],
        };
        let mut dib_bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let dib_bmp = match CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut dib_bits_ptr, None, 0)
        {
            Ok(bmp) => bmp,
            Err(e) => {
                let _ = DeleteDC(mem_dc);
                return Err(format!("CreateDIBSection failed: {e}"));
            }
        };
        if dib_bits_ptr.is_null() {
            let _ = DeleteObject(dib_bmp);
            let _ = DeleteDC(mem_dc);
            return Err("CreateDIBSection returned no bits".into());
        }
        if SelectObject(mem_dc, dib_bmp).is_invalid() {
            let _ = DeleteObject(dib_bmp);
            let _ = DeleteDC(mem_dc);
            return Err("SelectObject(DIB) failed".into());
        }

        let monitors_raw = enum_monitors(capture.origin_x, capture.origin_y);
        let monitors: Vec<RectI> = monitors_raw
            .iter()
            .map(|m| RectI::new(m.x, m.y, m.w, m.h))
            .collect();
        let primary_monitor = monitors_raw
            .iter()
            .find(|m| m.primary)
            .map(|m| RectI::new(m.x, m.y, m.w, m.h));

        let state = Box::new(OverlayState {
            hwnd: HWND::default(),
            capture,
            monitors,
            primary_monitor,
            bright_bgra,
            mem_dc,
            dib_bmp,
            dib_bits: dib_bits_ptr as *mut u8,
            initialized_dib: false,
            prev_dirty: None,
            config,
            notify: Arc::new(notify),
            font: load_system_font(),
            selection: initial_selection,
            drag_mode: DragMode::None,
            active_tool: Tool::None,
            annotations: Vec::new(),
            active_annotation: None,
            editing_text: false,
            history: History::new(HISTORY_LIMIT),
            show_palette: false,
            show_search: false,
            show_settings: initial_show_settings,
            hotkey_capture: None,
            hotkey_error: None,
            qr_text: None,
            hovered_hit: None,
            mouse_pos: (0, 0),
            cursor_kind: CursorKind::Cross,
            config_save_pending: false,
            move_snapshot_pending: false,
        });

        let ox = state.capture.origin_x;
        let oy = state.capture.origin_y;
        let cw = state.capture.width as i32;
        let ch = state.capture.height as i32;

        let state_ptr = Box::into_raw(state);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            OVERLAY_CLASS,
            w!("RustShot"),
            WS_POPUP,
            ox,
            oy,
            cw,
            ch,
            None,
            None,
            hinst,
            Some(state_ptr as *const _),
        )
        .map_err(|e| {
            drop(Box::from_raw(state_ptr));
            format!("CreateWindowExW failed: {e}")
        })?;

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);
        Ok(hwnd)
    }
}

fn is_ctrl_down() -> bool {
    unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 }
}

fn is_shift_down() -> bool {
    unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 }
}

fn is_alt_down() -> bool {
    unsafe { (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 }
}

fn is_win_down() -> bool {
    unsafe {
        (GetKeyState(VK_LWIN.0 as i32) as u16 & 0x8000) != 0
            || (GetKeyState(VK_RWIN.0 as i32) as u16 & 0x8000) != 0
    }
}

fn loword_i32(v: isize) -> i32 {
    (v as i16) as i32
}

fn hiword_i32(v: isize) -> i32 {
    ((v >> 16) as i16) as i32
}

pub fn normalize_rect(x0: i32, y0: i32, x1: i32, y1: i32, max_w: i32, max_h: i32) -> RectI {
    let lx = x0.min(x1).clamp(0, max_w);
    let rx = x0.max(x1).clamp(0, max_w);
    let ty = y0.min(y1).clamp(0, max_h);
    let by = y0.max(y1).clamp(0, max_h);
    RectI::new(lx, ty, (rx - lx).max(0), (by - ty).max(0))
}

/// Picks the monitor a selection belongs to: largest overlap area, or the
/// nearest monitor when the selection lies entirely in a dead zone between
/// displays. `fallback` (the whole virtual screen) is used when no monitor
/// enumeration is available.
fn pick_monitor_for_selection(monitors: &[RectI], fallback: RectI, sel: RectI) -> RectI {
    if monitors.is_empty() {
        return fallback;
    }
    let mut best: Option<(i64, RectI)> = None;
    for &m in monitors {
        let iw = (sel.right().min(m.right()) - sel.x.max(m.x)).max(0) as i64;
        let ih = (sel.bottom().min(m.bottom()) - sel.y.max(m.y)).max(0) as i64;
        let area = iw * ih;
        if area > 0 && best.is_none_or(|(best_area, _)| area > best_area) {
            best = Some((area, m));
        }
    }
    if let Some((_, m)) = best {
        return m;
    }
    let cx = sel.x + sel.w / 2;
    let cy = sel.y + sel.h / 2;
    let mut nearest = monitors[0];
    let mut nearest_dist = i64::MAX;
    for &m in monitors {
        let dx = if cx < m.x {
            m.x - cx
        } else if cx > m.right() {
            cx - m.right()
        } else {
            0
        } as i64;
        let dy = if cy < m.y {
            m.y - cy
        } else if cy > m.bottom() {
            cy - m.bottom()
        } else {
            0
        } as i64;
        let dist = dx * dx + dy * dy;
        if dist < nearest_dist {
            nearest_dist = dist;
            nearest = m;
        }
    }
    nearest
}

/// Picks the monitor containing a point (for the no-selection hint pill),
/// falling back to the primary monitor, then to `fallback`.
fn pick_monitor_for_point(
    monitors: &[RectI],
    primary: Option<RectI>,
    fallback: RectI,
    pt: (i32, i32),
) -> RectI {
    if let Some(m) = monitors.iter().find(|m| m.contains(pt.0, pt.1)) {
        return *m;
    }
    primary
        .or_else(|| monitors.first().copied())
        .unwrap_or(fallback)
}

impl OverlayState {
    fn screen_w(&self) -> i32 {
        self.capture.width as i32
    }

    fn screen_h(&self) -> i32 {
        self.capture.height as i32
    }

    fn invalidate(&self) {
        unsafe {
            if !self.initialized_dib {
                let _ = InvalidateRect(self.hwnd, None, false);
                return;
            }
            let layout = self.toolbar_layout();
            let curr = self.compute_dirty_rect(layout.as_ref());
            let r = match self.prev_dirty {
                Some(prev) => union_rect(curr, prev),
                None => curr,
            };
            let wr = windows::Win32::Foundation::RECT {
                left: r.x,
                top: r.y,
                right: r.right(),
                bottom: r.bottom(),
            };
            let _ = InvalidateRect(self.hwnd, Some(&wr), false);
        }
    }

    fn close(&self) {
        // Post WM_CLOSE instead of calling DestroyWindow directly:
        // DestroyWindow synchronously re-enters this window procedure with
        // WM_NCDESTROY, which drops the OverlayState, while callers on the
        // stack above (e.g. handle_toolbar_click -> invalidate()) still hold
        // &mut self and would touch freed memory. Deferring destruction to
        // the message loop lets the current handler finish first.
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    /// The physical monitor this selection belongs to, in capture coords.
    fn monitor_for_selection(&self, sel: RectI) -> RectI {
        pick_monitor_for_selection(
            &self.monitors,
            RectI::new(0, 0, self.screen_w(), self.screen_h()),
            sel,
        )
    }

    fn toolbar_layout(&self) -> Option<ToolbarLayout> {
        let sel = self.selection?;
        if sel.w < 4 || sel.h < 4 {
            return None;
        }
        if matches!(self.drag_mode, DragMode::Creating { .. }) {
            return None;
        }
        let bounds = self.monitor_for_selection(sel);
        Some(ToolbarLayout::compute(sel, bounds))
    }

    fn hit_resize_handle(&self, sel: RectI, px: i32, py: i32) -> Option<ResizeHandle> {
        let r = 7;
        let mx = sel.x + sel.w / 2;
        let my = sel.y + sel.h / 2;
        let handles = [
            (ResizeHandle::NW, sel.x, sel.y),
            (ResizeHandle::N, mx, sel.y),
            (ResizeHandle::NE, sel.right(), sel.y),
            (ResizeHandle::E, sel.right(), my),
            (ResizeHandle::SE, sel.right(), sel.bottom()),
            (ResizeHandle::S, mx, sel.bottom()),
            (ResizeHandle::SW, sel.x, sel.bottom()),
            (ResizeHandle::W, sel.x, my),
        ];
        for (h, hx, hy) in handles {
            if (px - hx).abs() <= r && (py - hy).abs() <= r {
                return Some(h);
            }
        }
        None
    }

    fn commit_text_if_editing(&mut self) {
        if self.editing_text {
            self.editing_text = false;
            if let Some(ann) = self.active_annotation.take() {
                if let Annotation::Text { ref content, .. } = ann {
                    if !content.trim().is_empty() {
                        self.history.record(self.annotations.clone());
                        self.annotations.push(ann);
                    }
                }
            }
        }
    }

    fn export_selection_rgba(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        self.commit_text_if_editing();
        let sel = self.selection?;
        if sel.w <= 0 || sel.h <= 0 {
            return None;
        }
        let mut rgba = bgra_crop_to_rgba(
            &self.bright_bgra,
            self.capture.width,
            self.capture.height,
            sel,
        )?;
        render_rgba_with_annotations(
            &mut rgba,
            sel.w as u32,
            sel.h as u32,
            &self.annotations,
            (-(sel.x as f32), -(sel.y as f32)),
            self.font.as_ref(),
        );
        Some((sel.w as u32, sel.h as u32, rgba))
    }

    fn action_copy(&mut self) {
        if let Some((w, h, rgba)) = self.export_selection_rgba() {
            match copy_rgba_to_clipboard(w, h, &rgba) {
                Ok(()) => {
                    (self.notify)(OverlayNotification::Info(
                        "Скриншот скопирован в буфер обмена".into(),
                    ));
                    self.close();
                }
                Err(e) => {
                    (self.notify)(OverlayNotification::Error(format!(
                        "Ошибка копирования: {e}"
                    )));
                }
            }
        }
    }

    fn action_save(&mut self) {
        if let Some((w, h, rgba)) = self.export_selection_rgba() {
            let cfg = self.config.borrow().clone();
            match save_with_dialog(self.hwnd, &cfg, w, h, &rgba) {
                Ok(Some(path)) => {
                    let save_result = path.parent().map(|parent| {
                        let mut c = self.config.borrow_mut();
                        c.save_dir = parent.to_path_buf();
                        c.save()
                    });
                    match save_result {
                        Some(Err(e)) => {
                            (self.notify)(OverlayNotification::Error(format!(
                                "Сохранено: {} (настройки не сохранены: {e})",
                                path.display()
                            )));
                        }
                        _ => {
                            (self.notify)(OverlayNotification::Info(format!(
                                "Сохранено: {}",
                                path.display()
                            )));
                        }
                    }
                    self.close();
                }
                Ok(None) => {
                    self.initialized_dib = false;
                    self.invalidate();
                }
                Err(e) => {
                    (self.notify)(OverlayNotification::Error(format!(
                        "Ошибка сохранения: {e}"
                    )));
                }
            }
        }
    }

    fn action_print(&mut self) {
        if let Some((w, h, rgba)) = self.export_selection_rgba() {
            match print_rgba(self.hwnd, w, h, &rgba) {
                Ok(true) => {
                    (self.notify)(OverlayNotification::Info("Отправлено на печать".into()));
                    self.close();
                }
                Ok(false) => {
                    self.initialized_dib = false;
                    self.invalidate();
                }
                Err(e) => {
                    self.initialized_dib = false;
                    (self.notify)(OverlayNotification::Error(format!("Ошибка печати: {e}")));
                }
            }
        }
    }

    fn action_search(&mut self, engine: SearchEngine) {
        if let Some((w, h, rgba)) = self.export_selection_rgba() {
            let notify_msg = format!("Поиск в {}...", engine.label());
            (self.notify)(OverlayNotification::Info(notify_msg));
            let notify_cb = Arc::clone(&self.notify);
            let freeimage_key = self.config.borrow().freeimage_api_key.clone();
            start_reverse_image_search(engine, w, h, rgba, freeimage_key, move |res| {
                match res {
                    Ok(_) => {
                        notify_cb(OverlayNotification::Info(format!(
                            "Поиск в {} открыт в браузере",
                            engine.label()
                        )));
                    }
                    Err(e) => {
                        notify_cb(OverlayNotification::Error(format!(
                            "Ошибка поиска по картинке: {e}"
                        )));
                    }
                }
            });
            self.close();
        }
    }

    fn action_undo(&mut self) {
        if self.editing_text {
            self.editing_text = false;
            self.active_annotation = None;
        } else if let Some(prev) = self.history.undo(self.annotations.clone()) {
            self.annotations = prev;
        }
        self.invalidate();
    }

    fn action_redo(&mut self) {
        if self.editing_text {
            return;
        }
        if let Some(next) = self.history.redo(self.annotations.clone()) {
            self.annotations = next;
        }
        self.invalidate();
    }

    fn action_qr(&mut self) {
        let Some(sel) = self.selection else {
            (self.notify)(OverlayNotification::Error(
                "Сначала выделите область с QR-кодом".into(),
            ));
            return;
        };
        if sel.w < 4 || sel.h < 4 {
            (self.notify)(OverlayNotification::Error(
                "Выделенная область слишком мала для QR-кода".into(),
            ));
            return;
        }
        let Some(rgba) = bgra_crop_to_rgba(
            &self.bright_bgra,
            self.capture.width,
            self.capture.height,
            sel,
        ) else {
            (self.notify)(OverlayNotification::Error(
                "Не удалось вырезать выделенную область".into(),
            ));
            return;
        };

        match decode_qr_rgba(sel.w as u32, sel.h as u32, &rgba) {
            Ok(codes) if !codes.is_empty() => {
                let text = codes.join("\n");
                if let Err(e) = copy_text_to_clipboard(&text) {
                    (self.notify)(OverlayNotification::Error(format!(
                        "QR распознан, но не удалось скопировать текст: {e}"
                    )));
                }
                self.qr_text = Some(text);
            }
            Ok(_) => {
                (self.notify)(OverlayNotification::Error(
                    "QR-код не найден в выделенной области".into(),
                ));
            }
            Err(e) => {
                (self.notify)(OverlayNotification::Error(format!(
                    "Ошибка распознавания QR: {e}"
                )));
            }
        }
        self.invalidate();
    }

    fn start_hotkey_capture(&mut self, index: usize) {
        if let Some(action) = HotkeyAction::ALL.get(index) {
            self.hotkey_capture = Some(*action);
            self.hotkey_error = None;
        }
    }

    fn assign_hotkey(&mut self, action: HotkeyAction, hotkey: Hotkey) {
        if let Some(other) = HotkeyAction::ALL.iter().copied().find(|a| {
            *a != action && self.config.borrow().hotkey_opt(*a) == Some(hotkey)
        }) {
            self.hotkey_error = Some(format!("Сочетание уже занято: {}", other.label()));
            return;
        }

        let save_result = {
            let mut cfg = self.config.borrow_mut();
            cfg.set_hotkey(action, hotkey);
            cfg.save()
        };
        match save_result {
            Ok(()) => {
                self.hotkey_capture = None;
                self.hotkey_error = None;
                (self.notify)(OverlayNotification::HotkeysChanged);
            }
            Err(e) => self.hotkey_error = Some(format!("Не удалось сохранить: {e}")),
        }
    }

    fn clear_hotkey(&mut self, action: HotkeyAction) {
        let save_result = {
            let mut cfg = self.config.borrow_mut();
            cfg.clear_hotkey(action);
            cfg.save()
        };
        match save_result {
            Ok(()) => {
                if self.hotkey_capture == Some(action) {
                    self.hotkey_capture = None;
                }
                self.hotkey_error = None;
                (self.notify)(OverlayNotification::HotkeysChanged);
            }
            Err(e) => self.hotkey_error = Some(format!("Не удалось сохранить: {e}")),
        }
    }

    fn reset_hotkeys(&mut self) {
        let save_result = {
            let mut cfg = self.config.borrow_mut();
            cfg.reset_hotkeys();
            cfg.save()
        };
        match save_result {
            Ok(()) => {
                self.hotkey_capture = None;
                self.hotkey_error = None;
                (self.notify)(OverlayNotification::HotkeysChanged);
            }
            Err(e) => self.hotkey_error = Some(format!("Не удалось сохранить: {e}")),
        }
    }

    fn handle_toolbar_click(&mut self, hit: ToolbarHit) {
        match hit {
            ToolbarHit::Tool(tb) => {
                self.commit_text_if_editing();
                self.show_search = false;
                self.show_settings = false;
                self.hotkey_capture = None;
                match tb {
                    ToolButton::Pen => self.toggle_tool(Tool::Pen),
                    ToolButton::Line => self.toggle_tool(Tool::Line),
                    ToolButton::Arrow => self.toggle_tool(Tool::Arrow),
                    ToolButton::Rect => self.toggle_tool(Tool::Rect),
                    ToolButton::Marker => self.toggle_tool(Tool::Marker),
                    ToolButton::Text => self.toggle_tool(Tool::Text),
                    ToolButton::Color => {
                        self.show_palette = !self.show_palette;
                    }
                    ToolButton::Undo => {
                        self.show_palette = false;
                        self.action_undo();
                    }
                    ToolButton::Redo => {
                        self.show_palette = false;
                        self.action_redo();
                    }
                }
            }
            ToolbarHit::Action(ab) => {
                self.show_palette = false;
                match ab {
                    ActionButton::Search => {
                        self.show_settings = false;
                        self.show_search = !self.show_search;
                    }
                    ActionButton::Qr => {
                        self.show_search = false;
                        self.show_settings = false;
                        self.action_qr();
                    }
                    ActionButton::Settings => {
                        self.show_search = false;
                        self.show_settings = !self.show_settings;
                        self.hotkey_capture = None;
                        self.hotkey_error = None;
                    }
                    ActionButton::Print => {
                        self.show_search = false;
                        self.show_settings = false;
                        self.action_print();
                    }
                    ActionButton::Copy => {
                        self.show_search = false;
                        self.show_settings = false;
                        self.action_copy();
                    }
                    ActionButton::Save => {
                        self.show_search = false;
                        self.show_settings = false;
                        self.action_save();
                    }
                    ActionButton::Close => {
                        self.close();
                    }
                }
            }
            ToolbarHit::PaletteColor(idx) => {
                let save_result = PALETTE_COLORS.get(idx).map(|&c| {
                    let mut cfg = self.config.borrow_mut();
                    cfg.last_color = c;
                    cfg.save()
                });
                if let Some(Err(e)) = save_result {
                    (self.notify)(OverlayNotification::Error(format!(
                        "Цвет применён, но не удалось сохранить настройки: {e}"
                    )));
                }
                self.show_palette = false;
            }
            ToolbarHit::PaletteCustom => {
                let current = self.config.borrow().last_color;
                self.show_palette = false;
                if let Some(c) = pick_custom_color(self.hwnd, current) {
                    let save_result = {
                        let mut cfg = self.config.borrow_mut();
                        cfg.last_color = c;
                        cfg.save()
                    };
                    if let Err(e) = save_result {
                        (self.notify)(OverlayNotification::Error(format!(
                            "Цвет применён, но не удалось сохранить настройки: {e}"
                        )));
                    }
                }
                self.initialized_dib = false;
            }
            ToolbarHit::SearchItem(eng) => {
                self.show_search = false;
                self.action_search(eng);
            }
            ToolbarHit::HotkeyRow(idx) => {
                self.start_hotkey_capture(idx);
            }
            ToolbarHit::HotkeyClearRow(idx) => {
                if let Some(action) = HotkeyAction::ALL.get(idx) {
                    let action = *action;
                    self.clear_hotkey(action);
                }
            }
            ToolbarHit::HotkeyDefault => {
                self.reset_hotkeys();
            }
        }
        self.invalidate();
    }

    fn toggle_tool(&mut self, t: Tool) {
        self.show_palette = false;
        if self.active_tool == t {
            self.active_tool = Tool::None;
        } else {
            self.active_tool = t;
        }
    }

    fn on_lbutton_down(&mut self, px: i32, py: i32) {
        self.mouse_pos = (px, py);

        // A QR result popup is dismissed by the next click.
        if self.qr_text.is_some() {
            self.qr_text = None;
            self.invalidate();
            return;
        }

        // 1. Check toolbar & popups first
        if let Some(layout) = self.toolbar_layout() {
            if let Some(hit) = layout.hit_test(
                px,
                py,
                self.show_palette,
                self.show_search,
                self.show_settings,
            ) {
                self.handle_toolbar_click(hit);
                return;
            }
            if layout.contains_any(
                px,
                py,
                self.show_palette,
                self.show_search,
                self.show_settings,
            ) {
                return;
            }
        }

        // Clicking outside popups closes them
        let had_popup = self.show_palette || self.show_search || self.show_settings;
        self.show_palette = false;
        self.show_search = false;
        self.show_settings = false;
        self.hotkey_capture = None;
        self.hotkey_error = None;
        if had_popup {
            self.invalidate();
            return;
        }

        // 2. If selection exists, check resize handles or drawing/moving
        if let Some(sel) = self.selection {
            if let Some(handle) = self.hit_resize_handle(sel, px, py) {
                self.commit_text_if_editing();
                self.drag_mode = DragMode::Resizing { handle };
                unsafe {
                    SetCapture(self.hwnd);
                }
                return;
            }

            if sel.contains(px, py) {
                if self.active_tool == Tool::None {
                    self.move_snapshot_pending = !self.annotations.is_empty();
                    self.drag_mode = DragMode::Moving {
                        offset_x: px - sel.x,
                        offset_y: py - sel.y,
                    };
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                    return;
                }

                if self.active_tool == Tool::Text {
                    self.commit_text_if_editing();
                    let cfg = self.config.borrow();
                    self.active_annotation = Some(Annotation::Text {
                        pos: (px as f32, py as f32),
                        content: String::new(),
                        color: cfg.last_color,
                        font_size: cfg.font_size,
                    });
                    self.editing_text = true;
                    self.invalidate();
                    return;
                }

                // Start drawing annotation
                self.commit_text_if_editing();
                let cfg = self.config.borrow();
                let color = cfg.last_color;
                let width = cfg.stroke_width;
                let pt = (px as f32, py as f32);
                self.active_annotation = Some(match self.active_tool {
                    Tool::Pen => Annotation::Pen {
                        points: vec![pt],
                        color,
                        width,
                    },
                    Tool::Marker => Annotation::Marker {
                        points: vec![pt],
                        color,
                        width,
                    },
                    Tool::Line => Annotation::Line {
                        start: pt,
                        end: pt,
                        color,
                        width,
                    },
                    Tool::Arrow => Annotation::Arrow {
                        start: pt,
                        end: pt,
                        color,
                        width,
                    },
                    Tool::Rect => Annotation::Rect {
                        start: pt,
                        end: pt,
                        color,
                        width,
                    },
                    // Handled (and returned) above; stay defensive instead of
                    // panicking if the tool state ever changes unexpectedly.
                    Tool::None | Tool::Text => return,
                });
                self.drag_mode = DragMode::Drawing;
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.invalidate();
                return;
            }
        }

        // 3. Start a new selection
        self.commit_text_if_editing();
        self.annotations.clear();
        self.history.clear();
        self.move_snapshot_pending = false;
        self.active_tool = Tool::None;
        self.selection = Some(RectI::new(px, py, 0, 0));
        self.drag_mode = DragMode::Creating {
            start_x: px,
            start_y: py,
        };
        unsafe {
            SetCapture(self.hwnd);
        }
        self.invalidate();
    }

    fn on_mouse_move(&mut self, px: i32, py: i32) {
        self.mouse_pos = (px, py);
        let sw = self.screen_w();
        let sh = self.screen_h();

        match self.drag_mode {
            DragMode::Creating { start_x, start_y } => {
                self.selection = Some(normalize_rect(start_x, start_y, px, py, sw, sh));
                self.invalidate();
                return;
            }
            DragMode::Moving { offset_x, offset_y } => {
                if let Some(sel) = self.selection {
                    let nx = (px - offset_x).clamp(0, (sw - sel.w).max(0));
                    let ny = (py - offset_y).clamp(0, (sh - sel.h).max(0));
                    let dx = (nx - sel.x) as f32;
                    let dy = (ny - sel.y) as f32;
                    if dx != 0.0 || dy != 0.0 {
                        if self.move_snapshot_pending {
                            self.move_snapshot_pending = false;
                            self.history.record(self.annotations.clone());
                        }
                        translate_annotations(&mut self.annotations, dx, dy);
                    }
                    self.selection = Some(RectI::new(nx, ny, sel.w, sel.h));
                    self.invalidate();
                }
                return;
            }
            DragMode::Resizing { handle } => {
                if let Some(sel) = self.selection {
                    let mut x0 = sel.x;
                    let mut y0 = sel.y;
                    let mut x1 = sel.right();
                    let mut y1 = sel.bottom();
                    match handle {
                        ResizeHandle::NW => {
                            x0 = px;
                            y0 = py;
                        }
                        ResizeHandle::N => y0 = py,
                        ResizeHandle::NE => {
                            x1 = px;
                            y0 = py;
                        }
                        ResizeHandle::E => x1 = px,
                        ResizeHandle::SE => {
                            x1 = px;
                            y1 = py;
                        }
                        ResizeHandle::S => y1 = py,
                        ResizeHandle::SW => {
                            x0 = px;
                            y1 = py;
                        }
                        ResizeHandle::W => x0 = px,
                    }
                    self.selection = Some(normalize_rect(x0, y0, x1, y1, sw, sh));
                    self.invalidate();
                }
                return;
            }
            DragMode::Drawing => {
                let shift = is_shift_down();
                if let Some(ann) = self.active_annotation.as_mut() {
                    let pt = (px as f32, py as f32);
                    match ann {
                        Annotation::Pen { points, .. } | Annotation::Marker { points, .. } => {
                            if let Some(&last) = points.last() {
                                let dx = pt.0 - last.0;
                                let dy = pt.1 - last.1;
                                if dx * dx + dy * dy >= 2.25 {
                                    points.push(pt);
                                }
                            }
                        }
                        Annotation::Line { start, end, .. }
                        | Annotation::Arrow { start, end, .. } => {
                            *end = if shift { snap_angle_45(*start, pt) } else { pt };
                        }
                        Annotation::Rect { end, .. } => {
                            *end = pt;
                        }
                        Annotation::Text { .. } => {}
                    }
                    self.invalidate();
                }
                return;
            }
            DragMode::None => {}
        }

        // Update hover state & cursor
        let old_hover = self.hovered_hit;
        self.hovered_hit = None;
        let mut new_cursor = CursorKind::Cross;

        if let Some(layout) = self.toolbar_layout() {
            if let Some(hit) = layout.hit_test(
                px,
                py,
                self.show_palette,
                self.show_search,
                self.show_settings,
            ) {
                self.hovered_hit = Some(hit);
                new_cursor = CursorKind::Hand;
            } else if layout.contains_any(
                px,
                py,
                self.show_palette,
                self.show_search,
                self.show_settings,
            ) {
                new_cursor = CursorKind::Arrow;
            }
        }

        if new_cursor == CursorKind::Cross {
            if let Some(sel) = self.selection {
                if let Some(handle) = self.hit_resize_handle(sel, px, py) {
                    new_cursor = match handle {
                        ResizeHandle::NW | ResizeHandle::SE => CursorKind::SizeNWSE,
                        ResizeHandle::NE | ResizeHandle::SW => CursorKind::SizeNESW,
                        ResizeHandle::N | ResizeHandle::S => CursorKind::SizeNS,
                        ResizeHandle::E | ResizeHandle::W => CursorKind::SizeWE,
                    };
                } else if sel.contains(px, py) {
                    new_cursor = match self.active_tool {
                        Tool::None => CursorKind::Move,
                        Tool::Text => CursorKind::IBeam,
                        _ => CursorKind::Cross,
                    };
                }
            }
        }

        self.cursor_kind = new_cursor;
        if old_hover != self.hovered_hit {
            self.invalidate();
        }
    }

    fn on_lbutton_up(&mut self) {
        self.move_snapshot_pending = false;
        if self.drag_mode != DragMode::None {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        match self.drag_mode {
            DragMode::Creating { .. } => {
                if let Some(sel) = self.selection {
                    if sel.w < 4 || sel.h < 4 {
                        self.selection = None;
                    }
                }
            }
            DragMode::Drawing => {
                if let Some(ann) = self.active_annotation.take() {
                    self.history.record(self.annotations.clone());
                    self.annotations.push(ann);
                }
            }
            _ => {}
        }
        self.drag_mode = DragMode::None;
        self.invalidate();
    }

    fn on_mouse_wheel(&mut self, delta: i16) {
        let step = if delta > 0 { 1.0 } else { -1.0 };
        {
            let mut cfg = self.config.borrow_mut();
            if self.active_tool == Tool::Text {
                cfg.font_size = (cfg.font_size + step * 2.0).clamp(10.0, 72.0);
                if let Some(Annotation::Text { font_size, .. }) = self.active_annotation.as_mut() {
                    *font_size = cfg.font_size;
                }
            } else {
                cfg.stroke_width = (cfg.stroke_width + step).clamp(1.0, 24.0);
            }
        }
        // Don't write to disk on every wheel tick in the UI thread: remember the
        // change and let a timer flush it once the user stops scrolling.
        self.config_save_pending = true;
        unsafe {
            SetTimer(self.hwnd, CONFIG_SAVE_TIMER_ID, CONFIG_SAVE_DEBOUNCE_MS, None);
        }
        self.invalidate();
    }

    /// Persists a debounced config change (called from the WM_TIMER handler and on close).
    fn flush_pending_config_save(&mut self) {
        if !self.config_save_pending {
            return;
        }
        self.config_save_pending = false;
        let result = {
            let cfg = self.config.borrow();
            cfg.save()
        };
        if let Err(e) = result {
            (self.notify)(OverlayNotification::Error(format!(
                "Не удалось сохранить настройки: {e}"
            )));
        }
    }

    fn on_key_down(&mut self, vk: u16) {
        // Capturing a new global hotkey swallows the next non-modifier key.
        if let Some(action) = self.hotkey_capture {
            if vk == VK_ESCAPE.0 {
                self.hotkey_capture = None;
                self.hotkey_error = None;
                self.invalidate();
                return;
            }
            if vk == VK_DELETE.0 {
                self.clear_hotkey(action);
                self.invalidate();
                return;
            }
            if is_modifier_vk(vk as u32) {
                return;
            }
            let hotkey = Hotkey {
                ctrl: is_ctrl_down(),
                alt: is_alt_down(),
                shift: is_shift_down(),
                win: is_win_down(),
                vk: vk as u32,
            };
            self.assign_hotkey(action, hotkey);
            self.invalidate();
            return;
        }

        if self.editing_text {
            if vk == VK_ESCAPE.0 {
                self.editing_text = false;
                self.active_annotation = None;
                self.invalidate();
                return;
            }
            if vk == VK_RETURN.0 && is_ctrl_down() {
                self.commit_text_if_editing();
                self.invalidate();
                return;
            }
            if vk == VK_BACK.0 {
                if let Some(Annotation::Text { content, .. }) = self.active_annotation.as_mut() {
                    content.pop();
                    self.invalidate();
                }
                return;
            }
            return;
        }

        if vk == VK_ESCAPE.0 {
            if self.qr_text.is_some() {
                self.qr_text = None;
                self.invalidate();
            } else if self.show_settings {
                self.show_settings = false;
                self.hotkey_capture = None;
                self.hotkey_error = None;
                self.invalidate();
            } else if self.show_palette || self.show_search {
                self.show_palette = false;
                self.show_search = false;
                self.invalidate();
            } else {
                self.close();
            }
            return;
        }

        if is_ctrl_down() {
            match vk as u8 as char {
                'C' | 'c' => self.action_copy(),
                'S' | 's' => self.action_save(),
                'P' | 'p' => self.action_print(),
                'Z' | 'z' => {
                    if is_shift_down() {
                        self.action_redo();
                    } else {
                        self.action_undo();
                    }
                }
                'Y' | 'y' => self.action_redo(),
                'Q' | 'q' => self.action_qr(),
                'A' | 'a' => {
                    self.selection = Some(RectI::new(0, 0, self.screen_w(), self.screen_h()));
                    self.invalidate();
                }
                _ => {}
            }
        }
    }

    fn on_char(&mut self, ch: u32) {
        if !self.editing_text {
            return;
        }
        if ch == 13 {
            // Enter -> newline
            if let Some(Annotation::Text { content, .. }) = self.active_annotation.as_mut() {
                content.push('\n');
                self.invalidate();
            }
            return;
        }
        if ch < 32 {
            return;
        }
        if let Some(c) = char::from_u32(ch) {
            if let Some(Annotation::Text { content, .. }) = self.active_annotation.as_mut() {
                content.push(c);
                self.invalidate();
            }
        }
    }

    fn compute_dirty_rect(&self, toolbar_layout: Option<&ToolbarLayout>) -> RectI {
        let sw = self.screen_w();
        let sh = self.screen_h();
        let mut x0 = sw;
        let mut y0 = sh;
        let mut x1 = 0;
        let mut y1 = 0;

        let mut include = |r: RectI| {
            x0 = x0.min(r.x);
            y0 = y0.min(r.y);
            x1 = x1.max(r.right());
            y1 = y1.max(r.bottom());
        };

        if let Some(sel) = self.selection {
            // Selection + 8 handles + W×H badge above/below
            include(RectI::new(sel.x - 10, sel.y - 38, sel.w + 20, sel.h + 52));
        } else {
            // Centered hint pill at top
            include(RectI::new(0, 20, sw, 48));
        }

        if let Some(layout) = toolbar_layout {
            // Bars + tooltip margin around them
            include(RectI::new(
                layout.vertical_bar.x - 90,
                layout.vertical_bar.y - 36,
                layout.vertical_bar.w + 180,
                layout.vertical_bar.h + 72,
            ));
            include(RectI::new(
                layout.horizontal_bar.x - 90,
                layout.horizontal_bar.y - 36,
                layout.horizontal_bar.w + 180,
                layout.horizontal_bar.h + 72,
            ));
            if self.show_palette {
                let pr = layout.color_popup_rect();
                include(RectI::new(pr.x - 6, pr.y - 6, pr.w + 12, pr.h + 12));
            }
            if self.show_search {
                let sr = layout.search_popup_rect();
                include(RectI::new(sr.x - 6, sr.y - 6, sr.w + 12, sr.h + 12));
            }
            if self.show_settings {
                let sr = layout.settings_popup_rect();
                include(RectI::new(sr.x - 6, sr.y - 6, sr.w + 12, sr.h + 12));
            }
        }

        if let Some((qr, _)) = self.qr_popup() {
            include(RectI::new(qr.x - 6, qr.y - 6, qr.w + 12, qr.h + 12));
        }

        let cx0 = x0.clamp(0, sw);
        let cy0 = y0.clamp(0, sh);
        let cx1 = x1.clamp(cx0, sw);
        let cy1 = y1.clamp(cy0, sh);
        RectI::new(cx0, cy0, cx1 - cx0, cy1 - cy0)
    }

    /// Geometry and wrapped text for the QR result popup, if one is visible.
    /// Clamped into the selection's monitor so it can never spill into a
    /// neighbouring display or a dead zone between monitors.
    fn qr_popup(&self) -> Option<(RectI, Vec<String>)> {
        let text = self.qr_text.as_deref()?;
        let font = self.font.as_ref()?;
        let sel = self.selection?;
        let b = self.monitor_for_selection(sel);

        let w = 440.min((b.w - 16).max(1));
        // Fit as many 17px lines (+66px of chrome) as the monitor allows.
        let max_lines = (((b.h - 16 - 66).max(0)) / 17).clamp(1, 8) as usize;
        let lines = wrap_text(font, text, (w - 20).max(10) as f32, max_lines);
        let h = 10 + 18 + 6 + lines.len() as i32 * 17 + 6 + 16 + 10;

        let mut x = sel.x;
        if x + w > b.right() - 8 {
            x = b.right() - w - 8;
        }
        let mut y = sel.bottom() + 8;
        if y + h > b.bottom() - 8 {
            y = sel.y - h - 8;
        }
        x = x.clamp(b.x + 8, (b.right() - w - 8).max(b.x + 8));
        y = y.clamp(b.y + 8, (b.bottom() - h - 8).max(b.y + 8));
        Some((RectI::new(x, y, w, h), lines))
    }

    fn paint(&mut self, hdc: HDC, ps_rc: &windows::Win32::Foundation::RECT) {
        let w = self.capture.width as usize;
        let h = self.capture.height as usize;
        let sw = w as i32;
        let sh = h as i32;
        let stride = w * 4;
        let total_bytes = w * h * 4;

        if self.dib_bits.is_null() || self.bright_bgra.len() < total_bytes {
            return;
        }

        let toolbar_layout = self.toolbar_layout();
        let curr_dirty = self.compute_dirty_rect(toolbar_layout.as_ref());

        let dib = unsafe { std::slice::from_raw_parts_mut(self.dib_bits, total_bytes) };

        // 1. Restore dimmed background ONLY in the previous dirty region (or full screen on first frame).
        //    The dimmed variant is computed from the bright buffer on the fly
        //    (×133>>8 ≈ ×0.52), avoiding a second full-screen buffer.
        let full_repaint = !self.initialized_dib;
        if full_repaint {
            for (d, s) in dib
                .chunks_exact_mut(4)
                .zip(self.bright_bgra.chunks_exact(4))
            {
                d[0] = ((s[0] as u16 * 133) >> 8) as u8;
                d[1] = ((s[1] as u16 * 133) >> 8) as u8;
                d[2] = ((s[2] as u16 * 133) >> 8) as u8;
                d[3] = 255;
            }
            self.initialized_dib = true;
        } else if let Some(prev) = self.prev_dirty {
            dimmed_rect_rows(dib, &self.bright_bgra, stride, prev, sw, sh);
        }

        // 2. Copy bright region inside selection directly into DIB
        if let Some(sel) = self.selection {
            if sel.w > 0 && sel.h > 0 {
                copy_rect_rows(dib, &self.bright_bgra, stride, sel, sw, sh);
            }
        }

        // 3. Draw vector overlays directly in BGRA onto the DIB section (zero swizzle!)
        if let Some(mut canvas) = Canvas::from_bgra(dib, self.capture.width, self.capture.height) {
            if let Some(sel) = self.selection {
                if sel.w > 0 && sel.h > 0 {
                    canvas.set_clip(Some((sel.x, sel.y, sel.right(), sel.bottom())));
                    render_annotations(
                        &mut canvas,
                        &self.annotations,
                        self.active_annotation.as_ref(),
                        (0.0, 0.0),
                        self.font.as_ref(),
                        self.editing_text,
                    );
                    canvas.set_clip(None);
                    let mon_bounds = self.monitor_for_selection(sel);
                    draw_selection_chrome(
                        &mut canvas,
                        sel,
                        mon_bounds,
                        self.font.as_ref(),
                        self.active_tool,
                        self.config.borrow().stroke_width,
                        self.config.borrow().font_size,
                    );
                }
            } else if let Some(f) = self.font.as_ref() {
                let msg = "Выберите область • Ctrl+A — весь экран • Esc — выход";
                let tw = measure_text_width(f, msg, 15.0).ceil() as i32;
                let pill_w = tw + 24;
                let pill_h = 32;
                // Centre on the monitor under the cursor (or the primary
                // one): the virtual-screen centre can fall into a dead zone
                // between monitors on multi-display setups.
                let hb = pick_monitor_for_point(
                    &self.monitors,
                    self.primary_monitor,
                    RectI::new(0, 0, sw, sh),
                    self.mouse_pos,
                );
                let px = (hb.x + (hb.w - pill_w) / 2).clamp(hb.x, (hb.right() - pill_w).max(hb.x));
                let py = (hb.y + 28).min((hb.bottom() - pill_h).max(hb.y));
                let pill = RectI::new(px, py, pill_w, pill_h);
                fill_rounded_rect(&mut canvas, pill, 8.0, [24, 26, 32, 225]);
                stroke_rounded_rect(&mut canvas, pill, 8.0, [255, 255, 255, 45], 1.0);
                draw_text(
                    &mut canvas,
                    f,
                    msg,
                    px as f32 + 12.0,
                    py as f32 + 8.0,
                    15.0,
                    [240, 242, 248, 255],
                    false,
                );
            }

            if let Some(layout) = toolbar_layout {
                if !matches!(self.drag_mode, DragMode::Drawing) {
                    let settings_rows: Vec<SettingsRow> = HotkeyAction::ALL
                        .iter()
                        .map(|a| SettingsRow {
                            action: *a,
                            label: a.label(),
                            value: self
                                .config
                                .borrow()
                                .hotkey_opt(*a)
                                .map_or_else(|| "Не назначена".to_string(), |hk| hk.display()),
                        })
                        .collect();
                    let current_color = self.config.borrow().last_color;
                    let view = ToolbarView {
                        active_tool: self.active_tool,
                        current_color,
                        can_undo: self.history.can_undo() || self.editing_text,
                        can_redo: self.history.can_redo(),
                        hovered: self.hovered_hit,
                        show_palette: self.show_palette,
                        show_search: self.show_search,
                        show_settings: self.show_settings,
                        hotkey_capture: self.hotkey_capture,
                        hotkey_error: self.hotkey_error.as_deref(),
                        settings_rows: &settings_rows,
                        font: self.font.as_ref(),
                    };
                    render_toolbars(&mut canvas, &layout, &view);
                }
            }

            if let Some((rect, lines)) = self.qr_popup() {
                if let Some(f) = self.font.as_ref() {
                    fill_rounded_rect(&mut canvas, rect, 6.0, [24, 26, 32, 238]);
                    stroke_rounded_rect(&mut canvas, rect, 6.0, [255, 255, 255, 45], 1.0);
                    draw_text(
                        &mut canvas,
                        f,
                        "QR-код распознан",
                        rect.x as f32 + 10.0,
                        rect.y as f32 + 8.0,
                        15.0,
                        [240, 242, 248, 255],
                        false,
                    );
                    let mut ty = rect.y as f32 + 32.0;
                    for line in &lines {
                        draw_text(
                            &mut canvas,
                            f,
                            line,
                            rect.x as f32 + 10.0,
                            ty,
                            13.0,
                            [220, 226, 236, 255],
                            false,
                        );
                        ty += 17.0;
                    }
                    draw_text(
                        &mut canvas,
                        f,
                        "Esc / клик — закрыть",
                        rect.x as f32 + 10.0,
                        rect.bottom() as f32 - 20.0,
                        12.0,
                        [160, 166, 178, 255],
                        false,
                    );
                }
            }
        }

        // 4. BitBlt ONLY the union of prev_dirty, curr_dirty, and ps_rc (instant at 180+ Hz!)
        let blit = if full_repaint {
            RectI::new(0, 0, sw, sh)
        } else {
            let mut b = curr_dirty;
            if let Some(prev) = self.prev_dirty {
                b = union_rect(b, prev);
            }
            if ps_rc.right > ps_rc.left && ps_rc.bottom > ps_rc.top {
                b = union_rect(
                    b,
                    RectI::new(
                        ps_rc.left,
                        ps_rc.top,
                        ps_rc.right - ps_rc.left,
                        ps_rc.bottom - ps_rc.top,
                    ),
                );
            }
            b
        };

        self.prev_dirty = Some(curr_dirty);

        unsafe {
            let bx = blit.x.clamp(0, sw);
            let by = blit.y.clamp(0, sh);
            let bw = blit.right().clamp(bx, sw) - bx;
            let bh = blit.bottom().clamp(by, sh) - by;
            if bw > 0 && bh > 0 {
                let _ = BitBlt(hdc, bx, by, bw, bh, self.mem_dc, bx, by, SRCCOPY);
            }
        }
    }

    fn apply_cursor(&self) {
        let id = match self.cursor_kind {
            CursorKind::Cross => IDC_CROSS,
            CursorKind::Arrow => IDC_ARROW,
            CursorKind::Hand => IDC_HAND,
            CursorKind::Move => IDC_SIZEALL,
            CursorKind::IBeam => IDC_IBEAM,
            CursorKind::SizeNWSE => IDC_SIZENWSE,
            CursorKind::SizeNESW => IDC_SIZENESW,
            CursorKind::SizeNS => IDC_SIZENS,
            CursorKind::SizeWE => IDC_SIZEWE,
        };
        unsafe {
            if let Ok(cur) = LoadCursorW(None, id) {
                SetCursor(cur);
            }
        }
    }
}

/// Copies `dst` rows from a BGRA source rect, darkened (×133>>8), in place.
fn dimmed_rect_rows(dst: &mut [u8], src: &[u8], stride: usize, r: RectI, sw: i32, sh: i32) {
    let needed = stride.saturating_mul(sh.max(0) as usize);
    if dst.len() < needed || src.len() < needed {
        return;
    }
    let x0 = r.x.clamp(0, sw) as usize;
    let y0 = r.y.clamp(0, sh) as usize;
    let x1 = r.right().clamp(0, sw) as usize;
    let y1 = r.bottom().clamp(0, sh) as usize;
    for row in y0..y1 {
        let row_start = row * stride;
        for x in x0..x1 {
            let i = row_start + x * 4;
            dst[i] = ((src[i] as u16 * 133) >> 8) as u8;
            dst[i + 1] = ((src[i + 1] as u16 * 133) >> 8) as u8;
            dst[i + 2] = ((src[i + 2] as u16 * 133) >> 8) as u8;
            dst[i + 3] = 255;
        }
    }
}

/// Extracts a fully-inside selection rect from a BGRA frame as RGBA.
/// Returns `None` for out-of-bounds rects or a mismatched source buffer.
fn bgra_crop_to_rgba(
    bright: &[u8],
    width: u32,
    height: u32,
    sel: RectI,
) -> Option<Vec<u8>> {
    let w = width as i32;
    let h = height as i32;
    if sel.w <= 0 || sel.h <= 0 || sel.x < 0 || sel.y < 0 || sel.right() > w || sel.bottom() > h
    {
        return None;
    }
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if bright.len() < expected {
        return None;
    }
    let sw = sel.w as usize;
    let sh = sel.h as usize;
    let mut out = vec![0u8; sw.checked_mul(sh)?.checked_mul(4)?];
    let src_stride = width as usize * 4;
    let dst_stride = sw * 4;
    for row in 0..sh {
        let s0 = (sel.y as usize + row) * src_stride + sel.x as usize * 4;
        let d0 = row * dst_stride;
        for col in 0..sw {
            let s = s0 + col * 4;
            let d = d0 + col * 4;
            out[d] = bright[s + 2];
            out[d + 1] = bright[s + 1];
            out[d + 2] = bright[s];
            out[d + 3] = 255;
        }
    }
    Some(out)
}

fn copy_rect_rows(dst: &mut [u8], src: &[u8], stride: usize, r: RectI, sw: i32, sh: i32) {
    let needed = stride.saturating_mul(sh.max(0) as usize);
    if dst.len() < needed || src.len() < needed {
        return;
    }
    let x0 = r.x.clamp(0, sw) as usize;
    let y0 = r.y.clamp(0, sh) as usize;
    let x1 = r.right().clamp(0, sw) as usize;
    let y1 = r.bottom().clamp(0, sh) as usize;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let row_bytes = (x1 - x0) * 4;
    for row in y0..y1 {
        let start = row * stride + x0 * 4;
        dst[start..start + row_bytes].copy_from_slice(&src[start..start + row_bytes]);
    }
}

fn union_rect(a: RectI, b: RectI) -> RectI {
    if a.w <= 0 || a.h <= 0 {
        return b;
    }
    if b.w <= 0 || b.h <= 0 {
        return a;
    }
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = a.right().max(b.right());
    let y1 = a.bottom().max(b.bottom());
    RectI::new(x0, y0, x1 - x0, y1 - y0)
}

fn wrap_text(font: &FontArc, text: &str, max_w: f32, max_lines: usize) -> Vec<String> {
    wrap_text_with(text, max_w, max_lines, |s| measure_text_width(font, s, 13.0))
}

/// Greedy word wrap used by the QR popup; `measure` returns the rendered width.
fn wrap_text_with<F>(text: &str, max_w: f32, max_lines: usize, measure: F) -> Vec<String>
where
    F: Fn(&str) -> f32,
{
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let mut current = String::new();
        for word in raw.split_whitespace() {
            let mut rest = word;
            loop {
                if current.is_empty() {
                    if measure(rest) <= max_w {
                        current = rest.to_string();
                        break;
                    }
                    // A single long word (e.g. a QR URL with no spaces) must
                    // be hard-broken by characters, or it would overflow
                    // the popup. Greedily take the longest fitting prefix.
                    let mut chunk = String::new();
                    for ch in rest.chars() {
                        let mut trial = chunk.clone();
                        trial.push(ch);
                        if !chunk.is_empty() && measure(&trial) > max_w {
                            break;
                        }
                        chunk.push(ch);
                    }
                    if chunk.is_empty() {
                        chunk.push(rest.chars().next().unwrap_or(' '));
                    }
                    let consumed = chunk.len();
                    lines.push(chunk);
                    rest = &rest[consumed..];
                    if rest.is_empty() {
                        break;
                    }
                    continue;
                }
                let candidate = format!("{current} {rest}");
                if measure(&candidate) <= max_w {
                    current = candidate;
                    break;
                }
                lines.push(std::mem::take(&mut current));
            }
        }
        lines.push(current);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            last.push('…');
        }
    }
    lines
}

fn translate_annotations(annotations: &mut [Annotation], dx: f32, dy: f32) {
    for ann in annotations {
        match ann {
            Annotation::Pen { points, .. } | Annotation::Marker { points, .. } => {
                for pt in points {
                    pt.0 += dx;
                    pt.1 += dy;
                }
            }
            Annotation::Line { start, end, .. }
            | Annotation::Arrow { start, end, .. }
            | Annotation::Rect { start, end, .. } => {
                start.0 += dx;
                start.1 += dy;
                end.0 += dx;
                end.1 += dy;
            }
            Annotation::Text { pos, .. } => {
                pos.0 += dx;
                pos.1 += dy;
            }
        }
    }
}

fn draw_selection_chrome(
    canvas: &mut Canvas<'_>,
    sel: RectI,
    bounds: RectI,
    font: Option<&FontArc>,
    active_tool: Tool,
    stroke_width: f32,
    font_size: f32,
) {
    // Dashed black/white selection border
    canvas.stroke_dashed_rect(
        sel.x,
        sel.y,
        sel.w,
        sel.h,
        5,
        [255, 255, 255, 245],
        [20, 22, 28, 220],
    );

    // 8 resize handles
    let mx = sel.x + sel.w / 2;
    let my = sel.y + sel.h / 2;
    let pts = [
        (sel.x, sel.y),
        (mx, sel.y),
        (sel.right(), sel.y),
        (sel.right(), my),
        (sel.right(), sel.bottom()),
        (mx, sel.bottom()),
        (sel.x, sel.bottom()),
        (sel.x, my),
    ];
    for (hx, hy) in pts {
        canvas.fill_rect(hx - 4, hy - 4, 8, 8, [30, 33, 40, 235]);
        canvas.fill_rect(hx - 3, hy - 3, 6, 6, [255, 255, 255, 255]);
    }

    // Dimensions badge (W × H) + current tool size when a tool is active
    if let Some(f) = font {
        let label = match active_tool {
            Tool::None => format!("{} × {}", sel.w, sel.h),
            Tool::Text => format!("{} × {}  |  {} pt", sel.w, sel.h, font_size as i32),
            _ => format!("{} × {}  |  {} px", sel.w, sel.h, stroke_width as i32),
        };
        let tw = measure_text_width(f, &label, 13.0).ceil() as i32;
        let bw = tw + 14;
        let bh = 22;
        // Keep the badge on the selection's monitor, not just on the virtual
        // screen (badge is drawn without a clip, so it must not spill into
        // dead zones between displays either).
        let bx = sel
            .x
            .clamp(bounds.x + 4, (bounds.right() - bw - 4).max(bounds.x + 4));
        let mut by = sel.y - bh - 6;
        if by < bounds.y + 4 {
            by = sel.y + 6;
        }
        by = by.clamp(
            bounds.y + 4,
            (bounds.bottom() - bh - 4).max(bounds.y + 4),
        );
        let badge = RectI::new(bx, by, bw, bh);
        fill_rounded_rect(canvas, badge, 4.0, [24, 26, 32, 230]);
        stroke_rounded_rect(canvas, badge, 4.0, [255, 255, 255, 40], 1.0);
        draw_text(
            canvas,
            f,
            &label,
            bx as f32 + 7.0,
            by as f32 + 4.0,
            13.0,
            [240, 242, 248, 255],
            false,
        );
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        let state_ptr = cs.lpCreateParams as *mut OverlayState;
        if !state_ptr.is_null() {
            (*state_ptr).hwnd = hwnd;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *state_ptr;

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            state.paint(hdc, &ps.rcPaint);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            state.apply_cursor();
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            let pt = POINT {
                x: loword_i32(lparam.0),
                y: hiword_i32(lparam.0),
            };
            state.on_lbutton_down(pt.x, pt.y);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = loword_i32(lparam.0);
            let y = hiword_i32(lparam.0);
            state.on_mouse_move(x, y);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            state.on_lbutton_up();
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if state.qr_text.is_some() {
                state.qr_text = None;
                state.invalidate();
            } else if state.show_settings {
                state.show_settings = false;
                state.hotkey_capture = None;
                state.hotkey_error = None;
                state.invalidate();
            } else if state.show_palette || state.show_search {
                state.show_palette = false;
                state.show_search = false;
                state.invalidate();
            } else if state.editing_text {
                state.commit_text_if_editing();
                state.invalidate();
            } else if state.selection.is_some() {
                state.selection = None;
                state.annotations.clear();
                state.history.clear();
                state.active_tool = Tool::None;
                state.invalidate();
            } else {
                state.close();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16) as i16;
            state.on_mouse_wheel(delta);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == CONFIG_SAVE_TIMER_ID {
                let _ = KillTimer(hwnd, CONFIG_SAVE_TIMER_ID);
                state.flush_pending_config_save();
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            state.on_key_down(wparam.0 as u16);
            LRESULT(0)
        }
        WM_SYSKEYDOWN => {
            // Alt+key combinations (needed while capturing a new hotkey).
            if state.hotkey_capture.is_some() {
                state.on_key_down(wparam.0 as u16);
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_CHAR => {
            state.on_char(wparam.0 as u32);
            LRESULT(0)
        }
        WM_CLOSE => {
            // Deferred destruction requested by close(); do not touch
            // `state` after DestroyWindow (WM_NCDESTROY frees it).
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            state.flush_pending_config_save();
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(state_ptr));
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_rect_handles_reversed_drag_and_clamps() {
        let r = normalize_rect(300, 400, 100, 50, 1920, 1080);
        assert_eq!(r, RectI::new(100, 50, 200, 350));

        let clamped = normalize_rect(-50, -20, 2500, 1500, 1920, 1080);
        assert_eq!(clamped, RectI::new(0, 0, 1920, 1080));
    }

    #[test]
    fn wrap_text_respects_width_and_limit() {
        let measure = |s: &str| s.chars().count() as f32 * 10.0;
        assert_eq!(
            wrap_text_with("one two three four five", 90.0, 10, measure),
            vec!["one two", "three", "four five"]
        );
        assert_eq!(
            wrap_text_with("a b c d", 10.0, 2, measure),
            vec!["a", "b…"]
        );
        assert_eq!(
            wrap_text_with("first\nsecond", 100.0, 10, measure),
            vec!["first", "second"]
        );
        // A word longer than the line is hard-broken instead of overflowing.
        assert_eq!(
            wrap_text_with("abcdefghij", 35.0, 10, measure),
            vec!["abc", "def", "ghi", "j"]
        );
    }

    #[test]
    fn bgra_crop_swizzles_and_bounds_checks() {
        // 2x2 BGRA frame: pixels are (B,G,R,A).
        let bright: Vec<u8> = vec![
            10, 20, 30, 255, 40, 50, 60, 255, //
            70, 80, 90, 255, 100, 110, 120, 255,
        ];
        let crop = bgra_crop_to_rgba(&bright, 2, 2, RectI::new(1, 0, 1, 2)).unwrap();
        assert_eq!(
            crop,
            vec![
                60, 50, 40, 255, //
                120, 110, 100, 255,
            ]
        );
        // Out-of-bounds and short buffers are rejected, not panicked on.
        assert!(bgra_crop_to_rgba(&bright, 2, 2, RectI::new(1, 1, 5, 5)).is_none());
        assert!(bgra_crop_to_rgba(&bright[..4], 2, 2, RectI::new(0, 0, 1, 1)).is_none());
        assert!(bgra_crop_to_rgba(&bright, 2, 2, RectI::new(0, 0, 0, 1)).is_none());
    }

    #[test]
    fn pick_monitor_prefers_largest_overlap_then_nearest() {
        // Two monitors with a dead zone above the second one's top edge is
        // modelled by just their rects; selection logic must not depend on
        // the virtual bounding box.
        let monitors = [
            RectI::new(0, 0, 1000, 800),
            RectI::new(1000, -200, 1000, 800),
        ];
        let fallback = RectI::new(0, -200, 2000, 1000);
        // Mostly in the second monitor.
        assert_eq!(
            pick_monitor_for_selection(&monitors, fallback, RectI::new(900, 100, 300, 200)),
            monitors[1]
        );
        // Fully inside the first.
        assert_eq!(
            pick_monitor_for_selection(&monitors, fallback, RectI::new(10, 10, 50, 50)),
            monitors[0]
        );
        // Entirely in the dead zone above both: nearest to the centre wins
        // (centre (500,-450) is 450px from monitor 0, ~608px from monitor 1).
        assert_eq!(
            pick_monitor_for_selection(&monitors, fallback, RectI::new(400, -500, 200, 100)),
            monitors[0]
        );
        // No enumeration: virtual-screen fallback.
        assert_eq!(
            pick_monitor_for_selection(&[], fallback, RectI::new(0, 0, 10, 10)),
            fallback
        );
    }

    #[test]
    fn pick_monitor_for_point_falls_back_to_primary() {
        let monitors = [
            RectI::new(0, 0, 1000, 800),
            RectI::new(1000, -200, 1000, 800),
        ];
        let fallback = RectI::new(0, -200, 2000, 1000);
        assert_eq!(
            pick_monitor_for_point(&monitors, Some(monitors[1]), fallback, (1500, 0)),
            monitors[1]
        );
        // Dead-zone point -> primary monitor.
        assert_eq!(
            pick_monitor_for_point(&monitors, Some(monitors[1]), fallback, (500, -500)),
            monitors[1]
        );
        assert_eq!(
            pick_monitor_for_point(&[], None, fallback, (0, 0)),
            fallback
        );
    }
}
