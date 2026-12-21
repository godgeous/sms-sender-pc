#![windows_subsystem = "windows"]

mod platform;
mod ui;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use simplesms::queue::{Queue, SharedRepo, Timing};
use simplesms::repo::Repo;
use simplesms::send::SendResult;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM};
use windows::Win32::Globalization::GetUserDefaultGeoName;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

use platform::modem::{Modem, ModemEvent};
use ui::app::{App, Event, Overlay, Scroll};
use ui::{canvas::Canvas, fields::Fields, theme, window};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| arguments.iter().any(|a| a == flag);
    let demo = has("--demo") || std::env::var("SIMPLESMS_DEMO").is_ok_and(|v| v == "1");
    if let Err(error) = run(demo, has("--hidden")) {
        unsafe {
            MessageBoxW(None, &HSTRING::from(error), w!("Simple SMS could not start"), MB_OK | MB_ICONERROR);
        }
    }
}

fn region_calling_code() -> &'static str {
    let mut name = [0u16; 16];
    let length = unsafe { GetUserDefaultGeoName(&mut name) };
    let iso = String::from_utf16_lossy(&name[..(length.max(1) - 1) as usize]);
    simplesms::calling_codes::for_region(&iso).unwrap_or("")
}

fn run(demo: bool, hidden: bool) -> Result<(), String> {
    let fail = |e: windows::core::Error| e.message();
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(fail)? };

    // One real copy at a time: two would compete for incoming messages. Demo never touches
    // the modem, so it may run beside the real one.
    let _instance = if demo {
        None
    } else {
        let mutex = unsafe { CreateMutexW(None, false, w!("Local\\SimpleSMS.Rust")) }.map_err(fail)?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            if let Ok(other) = unsafe { FindWindowW(window::CLASS, None) } {
                unsafe { let _ = PostMessageW(Some(other), window::WM_SHOW_APP, WPARAM(0), LPARAM(0)); }
            }
            return Ok(());
        }
        Some(mutex)
    };

    let data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or("LOCALAPPDATA is not set")?;
    let path = std::env::var_os("SIMPLESMS_DB")
        .map(PathBuf::from)
        .unwrap_or_else(|| data.join(if demo { "smsmanager-demo.db" } else { "smsmanager.db" }));
    let mut repo = Repo::open(&path, region_calling_code()).map_err(|e| format!("{}: {e}", path.display()))?;
    if demo {
        simplesms::demo::seed(&mut repo).map_err(|e| e.to_string())?;
    }
    let repo: SharedRepo = Arc::new(Mutex::new(repo));

    let main_window = window::create(hidden).map_err(fail)?;
    let handle = main_window.0 as isize;
    let (sender, events) = channel();
    window::set_event_sender(sender.clone());

    let modem = (!demo).then(|| {
        let sender = Mutex::new(sender.clone());
        let notify = Arc::new(move |event: ModemEvent| {
            let sender = sender.lock().unwrap_or_else(|p| p.into_inner());
            window::post(handle, &sender, Event::Modem(event));
        });
        Modem::new(repo.clone(), notify)
    });

    let send_with = modem.clone();
    let queue_sender = sender.clone();
    let queue = Queue::start(
        repo.clone(),
        Timing::default(),
        move |message| match &send_with {
            Some(modem) => modem.send(message),
            None => SendResult::NotReady("Demo mode: nothing is sent.".into()),
        },
        move || window::post(handle, &queue_sender, Event::Queue),
    )
    .map_err(|e| e.to_string())?;

    if let Some(modem) = modem.clone() {
        std::thread::spawn(move || loop {
            modem.connect();
            std::thread::sleep(Duration::from_secs(30));
        });
    }

    shell_setup(main_window);
    let mut app = App {
        window: main_window,
        canvas: Canvas::new().map_err(fail)?,
        fields: Fields::create(main_window).map_err(fail)?,
        repo: repo.clone(),
        queue,
        modem,
        events,
        theme: theme::get("Windows"),
        theme_name: "Windows".into(),
        text_size: 15.0,
        panel_width: 320.0,
        panel_visible: true,
        composer_height: 96.0,
        dpi: unsafe { GetDpiForWindow(main_window) } as f32,
        contacts_view: false,
        threads: Vec::new(),
        contacts: Vec::new(),
        selected: None,
        composing_new: false,
        marked_threads: BTreeSet::new(),
        messages: Vec::new(),
        marked_messages: BTreeSet::new(),
        editing: None,
        contact_status: String::new(),
        status: String::new(),
        notice: String::new(),
        ussd: Default::default(),
        schedule_error: String::new(),
        overlay: Overlay::None,
        scroll: Scroll::default(),
        dragging: None,
        hits: Vec::new(),
    };
    app.load_preferences();
    window::restyle(&mut app);
    app.refresh();
    window::APP.with(|a| *a.borrow_mut() = Some(app));
    window::arm_read_timer(main_window);
    window::invalidate(main_window);

    window::run(main_window);

    // Stops the queue thread cleanly before the process ends.
    window::APP.with(|a| a.borrow_mut().take());
    Ok(())
}

fn shell_setup(main_window: windows::Win32::Foundation::HWND) {
    platform::shell::register_notifications();
    platform::shell::add_tray_icon(main_window);
}
