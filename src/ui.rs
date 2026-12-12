mod local_transfer;
#[cfg(windows)]
mod screen_share;
mod style;

use crate::{
    cloudflare::{self, Connection as TunnelConnection, Event as TunnelEvent, Tunnel},
    config::{CloudflareProtocol, Config, Language, Share, ShareKind, Theme, TunnelMode},
    library::index::{Catalog, Progress as IndexProgress},
    server::{self, Log, Server, TrafficTotals},
    transfer::{
        Kind,
        localsend::{LocalSend, Peer},
    },
};
use anyhow::{Context as _, Result};
use eframe::egui::{
    self, Align, Color32, Context, CursorIcon, Frame, Layout, Margin, RichText, TextEdit, Ui, Vec2,
};
#[cfg(windows)]
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::mpsc,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use style::{
    ButtonStyle, CONTROL_HEIGHT, Icon, Palette, button, card, heading, popup_header, title,
};
use tokio::runtime::Runtime;

pub fn launch(runtime: Runtime, start_in_tray: bool) -> Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([1080.0, 640.0])
        .with_min_inner_size([820.0, 460.0]);
    #[cfg(windows)]
    let viewport = viewport
        .with_icon(crate::tray::icon_data()?)
        .with_visible(!start_in_tray);
    eframe::run_native(
        crate::APP_NAME,
        eframe::NativeOptions {
            viewport,
            #[cfg(windows)]
            window_builder: Some(Box::new(fit_windows_work_area)),
            ..Default::default()
        },
        Box::new(move |cc| {
            style::install(&cc.egui_ctx);
            let mut app = App::new(runtime);
            apply_theme(&cc.egui_ctx, app.config.theme);
            if app.config.start_server_on_launch.unwrap_or(start_in_tray) && app.notice.is_none() {
                app.toggle_server();
            }
            if !app.config.local_send_devices.is_empty() && app.config.transfer_dir.is_dir() {
                app.ensure_local_send();
            }
            #[cfg(windows)]
            let app = {
                match crate::tray::restore_autostart() {
                    Ok(enabled) => app.windows_autostart = enabled,
                    Err(error) => app.report(error.context(app.config.language.text(
                        "Không đọc được khởi động cùng Windows",
                        "Could not read the Windows startup setting",
                    ))),
                }
                let app = Rc::new(RefCell::new(app));
                app.borrow_mut()
                    .init_tray(cc, Rc::downgrade(&app), start_in_tray);
                DesktopApp(app)
            };
            Ok(Box::new(app))
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}

#[cfg(windows)]
fn fit_windows_work_area(viewport: egui::ViewportBuilder) -> egui::ViewportBuilder {
    use windows_sys::Win32::{
        Foundation::RECT,
        UI::{
            HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem},
            WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW, WS_OVERLAPPEDWINDOW},
        },
    };

    let Some(requested_size) = viewport.inner_size else {
        return viewport;
    };
    let mut work = RECT::default();
    if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) } == 0
    {
        return viewport;
    }
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let scale = dpi as f32 / 96.0;
    let mut frame = RECT::default();
    if unsafe { AdjustWindowRectExForDpi(&mut frame, WS_OVERLAPPEDWINDOW, 0, 0, dpi) } == 0 {
        return viewport;
    }
    let work_size = egui::vec2(
        (work.right - work.left) as f32,
        (work.bottom - work.top) as f32,
    ) / scale;
    let decorations = egui::vec2(
        (frame.right - frame.left) as f32,
        (frame.bottom - frame.top) as f32,
    ) / scale;
    let available = work_size - decorations;
    if available.min_elem() <= 0.0 {
        return viewport;
    }
    let size = requested_size.min(available);
    let minimum = viewport.min_inner_size.unwrap_or(size).min(size);
    let position =
        egui::pos2(work.left as f32 / scale, work.top as f32 / scale) + (available - size) / 2.0;
    viewport
        .with_inner_size(size)
        .with_min_inner_size(minimum)
        .with_position(position)
}

fn apply_theme(ctx: &Context, theme: Theme) {
    ctx.set_theme(match theme {
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
        Theme::System => egui::ThemePreference::System,
    });
    ctx.request_repaint();
}

#[derive(Clone, Copy, Hash, PartialEq)]
enum Page {
    Server,
    Transfer,
    Shares,
    Screen,
    Logs,
    Settings,
    About,
}

impl Page {
    fn title(self, lang: Language) -> &'static str {
        match self {
            Self::Server => lang.text("Kết nối", "Connection"),
            Self::Transfer => lang.text("Truyền tệp", "File transfer"),
            Self::Shares => lang.text("Thư mục chia sẻ", "Shared folders"),
            Self::Screen => lang.text("Màn hình phụ", "Second screen"),
            Self::Logs => lang.text("Nhật ký", "Activity log"),
            Self::Settings => lang.text("Cài đặt", "Settings"),
            Self::About => lang.text("Thông tin", "About"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Server => Icon::Server,
            Self::Transfer => Icon::Transfer,
            Self::Shares => Icon::Folder,
            Self::Screen => Icon::Monitor,
            Self::Logs => Icon::Logs,
            Self::Settings => Icon::Settings,
            Self::About => Icon::Info,
        }
    }

