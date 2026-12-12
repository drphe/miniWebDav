use eframe::egui::{
    self, Atom, Button, Color32, Context, FontData, FontFamily, FontId, Frame, Id, Margin, Painter,
    Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub canvas: Color32,
    pub sidebar: Color32,
    pub surface: Color32,
    pub field: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub tint: Color32,
    pub primary: Color32,
    pub primary_text: Color32,
    pub success: Color32,
    pub success_tint: Color32,
    pub error: Color32,
}

impl Palette {
    fn new(dark: bool) -> Self {
        let rgb = Color32::from_rgb;
        if dark {
            Self {
                canvas: rgb(21, 29, 33),
                sidebar: rgb(16, 24, 28),
                surface: rgb(29, 40, 45),
                field: rgb(23, 33, 38),
                line: rgb(55, 72, 78),
                text: rgb(233, 243, 245),
                muted: rgb(163, 185, 190),
                accent: rgb(123, 222, 207),
                tint: rgb(34, 68, 66),
                primary: rgb(121, 217, 200),
                primary_text: rgb(16, 51, 48),
                success: rgb(128, 225, 168),
                success_tint: rgb(36, 70, 55),
                error: rgb(255, 166, 170),
            }
        } else {
            Self {
                canvas: rgb(246, 249, 249),
                sidebar: rgb(233, 242, 242),
                surface: Color32::WHITE,
                field: rgb(246, 249, 250),
                line: rgb(214, 226, 228),
                text: rgb(25, 45, 50),
                muted: rgb(76, 102, 109),
                accent: rgb(12, 106, 100),
                tint: rgb(215, 238, 234),
                primary: rgb(13, 104, 98),
                primary_text: Color32::WHITE,
                success: rgb(26, 108, 68),
                success_tint: rgb(224, 244, 232),
                error: rgb(160, 52, 56),
            }
        }
    }

    pub fn get(ui: &Ui) -> Self {
        Self::new(ui.visuals().dark_mode)
    }

    pub fn for_context(ctx: &Context) -> Self {
        Self::new(ctx.theme() == egui::Theme::Dark)
    }
}

pub(super) fn install(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [
        (
            "Noto",
            include_bytes!("../../assets/NotoSans-Regular.ttf").as_slice(),
        ),
        (
            "Noto Bold",
            include_bytes!("../../assets/NotoSans-Bold.ttf").as_slice(),
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "Noto".into());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push("Noto".into());
    fonts.families.insert(
        FontFamily::Name("Title".into()),
        vec!["Noto Bold".into(), "Noto".into()],
    );
    ctx.set_fonts(fonts);
    ctx.options_mut(|options| options.fallback_theme = egui::Theme::Light);

    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let palette = Palette::new(theme == egui::Theme::Dark);
        let mut visuals = match theme {
            egui::Theme::Light => egui::Visuals::light(),
            egui::Theme::Dark => egui::Visuals::dark(),
        };
        visuals.panel_fill = palette.canvas;
        visuals.window_fill = palette.surface;
        visuals.extreme_bg_color = palette.field;
        visuals.faint_bg_color = palette.field;
        visuals.hyperlink_color = palette.accent;
        visuals.error_fg_color = palette.error;
        visuals.selection.bg_fill = palette.tint;
        visuals.selection.stroke = Stroke::new(1.5_f32, palette.accent);
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, palette.line);
        widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, palette.text);
        for state in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
            &mut widgets.open,
        ] {
            state.bg_fill = palette.field;
            state.weak_bg_fill = palette.field;
            state.bg_stroke = Stroke::new(1.0_f32, palette.line);
            state.fg_stroke.color = palette.text;
            state.corner_radius = 8.into();
        }
        for state in [&mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
            state.weak_bg_fill = palette.tint;
            state.bg_stroke.color = palette.accent;
        }
        ctx.set_visuals_of(theme, visuals);
        ctx.style_mut_of(theme, |style| {
            style.spacing.item_spacing = Vec2::new(10.0, 9.0);
            style.spacing.button_padding = Vec2::new(12.0, 7.0);
            for (kind, size) in [
                (egui::TextStyle::Body, 14.0),
                (egui::TextStyle::Button, 13.0),
                (egui::TextStyle::Small, 12.0),
            ] {
                style.text_styles.insert(kind, FontId::proportional(size));
            }
        });
    }
}

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Transfer,
    Server,
    Folder,
    Logs,
    Settings,
    Link,
    ExternalLink,
    Shield,
    Copy,
    Refresh,
    Play,
    Stop,
    Pause,
    Trash,
    Close,
    Save,
    Plus,
    Sun,
    Moon,
    Monitor,
    Qr,
    File,
    Note,
    Clipboard,
    Info,
    Upload,
    Download,
}

