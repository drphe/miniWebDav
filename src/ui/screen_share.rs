use super::*;
use crate::screen::{Feed, Frame as VideoFrame, Invitation, Scope, windows as capture};
use std::sync::Arc;

const VIRTUAL_DISPLAY_DRIVER: &str =
    "https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/latest";

pub(super) struct Panel {
    windows: bool,
    loaded: bool,
    choices: Vec<capture::Choice>,
    source: Option<capture::Source>,
    scope: Scope,
    sound: bool,
    active: Option<ActiveShare>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            windows: false,
            loaded: false,
            choices: Vec::new(),
            source: None,
            scope: Scope::Lan,
            sound: false,
            active: None,
        }
    }
}

struct ActiveShare {
    feed: Arc<Feed>,
    invitation: Invitation,
    url: String,
    qr: egui::TextureHandle,
    preview: Option<egui::TextureHandle>,
    last_frame: Option<Arc<VideoFrame>>,
}

impl ActiveShare {
    fn link(
        ctx: &Context,
        base: &str,
        invitation: &Invitation,
    ) -> Result<(String, egui::TextureHandle)> {
        let url = format!("{}{}", base.trim_end_matches('/'), invitation.path());
        let qr = qr_texture(ctx, "screen-qr", &url)?;
        Ok((url, qr))
    }

    fn preview(&mut self, ui: &mut Ui, lang: Language) {
        let latest = self.feed.video.borrow().clone();
        if let Some(latest) = latest {
            if self
                .last_frame
                .as_ref()
                .is_none_or(|previous| !Arc::ptr_eq(previous, &latest))
            {
                let pixels = egui::ColorImage::from_rgb(latest.size, &latest.rgb);
                if let Some(texture) = &mut self.preview {
                    texture.set(pixels, egui::TextureOptions::LINEAR);
                } else {
                    self.preview = Some(ui.ctx().load_texture(
                        "screen-preview",
                        pixels,
                        egui::TextureOptions::LINEAR,
                    ));
                }
                self.last_frame = Some(latest);
            }
        } else {
            self.preview = None;
            self.last_frame = None;
        }
        draw_preview(ui, lang, self.preview.as_ref(), *self.feed.cursor.borrow());
    }
}

impl Panel {
    fn refresh(&mut self) {
        self.loaded = true;
        self.choices = capture::sources(self.windows);
        if !self
            .choices
            .iter()
            .any(|choice| Some(choice.source) == self.source)
        {
            self.source = self
                .choices
                .iter()
                .find(|choice| !choice.primary)
                .or(self.choices.first())
                .map(|choice| choice.source);
        }
    }

    fn choose_kind(&mut self, ui: &mut Ui, lang: Language) {
        for (windows, icon, name) in [
            (false, Icon::Monitor, lang.text("Màn hình", "Display")),
            (true, Icon::File, lang.text("Chương trình", "App window")),
        ] {
            if button(
                ui,
                icon,
                name,
                ButtonStyle::Choice {
                    selected: self.windows == windows,
                },
            )
            .clicked()
                && self.windows != windows
            {
                self.windows = windows;
                self.refresh();
            }
        }
    }

    fn choose_source(&mut self, ui: &mut Ui, lang: Language) {
        let label = self
            .choices
            .iter()
            .find(|choice| Some(choice.source) == self.source)
            .map(|choice| choice.name.as_str())
            .unwrap_or_else(|| lang.text("Không tìm thấy nguồn", "No source found"));
        let width = 340.0_f32.min(ui.available_width());
        ui.allocate_ui_with_layout(
            Vec2::new(width, CONTROL_HEIGHT),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_max_width(width - 2.0 * ui.spacing().button_padding.x);
                ui.spacing_mut().interact_size.y = CONTROL_HEIGHT;
                egui::ComboBox::from_id_salt("screen-source")
                    .width(width)
                    .height(470.0)
                    .truncate()
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for choice in &self.choices {
                            let name = if choice.primary {
                                format!("{} · {}", choice.name, lang.text("Chính", "Primary"))
                            } else {
                                choice.name.clone()
                            };
                            if ui
                                .add_sized(
                                    [ui.available_width(), 30.0],
                                    egui::Button::selectable(
                                        self.source == Some(choice.source),
                                        name.as_str(),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(name)
                                .pointer()
                                .clicked()
                            {
                                self.source = Some(choice.source);
                            }
                        }
                    })
                    .response
                    .on_hover_text(label)
                    .pointer();
            },
        );
        if button(
            ui,
            Icon::Refresh,
            lang.text("Quét lại", "Scan again"),
            ButtonStyle::Secondary,
        )
        .clicked()
        {
            self.refresh();
        }
    }
}

