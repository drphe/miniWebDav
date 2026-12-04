use crate::{
    folder,
    library::{self, Design, Group, Item, Settings, Source},
    modern,
    windows::{self, color_ref, display, handle, wide},
};
use anyhow::{Context, Result, ensure};
use std::{
    cell::RefCell,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        LibraryLoader::GetModuleHandleW,
    },
    UI::{
        Controls::{
            DRAWITEMSTRUCT, EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETMARGINS, ODS_DISABLED,
            ODS_FOCUS, ODS_SELECTED,
        },
        HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow},
        Input::KeyboardAndMouse::{EnableWindow, SetFocus},
        WindowsAndMessaging::*,
    },
};

const WIDTH: i32 = 640;
const HEIGHT: i32 = 640;
const COLS: usize = 5;
const PER_PAGE: usize = 20;
const TAB_MAIN: u16 = 101;
const TAB_DESIGN: u16 = 102;
const TAB_SETTINGS: u16 = 103;
const TARGET: u16 = 104;
const CHOOSE_TARGET: u16 = 105;
const GROUPS: u16 = 106;
const SEARCH: u16 = 107;
const PREVIOUS: u16 = 108;
const NEXT: u16 = 109;
const APPLY: u16 = 110;
const RESTORE: u16 = 111;
const DEFAULT: u16 = 112;
const REFRESH: u16 = 113;
const ICON_PATH: u16 = 114;
const CHOOSE_ICON_PATH: u16 = 115;
const MENU: u16 = 116;
const RESCAN: u16 = 117;
const COVER: u16 = 118;
const REMOVE_COVER: u16 = 119;
const STICKER: u16 = 120;
const SAVE_DESIGN: u16 = 121;
const MODERN_MENU: u16 = 122;
const CERTIFICATE: u16 = 123;
const GRID: u16 = 130;
const COLORS: u16 = 155;
const LAST: usize = COLORS as usize + library::PALETTE.len();
const TIMER: usize = 1;
const BG: u32 = 0xf1f4f5;
const PAPER: u32 = 0xffffff;
const INK: u32 = 0x12272a;
const MUTED: u32 = 0x4a6365;
const BORDER: u32 = 0xd6e1e1;
const ACCENT: u32 = 0x146b5d;
const FOCUS: u32 = 0x0c574c;
const TINT: u32 = 0xe4f3ee;
const PREVIEW_BG: u32 = 0xeff6f4;
const ERROR: u32 = 0xa52d44;

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Library,
    Design,
    Settings,
}

#[derive(Clone, Copy)]
enum Action {
    Apply,
    Restore,
    Reset,
    Refresh,
}
impl Action {
    fn pending(self) -> &'static str {
        match self {
            Self::Apply => "Đang áp dụng icon…",
            Self::Restore => "Đang khôi phục icon gốc…",
            Self::Reset => "Đang đặt lại icon mặc định…",
            Self::Refresh => "Đang thông báo cho Explorer…",
        }
    }
    fn done(self) -> &'static str {
        match self {
            Self::Apply => "Đã áp dụng icon thư mục.",
            Self::Restore => "Đã khôi phục icon gốc.",
            Self::Reset => "Đã đặt lại icon mặc định của Windows.",
            Self::Refresh => "Đã yêu cầu Explorer làm mới icon thư mục.",
        }
    }
}

enum Message {
    Library(u64, Vec<Group>, Option<String>),
    Grid(u64, Vec<Option<Vec<u8>>>),
    Preview(u64, Option<Vec<u8>>),
    Design(u64, Result<Arc<[u8]>>),
    Updated(Action, Result<()>),
    ModernMenu(Option<bool>, Result<bool>),
}

struct Icon(HICON);
impl Icon {
    fn from_resource(raw: &[u8], size: i32) -> Option<Self> {
        let icon = unsafe {
            CreateIconFromResourceEx(
                raw.as_ptr(),
                raw.len() as u32,
                1,
                0x0003_0000,
                size,
                size,
                LR_DEFAULTCOLOR,
            )
        };
        (!icon.is_null()).then_some(Self(icon))
    }
}
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.0);
        }
    }
}

struct Fonts {
    title: HFONT,
    strong: HFONT,
    normal: HFONT,
    small: HFONT,
}
impl Fonts {
    fn new(dpi: i32) -> Self {
        fn font(dpi: i32, px: i32, weight: i32) -> HFONT {
            unsafe {
                CreateFontW(
                    -(px * dpi / 96).max(1),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.into(),
                    OUT_DEFAULT_PRECIS.into(),
                    CLIP_DEFAULT_PRECIS.into(),
                    CLEARTYPE_QUALITY.into(),
                    (DEFAULT_PITCH | FF_DONTCARE).into(),
                    wide("Segoe UI").as_ptr(),
                )
            }
        }
        Self {
            title: font(dpi, 26, 700),
            strong: font(dpi, 14, 650),
            normal: font(dpi, 14, 400),
            small: font(dpi, 12, 400),
        }
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        for font in [self.title, self.strong, self.normal, self.small] {
            if !font.is_null() {
                unsafe {
                    DeleteObject(font);
                }
            }
        }
    }
}

struct Ui {
    hwnd: HWND,
    views: [HWND; LAST],
    dpi: i32,
    fonts: Fonts,
    logo: HICON,
    tab: Tab,
    target: Option<PathBuf>,
    has_backup: bool,
    settings: Settings,
    menu_on: bool,
    modern_supported: bool,
    modern_on: Option<bool>,
    modern_busy: bool,
    groups: Vec<Group>,
    group: usize,
    filtered: Vec<usize>,
    search: String,
    page: usize,
    picked: Option<usize>,
    thumbnails: Vec<Option<Icon>>,
    standard: Option<Icon>,
    preview: Option<Icon>,
    chosen_preview: Option<Icon>,
    design: Design,
    design_source: Option<Source>,
    design_serial: u64,
    building: bool,
    notice: String,
    notice_color: u32,
    busy: bool,
    scans: u64,
    grid_serial: Arc<AtomicU64>,
    preview_serial: u64,
    sender: mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
}