impl Icon {
    pub fn show(self, ui: &mut Ui, size: f32, color: Color32) {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
        self.paint(ui.painter(), rect, color);
    }

    fn paint(self, painter: &Painter, rect: Rect, color: Color32) {
        let scale = rect.width() / 24.0;
        let p = |x: f32, y: f32| rect.min + Vec2::new(x * scale, y * scale);
        let stroke = Stroke::new(1.65 * scale, color);
        let line = |points: &[(f32, f32)]| {
            painter.add(Shape::line(
                points.iter().map(|&(x, y)| p(x, y)).collect(),
                stroke,
            ));
        };
        let outline = |x1, y1, x2, y2, radius| {
            painter.rect_stroke(
                Rect::from_min_max(p(x1, y1), p(x2, y2)),
                radius,
                stroke,
                StrokeKind::Middle,
            );
        };
        let circle = |x, y, radius| {
            painter.circle_stroke(p(x, y), radius * scale, stroke);
        };
        match self {
            Self::Transfer => {
                line(&[(3., 8.), (20., 8.), (15., 3.)]);
                line(&[(21., 16.), (4., 16.), (9., 21.)]);
            }
            Self::Server => {
                outline(3., 3., 21., 10., 2);
                outline(3., 14., 21., 21., 2);
                line(&[(7., 6.5), (9., 6.5)]);
                line(&[(7., 17.5), (9., 17.5)]);
            }
            Self::Folder => line(&[
                (3., 20.),
                (3., 5.),
                (10., 5.),
                (12., 8.),
                (21., 8.),
                (21., 20.),
                (3., 20.),
            ]),
            Self::Logs => {
                outline(4., 3., 20., 21., 2);
                for y in [8., 12., 16.] {
                    line(&[(8., y), (16., y)]);
                }
            }
            Self::Settings => {
                for (y, x) in [(6., 8.), (12., 16.), (18., 10.)] {
                    line(&[(3., y), (x - 2.5, y)]);
                    line(&[(x + 2.5, y), (21., y)]);
                    circle(x, y, 2.5);
                }
            }
            Self::ExternalLink => {
                line(&[(11., 5.), (5., 5.), (5., 19.), (19., 19.), (19., 13.)]);
                line(&[(13., 4.), (20., 4.), (20., 11.)]);
                line(&[(11., 13.), (20., 4.)]);
            }
            Self::Link => {
                line(&[
                    (10., 7.),
                    (14., 3.),
                    (19., 3.),
                    (21., 5.),
                    (21., 10.),
                    (17., 14.),
                ]);
                line(&[
                    (7., 10.),
                    (3., 14.),
                    (3., 19.),
                    (5., 21.),
                    (10., 21.),
                    (14., 17.),
                ]);
                line(&[(8., 16.), (16., 8.)]);
            }
            Self::Shield => {
                line(&[
                    (12., 3.),
                    (20., 6.),
                    (20., 12.),
                    (18., 17.),
                    (12., 21.),
                    (6., 17.),
                    (4., 12.),
                    (4., 6.),
                    (12., 3.),
                ]);
                line(&[(8., 12.), (11., 15.), (16., 10.)]);
            }
            Self::Copy => {
                outline(8., 8., 20., 21., 2);
                line(&[(4., 16.), (4., 4.), (16., 4.)]);
            }
            Self::Close => {
                line(&[(6., 6.), (18., 18.)]);
                line(&[(18., 6.), (6., 18.)]);
            }
            Self::Pause => {
                outline(6., 4., 10., 20., 1);
                outline(14., 4., 18., 20., 1);
            }
            Self::Trash => {
                line(&[(4., 6.), (20., 6.)]);
                line(&[(9., 6.), (9., 3.), (15., 3.), (15., 6.)]);
                line(&[(6., 6.), (7., 21.), (17., 21.), (18., 6.)]);
                line(&[(10., 10.), (10., 17.)]);
                line(&[(14., 10.), (14., 17.)]);
            }
            Self::Refresh => {
                line(&[(20., 4.), (20., 9.), (15., 9.)]);
                line(&[
                    (20., 9.),
                    (18., 6.),
                    (15., 4.),
                    (10., 4.),
                    (6., 6.),
                    (4., 10.),
                ]);
                line(&[(4., 20.), (4., 15.), (9., 15.)]);
                line(&[
                    (4., 15.),
                    (6., 18.),
                    (9., 20.),
                    (14., 20.),
                    (18., 18.),
                    (20., 14.),
                ]);
            }
            Self::Play => line(&[(7., 4.), (20., 12.), (7., 20.), (7., 4.)]),
            Self::Stop => outline(6., 6., 18., 18., 2),
            Self::Save => {
                line(&[
                    (4., 4.),
                    (17., 4.),
                    (20., 7.),
                    (20., 20.),
                    (4., 20.),
                    (4., 4.),
                ]);
                outline(8., 13., 16., 20., 0);
                line(&[(8., 4.), (8., 8.), (15., 8.)]);
            }
            Self::Plus => {
                line(&[(12., 4.), (12., 20.)]);
                line(&[(4., 12.), (20., 12.)]);
            }
            Self::Sun => {
                circle(12., 12., 4.);
                for angle in 0..8 {
                    let (y, x) = (angle as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                    line(&[(12. + 7. * x, 12. + 7. * y), (12. + 10. * x, 12. + 10. * y)]);
                }
            }
            Self::Moon => line(&[
                (20., 15.),
                (16., 19.),
                (11., 20.),
                (6., 18.),
                (3., 14.),
                (3., 9.),
                (6., 5.),
                (11., 3.),
                (9., 8.),
                (11., 12.),
                (15., 15.),
                (20., 15.),
            ]),
            Self::Monitor => {
                outline(3., 4., 21., 16., 2);
                line(&[(12., 16.), (12., 20.)]);
                line(&[(8., 20.), (16., 20.)]);
            }
            Self::Qr => {
                for (x, y) in [(3., 3.), (3., 15.), (15., 3.)] {
                    outline(x, y, x + 6., y + 6., 1);
                }
                line(&[(15., 15.), (20., 15.), (20., 20.), (17., 20.)]);
            }
            Self::File | Self::Note => {
                line(&[
                    (5., 21.),
                    (5., 3.),
                    (14., 3.),
                    (19., 8.),
                    (19., 21.),
                    (5., 21.),
                ]);
                line(&[(14., 3.), (14., 8.), (19., 8.)]);
                if matches!(self, Self::Note) {
                    line(&[(8., 12.), (16., 12.)]);
                    line(&[(8., 16.), (16., 16.)]);
                }
            }
            Self::Clipboard => {
                outline(5., 5., 19., 21., 2);
                outline(9., 3., 15., 7., 1);
                line(&[(8., 12.), (16., 12.)]);
                line(&[(8., 16.), (16., 16.)]);
            }
            Self::Info => {
                circle(12., 12., 9.);
                line(&[(12., 11.), (12., 16.)]);
                circle(12., 7.5, 0.6);
            }
            Self::Upload | Self::Download => {
                line(&[(3., 16.), (3., 21.), (21., 21.), (21., 16.)]);
                if matches!(self, Self::Upload) {
                    line(&[(7., 8.), (12., 3.), (17., 8.)]);
                } else {
                    line(&[(7., 10.), (12., 15.), (17., 10.)]);
                }
                line(&[(12., 3.), (12., 15.)]);
            }
        }
    }

    pub fn badge(self, ui: &mut Ui, size: f32, fill: Color32, color: Color32) {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
        ui.painter().rect_filled(rect, 10, fill);
        self.paint(ui.painter(), rect.shrink(size * 0.22), color);
    }
}

pub(super) fn title(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, FontFamily::Name("Title".into())))
}

