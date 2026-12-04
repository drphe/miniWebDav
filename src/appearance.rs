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
    Teal,
    Blue,
    #[default]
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
            (Self::Purple, false) => (0x5b45c5, 0xeee9ff, 0x4934a9),
            (Self::Purple, true) => (0xb9aaff, 0x33294e, 0xd3c7ff),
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
    pub hover: u32,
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
                0x151517, 0x111114, 0x1c1c20, 0x222226, 0x373740, 0xeeeef3, 0xababb7, 0xffa6aa,
            )
        } else {
            (
                0xf6f6f9, 0xededf3, 0xffffff, 0xf3f3f7, 0xdcdce5, 0x1c1c22, 0x555563, 0xa03438,
            )
        };
        Self {
            dark,
            canvas,
            sidebar,
            surface,
            field,
            hover: if dark { 0x2a2a33 } else { 0xeeeef5 },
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
