//! The friends list window, and the pop-ups for invitations and requests.

use crate::app::{primary, ACCENT, BG, CORAL, GREEN, HOVER, MUTED, RAISED, TEXT};
use crate::art::{art, heading, heavy, semibold};
use crate::table::{initials, plate_frame, seat_color, Chunky};
use eframe::egui::{self, vec2, Align, Align2, Button, Color32, Frame, Layout, Margin, RichText, ScrollArea, Sense, TextEdit, Ui};
use identity_crisis::friends::{Friends, Overview, Place, Row, State, Status};
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct FriendsWindow {
    pub open: bool,
    /// The box for pasting a friend code.
    code: String,
    message: Option<(String, Color32)>,
    /// When each friend was last invited, so the button can say so.
    invited: HashMap<String, Instant>,
    /// How much news has been shown already.
    news: u64,
}

/// How many friends are online.
pub fn online(overview: &Overview) -> usize {
    overview.rows.iter().filter(|r| matches!(r.state, State::Online(_))).count()
}

/// The name of the button that opens the window.
pub fn button_text(overview: &Overview) -> String {
    match online(overview) {
        0 => "Friends".into(),
        n => format!("Friends ({n})"),
    }
}

impl FriendsWindow {
    /// True once for each new request or invitation.
    pub fn has_news(&mut self, overview: &Overview) -> bool {
        std::mem::replace(&mut self.news, overview.news) < overview.news
    }

