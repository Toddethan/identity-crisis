//! Emotes: a face that pops up on a player's card for everyone to see.

use crate::app::{ACCENT, BG, HOVER, MUTED, PANEL, RAISED, TEXT};
use crate::art::{art, semibold};
use crate::screens::Session;
use crate::sound::{self, Effect};
use crate::table::{animate, name_plate, plate_frame, seat_color, Pose};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, Key, Mesh, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use identity_crisis::game::{Phase, PlayerId, View};
use identity_crisis::net::{ToServer, EMOTES};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// In the same order as the pictures in `assets/emotes.webp`.
const NAMES: [&str; EMOTES as usize] = ["Ha ha", "Hmm", "No way", "Easy", "Oh no", "Grr", "Love it", "Hurry up"];
const KEYS: [Key; EMOTES as usize] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8];
/// Seconds an emote stays up.
const SECS: f32 = 2.8;
/// A little longer than the host's limit, so none get lost on the way.
const GAP: Duration = Duration::from_millis(800);

struct Shown {
    player: PlayerId,
    emote: u8,
    at: Instant,
}

#[derive(Default)]
pub struct Emotes {
    shown: Vec<Shown>,
    sent: Option<Instant>,
    /// Where each player's card is on this screen.
    pub spots: HashMap<PlayerId, Pose>,
}

impl Emotes {
    /// Puts up an emote, in place of the last one from the same player.
    pub fn show(&mut self, player: PlayerId, emote: u8) {
        if emote < EMOTES {
            self.shown.retain(|s| s.player != player);
            self.shown.push(Shown { player, emote, at: Instant::now() });
            sound::play_at(Effect::Emote, 0.0, 0.8, 0.0);
        }
    }
}

/// How an emote moves: its shift as a part of its size, its tilt and its scale.
fn motion(emote: u8, age: f32) -> (Vec2, f32, f32) {
    // Springs up a little too big, then settles.
    let t = (age / 0.28).min(1.0) - 1.0;
    let pop = 1.0 + 2.9 * t.powi(3) + 1.9 * t.powi(2);
    let (shift, tilt, scale) = match emote {
        0 => (vec2(0.0, -0.12 * (age * 9.0).sin().abs()), 0.06 * (age * 9.0).sin(), 1.0),
        1 => (Vec2::ZERO, 0.17 * (age * 2.6).sin(), 1.0),
        2 => (vec2(0.035 * (age * 34.0).sin() * (1.0 - age).max(0.0), 0.0), 0.0, 1.0 + 0.16 * (1.0 - age).max(0.0)),
        3 => (Vec2::ZERO, -0.14 * (age * 2.0).min(1.0), 1.0),
        4 => (vec2(0.05 * (age * 4.0).sin(), 0.03 * age), 0.05 * (age * 4.0).sin(), 1.0),
        5 => (vec2(0.035 * (age * 38.0).sin(), 0.0), 0.0, 1.04),
        6 => (Vec2::ZERO, 0.0, 1.0 + 0.11 * (age * 5.5).sin().powi(4)),
        _ => (vec2(0.0, 0.04 * (age * 2.4).sin()), 0.2 * (age * 1.7).sin(), 1.0),
    };
    (shift, tilt, scale * pop.max(0.0))
}

fn paint(painter: &Painter, emote: u8, center: Pos2, side: f32, tilt: f32, strength: f32) {
    let step = 1.0 / f32::from(EMOTES);
    let left = f32::from(emote) * step;
    let uv = Rect::from_min_max(pos2(left, 0.0), pos2(left + step, 1.0));
    let mut mesh = Mesh::with_texture(art().emotes.id());
    mesh.add_rect_with_uv(Rect::from_center_size(center, Vec2::splat(side)), uv, Color32::WHITE.gamma_multiply(strength));
    mesh.rotate(egui::emath::Rot2::from_angle(tilt), center);
    painter.add(egui::Shape::mesh(mesh));
}

/// The round button that opens the choices.
pub fn button(ui: &mut Ui, session: &mut Session, view: &View) {
    if !view.emotes {
        return;
    }
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Emotes"));
    let lit = response.hovered() || response.has_focus();
    let edge = if lit { ACCENT } else { HOVER };
    ui.painter().circle(rect.center(), 21.0, if lit { HOVER } else { RAISED }, Stroke::new(2.0, edge));
    paint(ui.painter(), 0, rect.center(), if lit { 36.0 } else { 32.0 }, 0.0, 1.0);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let picked = egui::Popup::menu(&response).frame(plate_frame().fill(PANEL).inner_margin(10)).show(|ui| {
        let mut picked = None;
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        egui::Grid::new("emotes").num_columns(4).spacing(vec2(6.0, 6.0)).show(ui, |ui| {
            for emote in 0..EMOTES {
                if choice(ui, emote).clicked() {
                    picked = Some(emote);
                }
                if emote % 4 == 3 {
                    ui.end_row();
                }
            }
        });
        picked
    });
    if let Some(emote) = picked.and_then(|p| p.inner) {
        send(session, emote);
    }
}

