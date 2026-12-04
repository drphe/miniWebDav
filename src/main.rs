#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
mod folder;
#[cfg(windows)]
mod gui;
#[cfg(windows)]
mod library;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() {
    use std::{path::PathBuf, ptr::null_mut};
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};

    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let command = first.as_deref().and_then(|arg| arg.to_str());
    if matches!(command, Some("--register-menu" | "--unregister-menu")) {
        match windows::set_menu(command == Some("--register-menu")) {
            Ok(()) => return,
            Err(error) => {
                eprintln!("{error:#}");
                std::process::exit(1);
            }
        }
    }
    let target = match command {
        Some("--folder") => args.next().map(PathBuf::from),
        _ => None,
    };
    if let Err(error) = gui::run(target) {
        let text = windows::wide(format!("Không mở được ExtraIconFolder.\n\n{error:#}"));
        unsafe {
            MessageBoxW(
                null_mut(),
                text.as_ptr(),
                windows::wide("ExtraIconFolder").as_ptr(),
                MB_ICONERROR,
            );
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ExtraIconFolder chạy trên Windows 10 và Windows 11.");
}