    fn description(self, lang: Language) -> &'static str {
        match self {
            Self::Server => lang.text(
                "Địa chỉ máy chủ, mã hóa và quyền chia sẻ.",
                "Server address, encryption, and sharing.",
            ),
            Self::Transfer => lang.text(
                "Gửi và nhận tệp qua mã QR hoặc LocalSend.",
                "Send and receive files with QR codes or LocalSend.",
            ),
            Self::Shares => lang.text("Quản lý các thư mục chia sẻ.", "Manage shared folders."),
            Self::Screen => lang.text(
                "Xem màn hình hoặc chương trình từ trình duyệt.",
                "View a display or app window in a web browser.",
            ),
            Self::Logs => lang.text(
                "Theo dõi các yêu cầu máy chủ trong phiên hiện tại.",
                "View server requests from the current session.",
            ),
            Self::Settings => lang.text(
                "Cá nhân hóa giao diện và hành vi khi mở ứng dụng.",
                "Customize appearance and startup behavior.",
            ),
            Self::About => lang.text(
                "Tác giả và phiên bản TranferIt.",
                "Author and TranferIt version.",
            ),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TransferMode {
    Receive,
    Send,
}

struct TransferQr {
    url: String,
    ticket: crate::transfer::Ticket,
    texture: egui::TextureHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterStop {
    StayStopped,
    Restart,
}

#[derive(Default)]
struct SpeedMeter {
    previous: Option<(Instant, TrafficTotals)>,
    sent_per_second: f64,
    received_per_second: f64,
}

impl SpeedMeter {
    fn new(server: &Server) -> Self {
        Self {
            previous: Some((Instant::now(), server.traffic_totals())),
            ..Default::default()
        }
    }

    fn sample(&mut self, server: &Server) {
        let now = Instant::now();
        let Some((started, totals)) = self.previous else {
            self.previous = Some((now, server.traffic_totals()));
            return;
        };
        let elapsed = now.duration_since(started);
        if elapsed < Duration::from_secs(1) {
            return;
        }
        let current = server.traffic_totals();
        let seconds = elapsed.as_secs_f64();
        self.sent_per_second = current.sent.saturating_sub(totals.sent) as f64 / seconds;
        self.received_per_second =
            current.received.saturating_sub(totals.received) as f64 / seconds;
        self.previous = Some((now, current));
    }

    fn text(&self) -> String {
        format!(
            "↑ {}  ↓ {}",
            format_rate(self.sent_per_second),
            format_rate(self.received_per_second)
        )
    }
}

fn format_rate(rate: f64) -> String {
    if rate >= 1_000_000_000.0 {
        format!("{:.1} GB/s", rate / 1_000_000_000.0)
    } else if rate >= 1_000_000.0 {
        format!("{:.1} MB/s", rate / 1_000_000.0)
    } else if rate >= 1_000.0 {
        format!("{:.1} KB/s", rate / 1_000.0)
    } else {
        format!("{rate:.0} B/s")
    }
}

#[derive(Default)]
enum TunnelStatus {
    #[default]
    Off,
    Starting(Option<String>),
    Ready(TunnelConnection),
    Failed(String),
}

struct App {
    runtime: Runtime,
    config: Config,
    local_name_edit: String,
    log: Log,
    server: Option<Server>,
    tunnel: Option<Tunnel>,
    tunnel_status: TunnelStatus,
    cloudflare_dialog: bool,
    cloudflare_token_edit: String,
    cloudflare_devices_edit: u16,
    cloudflare_protocol_edit: CloudflareProtocol,
    cloudflare_ipv4_only_edit: bool,
    local_send: Option<LocalSend>,
    local_attempted: bool,
    local_destination: bool,
    local_dialog: bool,
    local_remember_offer: Option<(String, bool)>,
    local_target: Option<Peer>,
    local_pin: String,
    local_outgoing: Option<tokio::task::JoinHandle<Result<usize>>>,
    local_address_edit: Option<String>,
    local_lookup: Option<tokio::task::JoinHandle<Result<Peer>>>,
    local_lookup_error: Option<String>,
    speed: SpeedMeter,
    transfer_qr: Option<TransferQr>,
    transfer_mode: TransferMode,
    send_files: Vec<PathBuf>,
    send_folder: Option<String>,
    folder_task: Option<tokio::task::JoinHandle<Result<String>>>,
    transfer_kind: Kind,
    new_share_kind: ShareKind,
    editing_share: Option<usize>,
    document_indexes: Catalog,
    #[cfg(windows)]
    screen_share: screen_share::Panel,
    note_draft: String,
    last_clipboard: Option<u64>,
    send_qr: Option<TransferQr>,
    after_stop: Option<AfterStop>,
    dirty: bool,
    page: Page,
    show_password: bool,
    notice: Option<(bool, String)>,
    clipboard: Option<arboard::Clipboard>,
    #[cfg(windows)]
    received_sender: mpsc::Sender<PathBuf>,
    #[cfg(windows)]
    received_files: mpsc::Receiver<PathBuf>,
    #[cfg(windows)]
    tray: Option<crate::tray::Tray>,
    #[cfg(windows)]
    tray_status: Option<(bool, bool, Language)>,
    #[cfg(windows)]
    windows_autostart: bool,
}

impl App {
    fn new(runtime: Runtime) -> Self {
        let (mut config, notice) = match Config::load() {
            Ok(config) => (config, None),
            Err(error) => (Config::default(), Some((false, format!("{error:#}")))),
        };
        if config.local_name.trim().is_empty() {
            config.local_name = Config::default().local_name;
        }
        let local_name_edit = config.local_name.clone();
        let cloudflare_devices_edit = config.cloudflare_device_limit();
        let cloudflare_protocol_edit = config.cloudflare_protocol;
        let cloudflare_ipv4_only_edit = config.cloudflare_ipv4_only;
        let document_indexes = Catalog::local();
        document_indexes.sync(&config.folders);
        #[cfg(windows)]
        let (received_sender, received_files) = mpsc::channel();
        Self {
            runtime,
            config,
            local_name_edit,
            notice,
            clipboard: None,
            #[cfg(windows)]
            received_sender,
            #[cfg(windows)]
            received_files,
            log: Log::default(),
            server: None,
            tunnel: None,
            tunnel_status: TunnelStatus::Off,
            cloudflare_dialog: false,
            cloudflare_token_edit: String::new(),
            cloudflare_devices_edit,
            cloudflare_protocol_edit,
            cloudflare_ipv4_only_edit,
            local_send: None,
            local_attempted: false,
            local_destination: false,
            local_dialog: false,
            local_remember_offer: None,
            local_target: None,
            local_pin: String::new(),
            local_outgoing: None,
            local_address_edit: None,
            local_lookup: None,
            local_lookup_error: None,
            speed: SpeedMeter::default(),
            transfer_qr: None,
            transfer_mode: TransferMode::Receive,
            send_files: Vec::new(),
            send_folder: None,
            folder_task: None,
            transfer_kind: Kind::File,
            new_share_kind: ShareKind::Media,
            editing_share: None,
            document_indexes,
            #[cfg(windows)]
            screen_share: screen_share::Panel::default(),
            note_draft: String::new(),
            last_clipboard: None,
            send_qr: None,
            after_stop: None,
            dirty: false,
            page: Page::Server,
            show_password: false,
            #[cfg(windows)]
            tray: None,
            #[cfg(windows)]
            tray_status: None,
            #[cfg(windows)]
            windows_autostart: false,
        }
    }

    fn save(&mut self) -> bool {
        let lang = self.config.language;
        match self.config.save() {
            Ok(()) => {
                self.dirty = false;
                self.notice = Some((
                    true,
                    lang.text("Đã lưu cấu hình.", "Settings saved.").into(),
                ));
                true
            }
            Err(error) => {
                self.report(error);
                false
            }
        }
    }

    fn report(&mut self, error: anyhow::Error) {
        self.log.add(format_args!("{error:#}"));
        self.notice = Some((false, format!("{error:#}")));
    }

    fn toggle_server(&mut self) {
        if self.after_stop.is_some() {
            return;
        }
        if self.server.is_some() {
            self.stop_server(AfterStop::StayStopped);
        } else {
            self.start_server();
        }
    }

    fn start_server(&mut self) {
        #[cfg(windows)]
        let received = Some(self.received_sender.clone());
        #[cfg(not(windows))]
        let received = None;
        match Server::start(
            &self.config,
            &self.runtime,
            self.log.clone(),
            received,
            self.document_indexes.clone(),
        ) {
            Ok(server) => {
                let skipped = self
                    .config
                    .folders
                    .iter()
                    .enumerate()
                    .filter(|(index, share)| !share.paused && !server.share_active(*index))
                    .count();
                self.speed = SpeedMeter::new(&server);
                self.server = Some(server);
                if self.config.cloudflare_sharing {
                    self.start_cloudflare(false);
                }
                if self.save() && skipped > 0 {
                    let lang = self.config.language;
                    self.notice = Some((
                        true,
                        if lang == Language::Vietnamese {
                            format!(
                                "Máy chủ đã khởi động. Đã bỏ qua {skipped} thư mục chia sẻ. Xem Nhật ký để biết chi tiết."
                            )
                        } else {
                            format!(
                                "Server started. Skipped {skipped} shared folder(s). See Logs for details."
                            )
                        },
                    ));
                }
            }
            Err(error) => self.report(error),
        }
    }

    fn stop_server(&mut self, after_stop: AfterStop) {
        if self.after_stop.is_some() {
            return;
        }
        self.tunnel = None;
        self.tunnel_status = TunnelStatus::Off;
        if let Some(server) = &self.server {
            server.stop();
            self.after_stop = Some(after_stop);
            self.notice = None;
            self.transfer_qr = None;
            self.send_qr = None;
        }
    }

    fn poll_server(&mut self) {
        let lang = self.config.language;
        let outcome = self
            .server
            .as_ref()
            .and_then(|server| match server.finished.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!(
                    "{}",
                    lang.text(
                        "Máy chủ kết thúc bất thường",
                        "The server stopped unexpectedly"
                    )
                ))),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            });
        if let Some(outcome) = outcome {
            self.tunnel = None;
            self.tunnel_status = TunnelStatus::Off;
            self.server = None;
            self.speed = SpeedMeter::default();
            let restart = self.after_stop.take() == Some(AfterStop::Restart);
            self.transfer_qr = None;
            self.send_qr = None;
            match outcome {
                Ok(()) => {
                    self.log.add(lang.text("Máy chủ đã dừng", "Server stopped"));
                    if restart {
                        self.start_server();
                        if self.server.is_some() && self.notice.as_ref().is_some_and(|(ok, _)| *ok)
                        {
                            self.notice = Some((
                                true,
                                lang.text("Đã khởi động lại máy chủ.", "Server restarted.")
                                    .into(),
                            ));
                        }
                    }
                }
                Err(error) => self.report(error),
            }
        }
    }

