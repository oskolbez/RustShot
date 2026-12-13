#![windows_subsystem = "windows"]

mod actions;
mod annotations;
mod canvas;
mod capture;
mod config;
mod history;
mod hotkeys;
mod overlay;
mod qr;
mod search;
mod toolbar;
mod tray;

use crate::actions::{pick_folder_dialog, quick_save_screenshot};
use crate::capture::{capture_virtual_screen, foreground_window_rect};
use crate::config::{Config, is_autostart_enabled, set_autostart};
use crate::hotkeys::{Hotkey, HotkeyAction};
use crate::overlay::{OverlayNotification, open_overlay};
use crate::toolbar::RectI;
use crate::tray::{
    MENU_AUTOSTART, MENU_CAPTURE, MENU_CHANGE_FOLDER, MENU_EXIT, MENU_FULLSCREEN, MENU_HOTKEYS,
    MENU_OPEN_FOLDER, MENU_WINDOW, TrayIcon, WM_TRAY_ICON, WM_TRAY_NOTIFY, WM_TRIGGER_CAPTURE,
    WM_TRIGGER_FULLSCREEN, WM_TRIGGER_WINDOW, open_folder_in_explorer,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    RegisterHotKey, UnregisterHotKey, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, FindWindowW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, HC_ACTION,
    HHOOK, IsWindow,
    KBDLLHOOKSTRUCT, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SetWindowLongPtrW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_CLOSE,
    WM_COMMAND, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONUP, WM_NCCREATE, WM_NCDESTROY, WM_RBUTTONUP,
    WM_SYSKEYDOWN, WNDCLASSW,
};

const HOTKEY_CAPTURE: i32 = 1;
const HOTKEY_FULLSCREEN: i32 = 2;
const HOTKEY_WINDOW: i32 = 3;
/// Sent by the overlay after hotkeys were edited so the host re-registers them.
const WM_RELOAD_HOTKEYS: u32 = WM_APP + 5;
const HOST_CLASS: PCWSTR = w!("RustShotTrayHostWindow");

static HOOK_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
/// Snapshot of the hotkeys handled by the low-level keyboard hook. The hook
/// runs on this (the installing) thread but may be invoked while the host is
/// in the middle of `reload_hotkeys`, so it must never borrow `AppState`
/// directly; it reads this snapshot under `try_lock` instead.
static HOOK_HOTKEYS: Mutex<Vec<(Hotkey, u32)>> = Mutex::new(Vec::new());
static PENDING_NOTIFICATIONS: Mutex<Vec<(String, String, bool)>> = Mutex::new(Vec::new());

