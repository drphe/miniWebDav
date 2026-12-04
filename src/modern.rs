use crate::windows::wide;
use anyhow::{Context, Result, bail, ensure};
use std::{
    mem::size_of,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::PathBuf,
    process::Command,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HWND},
    Storage::Packaging::Appx::{GetPackagesByPackageFamily, PACKAGE_ID, PackageFamilyNameFromId},
    System::SystemInformation::{GetSystemDirectoryW, GetVersionExW, OSVERSIONINFOW},
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};

const PACKAGE: &str = "ExtraIconFolder.Menu.msix";
const CERTIFICATE: &str = "ExtraIconFolder.Menu.cer";
const CREATE_NO_WINDOW: u32 = 0x08000000;
const SETUP: &str = "$ErrorActionPreference='Stop'; \
    [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); \
    $package = Get-AppxPackage -Name 'drphe.ExtraIconFolder.Menu' | \
       Where-Object { $_.Publisher -eq 'CN=ExtraIconFolder' }; ";
const INSTALL: &str = "Add-AppxPackage -Path (Join-Path $env:EXTRA_ICON_FOLDER_INSTALL 'ExtraIconFolder.Menu.msix') \
    -ExternalLocation $env:EXTRA_ICON_FOLDER_INSTALL -ErrorAction Stop";

pub fn supported() -> bool {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // The executable's compatibility manifest declares the Windows 10/11 platform.
    let ok = unsafe { GetVersionExW(&mut version) } != 0;
    ok && (version.dwMajorVersion > 10
        || version.dwMajorVersion == 10 && version.dwBuildNumber >= 22000)
}

fn install_directory() -> Result<PathBuf> {
    let mut path = std::env::current_exe()?;
    ensure!(path.pop(), "Không tìm thấy thư mục cài đặt ExtraIconFolder");
    Ok(path)
}

fn powershell(command: &str) -> Result<String> {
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
        .arg(format!("{SETUP}{command}"))
        .env("EXTRA_ICON_FOLDER_INSTALL", install_directory()?)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .context("Không mở được PowerShell của Windows")?;

    if !result.status.success() {
        let error = String::from_utf8_lossy(&result.stderr);
        if error.to_ascii_lowercase().contains("0x800b0109") {
            bail!(
                "Windows chưa tin cậy chứng chỉ. Mở Chứng chỉ… để kiểm tra và cài vào Trusted People."
            );
        }
        let summary: String = error
            .lines()
            .next()
            .unwrap_or("Hãy kiểm tra dịch vụ cài gói của Windows.")
            .trim()
            .chars()
            .take(150)
            .collect();
        bail!("Windows không đăng ký được gói menu. {summary}");
    }
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
}

pub fn enabled() -> Result<bool> {
    if !supported() {
        return Ok(false);
    }
    let mut name = wide("drphe.ExtraIconFolder.Menu");
    let mut publisher = wide("CN=ExtraIconFolder");
    let id = PACKAGE_ID {
        name: name.as_mut_ptr(),
        publisher: publisher.as_mut_ptr(),
        ..Default::default()
    };
    let mut family = [0_u16; 128];
    let mut length = family.len() as u32;
    let result = unsafe { PackageFamilyNameFromId(&id, &mut length, family.as_mut_ptr()) };
    if result != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(result as i32))
            .context("Không xác định được định danh gói menu");
    }
    let mut count = 0;
    let mut size = 0;
    let result = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            null_mut(),
            &mut size,
            null_mut(),
        )
    };
    match result {
        ERROR_SUCCESS => Ok(count != 0),
        ERROR_INSUFFICIENT_BUFFER => Ok(true),
        code => Err(std::io::Error::from_raw_os_error(code as i32))
            .context("Không đọc được trạng thái gói menu"),
    }
}

pub fn enable() -> Result<()> {
    ensure!(supported(), "Menu chính cần Windows 11");
    ensure!(
        install_directory()?.join(PACKAGE).is_file(),
        "Thiếu gói menu. Hãy chạy bộ cài ExtraIconFolder."
    );
    powershell(INSTALL)?;
    ensure!(
        enabled()?,
        "Windows chưa đăng ký gói menu cho tài khoản này"
    );
    crate::windows::notify_menu();
    Ok(())
}

pub fn update_registered() -> Result<()> {
    if enabled()? {
        enable()?;
    }
    Ok(())
}

pub fn remove() -> Result<()> {
    if enabled()? {
        powershell(
            "foreach ($entry in $package) { Remove-AppxPackage -Package $entry.PackageFullName -ErrorAction Stop }",
        )?;
        ensure!(!enabled()?, "Windows vẫn còn giữ đăng ký menu chính");
        crate::windows::notify_menu();
    }
    Ok(())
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
