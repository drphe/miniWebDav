use crate::windows::{self, wide};
use anyhow::{Context, Result, bail, ensure};
use std::{
    mem::size_of,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::PathBuf,
    process::Command,
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::SystemInformation::{GetSystemDirectoryW, GetVersionExW, OSVERSIONINFOW},
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};

const CERTIFICATE: &str = "ExtraIconFolder.Menu.cer";
const CREATE_NO_WINDOW: u32 = 0x08000000;
const MENU_SCRIPT: &str = include_str!("modern_menu.ps1");

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Off,
    Active,
    Old,
    NeedsRepair,
}

pub fn supported() -> bool {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // The compatibility manifest opts in to the actual Windows 10/11 build number.
    let ok = unsafe { GetVersionExW(&mut version) } != 0;
    ok && (version.dwMajorVersion > 10
        || version.dwMajorVersion == 10 && version.dwBuildNumber >= 22000)
}

fn install_directory() -> Result<PathBuf> {
    let mut path = std::env::current_exe()?;
    ensure!(path.pop(), "Không tìm thấy thư mục cài đặt ExtraIconFolder");
    Ok(path)
}

fn log_error(error: &str) {
    if let Some(root) = std::env::var_os("LOCALAPPDATA") {
        let folder = PathBuf::from(root).join("ExtraIconFolder");
        if std::fs::create_dir_all(&folder).is_ok() {
            let _ = std::fs::write(folder.join("menu-error.log"), error);
        }
    }
}

fn powershell(action: &str) -> Result<String> {
    let mut utf16 = vec![0; 32768];
    let length = unsafe { GetSystemDirectoryW(utf16.as_mut_ptr(), utf16.len() as u32) } as usize;
    ensure!(
        length != 0 && length < utf16.len(),
        "Không xác định được thư mục Windows"
    );
    let powershell = PathBuf::from(std::ffi::OsString::from_wide(&utf16[..length]))
        .join(r"WindowsPowerShell\v1.0\powershell.exe");
    let result = Command::new(powershell)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"])
        .arg(MENU_SCRIPT)
        .env("EXTRA_ICON_FOLDER_INSTALL", install_directory()?)
        .env("EXTRA_ICON_FOLDER_MENU_ACTION", action)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .context("Không mở được PowerShell của Windows")?;

    if !result.status.success() {
        let error = String::from_utf8_lossy(&result.stderr);
        log_error(&error);
        let lower = error.to_ascii_lowercase();
        if lower.contains("extra_icon_folder_cert_not_trusted") || lower.contains("0x800b0109") {
            bail!("Hãy mở Chứng chỉ… và cài chứng chỉ mới vào Máy tính cục bộ → Trusted People.");
        }
        if lower.contains("0x80073d02") {
            bail!("Windows đang dùng gói menu (0x80073D02). Khởi động lại Explorer rồi thử lại.");
        }
        let code = lower
            .split(|c: char| !(c.is_ascii_alphanumeric()))
            .find(|word| {
                word.len() == 10
                    && word.starts_with("0x")
                    && word[2..].bytes().all(|b| b.is_ascii_hexdigit())
            });
        if let Some(code) = code {
            bail!("Windows báo lỗi gói menu {code}. Xem menu-error.log trong LocalAppData.");
        }
        bail!("Windows không xử lý được gói menu. Xem menu-error.log trong LocalAppData.");
    }
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
}

fn state_from_output(output: &str) -> Result<State> {
    match output.lines().last() {
        Some("off") => Ok(State::Off),
        Some("on") => Ok(State::Active),
        Some("old") => Ok(State::Old),
        Some("repair") => Ok(State::NeedsRepair),
        _ => bail!("Windows không trả về trạng thái gói menu"),
    }
}

pub fn status() -> Result<State> {
    if !supported() {
        return Ok(State::Off);
    }
    state_from_output(&powershell("status")?)
}

pub fn enable(repair: bool) -> Result<State> {
    ensure!(supported(), "Menu chính cần Windows 11");
    let state = state_from_output(&powershell(if repair { "repair" } else { "enable" })?)?;
    ensure!(state == State::Active, "Windows báo gói menu vẫn cần sửa");
    windows::notify_menu();
    Ok(state)
}

pub fn update_registered() -> Result<()> {
    let state = status()?;
    if state == State::Off {
        return Ok(());
    }
    // The old sparse identity may be broken. Drop it even before the new certificate is trusted.
    let result = (|| -> Result<State> {
        if state == State::Old {
            powershell("prune")?;
        }
        enable(state == State::NeedsRepair)
    })();
    if let Err(error) = result {
        windows::set_menu(true).context("Không bật được menu chuột phải dự phòng")?;
        return Err(error);
    }
    Ok(())
}

pub fn remove() -> Result<State> {
    if !supported() {
        return Ok(State::Off);
    }
    let state = state_from_output(&powershell("remove")?)?;
    ensure!(
        state == State::Off,
        "Windows vẫn còn giữ đăng ký menu chính"
    );
    windows::notify_menu();
    Ok(state)
}

pub fn show_certificate(owner: HWND) -> Result<()> {
    let certificate = install_directory()?.join(CERTIFICATE);
    ensure!(
        certificate.is_file(),
        "Thiếu chứng chỉ của gói menu. Hãy chạy lại bộ cài."
    );
    let path = wide(certificate.as_os_str());
    let open = wide("open");
    let handle = unsafe {
        ShellExecuteW(
            owner,
            open.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    ensure!(handle > 32, "Không mở được chứng chỉ của ExtraIconFolder");
    Ok(())
}
