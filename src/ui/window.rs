//! The Win32 window: creation, messages, menus, dialogs and the tray.

use std::cell::{Cell, RefCell};
use std::sync::mpsc::Sender;

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::app::{App, Event, Hit, Overlay};
use super::fields::Field;
use crate::platform::{shell, ussd};

pub const CLASS: PCWSTR = w!("SimpleSMS.Rust.Window");
/// Another thread has queued an event.
pub const WM_EVENTS: u32 = WM_APP + 2;
/// Show the window, sent by a second copy of the app.
pub const WM_SHOW_APP: u32 = WM_APP + 3;
const WM_FOCUS_FIELD: u32 = WM_APP + 4;
const READ_TIMER: usize = 1;

thread_local! {
    pub static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static EVENTS: RefCell<Option<Sender<Event>>> = const { RefCell::new(None) };
    static MAIN_WINDOW: Cell<isize> = const { Cell::new(0) };
    /// Colours for edit controls, readable while the app is borrowed.
    static FIELD_COLOURS: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
    static FIELD_BRUSH: Cell<(u32, isize)> = const { Cell::new((u32::MAX, 0)) };
}

pub fn set_event_sender(sender: Sender<Event>) {
    EVENTS.with(|e| *e.borrow_mut() = Some(sender));
}

/// Posts an event from any thread.
pub fn post(window: isize, sender: &Sender<Event>, event: Event) {
    if sender.send(event).is_ok() {
        // Fails only once the window is gone, when nobody is left to tell.
        unsafe { let _ = PostMessageW(Some(HWND(window as _)), WM_EVENTS, WPARAM(0), LPARAM(0)); }
    }
}

/// Starts a USSD conversation whose replies come back as events tagged with `id`.
pub fn start_ussd(id: u64, code: String, demo: bool) -> Option<ussd::Handle> {
    let sender = EVENTS.with(|e| e.borrow().clone())?;
    let window = MAIN_WINDOW.get();
    Some(ussd::start(code, demo, move |outcome, done| post(window, &sender, Event::Ussd(id, outcome, done))))
}

pub fn arm_read_timer(window: HWND) {
    unsafe { SetTimer(Some(window), READ_TIMER, 2000, None) };
}

pub fn is_on_screen(window: HWND) -> bool {
    unsafe { IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() && GetForegroundWindow() == window }
}

/// Focus moves after the next paint, once the field has been shown.
pub fn focus_later(window: HWND, field: Field) {
    unsafe { let _ = PostMessageW(Some(window), WM_FOCUS_FIELD, WPARAM(field as usize), LPARAM(0)); }
}

pub fn invalidate(window: HWND) {
    unsafe { let _ = InvalidateRect(Some(window), None, false); }
}

fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| cell.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

pub fn create(hidden: bool) -> Result<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            w!("Simple SMS"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            None,
            Some(instance),
            None,
        )?;
        MAIN_WINDOW.set(window.0 as isize);
        let dpi = GetDpiForWindow(window) as i32;
        let _ = SetWindowPos(window, None, 0, 0, 1100 * dpi / 96, 760 * dpi / 96, SWP_NOMOVE | SWP_NOZORDER);
        if !hidden {
            let _ = ShowWindow(window, SW_SHOW);
        }
        Ok(window)
    }
}

/// Applies colours, fonts and the title bar after a theme, size or scale change.
pub fn restyle(app: &mut App) {
    let t = app.theme;
    FIELD_COLOURS.set((t.text, t.field));
    app.fields.set_font((app.text_size * app.dpi / 96.0).round() as i32);
    let dark = windows::core::BOOL::from(t.dark);
    unsafe {
        let _ = DwmSetWindowAttribute(app.window, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const windows::core::BOOL).cast(), 4);
        // The title bar takes the theme's colours. Windows 10 ignores these and keeps light or dark.
        for (attribute, colour) in [
            (DWMWA_CAPTION_COLOR, t.background),
            (DWMWA_TEXT_COLOR, t.text),
            (DWMWA_BORDER_COLOR, t.stroke),
        ] {
            let colour = colorref(colour);
            let _ = DwmSetWindowAttribute(app.window, attribute, (&colour as *const COLORREF).cast(), 4);
        }
        let _ = RedrawWindow(Some(app.window), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_ERASE);
    }
}

fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | (rgb >> 16))
}

fn field_brush(rgb: u32) -> HBRUSH {
    let (colour, brush) = FIELD_BRUSH.get();
    if colour == rgb {
        return HBRUSH(brush as _);
    }
    unsafe {
        if brush != 0 {
            let _ = DeleteObject(HGDIOBJ(brush as _));
        }
        let new = CreateSolidBrush(colorref(rgb));
        FIELD_BRUSH.set((rgb, new.0 as isize));
        new
    }
}

fn pressed(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) < 0 }
}

fn point(app: &App, lparam: LPARAM) -> (f32, f32) {
    let scale = 96.0 / app.dpi;
    ((lparam.0 as i16) as f32 * scale, ((lparam.0 >> 16) as i16) as f32 * scale)
}