    #[cfg(windows)]
    fn init_tray(
        &mut self,
        cc: &eframe::CreationContext<'_>,
        app: Weak<RefCell<App>>,
        autostart: bool,
    ) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let lang = self.config.language;
        let ctx = &cc.egui_ctx;
        let tray = (|| {
            let RawWindowHandle::Win32(handle) = cc.window_handle()?.as_raw() else {
                anyhow::bail!(
                    "{}",
                    lang.text(
                        "Không tìm thấy cửa sổ Windows",
                        "Could not access the main window"
                    )
                );
            };
            let ctx = ctx.clone();
            crate::tray::Tray::new(handle.hwnd.get() as _, lang, move |action| {
                let Some(app) = app.upgrade() else {
                    return false;
                };
                let Ok(mut app) = app.try_borrow_mut() else {
                    return false;
                };
                let polling = matches!(action, crate::tray::Action::Poll);
                let accepted = app.tray_action(action);
                if !polling {
                    ctx.request_repaint();
                }
                accepted
            })
        })();
        match tray {
            Ok(tray) => {
                self.tray = Some(tray);
                if autostart
                    && (self.config.start_server_on_launch == Some(false) || self.server.is_some())
                {
                    if let Some(tray) = &self.tray {
                        tray.hide();
                    }
                }
            }
            Err(error) => self.report(error),
        }
        self.sync_tray();
        if autostart
            && (self.tray.is_none()
                || (self.config.start_server_on_launch != Some(false) && self.server.is_none()))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
    }

    #[cfg(windows)]
    fn tray_action(&mut self, action: crate::tray::Action) -> bool {
        use crate::tray::{self, Action};
        match action {
            Action::Open => {}
            Action::Settings => {
                self.page = Page::Settings;
            }
            Action::Hide => {
                if self.dirty {
                    self.save();
                }
                return true;
            }
            Action::Toggle => self.toggle_server(),
            Action::Refresh => self.stop_server(AfterStop::Restart),
            Action::Poll => self.poll_server(),
            Action::OpenReceivedFolder(path) => {
                if let Err(error) = tray::open_received_folder(&path, self.config.language) {
                    self.report(error);
                    return false;
                }
            }
            Action::Quit => {
                if self.dirty && !self.save() {
                    return false;
                }
                self.after_stop = None;
                if let Some(server) = &self.server {
                    server.stop();
                }
                let _ = tray::prevent_sleep(false, self.config.language);
                return true;
            }
        }
        self.sync_tray();
        true
    }

    #[cfg(windows)]
    fn sync_tray(&mut self) {
        while let Ok(file) = self.received_files.try_recv() {
            if let Some(tray) = &self.tray {
                tray.notify_received(file);
            }
        }
        let status = (
            self.server.is_some(),
            self.after_stop.is_some(),
            self.config.language,
        );
        if self.tray_status == Some(status) {
            return;
        }
        self.tray_status = Some(status);
        if let Some(tray) = &self.tray {
            tray.sync(status.0, status.1, status.2);
        }
        if self.config.prevent_sleep {
            if let Err(error) = crate::tray::prevent_sleep(status.0 && !status.1, status.2) {
                self.report(error);
            }
        }
    }

    #[cfg(windows)]
    fn set_windows_autostart(&mut self, enabled: bool) {
        let lang = self.config.language;
        match crate::tray::set_autostart(enabled) {
            Ok(()) => self.windows_autostart = enabled,
            Err(error) => self.report(error.context(lang.text(
                "Không cập nhật được khởi động cùng Windows",
                "Could not change the Windows startup setting",
            ))),
        }
    }

    #[cfg(windows)]
    fn set_prevent_sleep(&mut self, enabled: bool) {
        let active = self.server.is_some() && self.after_stop.is_none();
        if let Err(error) = crate::tray::prevent_sleep(enabled && active, self.config.language) {
            self.report(error);
            return;
        }
        self.config.prevent_sleep = enabled;
        self.dirty = true;
        self.save();
    }

    fn apply_local_name(&mut self) {
        if self.server.is_some() {
            return;
        }
        let lang = self.config.language;
        let mut next = self.config.clone();
        next.local_name = self.local_name_edit.trim().to_owned();
        let result = (|| -> Result<()> {
            let hostname = next.hostname()?.context(lang.text(
                "Bật truy cập LAN trước khi đặt tên",
                "Enable LAN access before setting a hostname",
            ))?;
            next.local_name = hostname;
            Ok(())
        })();
        if let Err(error) = result {
            self.report(error);
            return;
        }
        self.local_name_edit.clone_from(&next.local_name);
        self.config = next;
        self.dirty = true;
        self.save();
    }

    fn url(&self, host: &str) -> String {
        let protocol = if self.config.https { "https" } else { "http" };
        let port = self
            .server
            .as_ref()
            .map(|server| server.addr.port().to_string())
            .unwrap_or_else(|| self.config.port.trim().to_owned());
        format!("{protocol}://{host}:{port}/")
    }

    fn copy_address(&mut self, value: String, confirmation: &str) {
        let result = match &mut self.clipboard {
            Some(clipboard) => clipboard.set_text(value),
            None => arboard::Clipboard::new().and_then(|mut clipboard| {
                clipboard.set_text(value)?;
                self.clipboard = Some(clipboard);
                Ok(())
            }),
        };
        match result {
            Ok(()) => self.notice = Some((true, confirmation.into())),
            Err(error) => {
                self.report(anyhow::Error::new(error).context(self.config.language.text(
                    "Không ghi được vào bảng nhớ tạm",
                    "Could not write to the clipboard",
                )))
            }
        }
    }

    fn start_cloudflare(&mut self, recover_edge: bool) {
        let Some(server) = &self.server else {
            return;
        };
        match Tunnel::launch(server, &self.runtime, &self.config, recover_edge) {
            Ok(tunnel) => {
                self.tunnel = Some(tunnel);
                self.tunnel_status = TunnelStatus::Starting(None);
            }
            Err(error) => {
                self.log.add(format_args!("Cloudflare Tunnel · {error:#}"));
                self.tunnel_status = TunnelStatus::Failed(format!("{error:#}"));
            }
        }
    }

    fn poll_cloudflare(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(tunnel) = &self.tunnel else {
            return;
        };
        let mut last_issue = None;
        loop {
            match tunnel.next() {
                Ok(TunnelEvent::State(Some(connection))) => {
                    self.tunnel_status = TunnelStatus::Ready(connection);
                }
                Ok(TunnelEvent::State(None)) => self.tunnel_status = TunnelStatus::Starting(None),
                Ok(TunnelEvent::Issue(message)) => {
                    self.log.add(format_args!("Cloudflare Tunnel · {message}"));
                    if let TunnelStatus::Starting(issue) = &mut self.tunnel_status {
                        if issue
                            .as_deref()
                            .is_none_or(|current| !cloudflare::edge_addresses_unavailable(current))
                        {
                            *issue = Some(message.clone());
                        }
                        last_issue = issue.clone();
                    } else {
                        last_issue = Some(message);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let lang = self.config.language;
                    if let TunnelStatus::Starting(issue) = &mut self.tunnel_status {
                        last_issue = last_issue.or_else(|| issue.take());
                    }
                    self.tunnel_status = TunnelStatus::Failed(last_issue.unwrap_or_else(|| {
                        lang.text(
                            "Cloudflare Tunnel đã ngắt kết nối.",
                            "Cloudflare Tunnel disconnected.",
                        )
                        .into()
                    }));
                    self.tunnel = None;
                    if let Some(server) = &self.server {
                        server.screens.stop(Some(crate::screen::Scope::Internet));
                    }
                    break;
                }
            }
        }
    }

    fn set_remote_sharing(&mut self) {
        self.dirty = true;
        if !self.config.cloudflare_sharing {
            self.tunnel = None;
            self.tunnel_status = TunnelStatus::Off;
            if let Some(server) = &self.server {
                server.screens.stop(Some(crate::screen::Scope::Internet));
            }
            self.save();
        } else if self.server.is_some() {
            self.start_cloudflare(false);
            self.save();
        } else {
            self.start_server();
        }
    }

    fn cloudflare_settings(&mut self, ctx: &Context) {
        if !self.cloudflare_dialog {
            return;
        }
        let lang = self.config.language;
        let mut open = true;
        let frame = Frame::window(&ctx.style()).inner_margin(Margin::symmetric(20, 16));
        egui::Window::new("Cloudflare Tunnel")
            .open(&mut open)
            .title_bar(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .collapsible(false)
            .resizable(false)
            .default_width(472.0)
            .frame(frame)
            .show(ctx, |ui| {
                popup_header(ui, "Cloudflare Tunnel", lang.text("Đóng", "Close"));
                ui.add_enabled_ui(self.tunnel.is_none(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        self.dirty |= ui
                            .selectable_value(
                                &mut self.config.tunnel_mode,
                                TunnelMode::Quick,
                                lang.text("Liên kết tạm", "Temporary link"),
                            )
                            .pointer()
                            .changed();
                        self.dirty |= ui
                            .selectable_value(
                                &mut self.config.tunnel_mode,
                                TunnelMode::Named,
                                lang.text("Tên miền cố định", "Fixed hostname"),
                            )
                            .pointer()
                            .changed();
                    });
                    if self.config.tunnel_mode == TunnelMode::Named {
                        ui.label(lang.text("Tên miền công khai", "Public hostname"));
                        self.dirty |= ui
                            .add(
                                input_line(&mut self.config.tunnel_hostname, 270.0)
                                    .hint_text("share.example.com"),
                            )
                            .changed();
                        ui.label(lang.text("Token của tunnel", "Tunnel token"));
                        control_row(ui, |ui| {
                            let hint = if cloudflare::has_token() {
                                lang.text("Đã lưu token", "Token saved")
                            } else {
                                lang.text("Dán token từ Cloudflare", "Paste the Cloudflare token")
                            };
                            ui.add(
                                input_line(&mut self.cloudflare_token_edit, 270.0)
                                    .hint_text(hint)
                                    .password(true)
                                    .char_limit(2048),
                            );
                            if button(
                                ui,
                                Icon::Save,
                                lang.text("Lưu token", "Save token"),
                                ButtonStyle::Secondary,
                            )
                            .clicked()
                            {
                                match cloudflare::save_token(&self.cloudflare_token_edit) {
                                    Ok(()) => {
                                        self.cloudflare_token_edit.clear();
                                        self.save();
                                    }
                                    Err(error) => self.report(error.context(lang.text(
                                        "Không lưu được token Cloudflare",
                                        "Could not save the Cloudflare token",
                                    ))),
                                }
                            }
                        });
                        control_row(ui, |ui| {
                            ui.label(RichText::new(cloudflare::ORIGIN_URL).monospace());
                            if button(
                                ui,
                                Icon::Copy,
                                lang.text("Sao chép địa chỉ gốc", "Copy origin URL"),
                                ButtonStyle::Secondary,
                            )
                            .clicked()
                            {
                                self.copy_address(
                                    cloudflare::ORIGIN_URL.into(),
                                    lang.text("Đã sao chép URL.", "URL copied."),
                                );
                            }
                        });
                        if button(
                            ui,
                            Icon::ExternalLink,
                            lang.text("Mở Cloudflare Zero Trust", "Open Cloudflare Zero Trust"),
                            ButtonStyle::Secondary,
                        )
                        .clicked()
                        {
                            let _ = webbrowser::open(cloudflare::DASHBOARD);
                        }
                    } else {
                        ui.label(lang.text(
                            "Cloudflare cấp liên kết thử nghiệm mới mỗi lần bật.",
                            "Cloudflare assigns a new trial URL each time you start sharing.",
                        ));
                    }
                });
                ui.add_space(6.0);
                control_row(ui, |ui| {
                    ui.label(lang.text("Kết nối tới Cloudflare", "Connection to Cloudflare"));
                    let auto = lang.text("Tự động (QUIC/HTTP/2)", "Auto (QUIC/HTTP/2)");
                    egui::ComboBox::from_id_salt("cloudflare-transport")
                        .selected_text(match self.cloudflare_protocol_edit {
                            CloudflareProtocol::Http2 => "HTTP/2 (TCP)",
                            CloudflareProtocol::Auto => auto,
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.cloudflare_protocol_edit,
                                CloudflareProtocol::Http2,
                                "HTTP/2 (TCP)",
                            )
                            .pointer();
                            ui.selectable_value(
                                &mut self.cloudflare_protocol_edit,
                                CloudflareProtocol::Auto,
                                auto,
                            )
                            .pointer();
                        });
                });
                ui.checkbox(
                    &mut self.cloudflare_ipv4_only_edit,
                    lang.text(
                        "Chỉ dùng IPv4 để kết nối Cloudflare",
                        "Use only IPv4 to reach Cloudflare",
                    ),
                )
                .pointer();
                if self.tunnel.is_some()
                    && (self.cloudflare_protocol_edit != self.config.cloudflare_protocol
                        || self.cloudflare_ipv4_only_edit != self.config.cloudflare_ipv4_only)
                {
                    ui.label(lang.text(
                        "Tắt rồi bật lại chia sẻ từ xa để áp dụng cấu hình kết nối.",
                        "Turn remote sharing off and on to apply the connection settings.",
                    ));
                }
                control_row(ui, |ui| {
                    let label = ui.label(lang.text(
                        "Số thiết bị tối đa cùng kết nối",
                        "Maximum simultaneous devices",
                    ));
                    ui.add(
                        egui::DragValue::new(&mut self.cloudflare_devices_edit)
                            .range(1..=crate::config::MAX_CLOUDFLARE_DEVICES)
                            .max_decimals(0),
                    )
                    .labelled_by(label.id);
                });
                ui.label(
                    RichText::new(lang.text(
                        "Tính theo IP công khai đang tải hoặc xem. Mặc định 10.",
                        "Counts active downloads and viewers by public IP. Default 10.",
                    ))
                    .color(Palette::get(ui).muted),
                );
                if button(
                    ui,
                    Icon::Save,
                    lang.text("Lưu", "Save"),
                    ButtonStyle::Primary,
                )
                .clicked()
                {
                    if !self.cloudflare_token_edit.trim().is_empty()
                        && self.config.tunnel_mode == TunnelMode::Named
                    {
                        match cloudflare::save_token(&self.cloudflare_token_edit) {
                            Ok(()) => self.cloudflare_token_edit.clear(),
                            Err(error) => {
                                self.report(error);
                                return;
                            }
                        }
                    }
                    let previous = self.config.cloudflare_max_devices;
                    let previous_protocol = self.config.cloudflare_protocol;
                    let previous_ipv4_only = self.config.cloudflare_ipv4_only;
                    self.config.cloudflare_max_devices = self.cloudflare_devices_edit;
                    self.config.cloudflare_protocol = self.cloudflare_protocol_edit;
                    self.config.cloudflare_ipv4_only = self.cloudflare_ipv4_only_edit;
                    if self.save() {
                        if let Some(tunnel) = &self.tunnel {
                            tunnel.set_device_limit(self.config.cloudflare_device_limit());
                        }
                        self.cloudflare_dialog = false;
                    } else {
                        self.config.cloudflare_max_devices = previous;
                        self.config.cloudflare_protocol = previous_protocol;
                        self.config.cloudflare_ipv4_only = previous_ipv4_only;
                    }
                }
            });
        self.cloudflare_dialog &= open;
    }

    fn address_row(&mut self, ui: &mut Ui, address: &str, label: &str) {
        let lang = self.config.language;
        let palette = Palette::get(ui);
        control_row(ui, |ui| {
            ui.label(
                RichText::new(address)
                    .monospace()
                    .size(16.0)
                    .color(palette.accent),
            );
            if button(ui, Icon::Copy, label, ButtonStyle::Secondary).clicked() {
                self.copy_address(
                    address.to_owned(),
                    lang.text("Đã sao chép URL.", "URL copied."),
                );
            }
            if ui
                .add_enabled_ui(self.server.is_some() && self.after_stop.is_none(), |ui| {
                    button(
                        ui,
                        Icon::ExternalLink,
                        lang.text("Mở", "Open"),
                        ButtonStyle::Secondary,
                    )
                })
                .inner
                .clicked()
            {
                if let Err(error) = webbrowser::open(address) {
                    self.report(anyhow::Error::new(error).context(
                        lang.text("Không mở được trình duyệt", "Could not open the browser"),
                    ));
                }
            }
        });
    }

    fn server_page(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        let palette = Palette::get(ui);
        let lan_address = self.config.lan.then(|| match &self.server {
            Some(server) => server.lan_ipv4(),
            None => server::local_ip().context(lang.text(
                "Không tìm thấy địa chỉ IPv4 trong mạng LAN.",
                "No LAN IPv4 address is available.",
            )),
        });
        let ip = lan_address
            .as_ref()
            .and_then(|result| result.as_ref().ok().copied());
        let host = self.config.hostname().ok().flatten();
        let public = match &self.tunnel_status {
            TunnelStatus::Ready(connection) => Some(connection.clone()),
            _ => None,
        };
        card(ui, |ui| {
            heading(
                ui,
                Icon::Link,
                lang.text("Địa chỉ máy chủ", "Server address"),
                17.0,
            );
            if let Some(connection) = &public {
                self.address_row(ui, &connection.url, lang.text("Sao chép URL", "Copy URL"));
                let transport = [
                    connection.protocol.to_ascii_uppercase(),
                    connection.location.to_ascii_uppercase(),
                ];
                let details = transport
                    .iter()
                    .filter(|value| !value.is_empty())
                    .map(String::as_str)
                    .collect::<Vec<_>>();
                if !details.is_empty() {
                    ui.label(
                        RichText::new(format!("Cloudflare · {}", details.join(" · ")))
                            .color(palette.muted),
                    );
                }
                ui.separator();
                ui.label(lang.text("Địa chỉ trong mạng nội bộ", "Local network address"));
            }
            if let Some(ip) = ip {
                self.address_row(
                    ui,
                    &self.url(&ip.to_string()),
                    lang.text("Sao chép IP", "Copy IP"),
                );
            }
            if let Some(host) = &host {
                self.address_row(ui, &self.url(host), lang.text("Sao chép URL", "Copy URL"));
            } else if ip.is_none() {
                self.address_row(
                    ui,
                    &self.url("127.0.0.1"),
                    lang.text("Sao chép URL", "Copy URL"),
                );
            }
            if let Some(Err(error)) = &lan_address {
                ui.label(RichText::new(error.to_string()).color(palette.muted));
            }
            if let Some((port, fingerprint)) = self
                .server
                .as_ref()
                .and_then(Server::certificate_setup)
                .map(|(port, hash)| (port, hash.to_owned()))
            {
                if let Some(port) = port {
                    let name = ip
                        .or_else(|| self.config.lan.then(server::local_ip).flatten())
                        .map(|ip| ip.to_string())
                        .or_else(|| host.clone())
                        .unwrap_or_else(|| "127.0.0.1".into());
                    ui.label(if self.config.lan {
                        lang.text(
                            "Trang cài chứng chỉ cho thiết bị LAN",
                            "Certificate setup for LAN devices",
                        )
                    } else {
                        lang.text(
                            "Trang cài chứng chỉ trên máy này",
                            "Certificate setup on this PC",
                        )
                    });
                    self.address_row(
                        ui,
                        &format!("http://{name}:{port}/"),
                        lang.text("Sao chép URL", "Copy URL"),
                    );
                }
                ui.horizontal_wrapped(|ui| {
                    #[cfg(windows)]
                    if button(
                        ui,
                        Icon::Shield,
                        lang.text("Tin cậy HTTPS trên máy này", "Trust HTTPS on this PC"),
                        ButtonStyle::Secondary,
                    ).clicked() {
                        match self.server.as_ref().unwrap().trust_local_https() {
                            Ok(()) => self.notice = Some((true, lang.text(
                                "Đã tin cậy chứng chỉ cho tài khoản Windows hiện tại. Mở lại trình duyệt.",
                                "Certificate trusted for the current Windows user. Reopen your browser.",
                            ).into())),
                            Err(error) => self.report(error.context(lang.text(
                                "Không cài được chứng chỉ HTTPS",
                                "Could not install the HTTPS certificate",
                            ))),
                        }
                    }
                    if button(ui, Icon::Copy, lang.text("Sao chép SHA-256", "Copy SHA-256"), ButtonStyle::Secondary).clicked() {
                        self.copy_address(fingerprint.clone(), lang.text("Đã sao chép mã SHA-256.", "SHA-256 fingerprint copied."));
                    }
                });
                ui.label(
                    RichText::new(format!("SHA-256  {fingerprint}"))
                        .monospace()
                        .size(12.0)
                        .color(palette.muted),
                );
            }
            match &self.tunnel_status {
                TunnelStatus::Starting(issue) => {
                    ui.label(lang.text(
                        "Đang kết nối Cloudflare Tunnel…",
                        "Connecting to Cloudflare Tunnel…",
                    ));
                    if let Some(message) = issue {
                        ui.label(RichText::new(message).size(12.0).color(palette.muted));
                    }
                }
                TunnelStatus::Failed(error) => {
                    let recover_edge = cloudflare::edge_addresses_unavailable(error);
                    ui.label(RichText::new(error).color(palette.error));
                    if recover_edge {
                        ui.label(lang.text(
                            "Hết địa chỉ Cloudflare khả dụng. Lần thử lại này dùng HTTP/2 và tự chọn IPv4/IPv6.",
                            "No Cloudflare addresses available. Retry with HTTP/2 and automatic IPv4/IPv6.",
                        ));
                    }
                    if button(
                        ui,
                        Icon::Link,
                        if recover_edge {
                            lang.text(
                                "Thử lại bằng HTTP/2 · IP tự động",
                                "Retry with HTTP/2 · Auto IP",
                            )
                        } else {
                            lang.text("Thử lại Cloudflare", "Retry Cloudflare")
                        },
                        ButtonStyle::Secondary,
                    )
                    .clicked()
                    {
                        self.tunnel = None;
                        self.start_cloudflare(recover_edge);
                    }
                }
                TunnelStatus::Off if !self.config.cloudflare_sharing => {
                    let access = if host.is_some() {
                        lang.text(
                            "Tên .local hoạt động trong mạng LAN có hỗ trợ mDNS.",
                            ".local names work on networks with mDNS support.",
                        )
                    } else if self.config.lan {
                        lang.text(
                            "Cho phép kết nối qua địa chỉ IPv4.",
                            "Connect using the IPv4 address.",
                        )
                    } else {
                        lang.text(
                            "Chỉ cho phép kết nối từ máy này.",
                            "Connections are limited to this computer.",
                        )
                    };
                    ui.label(RichText::new(access).color(palette.muted));
                }
                _ => {}
            }
        });
        ui.add_space(12.0);
        card(ui, |ui| {
            heading(
                ui,
                Icon::Shield,
                lang.text("Kết nối và xác thực", "Connection and authentication"),
                17.0,
            );
            ui.spacing_mut().item_spacing.y = 5.0;
            if ui.available_width() >= 665.0 {
                ui.columns(2, |columns| {
                    self.connection_identity(&mut columns[0]);
                    self.connection_options(&mut columns[1]);
                });
            } else {
                self.connection_identity(ui);
                ui.separator();
                self.connection_options(ui);
            }
            if self.config.lan && !self.config.https {
                ui.label(
                    RichText::new(lang.text(
                        "HTTP gửi thông tin đăng nhập qua mạng mà không mã hóa.",
                        "HTTP sends credentials over the network without encryption.",
                    ))
                    .color(palette.error),
                );
            }
        });
    }

    fn connection_options(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        ui.add_enabled_ui(self.server.is_none(), |ui| {
            control_row(ui, |ui| {
                ui.label(lang.text("Cổng", "Port"));
                self.dirty |= ui.add(input_line(&mut self.config.port, 68.0)).changed();
            });
            self.dirty |= ui
                .checkbox(
                    &mut self.config.https,
                    lang.text("Mã hóa dữ liệu", "Encrypt data"),
                )
                .pointer()
                .changed();
            self.dirty |= ui
                .checkbox(
                    &mut self.config.lan,
                    lang.text(
                        "Cho phép truy cập từ mạng LAN",
                        "Allow access from the local network",
                    ),
                )
                .pointer()
                .changed();
        });
        if ui
            .add_enabled(
                self.after_stop.is_none(),
                egui::Checkbox::new(
                    &mut self.config.cloudflare_sharing,
                    lang.text("Bật chia sẻ từ xa", "Enable remote sharing"),
                ),
            )
            .pointer()
            .changed()
        {
            self.set_remote_sharing();
        }
        if button(
            ui,
            Icon::Settings,
            lang.text("Cấu hình Cloudflare", "Cloudflare settings"),
            ButtonStyle::Secondary,
        )
        .clicked()
        {
            self.cloudflare_devices_edit = self.config.cloudflare_device_limit();
            self.cloudflare_protocol_edit = self.config.cloudflare_protocol;
            self.cloudflare_ipv4_only_edit = self.config.cloudflare_ipv4_only;
            self.cloudflare_dialog = true;
        }
    }

    fn connection_identity(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        ui.add_enabled_ui(self.server.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.vertical(|ui| {
                    ui.label(lang.text("Tên đăng nhập", "Username"));
                    self.dirty |= ui.add(input_line(&mut self.config.user, 135.0)).changed();
                });
                ui.vertical(|ui| {
                    ui.label(lang.text("Mật khẩu", "Password"));
                    self.dirty |= ui
                        .add(
                            input_line(&mut self.config.password, 140.0)
                                .password(!self.show_password),
                        )
                        .changed();
                });
            });
            ui.checkbox(
                &mut self.show_password,
                lang.text("Hiện mật khẩu", "Show password"),
            )
            .pointer();
            if self.config.lan {
                ui.label(lang.text("Tên máy chủ trong LAN", "Server hostname on the LAN"));
                control_row(ui, |ui| {
                    let field = ui.add(input_line(&mut self.local_name_edit, 155.0));
                    let changed = self.local_name_edit != self.config.local_name;
                    if ui
                        .add_enabled(
                            changed,
                            egui::Button::new(lang.text("Áp dụng tên", "Apply hostname"))
                                .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                        )
                        .pointer()
                        .clicked()
                        || (changed
                            && field.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        self.apply_local_name();
                    }
                });
            }
        });
    }

    fn create_transfer_qr(&mut self, ctx: &Context) {
        let lang = self.config.language;
        let result = (|| -> Result<TransferQr> {
            let server = self
                .server
                .as_ref()
                .context(lang.text("Hãy kết nối máy chủ trước", "Start the server first"))?;
            anyhow::ensure!(
                self.config.lan,
                "{}",
                lang.text(
                    "Hãy bật truy cập từ mạng LAN trong Kết nối",
                    "Enable LAN access in Connection"
                )
            );
            let host = server.lan_ipv4()?.to_string();
            let ticket = match self.transfer_mode {
                TransferMode::Receive => {
                    let ticket = server.transfers.issue(None, lang)?;
                    if self.config.transfer_dir.is_dir() {
                        let _ = server.transfers.set_destination(
                            &ticket,
                            &self.config.transfer_dir,
                            lang,
                        );
                    }
                    ticket
                }
                TransferMode::Send => server.transfers.offer(&[], lang)?,
            };
            server.transfers.set_kind(&ticket, self.transfer_kind);
            let url = format!("{}{}", self.url(&host).trim_end_matches('/'), ticket.path);
            let texture = qr_texture(ctx, "transfer-qr", &url).map_err(|_| {
                anyhow::anyhow!(
                    "{}",
                    lang.text("Không tạo được mã QR", "Could not create a QR code")
                )
            })?;
            Ok(TransferQr {
                url,
                texture,
                ticket,
            })
        })();
        match result {
            Ok(qr) => match self.transfer_mode {
                TransferMode::Receive => {
                    self.last_clipboard = None;
                    self.transfer_qr = Some(qr);
                }
                TransferMode::Send => {
                    self.send_files.clear();
                    self.note_draft.clear();
                    self.send_folder = None;
                    self.folder_task = None;
                    self.send_qr = Some(qr);
                }
            },
            Err(error) => self.report(error),
        }
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        let palette = Palette::get(ui);
        card(ui, |ui| {
            heading(
                ui,
                Icon::Monitor,
                lang.text("Giao diện", "Appearance"),
                17.0,
            );
            ui.label(
                RichText::new(lang.text(
                    "Chọn cách hiển thị cho cửa sổ TranferIt.",
                    "Choose how the TranferIt window looks.",
                ))
                .color(palette.muted),
            );
            ui.horizontal_wrapped(|ui| {
                for (theme, icon, label) in [
                    (Theme::Light, Icon::Sun, lang.text("Sáng", "Light")),
                    (Theme::Dark, Icon::Moon, lang.text("Tối", "Dark")),
                    (
                        Theme::System,
                        Icon::Monitor,
                        lang.text("Hệ thống", "System"),
                    ),
                ] {
                    let selected = self.config.theme == theme;
                    if button(ui, icon, label, ButtonStyle::Choice { selected }).clicked()
                        && !selected
                    {
                        self.config.theme = theme;
                        self.dirty = true;
                        apply_theme(ui.ctx(), theme);
                        self.save();
                    }
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label(lang.text("Ngôn ngữ", "Language"));
                for (language, name) in [
                    (Language::Vietnamese, "Tiếng Việt"),
                    (Language::English, lang.text("Tiếng Anh", "English")),
                ] {
                    let selected = lang == language;
                    if ui.selectable_label(selected, name).pointer().clicked() && !selected {
                        self.config.language = language;
                        self.log.set_language(language);
                        self.dirty = true;
                        self.save();
                    }
                }
            });
        });
        ui.add_space(5.0);
        card(ui, |ui| {
            heading(
                ui,
                Icon::Play,
                lang.text("Khởi động và nguồn điện", "Startup and power"),
                17.0,
            );
            #[cfg(windows)]
            {
                let mut autostart = self.windows_autostart;
                if ui
                    .checkbox(
                        &mut autostart,
                        lang.text("Khởi động cùng Windows", "Start with Windows"),
                    )
                    .pointer()
                    .changed()
                {
                    self.set_windows_autostart(autostart);
                }
                ui.label(
                    RichText::new(lang.text(
                        "Mở TranferIt trong khay hệ thống khi đăng nhập Windows.",
                        "Open TranferIt in the system tray when you sign in to Windows.",
                    ))
                    .color(palette.muted),
                );
                ui.separator();
            }
            #[cfg(windows)]
            let legacy_autostart = self.windows_autostart;
            #[cfg(not(windows))]
            let legacy_autostart = false;
            let mut start = self
                .config
                .start_server_on_launch
                .unwrap_or(legacy_autostart);
            if ui
                .checkbox(
                    &mut start,
                    lang.text(
                        "Tự khởi động máy chủ khi mở TranferIt",
                        "Start the server when TranferIt opens",
                    ),
                )
                .pointer()
                .changed()
            {
                self.config.start_server_on_launch = Some(start);
                self.dirty = true;
                self.save();
            }
            ui.label(
                RichText::new(lang.text(
                    "Dùng cấu hình đã lưu để khởi động máy chủ.",
                    "Start the server using the saved settings.",
                ))
                .color(palette.muted),
            );
            #[cfg(windows)]
            {
                ui.separator();
                let mut sleep = self.config.prevent_sleep;
                if ui
                    .checkbox(
                        &mut sleep,
                        lang.text(
                            "Chống máy tính ngủ khi máy chủ chạy",
                            "Keep the computer awake while the server runs",
                        ),
                    )
                    .pointer()
                    .changed()
                {
                    self.set_prevent_sleep(sleep);
                }
            }
            #[cfg(not(windows))]
            ui.label(
                RichText::new(lang.text(
                    "Khởi động cùng Windows và chống ngủ có trên bản Windows.",
                    "Startup and sleep settings are available on Windows.",
                ))
                .color(palette.muted),
            );
        });
        self.remembered_devices_settings(ui);
    }

    fn active_transfer_qr(&self) -> Option<&TransferQr> {
        match self.transfer_mode {
            TransferMode::Receive => self.transfer_qr.as_ref(),
            TransferMode::Send => self.send_qr.as_ref(),
        }
    }

    fn ensure_transfer_qr(&mut self, ctx: &Context) {
        let uses_qr = match self.transfer_mode {
            TransferMode::Send => self.local_target.is_none(),
            TransferMode::Receive => !self.local_destination,
        };
        if uses_qr
            && self.active_transfer_qr().is_none()
            && self.config.lan
            && self.server.is_some()
            && self.after_stop.is_none()
        {
            self.create_transfer_qr(ctx);
        }
    }

    fn transfer_page(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        let palette = Palette::get(ui);
        self.ensure_local_send();
        self.poll_local_send(ui.ctx());
        let qr_enabled = self.config.lan && self.server.is_some() && self.after_stop.is_none();
        if self
            .folder_task
            .as_ref()
            .is_some_and(|task| task.is_finished())
        {
            let task = self.folder_task.take().unwrap();
            match self.runtime.block_on(task) {
                Ok(Ok(name)) => self.send_folder = Some(name),
                Ok(Err(err)) => self.report(err),
                Err(err) => self.report(err.into()),
            }
        }
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (mode, icon, label) in [
                    (
                        TransferMode::Receive,
                        Icon::Download,
                        lang.text("Nhận", "Receive"),
                    ),
                    (TransferMode::Send, Icon::Upload, lang.text("Gửi", "Send")),
                ] {
                    if button(
                        ui,
                        icon,
                        label,
                        ButtonStyle::Choice {
                            selected: self.transfer_mode == mode,
                        },
                    )
                    .clicked()
                    {
                        self.transfer_mode = mode;
                        self.ensure_transfer_qr(ui.ctx());
                    }
                }
                if self.transfer_mode == TransferMode::Send {
                    if ui
                        .add_enabled_ui(self.local_outgoing.is_none(), |ui| {
                            button(
                                ui,
                                Icon::Link,
                                "LocalSend",
                                ButtonStyle::Choice {
                                    selected: self.local_target.is_some() || self.local_dialog,
                                },
                            )
                        })
                        .inner
                        .clicked()
                    {
                        self.local_dialog = true;
                        self.scan_local_devices();
                    }
                } else if button(
                    ui,
                    Icon::Link,
                    "LocalSend",
                    ButtonStyle::Choice {
                        selected: self.local_destination,
                    },
                )
                .clicked()
                {
                    self.local_destination = !self.local_destination;
                    self.ensure_transfer_qr(ui.ctx());
                }
            });
            self.local_receive_offer(ui);
            if self.transfer_mode == TransferMode::Send {
                if let Some(peer) = self.local_target.clone() {
                    self.local_send_panel(ui, peer);
                    return;
                }
            } else if self.local_destination || !qr_enabled {
                self.local_receive_panel(ui);
                if self.local_destination {
                    return;
                }
            }

            if !qr_enabled {
                ui.label(lang.text(
                    "Để quét mã QR, bật truy cập LAN và khởi động máy chủ trong tab Kết nối.",
                    "To use a QR code, enable LAN access and start the server in Connection.",
                ));
                return;
            }
            if self.active_transfer_qr().is_none() {
                if button(
                    ui,
                    Icon::Qr,
                    lang.text("Tạo mã QR", "Create QR code"),
                    ButtonStyle::Secondary,
                )
                .clicked()
                {
                    self.create_transfer_qr(ui.ctx());
                }
                return;
            }
            let session = self
                .active_transfer_qr()
                .and_then(|qr| self.server.as_ref()?.transfers.snapshot(&qr.ticket));
            if let Some(state) = &session {
                self.transfer_kind = state.kind;
            }
            ui.horizontal_wrapped(|ui| {
                for (kind, icon, label) in [
                    (Kind::File, Icon::File, lang.text("Tệp", "Files")),
                    (Kind::Folder, Icon::Folder, lang.text("Thư mục", "Folder")),
                    (Kind::Note, Icon::Note, lang.text("Ghi chú", "Note")),
                ] {
                    if button(
                        ui,
                        icon,
                        label,
                        ButtonStyle::Choice {
                            selected: self.transfer_kind == kind,
                        },
                    )
                    .clicked()
                    {
                        self.transfer_kind = kind;
                        if let (Some(server), Some(qr)) = (&self.server, self.active_transfer_qr())
                        {
                            server.transfers.set_kind(&qr.ticket, kind);
                        }
                    }
                }
            });
            ui.separator();
            if ui
                .horizontal_wrapped(|ui| {
                    let regenerate = button(
                        ui,
                        Icon::Qr,
                        lang.text("Tạo mã QR mới", "Create new QR code"),
                        ButtonStyle::Secondary,
                    )
                    .clicked();
                    if let Some(url) = self
                        .active_transfer_qr()
                        .filter(|_| session.as_ref().is_some_and(|state| !state.paired))
                        .map(|qr| qr.url.clone())
                    {
                        if button(
                            ui,
                            Icon::Copy,
                            lang.text("Sao chép liên kết", "Copy link"),
                            ButtonStyle::Secondary,
                        )
                        .clicked()
                        {
                            self.copy_address(url, lang.text("Đã sao chép URL.", "URL copied."));
                        }
                    }
                    regenerate
                })
                .inner
            {
                self.create_transfer_qr(ui.ctx());
                return;
            }
            let Some(state) = session else {
                if self.active_transfer_qr().is_some() {
                    ui.label(lang.text(
                        "Mã đã hết hạn. Tạo mã mới để tiếp tục.",
                        "The code expired. Create a new code to continue.",
                    ));
                }
                return;
            };
            if !state.paired {
                if let Some(qr) = self.active_transfer_qr() {
                    let texture = qr.texture.id();
                    let side = (195.0 / qr.texture.size()[0] as f32).floor().max(1.0)
                        * qr.texture.size()[0] as f32;
                    ui.horizontal_top(|ui| {
                        ui.image((texture, Vec2::splat(side)));
                        ui.vertical(|ui| {
                            ui.label(lang.text(
                                "Quét mã bằng điện thoại cùng mạng Wi-Fi.",
                                "Scan with a phone on the same Wi-Fi network.",
                            ));
                            if matches!(self.transfer_kind, Kind::File | Kind::Folder) {
                                self.transfer_files(ui);
                            }
                        });
                    });
                }
                return;
            }
            ui.label(
                RichText::new(lang.text("Đã kết nối với điện thoại", "Phone connected"))
                    .color(palette.success),
            );
            match self.transfer_kind {
                Kind::File | Kind::Folder => self.transfer_files(ui),
                Kind::Note => self.transfer_text(ui, &state),
            }
        });
    }

    fn transfer_files(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        let Some((transfers, ticket)) = self
            .server
            .as_ref()
            .zip(self.active_transfer_qr())
            .map(|(server, qr)| (server.transfers.clone(), qr.ticket.clone()))
        else {
            return;
        };
        if self.transfer_mode == TransferMode::Receive {
            self.transfer_destination(ui);
        } else if self.folder_task.is_some() {
            ui.label(lang.text("Đang đóng gói thư mục…", "Preparing folder…"));
        } else {
            let choose_folder = self.transfer_kind == Kind::Folder;
            if let Some(paths) = local_transfer::transfer_drop_zone(ui, lang, choose_folder, false)
            {
                let folders = paths.iter().filter(|path| path.is_dir()).count();
                if folders == 0 {
                    match transfers.set_files(&ticket, &paths, lang) {
                        Ok(()) => {
                            self.send_files = paths;
                            self.transfer_kind = Kind::File;
                            transfers.set_kind(&ticket, Kind::File);
                        }
                        Err(error) => self.report(error),
                    }
                } else if paths.len() == 1 {
                    let path = paths.into_iter().next().unwrap();
                    self.transfer_kind = Kind::Folder;
                    transfers.set_kind(&ticket, Kind::Folder);
                    self.folder_task = Some(self.runtime.spawn_blocking(move || {
                        transfers.set_folder(&ticket, &path)?;
                        Ok(path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned())
                    }));
                } else {
                    self.report(anyhow::anyhow!(
                        "{}",
                        lang.text(
                            "Chọn một thư mục hoặc nhiều tệp cho mỗi mã QR.",
                            "Choose one folder or multiple files per QR code.",
                        )
                    ));
                }
            }
            if self.transfer_kind == Kind::Folder {
                if let Some(folder) = &self.send_folder {
                    ui.label(format!("{folder}.zip"));
                }
            } else {
                for file in &self.send_files {
                    ui.label(file.file_name().unwrap_or_default().to_string_lossy());
                }
            }
        }
    }

    fn transfer_text(&mut self, ui: &mut Ui, state: &crate::transfer::Snapshot) {
        let lang = self.config.language;
        if self.transfer_mode == TransferMode::Receive {
            if let Some(clipboard) = &state.clipboard {
                if self.last_clipboard != Some(state.clipboard_revision) {
                    self.last_clipboard = Some(state.clipboard_revision);
                    self.copy_address(
                        clipboard.clone(),
                        lang.text("Đã chép vào bảng nhớ tạm.", "Copied to the clipboard."),
                    );
                }
            }
            let content = state.text.as_deref().unwrap_or_default();
            let mut readonly = content;
            ui.add(
                TextEdit::multiline(&mut readonly)
                    .desired_width(f32::INFINITY)
                    .desired_rows(5)
                    .hint_text(lang.text("Đang chờ ghi chú…", "Waiting for a note…")),
            );
            if ui
                .add_enabled_ui(!content.is_empty(), |ui| {
                    button(
                        ui,
                        Icon::Copy,
                        lang.text("Sao chép", "Copy"),
                        ButtonStyle::Secondary,
                    )
                })
                .inner
                .clicked()
            {
                self.copy_address(content.to_owned(), lang.text("Đã sao chép.", "Copied."));
            }
            return;
        }
        if ui
            .add(
                TextEdit::multiline(&mut self.note_draft)
                    .desired_width(f32::INFINITY)
                    .desired_rows(5)
                    .hint_text(lang.text(
                        "Nhập ghi chú để gửi trực tiếp…",
                        "Type to send a live note…",
                    )),
            )
            .changed()
        {
            if let Err(error) = self.send_note(false, self.note_draft.clone()) {
                self.report(error);
            }
        }
        if button(
            ui,
            Icon::Clipboard,
            lang.text("Gửi bảng nhớ tạm", "Send clipboard"),
            ButtonStyle::Secondary,
        )
        .clicked()
        {
            let result = (|| -> Result<()> {
                if self.clipboard.is_none() {
                    self.clipboard = Some(arboard::Clipboard::new()?);
                }
                let text = self.clipboard.as_mut().unwrap().get_text()?;
                self.send_note(true, text.clone())?;
                self.note_draft = text;
                Ok(())
            })();
            match result {
                Ok(()) => {
                    self.notice = Some((
                        true,
                        lang.text("Đã gửi bảng nhớ tạm.", "Clipboard sent.").into(),
                    ))
                }
                Err(error) => self.report(error),
            }
        }
    }

    fn send_note(&self, clipboard: bool, text: String) -> Result<()> {
        let server = self.server.as_ref().context("Server unavailable")?;
        let qr = self.active_transfer_qr().context("Session unavailable")?;
        server.transfers.send_text(&qr.ticket, clipboard, text)
    }

    fn about_page(&self, ui: &mut Ui) {
        let lang = self.config.language;
        card(ui, |ui| {
            heading(ui, Icon::Info, crate::APP_NAME, 23.0);
            ui.label(format!(
                "{} {}",
                lang.text("Phiên bản", "Version"),
                env!("CARGO_PKG_VERSION")
            ));
            ui.separator();
            ui.label(title(lang.text("Tác giả", "Author"), 16.0));
            ui.label("BS. Nguyễn Văn Phê");
            ui.horizontal(|ui| {
                ui.label(lang.text("Điện thoại", "Telephone"));
                ui.hyperlink_to("058258099", "tel:058258099");
            });
        });
        ui.add_space(12.0);
        card(ui, |ui| {
            ui.label(title(
                format!(
                    "{} v{}",
                    lang.text("Mới trong", "New in"),
                    env!("CARGO_PKG_VERSION")
                ),
                17.0,
            ));
            ui.label(lang.text(
                "LocalSend giữ kết nối khi tệp lớn vẫn đang được gửi.",
                "LocalSend keeps large uploads active while data is flowing.",
            ));
        });
    }

    fn shares_page(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        let palette = Palette::get(ui);
        card(ui, |ui| {
            control_row(ui, |ui| {
                heading(
                    ui,
                    Icon::Folder,
                    lang.text("Danh sách thư mục", "Folder list"),
                    17.0,
                );
                ui.add_enabled_ui(self.after_stop.is_none(), |ui| {
                    share_kind(ui, "new-kind", &mut self.new_share_kind);
                    if button(
                        ui,
                        Icon::Plus,
                        lang.text("Thêm thư mục", "Add folder"),
                        ButtonStyle::Secondary,
                    )
                    .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_title(lang.text("Chọn thư mục chia sẻ", "Choose a shared folder"))
                            .pick_folder()
                        {
                            self.add_shared_folder(path);
                        }
                    }
                });
            });
            ui.label(
                RichText::new(lang.text(
                    "Media · WebDAV     Document · Thư viện tài liệu     Sync · Đồng bộ đọc/ghi",
                    "Media · WebDAV     Document · Document library     Sync · Read/write sync",
                ))
                .color(palette.muted),
            );
            if self.config.folders.is_empty() {
                ui.label(
                    RichText::new(lang.text("Chưa có thư mục chia sẻ.", "No shared folders."))
                        .color(palette.muted),
                );
            }
            let mut indexes_changed = false;
            let mut remove = None;
            let mut toggle = None;
            let folder_count = self.config.folders.len();
            for (index, share) in self.config.folders.iter_mut().enumerate() {
                let present = share.path.is_dir();
                let active = present
                    && !share.paused
                    && self
                        .server
                        .as_ref()
                        .is_none_or(|server| server.share_active(index));
                let can_toggle = present && (active || share.paused);
                let editable = present && self.server.is_none();
                let expanded = editable && self.editing_share == Some(index);
                let path = share.path.display().to_string();
                let folder = share
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy())
                    .unwrap_or_else(|| share.path.to_string_lossy())
                    .into_owned();
                let status = if !present {
                    lang.text("Không tìm thấy thư mục", "Folder unavailable")
                } else if share.paused {
                    lang.text("Đã ngừng chia sẻ", "Sharing paused")
                } else if !active {
                    lang.text("Chưa hoạt động", "Inactive share")
                } else {
                    if share.is_readonly() {
                        lang.text("Chỉ đọc", "Read-only")
                    } else {
                        lang.text("Đọc và ghi", "Read/write")
                    }
                };
                let details = if active || (present && share.paused) {
                    format!(
                        "/{}  ·  {}  ·  {status}",
                        share.name,
                        share_kind_label(share.kind)
                    )
                } else {
                    format!("/{}  ·  {status}", share.name)
                };
                let document_index = (share.kind == ShareKind::Document)
                    .then(|| self.document_indexes.get(&share.path))
                    .flatten();
                let (progress, indexed) = document_index
                    .as_ref()
                    .map_or_else(|| (IndexProgress::Idle, false), |index| index.progress());
                let (index_icon, index_label) = match progress {
                    IndexProgress::Working { paused: false, .. } => (
                        Icon::Pause,
                        lang.text("Tạm dừng lập chỉ mục", "Pause indexing"),
                    ),
                    IndexProgress::Working { paused: true, .. } => (
                        Icon::Play,
                        lang.text("Tiếp tục lập chỉ mục", "Resume indexing"),
                    ),
                    _ if indexed => (Icon::Refresh, lang.text("Cập nhật index", "Update index")),
                    _ => (Icon::Logs, lang.text("Tạo index", "Create index")),
                };
                let (share_icon, share_label) = if share.paused {
                    (Icon::Play, lang.text("Chia sẻ lại", "Resume sharing"))
                } else {
                    (Icon::Stop, lang.text("Ngừng chia sẻ", "Pause sharing"))
                };
                let edit_label = if expanded {
                    lang.text("Đóng", "Close")
                } else {
                    lang.text("Chỉnh sửa", "Edit")
                };
                let remove_label = lang.text("Bỏ chia sẻ", "Remove share");
                let can_index = present && document_index.is_some();
                ui.push_id(index, |ui| {
                    let labels = [
                        Some(remove_label),
                        can_toggle.then_some(share_label),
                        editable.then_some(edit_label),
                        can_index.then_some(index_label),
                    ];
                    let count = labels.iter().flatten().count();
                    let full_width: f32 = labels
                        .iter()
                        .flatten()
                        .map(|label| {
                            ui.painter()
                                .layout_no_wrap(
                                    (*label).into(),
                                    egui::FontId::new(13.0, egui::FontFamily::Name("Title".into())),
                                    palette.text,
                                )
                                .size()
                                .x
                                + 61.0
                        })
                        .sum();
                    let compact = ui.available_width() - full_width < 150.0;
                    let action_width = if compact {
                        59.0 * count as f32
                    } else {
                        full_width
                    };
                    let summary_width = (ui.available_width() - action_width - 52.0).max(100.0);
                    ui.horizontal(|ui| {
                        Icon::Folder.badge(ui, 34.0, palette.tint, palette.accent);
                        ui.allocate_ui_with_layout(
                            Vec2::new(summary_width, 42.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_max_width(summary_width);
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.add(egui::Label::new(title(folder.as_str(), 15.0)).truncate())
                                    .on_hover_text(&path);
                                ui.add(
                                    egui::Label::new(RichText::new(details).size(12.0).color(
                                        if active || (present && share.paused) {
                                            palette.muted
                                        } else {
                                            palette.error
                                        },
                                    ))
                                    .truncate(),
                                );
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_enabled_ui(self.after_stop.is_none(), |ui| {
                                if share_action(
                                    ui,
                                    Icon::Trash,
                                    remove_label,
                                    compact,
                                    ButtonStyle::Secondary,
                                )
                                .clicked()
                                {
                                    remove = Some(index);
                                }
                                if can_toggle
                                    && share_action(
                                        ui,
                                        share_icon,
                                        share_label,
                                        compact,
                                        ButtonStyle::Secondary,
                                    )
                                    .clicked()
                                {
                                    toggle = Some(index);
                                }
                                if editable
                                    && share_action(
                                        ui,
                                        Icon::Settings,
                                        edit_label,
                                        compact,
                                        ButtonStyle::Choice { selected: expanded },
                                    )
                                    .clicked()
                                {
                                    self.editing_share = if expanded { None } else { Some(index) };
                                }
                                if let Some(index) = document_index.as_ref().filter(|_| can_index)
                                    && share_action(
                                        ui,
                                        index_icon,
                                        index_label,
                                        compact,
                                        ButtonStyle::Secondary,
                                    )
                                    .clicked()
                                {
                                    match progress {
                                        IndexProgress::Working { paused, .. } => {
                                            index.set_paused(!paused)
                                        }
                                        _ => index.refresh(),
                                    }
                                }
                            });
                        });
                    });
                    ui.indent("path", |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&path).size(11.0).color(palette.muted))
                                .truncate(),
                        )
                        .on_hover_text(path);
                    });
                    if document_index.is_some() && present {
                        ui.indent("index-progress", |ui| {
                            ui.label(
                                RichText::new(index_description(&progress, lang))
                                    .size(12.0)
                                    .color(palette.muted),
                            );
                        });
                    }
                    if matches!(progress, IndexProgress::Working { paused: false, .. }) {
                        ui.ctx().request_repaint_after(Duration::from_millis(200));
                    }
                    if expanded {
                        ui.indent("share-options", |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(lang.text("Tên URL", "URL name"));
                                self.dirty |= ui.add(input_line(&mut share.name, 115.0)).changed();
                                if share_kind(ui, "kind", &mut share.kind) {
                                    indexes_changed = true;
                                    self.dirty = true;
                                }
                                if share.kind != ShareKind::Sync {
                                    self.dirty |= aligned_checkbox(
                                        ui,
                                        &mut share.readonly,
                                        lang.text("Chỉ đọc", "Read-only"),
                                    )
                                    .changed();
                                }
                                if button(
                                    ui,
                                    Icon::Folder,
                                    lang.text("Đổi thư mục", "Change folder"),
                                    ButtonStyle::Secondary,
                                )
                                .clicked()
                                {
                                    if let Some(path) = rfd::FileDialog::new()
                                        .set_title(lang.text("Đổi thư mục", "Change folder"))
                                        .set_directory(&share.path)
                                        .pick_folder()
                                    {
                                        share.path = path;
                                        indexes_changed = true;
                                        self.dirty = true;
                                    }
                                }
                            });
                        });
                    }
                });
                if index + 1 < folder_count {
                    ui.separator();
                }
            }
            if indexes_changed {
                self.document_indexes.sync(&self.config.folders);
            }
            if let Some(index) = remove {
                self.confirm_remove_share(index);
            } else if let Some(index) = toggle {
                self.toggle_shared_folder(index);
            }
        });
    }

    fn add_shared_folder(&mut self, path: PathBuf) {
        let stem = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() {
                    ch.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect::<String>();
        let stem = stem.trim_matches('-');
        let stem = if stem.is_empty() { "share" } else { stem };
        let mut name = stem.to_owned();
        let mut suffix = 2;
        while self
            .config
            .folders
            .iter()
            .any(|share| share.name.trim().eq_ignore_ascii_case(&name))
        {
            name = format!("{stem}-{suffix}");
            suffix += 1;
        }
        let share = Share {
            name,
            path,
            kind: self.new_share_kind,
            ..Share::default()
        };
        if self.server.is_none()
            && share.kind == ShareKind::Sync
            && let Err(error) = server::prepare_sync_folder(&share.path)
        {
            self.report(error);
            return;
        }
        if let Some(server) = &mut self.server {
            if let Err(error) = server.add_share(&share, self.config.language) {
                self.report(error);
                return;
            }
        }
        self.config.folders.push(share);
        self.document_indexes.sync(&self.config.folders);
        self.dirty = true;
        if self.server.is_some() {
            self.save();
        }
    }

    fn toggle_shared_folder(&mut self, index: usize) {
        let lang = self.config.language;
        let share = &mut self.config.folders[index];
        let paused = !share.paused;
        if let Some(server) = &mut self.server {
            if let Err(error) = server.set_share_paused(index, share, paused, lang) {
                self.report(error);
                return;
            }
        }
        share.paused = paused;
        self.log.add(format_args!(
            "{} /{}",
            if paused {
                lang.text("Đã ngừng chia sẻ", "Paused sharing")
            } else {
                lang.text("Đã chia sẻ lại", "Resumed sharing")
            },
            share.name
        ));
        self.dirty = true;
        self.save();
    }

    fn confirm_remove_share(&mut self, index: usize) {
        let lang = self.config.language;
        let share = &self.config.folders[index];
        let confirmed = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title(lang.text("Bỏ chia sẻ thư mục", "Remove shared folder"))
            .set_description(format!(
                "{}

{}",
                share.path.display(),
                lang.text(
                    "Thư mục sẽ bị gỡ khỏi danh sách chia sẻ. Tệp trên máy tính vẫn được giữ.",
                    "The folder will be removed from the share list. Local files will be kept."
                ),
            ))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes;
        if !confirmed {
            return;
        }
        if let Some(server) = &mut self.server {
            if let Err(error) = server.remove_share(index, lang) {
                self.report(error);
                return;
            }
        }
        self.config.folders.remove(index);
        self.document_indexes.sync(&self.config.folders);
        self.editing_share = self
            .editing_share
            .and_then(|editing| match editing.cmp(&index) {
                std::cmp::Ordering::Less => Some(editing),
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => Some(editing - 1),
            });
        self.dirty = true;
        self.save();
    }

    fn logs_page(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        let palette = Palette::get(ui);
        card(ui, |ui| {
            let logs = self.log.entries();
            ui.horizontal(|ui| {
                heading(
                    ui,
                    Icon::Logs,
                    lang.text("Yêu cầu trong phiên này", "Requests in this session"),
                    17.0,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .button(lang.text("Xóa nhật ký", "Clear log"))
                        .pointer()
                        .clicked()
                    {
                        self.log.clear();
                    }
                    if button(
                        ui,
                        Icon::Copy,
                        lang.text("Sao chép", "Copy"),
                        ButtonStyle::Secondary,
                    )
                    .clicked()
                    {
                        self.copy_address(
                            logs.join("\n"),
                            lang.text("Đã sao chép nhật ký.", "Log copied."),
                        );
                    }
                });
            });
            if logs.is_empty() {
                ui.label(
                    RichText::new(lang.text("Chưa có hoạt động.", "No activity yet."))
                        .color(palette.muted),
                );
            } else {
                let text = logs
                    .iter()
                    .rev()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join("\n");
                let mut readonly = text.as_str();
                ui.add(
                    TextEdit::multiline(&mut readonly)
                        .id_salt("session-log")
                        .desired_width(f32::INFINITY)
                        .font(egui::TextStyle::Monospace)
                        .frame(false),
                )
                .on_hover_cursor(CursorIcon::Text);
            }
        });
    }
}