fn draw_preview(
    ui: &mut Ui,
    lang: Language,
    texture: Option<&egui::TextureHandle>,
    cursor: Option<[u16; 2]>,
) {
    let colors = Palette::get(ui);
    ui.label(title(lang.text("Xem trước", "Preview"), 14.0));
    Frame::new()
        .fill(colors.field)
        .stroke(egui::Stroke::new(1.0_f32, colors.line))
        .corner_radius(5.0)
        .show(ui, |ui| {
            let width = ui.available_width();
            let height = (width * 9.0 / 16.0).clamp(115.0, 233.0);
            ui.allocate_ui_with_layout(
                Vec2::new(width, height),
                Layout::centered_and_justified(egui::Direction::TopDown),
                |ui| {
                    if let Some(texture) = texture {
                        let size = texture.size_vec2();
                        let factor = (width / size.x).min(height / size.y);
                        let image = ui.image((texture.id(), size * factor));
                        if let Some([x, y]) = cursor {
                            let rect = image.rect;
                            let point = rect.min
                                + Vec2::new(
                                    rect.width() * f32::from(x),
                                    rect.height() * f32::from(y),
                                ) / 65535.0;
                            ui.painter()
                                .with_clip_rect(rect)
                                .add(egui::Shape::convex_polygon(
                                    vec![
                                        point,
                                        point + Vec2::new(10.0, 10.0),
                                        point + Vec2::new(1.0, 13.0),
                                    ],
                                    Color32::WHITE,
                                    egui::Stroke::new(1.0_f32, Color32::BLACK),
                                ));
                        }
                    } else {
                        ui.label(
                            RichText::new(lang.text("Đang chờ hình ảnh", "Waiting for video"))
                                .color(colors.muted),
                        );
                    }
                },
            );
        });
}

impl App {
    fn screen_base(&self, scope: Scope) -> Result<String> {
        let lang = self.config.language;
        anyhow::ensure!(
            self.server.is_some() && self.after_stop.is_none(),
            "{}",
            lang.text(
                "Khởi động máy chủ để chia sẻ.",
                "Start the server to share your screen."
            )
        );
        match scope {
            Scope::Lan => {
                anyhow::ensure!(
                    self.config.lan,
                    "{}",
                    lang.text(
                        "Bật truy cập mạng LAN trong Kết nối.",
                        "Enable LAN access in Connection."
                    )
                );
                let ip = self.server.as_ref().unwrap().lan_ipv4()?;
                Ok(self.url(&ip.to_string()))
            }
            Scope::Internet => match &self.tunnel_status {
                TunnelStatus::Ready(connection) => Ok(connection.url.clone()),
                _ => anyhow::bail!(
                    "{}",
                    lang.text(
                        "Bật chia sẻ từ xa và chờ Cloudflare kết nối.",
                        "Enable remote sharing and wait for Cloudflare to connect."
                    )
                ),
            },
        }
    }

