use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_DATA, ERROR_SUCCESS},
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW},
    },
    core::{Error, Result, w},
};

pub fn executable() -> Result<PathBuf> {
    let mut value = vec![0_u16; 32_768];
    let mut bytes = (value.len() * size_of::<u16>()) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ExtraIconFolder"),
            w!("InstallLocation"),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(Error::from_hresult(status.to_hresult()));
    }
    let end = bytes as usize / size_of::<u16>();
    let directory = value[..end]
        .split(|&unit| unit == 0)
        .next()
        .unwrap_or_default();
    let directory = PathBuf::from(OsString::from_wide(directory));
    if !directory.is_absolute() {
        return Err(Error::from_hresult(ERROR_INVALID_DATA.to_hresult()));
    }
    let executable = directory.join("ExtraIconFolder.exe");
    if !executable.is_file() {
        return Err(Error::from_hresult(ERROR_FILE_NOT_FOUND.to_hresult()));
    }
    Ok(executable)
}
