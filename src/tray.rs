use crate::config::Language;
use anyhow::{Result, ensure};
use eframe::egui;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::OsString,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState},
    },
    UI::{
        Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL},
        Shell::{
            DefSubclassProc, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD,
            NIM_DELETE, NIM_MODIFY, NIN_BALLOONHIDE, NIN_BALLOONTIMEOUT, NIN_BALLOONUSERCLICK,
            NOTIFYICONDATAW, RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
            ShellExecuteW,
        },
        WindowsAndMessaging::*,
    },
};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "MiniWebDAV Rust";
const TRAY_CLASS: &str = "TranferitTray";
const TRAY_MESSAGE: u32 = WM_APP + 1;
const SHOW_RECEIVED_MESSAGE: u32 = WM_APP + 2;

pub enum Action {
    Open,
    Settings,
    Hide,
    Toggle,
    Refresh,
    Quit,
    Poll,
    OpenReceivedFolder(PathBuf),
}

struct State {
    callback: Box<dyn Fn(Action) -> bool>,
    main: HWND,
    icon: HICON,
    taskbar_created: u32,
    server: Cell<(bool, bool)>,
    language: Cell<Language>,
    received: RefCell<ReceivedNotifications>,
    hidden: Cell<bool>,
    quitting: Cell<bool>,
    ctrl_close_click: Cell<bool>,
    subclass_set: Cell<bool>,
}

#[derive(Default)]
struct ReceivedNotifications {
    pending: VecDeque<PathBuf>,
    active: Option<PathBuf>,
}

pub struct Tray {
    hwnd: HWND,
    state: Box<State>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn set_notification_text(buffer: &mut [u16], text: &str) {
    let end = buffer.len() - 1;
    for (slot, unit) in buffer[..end].iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
    }
    if (0xD800..=0xDBFF).contains(&buffer[end - 1]) {
        buffer[end - 1] = 0;
    }
}

pub fn open_received_folder(path: &Path, lang: Language) -> Result<()> {
    let directory = dunce::simplified(path);
    ensure!(
        directory.is_dir(),
        "{}",
        lang.text(
            "Không tìm thấy thư mục nhận tệp",
            "Could not find the received files folder"
        ),
    );
    let path: Vec<u16> = directory.as_os_str().encode_wide().chain([0]).collect();
    let operation = wide("explore");
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            operation.as_ptr(),
            path.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        result as isize > 32,
        "{}",
        lang.text(
            "Không mở được thư mục nhận tệp",
            "Could not open the received files folder"
        ),
    );
    Ok(())
}

pub fn icon_data() -> Result<egui::IconData> {
    let rgba = image::load_from_memory_with_format(
        include_bytes!("../assets/tranferit.ico"),
        image::ImageFormat::Ico,
    )?
    .into_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

pub fn is_running() -> bool {
    // Detect older releases that already own the tray but precede the desktop lock.
    let class = wide(TRAY_CLASS);
    unsafe { !FindWindowW(class.as_ptr(), ptr::null()).is_null() }
}

impl Tray {
    pub fn new(
        main: HWND,
        lang: Language,
        callback: impl Fn(Action) -> bool + 'static,
    ) -> Result<Self> {
        let class = wide(TRAY_CLASS);
        // Win32 receives callbacks on the same UI thread. Tray owns their state.
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let icon = LoadIconW(instance, 1usize as *const u16);
            ensure!(
                !icon.is_null(),
                "{}",
                lang.text(
                    "Không tải được biểu tượng chương trình",
                    "Could not load the application icon"
                )
            );
            let mut state = Box::new(State {
                callback: Box::new(callback),
                main,
                icon,
                taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                server: Cell::new((false, false)),
                language: Cell::new(lang),
                received: RefCell::default(),
                hidden: Cell::new(false),
                quitting: Cell::new(false),
                ctrl_close_click: Cell::new(false),
                subclass_set: Cell::new(false),
            });
            let class_info = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            ensure!(
                RegisterClassW(&class_info) != 0,
                "{}",
                lang.text(
                    "Không đăng ký được cửa sổ khay",
                    "Could not register the tray window"
                )
            );
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::from_mut(state.as_mut()).cast(),
            );
            ensure!(
                !hwnd.is_null(),
                "{}",
                lang.text(
                    "Không tạo được cửa sổ khay",
                    "Could not create the tray window"
                )
            );
            let tray = Self { hwnd, state };
            ensure!(
                notify(hwnd, &tray.state, NIM_ADD),
                "{}",
                lang.text(
                    "Windows không đăng ký được biểu tượng khay",
                    "Windows could not register the tray icon"
                )
            );
            ensure!(
                SetWindowSubclass(
                    main,
                    Some(main_proc),
                    1,
                    ptr::from_ref(tray.state.as_ref()) as usize
                ) != 0,
                "{}",
                lang.text(
                    "Không thiết lập được thao tác đóng xuống khay",
                    "Could not enable closing to the tray"
                )
            );
            tray.state.subclass_set.set(true);
            Ok(tray)
        }
    }

    pub fn hide(&self) {
        self.state.hidden.set(true);
        unsafe { ShowWindow(self.state.main, SW_HIDE) };
    }

    pub fn notify_received(&self, path: PathBuf) {
        self.state.received.borrow_mut().pending.push_back(path);
        // Defer delivery until the current window message has returned.
        unsafe { PostMessageW(self.hwnd, SHOW_RECEIVED_MESSAGE, 0, 0) };
    }

    pub fn sync(&self, running: bool, stopping: bool, language: Language) {
        self.state.server.set((running, stopping));
        self.state.language.set(language);
        notify(self.hwnd, &self.state, NIM_MODIFY);
        unsafe {
            if running || self.state.hidden.get() {
                SetTimer(self.hwnd, 1, 250, None);
            } else {
                KillTimer(self.hwnd, 1);
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        notify(self.hwnd, &self.state, NIM_DELETE);
        unsafe {
            if self.state.subclass_set.get() {
                RemoveWindowSubclass(self.state.main, Some(main_proc), 1);
            }
            DestroyWindow(self.hwnd);
        }
    }
}

fn notify(hwnd: HWND, state: &State, operation: u32) -> bool {
    let lang = state.language.get();
    let status = match state.server.get() {
        (_, true) => lang.text("Đang dừng", "Stopping"),
        (true, false) => lang.text("Đang chạy", "Running"),
        _ => lang.text("Đã dừng", "Stopped"),
    };
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY_MESSAGE,
        hIcon: state.icon,
        ..Default::default()
    };
    set_notification_text(&mut data.szTip, &format!("{} — {status}", crate::APP_NAME));
    unsafe { Shell_NotifyIconW(operation, &data) != 0 }
}