fn enqueue_tray_notification(host_hwnd_raw: isize, title: String, msg: String, is_error: bool) {
    if let Ok(mut q) = PENDING_NOTIFICATIONS.lock() {
        q.push((title, msg, is_error));
    }
    unsafe {
        let _ = PostMessageW(
            HWND(host_hwnd_raw as *mut _),
            WM_TRAY_NOTIFY,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

struct AppState {
    hwnd: HWND,
    hinst: HINSTANCE,
    tray: Option<TrayIcon>,
    config: Rc<RefCell<Config>>,
    active_overlay: Option<HWND>,
    kb_hook: Option<HHOOK>,
    /// Hotkeys that could not be registered globally and are matched by the
    /// low-level keyboard hook instead, together with the message to post.
    hook_hotkeys: Vec<(Hotkey, u32)>,
}

fn main() {
    unsafe {
        // Enable Per-Monitor DPI Awareness v2 so captures & UI are 1:1 native pixels
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // Single-instance mutex
        let _mutex = CreateMutexW(None, false, w!("Local\\RustShotSingleInstanceMutex"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Already running: instead of exiting silently, ask the running
            // instance to open a capture (double-clicking the exe is the
            // natural way users try to "bring it back").
            if let Ok(host) = FindWindowW(HOST_CLASS, PCWSTR::null()) {
                if !host.is_invalid() {
                    let _ = PostMessageW(host, WM_TRIGGER_CAPTURE, WPARAM(0), LPARAM(0));
                }
            }
            return;
        }

        let Ok(hinst_mod) = GetModuleHandleW(None) else {
            return;
        };
        let hinst: HINSTANCE = hinst_mod.into();

        let wc = WNDCLASSW {
            lpfnWndProc: Some(host_wnd_proc),
            hInstance: hinst,
            lpszClassName: HOST_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let state = Box::new(AppState {
            hwnd: HWND::default(),
            hinst,
            tray: None,
            config: Rc::new(RefCell::new(Config::load())),
            active_overlay: None,
            kb_hook: None,
            hook_hotkeys: Vec::new(),
        });
        let state_ptr = Box::into_raw(state);

        let Ok(hwnd) = CreateWindowExW(
            Default::default(),
            HOST_CLASS,
            w!("RustShotHost"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            Some(state_ptr as *const _),
        ) else {
            drop(Box::from_raw(state_ptr));
            return;
        };

        let app = &mut *state_ptr;
        app.tray = TrayIcon::new(hwnd).ok();

        // Register the configured hotkeys; anything Windows refuses falls back
        // to the low-level keyboard hook inside reload_hotkeys().
        app.reload_hotkeys();

        let mut msg = MSG::default();
        loop {
            // GetMessageW returns 0 on WM_QUIT and -1 on error; only a
            // positive value means "message retrieved".
            if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn low_level_kb_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code == HC_ACTION as i32
        && lparam.0 != 0
        && (wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN)
    {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let target = HOOK_TARGET_HWND.load(Ordering::SeqCst);
        if target != 0 {
            let hwnd = HWND(target as *mut _);
            // try_lock: if the host thread currently holds the snapshot (it
            // was interrupted mid-reload), skip this key instead of
            // deadlocking on a non-reentrant mutex or racing the Vec.
            if let Ok(guard) = HOOK_HOTKEYS.try_lock() {
                for &(hotkey, trigger) in guard.iter() {
                    if hotkey.vk == kb.vkCode && hotkey_modifiers_held(hotkey) {
                        let _ = PostMessageW(hwnd, trigger, WPARAM(0), LPARAM(0));
                        return LRESULT(1); // Swallow so another tool doesn't hijack it
                    }
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// Whether the modifier keys currently held down exactly match `hotkey`.
fn hotkey_modifiers_held(hotkey: Hotkey) -> bool {
    let down = |vk: u32| unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 };
    down(VK_CONTROL.0 as u32) == hotkey.ctrl
        && down(VK_MENU.0 as u32) == hotkey.alt
        && down(VK_SHIFT.0 as u32) == hotkey.shift
        && (down(VK_LWIN.0 as u32) || down(VK_RWIN.0 as u32)) == hotkey.win
}

fn hotkey_modifiers(hotkey: Hotkey) -> HOT_KEY_MODIFIERS {
    let mut mods = MOD_NOREPEAT.0;
    if hotkey.ctrl {
        mods |= MOD_CONTROL.0;
    }
    if hotkey.alt {
        mods |= MOD_ALT.0;
    }
    if hotkey.shift {
        mods |= MOD_SHIFT.0;
    }
    if hotkey.win {
        mods |= MOD_WIN.0;
    }
    HOT_KEY_MODIFIERS(mods)
}

impl AppState {
    /// Registers the configured hotkeys, replacing any previous registration.
    fn reload_hotkeys(&mut self) {
        unsafe {
            for id in [HOTKEY_CAPTURE, HOTKEY_FULLSCREEN, HOTKEY_WINDOW] {
                let _ = UnregisterHotKey(self.hwnd, id);
            }
            if let Some(hook) = self.kb_hook.take() {
                let _ = UnhookWindowsHookEx(hook);
            }
        }
        self.hook_hotkeys.clear();

        let entries = {
            let cfg = self.config.borrow();
            [
                (
                    HOTKEY_CAPTURE,
                    cfg.hotkey_opt(HotkeyAction::Capture),
                    WM_TRIGGER_CAPTURE,
                ),
                (
                    HOTKEY_FULLSCREEN,
                    cfg.hotkey_opt(HotkeyAction::Fullscreen),
                    WM_TRIGGER_FULLSCREEN,
                ),
                (
                    HOTKEY_WINDOW,
                    cfg.hotkey_opt(HotkeyAction::Window),
                    WM_TRIGGER_WINDOW,
                ),
            ]
        };

        for (id, hotkey, trigger) in entries {
            // Disabled hotkeys are simply not registered at all.
            let Some(hotkey) = hotkey else {
                continue;
            };
            let registered = unsafe {
                RegisterHotKey(self.hwnd, id, hotkey_modifiers(hotkey), hotkey.vk).is_ok()
            };
            if !registered {
                self.hook_hotkeys.push((hotkey, trigger));
            }
        }

        {
            let mut guard = HOOK_HOTKEYS.lock().unwrap_or_else(|e| e.into_inner());
            *guard = self.hook_hotkeys.clone();
        }
        if !self.hook_hotkeys.is_empty() {
            HOOK_TARGET_HWND.store(self.hwnd.0 as isize, Ordering::SeqCst);
            match unsafe {
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_kb_proc), self.hinst, 0)
            } {
                Ok(hook) => self.kb_hook = Some(hook),
                Err(_) => {
                    HOOK_TARGET_HWND.store(0, Ordering::SeqCst);
                    if let Ok(mut guard) = HOOK_HOTKEYS.lock() {
                        guard.clear();
                    }
                }
            }
        } else {
            HOOK_TARGET_HWND.store(0, Ordering::SeqCst);
        }
    }

    /// Returns false while an overlay is already open.
    fn no_active_overlay(&mut self) -> bool {
        if let Some(ov) = self.active_overlay {
            if unsafe { IsWindow(ov).as_bool() } {
                return false;
            }
            self.active_overlay = None;
        }
        true
    }

    fn open_overlay_capture(
        &mut self,
        cap: crate::capture::ScreenCapture,
        initial: Option<RectI>,
        show_settings: bool,
    ) {
        let host_hwnd_raw = self.hwnd.0 as isize;
        match open_overlay(
            cap,
            Rc::clone(&self.config),
            initial,
            show_settings,
            move |note| match note {
            OverlayNotification::Info(msg) => {
                enqueue_tray_notification(host_hwnd_raw, "RustShot".into(), msg, false);
            }
            OverlayNotification::Error(msg) => {
                enqueue_tray_notification(host_hwnd_raw, "RustShot — Ошибка".into(), msg, true);
            }
            OverlayNotification::HotkeysChanged => unsafe {
                let _ = PostMessageW(
                    HWND(host_hwnd_raw as *mut _),
                    WM_RELOAD_HOTKEYS,
                    WPARAM(0),
                    LPARAM(0),
                );
            },
        }) {
            Ok(ov_hwnd) => self.active_overlay = Some(ov_hwnd),
            Err(e) => {
                if let Some(ref tray) = self.tray {
                    tray.notify("RustShot — Ошибка", &e, true);
                }
            }
        }
    }

    fn trigger_capture(&mut self) {
        if !self.no_active_overlay() {
            return;
        }
        match capture_virtual_screen() {
            Ok(cap) => self.open_overlay_capture(cap, None, false),
            Err(e) => {
                if let Some(ref tray) = self.tray {
                    tray.notify("RustShot — Ошибка захвата", &e, true);
                }
            }
        }
    }

    /// Captures the screen with the foreground window pre-selected.
    fn trigger_window_capture(&mut self) {
        if !self.no_active_overlay() {
            return;
        }
        let Some((wx, wy, ww, wh)) = foreground_window_rect() else {
            if let Some(ref tray) = self.tray {
                tray.notify("RustShot", "Не удалось определить активное окно", true);
            }
            return;
        };
        match capture_virtual_screen() {
            Ok(cap) => {
                let x = (wx - cap.origin_x).clamp(0, cap.width as i32);
                let y = (wy - cap.origin_y).clamp(0, cap.height as i32);
                let w = ww.min(cap.width as i32 - x).max(0);
                let h = wh.min(cap.height as i32 - y).max(0);
                let sel = if w > 0 && h > 0 {
                    Some(RectI::new(x, y, w, h))
                } else {
                    None
                };
                self.open_overlay_capture(cap, sel, false);
            }
            Err(e) => {
                if let Some(ref tray) = self.tray {
                    tray.notify("RustShot — Ошибка захвата", &e, true);
                }
            }
        }
    }

    /// Opens the overlay over the full screen with the hotkey settings popup
    /// already shown (tray menu entry point).
    fn trigger_settings(&mut self) {
        if !self.no_active_overlay() {
            return;
        }
        match capture_virtual_screen() {
            Ok(cap) => {
                let sel = RectI::new(0, 0, cap.width as i32, cap.height as i32);
                self.open_overlay_capture(cap, Some(sel), true);
            }
            Err(e) => {
                if let Some(ref tray) = self.tray {
                    tray.notify("RustShot — Ошибка захвата", &e, true);
                }
            }
        }
    }

    fn trigger_fullscreen_quick_save(&mut self) {
        match capture_virtual_screen() {
            Ok(cap) => {
                let cfg = self.config.borrow();
                match quick_save_screenshot(&cfg, cap.width, cap.height, &cap.rgba) {
                    Ok(path) => {
                        if let Some(ref tray) = self.tray {
                            tray.notify(
                                "RustShot — Скриншот сохранён",
                                &path.display().to_string(),
                                false,
                            );
                        }
                    }
                    Err(e) => {
                        if let Some(ref tray) = self.tray {
                            tray.notify("RustShot — Ошибка сохранения", &e, true);
                        }
                    }
                }
            }
            Err(e) => {
                if let Some(ref tray) = self.tray {
                    tray.notify("RustShot — Ошибка захвата", &e, true);
                }
            }
        }
    }

    fn handle_menu_command(&mut self, id: usize) {
        match id {
            MENU_CAPTURE => self.trigger_capture(),
            MENU_FULLSCREEN => self.trigger_fullscreen_quick_save(),
            MENU_WINDOW => self.trigger_window_capture(),
            MENU_HOTKEYS => self.trigger_settings(),
            MENU_OPEN_FOLDER => {
                let dir = self.config.borrow().save_dir.clone();
                if let Err(e) = open_folder_in_explorer(&dir) {
                    if let Some(ref tray) = self.tray {
                        tray.notify("RustShot — Ошибка", &e, true);
                    }
                }
            }
            MENU_CHANGE_FOLDER => {
                let current = self.config.borrow().save_dir.clone();
                if let Some(new_dir) = pick_folder_dialog(self.hwnd, &current) {
                    let save_result = {
                        let mut cfg = self.config.borrow_mut();
                        cfg.save_dir = new_dir.clone();
                        cfg.save()
                    };
                    if let Some(ref tray) = self.tray {
                        match save_result {
                            Ok(()) => tray.notify(
                                "RustShot",
                                &format!("Папка сохранения: {}", new_dir.display()),
                                false,
                            ),
                            Err(e) => tray.notify(
                                "RustShot — Ошибка",
                                &format!(
                                    "Папка будет действовать только до перезапуска (не удалось сохранить настройки: {e})"
                                ),
                                true,
                            ),
                        }
                    }
                }
            }
            MENU_AUTOSTART => {
                let next = !is_autostart_enabled();
                match set_autostart(next) {
                    Ok(()) => {
                        if let Some(ref tray) = self.tray {
                            let msg = if next {
                                "Автозапуск с Windows включён"
                            } else {
                                "Автозапуск с Windows выключен"
                            };
                            tray.notify("RustShot", msg, false);
                        }
                    }
                    Err(e) => {
                        if let Some(ref tray) = self.tray {
                            tray.notify("RustShot — Ошибка", &e, true);
                        }
                    }
                }
            }
            // Defer destruction to the message loop (see WM_CLOSE): a direct
            // DestroyWindow here would re-enter host_wnd_proc with
            // WM_NCDESTROY and free AppState under the current handler.
            MENU_EXIT => unsafe {
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            _ => {}
        }
    }
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        let ptr = cs.lpCreateParams as *mut AppState;
        if !ptr.is_null() {
            (*ptr).hwnd = hwnd;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let app = &mut *ptr;

    match msg {
        WM_HOTKEY => {
            match wparam.0 as i32 {
                HOTKEY_CAPTURE => app.trigger_capture(),
                HOTKEY_FULLSCREEN => app.trigger_fullscreen_quick_save(),
                HOTKEY_WINDOW => app.trigger_window_capture(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_TRIGGER_CAPTURE => {
            app.trigger_capture();
            LRESULT(0)
        }
        WM_TRIGGER_FULLSCREEN => {
            app.trigger_fullscreen_quick_save();
            LRESULT(0)
        }
        WM_TRIGGER_WINDOW => {
            app.trigger_window_capture();
            LRESULT(0)
        }
        WM_RELOAD_HOTKEYS => {
            app.reload_hotkeys();
            LRESULT(0)
        }
        WM_TRAY_NOTIFY => {
            if let Ok(mut q) = PENDING_NOTIFICATIONS.lock() {
                if let Some(ref tray) = app.tray {
                    for (title, msg, is_err) in q.drain(..) {
                        tray.notify(&title, &msg, is_err);
                    }
                } else {
                    q.clear();
                }
            }
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP {
                app.trigger_capture();
            } else if ev == WM_RBUTTONUP {
                if let Some(ref tray) = app.tray {
                    tray.show_context_menu();
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            app.handle_menu_command(id);
            LRESULT(0)
        }
        WM_CLOSE => {
            // Do not touch `app` after DestroyWindow: WM_NCDESTROY frees it.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let _ = UnregisterHotKey(hwnd, HOTKEY_CAPTURE);
            let _ = UnregisterHotKey(hwnd, HOTKEY_FULLSCREEN);
            let _ = UnregisterHotKey(hwnd, HOTKEY_WINDOW);
            if let Some(hook) = app.kb_hook.take() {
                let _ = UnhookWindowsHookEx(hook);
            }
            HOOK_TARGET_HWND.store(0, Ordering::SeqCst);
            if let Ok(mut guard) = HOOK_HOTKEYS.lock() {
                guard.clear();
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