#[cfg(windows)]
struct DesktopApp(Rc<RefCell<App>>);

#[cfg(windows)]
impl eframe::App for DesktopApp {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.0.borrow_mut().update(ctx, frame);
    }
}

impl App {
    fn sidebar(&mut self, ctx: &Context, palette: Palette) {
        let lang = self.config.language;
        egui::SidePanel::left("navigation")
            .exact_width(196.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(palette.sidebar)
                    .inner_margin(Margin::symmetric(14, 22)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    Icon::Transfer.badge(ui, 38.0, palette.primary, palette.primary_text);
                    ui.vertical(|ui| {
                        ui.label(title(crate::APP_NAME, 23.0).color(palette.text));
                        ui.label(
                            RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                                .size(12.0)
                                .color(palette.muted),
                        );
                    });
                });
                ui.add_space(25.0);
                for page in [
                    Page::Server,
                    Page::Transfer,
                    Page::Shares,
                    Page::Screen,
                    Page::Logs,
                    Page::Settings,
                    Page::About,
                ] {
                    let selected = self.page == page;
                    if button(
                        ui,
                        page.icon(),
                        page.title(lang),
                        ButtonStyle::Navigation { selected },
                    )
                    .clicked()
                        && !selected
                    {
                        self.page = page;
                        self.notice = None;
                        if page == Page::Transfer {
                            self.ensure_transfer_qr(ctx);
                        }
                    }
                }
            });
    }

    fn server_controls(&mut self, ui: &mut Ui, palette: Palette) {
        let lang = self.config.language;
        let running = self.server.is_some();
        let idle = self.after_stop.is_none();
        let (status, fill, color) = match self.after_stop {
            Some(AfterStop::Restart) => (
                lang.text("Đang khởi động lại", "Restarting"),
                palette.tint,
                palette.accent,
            ),
            Some(AfterStop::StayStopped) => (
                lang.text("Đang dừng", "Stopping"),
                palette.tint,
                palette.accent,
            ),
            None if running => (
                lang.text("Đang chạy", "Running"),
                palette.success_tint,
                palette.success,
            ),
            None => (
                lang.text("Đã dừng", "Stopped"),
                palette.field,
                palette.muted,
            ),
        };
        let (toggle_icon, toggle_label) = if running {
            (Icon::Stop, lang.text("Dừng máy chủ", "Stop server"))
        } else {
            (Icon::Play, lang.text("Khởi động", "Start server"))
        };

        card(ui, |ui| {
            let server_status = |ui: &mut Ui| {
                ui.horizontal(|ui| {
                    Icon::Server.badge(ui, 40.0, fill, color);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(title(lang.text("Máy chủ", "Server"), 15.0));
                        ui.label(RichText::new(status).size(13.0).color(color));
                    });
                });
            };
            let mut controls = |ui: &mut Ui| {
                ui.with_layout(
                    Layout::right_to_left(Align::Center).with_main_wrap(true),
                    |ui| {
                        if ui
                            .add_enabled_ui(idle, |ui| {
                                button(ui, toggle_icon, toggle_label, ButtonStyle::Primary)
                            })
                            .inner
                            .clicked()
                        {
                            self.toggle_server();
                        }
                        let refresh = ui
                            .add_enabled_ui(running && idle, |ui| {
                                button(ui, Icon::Refresh, "Refresh", ButtonStyle::Secondary)
                            })
                            .inner;
                        if refresh
                            .on_hover_text(lang.text(
                                "Khởi động lại máy chủ và hủy các mã QR hiện tại.",
                                "Restart the server and invalidate existing QR codes.",
                            ))
                            .on_disabled_hover_text(lang.text(
                                "Refresh dùng khi máy chủ đang chạy.",
                                "Refresh is available while the server is running.",
                            ))
                            .clicked()
                        {
                            self.stop_server(AfterStop::Restart);
                        }
                        ui.add_sized(
                            [210.0, 35.0],
                            egui::Label::new(
                                RichText::new(self.speed.text())
                                    .monospace()
                                    .size(13.0)
                                    .color(palette.muted),
                            )
                            .extend(),
                        )
                        .on_hover_text(lang.text(
                            "↑ Máy chủ gửi · ↓ Máy chủ nhận · Tốc độ theo byte mỗi giây",
                            "↑ Sent by server · ↓ Received by server · Bytes per second",
                        ));
                        if self.dirty
                            && button(
                                ui,
                                Icon::Save,
                                lang.text("Lưu cấu hình", "Save settings"),
                                ButtonStyle::Secondary,
                            )
                            .clicked()
                        {
                            self.save();
                        }
                    },
                );
            };
            if ui.available_width() < 620.0 {
                server_status(ui);
                ui.add_space(6.0);
                ui.horizontal(controls);
            } else {
                ui.horizontal(|ui| {
                    server_status(ui);
                    controls(ui);
                });
            }
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll_server();
        self.poll_cloudflare();
        self.poll_local_outgoing();
        #[cfg(windows)]
        self.sync_tray();
        if let Some(server) = &self.server {
            server.transfers.prune();
            self.speed.sample(server);
            ctx.request_repaint_after(if self.after_stop.is_some() {
                Duration::from_millis(50)
            } else {
                Duration::from_millis(350)
            });
        }
        self.cloudflare_settings(ctx);
        let palette = Palette::for_context(ctx);
        self.sidebar(ctx, palette);
        if let Some((ok, message)) = &self.notice {
            egui::TopBottomPanel::bottom("notice")
                .frame(
                    Frame::new()
                        .fill(palette.canvas)
                        .inner_margin(Margin::symmetric(24, 10)),
                )
                .show(ctx, |ui| {
                    ui.label(RichText::new(message).color(if *ok {
                        palette.success
                    } else {
                        palette.error
                    }));
                });
        }
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(palette.canvas)
                    .inner_margin(Margin::symmetric(24, 21)),
            )
            .show(ctx, |ui| {
                heading(
                    ui,
                    self.page.icon(),
                    self.page.title(self.config.language),
                    27.0,
                );
                ui.label(
                    RichText::new(self.page.description(self.config.language)).color(palette.muted),
                );
                ui.add_space(6.0);
                self.server_controls(ui, palette);
                ui.add_space(5.0);
                egui::ScrollArea::vertical()
                    .id_salt(self.page)
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.page {
                        Page::Server => self.server_page(ui),
                        Page::Transfer => self.transfer_page(ui),
                        Page::Shares => self.shares_page(ui),
                        Page::Screen => self.screen_page(ui),
                        Page::Logs => self.logs_page(ui),
                        Page::Settings => self.settings_page(ui),
                        Page::About => self.about_page(ui),
                    });
            });
        self.local_devices_dialog(ctx);
    }
}

