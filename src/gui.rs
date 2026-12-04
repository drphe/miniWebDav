use crate::{
    appearance::{Accent, Palette, Theme},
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
    Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
        Gdi::*,
    },
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        LibraryLoader::GetModuleHandleW,
    },
    UI::{
        Controls::{
            DRAWITEMSTRUCT, EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETMARGINS, MEASUREITEMSTRUCT,
            ODS_COMBOBOXEDIT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, WM_MOUSELEAVE,
        },
        HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow},
        Input::KeyboardAndMouse::{
            EnableWindow, IsWindowEnabled, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
        },
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const WIDTH: i32 = 1040;
const HEIGHT: i32 = 640;
const SIDEBAR: i32 = 168;
const LOGO_SIZE: i32 = 48;
const CONTENT_LEFT: i32 = SIDEBAR + 14;
const CONTENT_RIGHT: i32 = WIDTH - 16;
const CONTENT_WIDTH: i32 = CONTENT_RIGHT - CONTENT_LEFT;
const TARGET_WIDTH: i32 = 198;
const TARGET_INSET: i32 = CONTENT_LEFT + 12;
const TARGET_INNER_WIDTH: i32 = TARGET_WIDTH - 24;
const PREVIEW_SIZE: i32 = 128;
const LIBRARY_LEFT: i32 = CONTENT_LEFT + TARGET_WIDTH + 12;
const LIBRARY_INSET: i32 = LIBRARY_LEFT + 12;
const LIBRARY_INNER_WIDTH: i32 = CONTENT_RIGHT - LIBRARY_INSET - 12;
const COLLECTION_WIDTH: i32 = 176;
const SEARCH_LEFT: i32 = LIBRARY_INSET + COLLECTION_WIDTH + 10;
const SEARCH_WIDTH: i32 = LIBRARY_INNER_WIDTH - COLLECTION_WIDTH - 10;
const SETTINGS_INSET: i32 = CONTENT_LEFT + 16;
const SETTINGS_INNER_WIDTH: i32 = CONTENT_WIDTH - 32;
const THUMBNAIL_SIZE: i32 = 60;
const COLS: usize = 6;
const PER_PAGE: usize = COLS * 4;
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
const REPAIR_MENU: u16 = 124;
const GRID: u16 = 130;
const COLORS: u16 = GRID + PER_PAGE as u16;
const THEME_FIRST: u16 = COLORS + library::PALETTE.len() as u16;
const ACCENT_FIRST: u16 = THEME_FIRST + Theme::OPTIONS.len() as u16;
const LAST: usize = ACCENT_FIRST as usize + Accent::OPTIONS.len();
const TIMER: usize = 1;

#[derive(Clone, Copy)]
enum NoticeTone {
    Quiet,
    Success,
    Error,
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Library,
    Design,
    Settings,
}

impl Tab {
    fn title(self) -> &'static str {
        match self {
            Self::Library => "Thư viện icon",
            Self::Design => "Tùy biến icon",
            Self::Settings => "Cài đặt",
        }
    }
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

#[derive(Clone, Copy)]
enum MenuAction {
    Check,
    Enable,
    Repair,
    Remove,
}

enum Message {
    Library(u64, Vec<Group>, Option<String>),
    Grid(u64, Vec<Option<Vec<u8>>>),
    Preview(u64, Option<Vec<u8>>),
    Design(u64, Result<Arc<[u8]>>),
    Updated(Action, Result<()>),
    ModernMenu(MenuAction, Option<modern::State>, Result<()>),
}

struct Icon(HICON);
impl Icon {
    fn application(size: i32) -> Option<Self> {
        let icon = unsafe {
            LoadImageW(
                GetModuleHandleW(null()),
                handle(101).cast(),
                IMAGE_ICON,
                size,
                size,
                LR_DEFAULTCOLOR,
            )
        };
        (!icon.is_null()).then_some(Self(icon.cast()))
    }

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

struct FontResources([HANDLE; 2]);

impl FontResources {
    fn load() -> Self {
        Self(
            [
                include_bytes!("../assets/Inter-Regular.ttf").as_slice(),
                include_bytes!("../assets/Inter-SemiBold.ttf").as_slice(),
            ]
            .map(|bytes| {
                let mut count = 0;
                unsafe {
                    AddFontMemResourceEx(
                        bytes.as_ptr().cast(),
                        bytes.len() as u32,
                        null(),
                        &mut count,
                    )
                }
            }),
        )
    }

    fn family(&self) -> &'static str {
        if self.0.iter().all(|handle| !handle.is_null()) {
            "Inter"
        } else {
            "Segoe UI"
        }
    }
}

impl Drop for FontResources {
    fn drop(&mut self) {
        for handle in self.0.into_iter().filter(|handle| !handle.is_null()) {
            unsafe {
                RemoveFontMemResourceEx(handle);
            }
        }
    }
}

struct FieldBrush(HBRUSH);

impl FieldBrush {
    fn new(color: u32) -> Self {
        Self(unsafe { CreateSolidBrush(color_ref(color)) })
    }
}

