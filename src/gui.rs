use crate::{
    folder,
    library::{self, Group, Settings, Source},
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
        Controls::{DRAWITEMSTRUCT, EM_SETMARGINS, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
        HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow},
        Input::KeyboardAndMouse::{EnableWindow, SetFocus},
        WindowsAndMessaging::*,
    },
};

const WIDTH: i32 = 640;
const HEIGHT: i32 = 640;
const PER_PAGE: usize = 12;
const TAB_MAIN: u16 = 101;
const TAB_SETTINGS: u16 = 102;
const TARGET: u16 = 103;
const CHOOSE_TARGET: u16 = 104;
const GROUPS: u16 = 105;
const PREVIOUS: u16 = 106;
const NEXT: u16 = 107;
const APPLY: u16 = 108;
const RESTORE: u16 = 109;
const ICON_PATH: u16 = 110;
const CHOOSE_ICON_PATH: u16 = 111;
const MENU: u16 = 112;
const GRID: u16 = 120;
const LAST: usize = GRID as usize + PER_PAGE;
const TIMER: usize = 1;
const CLIENT_BG: u32 = 0xf3f5fa;
const PAPER: u32 = 0xffffff;
const INK: u32 = 0x192440;
const MUTED: u32 = 0x4d5b75;
const BORDER: u32 = 0xd8dfec;
const ACCENT: u32 = 0x3155bc;
const FOCUS: u32 = 0x244294;
const SOFT_ACCENT: u32 = 0xe8efff;
const SUCCESS: u32 = 0x176b58;
const ERROR: u32 = 0xac264b;

enum Message {
    Library(u64, Result<Vec<Group>>),
    Previews(u64, Vec<Option<Vec<u8>>>),
    Updated(Result<()>, bool),
}

struct Icon(HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DestroyIcon(self.0);
            }
        }
    }
}

#[derive(Default)]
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
            title: font(dpi, 29, 700),
            strong: font(dpi, 16, 650),
            normal: font(dpi, 15, 400),
            small: font(dpi, 13, 500),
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
    tab_settings: bool,
    target: Option<PathBuf>,
    has_backup: bool,
    settings: Settings,
    menu_on: bool,
    groups: Vec<Group>,
    group: usize,
    page: usize,
    picked: Option<usize>,
    thumbnails: Vec<Option<Icon>>,
    notice: String,
    notice_color: u32,
    busy: bool,
    scans: u64,
    previews: Arc<AtomicU64>,
    sender: mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
}

