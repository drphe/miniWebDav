use anyhow::{Context, Result, ensure};
use std::{
    ffi::{OsStr, OsString, c_void},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, HWND},
    Globalization::{CP_ACP, MultiByteToWideChar},
    System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW,
    },
    UI::{
        Shell::{
            SHCNE_ASSOCCHANGED, SHCNE_ATTRIBUTES, SHCNE_UPDATEDIR, SHCNE_UPDATEITEM,
            SHCNF_FLUSHNOWAIT, SHCNF_IDLIST, SHCNF_PATHW, SHChangeNotify,
        },
        WindowsAndMessaging::SetWindowTextW,
    },
};

const MENU: &str = r"Software\Classes\Directory\shell\ExtraIconFolder";
const LEGACY_COMMAND: &str = r"Software\Classes\Directory\shell\ExtraIconFolder\command";
const OPEN_COMMAND: &str = r"Software\Classes\Directory\shell\ExtraIconFolder\shell\01Open\command";

pub fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

pub fn display(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else {
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
    }
}

pub fn title(hwnd: HWND, text: impl AsRef<OsStr>) {
    unsafe {
        SetWindowTextW(hwnd, wide(text).as_ptr());
    }
}

pub fn folder_picker(
    owner: HWND,
    heading: &str,
    current: Option<&Path>,
) -> Result<Option<PathBuf>> {
    path_picker(owner, heading, current, true)
}

pub fn cover_picker(owner: HWND, current: Option<&Path>) -> Result<Option<PathBuf>> {
    path_picker(
        owner,
        "Chọn ảnh bìa (.png hoặc .jpg)",
        current.and_then(Path::parent),
        false,
    )
}

fn path_picker(
    owner: HWND,
    heading: &str,
    current: Option<&Path>,
    folders: bool,
) -> Result<Option<PathBuf>> {
    use winapi::{
        Interface,
        shared::wtypesbase::CLSCTX_INPROC_SERVER,
        um::{
            combaseapi::{CoCreateInstance, CoTaskMemFree},
            shobjidl::{
                FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST,
                FOS_PICKFOLDERS, IFileOpenDialog,
            },
            shobjidl_core::{
                CLSID_FileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
            },
            unknwnbase::IUnknown,
        },
    };

    struct ComPtr<T>(*mut T);
    impl<T> Drop for ComPtr<T> {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // Both shell interfaces inherit IUnknown as the first three vtable slots.
                unsafe {
                    (*(self.0.cast::<IUnknown>())).Release();
                }
            }
        }
    }

    let mut dialog = ComPtr::<IFileOpenDialog>(null_mut());
    let heading = wide(heading);
    let accept = wide(if folders {
        "Chọn thư mục"
    } else {
        "Chọn ảnh"
    });
    unsafe {
        let result = CoCreateInstance(
            &CLSID_FileOpenDialog,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IFileOpenDialog::uuidof(),
            (&mut dialog.0 as *mut *mut IFileOpenDialog).cast(),
        );
        ensure!(
            result >= 0 && !dialog.0.is_null(),
            "Không mở được trình chọn thư mục (0x{result:08X})"
        );
        let dialog = &*dialog.0;
        let mut options = 0;
        dialog.GetOptions(&mut options);
        if folders {
            options = (options & !FOS_FILEMUSTEXIST) | FOS_PICKFOLDERS;
        } else {
            options |= FOS_FILEMUSTEXIST;
        }
        let result =
            dialog.SetOptions(options | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR);
        ensure!(
            result >= 0,
            "Không mở được chế độ chọn thư mục (0x{result:08X})"
        );
        dialog.SetTitle(heading.as_ptr());
        dialog.SetOkButtonLabel(accept.as_ptr());
        if let Some(current) = current {
            let mut item = ComPtr::<IShellItem>(null_mut());
            if SHCreateItemFromParsingName(
                wide(display(current)).as_ptr(),
                null_mut(),
                &IShellItem::uuidof(),
                (&mut item.0 as *mut *mut IShellItem).cast(),
            ) >= 0
                && !item.0.is_null()
            {
                dialog.SetFolder(item.0);
            }
        }
        let result = dialog.Show(owner.cast());
        if result == 0x8007_04c7u32 as i32 {
            return Ok(None);
        }
        ensure!(result >= 0, "Không chọn được thư mục (0x{result:08X})");
        let mut item = ComPtr::<IShellItem>(null_mut());
        let result = dialog.GetResult(&mut item.0);
        ensure!(
            result >= 0 && !item.0.is_null(),
            "Không lấy được thư mục đã chọn"
        );
        let mut text = null_mut();
        let result = (*item.0).GetDisplayName(SIGDN_FILESYSPATH, &mut text);
        ensure!(
            result >= 0 && !text.is_null(),
            "Không lấy được đường dẫn thư mục"
        );
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(text, len)));
        CoTaskMemFree(text.cast());
        Ok(Some(path))
    }
}