pub(super) fn heading(ui: &mut Ui, icon: Icon, label: &str, size: f32) {
    ui.horizontal(|ui| {
        icon.show(ui, size + 2.0, Palette::get(ui).accent);
        ui.label(title(label, size));
    });
}

pub(super) fn popup_header(ui: &mut Ui, caption: &str, close_label: &str) {
    let palette = Palette::get(ui);
    let (header, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
    ui.painter().text(
        header.center(),
        egui::Align2::CENTER_CENTER,
        caption,
        FontId::proportional(18.0),
        palette.text,
    );
    let close_rect = Rect::from_min_max(
        egui::pos2(header.right() - header.height(), header.top()),
        header.right_bottom(),
    );
    let close = ui
        .put(close_rect, Button::new("").frame_when_inactive(false))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(close_label);
    close.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), close_label)
    });
    let color = if close.hovered() {
        palette.accent
    } else {
        palette.text
    };
    Icon::Close.paint(
        ui.painter(),
        Rect::from_center_size(close.rect.center(), Vec2::splat(22.0)),
        color,
    );
    if close.clicked() {
        ui.close_kind(egui::UiKind::Window);
    }
    ui.separator();
}

pub(super) fn card(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    let palette = Palette::get(ui);
    Frame::new()
        .fill(palette.surface)
        .stroke(Stroke::new(1.0_f32, palette.line))
        .corner_radius(13)
        .inner_margin(Margin::same(19))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            contents(ui);
        });
}