fn share_action(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    compact: bool,
    style: ButtonStyle,
) -> egui::Response {
    if !compact {
        return button(ui, icon, label, style);
    }
    let response = button(ui, icon, "", style);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    response.on_hover_text(label)
}

fn index_description(progress: &IndexProgress, lang: Language) -> String {
    let (label, count) = match progress {
        IndexProgress::Idle => return lang.text("Chưa có chỉ mục", "No index").to_owned(),
        IndexProgress::Failed(error) => {
            return format!(
                "{} · {error}",
                lang.text("Lỗi lập chỉ mục", "Indexing failed")
            );
        }
        IndexProgress::Working { count, paused } => (
            if *paused {
                lang.text("Tạm dừng lập chỉ mục", "Indexing paused")
            } else {
                lang.text("Đang lập chỉ mục", "Indexing")
            },
            count,
        ),
        IndexProgress::Ready {
            count,
            cache_failed,
        } => (
            if *cache_failed {
                lang.text("Chỉ mục sẵn sàng trong bộ nhớ", "Index ready in memory")
            } else {
                lang.text("Chỉ mục sẵn sàng", "Index ready")
            },
            count,
        ),
    };
    format!(
        "{label} · {} {} · {} {}",
        count.files,
        lang.text("tệp", "files"),
        count.folders,
        lang.text("thư mục", "folders")
    )
}