fn hit_at(app: &App, x: f32, y: f32) -> Hit {
    app.hits
        .iter()
        .rev()
        .find(|(r, _)| r.contains(x, y))
        .map_or(Hit::Backdrop, |(_, h)| h.clone())
}

fn popup(window: HWND, items: &[(&str, bool)]) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (index, (label, checked)) in items.iter().enumerate() {
            let flags = if *checked { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(menu, flags, index + 1, &HSTRING::from(*label));
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this a tray menu does not close when clicking elsewhere.
        let _ = SetForegroundWindow(window);
        let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);
        (choice.0 as usize).checked_sub(1)
    }
}

/// Opens the project page in the user's browser.
pub fn open_website(window: HWND) {
    let url = w!("https://github.com/godgeous/sms-sender-pc");
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(Some(window), w!("open"), url, None, None, SW_SHOWNORMAL);
    }
}

pub fn copy_to_clipboard(window: HWND, text: &str) {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(Some(window)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2) {
            let target = GlobalLock(memory) as *mut u16;
            if !target.is_null() {
                std::ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
                let _ = GlobalUnlock(memory);
                const CF_UNICODETEXT: u32 = 13;
                if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))).is_err() {
                    let _ = GlobalFree(Some(memory));
                }
            }
        }
        let _ = CloseClipboard();
    }
}

