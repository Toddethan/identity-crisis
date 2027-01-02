//! Drawing the game: cards, seats, turn arrows, speech bubbles and effects.

use crate::app::{ACCENT, BG, CORAL, GOLD, PANEL, TEXT};
use crate::art::{art, heavy, semibold};
use eframe::egui::{
    self, epaint, epaint::TextShape, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Mesh, Painter, Pos2, Rect,
    Response, Sense, Shape, Stroke, StrokeKind, TextureHandle, TextureId, Ui, Vec2, Widget,
};
use std::f32::consts::{PI, TAU};
use std::time::{Duration, Instant};

/// How much taller a card is than it is wide.
pub const TALL: f32 = 1.42;
const PAPER: Color32 = Color32::from_rgb(0xF6, 0xF4, 0xEC);
const INK: Color32 = Color32::from_rgb(0x12, 0x17, 0x1C);

/// Each player's color, by player number.
const SEAT_COLORS: [Color32; 8] = [
    Color32::from_rgb(0x8E, 0x6B, 0xF2),
    Color32::from_rgb(0xF2, 0x8A, 0x3C),
    Color32::from_rgb(0x22, 0xB8, 0xC8),
    Color32::from_rgb(0xEC, 0x5B, 0x9C),
    Color32::from_rgb(0x9C, 0xC4, 0x3A),
    Color32::from_rgb(0x4F, 0x7F, 0xF0),
    Color32::from_rgb(0xD9, 0xA4, 0x2B),
    Color32::from_rgb(0xC9, 0x63, 0xD6),
];

pub fn seat_color(id: u64) -> Color32 {
    SEAT_COLORS[(id % SEAT_COLORS.len() as u64) as usize]
}

/// Keeps moving things moving, gently when the window is in the background.
pub fn animate(ctx: &egui::Context) {
    let wait = if ctx.input(|i| i.focused) { 25 } else { 200 };
    ctx.request_repaint_after(Duration::from_millis(wait));
}

/// 0 to 1 over `length` seconds, starting `delay` seconds after `from`.
pub fn progress(from: Instant, delay: f32, length: f32) -> f32 {
    ((from.elapsed().as_secs_f32() - delay) / length).clamp(0.0, 1.0)
}

/// Starts fast and settles gently.
pub fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

// -------------------------------------------------------------------- Cards

/// Where and how a card lies.
#[derive(Clone, Copy)]
pub struct Pose {
    pub center: Pos2,
    pub width: f32,
    /// In radians, clockwise.
    pub angle: f32,
    /// 1 is flat, 0 is edge-on, halfway through a flip.
    pub open: f32,
    pub strength: f32,
}

/// What a card shows when it's face up.
#[derive(Clone, Copy)]
pub struct Face<'a> {
    pub texture: Option<&'a TextureHandle>,
    pub name: &'a str,
    pub color: Color32,
}

impl Pose {
    pub fn new(center: Pos2, width: f32) -> Self {
        Self { center, width, angle: 0.0, open: 1.0, strength: 1.0 }
    }

    pub fn turned(self, angle: f32) -> Self {
        Self { angle, ..self }
    }

    pub fn faded(self, strength: f32) -> Self {
        Self { strength, ..self }
    }

    pub fn size(&self) -> Vec2 {
        vec2(self.width, self.width * TALL)
    }

    pub fn rect(&self) -> Rect {
        Rect::from_center_size(self.center, self.size())
    }

    /// Turns a spot on the card, measured from its middle, into a screen spot.
    fn at(&self, spot: Vec2) -> Pos2 {
        let (sin, cos) = self.angle.sin_cos();
        let x = spot.x * self.open;
        self.center + vec2(x * cos - spot.y * sin, x * sin + spot.y * cos)
    }

    /// A rounded box on the card. `area` is measured from the card's middle.
    fn outline(&self, area: Rect, radius: f32) -> Vec<Pos2> {
        rounded(area, radius).into_iter().map(|p| self.at(p)).collect()
    }

    fn shade(&self, color: Color32) -> Color32 {
        if self.strength >= 1.0 { color } else { color.gamma_multiply(self.strength) }
    }

    fn block(&self, painter: &Painter, area: Rect, radius: f32, fill: Color32, edge: Stroke) {
        let edge = Stroke::new(edge.width, self.shade(edge.color));
        painter.add(Shape::convex_polygon(self.outline(area, radius), self.shade(fill), edge));
    }