fn choice(ui: &mut Ui, emote: u8) -> Response {
    let name = NAMES[emote as usize];
    let (rect, response) = ui.allocate_exact_size(vec2(82.0, 92.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let lit = response.hovered() || response.has_focus();
    if lit {
        ui.painter().rect(rect, CornerRadius::same(12), HOVER, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
    }
    let middle = pos2(rect.center().x, rect.top() + 38.0);
    paint(ui.painter(), emote, middle, if lit { 68.0 } else { 60.0 }, 0.0, 1.0);
    ui.painter().text(rect.left_top() + vec2(6.0, 4.0), Align2::LEFT_TOP, emote + 1, semibold(12.0), MUTED);
    ui.painter().text(pos2(middle.x, rect.bottom() - 12.0), Align2::CENTER_CENTER, name, semibold(13.0), TEXT);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn send(session: &mut Session, emote: u8) {
    if session.emotes.sent.is_none_or(|at| at.elapsed() >= GAP) {
        session.emotes.sent = Some(Instant::now());
        session.client.send(ToServer::Emote(emote));
    }
}

/// Draws the emotes that are up, over the rest of the screen, and listens for
/// the number keys.
pub fn layer(ui: &mut Ui, session: &mut Session, view: &View) {
    let area = ui.max_rect();
    if view.emotes {
        // During a round the button is beside the guess box instead.
        if view.phase != Phase::Playing {
            let corner = Rect::from_min_size(area.max - vec2(56.0, 58.0), Vec2::splat(44.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(corner), |ui| button(ui, session, view));
        }
        let typing = ui.ctx().text_edit_focused();
        let pressed = ui.input(|i| KEYS.iter().position(|k| i.modifiers.is_none() && i.key_pressed(*k)));
        if let Some(emote) = pressed.filter(|_| !typing) {
            egui::Popup::close_all(ui.ctx());
            send(session, emote as u8);
        }
    }

    session.emotes.shown.retain(|s| s.at.elapsed().as_secs_f32() < SECS);
    if session.emotes.shown.is_empty() {
        return;
    }
    animate(ui.ctx());
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("emotes")));
    let mut loose = 0.0;
    for s in &session.emotes.shown {
        let Some(player) = view.players.iter().find(|p| p.id == s.player) else { continue };
        let age = s.at.elapsed().as_secs_f32();
        let fade = ((SECS - age) / 0.3).min(1.0);
        let (center, side) = match session.emotes.spots.get(&s.player) {
            Some(card) => (card.center - vec2(0.0, card.width * 0.16), (card.width * 0.8).clamp(72.0, 150.0)),
            // Their card isn't on this screen, so it goes in the corner with their name.
            None => {
                let card = Pose::new(pos2(area.left() + 70.0 + loose, area.bottom() - 170.0), 84.0);
                loose += 112.0;
                name_plate(&painter, card, &player.name, session.avatars.get(&player.id), seat_color(player.id), player.id == view.you);
                (card.center + vec2(0.0, 14.0), 84.0)
            }
        };
        let (shift, tilt, scale) = motion(s.emote, age);
        let center = center + shift * side - vec2(0.0, (1.0 - fade) * 18.0);
        // A soft shadow lifts it off the picture behind.
        painter.circle_filled(center + vec2(0.0, 3.0), side * 0.4 * scale, BG.gamma_multiply(0.35 * fade));
        paint(&painter, s.emote, center, side * scale, tilt, fade);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_a_picture_for_every_emote() {
        let strip = image::load_from_memory(include_bytes!("../assets/emotes.webp")).unwrap();
        assert_eq!(strip.width(), strip.height() * u32::from(EMOTES));
    }

    #[test]
    fn emotes_start_small_and_stay_near_the_card() {
        for emote in 0..EMOTES {
            assert!(motion(emote, 0.0).2 < 0.1);
            for step in 0..280 {
                let (shift, tilt, scale) = motion(emote, step as f32 / 100.0);
                assert!(shift.length() < 0.2 && tilt.abs() < 0.3 && (0.0..1.4).contains(&scale), "{emote} at {step}: {scale}");
            }
        }
    }
}