impl Ui {
    fn new(hwnd: HWND, logo: HICON, target: Option<PathBuf>) -> Self {
        let (sender, receiver) = mpsc::channel();
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
        let (settings, notice, notice_color) = match Settings::load() {
            Ok(settings) => (settings, String::new(), MUTED),
            Err(err) => (Settings::default(), err.to_string(), ERROR),
        };
        let target = target.filter(|path| path.is_dir());
        Self {
            hwnd,
            views: [null_mut(); LAST],
            dpi,
            fonts: Fonts::new(dpi),
            logo,
            tab: Tab::Library,
            has_backup: target.as_deref().is_some_and(folder::can_restore),
            target,
            settings,
            menu_on: windows::menu_enabled(),
            modern_supported: modern::supported(),
            modern_on: None,
            modern_busy: false,
            groups: library::builtin(),
            group: 0,
            filtered: Vec::new(),
            search: String::new(),
            page: 0,
            picked: None,
            thumbnails: Vec::new(),
            standard: None,
            preview: None,
            chosen_preview: None,
            design: Design::default(),
            design_source: None,
            design_serial: 0,
            building: false,
            notice,
            notice_color,
            busy: false,
            scans: 0,
            grid_serial: Arc::new(AtomicU64::new(0)),
            preview_serial: 0,
            sender,
            receiver,
        }
    }