#[derive(Clone, Copy)]
pub(super) enum ButtonStyle {
    Secondary,
    Primary,
    Navigation { selected: bool },
    Choice { selected: bool },
}

pub(super) const CONTROL_HEIGHT: f32 = 35.0;

pub(super) fn button(ui: &mut Ui, icon: Icon, label: &str, style: ButtonStyle) -> Response {
    let palette = Palette::get(ui);
    let (color, fill, stroke) = match style {
        ButtonStyle::Secondary => (palette.text, None, None),
        ButtonStyle::Primary => (palette.primary_text, Some(palette.primary), None),
        ButtonStyle::Navigation { selected: true } | ButtonStyle::Choice { selected: true } => (
            palette.accent,
            Some(palette.tint),
            Some(Stroke::new(1.0_f32, palette.accent)),
        ),
        ButtonStyle::Navigation { selected: false } => (palette.muted, None, None),
        ButtonStyle::Choice { selected: false } => (palette.text, None, None),
    };
    let mut button = Button::new((
        Atom::custom(Id::new("icon"), Vec2::splat(17.0)),
        title(label, 13.0).color(color),
    ))
    .min_size(Vec2::new(0.0, CONTROL_HEIGHT));
    if matches!(style, ButtonStyle::Navigation { .. }) {
        button = button
            .min_size(Vec2::new(ui.available_width(), 41.0))
            .frame_when_inactive(matches!(style, ButtonStyle::Navigation { selected: true }));
    }
    if let Some(fill) = fill {
        button = button.fill(fill);
        if let Some(stroke) = stroke {
            button = button.stroke(stroke);
        }
    }
    if matches!(
        style,
        ButtonStyle::Navigation { selected: true } | ButtonStyle::Choice { selected: true }
    ) {
        button = button.selected(true);
    }
    let result = button.atom_ui(ui);
    for (_, rect) in result.custom_rects() {
        icon.paint(ui.painter(), rect, color.gamma_multiply(ui.opacity()));
    }
    result
        .response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}
