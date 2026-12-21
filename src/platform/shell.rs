//! Tray icon, notifications, sound and start with Windows.

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, WM_APP};

/// Mouse events on the tray icon arrive as this message.
pub const TRAY_MESSAGE: u32 = WM_APP + 1;

const APP_ID: &str = "SimpleSMS.Desktop";
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Simple SMS");
static SOUND: &[u8] = include_bytes!("../../assets/sms-received.wav");

fn tray_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, ..Default::default() }
}

pub fn add_tray_icon(window: HWND) {
    let mut data = tray_data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = TRAY_MESSAGE;
    for (to, from) in data.szTip.iter_mut().zip("Simple SMS".encode_utf16()) {
        *to = from;
    }
    unsafe {
        if let Ok(module) = GetModuleHandleW(None) {
            data.hIcon = LoadIconW(Some(module.into()), PCWSTR(1 as _)).unwrap_or_default();
        }
        // Fails only without a shell, where there is no tray to show it in.
        let _ = Shell_NotifyIconW(NIM_ADD, &data);
    }
}

pub fn remove_tray_icon(window: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &tray_data(window));
    }
}

fn set_registry_text(key: PCWSTR, name: PCWSTR, value: &str) -> bool {
    let data: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let status = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(data.as_ptr().cast()), (data.len() * 2) as u32)
    };
    status == ERROR_SUCCESS
}

/// Windows drops notifications from a program that has no registered display name.
pub fn register_notifications() {
    let key = HSTRING::from(format!("Software\\Classes\\AppUserModelId\\{APP_ID}"));
    set_registry_text(PCWSTR(key.as_ptr()), w!("DisplayName"), "Simple SMS");
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(APP_ID));
    }
}

fn escape(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            c => c.to_string(),
        })
        .collect()
}

fn show_toast(title: &str, body: &str) -> Result<()> {
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual>\
         <audio silent=\"true\"/></toast>",
        escape(title),
        escape(body)
    )))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)
}

/// Shows a banner and plays the app's own sound.
pub fn notify(title: &str, body: &str) -> Result<()> {
    let shown = show_toast(title, body);
    unsafe {
        // The sound is compiled in, so it stays valid while playing asynchronously.
        let _ = PlaySoundW(PCWSTR(SOUND.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
    shown
}

pub fn starts_with_windows() -> bool {
    let status = unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, RRF_RT_REG_SZ, None, None, None) };
    status == ERROR_SUCCESS
}

pub fn set_start_with_windows(on: bool) -> bool {
    if on {
        let Ok(exe) = std::env::current_exe() else { return false };
        set_registry_text(RUN_KEY, RUN_VALUE, &format!("\"{}\" --hidden", exe.display()))
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE) == ERROR_SUCCESS }
    }
}
