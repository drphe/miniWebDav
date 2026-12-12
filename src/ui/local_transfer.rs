use super::*;

impl App {
    pub(super) fn ensure_local_send(&mut self) {
        if self.local_attempted {
            return;
        }
        self.local_attempted = true;
        let name = self
            .config
            .local_name
            .trim()
            .trim_end_matches('.')
            .trim_end_matches(".local");
        let alias = if name.is_empty() {
            crate::APP_NAME.to_owned()
        } else {
            format!("{} · {}", crate::APP_NAME, name)
        };
        #[cfg(windows)]
        let received = Some(self.received_sender.clone());
        #[cfg(not(windows))]
        let received = None;
        let started = crate::config::data_dir().and_then(|directory| {
            LocalSend::start(
                &self.runtime,
                &directory.join("localsend"),
                alias,
                self.log.clone(),
                received,
            )
        });
        match started {
            Ok(service) => {
                service.set_remembered_devices(&self.config.local_send_devices);
                if self.config.transfer_dir.is_dir() {
                    if let Err(error) =
                        service.set_destination(&self.config.transfer_dir, self.config.language)
                    {
                        self.log.add(format_args!("LocalSend · {error:#}"));
                    }
                }
                self.local_send = Some(service);
            }
            Err(error) => self.log.add(format_args!("LocalSend · {error:#}")),
        }
    }

    pub(super) fn poll_local_outgoing(&mut self) {
        if self
            .local_outgoing
            .as_ref()
            .is_none_or(|task| !task.is_finished())
        {
            return;
        }
        let task = self.local_outgoing.take().unwrap();
        let lang = self.config.language;
        match self.runtime.block_on(task) {
            Ok(Ok(count)) => {
                let message = if count == 0 {
                    lang.text(
                        "Thiết bị đã phản hồi, chưa có tệp được tải lên.",
                        "The device responded and no files were uploaded.",
                    )
                    .into()
                } else if lang == Language::Vietnamese {
                    format!("Đã gửi {count} tệp qua LocalSend.")
                } else {
                    format!("Sent {count} files via LocalSend.")
                };
                self.notice = Some((true, message));
            }
            Ok(Err(error)) => self.report(error),
            Err(error) => self.report(error.into()),
        }
    }

    pub(super) fn poll_local_send(&mut self, ctx: &Context) {
        ctx.request_repaint_after(Duration::from_millis(400));
        if self
            .local_send
            .as_ref()
            .is_some_and(LocalSend::listener_finished)
        {
            self.local_send = None;
        }
        if self.local_send.is_none() && self.local_outgoing.is_none() && self.local_target.is_some()
        {
            self.choose_local_target(None, ctx);
        }
        if self
            .local_lookup
            .as_ref()
            .is_some_and(|task| task.is_finished())
        {
            let task = self.local_lookup.take().unwrap();
            match self.runtime.block_on(task) {
                Ok(Ok(peer)) => self.choose_local_target(Some(peer), ctx),
                Ok(Err(error)) => {
                    let message = self.config.language.text(
                        "Không tìm thấy thiết bị ở địa chỉ đã nhập.",
                        "No LocalSend device answered at that address.",
                    );
                    self.local_lookup_error = Some(message.into());
                    self.log.add(format_args!("LocalSend · {error:#}"));
                }
                Err(error) => self.local_lookup_error = Some(error.to_string()),
            }
        }
    }

    fn choose_local_target(&mut self, peer: Option<Peer>, ctx: &Context) {
        self.local_target = peer;
        self.local_pin.clear();
        self.close_local_devices();
        self.ensure_transfer_qr(ctx);
    }

    fn close_local_devices(&mut self) {
        self.local_dialog = false;
        self.local_address_edit = None;
        self.local_lookup_error = None;
        if let Some(task) = self.local_lookup.take() {
            task.abort();
        }
    }

    pub(super) fn scan_local_devices(&mut self) {
        if self.local_send.is_none() {
            self.local_attempted = false;
            self.ensure_local_send();
        }
        if let Some(local) = &self.local_send {
            local.refresh();
        }
    }

    pub(super) fn local_devices_dialog(&mut self, ctx: &Context) {
        if !self.local_dialog {
            return;
        }
        if self.page != Page::Transfer
            || self.transfer_mode != TransferMode::Send
            || ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.close_local_devices();
            return;
        }