fn qr_texture(
    ctx: &Context,
    name: &str,
    url: &str,
) -> Result<egui::TextureHandle, qrcode::types::QrError> {
    let qr = qrcode::QrCode::new(url.as_bytes())?;
    let width = qr.width() + 8;
    let mut image = egui::ColorImage::filled([width, width], Color32::WHITE);
    for y in 0..qr.width() {
        for x in 0..qr.width() {
            if qr[(x, y)] == qrcode::Color::Dark {
                image.pixels[(y + 4) * width + x + 4] = Color32::BLACK;
            }
        }
    }
    Ok(ctx.load_texture(name, image, egui::TextureOptions::NEAREST))
}

#[cfg(not(windows))]
impl App {
    fn screen_page(&self, ui: &mut Ui) {
        ui.label(self.config.language.text(
            "Tính năng Màn hình phụ có trên Windows.",
            "Second screen capture is available on Windows.",
        ));
    }
}

fn control_row(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), CONTROL_HEIGHT),
        Layout::left_to_right(Align::Center).with_main_wrap(true),
        contents,
    );
}

fn input_line(text: &mut String, width: f32) -> TextEdit<'_> {
    TextEdit::singleline(text)
        .desired_width(width)
        .min_size(Vec2::new(0.0, CONTROL_HEIGHT))
        .vertical_align(Align::Center)
}

fn share_kind_label(kind: ShareKind) -> &'static str {
    match kind {
        ShareKind::Media => "Media",
        ShareKind::Document => "Document",
        ShareKind::Sync => "Sync",
    }
}

fn share_kind(ui: &mut Ui, id: impl std::hash::Hash, value: &mut ShareKind) -> bool {
    let mut changed = false;
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = CONTROL_HEIGHT;
        egui::ComboBox::from_id_salt(id)
            .width(100.0)
            .selected_text(share_kind_label(*value))
            .show_ui(ui, |ui| {
                for kind in [ShareKind::Media, ShareKind::Document, ShareKind::Sync] {
                    changed |= ui
                        .selectable_value(value, kind, share_kind_label(kind))
                        .pointer()
                        .changed();
                }
            })
            .response
            .pointer();
    });
    changed
}

fn aligned_checkbox(ui: &mut Ui, value: &mut bool, label: &str) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = CONTROL_HEIGHT;
        ui.checkbox(value, label).pointer()
    })
    .inner
}

trait PointerCursor {
    fn pointer(self) -> Self;
}

impl PointerCursor for egui::Response {
    fn pointer(self) -> Self {
        self.on_hover_cursor(CursorIcon::PointingHand)
    }
}