    fn image(&self, painter: &Painter, area: Rect, radius: f32, texture: TextureId, uv: Rect) {
        let mut mesh = Mesh::with_texture(texture);
        let color = self.shade(Color32::WHITE);
        let corner = |spot: Vec2, mesh: &mut Mesh| {
            let part = (spot - area.min.to_vec2()) / area.size();
            let uv = uv.min + part * uv.size();
            mesh.vertices.push(epaint::Vertex { pos: self.at(spot), uv, color });
        };
        corner(area.center().to_vec2(), &mut mesh);
        let edge = rounded(area, radius);
        for spot in &edge {
            corner(*spot, &mut mesh);
        }
        for i in 0..edge.len() as u32 {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % edge.len() as u32);
        }
        painter.add(Shape::mesh(mesh));
    }

    /// Words centered on a spot. Hidden mid-flip, since text can't be squeezed.
    fn text(&self, painter: &Painter, spot: Vec2, words: &str, font: FontId, color: Color32, width: f32, rows: usize) {
        if self.open < 0.9 {
            return;
        }
        let color = self.shade(color);
        let mut job = egui::text::LayoutJob::simple(words.to_string(), font, color, width);
        job.halign = Align::Center;
        job.wrap.max_rows = rows;
        let galley = painter.layout_job(job);
        let top = spot - vec2(0.0, galley.size().y / 2.0);
        painter.add(TextShape::new(self.at(top), galley, color).with_angle(self.angle));
    }
}

fn rounded(area: Rect, radius: f32) -> Vec<Vec2> {
    const STEPS: usize = 9;
    let radius = radius.min(area.width() / 2.0).min(area.height() / 2.0);
    let inner = area.shrink(radius);
    let corners = [(inner.right_bottom(), 0.0), (inner.left_bottom(), 0.25), (inner.left_top(), 0.5), (inner.right_top(), 0.75)];
    let mut points = Vec::with_capacity(4 * (STEPS + 1));
    for (middle, quarter) in corners {
        for step in 0..=STEPS {
            let angle = (quarter + 0.25 * step as f32 / STEPS as f32) * TAU;
            points.push(middle.to_vec2() + Vec2::angled(angle) * radius);
        }
    }
    // Two points in one spot would make the outline spike.
    points.dedup_by(|a, b| (*a - *b).length() < 0.01);
    if points.len() > 1 && (points[0] - points[points.len() - 1]).length() < 0.01 {
        points.pop();
    }
    points
}

fn card_base(painter: &Painter, pose: &Pose, fill: Color32, edge: Stroke) -> Rect {
    let area = Rect::from_center_size(Pos2::ZERO, pose.size());
    let radius = pose.width * 0.1;
    for (drop, dark) in [(0.05, 45), (0.03, 60)] {
        let shadow = Pose { center: pose.center + vec2(0.0, pose.width * drop), ..*pose };
        shadow.block(painter, area.expand(pose.width * 0.01), radius, Color32::from_black_alpha(dark), Stroke::NONE);
    }
    pose.block(painter, area, radius, fill, edge);
    area
}