        let lang = self.config.language;
        let mut open = true;
        let mut choice = None;
        let frame = Frame::window(&ctx.style()).inner_margin(Margin::symmetric(20, 16));
        egui::Window::new("LocalSend")
            .open(&mut open)
            .title_bar(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .collapsible(false)
            .resizable(false)
            .min_width(365.0)
            .frame(frame)
            .show(ctx, |ui| {
                popup_header(ui, "LocalSend", lang.text("Đóng", "Close"));
                ui.horizontal_wrapped(|ui| {
                    if button(
                        ui,
                        Icon::Refresh,
                        lang.text("Quét lại", "Scan again"),
                        ButtonStyle::Secondary,
                    )
                    .clicked()
                    {
                        self.scan_local_devices();
                    }
                    if self.local_send.is_some()
                        && button(
                            ui,
                            Icon::Plus,
                            lang.text("Nhập IP", "Enter IP"),
                            ButtonStyle::Choice {
                                selected: self.local_address_edit.is_some(),
                            },
                        )
                        .clicked()
                    {
                        if self.local_address_edit.is_some() {
                            self.local_address_edit = None;
                            self.local_lookup_error = None;
                            if let Some(task) = self.local_lookup.take() {
                                task.abort();
                            }
                        } else {
                            self.local_address_edit = Some(String::new());
                        }
                    }
                });
                self.local_address_form(ui);
                ui.separator();

                let peers = self
                    .local_send
                    .as_ref()
                    .map(LocalSend::peers)
                    .unwrap_or_default();
                if peers.is_empty() {
                    ui.label(if self.local_send.is_some() {
                        lang.text(
                            "Chưa tìm thấy thiết bị LocalSend.",
                            "No LocalSend devices found.",
                        )
                    } else {
                        lang.text("LocalSend chưa hoạt động.", "LocalSend is unavailable.")
                    });
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(168.0)
                        .show(ui, |ui| {
                            for peer in peers {
                                let selected = self
                                    .local_target
                                    .as_ref()
                                    .is_some_and(|other| peer.same_device(other));
                                let label = format!("{} · {}", peer.info.alias, peer.addr.ip());
                                if ui
                                    .add_sized(
                                        [ui.available_width(), CONTROL_HEIGHT],
                                        egui::Button::selectable(selected, &label).truncate(),
                                    )
                                    .pointer()
                                    .on_hover_text(&label)
                                    .clicked()
                                {
                                    choice = Some(Some(peer));
                                }
                            }
                        });
                }
                ui.separator();
                if button(
                    ui,
                    Icon::Qr,
                    lang.text("Dùng mã QR", "Use QR code"),
                    ButtonStyle::Secondary,
                )
                .clicked()
                {
                    choice = Some(None);
                }
            });
        if let Some(peer) = choice {
            self.choose_local_target(peer, ctx);
        } else if !open {
            self.close_local_devices();
        }
    }

