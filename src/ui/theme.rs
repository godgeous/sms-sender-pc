//! The colour themes of Simple SMS. "Windows" follows the system's light or dark setting.

use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

pub const NAMES: [&str; 6] = ["Windows", "Sage", "Dusk", "Harbour", "Clay", "Sand"];

/// Colours as 0xRRGGBB.
#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub background: u32,
    pub card: u32,
    pub stroke: u32,
    pub accent: u32,
    pub incoming: u32,
    pub outgoing: u32,
    pub field: u32,
    pub text: u32,
    pub secondary: u32,
}

#[allow(clippy::too_many_arguments)]
fn build(dark: bool, background: u32, card: u32, stroke: u32, accent: u32, incoming: u32, outgoing: u32) -> Theme {
    Theme {
        dark,
        background,
        card,
        stroke,
        accent,
        incoming,
        outgoing,
        field: if dark { mix(card, 0x000000, 20) } else { 0xFFFFFF },
        text: if dark { 0xFFFFFF } else { 0x1A1A1A },
        secondary: if dark { 0xC0C0C0 } else { 0x5C5C5C },
    }
}

/// `percent` of `over` laid on `base`.
pub fn mix(base: u32, over: u32, percent: u32) -> u32 {
    [16, 8, 0].iter().fold(0, |out, shift| {
        let (a, b) = ((base >> shift) & 255, (over >> shift) & 255);
        out | (((a * (100 - percent) + b * percent) / 100) << shift)
    })
}

fn system_is_light() -> bool {
    let mut value = 0u32;
    let mut size = 4u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            windows::core::w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    status.0 == 0 && value != 0
}

pub fn get(name: &str) -> Theme {
    match name {
        "Sage" => build(true, 0x1E2622, 0x27322C, 0x35443B, 0x5E8C6A, 0x3A4A40, 0x47705A),
        "Dusk" => build(true, 0x241F2B, 0x2F2938, 0x40374C, 0x8A6BA8, 0x443A51, 0x6C5488),
        "Harbour" => build(true, 0x1B242C, 0x24303A, 0x33434F, 0x4E86A6, 0x374854, 0x3C6C88),
        "Clay" => build(true, 0x2A211E, 0x362A26, 0x4A3A33, 0xB06A52, 0x4C3C35, 0x8F5442),
        "Sand" => build(false, 0xEFE7D6, 0xFBF7EE, 0xE0D3BA, 0x94703F, 0x6F675B, 0x8A6538),
        _ if system_is_light() => build(false, 0xF3F3F3, 0xFBFBFB, 0xE5E5E5, 0x0067C0, 0x3A3A3C, 0x2563EB),
        _ => build(true, 0x202020, 0x2B2B2B, 0x3A3A3A, 0x0078D4, 0x3A3A3C, 0x2563EB),
    }
}