pub fn notify_folder(path: &Path) {
    let shell_path = wide(display(path));
    unsafe {
        SHChangeNotify(
            (SHCNE_UPDATEITEM | SHCNE_ATTRIBUTES) as i32,
            SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
            shell_path.as_ptr().cast(),
            null(),
        );
        if let Some(parent) = path.parent() {
            let parent = wide(display(parent));
            SHChangeNotify(
                SHCNE_UPDATEDIR as i32,
                SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
                parent.as_ptr().cast(),
                null(),
            );
        }
    }
}

fn check_registry(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

fn reg_string(key: &str, name: Option<&str>, value: impl AsRef<OsStr>) -> io::Result<()> {
    let key = wide(key);
    let name = name.map(wide);
    let value = wide(value);
    let code = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ref().map_or(null(), |name| name.as_ptr()),
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        )
    };
    check_registry(code)
}

pub fn menu_enabled() -> bool {
    [OPEN_COMMAND, LEGACY_COMMAND].into_iter().any(|key| {
        let mut size = 0;
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(key).as_ptr(),
                null(),
                RRF_RT_REG_SZ,
                null_mut(),
                null_mut(),
                &mut size,
            ) == ERROR_SUCCESS
                && size > 2
        }
    })
}

fn delete_key(path: &str) -> io::Result<()> {
    let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(path).as_ptr()) };
    if matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        Ok(())
    } else {
        check_registry(code)
    }
}

pub fn set_menu(enabled: bool) -> Result<()> {
    if enabled {
        let exe = std::env::current_exe().context("Không xác định được chương trình")?;
        let mut quoted = OsString::from("\"");
        quoted.push(exe);
        quoted.push("\"");
        let icon = |resource: &str| {
            let mut value = quoted.clone();
            value.push(resource);
            value
        };
        reg_string(MENU, Some("MUIVerb"), "Thay đổi Icon Thư mục")?;
        reg_string(MENU, Some("Icon"), icon(",-101"))?;
        reg_string(MENU, Some("MultiSelectModel"), "Single")?;
        for (id, label, action, resource) in [
            ("01Open", "Mở trình đổi icon", "", ",-101"),
            ("02Restore", "Khôi phục icon gốc", " --restore", ",-102"),
            ("03Refresh", "Làm mới icon", " --refresh", ",-103"),
        ] {
            let key = format!(r"{MENU}\shell\{id}");
            let mut command = quoted.clone();
            command.push(" --folder \"%1\"");
            command.push(action);
            reg_string(&key, Some("MUIVerb"), label)?;
            reg_string(&key, Some("Icon"), icon(resource))?;
            reg_string(&format!(r"{key}\command"), None, command)?;
        }
        reg_string(MENU, Some("SubCommands"), "")?;
        delete_key(LEGACY_COMMAND)?;
    } else {
        delete_key(MENU)?;
    }
    notify_menu();
    Ok(())
}

pub fn notify_menu() {
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST | SHCNF_FLUSHNOWAIT,
            null(),
            null(),
        );
    }
}

pub fn ansi_to_string(bytes: &[u8]) -> io::Result<String> {
    if bytes.is_empty() {
        return Ok(String::new());
    }
    let count = unsafe {
        MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), bytes.len() as i32, null_mut(), 0)
    };
    if count == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut utf16 = vec![0_u16; count as usize];
    let written = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            utf16.as_mut_ptr(),
            count,
        )
    };
    if written != count {
        return Err(io::Error::last_os_error());
    }
    String::from_utf16(&utf16).map_err(io::Error::other)
}

pub fn color_ref(hex: u32) -> u32 {
    ((hex & 0xff) << 16) | (hex & 0xff00) | ((hex & 0xff0000) >> 16)
}

pub fn handle(value: u16) -> *mut c_void {
    usize::from(value) as *mut c_void
}
