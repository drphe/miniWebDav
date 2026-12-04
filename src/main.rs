#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
mod appearance;
#[cfg(windows)]
mod folder;
#[cfg(windows)]
mod gui;
#[cfg(windows)]
mod library;
#[cfg(windows)]
mod modern;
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
    let maintenance = match command {
        Some("--update-modern-menu") => Some(modern::update_registered()),
        Some("--remove-modern-menu") => Some(modern::remove().map(|_| ())),
        _ => None,
    };
    if let Some(result) = maintenance {
        if let Err(error) = result {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        return;
    }
    let target = match command {
        Some("--folder") => args.next().map(PathBuf::from),
        _ => None,
    };
    let action = args.next();
    let action = action.as_deref().and_then(|argument| argument.to_str());
    let result = match (target, action) {
        (Some(path), Some("--restore")) => folder::restore(&path),
        (Some(path), Some("--refresh")) => folder::refresh(&path),
        (path, _) => gui::run(path),
    };
    if let Err(error) = result {
        let text = windows::wide(format!(
            "ExtraIconFolder không hoàn tất được thao tác.\n\n{error:#}"
        ));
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