    fn start_screen(&mut self, ctx: &Context) -> Result<()> {
        let panel = &self.screen_share;
        let base = self.screen_base(panel.scope)?;
        let source = panel.source.context("No capture source selected")?;
        let shares = &self.server.as_ref().unwrap().screens;
        let (feed, invitation) = shares.start(panel.scope, panel.sound)?;
        let started = ActiveShare::link(ctx, &base, &invitation).and_then(|(url, qr)| {
            capture::start(feed.clone(), source, panel.sound)?;
            Ok(ActiveShare {
                feed,
                invitation,
                url,
                qr,
                preview: None,
                last_frame: None,
            })
        });
        if started.is_err() {
            shares.stop(None);
        }
        self.screen_share.active = Some(started?);
        Ok(())
    }

    fn renew_screen_qr(&mut self, ctx: &Context) -> Result<()> {
        let base = self.screen_base(self.screen_share.scope)?;
        let invitation = self.server.as_ref().unwrap().screens.renew()?;
        let (url, qr) = ActiveShare::link(ctx, &base, &invitation)?;
        let active = self.screen_share.active.as_mut().unwrap();
        (active.invitation, active.url, active.qr) = (invitation, url, qr);
        Ok(())
    }

    pub(super) fn screen_page(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        let colors = Palette::get(ui);
        if !self.screen_share.loaded {
            self.screen_share.refresh();
        }
        if self
            .screen_share
            .active
            .as_ref()
            .is_some_and(|share| share.feed.stopped())
        {
            let share = self.screen_share.active.take().unwrap();
            if let Some(error) = share.feed.video_error.lock().unwrap().take() {
                self.report(anyhow::anyhow!("{error}").context(
                    lang.text("Không lấy được hình ảnh màn hình", "Screen capture failed"),
                ));
            }
        }
        let is_live = self.screen_share.active.is_some();
        let mut start = false;
        let mut stop = false;
        card(ui, |ui| {
            ui.add_enabled_ui(!is_live, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (scope, name) in [
                        (Scope::Lan, lang.text("Mạng LAN", "Local network")),
                        (Scope::Internet, "Internet"),
                    ] {
                        if button(
                            ui,
                            Icon::Link,
                            name,
                            ButtonStyle::Choice {
                                selected: self.screen_share.scope == scope,
                            },
                        )
                        .clicked()
                        {
                            self.screen_share.scope = scope;
                        }
                    }
                    ui.separator();
                    self.screen_share.choose_kind(ui, lang);
                });
            });
            let address = self.screen_base(self.screen_share.scope);
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(!is_live, |ui| self.screen_share.choose_source(ui, lang));
                if is_live {
                    stop = button(
                        ui,
                        Icon::Stop,
                        lang.text("Dừng chia sẻ", "Stop sharing"),
                        ButtonStyle::Primary,
                    )
                    .clicked();
                } else {
                    start = ui
                        .add_enabled_ui(
                            self.screen_share.source.is_some() && address.is_ok(),
                            |ui| {
                                button(
                                    ui,
                                    Icon::Play,
                                    lang.text("Bắt đầu chia sẻ", "Start sharing"),
                                    ButtonStyle::Primary,
                                )
                            },
                        )
                        .inner
                        .clicked();
                }
            });
            if !is_live && let Err(error) = address {
                ui.label(RichText::new(error.to_string()).color(colors.muted));
            }
        });
        if start && let Err(error) = self.start_screen(ui.ctx()) {
            self.report(error);
        }
        if stop {
            if let Some(server) = &self.server {
                server.screens.stop(None);
            }
            self.screen_share.active = None;
        }

        ui.add_space(8.0);
        let mut copy = None;
        let mut renew = false;
        card(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(195.0, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.label(title(lang.text("Quét mã để xem", "Scan to view"), 14.0));
                        if let Some(share) = &self.screen_share.active {
                            ui.ctx().request_repaint_after(Duration::from_millis(85));
                            let remaining = share
                                .invitation
                                .expires
                                .saturating_duration_since(Instant::now())
                                .as_secs();
                            if Instant::now() < share.invitation.expires {
                                let unit = (174.0 / share.qr.size()[0] as f32).floor().max(1.0);
                                ui.image((
                                    share.qr.id(),
                                    Vec2::splat(unit * share.qr.size()[0] as f32),
                                ));
                                ui.label(format!(
                                    "{} {:02}:{:02}",
                                    lang.text("Hết hạn sau", "Expires in"),
                                    remaining / 60,
                                    remaining % 60
                                ));
                                ui.add_enabled_ui(false, |ui| {
                                    ui.checkbox(
                                        &mut self.screen_share.sound,
                                        lang.text("Chia sẻ cả âm thanh", "Include system audio"),
                                    );
                                });
                                if button(
                                    ui,
                                    Icon::Copy,
                                    lang.text("Sao chép link", "Copy link"),
                                    ButtonStyle::Secondary,
                                )
                                .clicked()
                                {
                                    copy = Some(share.url.clone());
                                }
                            } else {
                                ui.label(lang.text("Mã QR đã hết hạn.", "The QR code expired."));
                            }
                            renew = button(
                                ui,
                                Icon::Refresh,
                                lang.text("Tạo mã mới", "New QR code"),
                                ButtonStyle::Secondary,
                            )
                            .clicked();
                            ui.label(format!(
                                "{} {}",
                                lang.text("Đang xem", "Viewers"),
                                share.feed.viewer_count()
                            ));
                        } else {
                            ui.label(
                                RichText::new(lang.text(
                                    "Mã QR có hiệu lực 10 phút.",
                                    "The QR code lasts 10 minutes.",
                                ))
                                .color(colors.muted),
                            );
                            ui.checkbox(
                                &mut self.screen_share.sound,
                                lang.text("Chia sẻ cả âm thanh", "Include system audio"),
                            )
                            .pointer()
                            .on_hover_text(lang.text(
                                "Phát âm thanh từ thiết bị phát mặc định của Windows.",
                                "Share the sound from the default Windows playback device.",
                            ));
                        }
                    },
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        if let Some(share) = &mut self.screen_share.active {
                            share.preview(ui, lang);
                            if let Some(error) = &*share.feed.audio_error.lock().unwrap() {
                                ui.colored_label(
                                    colors.error,
                                    format!(
                                        "{} · {error}",
                                        lang.text(
                                            "Âm thanh chưa hoạt động",
                                            "Audio is unavailable"
                                        )
                                    ),
                                );
                            }
                        } else {
                            draw_preview(ui, lang, None, None);
                        }
                    },
                );
            });
        });
        if let Some(url) = copy {
            self.copy_address(url, lang.text("Đã sao chép URL.", "URL copied."));
        }
        if renew && let Err(error) = self.renew_screen_qr(ui.ctx()) {
            self.report(error);
        }

        ui.add_space(8.0);
        card(ui, |ui| {
            heading(
                ui,
                Icon::Monitor,
                lang.text("Mở rộng màn hình Windows", "Extend the Windows desktop"),
                15.0,
            );
            ui.label(lang.text("Chọn chế độ Mở rộng trong Windows, sau đó chọn màn hình thứ hai tại đây. Nếu thiếu màn hình thứ hai, dùng driver màn hình ảo hoặc đầu giả lập HDMI.", "Select Extend in Windows and choose the second display here. Use a virtual display driver or an HDMI dummy plug if a second display is missing."));
            ui.horizontal_wrapped(|ui| {
                if button(
                    ui,
                    Icon::Settings,
                    lang.text("Cài đặt màn hình Windows", "Windows display settings"),
                    ButtonStyle::Secondary,
                )
                .clicked()
                    && let Err(error) = capture::open_display_settings()
                {
                    self.report(error);
                }
                if button(
                    ui,
                    Icon::ExternalLink,
                    lang.text("Driver màn hình ảo", "Virtual display driver"),
                    ButtonStyle::Secondary,
                )
                .clicked()
                    && let Err(error) = webbrowser::open(VIRTUAL_DISPLAY_DRIVER)
                {
                    self.report(error.into());
                }
            });
        });
    }
}