    fn view(&self, id: u16) -> HWND {
        self.views[id as usize]
    }
    fn px(&self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }
    fn box_rect(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
    fn refresh(&self) {
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
            for hwnd in self.views.iter().filter(|h| !h.is_null()) {
                InvalidateRect(*hwnd, null(), 0);
            }
        }
    }
    fn status(&mut self, notice: impl Into<String>, color: u32) {
        self.notice = notice.into();
        self.notice_color = color;
        self.refresh();
    }
    fn create(&mut self, id: u16, class: &str, label: &str, styles: u32) -> Result<()> {
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD | styles,
                0,
                0,
                0,
                0,
                self.hwnd,
                handle(id),
                GetModuleHandleW(null()).cast(),
                null(),
            )
        };
        ensure!(!hwnd.is_null(), "Không tạo được điều khiển Windows");
        self.views[id as usize] = hwnd;
        Ok(())
    }
    fn init(&mut self) -> Result<()> {
        let button = BS_OWNERDRAW as u32 | WS_TABSTOP;
        let edit = WS_BORDER | ES_AUTOHSCROLL as u32 | WS_TABSTOP;
        let combo = (CBS_DROPDOWNLIST | CBS_HASSTRINGS | CBS_NOINTEGRALHEIGHT) as u32
            | WS_VSCROLL
            | WS_TABSTOP;
        for (id, label) in [
            (TAB_MAIN, "Thư viện"),
            (TAB_DESIGN, "Tùy biến"),
            (TAB_SETTINGS, "Cài đặt"),
            (CHOOSE_TARGET, "Chọn thư mục…"),
            (APPLY, "Áp dụng icon"),
            (RESTORE, "Khôi phục icon gốc"),
            (DEFAULT, "Trả về mặc định"),
            (REFRESH, "Làm mới icon"),
            (CHOOSE_ICON_PATH, "Đổi thư mục…"),
            (MENU, ""),
            (MODERN_MENU, "Bật menu chính"),
            (CERTIFICATE, "Chứng chỉ…"),
            (RESCAN, "Quét lại"),
            (COVER, "Chọn ảnh…"),
            (REMOVE_COVER, "Bỏ ảnh"),
            (SAVE_DESIGN, "Lưu mẫu"),
            (PREVIOUS, "Trang trước"),
            (NEXT, "Trang sau"),
        ] {
            self.create(id, "BUTTON", label, button)?;
        }
        self.create(TARGET, "EDIT", "", edit | ES_READONLY as u32)?;
        self.create(ICON_PATH, "EDIT", "", edit | ES_READONLY as u32)?;
        self.create(SEARCH, "EDIT", "", edit)?;
        self.create(GROUPS, "COMBOBOX", "", combo)?;
        self.create(STICKER, "COMBOBOX", "", combo)?;
        for slot in 0..PER_PAGE {
            self.create(GRID + slot as u16, "BUTTON", "", button)?;
        }
        for (index, (name, _, _)) in library::PALETTE.iter().enumerate() {
            self.create(COLORS + index as u16, "BUTTON", name, button)?;
        }
        unsafe {
            SendMessageW(
                self.view(SEARCH),
                EM_SETCUEBANNER,
                1,
                wide("Tìm tên icon…").as_ptr() as LPARAM,
            );
            SendMessageW(self.view(SEARCH), EM_SETLIMITTEXT, 150, 0);
        }
        self.fill_combo(STICKER, library::STICKERS.iter().map(|(name, _)| *name), 0);
        self.update_addresses();
        self.update_menu();
        self.layout();
        self.load_standard();
        self.fill_groups();
        self.filter_icons();
        self.scan(false);
        unsafe {
            SetTimer(self.hwnd, TIMER, 65, None);
        }
        if self.has_backup {
            self.update_folder(Action::Refresh);
        }
        Ok(())
    }
    fn load_standard(&mut self) {
        let px = self.px(105);
        self.standard = library::preview(&library::DEFAULT_ICON, px as u32)
            .ok()
            .and_then(|raw| Icon::from_resource(&raw, px));
    }
    fn update_addresses(&self) {
        let target = self.target.as_deref().map(display).unwrap_or_default();
        let icons = self
            .settings
            .icon_directory
            .as_deref()
            .map(display)
            .unwrap_or_else(|| "Chưa chọn thư mục cá nhân".into());
        windows::title(self.view(TARGET), target);
        windows::title(self.view(ICON_PATH), icons);
    }
    fn update_menu(&mut self) {
        self.menu_on = windows::menu_enabled();
        windows::title(
            self.view(MENU),
            if self.menu_on {
                "Gỡ khỏi menu"
            } else {
                "Thêm vào menu"
            },
        );
        self.refresh();
    }
    fn move_view(&self, id: u16, x: i32, y: i32, w: i32, h: i32) {
        let r = self.box_rect(x, y, w, h);
        unsafe {
            MoveWindow(
                self.view(id),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                1,
            );
        }
    }
    fn layout(&self) {
        for hwnd in self.views.iter().filter(|h| !h.is_null()) {
            unsafe {
                SendMessageW(*hwnd, WM_SETFONT, self.fonts.normal as WPARAM, 1);
            }
        }
        for id in [TARGET, ICON_PATH, SEARCH] {
            let margin = self.px(7) as LPARAM;
            unsafe {
                SendMessageW(
                    self.view(id),
                    EM_SETMARGINS,
                    (EC_LEFTMARGIN | EC_RIGHTMARGIN) as WPARAM,
                    margin | (margin << 16),
                );
            }
        }
        for (id, x, y, w, h) in [
            (TAB_MAIN, 20, 66, 107, 35),
            (TAB_DESIGN, 130, 66, 107, 35),
            (TAB_SETTINGS, 240, 66, 107, 35),
            (CHOOSE_TARGET, 32, 156, 154, 32),
            (TARGET, 32, 222, 154, 24),
            (APPLY, 32, 438, 154, 34),
            (RESTORE, 32, 483, 154, 30),
            (DEFAULT, 32, 520, 154, 30),
            (REFRESH, 32, 557, 154, 30),
            (GROUPS, 228, 161, 135, 240),
            (SEARCH, 372, 161, 234, 28),
            (PREVIOUS, 529, 555, 33, 29),
            (NEXT, 572, 555, 33, 29),
            (ICON_PATH, 36, 187, 394, 30),
            (CHOOSE_ICON_PATH, 440, 187, 113, 30),
            (RESCAN, 561, 187, 44, 30),
            (MENU, 456, 315, 149, 33),
            (CERTIFICATE, 322, 460, 124, 33),
            (MODERN_MENU, 456, 460, 149, 33),
            (COVER, 228, 286, 104, 31),
            (REMOVE_COVER, 339, 286, 72, 31),
            (STICKER, 228, 367, 378, 196),
            (SAVE_DESIGN, 228, 433, 125, 32),
        ] {
            self.move_view(id, x, y, w, h);
        }
        unsafe {
            SendMessageW(
                self.view(GROUPS),
                CB_SETDROPPEDWIDTH,
                self.px(275) as WPARAM,
                0,
            );
        }
        for id in [GROUPS, STICKER] {
            unsafe {
                SendMessageW(
                    self.view(id),
                    CB_SETITEMHEIGHT,
                    usize::MAX,
                    self.px(24) as LPARAM,
                );
            }
        }
        for slot in 0..PER_PAGE {
            let x = 228 + (slot % COLS) as i32 * 76;
            let y = 211 + (slot / COLS) as i32 * 82;
            self.move_view(GRID + slot as u16, x, y, 72, 75);
        }
        for idx in 0..library::PALETTE.len() {
            self.move_view(COLORS + idx as u16, 228 + idx as i32 * 47, 197, 41, 37);
        }
        self.visibility();
        self.refresh();
    }
    fn picked_item(&self) -> Option<&Item> {
        self.picked
            .and_then(|index| self.groups[self.group].icons.get(index))
    }
    fn active_source(&self) -> Option<Source> {
        match self.tab {
            Tab::Library => self.picked_item().map(|item| item.source.clone()),
            Tab::Design => self.design_source.clone(),
            Tab::Settings => None,
        }
    }
    fn first(&self) -> usize {
        self.page * PER_PAGE
    }
    fn page_len(&self) -> usize {
        self.filtered
            .len()
            .saturating_sub(self.first())
            .min(PER_PAGE)
    }
    fn page_item(&self, slot: usize) -> Option<&Item> {
        self.filtered
            .get(self.first() + slot)
            .and_then(|idx| self.groups[self.group].icons.get(*idx))
    }
    fn visibility(&self) {
        let show = |id, on| unsafe {
            ShowWindow(self.view(id), if on { SW_SHOWNA } else { SW_HIDE });
        };
        let enable = |id, on: bool| unsafe {
            EnableWindow(self.view(id), on.into());
        };
        for id in [TAB_MAIN, TAB_DESIGN, TAB_SETTINGS] {
            show(id, true);
        }
        let workspace = self.tab != Tab::Settings;
        let library = self.tab == Tab::Library;
        let design = self.tab == Tab::Design;
        for id in [TARGET, CHOOSE_TARGET, APPLY, RESTORE, DEFAULT, REFRESH] {
            show(id, workspace);
        }
        for id in [GROUPS, SEARCH, PREVIOUS, NEXT] {
            show(id, library);
        }
        for id in [COVER, REMOVE_COVER, STICKER, SAVE_DESIGN] {
            show(id, design);
        }
        for id in [
            ICON_PATH,
            CHOOSE_ICON_PATH,
            MENU,
            RESCAN,
            MODERN_MENU,
            CERTIFICATE,
        ] {
            show(id, !workspace);
        }
        for index in 0..library::PALETTE.len() {
            show(COLORS + index as u16, design);
        }
        for slot in 0..PER_PAGE {
            show(GRID + slot as u16, library && slot < self.page_len());
            enable(GRID + slot as u16, !self.busy);
        }
        enable(CHOOSE_TARGET, !self.busy);
        enable(PREVIOUS, self.page > 0);
        enable(NEXT, self.first() + PER_PAGE < self.filtered.len());
        enable(
            APPLY,
            self.target.is_some() && self.active_source().is_some() && !self.busy,
        );
        enable(RESTORE, self.has_backup && !self.busy);
        enable(DEFAULT, self.target.is_some() && !self.busy);
        enable(REFRESH, self.target.is_some() && !self.busy);
        enable(REMOVE_COVER, self.design.cover.is_some());
        enable(SAVE_DESIGN, self.design_source.is_some());
        enable(CERTIFICATE, self.modern_supported);
        enable(MODERN_MENU, self.modern_supported && !self.modern_busy);
    }
    fn fill_combo<'a>(&self, id: u16, values: impl Iterator<Item = &'a str>, selected: usize) {
        let hwnd = self.view(id);
        unsafe {
            SendMessageW(hwnd, CB_RESETCONTENT, 0, 0);
            for title in values {
                SendMessageW(hwnd, CB_ADDSTRING, 0, wide(title).as_ptr() as LPARAM);
            }
            SendMessageW(hwnd, CB_SETCURSEL, selected, 0);
        }
    }
    fn fill_groups(&self) {
        self.fill_combo(
            GROUPS,
            self.groups.iter().map(|group| group.title.as_str()),
            self.group,
        );
    }
    fn filter_icons(&mut self) {
        let query = library::search_key(self.search.trim());
        self.filtered = self.groups[self.group]
            .icons
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                (query.is_empty() || library::search_key(&item.name).contains(&query))
                    .then_some(idx)
            })
            .collect();
        self.page = 0;
        self.picked = None;
        self.chosen_preview = None;
        self.preview_serial += 1;
        self.load_page();
    }
    fn load_page(&mut self) {
        self.thumbnails.clear();
        let sources = (0..self.page_len())
            .filter_map(|slot| {
                let item = self.page_item(slot)?;
                windows::title(self.view(GRID + slot as u16), &item.name);
                Some(item.source.clone())
            })
            .collect::<Vec<_>>();
        let serial = self.grid_serial.fetch_add(1, Ordering::Relaxed) + 1;
        let latest = self.grid_serial.clone();
        let tx = self.sender.clone();
        let size = self.px(48) as u32;
        if !sources.is_empty() {
            thread::spawn(move || {
                let mut icons = Vec::with_capacity(sources.len());
                for source in sources {
                    if latest.load(Ordering::Relaxed) != serial {
                        return;
                    }
                    icons.push(library::preview(&source, size).ok());
                }
                let _ = tx.send(Message::Grid(serial, icons));
            });
        }
        self.visibility();
        self.refresh();
    }
    fn load_selected(&mut self) {
        self.chosen_preview = None;
        self.preview_serial += 1;
        let Some(item) = self.picked_item() else {
            return;
        };
        let source = item.source.clone();
        let serial = self.preview_serial;
        let size = self.px(105) as u32;
        let tx = self.sender.clone();
        thread::spawn(move || {
            let _ = tx.send(Message::Preview(
                serial,
                library::preview(&source, size).ok(),
            ));
        });
    }
    fn scan(&mut self, announce: bool) {
        self.scans += 1;
        if announce {
            self.status("Đang quét thư viện icon…", MUTED);
        }
        let root = self.settings.icon_directory.clone();
        let serial = self.scans;
        let tx = self.sender.clone();
        thread::spawn(move || {
            let mut extra = Vec::new();
            let mut error = None;
            match library::saved_group() {
                Ok(Some(group)) => extra.push(group),
                Ok(None) => {}
                Err(err) => error = Some(err.to_string()),
            }
            if let Some(root) = root {
                match library::user_groups(&root) {
                    Ok(groups) => extra.extend(groups),
                    Err(err) => error = Some(err.to_string()),
                }
            }
            let _ = tx.send(Message::Library(serial, extra, error));
        });
    }
    fn request_design(&mut self) {
        if self.tab == Tab::Design {
            self.notice.clear();
        }
        self.design_serial += 1;
        self.design_source = None;
        self.visibility();
        self.refresh();
        if !self.building {
            self.start_design();
        }
    }
    fn start_design(&mut self) {
        self.building = true;
        let serial = self.design_serial;
        let design = self.design.clone();
        let tx = self.sender.clone();
        thread::spawn(move || {
            let _ = tx.send(Message::Design(serial, library::compose(&design)));
        });
    }
    fn setting_picker(&mut self) {
        match windows::folder_picker(
            self.hwnd,
            "Chọn thư mục chứa icon",
            self.settings.icon_directory.as_deref(),
        ) {
            Ok(Some(path)) => {
                let settings = Settings {
                    icon_directory: Some(path),
                };
                match settings.save() {
                    Ok(()) => {
                        self.settings = settings;
                        self.update_addresses();
                        self.scan(true);
                    }
                    Err(err) => self.status(format!("Không lưu được thư viện. {err}"), ERROR),
                }
            }
            Ok(None) => {}
            Err(err) => self.status(err.to_string(), ERROR),
        }
    }
    fn toggle_menu(&mut self) {
        let enable = !self.menu_on;
        match windows::set_menu(enable) {
            Ok(()) => self.status(
                if enable {
                    "Đã thêm vào menu chuột phải."
                } else {
                    "Đã gỡ khỏi menu chuột phải."
                },
                ACCENT,
            ),
            Err(err) => self.status(format!("Không đổi được menu chuột phải. {err}"), ERROR),
        }
        self.update_menu();
    }
    fn request_modern_menu(&mut self, enable: Option<bool>) {
        if !self.modern_supported || self.modern_busy {
            return;
        }
        self.modern_busy = true;
        self.visibility();
        self.refresh();
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = match enable {
                Some(true) => modern::enable().map(|()| true),
                Some(false) => modern::remove().map(|()| false),
                None => modern::enabled(),
            };
            let _ = sender.send(Message::ModernMenu(enable, result));
        });
    }
    fn command(&mut self, id: u16, notification: u16) {
        if id == SEARCH && notification == EN_CHANGE as u16 {
            let mut buf = [0_u16; 151];
            let length =
                unsafe { GetWindowTextW(self.view(SEARCH), buf.as_mut_ptr(), buf.len() as i32) };
            self.search = String::from_utf16_lossy(&buf[..length as usize]);
            self.filter_icons();
            return;
        }
        if notification == CBN_SELCHANGE as u16 && matches!(id, GROUPS | STICKER) {
            let selected = unsafe { SendMessageW(self.view(id), CB_GETCURSEL, 0, 0) };
            if selected >= 0 {
                let selected = selected as usize;
                match id {
                    GROUPS if selected < self.groups.len() => {
                        self.group = selected;
                        self.filter_icons();
                    }
                    STICKER if selected < library::STICKERS.len() => {
                        self.design.sticker = selected;
                        self.request_design();
                    }
                    _ => {}
                }
            }
            return;
        }
        if notification != BN_CLICKED as u16 {
            return;
        }
        match id {
            TAB_MAIN | TAB_DESIGN | TAB_SETTINGS => {
                self.tab = match id {
                    TAB_MAIN => Tab::Library,
                    TAB_DESIGN => Tab::Design,
                    _ => Tab::Settings,
                };
                if self.tab == Tab::Design && self.design_serial == 0 {
                    self.request_design();
                }
                if self.tab == Tab::Settings {
                    self.update_menu();
                    self.request_modern_menu(None);
                }
                self.visibility();
                self.refresh();
            }
            CHOOSE_TARGET => match windows::folder_picker(
                self.hwnd,
                "Chọn thư mục cần đổi icon",
                self.target.as_deref(),
            ) {
                Ok(Some(target)) => {
                    self.has_backup = folder::can_restore(&target);
                    self.target = Some(target);
                    self.update_addresses();
                    self.visibility();
                    if self.has_backup {
                        self.update_folder(Action::Refresh);
                    } else {
                        self.status("", MUTED);
                    }
                }
                Ok(None) => {}
                Err(err) => self.status(err.to_string(), ERROR),
            },
            CHOOSE_ICON_PATH => self.setting_picker(),
            RESCAN => self.scan(true),
            MENU => self.toggle_menu(),
            MODERN_MENU => self.request_modern_menu(Some(self.modern_on != Some(true))),
            CERTIFICATE => match modern::show_certificate(self.hwnd) {
                Ok(()) => self.status(
                    "Chọn Máy tính cục bộ → Người đáng tin cậy (Trusted People).",
                    MUTED,
                ),
                Err(err) => self.status(err.to_string(), ERROR),
            },
            COVER => match windows::cover_picker(self.hwnd, self.design.cover.as_deref()) {
                Ok(Some(path)) => {
                    self.design.cover = Some(path);
                    self.request_design();
                }
                Ok(None) => {}
                Err(err) => self.status(err.to_string(), ERROR),
            },
            REMOVE_COVER => {
                self.design.cover = None;
                self.request_design();
            }
            SAVE_DESIGN => {
                if let Some(Source::Generated(bytes)) = &self.design_source {
                    match library::save_design(bytes, &self.design) {
                        Ok(path) => {
                            self.scan(false);
                            self.status(
                                format!(
                                    "Đã lưu {} vào bộ Mẫu đã lưu.",
                                    path.file_stem().unwrap_or_default().to_string_lossy()
                                ),
                                ACCENT,
                            );
                        }
                        Err(err) => self.status(format!("Không lưu được mẫu. {err}"), ERROR),
                    }
                }
            }
            APPLY => self.update_folder(Action::Apply),
            RESTORE => self.update_folder(Action::Restore),
            DEFAULT => self.update_folder(Action::Reset),
            REFRESH => self.update_folder(Action::Refresh),
            PREVIOUS if self.page > 0 => {
                self.page -= 1;
                self.load_page();
            }
            NEXT if self.first() + PER_PAGE < self.filtered.len() => {
                self.page += 1;
                self.load_page();
            }
            id if (GRID..GRID + PER_PAGE as u16).contains(&id) => {
                if let Some(index) = self.filtered.get(self.first() + usize::from(id - GRID)) {
                    self.picked = Some(*index);
                    self.load_selected();
                    self.visibility();
                    self.status("", MUTED);
                }
            }
            id if (COLORS..COLORS + library::PALETTE.len() as u16).contains(&id) => {
                self.design.color = usize::from(id - COLORS);
                self.request_design();
            }
            _ => {}
        }
    }
    fn update_folder(&mut self, action: Action) {
        if self.busy {
            return;
        }
        let Some(target) = self.target.clone() else {
            return;
        };
        let source = self.active_source();
        if matches!(action, Action::Apply) && source.is_none() {
            return;
        }
        self.busy = true;
        self.visibility();
        self.status(action.pending(), MUTED);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = match action {
                Action::Apply => library::folder_icon(&source.expect("selected icon"))
                    .and_then(|data| folder::apply(&target, &data)),
                Action::Restore => folder::restore(&target),
                Action::Reset => folder::reset_default(&target),
                Action::Refresh => folder::refresh(&target),
            };
            let _ = tx.send(Message::Updated(action, result));
        });
    }
    fn poll(&mut self) {
        while let Ok(message) = self.receiver.try_recv() {
            match message {
                Message::Library(serial, extra, error) if serial == self.scans => {
                    let current = self.groups[self.group].title.clone();
                    self.groups = library::builtin();
                    self.groups.extend(extra);
                    self.group = self
                        .groups
                        .iter()
                        .position(|group| group.title == current)
                        .unwrap_or(0);
                    self.fill_groups();
                    self.filter_icons();
                    if let Some(error) = error {
                        self.status(error, ERROR);
                    } else if self.notice.starts_with("Đang quét") {
                        self.status("Đã cập nhật thư viện icon.", ACCENT);
                    }
                }
                Message::Grid(serial, icons)
                    if serial == self.grid_serial.load(Ordering::Relaxed) =>
                {
                    let px = self.px(48);
                    self.thumbnails = icons
                        .into_iter()
                        .map(|data| data.and_then(|bytes| Icon::from_resource(&bytes, px)))
                        .collect();
                    self.refresh();
                }
                Message::Preview(serial, bytes) if serial == self.preview_serial => {
                    self.chosen_preview =
                        bytes.and_then(|bytes| Icon::from_resource(&bytes, self.px(105)));
                    self.refresh();
                }
                Message::Design(serial, result) => {
                    self.building = false;
                    if serial != self.design_serial {
                        self.start_design();
                        continue;
                    }
                    match result {
                        Ok(ico) => {
                            let source = Source::Generated(ico);
                            let px = self.px(105);
                            self.preview = library::preview(&source, px as u32)
                                .ok()
                                .and_then(|raw| Icon::from_resource(&raw, px));
                            self.design_source = Some(source);
                        }
                        Err(err) => self.status(format!("{err:#}"), ERROR),
                    }
                    self.visibility();
                    self.refresh();
                }
                Message::ModernMenu(requested, result) => {
                    self.modern_busy = false;
                    match result {
                        Ok(enabled) => {
                            self.modern_on = Some(enabled);
                            windows::title(
                                self.view(MODERN_MENU),
                                if enabled {
                                    "Gỡ menu chính"
                                } else {
                                    "Bật menu chính"
                                },
                            );
                            if requested.is_some() {
                                self.status(
                                    if enabled {
                                        "Đã đăng ký menu Windows 11. Có thể cần mở lại Explorer."
                                    } else {
                                        "Đã gỡ menu chính của Windows 11."
                                    },
                                    ACCENT,
                                );
                            }
                        }
                        Err(err) => {
                            if requested.is_none() {
                                self.modern_on = None;
                            }
                            self.status(err.to_string(), ERROR);
                        }
                    }
                    self.visibility();
                    self.refresh();
                }
                Message::Updated(action, result) => {
                    self.busy = false;
                    self.has_backup = self.target.as_deref().is_some_and(folder::can_restore);
                    self.visibility();
                    match result {
                        Ok(()) => self.status(action.done(), ACCENT),
                        Err(err) => self.status(format!("{err:#}"), ERROR),
                    }
                }
                _ => {}
            }
        }
    }

    fn text(&self, dc: HDC, mut rect: RECT, caption: &str, font: HFONT, color: u32, flags: u32) {
        let mut value = wide(caption);
        unsafe {
            let old = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, color_ref(color));
            DrawTextW(
                dc,
                value.as_mut_ptr(),
                value.len() as i32 - 1,
                &mut rect,
                flags | DT_NOPREFIX,
            );
            SelectObject(dc, old);
        }
    }
    fn label(&self, dc: HDC, bounds: (i32, i32, i32, i32), caption: &str, font: HFONT, color: u32) {
        let (x, y, w, h) = bounds;
        self.text(
            dc,
            self.box_rect(x, y, w, h),
            caption,
            font,
            color,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
    }
    fn block(&self, dc: HDC, rect: RECT, fill: u32, border: u32, radius: i32) {
        unsafe {
            let pen = SelectObject(dc, GetStockObject(DC_PEN));
            let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
            SetDCPenColor(dc, color_ref(border));
            SetDCBrushColor(dc, color_ref(fill));
            if radius == 0 {
                Rectangle(dc, rect.left, rect.top, rect.right, rect.bottom);
            } else {
                RoundRect(
                    dc,
                    rect.left,
                    rect.top,
                    rect.right,
                    rect.bottom,
                    self.px(radius),
                    self.px(radius),
                );
            }
            SelectObject(dc, brush);
            SelectObject(dc, pen);
        }
    }
    fn paint(&self) {
        let mut ps = PAINTSTRUCT::default();
        let dc = unsafe { BeginPaint(self.hwnd, &mut ps) };
        self.block(dc, self.box_rect(0, 0, WIDTH, HEIGHT), BG, BG, 0);
        self.block(dc, self.box_rect(0, 0, WIDTH, 104), PAPER, PAPER, 0);
        self.block(dc, self.box_rect(0, 0, WIDTH, 3), ACCENT, ACCENT, 0);
        self.block(dc, self.box_rect(0, 103, WIDTH, 1), BORDER, BORDER, 0);
        unsafe {
            DrawIconEx(
                dc,
                self.px(20),
                self.px(17),
                self.logo,
                self.px(34),
                self.px(34),
                0,
                null_mut(),
                DI_NORMAL,
            );
        }
        self.label(
            dc,
            (65, 15, 512, 38),
            "ExtraIconFolder",
            self.fonts.title,
            INK,
        );
        if self.tab == Tab::Settings {
            self.paint_settings(dc);
        } else {
            self.paint_target(dc);
            self.block(dc, self.box_rect(214, 120, 406, 478), PAPER, BORDER, 5);
            if self.tab == Tab::Library {
                self.paint_library(dc);
            } else {
                self.paint_design(dc);
            }
        }
        if !self.notice.is_empty() {
            self.block(
                dc,
                self.box_rect(20, 609, 2, 20),
                self.notice_color,
                self.notice_color,
                0,
            );
            self.label(
                dc,
                (29, 606, 592, 26),
                &self.notice,
                self.fonts.small,
                self.notice_color,
            );
        }
        unsafe {
            EndPaint(self.hwnd, &ps);
        }
    }
    fn paint_target(&self, dc: HDC) {
        self.block(dc, self.box_rect(20, 120, 180, 478), PAPER, BORDER, 5);
        self.label(
            dc,
            (32, 130, 154, 20),
            "Thư mục đích",
            self.fonts.strong,
            INK,
        );
        let target = self.target.as_deref().map(|path| {
            path.file_name()
                .map_or_else(|| display(path), |name| name.to_string_lossy().into_owned())
        });
        self.label(
            dc,
            (32, 194, 154, 23),
            target.as_deref().unwrap_or("Chưa chọn thư mục"),
            self.fonts.normal,
            INK,
        );
        self.block(dc, self.box_rect(32, 258, 154, 162), PREVIEW_BG, BORDER, 4);
        self.label(dc, (42, 263, 134, 20), "Xem trước", self.fonts.small, MUTED);
        let current = if self.tab == Tab::Library {
            self.chosen_preview.as_ref()
        } else {
            self.preview.as_ref()
        };
        if let Some(icon) = current.or(self.standard.as_ref()) {
            unsafe {
                DrawIconEx(
                    dc,
                    self.px(56),
                    self.px(284),
                    icon.0,
                    self.px(105),
                    self.px(105),
                    0,
                    null_mut(),
                    DI_NORMAL,
                );
            }
        }
        let caption = if self.tab == Tab::Design {
            if self.building {
                "Đang dựng mẫu…"
            } else {
                library::PALETTE[self.design.color].0
            }
        } else {
            self.picked_item()
                .map_or("Mẫu thư mục", |item| item.name.as_str())
        };
        self.text(
            dc,
            self.box_rect(38, 390, 142, 22),
            caption,
            self.fonts.small,
            MUTED,
            DT_CENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_VCENTER,
        );
    }
    fn paint_library(&self, dc: HDC) {
        self.label(
            dc,
            (228, 130, 378, 22),
            "Thư viện icon",
            self.fonts.strong,
            INK,
        );
        self.block(dc, self.box_rect(228, 198, 378, 1), BORDER, BORDER, 0);
        if self.filtered.is_empty() {
            self.label(
                dc,
                (240, 230, 355, 26),
                "Không tìm thấy icon phù hợp",
                self.fonts.normal,
                MUTED,
            );
        }
        let shown = if self.filtered.is_empty() {
            "0 icon".into()
        } else if self.filtered.len() <= PER_PAGE {
            format!("{} icon", self.filtered.len())
        } else {
            format!(
                "{}–{} / {} icon",
                self.first() + 1,
                self.first() + self.page_len(),
                self.filtered.len()
            )
        };
        self.label(dc, (228, 552, 272, 34), &shown, self.fonts.small, MUTED);
    }
    fn paint_design(&self, dc: HDC) {
        self.label(
            dc,
            (228, 130, 378, 23),
            "Tạo icon thư mục",
            self.fonts.strong,
            INK,
        );
        self.label(
            dc,
            (228, 164, 378, 23),
            "Màu thư mục",
            self.fonts.normal,
            INK,
        );
        self.label(dc, (228, 251, 378, 23), "Ảnh bìa", self.fonts.normal, INK);
        let cover = self
            .design
            .cover
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy());
        if let Some(cover) = cover {
            self.label(dc, (421, 285, 185, 31), &cover, self.fonts.small, MUTED);
        }
        self.label(dc, (228, 334, 378, 23), "Nhãn dán", self.fonts.normal, INK);
        self.block(dc, self.box_rect(228, 417, 378, 1), BORDER, BORDER, 0);
        self.label(
            dc,
            (229, 477, 372, 24),
            "Mẫu đã lưu xuất hiện trong thư viện icon.",
            self.fonts.small,
            MUTED,
        );
    }
    fn paint_settings(&self, dc: HDC) {
        self.block(dc, self.box_rect(20, 120, 600, 119), PAPER, BORDER, 5);
        self.label(
            dc,
            (36, 132, 565, 23),
            "Thư mục icon cá nhân",
            self.fonts.strong,
            INK,
        );
        self.label(
            dc,
            (36, 155, 565, 22),
            "Duyệt .ico, .png và .jpg theo các thư mục con.",
            self.fonts.small,
            MUTED,
        );
        self.block(dc, self.box_rect(20, 254, 600, 112), PAPER, BORDER, 5);
        self.label(
            dc,
            (36, 268, 565, 23),
            "Menu chuột phải kiểu cũ",
            self.fonts.strong,
            INK,
        );
        self.label(
            dc,
            (36, 290, 565, 23),
            "Trên Windows 11, mở Hiển thị thêm tùy chọn.",
            self.fonts.small,
            MUTED,
        );
        self.label(
            dc,
            (36, 315, 398, 30),
            if self.menu_on {
                "Đã thêm ExtraIconFolder"
            } else {
                "Chưa thêm ExtraIconFolder"
            },
            self.fonts.normal,
            if self.menu_on { ACCENT } else { MUTED },
        );
        self.block(dc, self.box_rect(20, 382, 600, 129), PAPER, BORDER, 5);
        self.label(
            dc,
            (36, 395, 565, 23),
            "Menu chính của Windows 11",
            self.fonts.strong,
            INK,
        );
        self.label(
            dc,
            (36, 421, 565, 22),
            "Bật lần đầu cần tin cậy chứng chỉ ExtraIconFolder.",
            self.fonts.small,
            MUTED,
        );
        let status = if !self.modern_supported {
            "Dùng trên Windows 11"
        } else if self.modern_busy {
            "Đang kiểm tra gói menu…"
        } else if self.modern_on == Some(true) {
            "Đã đăng ký menu chính"
        } else {
            "Có thể bật trong Explorer"
        };
        self.label(
            dc,
            (36, 460, 275, 33),
            status,
            self.fonts.normal,
            if self.modern_on == Some(true) {
                ACCENT
            } else {
                MUTED
            },
        );
    }
    fn draw_button(&self, info: &DRAWITEMSTRUCT) {
        let id = info.CtlID as u16;
        let dc = info.hDC;
        let mut r = info.rcItem;
        r.right -= 1;
        r.bottom -= 1;
        let disabled = info.itemState & ODS_DISABLED != 0;
        let pressed = info.itemState & ODS_SELECTED != 0;
        let focused = info.itemState & ODS_FOCUS != 0;
        if (GRID..GRID + PER_PAGE as u16).contains(&id) {
            let slot = usize::from(id - GRID);
            let Some(item) = self.page_item(slot) else {
                return;
            };
            let selected = self.filtered.get(self.first() + slot).copied() == self.picked;
            self.block(
                dc,
                r,
                if selected || pressed { TINT } else { PAPER },
                if selected || focused { ACCENT } else { PAPER },
                5,
            );
            let size = self.px(48);
            if let Some(Some(icon)) = self.thumbnails.get(slot) {
                unsafe {
                    DrawIconEx(
                        dc,
                        (r.right - size) / 2,
                        self.px(2),
                        icon.0,
                        size,
                        size,
                        0,
                        null_mut(),
                        DI_NORMAL,
                    );
                }
            }
            let label = RECT {
                left: self.px(4),
                right: r.right - self.px(4),
                top: self.px(48),
                bottom: r.bottom - self.px(1),
            };
            self.text(
                dc,
                label,
                &item.name,
                self.fonts.small,
                INK,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            return;
        }
        if (COLORS..COLORS + library::PALETTE.len() as u16).contains(&id) {
            let index = usize::from(id - COLORS);
            let selected = self.design.color == index;
            self.block(
                dc,
                r,
                PAPER,
                if selected || focused { ACCENT } else { BORDER },
                4,
            );
            let margin = self.px(5);
            let square = RECT {
                left: margin,
                top: margin,
                right: r.right - margin,
                bottom: r.bottom - margin,
            };
            let color = library::PALETTE[index].1;
            self.block(dc, square, color, color, 3);
            if selected {
                let x = (square.left + square.right) / 2;
                let y = (square.top + square.bottom) / 2;
                unsafe {
                    let pen = CreatePen(PS_SOLID as i32, self.px(2).max(1), color_ref(INK));
                    let old = SelectObject(dc, pen);
                    MoveToEx(dc, x - self.px(6), y, null_mut());
                    LineTo(dc, x - self.px(2), y + self.px(4));
                    LineTo(dc, x + self.px(6), y - self.px(5));
                    SelectObject(dc, old);
                    DeleteObject(pen);
                }
            }
            return;
        }
        let (label, primary, active_tab) = match id {
            TAB_MAIN => ("Thư viện", false, self.tab == Tab::Library),
            TAB_DESIGN => ("Tùy biến", false, self.tab == Tab::Design),
            TAB_SETTINGS => ("Cài đặt", false, self.tab == Tab::Settings),
            CHOOSE_TARGET => ("Chọn thư mục…", false, false),
            CHOOSE_ICON_PATH => ("Đổi thư mục…", false, false),
            APPLY => ("Áp dụng icon", true, false),
            RESTORE => ("Khôi phục icon gốc", false, false),
            DEFAULT => ("Trả về mặc định", false, false),
            REFRESH => ("Làm mới icon", false, false),
            PREVIOUS => ("‹", false, false),
            NEXT => ("›", false, false),
            COVER => ("Chọn ảnh…", false, false),
            REMOVE_COVER => ("Bỏ ảnh", false, false),
            SAVE_DESIGN => ("Lưu mẫu", true, false),
            RESCAN => ("Quét", false, false),
            MENU if self.menu_on => ("Gỡ khỏi menu", false, false),
            MENU => ("Thêm vào menu", true, false),
            MODERN_MENU if self.modern_on == Some(true) => ("Gỡ menu chính", false, false),
            MODERN_MENU => ("Bật menu chính", true, false),
            CERTIFICATE => ("Chứng chỉ…", false, false),
            _ => return,
        };
        let tab = matches!(id, TAB_MAIN | TAB_DESIGN | TAB_SETTINGS);
        let fill = if disabled {
            BG
        } else if primary {
            if pressed { FOCUS } else { ACCENT }
        } else if active_tab || pressed {
            TINT
        } else {
            PAPER
        };
        let border = if focused {
            ACCENT
        } else if tab || primary && !disabled {
            fill
        } else {
            BORDER
        };
        self.block(dc, r, fill, border, 4);
        if active_tab {
            self.block(
                dc,
                RECT {
                    left: self.px(4),
                    top: r.bottom - self.px(3),
                    right: r.right - self.px(3),
                    bottom: r.bottom,
                },
                ACCENT,
                ACCENT,
                0,
            );
        }
        let color = if disabled {
            0x627475
        } else if primary {
            PAPER
        } else if active_tab {
            FOCUS
        } else {
            INK
        };
        self.text(
            dc,
            r,
            label,
            self.fonts.strong,
            color,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
    }
}
fn current(hwnd: HWND) -> Option<&'static RefCell<Ui>> {
    let pointer = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<Ui>;
    unsafe { pointer.as_ref() }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            if let Some(state) = current(hwnd).and_then(|ui| ui.try_borrow().ok()) {
                state.paint();
                return 0;
            }
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            let dc = w as HDC;
            unsafe {
                SetBkMode(dc, OPAQUE as i32);
                SetBkColor(dc, color_ref(PAPER));
                SetTextColor(dc, color_ref(INK));
                return GetStockObject(WHITE_BRUSH) as LRESULT;
            }
        }
        WM_DRAWITEM => {
            let info = unsafe { (l as *const DRAWITEMSTRUCT).as_ref() };
            if let (Some(state), Some(info)) =
                (current(hwnd).and_then(|ui| ui.try_borrow().ok()), info)
            {
                state.draw_button(info);
                return 1;
            }
        }
        WM_COMMAND => {
            if let Some(mut state) = current(hwnd).and_then(|ui| ui.try_borrow_mut().ok()) {
                state.command((w & 0xffff) as u16, ((w >> 16) & 0xffff) as u16);
                return 0;
            }
        }
        WM_TIMER if w == TIMER => {
            if let Some(mut state) = current(hwnd).and_then(|ui| ui.try_borrow_mut().ok()) {
                state.poll();
            }
            return 0;
        }
        WM_DPICHANGED => {
            if let Some(mut state) = current(hwnd).and_then(|ui| ui.try_borrow_mut().ok()) {
                state.dpi = (w & 0xffff) as i32;
                let dpi = state.dpi;
                let fonts = std::mem::replace(&mut state.fonts, Fonts::new(dpi));
                if let Some(rect) = unsafe { (l as *const RECT).as_ref() } {
                    unsafe {
                        SetWindowPos(
                            hwnd,
                            null_mut(),
                            rect.left,
                            rect.top,
                            rect.right - rect.left,
                            rect.bottom - rect.top,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
                state.layout();
                drop(fonts);
                state.load_standard();
                state.load_page();
                state.load_selected();
                if state.design_serial > 0 {
                    state.request_design();
                }
            }
            return 0;
        }
        WM_CLOSE => {
            if current(hwnd)
                .and_then(|cell| cell.try_borrow().ok())
                .is_some_and(|state| state.busy)
            {
                return 0;
            }
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER);
                PostQuitMessage(0);
            }
            return 0;
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut RefCell<Ui>;
            if !ptr.is_null() {
                unsafe {
                    drop(Box::from_raw(ptr));
                }
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

pub fn run(target: Option<PathBuf>) -> Result<()> {
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }
    let result = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
    ensure!(
        result >= 0,
        "Không khởi tạo được trình chọn thư mục (0x{:x})",
        result
    );
    let _com = Com;
    let class = wide("ExtraIconFolder.Window");
    let title = wide("ExtraIconFolder");
    let hinst = unsafe { GetModuleHandleW(null()) };
    let logo = unsafe { LoadIconW(hinst, handle(101).cast()) };
    let wc = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: hinst,
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        hIcon: logo,
        lpszClassName: class.as_ptr(),
        ..WNDCLASSW::default()
    };
    ensure!(
        unsafe { RegisterClassW(&wc) } != 0,
        "Không tạo được lớp cửa sổ"
    );
    let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let mut outer = RECT {
        left: 0,
        top: 0,
        right: WIDTH * dpi as i32 / 96,
        bottom: HEIGHT * dpi as i32 / 96,
    };
    unsafe {
        AdjustWindowRectExForDpi(&mut outer, style, 0, 0, dpi);
    }
    let width = outer.right - outer.left;
    let height = outer.bottom - outer.top;
    let mut work = RECT::default();
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
    }
    let x = work.left + ((work.right - work.left - width) / 2).max(0);
    let y = work.top + ((work.bottom - work.top - height) / 2).max(0);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            title.as_ptr(),
            style,
            x,
            y,
            width,
            height,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        )
    };
    if hwnd.is_null() {
        return Err(std::io::Error::last_os_error()).context("Không tạo được cửa sổ");
    }
    let ui = Box::into_raw(Box::new(RefCell::new(Ui::new(hwnd, logo, target))));
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ui as isize);
    }
    let result = unsafe { &*ui }.borrow_mut().init();
    if let Err(error) = result {
        unsafe {
            DestroyWindow(hwnd);
        }
        return Err(error);
    }
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetFocus((*ui).borrow().view(CHOOSE_TARGET));
        let mut msg = MSG::default();
        loop {
            let state = GetMessageW(&mut msg, null_mut(), 0, 0);
            if state <= 0 {
                break;
            }
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    Ok(())
}