    fn local_address_form(&mut self, ui: &mut Ui) {
        let Some(address) = &mut self.local_address_edit else {
            return;
        };
        let lang = self.config.language;
        let mut submit = false;
        ui.add_enabled_ui(self.local_lookup.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                let field = ui.add(input_line(address, 166.0).hint_text("192.168.1.20:53317"));
                submit = button(
                    ui,
                    Icon::Link,
                    lang.text("Tìm thiết bị", "Find device"),
                    ButtonStyle::Secondary,
                )
                .clicked()
                    || (field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            });
        });
        if self.local_lookup.is_some() {
            ui.spinner();
        } else if submit {
            self.local_lookup_error = None;
            use std::net::{Ipv4Addr, SocketAddr};
            let raw = address.trim();
            let endpoint = raw
                .parse::<Ipv4Addr>()
                .map(|ip| SocketAddr::new(ip.into(), crate::transfer::localsend::PORT))
                .or_else(|_| raw.parse::<SocketAddr>());
            match (endpoint, &self.local_send) {
                (Ok(endpoint), Some(local)) if endpoint.is_ipv4() => {
                    self.local_lookup = Some(local.find(&self.runtime, endpoint));
                }
                _ => {
                    self.local_lookup_error = Some(
                        lang.text(
                            "Nhập địa chỉ IPv4 của thiết bị.",
                            "Enter the device’s IPv4 address.",
                        )
                        .into(),
                    )
                }
            }
        }
        if let Some(error) = &self.local_lookup_error {
            ui.colored_label(Palette::get(ui).error, error);
        }
    }

    pub(super) fn local_send_panel(&mut self, ui: &mut Ui, peer: Peer) {
        let lang = self.config.language;
        ui.separator();
        ui.label(format!(
            "LocalSend · {} · {}",
            peer.info.alias,
            peer.addr.ip()
        ));
        if self.local_outgoing.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(lang.text(
                    "Đang chờ thiết bị xác nhận hoặc đang gửi…",
                    "Waiting for the device or sending…",
                ));
            });
            return;
        }
        if self.local_send.is_none() {
            self.local_send_unavailable(ui);
            return;
        }
        ui.horizontal(|ui| {
            ui.label(lang.text("Mã PIN (nếu thiết bị yêu cầu)", "PIN (if required)"));
            ui.add(
                input_line(&mut self.local_pin, 88.0)
                    .password(true)
                    .char_limit(12),
            );
        });
        if let Some(paths) = transfer_drop_zone(ui, lang, false, true) {
            let local = self.local_send.as_ref().unwrap();
            self.local_outgoing = Some(local.send(
                &self.runtime,
                peer,
                paths,
                self.local_pin.trim().to_owned(),
                lang,
            ));
        }
    }

    pub(super) fn local_receive_offer(&mut self, ui: &mut Ui) {
        let Some(offer) = self.local_send.as_ref().and_then(LocalSend::pending) else {
            self.local_remember_offer = None;
            return;
        };
        let lang = self.config.language;
        ui.separator();
        let size = crate::library::format_size(offer.bytes);
        let summary = if lang == Language::Vietnamese {
            format!(
                "{} ({}) muốn gửi {} tệp · {size}",
                offer.alias, offer.ip, offer.count
            )
        } else {
            format!(
                "{} ({}) wants to send {} files · {size}",
                offer.alias, offer.ip, offer.count
            )
        };
        heading(ui, Icon::Download, &summary, 16.0);
        for name in &offer.names {
            ui.label(name);
        }
        if offer.count > offer.names.len() {
            ui.label("…");
        }
        if self
            .local_remember_offer
            .as_ref()
            .is_none_or(|(id, _)| *id != offer.id)
        {
            self.local_remember_offer = Some((offer.id.clone(), false));
        }
        let remember = &mut self.local_remember_offer.as_mut().unwrap().1;
        let decision = ui
            .horizontal_wrapped(|ui| {
                let allow = button(
                    ui,
                    Icon::Download,
                    lang.text("Chấp nhận", "Accept"),
                    ButtonStyle::Primary,
                )
                .clicked();
                let decline = button(
                    ui,
                    Icon::File,
                    lang.text("Từ chối", "Decline"),
                    ButtonStyle::Secondary,
                )
                .clicked();
                ui.add_enabled_ui(offer.can_remember, |ui| {
                    aligned_checkbox(ui, remember, lang.text("Nhớ thiết bị", "Remember device"))
                })
                .inner
                .on_disabled_hover_text(lang.text(
                    "Thiết bị này chưa xác minh được danh tính qua chứng chỉ LocalSend.",
                    "This device did not verify its identity with a LocalSend certificate.",
                ));
                if allow || decline { Some(allow) } else { None }
            })
            .inner;
        if let Some(allow) = decision {
            let remembered = self
                .local_send
                .as_ref()
                .unwrap()
                .decide(&offer.id, allow, *remember);
            self.local_remember_offer = None;
            if let Some((fingerprint, alias)) = remembered {
                let mut devices = self.config.local_send_devices.clone();
                devices.insert(fingerprint, alias);
                self.save_remembered_devices(devices);
            }
        }
        ui.separator();
    }

    fn save_remembered_devices(&mut self, devices: std::collections::BTreeMap<String, String>) {
        let previous = std::mem::replace(&mut self.config.local_send_devices, devices);
        if self.save() {
            if let Some(local) = &self.local_send {
                local.set_remembered_devices(&self.config.local_send_devices);
            }
        } else {
            self.config.local_send_devices = previous;
        }
    }

    pub(super) fn remembered_devices_settings(&mut self, ui: &mut Ui) {
        if self.config.local_send_devices.is_empty() {
            return;
        }
        let lang = self.config.language;
        ui.add_space(5.0);
        card(ui, |ui| {
            heading(
                ui,
                Icon::Link,
                lang.text("Thiết bị LocalSend đã nhớ", "Remembered LocalSend devices"),
                17.0,
            );
            let mut forget = None;
            for (fingerprint, alias) in &self.config.local_send_devices {
                ui.push_id(fingerprint, |ui| {
                    control_row(ui, |ui| {
                        ui.label(if alias.trim().is_empty() {
                            lang.text("Thiết bị LocalSend", "LocalSend device")
                        } else {
                            alias
                        });
                        if button(
                            ui,
                            Icon::Close,
                            lang.text("Quên thiết bị", "Forget device"),
                            ButtonStyle::Secondary,
                        )
                        .clicked()
                        {
                            forget = Some(fingerprint.clone());
                        }
                    });
                });
            }
            if let Some(fingerprint) = forget {
                let mut devices = self.config.local_send_devices.clone();
                devices.remove(&fingerprint);
                self.save_remembered_devices(devices);
            }
        });
    }

    pub(super) fn local_receive_panel(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        ui.separator();
        if let Some(local) = &self.local_send {
            ui.label(lang.text(
                "Thiết bị cùng mạng có thể thấy TranferIt trong LocalSend.",
                "Devices on the same network can discover TranferIt in LocalSend.",
            ));
            let addresses = local.addresses();
            if !addresses.is_empty() {
                let details = addresses
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("  ·  ");
                ui.label(
                    RichText::new(format!("LocalSend  {details}")).color(Palette::get(ui).muted),
                );
            }
            self.transfer_destination(ui);
        } else {
            self.local_send_unavailable(ui);
        }
    }

    fn local_send_unavailable(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.text(
                "LocalSend chưa hoạt động. Xem Nhật ký để biết chi tiết.",
                "LocalSend is unavailable. See the activity log.",
            ));
            if button(
                ui,
                Icon::Link,
                lang.text("Thử lại", "Retry"),
                ButtonStyle::Secondary,
            )
            .clicked()
            {
                self.local_attempted = false;
            }
        });
    }

    pub(super) fn transfer_destination(&mut self, ui: &mut Ui) {
        let lang = self.config.language;
        if button(
            ui,
            Icon::Folder,
            lang.text("Chọn thư mục lưu", "Choose destination"),
            ButtonStyle::Secondary,
        )
        .clicked()
        {
            let mut dialog = rfd::FileDialog::new();
            if self.config.transfer_dir.is_dir() {
                dialog = dialog.set_directory(&self.config.transfer_dir);
            }
            if let Some(path) = dialog.pick_folder() {
                if let (Some(server), Some(qr)) = (&self.server, self.transfer_qr.as_ref()) {
                    if server.transfers.snapshot(&qr.ticket).is_some()
                        && let Err(error) =
                            server.transfers.set_destination(&qr.ticket, &path, lang)
                    {
                        self.report(error);
                        return;
                    }
                }
                if let Some(local) = &self.local_send {
                    if let Err(error) = local.set_destination(&path, lang) {
                        self.report(error);
                        return;
                    }
                }
                self.config.transfer_dir = path;
                self.dirty = true;
                self.save();
            }
        }
        if self.config.transfer_dir.is_dir() {
            ui.label(self.config.transfer_dir.display().to_string());
        } else {
            ui.label(lang.text(
                "Chọn nơi lưu để bắt đầu nhận tệp.",
                "Choose a folder to receive files.",
            ));
        }
    }
}