pub fn card_back(painter: &Painter, pose: Pose) {
    let w = pose.width;
    let area = card_base(painter, &pose, PAPER, Stroke::NONE);
    let inner = area.shrink(w * 0.055);
    pose.block(painter, inner, w * 0.065, BG, Stroke::NONE);
    let uv = Rect::from_min_size(pos2(0.1, 0.1), vec2(0.8, 0.8 * inner.height() / inner.width()));
    let pattern = pose.faded(pose.strength * 0.7);
    pattern.image(painter, inner, w * 0.065, art().masks.id(), uv);
    pose.block(painter, inner, w * 0.065, Color32::TRANSPARENT, Stroke::new((w * 0.018).max(1.0), ACCENT));
    let logo = Rect::from_center_size(Pos2::ZERO, Vec2::splat(w * 0.7));
    pose.block(painter, logo, w * 0.35, BG, Stroke::NONE);
    pose.image(painter, logo.shrink(w * 0.03), w, art().logo.id(), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
    pose.block(painter, logo, w * 0.35, Color32::TRANSPARENT, Stroke::new((w * 0.018).max(1.0), ACCENT));
}

pub fn card_face(painter: &Painter, pose: Pose, face: Face<'_>) {
    let w = pose.width;
    let area = card_base(painter, &pose, PAPER, Stroke::NONE);
    let inner = area.shrink(w * 0.055);
    let band = w * 0.3;
    let window = Rect::from_min_max(inner.min, inner.max - vec2(0.0, band));
    pose.block(painter, inner, w * 0.065, face.color, Stroke::NONE);
    match face.texture {
        Some(texture) => pose.image(painter, window, w * 0.065, texture.id(), filling(texture.resolution_vec2(), window.size())),
        None => {
            pose.block(painter, window, w * 0.065, blend(face.color, INK, 0.65), Stroke::NONE);
            pose.text(painter, window.center().to_vec2(), &initials(face.name), heavy(w * 0.34), TEXT, w, 1);
        }
    }
    // Smooths the picture's edge when the card is tilted.
    pose.block(painter, window, w * 0.065, Color32::TRANSPARENT, Stroke::new((w * 0.016).max(1.0), face.color));
    let middle = vec2(0.0, inner.bottom() - band / 2.0);
    let size = if face.name.chars().count() > 18 { 0.092 } else { 0.108 };
    pose.text(painter, middle, face.name, heavy((w * size).max(8.0)), Color32::WHITE, inner.width() * 0.94, 2);
}

/// A card part of the way through turning over. 0 is face down, 1 is face up.
pub fn card_turning(painter: &Painter, pose: Pose, face: Face<'_>, turned: f32) {
    let open = (turned * PI).cos();
    let pose = Pose { open: open.abs().max(0.02), ..pose };
    if turned < 0.5 {
        card_back(painter, pose);
    } else {
        card_face(painter, pose, face);
    }
}

pub fn initials(name: &str) -> String {
    let words = name.split_whitespace().filter(|w| !["the", "of", "and"].contains(w));
    words.filter_map(|w| w.chars().next()).filter(|c| c.is_alphanumeric()).take(2).collect()
}

/// The part of a picture that fills a space. Tall pictures lose their bottom,
/// because faces tend to be near the top.
pub fn filling(picture: Vec2, space: Vec2) -> Rect {
    let (picture_shape, space_shape) = (picture.x / picture.y, space.x / space.y);
    let part = if picture_shape > space_shape { vec2(space_shape / picture_shape, 1.0) } else { vec2(1.0, picture_shape / space_shape) };
    Rect::from_min_size(pos2((1.0 - part.x) / 2.0, 0.0), part)
}

/// A pulsing outline that says whose turn it is.
pub fn turn_glow(painter: &Painter, pose: Pose, time: f64) {
    let pulse = 0.5 + 0.5 * (time * 3.5).sin() as f32;
    let area = Rect::from_center_size(Pos2::ZERO, pose.size());
    let pose = Pose { open: 1.0, strength: 1.0, ..pose };
    for ring in 0..4 {
        let grow = 2.0 + ring as f32 * (2.5 + pulse * 1.5);
        let color = ACCENT.gamma_multiply(0.75 / (1.0 + ring as f32 * 1.1));
        pose.block(painter, area.expand(grow), pose.width * 0.1 + grow, Color32::TRANSPARENT, Stroke::new(3.0, color));
    }
}

// -------------------------------------------------------------------- Table

/// A soft patch of light.
pub fn glow(painter: &Painter, center: Pos2, radius: Vec2, color: Color32) {
    oval(painter, center, radius, 2.0, color, Color32::TRANSPARENT);
}

fn oval_spot(center: Pos2, radius: Vec2, power: f32, angle: f32) -> Pos2 {
    let (sin, cos) = angle.sin_cos();
    let bend = |v: f32| v.signum() * v.abs().powf(2.0 / power);
    center + vec2(bend(cos) * radius.x, bend(sin) * radius.y)
}

const AROUND: usize = 120;

fn oval_line(center: Pos2, radius: Vec2, power: f32) -> Vec<Pos2> {
    (0..AROUND).map(|i| oval_spot(center, radius, power, i as f32 / AROUND as f32 * TAU)).collect()
}

/// A filled oval, shading from the middle to the edge. `power` 2 is a true
/// ellipse and more is squarer.
fn oval(painter: &Painter, center: Pos2, radius: Vec2, power: f32, middle: Color32, edge: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, middle);
    for spot in oval_line(center, radius, power) {
        mesh.colored_vertex(spot, edge);
    }
    for i in 0..AROUND as u32 {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % AROUND as u32);
    }
    painter.add(Shape::mesh(mesh));
}