fn show_next_received(hwnd: HWND, state: &State) {
    let mut received = state.received.borrow_mut();
    if received.active.is_some() {
        return;
    }
    let Some(path) = received.pending.pop_front() else {
        return;
    };
    let lang = state.language.get();
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    set_notification_text(
        &mut data.szInfoTitle,
        if path.is_dir() {
            lang.text("TranferIt · Đã nhận thư mục", "TranferIt · Folder received")
        } else {
            lang.text("TranferIt · Đã nhận tệp", "TranferIt · File received")
        },
    );
    set_notification_text(
        &mut data.szInfo,
        &format!(
            "{}\n{file_name}",
            lang.text("Nhấp để mở thư mục.", "Click to open the folder.")
        ),
    );
    received.active = Some(path);
    drop(received);
    if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } == 0 {
        state.received.borrow_mut().active = None;
        unsafe { PostMessageW(hwnd, SHOW_RECEIVED_MESSAGE, 0, 0) };
    }
}

fn popup(hwnd: HWND, state: &State) -> Option<Action> {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        let (running, stopping) = state.server.get();
        let lang = state.language.get();
        let items = [
            (MF_STRING, 1, lang.text("Cài đặt…", "Settings…")),
            (
                if stopping { MF_GRAYED } else { MF_STRING },
                2,
                if running {
                    lang.text("Dừng máy chủ", "Stop server")
                } else {
                    lang.text("Khởi động máy chủ", "Start server")
                },
            ),
            (
                if running && !stopping {
                    MF_STRING
                } else {
                    MF_GRAYED
                },
                3,
                lang.text("Làm mới máy chủ", "Refresh server"),
            ),
            (MF_SEPARATOR, 0, ""),
            (MF_STRING, 4, lang.text("Thoát", "Quit")),
        ];
        for (flags, id, label) in items {
            AppendMenuW(menu, flags, id, wide(label).as_ptr());
        }
        let mut point = POINT::default();
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match command {
            1 => Some(Action::Settings),
            2 => Some(Action::Toggle),
            3 => Some(Action::Refresh),
            4 => Some(Action::Quit),
            _ => None,
        }
    }
}