pub fn show(window: HWND) {
    unsafe {
        let _ = ShowWindow(window, if IsIconic(window).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(window);
    }
    arm_read_timer(window);
    invalidate(window);
}

fn tray_menu(window: HWND) {
    let autostart = shell::starts_with_windows();
    let items = [
        ("Open Simple SMS", false),
        ("Start with Windows", autostart),
        ("Send a test notification", false),
        ("Exit", false),
    ];
    match popup(window, &items) {
        Some(0) => show(window),
        Some(1) => {
            if !shell::set_start_with_windows(!autostart) {
                with(|a| a.status = "Could not change the start with Windows setting.".into());
                invalidate(window);
            }
        }
        Some(2) => {
            let body = "Test notification - if you can see this, notifications are working.";
            if let Err(e) = shell::notify("Simple SMS", body) {
                with(|a| a.status = format!("Notification failed: {}", e.message()));
                invalidate(window);
            }
        }
        Some(3) => unsafe {
            let _ = DestroyWindow(window);
        },
        _ => {}
    }
}

fn paint(window: HWND) {
    let mut paint = PAINTSTRUCT::default();
    unsafe { BeginPaint(window, &mut paint) };
    with(|app| {
        let mut client = RECT::default();
        if unsafe { GetClientRect(window, &mut client) }.is_err() {
            return;
        }
        let (width, height) = (client.right as u32, client.bottom as u32);
        if width == 0 || height == 0 {
            return;
        }
        if app.canvas.begin(window, width, height, app.dpi, app.theme.background).is_ok() {
            let scale = 96.0 / app.dpi;
            app.render(width as f32 * scale, height as f32 * scale);
            app.canvas.end();
        }
    });
    unsafe { let _ = EndPaint(window, &paint); }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => paint(window),
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => {
            with(|a| a.canvas.resize((lparam.0 & 0xFFFF) as u32, ((lparam.0 >> 16) & 0xFFFF) as u32));
            invalidate(window);
        }
        WM_GETMINMAXINFO => unsafe {
            let dpi = GetDpiForWindow(window) as i32;
            let info = &mut *(lparam.0 as *mut MINMAXINFO);
            info.ptMinTrackSize = POINT { x: 820 * dpi / 96, y: 520 * dpi / 96 };
        },
        WM_DPICHANGED => {
            with(|a| {
                a.dpi = (wparam.0 & 0xFFFF) as f32;
                a.canvas.discard();
                restyle(a);
            });
            unsafe {
                let r = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(window, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        WM_SETTINGCHANGE => {
            // Follows a switch between light and dark.
            with(|a| {
                if a.theme_name == "Windows" {
                    a.set_theme("Windows");
                    restyle(a);
                }
            });
        }
        WM_LBUTTONDOWN => {
            unsafe { let _ = SetFocus(Some(window)); }
            with(|a| {
                let (x, y) = point(a, lparam);
                let hit = hit_at(a, x, y);
                a.click(hit, pressed(VK_CONTROL), pressed(VK_SHIFT));
            });
            if with(|a| a.dragging.is_some()) == Some(true) {
                unsafe { SetCapture(window) };
            }
            invalidate(window);
        }
        WM_RBUTTONUP => {
            with(|a| {
                let (x, y) = point(a, lparam);
                if let Hit::Message(id) | Hit::Retry(id) = hit_at(a, x, y) {
                    a.overlay = Overlay::MessageMenu(id, x, y);
                }
            });
            invalidate(window);
        }
        WM_MOUSEMOVE => {
            let dragging = with(|a| {
                if a.dragging.is_none() {
                    return false;
                }
                let (x, y) = point(a, lparam);
                let mut client = RECT::default();
                if unsafe { GetClientRect(window, &mut client) }.is_ok() {
                    a.drag_to(x, y, client.bottom as f32 * 96.0 / a.dpi);
                }
                true
            });
            if dragging == Some(true) {
                invalidate(window);
            }
        }
        WM_LBUTTONUP => {
            with(|a| a.end_drag());
            unsafe { let _ = ReleaseCapture(); }
        }
        WM_SETCURSOR if wparam.0 == window.0 as usize => {
            let cursor = with(|a| {
                let mut at = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut at);
                    let _ = ScreenToClient(window, &mut at);
                }
                let scale = 96.0 / a.dpi;
                match hit_at(a, at.x as f32 * scale, at.y as f32 * scale) {
                    Hit::PanelSizer => IDC_SIZEWE,
                    Hit::ComposerSizer => IDC_SIZENS,
                    Hit::None | Hit::Backdrop => IDC_ARROW,
                    _ => IDC_HAND,
                }
            })
            .unwrap_or(IDC_ARROW);
            unsafe {
                SetCursor(LoadCursorW(None, cursor).ok());
            }
            return LRESULT(1);
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            with(|a| {
                let mut at = POINT { x: lparam.0 as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 };
                unsafe { let _ = ScreenToClient(window, &mut at); }
                let x = at.x as f32 * 96.0 / a.dpi;
                let step = notches * 60.0;
                let in_list = a.panel_visible && x < 12.0 + a.panel_width;
                if a.overlay == Overlay::Emoji {
                    a.scroll.emoji -= step;
                } else if a.overlay == Overlay::Ussd {
                    a.scroll.ussd -= step;
                } else if in_list {
                    a.scroll.list -= step;
                } else if a.contacts_view {
                    a.scroll.form -= step;
                } else {
                    a.scroll.thread += step;
                }
            });
            invalidate(window);
        }
        WM_COMMAND if (wparam.0 >> 16) as u32 == EN_CHANGE => {
            // Ignored when the app itself is setting the text, as it is then borrowed.
            let typed = with(|a| {
                let field = a.fields.of(HWND(lparam.0 as _));
                if field == Some(Field::Search) {
                    a.scroll.list = 0.0;
                }
                field.is_some()
            });
            if typed == Some(true) {
                invalidate(window);
            }
        }
        WM_CTLCOLOREDIT => {
            let (text, background) = FIELD_COLOURS.get();
            let dc = HDC(wparam.0 as _);
            unsafe {
                SetTextColor(dc, colorref(text));
                SetBkColor(dc, colorref(background));
            }
            return LRESULT(field_brush(background).0 as isize);
        }
        WM_TIMER if wparam.0 == READ_TIMER => {
            unsafe { let _ = KillTimer(Some(window), READ_TIMER); }
            with(|a| a.mark_read());
            invalidate(window);
        }
        WM_ACTIVATE if (wparam.0 & 0xFFFF) != 0 => arm_read_timer(window),
        WM_EVENTS => {
            with(|a| a.handle_events());
            invalidate(window);
        }
        WM_FOCUS_FIELD => {
            unsafe { let _ = UpdateWindow(window); }
            with(|a| {
                let field = [Field::Recipient, Field::Title, Field::UssdAnswer].into_iter().find(|f| *f as usize == wparam.0);
                if let Some(field) = field {
                    a.fields.focus(field);
                }
            });
        }
        WM_SHOW_APP => show(window),
        shell::TRAY_MESSAGE => match lparam.0 as u32 {
            WM_LBUTTONUP => show(window),
            WM_RBUTTONUP => tray_menu(window),
            _ => {}
        },
        // Closing hides to the tray: messages only arrive while the app runs.
        WM_CLOSE => unsafe {
            let _ = ShowWindow(window, SW_HIDE);
        },
        WM_DESTROY => {
            shell::remove_tray_icon(window);
            unsafe { PostQuitMessage(0) };
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// Runs until the window is destroyed.
pub fn run(window: HWND) {
    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            // Ctrl+Enter sends; plain Enter starts a new line.
            if message.message == WM_KEYDOWN && message.wParam.0 == VK_RETURN.0 as usize && pressed(VK_CONTROL) {
                with(|a| {
                    a.click(Hit::Send, false, false);
                });
                invalidate(window);
                continue;
            }
            // Enter in a USSD box does what the button beside it does.
            if message.message == WM_KEYDOWN && message.wParam.0 == VK_RETURN.0 as usize {
                let done = with(|a| {
                    let hit = match a.fields.of(message.hwnd) {
                        Some(Field::Ussd) => Hit::UssdSend,
                        Some(Field::UssdAnswer) => Hit::UssdAnswer,
                        Some(Field::UssdName) => Hit::UssdFavourite,
                        Some(Field::ScheduleDate | Field::ScheduleTime) => Hit::ScheduleConfirm,
                        _ => return false,
                    };
                    a.click(hit, false, false);
                    true
                });
                if done == Some(true) {
                    invalidate(window);
                    continue;
                }
            }
            if message.message == WM_KEYDOWN && message.wParam.0 == VK_ESCAPE.0 as usize {
                with(|a| a.overlay = Overlay::None);
                invalidate(window);
                continue;
            }
            if !IsDialogMessageW(window, &message).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}