/// The dark room behind everything.
pub fn room(painter: &Painter, rect: Rect) {
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(0x0B, 0x12, 0x18));
    crate::art::pattern(painter, rect, &art().shards, 0.4);
    glow(painter, rect.center() - vec2(0.0, rect.height() * 0.1), rect.size() * 0.75, Color32::from_rgb(0x1C, 0x6B, 0x55).gamma_multiply(0.75));
}

const SQUARE: f32 = 2.7;

/// Arrows that run past everyone's cards in turn order.
pub fn turn_arrows(painter: &Painter, rect: Rect, time: f64) {
    const ARROWS: usize = 44;
    let (center, track) = (rect.center(), rect.size() / 2.0);
    for i in 0..ARROWS {
        let part = i as f32 / ARROWS as f32;
        // Clockwise on screen, the same way the turns go.
        let angle = part * TAU;
        let spot = oval_spot(center, track, SQUARE, angle);
        let next = oval_spot(center, track, SQUARE, angle + 0.02);
        let along = (next - spot).normalized();
        let across = along.rot90();
        let wave = (part * 4.0 - time as f32 * 0.7).rem_euclid(1.0);
        let stroke = Stroke::new(3.5, ACCENT.gamma_multiply(0.1 + 0.9 * wave.powi(3)));
        painter.line_segment([spot - along * 5.0 + across * 7.0, spot + along * 3.0], stroke);
        painter.line_segment([spot - along * 5.0 - across * 7.0, spot + along * 3.0], stroke);
    }
}

/// Where the other players sit.
pub struct Seats {
    /// The card of each player, clockwise from the bottom left.
    pub cards: Vec<Pose>,
    /// The part of the table left free.
    pub middle: Rect,
}

/// Room under a card for the player's name.
const PLATE: f32 = 32.0;

pub fn seats(area: Rect, count: usize) -> Seats {
    let side = match count {
        0 | 1 => 0,
        2..=5 => 1,
        6..=9 => 2,
        _ => 3,
    };
    let top = count - side * 2;
    let mut w = (area.height() * 0.235).min(180.0);
    w = w.min((area.width() - 16.0 * top as f32 - 60.0) / (top as f32 + 2.0));
    if side > 0 {
        w = w.min((area.height() / side as f32 - PLATE - 14.0) / TALL);
    }
    let tall = w * TALL + PLATE;
    let mut cards = Vec::new();
    let side_x = w / 2.0 + 14.0;
    let side_y = |i: usize| {
        let slot = if side == 3 { area.height() / 3.0 } else { (area.height() / side as f32).min(tall + 26.0) };
        // The first seat is the lowest.
        area.center().y - PLATE / 2.0 + slot * ((side as f32 - 1.0) / 2.0 - i as f32)
    };
    for i in 0..side {
        cards.push(Pose::new(pos2(area.left() + side_x, side_y(i)), w));
    }
    let (left, right) = if side > 0 { (area.left() + w + 26.0, area.right() - w - 26.0) } else { (area.left(), area.right()) };
    for i in 0..top {
        let slot = ((right - left) / top as f32).min(w * 1.5);
        let from_middle = i as f32 - (top as f32 - 1.0) / 2.0;
        let bend = from_middle / (top as f32 / 2.0).max(1.0);
        let spot = pos2((left + right) / 2.0 + from_middle * slot, area.top() + w * TALL / 2.0 + 8.0 + bend * bend * 8.0);
        cards.push(Pose::new(spot, w));
    }
    for i in (0..side).rev() {
        cards.push(Pose::new(pos2(area.right() - side_x, side_y(i)), w));
    }
    let above = if top > 0 { area.top() + tall + 26.0 } else { area.top() + 12.0 };
    let inset = if side > 0 { w + 40.0 } else { area.width() * 0.12 };
    let middle = Rect::from_min_max(pos2(area.left() + inset, above), pos2(area.right() - inset, area.bottom() - 6.0));
    Seats { cards, middle }
}

