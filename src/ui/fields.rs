//! Text boxes are real Windows edit controls, so typing, selection, input methods and screen
//! readers work as everywhere else. The rounded box around each one is drawn by us.

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::EM_SETCUEBANNER;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::canvas::Rect;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Search,
    Recipient,
    Composer,
    Title,
    Family,
    Given,
    Phone,
    Address,
    Note,
    Ussd,
    UssdName,
    UssdAnswer,
    ScheduleDate,
    ScheduleTime,
}

const ALL: [(Field, &str, bool); 14] = [
    (Field::Search, "Search name or number...", false),
    (Field::Recipient, "+84... or 0...", false),
    (Field::Composer, "Type a message...", true),
    (Field::Title, "Mr / Ms / Dr / Prof.", false),
    (Field::Family, "Nguyen", false),
    (Field::Given, "Van Tu", false),
    (Field::Phone, "+84... or 0...", false),
    (Field::Address, "Street, ward, city...", true),
    (Field::Note, "Notes about this person...", true),
    (Field::Ussd, "*101#", false),
    (Field::UssdName, "Name (optional)", false),
    (Field::UssdAnswer, "Your answer, e.g. 1", false),
    (Field::ScheduleDate, "dd/mm/yyyy", false),
    (Field::ScheduleTime, "hh:mm", false),
];

pub const CONTACT_FIELDS: [(Field, &str, f32); 6] = [
    (Field::Title, "Title", 1.0),
    (Field::Family, "Family name", 1.0),
    (Field::Given, "Given name", 1.0),
    (Field::Phone, "Phone number", 1.0),
    (Field::Address, "Address", 2.4),
    (Field::Note, "Note", 3.6),
];

/// Empty multi-line boxes get no cue banner from Windows, so draw one.
unsafe extern "system" fn placeholder(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    text: usize,
) -> LRESULT {
    unsafe {
        let result = DefSubclassProc(window, message, wparam, lparam);
        if message == WM_PAINT && GetWindowTextLengthW(window) == 0 && GetFocus() != window {
            let dc = GetDC(Some(window));
            let font = SendMessageW(window, WM_GETFONT, None, None);
            let previous = SelectObject(dc, HGDIOBJ(font.0 as _));
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x8A8A8A));
            let mut area = RECT::default();
            let _ = GetClientRect(window, &mut area);
            let mut units: Vec<u16> = ALL[text].1.encode_utf16().collect();
            DrawTextW(dc, &mut units, &mut area, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
            SelectObject(dc, previous);
            ReleaseDC(Some(window), dc);
        } else if matches!(message, WM_SETFOCUS | WM_KILLFOCUS) {
            let _ = InvalidateRect(Some(window), None, true);
        }
        result
    }
}

pub struct Fields {
    windows: Vec<HWND>,
    shown: Vec<Option<(i32, i32, i32, i32)>>,
    font: HFONT,
}

impl Fields {
    pub fn create(parent: HWND) -> Result<Self> {
        let mut windows = Vec::new();
        for (index, (_, cue, multiline)) in ALL.iter().enumerate() {
            let kind = if *multiline { ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN } else { ES_AUTOHSCROLL };
            let style = WS_CHILD | WS_TABSTOP | WINDOW_STYLE(kind as u32);
            let window = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("EDIT"),
                    PCWSTR::null(),
                    style,
                    0,
                    0,
                    0,
                    0,
                    Some(parent),
                    Some(HMENU((index + 100) as _)),
                    None,
                    None,
                )?
            };
            if *multiline {
                unsafe { let _ = SetWindowSubclass(window, Some(placeholder), 1, index); }
            } else {
                let cue = HSTRING::from(*cue);
                unsafe { SendMessageW(window, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.as_ptr() as _))) };
            }
            windows.push(window);
        }
        let shown = vec![None; windows.len()];
        Ok(Self { windows, shown, font: HFONT::default() })
    }

    pub fn handle(&self, field: Field) -> HWND {
        self.windows[field as usize]
    }

    pub fn of(&self, window: HWND) -> Option<Field> {
        self.windows.iter().position(|w| *w == window).map(|i| ALL[i].0)
    }

    pub fn text(&self, field: Field) -> String {
        let window = self.handle(field);
        unsafe {
            let mut buffer = vec![0u16; GetWindowTextLengthW(window) as usize + 1];
            let length = GetWindowTextW(window, &mut buffer) as usize;
            String::from_utf16_lossy(&buffer[..length]).replace("\r\n", "\n")
        }
    }

    pub fn set_text(&self, field: Field, text: &str) {
        let text = HSTRING::from(text.replace("\r\n", "\n").replace('\n', "\r\n"));
        unsafe { let _ = SetWindowTextW(self.handle(field), &text); }
    }

    /// Replaces the selection, as typing would.
    pub fn insert(&self, field: Field, text: &str) {
        let text = HSTRING::from(text);
        unsafe {
            SendMessageW(
                self.handle(field),
                windows::Win32::UI::Controls::EM_REPLACESEL,
                Some(WPARAM(1)),
                Some(LPARAM(text.as_ptr() as _)),
            )
        };
    }

    pub fn focus(&self, field: Field) {
        unsafe { let _ = SetFocus(Some(self.handle(field))); }
    }

    pub fn set_font(&mut self, pixels: i32) {
        let font = unsafe {
            CreateFontW(
                -pixels,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            )
        };
        for window in &self.windows {
            unsafe { SendMessageW(*window, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1))) };
        }
        if !self.font.is_invalid() {
            unsafe { let _ = DeleteObject(self.font.into()); }
        }
        self.font = font;
    }

    /// Shows exactly the fields in `wanted`, each inside its box (in DIPs).
    pub fn place(&mut self, wanted: &[(Field, Rect)], scale: f32) {
        for (index, window) in self.windows.clone().into_iter().enumerate() {
            let target = wanted.iter().find(|(f, _)| *f as usize == index).map(|(_, r)| {
                let px = |v: f32| (v * scale).round() as i32;
                (px(r.x), px(r.y), px(r.w), px(r.h))
            });
            if target == self.shown[index] {
                continue;
            }
            unsafe {
                match target {
                    Some((x, y, w, h)) => {
                        let _ = SetWindowPos(window, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                        let _ = InvalidateRect(Some(window), None, true);
                    }
                    None => {
                        let _ = ShowWindow(window, SW_HIDE);
                    }
                }
            }
            self.shown[index] = target;
        }
    }
}