unsafe extern "system" fn main_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    // Tray removes this subclass before freeing the reference data.
    unsafe {
        let state = &*(data as *const State);
        match message {
            WM_NCLBUTTONDOWN
                if wparam == HTCLOSE as usize && GetKeyState(VK_CONTROL.into()) < 0 =>
            {
                // Let Windows track the click and send SC_CLOSE only if it completes.
                let previous = state.ctrl_close_click.replace(true);
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                state.ctrl_close_click.set(previous);
                return result;
            }
            WM_SYSCOMMAND
                if state.ctrl_close_click.get()
                    && !state.quitting.get()
                    && (wparam & 0xfff0) == SC_CLOSE as usize =>
            {
                if !(state.callback)(Action::Quit) {
                    return 0;
                }
                state.quitting.set(true);
            }
            WM_CLOSE if !state.quitting.get() => {
                if (state.callback)(Action::Hide) {
                    state.hidden.set(true);
                    ShowWindow(hwnd, SW_HIDE);
                }
                return 0;
            }
            WM_WINDOWPOSCHANGING if state.hidden.get() => {
                let position = &mut *(lparam as *mut WINDOWPOS);
                position.flags &= !SWP_SHOWWINDOW;
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(main_proc), id);
                state.subclass_set.set(false);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if message == WM_NCCREATE {
            let create = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
        if let Some(state) = state.as_ref() {
            if message == state.taskbar_created && message != 0 {
                let mut received = state.received.borrow_mut();
                if let Some(file) = received.active.take() {
                    received.pending.push_front(file);
                }
                drop(received);
                notify(hwnd, state, NIM_ADD);
                show_next_received(hwnd, state);
                return 0;
            }
            if message == SHOW_RECEIVED_MESSAGE {
                show_next_received(hwnd, state);
                return 0;
            }
            if message == WM_TIMER && wparam == 1 {
                if state.hidden.get() && IsWindowVisible(state.main) != 0 {
                    ShowWindow(state.main, SW_HIDE);
                }
                (state.callback)(Action::Poll);
                return 0;
            }
            if message == TRAY_MESSAGE {
                let action = match lparam as u32 {
                    WM_CONTEXTMENU | WM_RBUTTONUP => popup(hwnd, state),
                    WM_LBUTTONDBLCLK => Some(Action::Open),
                    NIN_BALLOONUSERCLICK | NIN_BALLOONTIMEOUT | NIN_BALLOONHIDE => {
                        let file = state.received.borrow_mut().active.take();
                        PostMessageW(hwnd, SHOW_RECEIVED_MESSAGE, 0, 0);
                        if lparam as u32 == NIN_BALLOONUSERCLICK {
                            file.and_then(|path| {
                                if path.is_dir() {
                                    Some(path)
                                } else {
                                    path.parent().map(Path::to_path_buf)
                                }
                            })
                            .map(Action::OpenReceivedFolder)
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(action) = action {
                    let opening = matches!(action, Action::Open | Action::Settings);
                    let quitting = matches!(action, Action::Quit);
                    let accepted = (state.callback)(action);
                    if opening || !accepted {
                        state.hidden.set(false);
                        ShowWindow(state.main, SW_RESTORE);
                        SetForegroundWindow(state.main);
                    } else if quitting {
                        state.quitting.set(true);
                        state.hidden.set(false);
                        // The desktop framework handles close on a visible frame.
                        ShowWindow(state.main, SW_SHOWNOACTIVATE);
                        PostMessageW(state.main, WM_CLOSE, 0, 0);
                    }
                }
                return 0;
            }
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

fn launch_command(executable: &std::path::Path) -> OsString {
    let mut command = OsString::from("\"");
    command.push(executable);
    command.push("\" --tray");
    command
}

pub fn restore_autostart() -> Result<bool> {
    let executable = std::env::current_exe()?;
    let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN_KEY) {
        Ok(key) => key,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    let current: OsString = match key.get_value(RUN_NAME) {
        Ok(command) => command,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    let matches = |command: OsString| {
        current
            .to_string_lossy()
            .eq_ignore_ascii_case(&command.to_string_lossy())
    };
    if matches(launch_command(&executable)) {
        return Ok(true);
    }

    // Preserve Run entries for earlier builds installed alongside this executable.
    for previous in [
        "MiniTranfer-x64.exe",
        "MiniWebDAV-Rust-x64.exe",
        "miniwebdav.exe",
    ] {
        if matches(launch_command(&executable.with_file_name(previous))) {
            set_autostart(true)?;
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn set_autostart(enabled: bool) -> Result<()> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let (key, _) = root.create_subkey(RUN_KEY)?;
        key.set_value(RUN_NAME, &launch_command(&std::env::current_exe()?))?;
    } else {
        match root
            .open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)
            .and_then(|key| key.delete_value(RUN_NAME))
        {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

pub fn prevent_sleep(enabled: bool, lang: Language) -> Result<()> {
    let flags = ES_CONTINUOUS | if enabled { ES_SYSTEM_REQUIRED } else { 0 };
    // The execution state belongs to the UI thread and is cleared when it exits.
    ensure!(
        unsafe { SetThreadExecutionState(flags) } != 0,
        "{}",
        lang.text(
            "Windows không áp dụng được chế độ chống Sleep",
            "Windows could not change the sleep setting"
        ),
    );
    Ok(())
}