/// The name under a card.
/// A picture cut to a circle, with a ring around it.
pub fn medal(painter: &Painter, center: Pos2, side: f32, picture: &TextureHandle, ring: Color32) {
    let pose = Pose::new(center, side);
    let area = Rect::from_center_size(Pos2::ZERO, Vec2::splat(side));
    pose.image(painter, area, side / 2.0, picture.id(), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
    painter.circle_stroke(center, side / 2.0, Stroke::new(2.0, ring));
}

/// A card back with a player's own picture in place of the logo.
pub fn card_back_of(painter: &Painter, pose: Pose, picture: Option<&TextureHandle>) {
    card_back(painter, pose);
    if let Some(picture) = picture {
        let side = pose.width * 0.7;
        let area = Rect::from_center_size(Pos2::ZERO, Vec2::splat(side));
        pose.image(painter, area, side / 2.0, picture.id(), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
        pose.block(painter, area, side / 2.0, Color32::TRANSPARENT, Stroke::new((pose.width * 0.025).max(1.5), ACCENT));
    }
}

pub fn name_plate(painter: &Painter, card: Pose, name: &str, picture: Option<&TextureHandle>, color: Color32, lit: bool) {
    let rect = card.rect();
    let size = vec2((card.width + 12.0).max(76.0), 24.0);
    let plate = Rect::from_center_size(pos2(rect.center().x, rect.bottom() + 6.0 + size.y / 2.0), size);
    let (fill, text) = if lit { (ACCENT, BG) } else { (Color32::from_rgb(0x10, 0x18, 0x1F), TEXT) };
    painter.rect(plate, CornerRadius::same(12), fill, Stroke::new(2.0, if lit { ACCENT } else { color }), StrokeKind::Inside);
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_string(), semibold(13.0), text);
    // The picture takes the left end, and the name centers in what's left.
    let taken = if picture.is_some() { 22.0 } else { 0.0 };
    job.wrap = egui::text::TextWrapping::truncate_at_width(size.x - 16.0 - taken);
    let galley = painter.layout_job(job);
    painter.galley(plate.center() + vec2(taken / 2.0, 0.0) - galley.size() / 2.0, galley, text);
    if let Some(picture) = picture {
        medal(painter, plate.left_center() + vec2(11.0, 0.0), 34.0, picture, if lit { ACCENT } else { color });
    }
}

/// A player's score, as a gold coin on the card's corner.
pub fn coin(painter: &Painter, card: Pose, score: u32) {
    let galley = painter.layout_no_wrap(score.to_string(), heavy(13.0), BG);
    let size = vec2((galley.size().x + 16.0).max(28.0), 24.0);
    let rect = Rect::from_center_size(card.rect().left_top() + vec2(8.0, 6.0), size);
    painter.rect(rect, CornerRadius::same(12), GOLD, Stroke::new(2.0, Color32::from_rgb(0x8A, 0x66, 0x1E)), StrokeKind::Inside);
    painter.galley(rect.center() - galley.size() / 2.0, galley, BG);
}

/// A slanted ribbon across a card.
pub fn ribbon(painter: &Painter, card: Pose, words: &str, color: Color32) {
    let pose = Pose { angle: card.angle - 0.16, open: 1.0, ..card };
    let tall = (card.width * 0.23).max(18.0);
    let middle = vec2(0.0, card.width * 0.27);
    let area = Rect::from_center_size(middle.to_pos2(), vec2(card.width * 1.08, tall));
    pose.block(painter, area.translate(vec2(0.0, 3.0)), 5.0, Color32::from_black_alpha(110), Stroke::NONE);
    pose.block(painter, area, 5.0, color, Stroke::new(1.5, BG));
    pose.text(painter, middle, words, heavy(tall * 0.62), BG, card.width * 1.1, 1);
}

/// What someone just said, beside their card.
pub fn bubble(ctx: &egui::Context, card: Pose, area: Rect, words: &str, good: bool, age: f32) {
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("bubbles")));
    let show = (age / 0.15).min(1.0) * ((BUBBLE_SECS - age) / 0.3).clamp(0.0, 1.0);
    let fill = if good { ACCENT } else { PAPER }.gamma_multiply(show);
    let ink = INK.gamma_multiply(show);
    let mut job = egui::text::LayoutJob::simple(words.to_string(), semibold(16.0), ink, 210.0);
    job.wrap.max_rows = 3;
    let galley = painter.layout_job(job);
    let size = galley.size() + vec2(26.0, 16.0);
    // Toward the middle of the table, just over the card's lower half.
    let reach = card.rect().size() / 2.0;
    let toward = area.center().x - card.center.x;
    let from = card.center + vec2(0.0, reach.y * 0.2);
    let sideways = toward.abs() > area.width() * 0.3;
    let middle = if sideways { from + vec2(toward.signum() * (reach.x + size.x / 2.0 + 4.0), 0.0) } else { from + vec2(0.0, reach.y * 0.8 + size.y / 2.0 + 10.0) };
    let half = size / 2.0;
    let middle = pos2(
        middle.x.clamp(area.left() + half.x, (area.right() - half.x).max(area.left() + half.x)),
        middle.y.clamp(area.top() + half.y, (area.bottom() - half.y).max(area.top() + half.y)),
    );
    let rect = Rect::from_center_size(middle, size);
    painter.rect_filled(rect.translate(vec2(0.0, 4.0)), CornerRadius::same(14), Color32::from_black_alpha((90.0 * show) as u8));
    let tail = if sideways {
        let x = if toward > 0.0 { rect.left() } else { rect.right() };
        vec![pos2(x, middle.y - 8.0), pos2(x, middle.y + 8.0), pos2(x - toward.signum() * 11.0, middle.y)]
    } else {
        vec![pos2(middle.x - 9.0, rect.top() + 1.0), pos2(middle.x + 9.0, rect.top() + 1.0), pos2(middle.x, rect.top() - 10.0)]
    };
    painter.add(Shape::convex_polygon(tail, fill, Stroke::NONE));
    painter.rect_filled(rect, CornerRadius::same(14), fill);
    painter.galley(rect.center() - galley.size() / 2.0, galley, ink);
}

