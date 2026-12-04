use crate::windows::wide;
use serde::{Deserialize, Serialize};
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
};

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    Light,
    Dark,
    #[default]
    System,
}

impl Theme {
    pub const OPTIONS: [(Self, &'static str); 3] = [
        (Self::Light, "Sáng"),
        (Self::Dark, "Tối"),
        (Self::System, "Hệ thống"),
    ];

    pub fn dark(self) -> bool {
        match self {
            Self::Light => false,
            Self::Dark => true,
            Self::System => {
                let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
                let mut light = 1_u32;
                let mut length = size_of::<u32>() as u32;
                let result = unsafe {
                    RegGetValueW(
                        HKEY_CURRENT_USER,
                        key.as_ptr(),
                        wide("AppsUseLightTheme").as_ptr(),
                        RRF_RT_REG_DWORD,
                        null_mut(),
                        (&mut light as *mut u32).cast(),
                        &mut length,
                    )
                };
                result == ERROR_SUCCESS && light == 0
            }
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    #[default]
    Teal,
    Blue,
    Purple,
    Amber,
}

impl Accent {
    pub const OPTIONS: [(Self, &'static str); 4] = [
        (Self::Teal, "Xanh ngọc"),
        (Self::Blue, "Xanh lam"),
        (Self::Purple, "Tím"),
        (Self::Amber, "Hổ phách"),
    ];

    fn colors(self, dark: bool) -> (u32, u32, u32) {
        match (self, dark) {
            (Self::Teal, false) => (0x0d6862, 0xd7eeea, 0x09534e),
            (Self::Teal, true) => (0x79d9c8, 0x224442, 0xa1e8dc),
            (Self::Blue, false) => (0x265da7, 0xe0edff, 0x194983),
            (Self::Blue, true) => (0x9dc5ff, 0x253c55, 0xc0d9ff),
            (Self::Purple, false) => (0x7249a6, 0xf0e8fa, 0x5b348d),
            (Self::Purple, true) => (0xcdb1f6, 0x413151, 0xe4d2ff),
            (Self::Amber, false) => (0x8d530a, 0xfaebd5, 0x704005),
            (Self::Amber, true) => (0xffcb83, 0x4a3924, 0xffdfa7),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub dark: bool,
    pub canvas: u32,
    pub sidebar: u32,
    pub surface: u32,
    pub field: u32,
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub tint: u32,
    pub pressed: u32,
    pub on_accent: u32,
    pub error: u32,
}

impl Palette {
    pub fn new(theme: Theme, color: Accent) -> Self {
        let dark = theme.dark();
        let (accent, tint, pressed) = color.colors(dark);
        let (canvas, sidebar, surface, field, line, text, muted, error) = if dark {
            (
                0x151d21, 0x10181c, 0x1d282d, 0x172126, 0x37484e, 0xe9f3f5, 0xa3b9be, 0xffa6aa,
            )
        } else {
            (
                0xf6f9f9, 0xe9f2f2, 0xffffff, 0xf6f9fa, 0xd6e2e4, 0x192d32, 0x4c666d, 0xa03438,
            )
        };
        Self {
            dark,
            canvas,
            sidebar,
            surface,
            field,
            line,
            text,
            muted,
            accent,
            tint,
            pressed,
            on_accent: if dark { 0x15262a } else { 0xffffff },
            error,
        }
    }

    pub fn swatch(self, accent: Accent) -> u32 {
        accent.colors(self.dark).0
    }
}
