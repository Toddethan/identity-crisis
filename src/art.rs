//! The game's artwork: logo, icons, background patterns and fonts.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Painter, Rect, Response,
    RichText, Sense, Stroke, TextureHandle, TextureOptions, TextureWrapMode, Ui,
};
use std::sync::{Arc, OnceLock};

pub struct Art {
    pub banner: TextureHandle,
    pub logo: TextureHandle,
    pub ask: TextureHandle,
    pub guess: TextureHandle,
    pub clue: TextureHandle,
    pub timer: TextureHandle,
    pub rank: TextureHandle,
    pub lobby: TextureHandle,
    pub settings: TextureHandle,
    pub audio: TextureHandle,
    pub reveal: TextureHandle,
    pub grid: TextureHandle,
    pub masks: TextureHandle,
    pub shards: TextureHandle,
    pub prints: TextureHandle,
}

static ART: OnceLock<Art> = OnceLock::new();

pub fn art() -> &'static Art {
    ART.get().expect("the artwork is loaded when the window opens")
}

pub fn load(ctx: &egui::Context) {
    let texture = |name: &str, bytes: &[u8], options: TextureOptions| {
        let picture = image::load_from_memory(bytes).expect("built-in artwork is valid").to_rgba8();
        let size = [picture.width() as usize, picture.height() as usize];
        ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied(size, &picture), options)
    };
    let smooth = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    let tiled = TextureOptions { wrap_mode: TextureWrapMode::Repeat, ..TextureOptions::LINEAR };
    macro_rules! file {
        ($name:literal, $options:expr) => {
            texture($name, include_bytes!(concat!("../assets/", $name, ".webp")), $options)
        };
    }
    let _ = ART.set(Art {
        banner: file!("banner", smooth),
        logo: file!("logo", smooth),
        ask: file!("ask", smooth),
        guess: file!("guess", smooth),
        clue: file!("clue", smooth),
        timer: file!("timer", smooth),
        rank: file!("rank", smooth),
        lobby: file!("lobby", smooth),
        settings: file!("settings", smooth),
        audio: file!("audio", smooth),
        reveal: file!("reveal", smooth),
        grid: file!("grid", tiled),
        masks: file!("masks", tiled),
        shards: file!("shards", tiled),
        prints: file!("prints", tiled),
    });

    // Montserrat, falling back to the usual fonts for symbols it lacks.
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let files: [(&str, &[u8]); 3] = [
        ("medium", include_bytes!("../assets/fonts/Montserrat_500Medium.ttf")),
        ("semibold", include_bytes!("../assets/fonts/Montserrat_600SemiBold.ttf")),
        ("heavy", include_bytes!("../assets/fonts/Montserrat_800ExtraBold.ttf")),
    ];
    for (name, bytes) in files {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
        let family = if name == "medium" { FontFamily::Proportional } else { FontFamily::Name(name.into()) };
        let mut chain = vec![name.to_string()];
        chain.extend(fallback.iter().cloned());
        fonts.families.insert(family, chain);
    }
    ctx.set_fonts(fonts);
}

pub fn window_icon() -> Option<egui::IconData> {
    let picture = image::load_from_memory(include_bytes!("../assets/window.png")).ok()?.to_rgba8();
    Some(egui::IconData { width: picture.width(), height: picture.height(), rgba: picture.into_raw() })
}

/// For button labels and headings.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// For titles and names.
pub fn heavy(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("heavy".into()))
}

/// Covers an area with a repeating pattern, at a strength that text can sit on.
pub fn pattern(painter: &Painter, rect: Rect, texture: &TextureHandle, strength: f32) {
    let uv = Rect::from_min_size(pos2(0.0, 0.0), rect.size() / 256.0);
    painter.image(texture.id(), rect, uv, Color32::WHITE.gamma_multiply(strength));
}

/// A picture scaled to fit inside `rect`.
pub fn fit(ui: &Ui, texture: &TextureHandle, rect: Rect) {
    let size = texture.resolution_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    egui::Image::new(texture).paint_at(ui, Rect::from_center_size(rect.center(), size * scale));
}

/// One of the icons. Small ones are zoomed in, so the drawing stays readable.
pub fn paint_icon(ui: &Ui, texture: &TextureHandle, rect: Rect, strength: f32) {
    let trim = if rect.width() < 60.0 { 0.13 } else { 0.0 };
    let uv = Rect::from_min_max(pos2(trim, trim), pos2(1.0 - trim, 1.0 - trim));
    let radius = if trim > 0.0 { rect.width() * 0.2 } else { 0.0 };
    egui::Image::new(texture)
        .uv(uv)
        .corner_radius(radius)
        .tint(Color32::WHITE.gamma_multiply(strength))
        .paint_at(ui, rect);
}

/// A heading with its icon beside it.
pub fn heading(ui: &mut Ui, texture: &TextureHandle, text: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
        paint_icon(ui, texture, rect, 1.0);
        ui.label(RichText::new(text).font(semibold(20.0)));
    });
}

/// A button with an icon on the left.
pub fn icon_button(ui: &mut Ui, texture: &TextureHandle, text: &str, size: egui::Vec2, on: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let lit = response.hovered() || response.has_focus();
    let fill = if lit { crate::app::HOVER } else { crate::app::RAISED };
    let edge = if on { crate::app::ACCENT } else { crate::app::HOVER };
    ui.painter().rect(rect, CornerRadius::same(8), fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    let side = size.y - 8.0;
    let icon = Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(side, side));
    paint_icon(ui, texture, icon, if on { 1.0 } else { 0.35 });
    let font = semibold(if size.y > 40.0 { 17.0 } else { 14.5 });
    let color = if on { crate::app::TEXT } else { crate::app::MUTED };
    ui.painter().text(pos2(icon.right() + 10.0, rect.center().y), Align2::LEFT_CENTER, text, font, color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The corner marks from the logo.
pub fn brackets(painter: &Painter, rect: Rect) {
    let rect = rect.shrink(9.0);
    let long = 14.0;
    for (corner, side, color) in [
        (rect.right_top(), vec2(-1.0, 1.0), crate::app::ACCENT),
        (rect.right_bottom(), vec2(-1.0, -1.0), crate::app::ACCENT),
        (rect.left_top(), vec2(1.0, 1.0), crate::app::HOVER),
        (rect.left_bottom(), vec2(1.0, -1.0), crate::app::HOVER),
    ] {
        let stroke = Stroke::new(1.5, color);
        painter.line_segment([corner, corner + vec2(side.x * long, 0.0)], stroke);
        painter.line_segment([corner, corner + vec2(0.0, side.y * long)], stroke);
    }
}