pub const BUBBLE_SECS: f32 = 3.4;
pub const CONFETTI_SECS: f32 = 4.0;

/// Falling paper for a win. The same `age` always draws the same picture.
pub fn confetti(painter: &Painter, area: Rect, age: f32) {
    let noise = |n: u32| (n.wrapping_mul(2_654_435_761) >> 8) as f32 % 1000.0 / 1000.0;
    for i in 0..110u32 {
        let (a, b, c) = (noise(i * 3 + 1), noise(i * 3 + 2), noise(i * 3 + 3));
        let fall = age * (190.0 + 170.0 * b) - a * 260.0;
        if fall < 0.0 || fall > area.height() {
            continue;
        }
        let spot = pos2(area.left() + c * area.width() + (age * 3.0 + a * TAU).sin() * 16.0, area.top() + fall);
        let fade = ((CONFETTI_SECS - age) / 0.8).clamp(0.0, 1.0);
        let color = if i % 9 == 8 { ACCENT } else { SEAT_COLORS[i as usize % 8] };
        let pose = Pose { center: spot, width: 1.0, angle: age * 4.0 * (b - 0.5) + a * TAU, open: (age * 5.0 + b * TAU).cos().abs().max(0.15), strength: fade };
        pose.block(painter, Rect::from_center_size(Pos2::ZERO, vec2(12.0, 8.0)), 1.0, color, Stroke::NONE);
    }
}

/// Face-down cards drifting behind the main menu.
pub fn drifting_cards(painter: &Painter, area: Rect, time: f64) {
    for i in 0..9 {
        let n = i as f32;
        let lane = [0.06, 0.93, 0.16, 0.84, 0.03, 0.97, 0.22, 0.78, 0.5][i];
        let speed = 0.012 + 0.004 * (n * 1.7).sin();
        let rise = (1.0 - (time as f32 * speed + n * 0.377).fract()) * 1.5 - 0.25;
        let sway = (time as f32 * 0.35 + n).sin();
        let spot = pos2(area.left() + area.width() * lane + sway * 12.0, area.top() + area.height() * rise);
        card_back(painter, Pose::new(spot, 78.0 + 26.0 * (n * 2.3).sin()).turned(0.35 * (n * 1.9).sin() + sway * 0.08).faded(0.5));
    }
}

// ------------------------------------------------------------------ Buttons

/// A thick button that sinks when pressed.
pub struct Chunky {
    text: String,
    color: Color32,
    size: Vec2,
    font: f32,
}