impl Ui {
    fn new(hwnd: HWND, logo: HICON, target: Option<PathBuf>) -> Self {
        let (sender, receiver) = mpsc::channel();
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
        let (settings, notice, notice_color) = match Settings::load() {
            Ok(settings) => (settings, String::new(), MUTED),
            Err(err) => (Settings::default(), format!("{err}"), ERROR),
        };
        let target = target.filter(|path| path.is_dir());
        Self {
            hwnd,
            views: [null_mut(); LAST],
            dpi,
            fonts: Fonts::new(dpi),
            logo,
            tab_settings: false,
            has_backup: target.as_deref().is_some_and(folder::can_restore),
            target,
            settings,
            menu_on: windows::menu_enabled(),
            groups: library::builtin(),
            group: 0,
            page: 0,
            picked: None,
            thumbnails: Vec::new(),
            notice,
            notice_color,
            busy: false,
            scans: 0,
            previews: Arc::new(AtomicU64::new(0)),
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
            for hwnd in self.views.iter().filter(|hwnd| !hwnd.is_null()) {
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
        let button = u32::try_from(BS_OWNERDRAW).expect("button styles") | WS_TABSTOP;
        let field = WS_BORDER | ES_AUTOHSCROLL as u32 | ES_READONLY as u32 | WS_TABSTOP;
        self.create(TAB_MAIN, "BUTTON", "Thay đổi Icon", button)?;
        self.create(TAB_SETTINGS, "BUTTON", "Cài đặt", button)?;
        self.create(TARGET, "EDIT", "", field)?;
        self.create(CHOOSE_TARGET, "BUTTON", "Chọn thư mục…", button)?;
        self.create(
            GROUPS,
            "COMBOBOX",
            "",
            (CBS_DROPDOWNLIST | CBS_HASSTRINGS | CBS_NOINTEGRALHEIGHT) as u32
                | WS_VSCROLL
                | WS_TABSTOP,
        )?;
        for slot in 0..PER_PAGE {
            self.create(GRID + slot as u16, "BUTTON", "", button)?;
        }
        self.create(PREVIOUS, "BUTTON", "‹", button)?;
        self.create(NEXT, "BUTTON", "›", button)?;
        self.create(RESTORE, "BUTTON", "Khôi phục icon cũ", button)?;
        self.create(APPLY, "BUTTON", "Áp dụng icon", button)?;
        self.create(ICON_PATH, "EDIT", "", field)?;
        self.create(CHOOSE_ICON_PATH, "BUTTON", "Chọn thư mục…", button)?;
        self.create(MENU, "BUTTON", "", button)?;
        self.update_addresses();
        self.update_menu();
        self.layout();
        if self.settings.icon_directory.is_some() {
            self.scan();
        } else {
            self.fill_groups();
            self.load_page();
        }
        unsafe {
            SetTimer(self.hwnd, TIMER, 65, None);
        }
        Ok(())
    }
    fn update_addresses(&self) {
        let target = self
            .target
            .as_deref()
            .map(display)
            .unwrap_or_else(|| "Chưa chọn thư mục".into());
        let icons = self
            .settings
            .icon_directory
            .as_deref()
            .map(display)
            .unwrap_or_else(|| "Đang dùng bộ icon có sẵn".into());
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
        for hwnd in self.views.iter().filter(|hwnd| !hwnd.is_null()) {
            unsafe {
                SendMessageW(*hwnd, WM_SETFONT, self.fonts.normal as WPARAM, 1);
            }
        }
        for id in [TARGET, ICON_PATH] {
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
        self.move_view(TAB_MAIN, 26, 79, 292, 41);
        self.move_view(TAB_SETTINGS, 322, 79, 292, 41);
        self.move_view(TARGET, 24, 167, 449, 32);
        self.move_view(CHOOSE_TARGET, 483, 167, 133, 32);
        self.move_view(GROUPS, 24, 238, 592, 260);
        unsafe {
            SendMessageW(
                self.view(GROUPS),
                CB_SETITEMHEIGHT,
                usize::MAX,
                self.px(27) as LPARAM,
            );
        }
        for slot in 0..PER_PAGE {
            let column = (slot % 4) as i32;
            let row = (slot / 4) as i32;
            self.move_view(
                GRID + slot as u16,
                24 + column * 150,
                281 + row * 75,
                142,
                68,
            );
        }
        self.move_view(PREVIOUS, 536, 512, 36, 29);
        self.move_view(NEXT, 580, 512, 36, 29);
        self.move_view(RESTORE, 24, 585, 170, 35);
        self.move_view(APPLY, 450, 585, 166, 35);
        self.move_view(ICON_PATH, 42, 202, 413, 32);
        self.move_view(CHOOSE_ICON_PATH, 465, 202, 133, 32);
        self.move_view(MENU, 452, 346, 146, 34);
        self.visibility();
        self.refresh();
    }
    fn active_group(&self) -> &Group {
        &self.groups[self.group]
    }
    fn first(&self) -> usize {
        self.page * PER_PAGE
    }
    fn item_count(&self) -> usize {
        self.active_group().icons.len()
    }
    fn page_len(&self) -> usize {
        (self.item_count().saturating_sub(self.first())).min(PER_PAGE)
    }
    fn page_item(&self, slot: usize) -> Option<&library::Item> {
        self.active_group().icons.get(self.first() + slot)
    }
    fn visibility(&self) {
        let show = |id, state| unsafe {
            ShowWindow(self.view(id), if state { SW_SHOWNA } else { SW_HIDE });
        };
        let enable = |id, state: bool| unsafe {
            EnableWindow(self.view(id), state.into());
        };
        show(TAB_MAIN, true);
        show(TAB_SETTINGS, true);
        for id in [
            TARGET,
            CHOOSE_TARGET,
            GROUPS,
            PREVIOUS,
            NEXT,
            APPLY,
            RESTORE,
        ] {
            show(id, !self.tab_settings);
        }
        for id in [ICON_PATH, CHOOSE_ICON_PATH, MENU] {
            show(id, self.tab_settings);
        }
        for slot in 0..PER_PAGE {
            show(
                GRID + slot as u16,
                !self.tab_settings && slot < self.page_len(),
            );
            enable(GRID + slot as u16, !self.busy);
        }
        enable(CHOOSE_TARGET, !self.busy);
        enable(GROUPS, !self.busy);
        enable(CHOOSE_ICON_PATH, !self.busy);
        enable(PREVIOUS, self.page > 0 && !self.busy);
        enable(
            NEXT,
            self.first() + PER_PAGE < self.item_count() && !self.busy,
        );
        enable(
            APPLY,
            self.target.is_some() && self.picked.is_some() && !self.busy,
        );
        enable(RESTORE, self.has_backup && !self.busy);
    }
    fn fill_groups(&self) {
        let cb = self.view(GROUPS);
        unsafe {
            SendMessageW(cb, CB_RESETCONTENT, 0, 0);
            for item in &self.groups {
                let name = wide(&item.title);
                SendMessageW(cb, CB_ADDSTRING, 0, name.as_ptr() as LPARAM);
            }
            SendMessageW(cb, CB_SETCURSEL, self.group, 0);
        }
    }
    fn load_page(&mut self) {
        self.picked = None;
        self.thumbnails.clear();
        let first = self.first();
        let items = &self.active_group().icons[first..first + self.page_len()];
        for (slot, item) in items.iter().enumerate() {
            windows::title(self.view(GRID + slot as u16), &item.name);
        }
        let sources = items
            .iter()
            .map(|item| item.source.clone())
            .collect::<Vec<_>>();
        let generation = self.previews.fetch_add(1, Ordering::Relaxed) + 1;
        let previews = self.previews.clone();
        let sender = self.sender.clone();
        let pixels = self.px(42) as u32;
        if !sources.is_empty() {
            thread::spawn(move || {
                let mut data = Vec::with_capacity(sources.len());
                for source in sources {
                    if previews.load(Ordering::Relaxed) != generation {
                        return;
                    }
                    data.push(library::preview(&source, pixels).ok());
                }
                let _ = sender.send(Message::Previews(generation, data));
            });
        }
        self.visibility();
        self.refresh();
    }
    fn scan(&mut self) {
        self.scans += 1;
        self.groups.truncate(3);
        self.group = 0;
        self.page = 0;
        self.fill_groups();
        self.load_page();
        if let Some(path) = self.settings.icon_directory.clone() {
            self.status("Đang đọc thư viện icon cá nhân…", MUTED);
            let generation = self.scans;
            let sender = self.sender.clone();
            thread::spawn(move || {
                let _ = sender.send(Message::Library(generation, library::user_groups(&path)));
            });
        }
    }
    fn command(&mut self, id: u16, notification: u16) {
        if id == GROUPS && notification == CBN_SELCHANGE as u16 {
            let choice = unsafe { SendMessageW(self.view(GROUPS), CB_GETCURSEL, 0, 0) };
            if choice >= 0 && (choice as usize) < self.groups.len() {
                self.group = choice as usize;
                self.page = 0;
                self.load_page();
            }
        }
        if notification != BN_CLICKED as u16 {
            return;
        }
        match id {
            TAB_MAIN | TAB_SETTINGS => {
                self.tab_settings = id == TAB_SETTINGS;
                if self.tab_settings {
                    self.update_menu();
                }
                self.visibility();
                self.refresh();
            }
            CHOOSE_TARGET => match windows::folder_picker(
                self.hwnd,
                "Chọn thư mục cần thay đổi icon",
                self.target.as_deref(),
            ) {
                Ok(Some(path)) => {
                    if !path.is_dir() {
                        self.status("Đường dẫn đã chọn không phải thư mục.", ERROR);
                        return;
                    }
                    self.has_backup = folder::can_restore(&path);
                    self.target = Some(path);
                    self.update_addresses();
                    self.visibility();
                    self.status("", MUTED);
                }
                Ok(None) => {}
                Err(err) => self.status(err.to_string(), ERROR),
            },
            CHOOSE_ICON_PATH => match windows::folder_picker(
                self.hwnd,
                "Chọn thư mục chứa icon",
                self.settings.icon_directory.as_deref(),
            ) {
                Ok(Some(path)) => {
                    if !path.is_dir() {
                        self.status("Không mở được thư mục chứa icon.", ERROR);
                        return;
                    }
                    let updated = Settings {
                        icon_directory: Some(path),
                    };
                    match updated.save() {
                        Ok(()) => {
                            self.settings = updated;
                            self.update_addresses();
                            self.scan();
                        }
                        Err(err) => {
                            self.status(format!("Không lưu được thư mục icon. {err}"), ERROR)
                        }
                    }
                }
                Ok(None) => {}
                Err(err) => self.status(err.to_string(), ERROR),
            },
            MENU => {
                let enable = !self.menu_on;
                match windows::set_menu(enable) {
                    Ok(()) => self.status(
                        if enable {
                            "Đã thêm vào menu chuột phải."
                        } else {
                            "Đã gỡ khỏi menu chuột phải."
                        },
                        SUCCESS,
                    ),
                    Err(err) => {
                        self.status(format!("Không đổi được menu chuột phải. {err}"), ERROR)
                    }
                }
                self.update_menu();
            }
            APPLY => self.update_folder(false),
            RESTORE => self.update_folder(true),
            PREVIOUS if self.page > 0 => {
                self.page -= 1;
                self.load_page();
            }
            NEXT if self.first() + PER_PAGE < self.item_count() => {
                self.page += 1;
                self.load_page();
            }
            id if (GRID..GRID + PER_PAGE as u16).contains(&id) => {
                let slot = usize::from(id - GRID);
                if slot < self.page_len() {
                    self.picked = Some(slot);
                    self.visibility();
                    self.status("", MUTED);
                }
            }
            _ => {}
        }
    }
    fn update_folder(&mut self, restore: bool) {
        if self.busy {
            return;
        }
        let Some(target) = self.target.clone() else {
            return;
        };
        let source: Option<Source> = if restore {
            None
        } else {
            let Some(item) = self.picked.and_then(|slot| self.page_item(slot)) else {
                return;
            };
            Some(item.source.clone())
        };
        self.busy = true;
        self.visibility();
        self.status(
            if restore {
                "Đang khôi phục icon…"
            } else {
                "Đang áp dụng icon…"
            },
            MUTED,
        );
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = if let Some(source) = source {
                library::folder_icon(&source).and_then(|bytes| folder::apply(&target, &bytes))
            } else {
                folder::restore(&target)
            };
            let _ = sender.send(Message::Updated(result, restore));
        });
    }
    fn poll(&mut self) {
        while let Ok(message) = self.receiver.try_recv() {
            match message {
                Message::Library(generation, result) if generation == self.scans => match result {
                    Ok(groups) => {
                        if groups.is_empty() {
                            self.status(
                                "Đã lưu thư mục. Chưa tìm thấy tệp .ico, .png hoặc .jpg.",
                                MUTED,
                            );
                        } else {
                            let first = self.groups.len();
                            self.groups.extend(groups);
                            if self.group == 0 {
                                self.group = first;
                                self.page = 0;
                            }
                            self.fill_groups();
                            self.load_page();
                            self.status("Thư viện icon cá nhân đã sẵn sàng.", SUCCESS);
                        }
                    }
                    Err(err) => self.status(format!("Không đọc được thư mục icon. {err}"), ERROR),
                },
                Message::Previews(generation, bytes)
                    if generation == self.previews.load(Ordering::Relaxed) =>
                {
                    let pixels = self.px(42);
                    self.thumbnails = bytes
                        .into_iter()
                        .map(|raw| {
                            raw.and_then(|raw| {
                                let icon = unsafe {
                                    CreateIconFromResourceEx(
                                        raw.as_ptr(),
                                        raw.len() as u32,
                                        1,
                                        0x0003_0000,
                                        pixels,
                                        pixels,
                                        LR_DEFAULTCOLOR,
                                    )
                                };
                                (!icon.is_null()).then_some(Icon(icon))
                            })
                        })
                        .collect();
                    self.refresh();
                }
                Message::Updated(result, restore) => {
                    self.busy = false;
                    self.has_backup = self.target.as_deref().is_some_and(folder::can_restore);
                    self.visibility();
                    match result {
                        Ok(()) => self.status(
                            if restore {
                                "Đã khôi phục icon trước đó."
                            } else {
                                "Đã thay đổi icon thư mục."
                            },
                            SUCCESS,
                        ),
                        Err(error) => self.status(format!("{error:#}"), ERROR),
                    }
                }
                _ => {}
            }
        }
    }
    fn text(&self, dc: HDC, rect: RECT, caption: &str, font: HFONT, color: u32, flags: u32) {
        let mut rect = rect;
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
    fn round(&self, dc: HDC, rect: RECT, fill: u32, border: u32, arc: i32) {
        unsafe {
            let pen = SelectObject(dc, GetStockObject(DC_PEN));
            let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
            SetDCPenColor(dc, color_ref(border));
            SetDCBrushColor(dc, color_ref(fill));
            RoundRect(
                dc,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                self.px(arc),
                self.px(arc),
            );
            SelectObject(dc, brush);
            SelectObject(dc, pen);
        }
    }

    fn paint(&self) {
        let mut ps = PAINTSTRUCT::default();
        let dc = unsafe { BeginPaint(self.hwnd, &mut ps) };
        let background = unsafe { CreateSolidBrush(color_ref(CLIENT_BG)) };
        unsafe {
            FillRect(dc, &self.box_rect(0, 0, WIDTH, HEIGHT), background);
            DeleteObject(background);
            DrawIconEx(
                dc,
                self.px(24),
                self.px(20),
                self.logo,
                self.px(44),
                self.px(44),
                0,
                null_mut(),
                DI_NORMAL,
            );
        }
        let single = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        self.text(
            dc,
            self.box_rect(80, 19, 536, 43),
            "ExtraIconFolder",
            self.fonts.title,
            INK,
            single,
        );
        self.round(dc, self.box_rect(23, 75, 594, 49), PAPER, BORDER, 14);
        if self.tab_settings {
            self.round(dc, self.box_rect(24, 145, 592, 116), PAPER, BORDER, 15);
            self.text(
                dc,
                self.box_rect(42, 158, 542, 22),
                "Thư mục icon",
                self.fonts.strong,
                INK,
                single,
            );
            self.text(
                dc,
                self.box_rect(42, 179, 542, 19),
                "Các thư mục con chứa icon xuất hiện trong danh sách chọn.",
                self.fonts.small,
                MUTED,
                single,
            );
            self.round(dc, self.box_rect(24, 281, 592, 116), PAPER, BORDER, 15);
            self.text(
                dc,
                self.box_rect(42, 295, 552, 22),
                "Thêm vào menu chuột phải",
                self.fonts.strong,
                INK,
                single,
            );
            self.text(
                dc,
                self.box_rect(42, 317, 552, 23),
                "Trên Windows 11, mở mục Hiển thị thêm tùy chọn.",
                self.fonts.small,
                MUTED,
                single,
            );
            self.text(
                dc,
                self.box_rect(42, 346, 370, 34),
                if self.menu_on {
                    "Đã thêm vào Explorer"
                } else {
                    "Chưa thêm vào Explorer"
                },
                self.fonts.normal,
                if self.menu_on { SUCCESS } else { MUTED },
                single,
            );
        } else {
            self.text(
                dc,
                self.box_rect(24, 141, 592, 22),
                "Thư mục cần đổi icon",
                self.fonts.strong,
                INK,
                single,
            );
            self.text(
                dc,
                self.box_rect(24, 212, 592, 21),
                "Thư viện icon",
                self.fonts.strong,
                INK,
                single,
            );
            let count = self.item_count();
            let range = if count == 0 {
                "Chưa tìm thấy icon".into()
            } else {
                format!(
                    "{}–{} / {} icon",
                    self.first() + 1,
                    self.first() + self.page_len(),
                    count
                )
            };
            self.text(
                dc,
                self.box_rect(24, 512, 492, 28),
                &range,
                self.fonts.small,
                MUTED,
                single,
            );
        }
        if !self.notice.is_empty() {
            let y = if self.tab_settings { 416 } else { 548 };
            self.text(
                dc,
                self.box_rect(24, y, 592, 33),
                &self.notice,
                self.fonts.small,
                self.notice_color,
                DT_WORDBREAK | DT_END_ELLIPSIS,
            );
        }
        unsafe {
            EndPaint(self.hwnd, &ps);
        }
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
            let selected = self.picked == Some(slot);
            let fill = if selected || pressed {
                SOFT_ACCENT
            } else {
                PAPER
            };
            self.round(
                dc,
                r,
                fill,
                if selected || focused { ACCENT } else { BORDER },
                13,
            );
            let size = self.px(42);
            if let Some(Some(icon)) = self.thumbnails.get(slot) {
                unsafe {
                    DrawIconEx(
                        dc,
                        (r.right - size) / 2,
                        self.px(3),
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
                left: self.px(5),
                right: r.right - self.px(5),
                top: self.px(43),
                bottom: r.bottom - self.px(4),
            };
            self.text(
                dc,
                label,
                &item.name,
                self.fonts.small,
                INK,
                DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS,
            );
            return;
        }

        let (label, primary, tab) = match id {
            TAB_MAIN => ("Thay đổi Icon", !self.tab_settings, true),
            TAB_SETTINGS => ("Cài đặt", self.tab_settings, true),
            CHOOSE_TARGET | CHOOSE_ICON_PATH => ("Chọn thư mục…", false, false),
            PREVIOUS => ("‹", false, false),
            NEXT => ("›", false, false),
            APPLY => ("Áp dụng icon", true, false),
            RESTORE => ("Khôi phục icon cũ", false, false),
            MENU if self.menu_on => ("Gỡ khỏi menu", false, false),
            MENU => ("Thêm vào menu", true, false),
            _ => return,
        };
        let fill = if disabled {
            CLIENT_BG
        } else if primary && tab {
            INK
        } else if primary {
            if pressed { FOCUS } else { ACCENT }
        } else if pressed {
            SOFT_ACCENT
        } else {
            PAPER
        };
        let text = if disabled {
            0x7b869b
        } else if primary {
            PAPER
        } else {
            INK
        };
        let border = if disabled {
            BORDER
        } else if focused {
            ACCENT
        } else if primary || tab {
            fill
        } else {
            BORDER
        };
        self.round(dc, r, fill, border, 11);
        let focus_text = if primary && !disabled { 0xffda93 } else { text };
        self.text(
            dc,
            r,
            label,
            self.fonts.strong,
            if focused { focus_text } else { text },
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS,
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
                state.load_page();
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