impl Drop for FieldBrush {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DeleteObject(self.0);
            }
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
    fn new(dpi: i32, family: &str) -> Self {
        let emphasis = wide(if family == "Inter" {
            "Inter SemiBold"
        } else {
            "Segoe UI Semibold"
        });
        let family = wide(family);
        let font = |px: i32, weight: i32, face: &[u16]| unsafe {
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
                face.as_ptr(),
            )
        };
        Self {
            title: font(26, 600, &emphasis),
            strong: font(14, 600, &emphasis),
            normal: font(14, 400, &family),
            small: font(12, 400, &family),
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
    font_family: &'static str,
    palette: Palette,
    field_brush: FieldBrush,
    logo: Option<Icon>,
    tab: Tab,
    target: Option<PathBuf>,
    has_backup: bool,
    settings: Settings,
    menu_on: bool,
    modern_supported: bool,
    modern_state: Option<modern::State>,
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
    notice_tone: NoticeTone,
    busy: bool,
    scans: u64,
    grid_serial: Arc<AtomicU64>,
    preview_serial: u64,
    sender: mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
}

impl Ui {
    fn new(hwnd: HWND, target: Option<PathBuf>, font_family: &'static str, dpi: i32) -> Self {
        let (sender, receiver) = mpsc::channel();
        let (settings, notice, notice_tone) = match Settings::load() {
            Ok(settings) => (settings, String::new(), NoticeTone::Quiet),
            Err(err) => (Settings::default(), err.to_string(), NoticeTone::Error),
        };
        let palette = Palette::new(settings.theme, settings.accent);
        let target = target.filter(|path| path.is_dir());
        Self {
            hwnd,
            views: [null_mut(); LAST],
            dpi,
            fonts: Fonts::new(dpi, font_family),
            font_family,
            palette,
            field_brush: FieldBrush::new(palette.field),
            logo: Icon::application((LOGO_SIZE * dpi + 48) / 96),
            tab: Tab::Library,
            has_backup: target.as_deref().is_some_and(folder::can_restore),
            target,
            settings,
            menu_on: windows::menu_enabled(),
            modern_supported: modern::supported(),
            modern_state: None,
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
            notice_tone,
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
    fn status(&mut self, notice: impl Into<String>, tone: NoticeTone) {
        self.notice = notice.into();
        self.notice_tone = tone;
        self.refresh();
    }
    fn update_caption_theme(&self) {
        let dark = i32::from(self.palette.dark);
        unsafe {
            DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&dark as *const i32).cast(),
                size_of::<i32>() as u32,
            );
        }
    }
    fn update_palette(&mut self) {
        let palette = Palette::new(self.settings.theme, self.settings.accent);
        if palette != self.palette {
            self.field_brush = FieldBrush::new(palette.field);
            self.palette = palette;
            self.update_caption_theme();
            self.refresh();
        }
    }
    fn set_appearance(&mut self, theme: Theme, accent: Accent) {
        if self.settings.theme == theme && self.settings.accent == accent {
            return;
        }
        let settings = Settings {
            theme,
            accent,
            ..self.settings.clone()
        };
        match settings.save() {
            Ok(()) => {
                self.settings = settings;
                self.update_palette();
                self.status("Đã lưu giao diện.", NoticeTone::Success);
            }
            Err(err) => self.status(
                format!("Không lưu được giao diện. {err}"),
                NoticeTone::Error,
            ),
        }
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
        if class == "BUTTON" {
            unsafe {
                SetWindowSubclass(hwnd, Some(button_feedback), 0, 0);
            }
        }
        self.views[id as usize] = hwnd;
        Ok(())
    }
    fn init(&mut self) -> Result<()> {
        let button = BS_OWNERDRAW as u32 | WS_TABSTOP;
        let edit = WS_BORDER | ES_AUTOHSCROLL as u32 | WS_TABSTOP;
        let combo = (CBS_DROPDOWNLIST | CBS_HASSTRINGS | CBS_NOINTEGRALHEIGHT | CBS_OWNERDRAWFIXED)
            as u32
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
            (REPAIR_MENU, "Sửa menu chính"),
            (RESCAN, "Quét lại"),
            (COVER, "Chọn ảnh…"),
            (REMOVE_COVER, "Bỏ ảnh"),
            (SAVE_DESIGN, "Lưu mẫu"),
            (PREVIOUS, "Trang trước"),
            (NEXT, "Trang sau"),
        ] {
            self.create(id, "BUTTON", label, button)?;
        }
        for (index, (_, label)) in Theme::OPTIONS.into_iter().enumerate() {
            self.create(THEME_FIRST + index as u16, "BUTTON", label, button)?;
        }
        for (index, (_, label)) in Accent::OPTIONS.into_iter().enumerate() {
            self.create(ACCENT_FIRST + index as u16, "BUTTON", label, button)?;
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
        self.update_caption_theme();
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
        let px = self.px(PREVIEW_SIZE);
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
        for (id, y) in [(TAB_MAIN, 112), (TAB_DESIGN, 157), (TAB_SETTINGS, 202)] {
            self.move_view(id, 9, y, SIDEBAR - 18, 37);
        }
        for (id, y, height) in [
            (CHOOSE_TARGET, 111, 32),
            (TARGET, 178, 28),
            (APPLY, 421, 34),
            (RESTORE, 468, 32),
            (DEFAULT, 509, 32),
            (REFRESH, 550, 32),
        ] {
            self.move_view(id, TARGET_INSET, y, TARGET_INNER_WIDTH, height);
        }
        let settings_right = SETTINGS_INSET + SETTINGS_INNER_WIDTH;
        let library_right = LIBRARY_INSET + LIBRARY_INNER_WIDTH;
        for (id, x, y, width, height) in [
            (GROUPS, LIBRARY_INSET, 114, COLLECTION_WIDTH, 250),
            (SEARCH, SEARCH_LEFT, 114, SEARCH_WIDTH, 29),
            (PREVIOUS, library_right - 74, 550, 33, 30),
            (NEXT, library_right - 33, 550, 33, 30),
            (
                ICON_PATH,
                SETTINGS_INSET,
                272,
                SETTINGS_INNER_WIDTH - 216,
                30,
            ),
            (CHOOSE_ICON_PATH, settings_right - 206, 272, 122, 30),
            (RESCAN, settings_right - 74, 272, 74, 30),
            (MENU, settings_right - 144, 389, 144, 32),
            (CERTIFICATE, settings_right - 280, 526, 126, 32),
            (REPAIR_MENU, settings_right - 426, 526, 136, 32),
            (MODERN_MENU, settings_right - 144, 526, 144, 32),
            (COVER, LIBRARY_INSET, 257, 110, 31),
            (REMOVE_COVER, LIBRARY_INSET + 118, 257, 72, 31),
            (STICKER, LIBRARY_INSET, 344, LIBRARY_INNER_WIDTH, 220),
            (SAVE_DESIGN, LIBRARY_INSET, 425, 125, 33),
        ] {
            self.move_view(id, x, y, width, height);
        }
        for index in 0..Theme::OPTIONS.len() {
            self.move_view(
                THEME_FIRST + index as u16,
                SETTINGS_INSET + 108 + index as i32 * 108,
                104,
                98,
                30,
            );
        }
        for index in 0..Accent::OPTIONS.len() {
            self.move_view(
                ACCENT_FIRST + index as u16,
                SETTINGS_INSET + 108 + index as i32 * 108,
                148,
                98,
                30,
            );
        }
        unsafe {
            SendMessageW(
                self.view(GROUPS),
                CB_SETDROPPEDWIDTH,
                self.px(265) as WPARAM,
                0,
            );
        }
        for id in [GROUPS, STICKER] {
            unsafe {
                for (item, height) in [(usize::MAX, 23), (0, 26)] {
                    SendMessageW(
                        self.view(id),
                        CB_SETITEMHEIGHT,
                        item,
                        self.px(height) as LPARAM,
                    );
                }
            }
        }
        let cell_width = LIBRARY_INNER_WIDTH / COLS as i32;
        for slot in 0..PER_PAGE {
            let x = LIBRARY_INSET + 2 + (slot % COLS) as i32 * cell_width;
            let y = 167 + (slot / COLS) as i32 * 87;
            self.move_view(GRID + slot as u16, x, y, cell_width - 4, 85);
        }
        let swatch_width = LIBRARY_INNER_WIDTH / library::PALETTE.len() as i32;
        for index in 0..library::PALETTE.len() {
            self.move_view(
                COLORS + index as u16,
                LIBRARY_INSET + index as i32 * swatch_width,
                165,
                swatch_width - 10,
                38,
            );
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
        for id in [GROUPS, SEARCH] {
            show(id, library);
        }
        for id in [PREVIOUS, NEXT] {
            show(id, library && self.filtered.len() > PER_PAGE);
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
        show(REPAIR_MENU, !workspace && self.modern_registered());
        enable(REPAIR_MENU, !self.modern_busy);
        for id in THEME_FIRST..LAST as u16 {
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
        let size = self.px(THUMBNAIL_SIZE) as u32;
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
        let size = self.px(PREVIEW_SIZE) as u32;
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
            self.status("Đang quét thư viện icon…", NoticeTone::Quiet);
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
                    ..self.settings.clone()
                };
                match settings.save() {
                    Ok(()) => {
                        self.settings = settings;
                        self.update_addresses();
                        self.scan(true);
                    }
                    Err(err) => {
                        self.status(format!("Không lưu được thư viện. {err}"), NoticeTone::Error)
                    }
                }
            }
            Ok(None) => {}
            Err(err) => self.status(err.to_string(), NoticeTone::Error),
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
                NoticeTone::Success,
            ),
            Err(err) => self.status(
                format!("Không đổi được menu chuột phải. {err}"),
                NoticeTone::Error,
            ),
        }
        self.update_menu();
    }
    fn modern_registered(&self) -> bool {
        matches!(
            self.modern_state,
            Some(modern::State::Active | modern::State::Old | modern::State::NeedsRepair)
        )
    }
    fn request_modern_menu(&mut self, action: MenuAction) {
        if !self.modern_supported || self.modern_busy {
            return;
        }
        self.modern_busy = true;
        self.visibility();
        self.refresh();
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = match action {
                MenuAction::Check => modern::status(),
                MenuAction::Enable => modern::enable(false),
                MenuAction::Repair => modern::enable(true),
                MenuAction::Remove => modern::remove(),
            };
            let state = match &result {
                Ok(state) => Some(*state),
                Err(_) if matches!(action, MenuAction::Check) => None,
                Err(_) => modern::status().ok(),
            };
            let _ = sender.send(Message::ModernMenu(action, state, result.map(|_| ())));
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
                    self.request_modern_menu(MenuAction::Check);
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
                        self.status("", NoticeTone::Quiet);
                    }
                }
                Ok(None) => {}
                Err(err) => self.status(err.to_string(), NoticeTone::Error),
            },
            id if (THEME_FIRST..ACCENT_FIRST).contains(&id) => self.set_appearance(
                Theme::OPTIONS[usize::from(id - THEME_FIRST)].0,
                self.settings.accent,
            ),
            id if (ACCENT_FIRST..LAST as u16).contains(&id) => self.set_appearance(
                self.settings.theme,
                Accent::OPTIONS[usize::from(id - ACCENT_FIRST)].0,
            ),
            CHOOSE_ICON_PATH => self.setting_picker(),
            RESCAN => self.scan(true),
            MENU => self.toggle_menu(),
            MODERN_MENU => self.request_modern_menu(if self.modern_registered() {
                MenuAction::Remove
            } else {
                MenuAction::Enable
            }),
            REPAIR_MENU => self.request_modern_menu(MenuAction::Repair),
            CERTIFICATE => match modern::show_certificate(self.hwnd) {
                Ok(()) => self.status(
                    "Chọn Máy tính cục bộ → Người đáng tin cậy (Trusted People).",
                    NoticeTone::Quiet,
                ),
                Err(err) => self.status(err.to_string(), NoticeTone::Error),
            },
            COVER => match windows::cover_picker(self.hwnd, self.design.cover.as_deref()) {
                Ok(Some(path)) => {
                    self.design.cover = Some(path);
                    self.request_design();
                }
                Ok(None) => {}
                Err(err) => self.status(err.to_string(), NoticeTone::Error),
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
                                NoticeTone::Success,
                            );
                        }
                        Err(err) => {
                            self.status(format!("Không lưu được mẫu. {err}"), NoticeTone::Error)
                        }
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
                    self.status("", NoticeTone::Quiet);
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
        self.status(action.pending(), NoticeTone::Quiet);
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
                        self.status(error, NoticeTone::Error);
                    } else if self.notice.starts_with("Đang quét") {
                        self.status("Đã cập nhật thư viện icon.", NoticeTone::Success);
                    }
                }
                Message::Grid(serial, icons)
                    if serial == self.grid_serial.load(Ordering::Relaxed) =>
                {
                    let px = self.px(THUMBNAIL_SIZE);
                    self.thumbnails = icons
                        .into_iter()
                        .map(|data| data.and_then(|bytes| Icon::from_resource(&bytes, px)))
                        .collect();
                    self.refresh();
                }
                Message::Preview(serial, bytes) if serial == self.preview_serial => {
                    self.chosen_preview =
                        bytes.and_then(|bytes| Icon::from_resource(&bytes, self.px(PREVIEW_SIZE)));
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
                            let px = self.px(PREVIEW_SIZE);
                            self.preview = library::preview(&source, px as u32)
                                .ok()
                                .and_then(|raw| Icon::from_resource(&raw, px));
                            self.design_source = Some(source);
                        }
                        Err(err) => self.status(format!("{err:#}"), NoticeTone::Error),
                    }
                    self.visibility();
                    self.refresh();
                }
                Message::ModernMenu(action, state, result) => {
                    self.modern_busy = false;
                    self.modern_state = state;
                    windows::title(
                        self.view(MODERN_MENU),
                        if self.modern_registered() {
                            "Gỡ menu chính"
                        } else {
                            "Bật menu chính"
                        },
                    );
                    match result {
                        Ok(()) => match action {
                            MenuAction::Check => {}
                            MenuAction::Enable => self.status(
                                "Đã bật menu Windows 11. Có thể cần khởi động lại Explorer.",
                                NoticeTone::Success,
                            ),
                            MenuAction::Repair => {
                                self.status("Đã cài lại gói menu Windows 11.", NoticeTone::Success)
                            }
                            MenuAction::Remove => {
                                self.status("Đã gỡ menu chính của Windows 11.", NoticeTone::Success)
                            }
                        },
                        Err(err) => self.status(err.to_string(), NoticeTone::Error),
                    }
                    self.visibility();
                    self.refresh();
                }
                Message::Updated(action, result) => {
                    self.busy = false;
                    self.has_backup = self.target.as_deref().is_some_and(folder::can_restore);
                    self.visibility();
                    match result {
                        Ok(()) => self.status(action.done(), NoticeTone::Success),
                        Err(err) => self.status(format!("{err:#}"), NoticeTone::Error),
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
        let p = self.palette;
        self.block(
            dc,
            self.box_rect(0, 0, WIDTH, HEIGHT),
            p.canvas,
            p.canvas,
            0,
        );
        self.block(
            dc,
            self.box_rect(0, 0, SIDEBAR, HEIGHT),
            p.sidebar,
            p.sidebar,
            0,
        );
        self.block(
            dc,
            self.box_rect(SIDEBAR - 1, 0, 1, HEIGHT),
            p.line,
            p.line,
            0,
        );
        if let Some(logo) = &self.logo {
            unsafe {
                DrawIconEx(
                    dc,
                    self.px((SIDEBAR - LOGO_SIZE) / 2),
                    self.px(20),
                    logo.0,
                    self.px(LOGO_SIZE),
                    self.px(LOGO_SIZE),
                    0,
                    null_mut(),
                    DI_NORMAL,
                );
            }
        }
        self.text(
            dc,
            self.box_rect(4, 73, SIDEBAR - 8, 22),
            "ExtraIcon",
            self.fonts.strong,
            p.text,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        self.label(
            dc,
            (CONTENT_LEFT, 15, CONTENT_WIDTH, 37),
            self.tab.title(),
            self.fonts.title,
            p.text,
        );
        self.block(
            dc,
            self.box_rect(CONTENT_LEFT, 56, CONTENT_WIDTH, 1),
            p.line,
            p.line,
            0,
        );
        if self.tab == Tab::Settings {
            self.paint_settings(dc);
        } else {
            self.paint_target(dc);
            self.block(
                dc,
                self.box_rect(LIBRARY_LEFT, 70, CONTENT_RIGHT - LIBRARY_LEFT, 526),
                p.surface,
                p.line,
                7,
            );
            if self.tab == Tab::Library {
                self.paint_library(dc);
            } else {
                self.paint_design(dc);
            }
        }
        if !self.notice.is_empty() {
            let color = match self.notice_tone {
                NoticeTone::Quiet => p.muted,
                NoticeTone::Success => p.accent,
                NoticeTone::Error => p.error,
            };
            self.block(dc, self.box_rect(CONTENT_LEFT, 609, 2, 20), color, color, 0);
            self.label(
                dc,
                (CONTENT_LEFT + 9, 606, CONTENT_WIDTH - 9, 26),
                &self.notice,
                self.fonts.small,
                color,
            );
        }
        unsafe {
            EndPaint(self.hwnd, &ps);
        }
    }
    fn paint_target(&self, dc: HDC) {
        let p = self.palette;
        self.block(
            dc,
            self.box_rect(CONTENT_LEFT, 70, TARGET_WIDTH, 526),
            p.surface,
            p.line,
            7,
        );
        self.label(
            dc,
            (TARGET_INSET, 81, TARGET_INNER_WIDTH, 24),
            "Thư mục đích",
            self.fonts.strong,
            p.text,
        );
        let target = self.target.as_deref().map(|path| {
            path.file_name()
                .map_or_else(|| display(path), |name| name.to_string_lossy().into_owned())
        });
        self.label(
            dc,
            (TARGET_INSET, 150, TARGET_INNER_WIDTH, 24),
            target.as_deref().unwrap_or("Chưa chọn thư mục"),
            self.fonts.small,
            p.muted,
        );
        self.block(
            dc,
            self.box_rect(TARGET_INSET, 224, TARGET_INNER_WIDTH, 176),
            p.field,
            p.line,
            5,
        );
        self.label(
            dc,
            (TARGET_INSET + 9, 231, TARGET_INNER_WIDTH - 18, 22),
            "Xem trước",
            self.fonts.small,
            p.muted,
        );
        let current = if self.tab == Tab::Library {
            self.chosen_preview.as_ref()
        } else {
            self.preview.as_ref()
        };
        if let Some(icon) = current.or(self.standard.as_ref()) {
            unsafe {
                DrawIconEx(
                    dc,
                    self.px(TARGET_INSET + (TARGET_INNER_WIDTH - PREVIEW_SIZE) / 2),
                    self.px(251),
                    icon.0,
                    self.px(PREVIEW_SIZE),
                    self.px(PREVIEW_SIZE),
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
            self.box_rect(TARGET_INSET + 4, 373, TARGET_INNER_WIDTH - 8, 23),
            caption,
            self.fonts.small,
            p.muted,
            DT_CENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_VCENTER,
        );
    }
    fn paint_library(&self, dc: HDC) {
        let p = self.palette;
        self.label(
            dc,
            (LIBRARY_INSET, 82, COLLECTION_WIDTH, 24),
            "Bộ icon",
            self.fonts.strong,
            p.text,
        );
        self.label(
            dc,
            (SEARCH_LEFT, 82, SEARCH_WIDTH, 24),
            "Tìm kiếm",
            self.fonts.strong,
            p.text,
        );
        for y in [153, 536] {
            self.block(
                dc,
                self.box_rect(LIBRARY_INSET, y, LIBRARY_INNER_WIDTH, 1),
                p.line,
                p.line,
                0,
            );
        }
        if self.filtered.is_empty() {
            self.label(
                dc,
                (LIBRARY_INSET, 183, LIBRARY_INNER_WIDTH, 26),
                "Không tìm thấy icon phù hợp",
                self.fonts.normal,
                p.muted,
            );
        }
        let shown = if self.filtered.len() <= PER_PAGE {
            format!("{} icon", self.filtered.len())
        } else {
            format!(
                "{}–{} / {} icon",
                self.first() + 1,
                self.first() + self.page_len(),
                self.filtered.len()
            )
        };
        self.label(
            dc,
            (LIBRARY_INSET, 549, LIBRARY_INNER_WIDTH - 88, 32),
            &shown,
            self.fonts.small,
            p.muted,
        );
    }
    fn paint_design(&self, dc: HDC) {
        let p = self.palette;
        self.label(
            dc,
            (LIBRARY_INSET, 127, LIBRARY_INNER_WIDTH, 24),
            "Màu thư mục",
            self.fonts.strong,
            p.text,
        );
        self.label(
            dc,
            (LIBRARY_INSET, 225, LIBRARY_INNER_WIDTH, 24),
            "Ảnh bìa",
            self.fonts.strong,
            p.text,
        );
        let cover = self.design.cover.as_ref().and_then(|path| path.file_name());
        if let Some(cover) = cover {
            self.label(
                dc,
                (LIBRARY_INSET + 202, 257, LIBRARY_INNER_WIDTH - 202, 31),
                &cover.to_string_lossy(),
                self.fonts.small,
                p.muted,
            );
        }
        self.label(
            dc,
            (LIBRARY_INSET, 311, LIBRARY_INNER_WIDTH, 24),
            "Nhãn dán",
            self.fonts.strong,
            p.text,
        );
        self.block(
            dc,
            self.box_rect(LIBRARY_INSET, 402, LIBRARY_INNER_WIDTH, 1),
            p.line,
            p.line,
            0,
        );
        self.label(
            dc,
            (LIBRARY_INSET, 472, LIBRARY_INNER_WIDTH, 24),
            "Mẫu đã lưu xuất hiện trong thư viện icon.",
            self.fonts.small,
            p.muted,
        );
    }
    fn paint_settings(&self, dc: HDC) {
        let p = self.palette;
        for (y, height) in [(70, 129), (211, 105), (328, 107), (447, 130)] {
            self.block(
                dc,
                self.box_rect(CONTENT_LEFT, y, CONTENT_WIDTH, height),
                p.surface,
                p.line,
                7,
            );
        }
        self.label(
            dc,
            (SETTINGS_INSET, 77, SETTINGS_INNER_WIDTH, 23),
            "Giao diện",
            self.fonts.strong,
            p.text,
        );
        self.label(
            dc,
            (SETTINGS_INSET, 104, 96, 30),
            "Chủ đề",
            self.fonts.normal,
            p.muted,
        );
        self.label(
            dc,
            (SETTINGS_INSET, 148, 96, 30),
            "Màu nhấn",
            self.fonts.normal,
            p.muted,
        );

        self.label(
            dc,
            (SETTINGS_INSET, 219, SETTINGS_INNER_WIDTH, 24),
            "Thư mục icon cá nhân",
            self.fonts.strong,
            p.text,
        );
        self.label(
            dc,
            (SETTINGS_INSET, 242, SETTINGS_INNER_WIDTH, 22),
            "Duyệt .ico, .png và .jpg theo các thư mục con.",
            self.fonts.small,
            p.muted,
        );

        self.label(
            dc,
            (SETTINGS_INSET, 336, SETTINGS_INNER_WIDTH, 24),
            "Menu chuột phải kiểu cũ",
            self.fonts.strong,
            p.text,
        );
        self.label(
            dc,
            (SETTINGS_INSET, 359, SETTINGS_INNER_WIDTH, 22),
            "Trên Windows 11, mở Hiển thị thêm tùy chọn.",
            self.fonts.small,
            p.muted,
        );
        self.label(
            dc,
            (SETTINGS_INSET, 390, SETTINGS_INNER_WIDTH - 154, 30),
            if self.menu_on {
                "Đã thêm ExtraIcon"
            } else {
                "Chưa thêm ExtraIcon"
            },
            self.fonts.normal,
            if self.menu_on { p.accent } else { p.muted },
        );

        self.label(
            dc,
            (SETTINGS_INSET, 457, SETTINGS_INNER_WIDTH, 24),
            "Menu chính của Windows 11",
            self.fonts.strong,
            p.text,
        );
        self.label(
            dc,
            (SETTINGS_INSET, 481, SETTINGS_INNER_WIDTH, 22),
            "Bật lần đầu hoặc chuyển từ bản cũ cần tin cậy chứng chỉ ở Máy tính cục bộ.",
            self.fonts.small,
            p.muted,
        );
        let status = if !self.modern_supported {
            "Dùng trên Windows 11"
        } else if self.modern_busy {
            "Đang kiểm tra gói menu…"
        } else {
            match self.modern_state {
                Some(modern::State::Active) => "Đã đăng ký menu chính",
                Some(modern::State::Old) => "Đang có gói menu cũ",
                Some(modern::State::NeedsRepair) => "Gói menu cần sửa",
                Some(modern::State::Off) => "Có thể bật trong Explorer",
                None => "Chưa đọc được trạng thái menu",
            }
        };
        self.label(
            dc,
            (SETTINGS_INSET, 526, SETTINGS_INNER_WIDTH - 436, 32),
            status,
            self.fonts.normal,
            if self.modern_state == Some(modern::State::Active) {
                p.accent
            } else {
                p.muted
            },
        );
    }
    fn draw_combo(&self, info: &DRAWITEMSTRUCT) {
        let p = self.palette;
        let index = info.itemID as usize;
        let label = match info.CtlID as u16 {
            GROUPS => self.groups.get(index).map(|group| group.title.as_str()),
            STICKER => library::STICKERS.get(index).map(|(label, _)| *label),
            _ => None,
        };
        let selection =
            info.itemState & ODS_SELECTED != 0 && info.itemState & ODS_COMBOBOXEDIT == 0;
        let fill = if selection { p.tint } else { p.field };
        self.block(info.hDC, info.rcItem, fill, fill, 0);
        if let Some(label) = label {
            let mut rect = info.rcItem;
            rect.left += self.px(6);
            rect.right -= self.px(6);
            self.text(
                info.hDC,
                rect,
                label,
                self.fonts.normal,
                p.text,
                DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
    }
    fn draw_tab_icon(&self, dc: HDC, id: u16, top: i32, color: u32) {
        let line = |points: &[(i32, i32)]| {
            let points: Vec<_> = points
                .iter()
                .map(|&(x, y)| POINT {
                    x: self.px(11 + x),
                    y: top + self.px(y),
                })
                .collect();
            unsafe {
                Polyline(dc, points.as_ptr(), points.len() as i32);
            }
        };
        unsafe {
            let pen = CreatePen(PS_SOLID as i32, self.px(1).max(1), color_ref(color));
            let old = SelectObject(dc, pen);
            match id {
                TAB_MAIN => line(&[(1, 15), (1, 3), (7, 3), (9, 5), (16, 5), (16, 15), (1, 15)]),
                TAB_DESIGN => {
                    line(&[
                        (6, 12),
                        (12, 3),
                        (14, 2),
                        (16, 4),
                        (15, 6),
                        (8, 13),
                        (6, 12),
                    ]);
                    line(&[(6, 12), (3, 12), (2, 16), (6, 16), (8, 13)]);
                }
                TAB_SETTINGS => {
                    for (y, x) in [(4, 6), (9, 11), (14, 7)] {
                        line(&[(1, y), (x - 2, y)]);
                        line(&[
                            (x - 2, y - 2),
                            (x + 2, y - 2),
                            (x + 2, y + 2),
                            (x - 2, y + 2),
                            (x - 2, y - 2),
                        ]);
                        line(&[(x + 2, y), (16, y)]);
                    }
                }
                _ => {}
            }
            SelectObject(dc, old);
            DeleteObject(pen);
        }
    }
    fn draw_button(&self, info: &DRAWITEMSTRUCT) {
        let id = info.CtlID as u16;
        let dc = info.hDC;
        let p = self.palette;
        let tab = matches!(id, TAB_MAIN | TAB_DESIGN | TAB_SETTINGS);
        let base = if tab { p.sidebar } else { p.surface };
        self.block(dc, info.rcItem, base, base, 0);
        let mut r = info.rcItem;
        r.right -= 1;
        r.bottom -= 1;
        let disabled = info.itemState & ODS_DISABLED != 0;
        let pressed = info.itemState & ODS_SELECTED != 0;
        let focused = info.itemState & ODS_FOCUS != 0;
        let mut pointer = POINT::default();
        let hovered = !disabled
            && unsafe {
                GetCursorPos(&mut pointer) != 0 && WindowFromPoint(pointer) == info.hwndItem
            };
        if (GRID..GRID + PER_PAGE as u16).contains(&id) {
            let slot = usize::from(id - GRID);
            let Some(item) = self.page_item(slot) else {
                return;
            };
            let selected = self.filtered.get(self.first() + slot).copied() == self.picked;
            self.block(
                dc,
                r,
                if selected || pressed {
                    p.tint
                } else if hovered {
                    p.hover
                } else {
                    p.surface
                },
                if selected || focused {
                    p.accent
                } else {
                    p.surface
                },
                5,
            );
            let size = self.px(THUMBNAIL_SIZE);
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
                left: self.px(2),
                right: r.right - self.px(2),
                top: self.px(THUMBNAIL_SIZE + 2),
                bottom: r.bottom - self.px(1),
            };
            self.text(
                dc,
                label,
                &item.name,
                self.fonts.small,
                p.text,
                DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS,
            );
            return;
        }
        if (COLORS..COLORS + library::PALETTE.len() as u16).contains(&id) {
            let index = usize::from(id - COLORS);
            let selected = self.design.color == index;
            self.block(
                dc,
                r,
                if hovered { p.hover } else { p.surface },
                if selected || focused {
                    p.accent
                } else {
                    p.line
                },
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
                    let pen = CreatePen(PS_SOLID as i32, self.px(2).max(1), color_ref(0x192d32));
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
        let (label, primary, active) = match id {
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
            RESCAN => ("Quét lại", false, false),
            MENU if self.menu_on => ("Gỡ khỏi menu", false, false),
            MENU => ("Thêm vào menu", true, false),
            MODERN_MENU if self.modern_registered() => ("Gỡ menu chính", false, false),
            MODERN_MENU => ("Bật menu chính", true, false),
            CERTIFICATE => ("Chứng chỉ…", false, false),
            REPAIR_MENU => ("Sửa menu chính", false, false),
            id if (THEME_FIRST..ACCENT_FIRST).contains(&id) => {
                let (theme, label) = Theme::OPTIONS[usize::from(id - THEME_FIRST)];
                (label, false, self.settings.theme == theme)
            }
            id if (ACCENT_FIRST..LAST as u16).contains(&id) => {
                let (accent, label) = Accent::OPTIONS[usize::from(id - ACCENT_FIRST)];
                (label, false, self.settings.accent == accent)
            }
            _ => return,
        };
        let fill = if disabled {
            p.canvas
        } else if primary {
            if pressed || hovered {
                p.pressed
            } else {
                p.accent
            }
        } else if active || pressed {
            p.tint
        } else if hovered {
            p.hover
        } else {
            base
        };
        let border = if focused || active && !tab {
            p.accent
        } else if tab || primary && !disabled {
            fill
        } else {
            p.line
        };
        self.block(dc, r, fill, border, 6);
        if tab && active {
            let rail = RECT {
                left: self.px(1),
                top: self.px(8),
                right: self.px(4),
                bottom: r.bottom - self.px(7),
            };
            self.block(dc, rail, p.accent, p.accent, 4);
        }
        let color = if disabled {
            p.muted
        } else if primary {
            p.on_accent
        } else if active {
            p.accent
        } else {
            p.text
        };
        let mut label_rect = r;
        let mut alignment = DT_CENTER;
        if tab {
            self.draw_tab_icon(dc, id, (r.bottom - self.px(17)) / 2, color);
            label_rect.left += self.px(35);
            alignment = DT_LEFT;
        } else if (ACCENT_FIRST..LAST as u16).contains(&id) {
            let accent = Accent::OPTIONS[usize::from(id - ACCENT_FIRST)].0;
            let swatch = p.swatch(accent);
            let top = (r.bottom - self.px(10)) / 2;
            self.block(
                dc,
                RECT {
                    left: self.px(7),
                    right: self.px(17),
                    top,
                    bottom: top + self.px(10),
                },
                swatch,
                swatch,
                6,
            );
            label_rect.left += self.px(23);
            alignment = DT_LEFT;
        }
        let font = if (ACCENT_FIRST..LAST as u16).contains(&id) {
            self.fonts.small
        } else {
            self.fonts.strong
        };
        self.text(
            dc,
            label_rect,
            label,
            font,
            color,
            alignment | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
    }
}
unsafe extern "system" fn button_feedback(
    hwnd: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_SETCURSOR if l as u16 == HTCLIENT as u16 && unsafe { IsWindowEnabled(hwnd) } != 0 => {
            unsafe {
                SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            }
            return 1;
        }
        WM_MOUSEMOVE => {
            let mut tracking = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                TrackMouseEvent(&mut tracking);
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_MOUSELEAVE => unsafe {
            InvalidateRect(hwnd, null(), 0);
        },
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, w, l) }
}

const WINDOW_STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;

fn fitted_size(work: RECT, dpi: u32) -> (i32, i32, i32) {
    let mut frame = RECT::default();
    unsafe {
        AdjustWindowRectExForDpi(&mut frame, WINDOW_STYLE, 0, WS_EX_CONTROLPARENT, dpi);
    }
    let frame_width = frame.right - frame.left;
    let frame_height = frame.bottom - frame.top;
    let mut scale = dpi as i32;
    if work.right > work.left && work.bottom > work.top {
        scale = scale
            .min((work.right - work.left - frame_width).max(1) * 96 / WIDTH)
            .min((work.bottom - work.top - frame_height).max(1) * 96 / HEIGHT)
            .max(1);
    }
    (
        (WIDTH * scale + 48) / 96 + frame_width,
        (HEIGHT * scale + 48) / 96 + frame_height,
        scale,
    )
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
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            if let Some(state) = current(hwnd).and_then(|ui| ui.try_borrow().ok()) {
                let dc = w as HDC;
                let p = state.palette;
                unsafe {
                    SetBkMode(dc, OPAQUE as i32);
                    SetBkColor(dc, color_ref(p.field));
                    SetTextColor(dc, color_ref(p.text));
                }
                return state.field_brush.0 as LRESULT;
            }
        }
        WM_MEASUREITEM if matches!(w as u16, GROUPS | STICKER) => {
            if let Some(info) = unsafe { (l as *mut MEASUREITEMSTRUCT).as_mut() } {
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                info.itemHeight = (26 * dpi + 48) / 96;
                return 1;
            }
        }
        WM_DRAWITEM => {
            let info = unsafe { (l as *const DRAWITEMSTRUCT).as_ref() };
            if let (Some(state), Some(info)) =
                (current(hwnd).and_then(|ui| ui.try_borrow().ok()), info)
            {
                if matches!(info.CtlID as u16, GROUPS | STICKER) {
                    state.draw_combo(info);
                } else {
                    state.draw_button(info);
                }
                return 1;
            }
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            if let Some(mut state) = current(hwnd).and_then(|ui| ui.try_borrow_mut().ok()) {
                if state.settings.theme == Theme::System {
                    state.update_palette();
                }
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
                let system_dpi = (w & 0xffff) as u32;
                let suggested = unsafe { (l as *const RECT).as_ref().copied() };
                let mut monitor = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if let Some(rect) = suggested {
                    unsafe {
                        GetMonitorInfoW(
                            MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST),
                            &mut monitor,
                        );
                    }
                }
                let (width, height, dpi) = fitted_size(monitor.rcWork, system_dpi);
                state.dpi = dpi;
                let scaled_fonts = Fonts::new(dpi, state.font_family);
                let fonts = std::mem::replace(&mut state.fonts, scaled_fonts);
                state.logo = Icon::application(state.px(LOGO_SIZE));
                if let Some(rect) = suggested {
                    let work = monitor.rcWork;
                    let x = if work.right > work.left {
                        rect.left
                            .clamp(work.left, (work.right - width).max(work.left))
                    } else {
                        rect.left
                    };
                    let y = if work.bottom > work.top {
                        rect.top
                            .clamp(work.top, (work.bottom - height).max(work.top))
                    } else {
                        rect.top
                    };
                    unsafe {
                        SetWindowPos(
                            hwnd,
                            null_mut(),
                            x,
                            y,
                            width,
                            height,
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
    let fonts = FontResources::load();
    let class = wide("ExtraIconFolder.Window");
    let title = wide("ExtraIcon");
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
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let mut work = RECT::default();
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
    }
    let (width, height, layout_dpi) = fitted_size(work, dpi);
    let x = work.left + ((work.right - work.left - width) / 2).max(0);
    let y = work.top + ((work.bottom - work.top - height) / 2).max(0);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            title.as_ptr(),
            WINDOW_STYLE,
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
    let ui = Box::into_raw(Box::new(RefCell::new(Ui::new(
        hwnd,
        target,
        fonts.family(),
        layout_dpi,
    ))));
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