impl Chunky {
    pub fn new(text: &str, color: Color32) -> Self {
        Self { text: text.to_string(), color, size: vec2(150.0, 42.0), font: 17.0 }
    }

    pub fn min_size(self, size: Vec2) -> Self {
        Self { size, ..self }
    }

    pub fn font(self, font: f32) -> Self {
        Self { font, ..self }
    }
}

impl Widget for Chunky {
    fn ui(self, ui: &mut Ui) -> Response {
        const DEPTH: f32 = 5.0;
        let galley = ui.painter().layout_no_wrap(self.text.clone(), heavy(self.font), BG);
        let size = vec2(self.size.x.max(galley.size().x + 32.0), self.size.y.max(galley.size().y + 14.0) + DEPTH);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &self.text));
        let sink = if response.is_pointer_button_down_on() { DEPTH - 1.0 } else { 0.0 };
        let lit = response.hovered() || response.has_focus();
        let radius = CornerRadius::same((self.size.y * 0.3).min(16.0) as u8);
        let base = Rect::from_min_max(rect.min + vec2(0.0, DEPTH), rect.max);
        let top = Rect::from_min_max(rect.min, rect.max - vec2(0.0, DEPTH)).translate(vec2(0.0, sink));
        ui.painter().rect_filled(base, radius, blend(self.color, Color32::BLACK, 0.5));
        ui.painter().rect_filled(top, radius, if lit { blend(self.color, Color32::WHITE, 0.25) } else { self.color });
        // A strip of light along the top.
        let shine = Rect::from_min_max(top.min + vec2(8.0, 3.0), pos2(top.right() - 8.0, top.top() + 5.5));
        ui.painter().rect_filled(shine, CornerRadius::same(2), Color32::from_white_alpha(70));
        if response.has_focus() {
            ui.painter().rect_stroke(top.expand(2.0), radius, Stroke::new(2.0, TEXT), StrokeKind::Outside);
        }
        ui.painter().galley(top.center() - galley.size() / 2.0, galley, BG);
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }
}

/// A see-through panel that sits on the table.
pub fn plate_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL.gamma_multiply(0.94))
        .stroke(Stroke::new(2.0, Color32::from_rgb(0x2C, 0x3D, 0x49)))
        .corner_radius(18)
        .inner_margin(16)
        .shadow(epaint::Shadow { offset: [0, 6], blur: 16, spread: 0, color: Color32::from_black_alpha(110) })
}

/// Seconds left, as a ring that empties.
pub fn timer(ui: &mut Ui, left: f32, length: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
    let color = if left <= 10.0 { CORAL } else { ACCENT };
    let part = (left / length.max(1.0)).clamp(0.0, 1.0);
    ui.painter().circle(rect.center(), 21.0, BG, Stroke::new(5.0, Color32::from_rgb(0x2C, 0x3D, 0x49)));
    let steps = (part * 48.0).ceil() as usize;
    let points = (0..=steps).map(|i| rect.center() + Vec2::angled(-PI / 2.0 + part * TAU * i as f32 / steps.max(1) as f32) * 21.0).collect();
    ui.painter().add(Shape::line(points, Stroke::new(5.0, color)));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, format!("{:.0}", left.ceil()), heavy(15.0), color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyone_fits_around_the_table_at_any_size() {
        for size in [vec2(780.0, 430.0), vec2(1040.0, 600.0), vec2(2300.0, 1150.0)] {
            let area = Rect::from_min_size(pos2(10.0, 50.0), size);
            for count in 0..=11 {
                let seats = seats(area, count);
                assert_eq!(seats.cards.len(), count);
                assert!(seats.middle.width() > 300.0 && seats.middle.height() > 200.0, "{count} at {size}: {:?}", seats.middle);
                for (i, card) in seats.cards.iter().enumerate() {
                    let whole = card.rect().union(card.rect().translate(vec2(0.0, PLATE)));
                    assert!(area.expand(4.0).contains_rect(whole), "{count} at {size}: seat {i} is off the table");
                    for other in &seats.cards[..i] {
                        let gap = other.rect().union(other.rect().translate(vec2(0.0, PLATE)));
                        assert!(!whole.shrink(1.0).intersects(gap.shrink(1.0)), "{count} at {size}: seat {i} overlaps");
                    }
                }
            }
        }
    }
}