    /// Draws everything. Returns the lobby code of a game to join, if the
    /// player picked one. `here` is the game they're in now.
    pub fn show(&mut self, ctx: &egui::Context, friends: &Friends, overview: &Overview, here: Option<&Place>, joining: &str) -> Option<String> {
        let mut join = self.pop_ups(ctx, friends, overview, joining);
        if !self.open {
            return join;
        }
        let height = (ctx.content_rect().height() - 150.0).clamp(300.0, 620.0);
        egui::Area::new(egui::Id::unique("friends")).order(egui::Order::Foreground).anchor(Align2::RIGHT_TOP, vec2(-16.0, 66.0)).show(ctx, |ui| {
            plate_frame().show(ui, |ui| {
                ui.set_width(350.0);
                ui.horizontal(|ui| {
                    heading(ui, &art().lobby, "Friends");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            self.open = false;
                        }
                    });
                });
                match &overview.status {
                    Status::Ready => {}
                    Status::Connecting => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Going online").color(MUTED));
                        });
                    }
                    Status::Failed(why) => drop(ui.label(RichText::new(why).color(CORAL))),
                }
                ScrollArea::vertical().max_height(height - 170.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 6.0);
                    if overview.rows.is_empty() {
                        ui.label(RichText::new("No friends yet. In any game, click the ... on someone's card and choose Add friend. Or swap friend codes below.").color(MUTED));
                    }
                    for row in &overview.rows {
                        if let Some(code) = self.row(ui, friends, row, here) {
                            join = Some(code);
                        }
                    }
                });
                ui.separator();
                self.add_by_code(ui, friends);
            });
        });
        join
    }

    fn row(&mut self, ui: &mut Ui, friends: &Friends, row: &Row, here: Option<&Place>) -> Option<String> {
        let mut join = None;
        Frame::new().fill(RAISED).corner_radius(12).inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (spot, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
                let here_now = matches!(row.state, State::Online(_));
                let number = u64::from_str_radix(row.id.get(..4).unwrap_or("0"), 16).unwrap_or(0);
                let color = if here_now { seat_color(number) } else { HOVER };
                ui.painter().circle_filled(spot.center(), 16.0, color);
                ui.painter().text(spot.center(), Align2::CENTER_CENTER, initials(&row.name), heavy(13.0), if here_now { BG } else { MUTED });
                if here_now {
                    ui.painter().circle(spot.right_bottom() - vec2(5.0, 5.0), 5.5, GREEN, egui::Stroke::new(2.0, RAISED));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.actions(ui, friends, row, here, &mut join);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let name = RichText::new(&row.name).font(semibold(15.0)).color(if here_now { TEXT } else { MUTED });
                        ui.add(egui::Label::new(name).truncate());
                        ui.add(egui::Label::new(RichText::new(doing(&row.state, here)).size(12.5).color(MUTED)).truncate());
                    });
                });
            });
        });
        join
    }

    /// The buttons beside a friend, from right to left.
    fn actions(&mut self, ui: &mut Ui, friends: &Friends, row: &Row, here: Option<&Place>, join: &mut Option<String>) {
        let small = |text: &str, color| Chunky::new(text, color).min_size(vec2(56.0, 28.0)).font(13.5);
        if row.state == State::Request {
            if ui.button("Decline").clicked() {
                friends.remove(&row.id);
            }
            if ui.add(small("Accept", GREEN)).clicked() {
                self.report(friends.add(&row.id, &row.name), "");
            }
            return;
        }
        ui.menu_button("...", |ui| {
            let text = if row.state == State::Waiting { "Cancel request" } else { "Remove friend" };
            if ui.button(text).clicked() {
                friends.remove(&row.id);
                ui.close();
            }
        });
        let State::Online(place) = &row.state else { return };
        let together = here.zip(place.as_ref()).is_some_and(|(mine, theirs)| mine.code == theirs.code);
        if together {
            return;
        }
        if let Some(place) = place {
            if ui.add(small("Join", GREEN)).clicked() {
                *join = Some(place.code.clone());
            }
        }
        if here.is_some() {
            let lately = self.invited.get(&row.id).is_some_and(|at| at.elapsed() < Duration::from_secs(8));
            let text = if lately { "Invited" } else { "Invite" };
            if ui.add_enabled(!lately, small(text, seat_color(5))).clicked() && friends.invite(&row.id) {
                self.invited.insert(row.id.clone(), Instant::now());
            }
        }
    }

    fn add_by_code(&mut self, ui: &mut Ui, friends: &Friends) {
        ui.horizontal(|ui| {
            ui.set_min_height(34.0);
            ui.label(RichText::new("Your friend code").color(MUTED));
            ui.label(RichText::new(friends.code()).font(heavy(20.0)).color(ACCENT));
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(friends.code());
                self.message = Some(("Copied.".into(), GREEN));
            }
        });
        ui.horizontal(|ui| {
            let field = TextEdit::singleline(&mut self.code).hint_text("Type a friend's code").desired_width(232.0).margin(8);
            let field = ui.add(field);
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = !self.code.trim().is_empty();
            let clicked = ui.add_enabled(ready, primary("Add").min_size(vec2(70.0, 34.0)).font(15.0)).clicked();
            if ready && (enter || clicked) {
                let result = if friends.my_name().is_empty() {
                    Err("Save your name on the main menu first, so they know who's asking.".into())
                } else {
                    friends.add_code(&self.code)
                };
                if result.is_ok() {
                    self.code.clear();
                }
                self.report(result, "Request sent. They'll see it when they're online.");
            }
        });
        if let Some((text, color)) = &self.message {
            ui.label(RichText::new(text).size(13.5).color(*color));
        }
    }

    fn report(&mut self, result: Result<(), String>, done: &str) {
        self.message = match result {
            Ok(()) => (!done.is_empty()).then(|| (done.to_string(), GREEN)),
            Err(why) => Some((why, CORAL)),
        };
    }

    /// Invitations and requests, which show on every screen.
    fn pop_ups(&mut self, ctx: &egui::Context, friends: &Friends, overview: &Overview, joining: &str) -> Option<String> {
        let mut join = None;
        let requests: Vec<&Row> = overview.rows.iter().filter(|r| r.state == State::Request).take(2).collect();
        // The window already lists requests.
        let requests = if self.open { Vec::new() } else { requests };
        if overview.invitations.is_empty() && requests.is_empty() {
            return None;
        }
        // Keeps checking, so old invitations go away.
        ctx.request_repaint_after(Duration::from_secs(1));
        egui::Area::new(egui::Id::unique("friend news")).order(egui::Order::Foreground).anchor(Align2::CENTER_TOP, vec2(0.0, 66.0)).show(ctx, |ui| {
            let button = |text: &str| Chunky::new(text, GREEN).min_size(vec2(80.0, 34.0)).font(15.0);
            let pop_up = |ui: &mut Ui, text: String, buttons: &mut dyn FnMut(&mut Ui)| {
                plate_frame().fill(BG).stroke(egui::Stroke::new(3.0, ACCENT)).inner_margin(14).show(ui, |ui| {
                    ui.set_width(360.0);
                    ui.label(RichText::new(text).font(semibold(17.0)));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| buttons(ui));
                });
                ui.add_space(6.0);
            };
            for invitation in overview.invitations.iter().rev().take(3) {
                pop_up(ui, format!("{} invited you to a game", invitation.name), &mut |ui| {
                    if ui.add(button(joining)).clicked() {
                        friends.dismiss(invitation);
                        join = Some(invitation.code.clone());
                    }
                    if ui.add(Button::new("Not now").min_size(vec2(80.0, 36.0))).clicked() {
                        friends.dismiss(invitation);
                    }
                });
            }
            for row in requests {
                pop_up(ui, format!("{} wants to be friends", row.name), &mut |ui| {
                    if ui.add(button("Accept")).clicked() {
                        self.report(friends.add(&row.id, &row.name), "");
                    }
                    if ui.add(Button::new("Decline").min_size(vec2(80.0, 36.0))).clicked() {
                        friends.remove(&row.id);
                    }
                });
            }
        });
        join
    }
}

fn doing(state: &State, here: Option<&Place>) -> String {
    match state {
        State::Request => "New request".into(),
        State::Waiting => "Hasn't answered yet".into(),
        State::Offline => "Offline".into(),
        State::Online(None) => "Online".into(),
        State::Online(Some(place)) if here.is_some_and(|h| h.code == place.code) => "In your game".into(),
        State::Online(Some(place)) => {
            format!("{} ({})", if place.started { "Playing" } else { "In lobby" }, place.players)
        }
    }
}