pub(super) fn transfer_drop_zone(
    ui: &mut Ui,
    lang: Language,
    folder: bool,
    show_folder_picker: bool,
) -> Option<Vec<PathBuf>> {
    let palette = Palette::get(ui);
    let dropped: Vec<_> = ui.input(|input| {
        input
            .raw
            .dropped_files
            .iter()
            .filter_map(|file| file.path.clone())
            .collect()
    });
    if !dropped.is_empty() {
        return Some(dropped);
    }
    let dragging = ui.input(|input| !input.raw.hovered_files.is_empty());
    let text = lang.text(
        "Kéo thả tệp hoặc thư mục vào đây",
        "Drop files or folders here",
    );
    let pick = if folder {
        lang.text("Bấm để chọn thư mục", "Click to choose a folder")
    } else {
        lang.text("Bấm để chọn tệp", "Click to choose files")
    };
    let response = ui
        .add_sized(
            [ui.available_width(), 93.0],
            egui::Button::new(RichText::new(format!("{text}\n{pick}")).size(14.0))
                .fill(if dragging {
                    palette.tint
                } else {
                    palette.field
                })
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    if dragging {
                        palette.accent
                    } else {
                        palette.line
                    },
                )),
        )
        .pointer();
    if response.clicked() {
        return if folder {
            rfd::FileDialog::new().pick_folder().map(|path| vec![path])
        } else {
            rfd::FileDialog::new().pick_files()
        };
    }
    if show_folder_picker
        && button(
            ui,
            Icon::Folder,
            lang.text("Chọn thư mục", "Choose folder"),
            ButtonStyle::Secondary,
        )
        .clicked()
    {
        return rfd::FileDialog::new().pick_folder().map(|path| vec![path]);
    }
    None
}
