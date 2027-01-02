//! What players see once they're in a game: lobby, table, results.

use crate::app::{paint_portrait, primary, Setup, ACCENT, BG, CORAL, GOLD, GREEN, HOVER, MUTED, RAISED, TEXT};
use crate::art::{art, heading, heavy, paint_icon, semibold};
use crate::emotes::{self, Emotes};
use crate::sound::{self, Effect, Track};
use crate::table::{
    self, animate, bubble, card_back, card_back_of, card_turning, coin, confetti, ease, name_plate, plate_frame, progress, ribbon, room,
    seat_color, seats, turn_glow, Chunky, Face, Pose, BUBBLE_SECS, CONFETTI_SECS, TALL,
};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Button, Color32, CornerRadius, FontId, Frame, Layout, Margin, Rect, RichText, ScrollArea,
    Sense, Stroke, TextEdit, TextureHandle, Ui, UiBuilder,
};
use identity_crisis::bots::Bots;
use identity_crisis::friends::Friends;
use identity_crisis::characters::{Category, Character, Group, Question};
use identity_crisis::game::{Ending, Entry, Mode, Phase, Player, PlayerId, View, HINT_COST};
use identity_crisis::net::{Client, Server, ToServer, AVATAR_GAP};
use identity_crisis::online::{Invite, Status};
use identity_crisis::pictures;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A game this player is connected to, or connecting to.
pub struct Session {
    pub client: Client,
    /// Present in a test game.
    pub bots: Option<Bots>,
    /// Present on the host's computer. Dropping it closes the game. It goes
    /// before the invite, so internet players hear the goodbye.
    pub server: Option<Server>,
    pub invite: Option<Invite>,
    pub categories: Vec<Category>,
    friends: Option<Arc<Friends>>,
    /// The host clicked Invite friends.
    pub invite_friends: bool,
    /// What rounds can be about. Only the host has this.
    groups: Vec<Group>,
    /// The category chosen for each round of this game. `None` is random.
    plan: Vec<Option<String>>,
    pub view: Option<View>,
    turn_ends: Option<Instant>,
    /// The full length of this turn in seconds, for the timer ring.
    turn_length: f32,
    /// The last second of my turn that ticked.
    ticked: u32,
    /// Characters this player has been shown.
    pub cards: HashMap<usize, Character>,
    pub gallery: Gallery,
    pub board: Board,
    pub emotes: Emotes,
    /// Players' own pictures.
    pub avatars: HashMap<PlayerId, TextureHandle>,
    /// The picture last sent to the host, and when.
    shared: (Option<String>, Option<Instant>),
    /// When the current screen or round began, for dealing and flipping.
    began: Instant,
    bubbles: Vec<Bubble>,
    /// When each player got their answer, for turning over my own card.
    solved_at: HashMap<PlayerId, Instant>,
}

struct Bubble {
    player: PlayerId,
    words: String,
    good: bool,
    said: Instant,
}

/// This player's own things. Cleared each round.
#[derive(Default)]
pub struct Board {
    round: u32,
    /// Whose character is on show. `None` means your own.
    focus: Option<PlayerId>,
    guess: String,
    pub notice: Option<String>,
    /// Answers noted from suggested questions: the question, and yes or no.
    known: Vec<(String, bool)>,
    notes: String,
    suggestion: Option<usize>,
    /// The hint is popped up.
    hint_open: bool,
    suggested: HashSet<usize>,
    show_answers: bool,
    /// The picture is showing at full size.
    enlarged: bool,
}

/// Pictures received from the host.
#[derive(Default)]
pub struct Gallery {
    pub waiting: VecDeque<usize>,
    pub busy: bool,
    pub textures: HashMap<usize, TextureHandle>,
}

impl Gallery {
    pub fn ask_for_next(&mut self, client: &Client) {
        if !self.busy {
            if let Some(character) = self.waiting.pop_front() {
                self.busy = true;
                client.send(ToServer::Picture(character));
            }
        }
    }
}

impl Session {
    pub fn new(client: Client, server: Option<Server>, invite: Option<Invite>, bots: Option<Bots>) -> Self {
        Self {
            client,
            bots,
            server,
            invite,
            categories: Vec::new(),
            friends: None,
            invite_friends: false,
            groups: Vec::new(),
            plan: Vec::new(),
            view: None,
            turn_ends: None,
            turn_length: 0.0,
            ticked: 0,
            cards: HashMap::new(),
            gallery: Gallery::default(),
            board: Board::default(),
            emotes: Emotes::default(),
            avatars: HashMap::new(),
            shared: (None, None),
            began: Instant::now(),
            bubbles: Vec::new(),
            solved_at: HashMap::new(),
        }
    }

    pub fn with_friends(self, friends: &Arc<Friends>) -> Self {
        Self { friends: Some(friends.clone()), ..self }
    }

    pub fn with_groups(self, groups: Vec<Group>) -> Self {
        Self { groups, ..self }
    }

    /// Takes in the latest state.
    pub fn update(&mut self, view: View, ctx: &egui::Context) {
        let old = self.view.take();
        self.play_changes(old.as_ref(), &view);
        if view.phase == Phase::Playing
            && (view.round != self.board.round || old.as_ref().is_none_or(|v| matches!(v.phase, Phase::Lobby | Phase::Final)))
        {
            self.board = Board { round: view.round, ..Default::default() };
        }
        if old.as_ref().is_none_or(|v| v.phase != view.phase || v.round != view.round) {
            self.began = Instant::now();
            self.bubbles.clear();
            self.solved_at.clear();
        }
        if let Some(old) = old.as_ref().filter(|v| v.round == view.round) {
            self.hear(view.log.get(old.log.len()..).unwrap_or_default(), &view);
        }
        let new_turn = old.as_ref().is_none_or(|v| v.turn != view.turn || v.phase != view.phase);
        if new_turn {
            // Show whoever is asking, since they're who you need to answer.
            self.board.focus = view.turn.filter(|t| *t != view.you);
            self.board.notice = None;
            self.board.suggestion = None;
            self.board.enlarged = false;
            self.turn_length = view.turn_ms_left.map_or(0.0, |ms| ms as f32 / 1000.0);
        }
        let mine = view.turn == Some(view.you);
        let started = mine && old.as_ref().is_none_or(|v| v.turn != Some(v.you) || v.round != view.round);
        if started && !ctx.input(|i| i.focused) {
            // Flashes the taskbar button.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        }
        let hint = |v: &View| v.players.iter().find(|p| p.id == v.you).and_then(|p| p.hint.clone());
        if view.phase == Phase::Playing && hint(&view).is_some() && old.as_ref().is_none_or(|v| hint(v).is_none()) {
            self.board.hint_open = true;
            self.board.suggestion = None;
            sound::play_at(Effect::Flip, 0.0, 1.0, -0.3);
        }
        self.turn_ends = view.turn_ms_left.map(|ms| Instant::now() + Duration::from_millis(ms));
        self.view = Some(view);
    }

    /// Keeps the host up to date with this player's own picture.
    pub fn share_avatar(&mut self, picture: Option<String>, ctx: &egui::Context) {
        if picture == self.shared.0 || !self.view.as_ref().is_some_and(|v| v.avatars) {
            return;
        }
        // A little longer than the host's limit, so the last change always counts.
        let gap = AVATAR_GAP + Duration::from_millis(500);
        match self.shared.1.map(|at| at.elapsed()).filter(|age| *age < gap) {
            Some(age) => ctx.request_repaint_after(gap - age),
            None => {
                self.client.send(ToServer::Avatar(picture.clone()));
                self.shared = (picture, Some(Instant::now()));
            }
        }
    }

    pub fn show_avatar(&mut self, player: PlayerId, jpeg: Option<String>, ctx: &egui::Context) {
        match jpeg.and_then(|j| avatar_texture(ctx, &j)) {
            Some(texture) => drop(self.avatars.insert(player, texture)),
            None => drop(self.avatars.remove(&player)),
        }
    }

    /// The music for this screen.
    pub fn music(&self) -> Option<Track> {
        match self.view.as_ref().map(|v| v.phase) {
            Some(Phase::Playing | Phase::Reveal) => Some(Track::Game),
            // Leaves the fanfare to itself.
            Some(Phase::Final) if self.began.elapsed().as_secs_f32() < 4.6 => None,
            _ => Some(Track::Menu),
        }
    }

    /// Plays the sounds for whatever is different now.
    fn play_changes(&self, old: Option<&View>, view: &View) {
        let new_screen = old.is_none_or(|v| v.phase != view.phase || v.round != view.round);
        if new_screen {
            sound::cancel_waiting();
            match view.phase {
                Phase::Playing => {
                    // In step with the dealing in `playing`.
                    let others = others(view);
                    let last = (others.len() as f32 - 1.0).max(1.0);
                    for (i, p) in others.iter().enumerate() {
                        let (wait, side) = (i as f32 * DEAL_GAP, i as f32 / last * 1.2 - 0.6);
                        sound::play_at(Effect::Deal, wait + 0.1, 0.8, side);
                        if view.mode == Mode::Voice && p.playing {
                            sound::play_at(Effect::Flip, wait + 0.5, 0.6, side);
                        }
                    }
                }
                Phase::Reveal => {
                    let cards = if view.mode == Mode::Computer { 1 } else { view.players.iter().filter(|p| p.playing).count() };
                    for i in 0..cards {
                        sound::play_at(Effect::Flip, REVEAL_WAIT + i as f32 * REVEAL_GAP + 0.1, 1.0, 0.0);
                    }
                }
                Phase::Final => sound::play(Effect::Fanfare),
                Phase::Lobby => {}
            }
        }
        let Some(old) = old else { return };
        if view.players.iter().any(|p| old.players.iter().all(|o| o.id != p.id)) {
            sound::play(Effect::Join);
        } else if old.players.iter().any(|o| view.players.iter().all(|p| p.id != o.id)) {
            sound::play(Effect::Leave);
        }
        if view.phase == Phase::Playing && (new_screen || old.turn != view.turn) {
            // After the deal, so the first turn isn't lost under it.
            let wait = if new_screen { 0.9 + view.players.len() as f32 * DEAL_GAP } else { 0.0 };
            if view.turn == Some(view.you) {
                sound::play_at(Effect::Turn, wait, 1.0, 0.0);
            } else if !new_screen {
                sound::play(Effect::Pass);
            }
        }
    }

    /// Turns what just happened into speech bubbles.
    fn hear(&mut self, news: &[Entry], view: &View) {
        for entry in news {
            let (name, words, good) = match entry {
                Entry::Asked { player, question, answer } => {
                    let question = self.question(*question).map_or("", |q| &q.text);
                    (player, format!("{question} {}", if *answer { "Yes" } else { "No" }), *answer)
                }
                Entry::Wrong { player, guess } => (player, format!("Am I {guess}?"), false),
                Entry::Solved { player, points } => (player, format!("Got it! +{points}"), true),
                Entry::Note(_) => continue,
            };
            let Some(player) = view.players.iter().find(|p| &p.name == name).map(|p| p.id) else { continue };
            let mine = player == view.you;
            match entry {
                Entry::Solved { .. } => {
                    self.solved_at.insert(player, Instant::now());
                    sound::play(if mine { Effect::Win } else { Effect::Solved });
                }
                Entry::Wrong { .. } => sound::play_at(Effect::Wrong, 0.0, if mine { 1.0 } else { 0.5 }, 0.0),
                _ => {}
            }
            self.say(player, words, good);
        }
    }

    fn say(&mut self, player: PlayerId, words: String, good: bool) {
        self.bubbles.retain(|b| b.player != player);
        self.bubbles.push(Bubble { player, words, good, said: Instant::now() });
    }

    fn question(&self, number: usize) -> Option<&Question> {
        self.categories.iter().flat_map(|c| &c.questions).nth(number)
    }

    fn picture(&self, character: usize) -> Option<&TextureHandle> {
        self.gallery.textures.get(&character)
    }

    fn name(&self, character: usize) -> &str {
        self.cards.get(&character).map_or("", |c| &c.name)
    }

    /// The front of a player's card, if this player may see it.
    fn face(&self, player: &Player) -> Option<Face<'_>> {
        let character = player.character.filter(|c| player.playing && self.cards.contains_key(c))?;
        Some(Face { texture: self.picture(character), name: self.name(character), color: seat_color(player.id) })
    }
}

pub fn avatar_texture(ctx: &egui::Context, jpeg: &str) -> Option<TextureHandle> {
    let picture = pictures::decode_avatar(jpeg)?;
    let image = egui::ColorImage::from_rgba_unmultiplied([picture.width() as usize, picture.height() as usize], &picture);
    let options = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    Some(ctx.load_texture("avatar", image, options))
}

/// Seconds between cards being dealt.
const DEAL_GAP: f32 = 0.09;
/// Seconds before the first card turns over in the results, and between cards.
const REVEAL_WAIT: f32 = 0.35;
const REVEAL_GAP: f32 = 0.25;

/// Everyone else, in the order their turns come after this player's.
fn others(view: &View) -> Vec<Player> {
    let me = view.players.iter().position(|p| p.id == view.you).unwrap_or(0);
    let n = view.players.len();
    (1..n).map(|step| view.players[(me + step) % n].clone()).collect()
}

/// The small menu on someone's card: adding them as a friend, and for the host,
/// removing them.
fn card_menu(ui: &mut Ui, session: &Session, p: &Player, card: Pose, host: bool) {
    let friend = session.friends.as_ref().zip(p.friend.as_ref());
    if !host && friend.is_none() {
        return;
    }
    let spot = Rect::from_center_size(card.rect().right_top() + vec2(-10.0, 10.0), vec2(28.0, 24.0));
    ui.scope_builder(UiBuilder::new().max_rect(spot).id_salt(("menu", p.id)), |ui| {
        ui.spacing_mut().button_padding = vec2(6.0, 2.0);
        ui.menu_button(RichText::new("...").size(14.0), |ui| {
            if let Some((friends, code)) = friend {
                if friends.knows(code) {
                    ui.label(RichText::new(format!("{} is on your friends list", p.name)).color(MUTED));
                } else if ui.button("Add friend").clicked() {
                    // Can only fail if the list is full, which the window explains.
                    let _ = friends.add(code, &p.name);
                    ui.close();
                }
            }
            if host {
                ui.separator();
                ui.label(format!("Remove {} from the game?", p.name));
                if ui.button("Remove player").clicked() {
                    session.client.send(ToServer::Remove(p.id));
                    ui.close();
                }
            }
        });
    });
}

/// Makes a card clickable and lifts it under the pointer.
fn touch(ui: &Ui, card: Pose, name: &str, id: PlayerId) -> (Pose, bool) {
    let response = ui.interact(card.rect(), ui.scope_id().with(("card", id)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, name));
    let lift = ui.ctx().animate_bool(response.id, response.hovered() || response.has_focus());
    let clicked = response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    if clicked {
        sound::play_at(Effect::Flip, 0.0, 0.7, 0.0);
    }
    (Pose { center: card.center - vec2(0.0, 7.0 * lift), width: card.width * (1.0 + 0.04 * lift), ..card }, clicked)
}

// -------------------------------------------------------------- Notes panel

/// Right-hand panel: what this player has worked out, and what has happened.
pub fn notes(ui: &mut Ui, session: &mut Session, view: &View) {
    let part = ui.available_height() / 3.0;
    let board = &mut session.board;
    heading(ui, &art().clue, "What I know");
    let known = part * 1.2 - 44.0;
    ScrollArea::vertical().id_salt("known").max_height(known).min_scrolled_height(known).auto_shrink([false, false]).show(ui, |ui| {
        let hint = view.players.iter().find(|p| p.id == view.you).and_then(|p| p.hint.as_ref());
        if let Some(hint) = hint {
            Frame::new().fill(RAISED).stroke(Stroke::new(1.5, GOLD)).corner_radius(10).inner_margin(Margin::symmetric(9, 6)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Hint").font(semibold(13.0)).color(GOLD));
                ui.label(RichText::new(hint).size(14.5));
            });
        }
        if board.known.is_empty() && hint.is_none() {
            ui.label(RichText::new("Answers to suggested questions show up here.").color(MUTED));
        }
        let mut remove = None;
        for (i, (question, answer)) in board.known.iter_mut().enumerate() {
            Frame::new().fill(RAISED).corner_radius(10).inner_margin(Margin::symmetric(9, 6)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(question.as_str()).size(14.5));
                ui.horizontal(|ui| {
                    let (word, color) = if *answer { ("Yes", GREEN) } else { ("No", CORAL) };
                    let button = Button::new(RichText::new(word).size(14.0).color(BG)).fill(color).min_size(vec2(44.0, 22.0));
                    if ui.add(button).on_hover_text("Click to change").clicked() {
                        *answer = !*answer;
                    }
                    if ui.add(Button::new(RichText::new("Remove").size(13.0).color(MUTED)).frame(false)).clicked() {
                        remove = Some(i);
                    }
                });
            });
        }
        if let Some(i) = remove {
            board.known.remove(i);
        }
    });
    ui.add_space(6.0);
    ui.label(RichText::new("My notes").font(semibold(17.0)));
    let height = part * 0.9 - 34.0;
    ScrollArea::vertical().id_salt("notes").max_height(height).min_scrolled_height(height).auto_shrink(false).show(ui, |ui| {
        ui.add_sized(
            vec2(ui.available_width(), height),
            TextEdit::multiline(&mut board.notes).hint_text("Only you can see this.").margin(8),
        );
    });
    ui.add_space(6.0);
    ui.label(RichText::new("This round").font(semibold(17.0)));
    ScrollArea::vertical().id_salt("log").auto_shrink(false).show(ui, |ui| {
        for entry in view.log.iter().rev() {
            let (text, color) = match entry {
                Entry::Asked { player, question, answer } => {
                    let question = session.question(*question).map_or("", |q| &q.text);
                    (format!("{player}: {question} {}", if *answer { "Yes" } else { "No" }), TEXT)
                }
                Entry::Wrong { player, guess } => (format!("{player} guessed {guess}"), CORAL),
                Entry::Solved { player, points } => (format!("{player} got it! +{points}"), GREEN),
                Entry::Note(note) => (note.clone(), MUTED),
            };
            ui.label(RichText::new(text).size(13.5).color(color));
        }
    });
}

fn next_suggestion(board: &mut Board, view: &View) {
    board.hint_open = false;
    let fresh: Vec<usize> = view.questions.iter().copied().filter(|q| !board.suggested.contains(q)).collect();
    // The most useful questions come first, with a little variety.
    board.suggestion = fresh.get(fastrand::usize(..fresh.len().clamp(1, 6))).copied();
    match board.suggestion {
        Some(q) => drop(board.suggested.insert(q)),
        None => board.notice = Some("That was every suggestion for this round.".into()),
    }
}

/// The hint this player took, above the button that shows it.
fn hint_popup(ctx: &egui::Context, session: &mut Session, hint: &str, above: egui::Pos2) {
    if !session.board.hint_open {
        return;
    }
    egui::Area::new(egui::Id::unique("hint")).pivot(Align2::LEFT_BOTTOM).fixed_pos(above).order(egui::Order::Foreground).show(ctx, |ui| {
        plate_frame().fill(BG).stroke(Stroke::new(3.0, GOLD)).show(ui, |ui| {
            ui.set_width(330.0);
            heading(ui, &art().clue, "Your hint");
            for line in hint.lines() {
                ui.label(RichText::new(line).size(20.0));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(Button::new("Close").min_size(vec2(70.0, 34.0))).clicked() {
                    session.board.hint_open = false;
                }
                ui.label(RichText::new("It's also under What I know.").color(MUTED));
            });
        });
    });
}

fn suggestion_popup(ctx: &egui::Context, session: &mut Session, view: &View, above: egui::Pos2) {
    let Some(number) = session.board.suggestion else { return };
    let Some(question) = session.question(number) else { return };
    let text = question.say.clone().unwrap_or_else(|| question.text.clone());
    // In a test game the bots can answer.
    let bot_answer = session.bots.as_ref().filter(|_| view.mode == Mode::Voice).and_then(|b| b.answer(view.you, &question.id));
    let mut save = None;
    egui::Area::new(egui::Id::unique("suggestion"))
        .pivot(Align2::LEFT_BOTTOM)
        .fixed_pos(above)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            plate_frame().fill(BG).stroke(Stroke::new(3.0, ACCENT)).show(ui, |ui| {
                ui.set_width(330.0);
                heading(ui, &art().ask, "Try asking");
                ui.label(RichText::new(&text).size(22.0));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let small = |text: &str, color| Chunky::new(text, color).min_size(vec2(58.0, 34.0)).font(15.0);
                    match bot_answer {
                        Some(answer) => {
                            if ui.add(small("Ask the bots", GREEN)).clicked() {
                                save = Some(answer);
                                let bots: Vec<PlayerId> = view.players.iter().map(|p| p.id).filter(|p| *p != view.you).collect();
                                if let Some(bot) = fastrand::choice(&bots) {
                                    session.say(*bot, if answer { "Yes!" } else { "No" }.to_string(), answer);
                                }
                            }
                        }
                        None => {
                            for (answer, word, color) in [(true, "Yes", GREEN), (false, "No", CORAL)] {
                                if ui.add(small(word, color)).on_hover_text("Save the answer to What I know").clicked() {
                                    save = Some(answer);
                                }
                            }
                        }
                    }
                    if ui.add(Button::new("Another").min_size(vec2(76.0, 36.0))).clicked() {
                        next_suggestion(&mut session.board, view);
                    }
                    if ui.add(Button::new("Close").min_size(vec2(60.0, 36.0))).clicked() {
                        session.board.suggestion = None;
                    }
                });
            });
        });
    if let Some(answer) = save {
        session.board.known.push((text, answer));
        session.board.suggestion = None;
    }
}

// -------------------------------------------------------------------- Lobby

pub fn lobby(ui: &mut Ui, session: &mut Session, view: &View, host: bool, address: Option<String>, setup: &mut Setup) {
    let area = ui.max_rect();
    let count = view.players.len().max(4) as f32;
    let width = (area.height() * 0.17).min((area.width() - 60.0) / count - 18.0).min(130.0);
    let row = width * TALL + 46.0;
    room(ui.painter(), area);

    for i in 0..count as usize {
        let middle = pos2(area.center().x + (i as f32 - (count - 1.0) / 2.0) * (width + 18.0), area.top() + 16.0 + width * TALL / 2.0);
        let pose = Pose::new(middle, width).turned(0.03 * (i as f32 * 2.1).sin());
        let Some(p) = view.players.get(i) else {
            let empty = pose.rect().shrink(4.0);
            ui.painter().rect(empty, CornerRadius::same(12), Color32::from_black_alpha(70), Stroke::new(2.0, HOVER), egui::StrokeKind::Inside);
            ui.painter().text(empty.center(), Align2::CENTER_CENTER, "Empty", semibold(14.0), MUTED);
            continue;
        };
        session.emotes.spots.insert(p.id, pose);
        card_back_of(ui.painter(), pose, session.avatars.get(&p.id));
        if p.host {
            ribbon(ui.painter(), pose, "Host", GOLD);
        }
        let name = if p.id == view.you { "You".to_string() } else { p.name.clone() };
        name_plate(ui.painter(), pose, &name, None, seat_color(p.id), p.id == view.you);
        if p.id != view.you {
            card_menu(ui, session, p, pose, host);
        }
    }

    let below = Rect::from_min_max(area.min + vec2(0.0, row + 14.0), area.max).shrink2(vec2(((area.width() - 980.0) / 2.0).max(66.0), 0.0));
    ui.scope_builder(UiBuilder::new().max_rect(below), |ui| {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.set_width(ui.available_width() - 4.0);
            ui.columns(2, |col| {
                col[0].spacing_mut().item_spacing.y = 8.0;
                if session.bots.is_some() {
                    plate(&mut col[0], |ui| test_panel(ui, session, view));
                } else if let Some(address) = address {
                    plate(&mut col[0], |ui| invite_panel(ui, session, &address));
                } else {
                    plate(&mut col[0], |ui| {
                        heading(ui, &art().timer, "Waiting for the host");
                        ui.label(RichText::new("The game starts when the host is ready.").size(16.0));
                    });
                }
                if host {
                    col[0].add_space(8.0);
                    plate(&mut col[0], |ui| settings_panel(ui, session, view, setup));
                }
                if host {
                    plate(&mut col[1], |ui| category_panel(ui, &session.groups, setup));
                    col[1].add_space(8.0);
                    plate(&mut col[1], |ui| modifier_panel(ui, setup));
                    col[1].add_space(8.0);
                }
                plate(&mut col[1], |ui| how_to_play(ui, host, setup));
            });
            ui.add_space(12.0);
        });
    });
}

fn plate<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    plate_frame()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(Layout::top_down(Align::Min), contents).inner
        })
        .inner
}

fn test_panel(ui: &mut Ui, session: &mut Session, view: &View) {
    heading(ui, &art().lobby, "Testing with bots");
    ui.label("Only you can see this game. The bots guess, and answer your suggested questions.");
    let full = view.players.len() >= identity_crisis::game::MAX_PLAYERS;
    if ui.add_enabled(!full, Button::new("Add a bot").min_size(vec2(110.0, 32.0))).clicked() {
        if let Some(bots) = &mut session.bots {
            bots.add();
        }
    }
}

fn invite_panel(ui: &mut Ui, session: &mut Session, address: &str) {
    heading(ui, &art().lobby, "Invite players");
    if let Some(invite) = &session.invite {
        let code = invite.code().text();
        let mut open_friends = false;
        match invite.status() {
            Status::Ready => {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(code).font(heavy(44.0)).color(ACCENT));
                    if ui.button("Copy").clicked() {
                        ui.ctx().copy_text(code.to_string());
                    }
                    open_friends = ui.add(Chunky::new("Invite friends", seat_color(0)).min_size(vec2(130.0, 36.0)).font(14.5)).clicked();
                });
            }
            Status::Connecting => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Getting your lobby code ready");
                });
            }
            Status::Failed(why) => {
                ui.label(RichText::new(why).color(CORAL));
            }
        }
        session.invite_friends |= open_friends;
    }
    let text = format!("On the same Wi-Fi, your game appears by itself. If not, they can type {address}");
    ui.label(RichText::new(text).color(MUTED));
}

/// Where the host chooses what each round is about.
fn category_panel(ui: &mut Ui, groups: &[Group], setup: &mut Setup) {
    heading(ui, &art().clue, "Categories");
    ui.horizontal(|ui| {
        ui.selectable_value(&mut setup.choosing, false, "Random");
        ui.selectable_value(&mut setup.choosing, true, "Choose for each round");
    });
    if !setup.choosing {
        ui.label(RichText::new("A surprise category every round, with no repeats.").color(MUTED));
        return;
    }
    ui.add_space(4.0);
    let across = if ui.available_width() > 420.0 { 2 } else { 1 };
    let width = ui.available_width() / across as f32 - 68.0;
    egui::Grid::new("categories").num_columns(across * 2).min_col_width(20.0).spacing(vec2(8.0, 8.0)).show(ui, |ui| {
        for (i, choice) in setup.categories.iter_mut().take(setup.rounds as usize).enumerate() {
            ui.label(RichText::new(format!("Round {}", i + 1)).font(semibold(14.0)));
            category_picker(ui, i, groups, choice, width);
            if (i + 1) % across == 0 {
                ui.end_row();
            }
        }
    });
    ui.label(RichText::new("Rounds left on Random get a surprise category.").color(MUTED));
}

/// A drop-down list of every category. Returns true when the choice changes.
fn category_picker(ui: &mut Ui, id: usize, groups: &[Group], choice: &mut Option<String>, width: f32) -> bool {
    let before = choice.clone();
    let shown = choice.clone().unwrap_or_else(|| "Random".into());
    egui::ComboBox::from_id_salt(("category", id)).selected_text(shown).width(width).height(360.0).truncate().show_ui(ui, |ui| {
        ui.set_min_width(230.0);
        ui.selectable_value(choice, None, RichText::new("Random").font(semibold(15.0)).color(ACCENT));
        for extra in [false, true] {
            if extra && groups.iter().any(|g| g.extra) {
                ui.add_space(6.0);
                ui.label(RichText::new("History and legends").size(13.0).color(MUTED));
            }
            for g in groups.iter().filter(|g| g.extra == extra) {
                ui.selectable_value(choice, Some(g.name.clone()), &g.name);
            }
        }
    });
    *choice != before
}

fn settings_panel(ui: &mut Ui, session: &mut Session, view: &View, setup: &mut Setup) {
    heading(ui, &art().settings, "Game settings");
    ui.horizontal(|ui| {
        ui.selectable_value(&mut setup.mode, Mode::Voice, "Voice chat");
        ui.selectable_value(&mut setup.mode, Mode::Computer, "Computer answers");
    });
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        ui.label("Rounds");
        ui.add(egui::Slider::new(&mut setup.rounds, 1..=20));
    });
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        ui.label("Turn time");
        for (secs, label) in [(0, "No limit"), (45, "45 s"), (90, "90 s"), (180, "3 min")] {
            ui.selectable_value(&mut setup.turn_secs, secs, label);
        }
    });
    ui.add_space(6.0);
    let ready = view.players.len() >= 2 || setup.mode == Mode::Computer;
    let size = vec2(ui.available_width(), 50.0);
    if ui.add_enabled(ready, primary("Start game").min_size(size).font(21.0)).clicked() {
        let mut categories = if setup.choosing { setup.categories.clone() } else { Vec::new() };
        categories.resize(setup.rounds as usize, None);
        session.plan = categories.clone();
        session.client.send(ToServer::Start { mode: setup.mode, rounds: setup.rounds, turn_secs: setup.turn_secs, categories, ending: setup.ending });
    }
    if !ready {
        ui.label(RichText::new("Waiting for another player").color(MUTED));
    }
}

/// How many people have to get it before a round ends.
fn modifier_panel(ui: &mut Ui, setup: &mut Setup) {
    heading(ui, &art().rank, "Who has to guess it");
    ui.horizontal(|ui| {
        for (ending, label) in [(Ending::First, "Only the first"), (Ending::AllButLast, "All but the last"), (Ending::Everyone, "Everyone")] {
            ui.selectable_value(&mut setup.ending, ending, label);
        }
    });
    let text = match setup.ending {
        Ending::First => "The first right guess ends the round, and only they score.",
        Ending::AllButLast => "The round ends when one person is left. They score nothing.",
        Ending::Everyone => "The round goes on until everyone gets it. The last still scores nothing.",
    };
    ui.label(RichText::new(text).color(MUTED));
}

fn how_to_play(ui: &mut Ui, host: bool, setup: &Setup) {
    heading(ui, &art().ask, "How to play");
    let steps = if setup.mode == Mode::Voice || !host {
        [
            "Everyone gets a secret character. You see everyone's except your own.",
            "On your turn, ask yes or no questions out loud and type who you think you are.",
            "Press Next turn when you're done. Wrong guesses cost nothing.",
            "The sooner you get it, the more you score. One hint a round costs 10 points.",
        ]
    } else {
        [
            "Everyone hunts the same hidden character.",
            "On your turn, click a question for the computer to answer, or type a guess.",
            "Wrong guesses cost nothing.",
            "The sooner you get it, the more you score. One hint a round costs 10 points.",
        ]
    };
    for (i, step) in steps.into_iter().enumerate() {
        ui.horizontal_top(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 13.0, seat_color(i as u64));
            ui.painter().text(dot.center(), Align2::CENTER_CENTER, i + 1, heavy(15.0), BG);
            ui.add(egui::Label::new(RichText::new(step).size(16.0)).wrap());
        });
        ui.add_space(3.0);
    }
}

// -------------------------------------------------------------------- Table

/// Height of the strip at the bottom with this player's card and controls.
const DOCK: f32 = 158.0;

pub fn playing(ui: &mut Ui, session: &mut Session, view: &View) {
    let ctx = ui.ctx().clone();
    let time = ui.input(|i| i.time);
    animate(&ctx);
    let area = ui.max_rect();
    let my_turn = view.turn == Some(view.you);
    let voice = view.mode == Mode::Voice;
    let me = view.players.iter().find(|p| p.id == view.you);
    let host = me.is_some_and(|p| p.host);
    let others = others(view);

    let around = Rect::from_min_max(area.min + vec2(6.0, 0.0), area.max - vec2(6.0, DOCK));
    let seats = seats(around, others.len());
    let width = seats.cards.first().map_or(0.0, |c| c.width);
    room(ui.painter(), area);
    let track = Rect::from_min_max(
        around.min + vec2((width * 0.4).max(20.0), (width * TALL * 0.5).max(20.0)),
        pos2(around.right() - (width * 0.4).max(20.0), area.bottom() - DOCK * 0.45),
    );
    table::turn_arrows(ui.painter(), track, time);

    // What's in the middle: a character's details, the questions, or the deck.
    let shown = session.board.focus.and_then(|f| view.players.iter().find(|p| p.id == f)).or(me);
    if let Some(player) = shown {
        let info = player.character.and_then(|c| Some((c, session.cards.get(&c)?.clone())));
        ui.scope_builder(UiBuilder::new().max_rect(seats.middle), |ui| match info {
            Some((index, info)) => character_card(ui, session, view, player, index, &info),
            None if voice => deck(ui, view, player.id == view.you && player.playing),
            None => {
                plate_frame().show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    computer_questions(ui, session, view, my_turn);
                });
            }
        });
    }

    let mut poses = HashMap::new();
    for (i, (p, seat)) in others.iter().zip(&seats.cards).enumerate() {
        let wait = i as f32 * DEAL_GAP;
        let dealt = ease(progress(session.began, wait, 0.45));
        let asking = view.turn == Some(p.id);
        let (seat, clicked) = touch(ui, *seat, &p.name, p.id);
        let bob = if asking { (time * 3.5).sin() as f32 * 3.0 } else { 0.0 };
        let center = around.center().lerp(seat.center + vec2(0.0, bob), dealt);
        let pose = Pose { center, ..seat }.turned(seat.angle + (1.0 - dealt) * 2.5);
        if asking && dealt >= 1.0 {
            turn_glow(ui.painter(), pose, time);
        }
        let card = if p.playing { pose } else { pose.faded(0.45) };
        match session.face(p) {
            Some(face) => card_turning(ui.painter(), card, face, progress(session.began, wait + 0.45, 0.35)),
            None => card_back(ui.painter(), card),
        }
        if dealt >= 1.0 {
            if session.board.focus == Some(p.id) && !asking {
                ui.painter().rect_stroke(pose.rect().expand(3.0), CornerRadius::same(14), Stroke::new(3.0, TEXT), egui::StrokeKind::Outside);
            }
            match p.solved {
                Some(points) => ribbon(ui.painter(), pose, &format!("+{points}"), GREEN),
                None if !p.playing => ribbon(ui.painter(), pose, "Next round", MUTED),
                None => {}
            }
            coin(ui.painter(), pose, p.score);
            name_plate(ui.painter(), pose, &p.name, session.avatars.get(&p.id), seat_color(p.id), asking);
            card_menu(ui, session, p, pose, host);
        }
        if clicked && p.playing {
            session.board.focus = Some(p.id);
        }
        poses.insert(p.id, pose);
    }

    let mine = dock(ui, session, view, Rect::from_min_max(pos2(area.left(), area.bottom() - DOCK), area.max), time);
    poses.insert(view.you, mine);
    session.emotes.spots.clone_from(&poses);

    session.bubbles.retain(|b| b.said.elapsed().as_secs_f32() < BUBBLE_SECS);
    for b in session.bubbles.iter().filter(|_| !session.board.enlarged) {
        // This player's own news is already in their strip at the bottom.
        if let Some(pose) = poses.get(&b.player).filter(|_| b.player != view.you) {
            bubble(&ctx, *pose, area, &b.words, b.good, b.said.elapsed().as_secs_f32());
        }
    }
    if let Some(age) = session.solved_at.get(&view.you).map(|at| at.elapsed().as_secs_f32()).filter(|a| *a < CONFETTI_SECS) {
        confetti(ui.painter(), area, age);
    }
}

/// This player's own strip: suggestions, their card, and the guess box.
/// Returns where their card is.
fn dock(ui: &mut Ui, session: &mut Session, view: &View, area: Rect, time: f64) -> Pose {
    let my_turn = view.turn == Some(view.you);
    let voice = view.mode == Mode::Voice;
    let me = view.players.iter().find(|p| p.id == view.you);
    let left = area.left() + 14.0;

    let button = Rect::from_min_size(pos2(left, area.bottom() - 64.0), vec2(178.0, 50.0));
    let suggest = ui.put(button, Chunky::new("Suggest a question", seat_color(5)).min_size(vec2(178.0, 44.0)).font(14.5));
    if suggest.clicked() {
        next_suggestion(&mut session.board, view);
    }
    let above = pos2(button.left(), area.top());
    suggestion_popup(ui.ctx(), session, view, above);
    if let Some(p) = me.filter(|p| view.hints && p.playing && (p.solved.is_none() || p.hint.is_some())) {
        let spot = button.translate(vec2(0.0, -56.0));
        let text = if p.hint.is_some() { "Show my hint".to_string() } else { format!("Hint (-{HINT_COST} points)") };
        let button = Chunky::new(&text, GOLD).min_size(vec2(178.0, 44.0)).font(14.5);
        let tip = "One fact about your character. You get one each round.";
        if ui.put(spot, button).on_hover_text(tip).clicked() {
            match p.hint {
                Some(_) => {
                    session.board.hint_open = !session.board.hint_open;
                    session.board.suggestion = None;
                }
                None => session.client.send(ToServer::Hint),
            }
        }
        if let Some(hint) = &p.hint {
            hint_popup(ui.ctx(), session, hint, above);
        }
    }

    let wide = 96.0;
    let spot = pos2(button.right() + 22.0 + wide / 2.0, area.bottom() - 12.0 - wide * TALL / 2.0);
    let (mut pose, clicked) = touch(ui, Pose::new(spot, wide).turned(-0.03), "Your card", view.you);
    if my_turn {
        pose.center.y += (time * 3.5).sin() as f32 * 2.0;
        turn_glow(ui.painter(), pose, time);
    }
    match me.and_then(|p| session.face(p)) {
        Some(face) => {
            // Turns over when they get it. Already up if they rejoined.
            let turned = session.solved_at.get(&view.you).map_or(1.0, |at| progress(*at, 0.1, 0.5));
            card_turning(ui.painter(), pose, face, turned);
        }
        None => card_back(ui.painter(), pose),
    }
    if let Some(p) = me {
        coin(ui.painter(), pose, p.score);
        if let Some(points) = p.solved {
            ribbon(ui.painter(), pose, &format!("+{points}"), GREEN);
        }
    }
    if clicked {
        session.board.focus = None;
    }

    let turn_name = view.players.iter().find(|p| Some(p.id) == view.turn).map_or("", |p| &p.name);
    let (headline, color) = match me {
        _ if my_turn && voice => ("Your turn! Ask out loud".to_string(), ACCENT),
        _ if my_turn => ("Your turn: ask or guess".to_string(), ACCENT),
        Some(p) if p.solved.is_some() => (format!("You got it! {turn_name} is asking"), GREEN),
        Some(p) if !p.playing => ("You join when the next round starts".to_string(), MUTED),
        _ if voice => (format!("{turn_name} is asking"), TEXT),
        _ => (format!("{turn_name} is thinking"), TEXT),
    };
    let panel = Rect::from_min_max(pos2(pose.center.x + wide / 2.0 + 20.0, area.top() + 6.0), area.max - vec2(14.0, 10.0));
    ui.scope_builder(UiBuilder::new().max_rect(panel), |ui| {
        let edge = if my_turn { ACCENT } else { Color32::from_rgb(0x2C, 0x3D, 0x49) };
        plate_frame().inner_margin(Margin::symmetric(14, 8)).stroke(Stroke::new(2.0, edge)).show(ui, |ui| {
            ui.set_min_size(vec2(ui.available_width(), panel.height() - 18.0));
            ui.set_max_width(panel.width() - 30.0);
            ui.horizontal(|ui| {
                ui.set_min_height(50.0);
                if let Some(ends) = session.turn_ends {
                    let left = ends.saturating_duration_since(Instant::now()).as_secs_f32();
                    table::timer(ui, left, session.turn_length);
                    let second = left.ceil() as u32;
                    if my_turn && (1..=5).contains(&second) && second != session.ticked {
                        sound::play(Effect::Tick);
                    }
                    session.ticked = second;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if my_turn {
                        if ui.add(Chunky::new("Next turn", GOLD).min_size(vec2(130.0, 42.0)).font(18.0)).clicked() {
                            session.client.send(ToServer::EndTurn);
                        }
                    } else if me.is_some_and(|p| p.host) && ui.button("Skip their turn").clicked() {
                        session.client.send(ToServer::EndTurn);
                    }
                    emotes::button(ui, session, view);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let size = (ui.available_width() / 14.0).clamp(15.0, 25.0);
                        ui.add(egui::Label::new(RichText::new(headline).font(heavy(size)).color(color)).truncate());
                    });
                });
            });
            if my_turn {
                guess_box(ui, session);
            } else if voice {
                if let Some(group) = &view.group {
                    ui.label(RichText::new(format!("Everyone this round: {group}")).size(16.0).color(MUTED));
                }
                ui.label(RichText::new("Click any card to see who they are.").color(MUTED));
            }
        });
    });
    pose
}

fn guess_box(ui: &mut Ui, session: &mut Session) {
    ui.horizontal(|ui| {
        let field = ui.add(
            TextEdit::singleline(&mut session.board.guess)
                .id_salt("guess")
                .hint_text("Type who you think you are")
                .font(FontId::proportional(18.0))
                .char_limit(60)
                .desired_width(ui.available_width() - 116.0)
                .margin(9),
        );
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let ready = !session.board.guess.trim().is_empty();
        let clicked = ui.add_enabled(ready, primary("Guess").min_size(vec2(108.0, 38.0))).clicked();
        if ready && (enter || clicked) {
            session.client.send(ToServer::Guess(std::mem::take(&mut session.board.guess)));
            session.board.notice = None;
        }
        if enter || clicked {
            field.request_focus(); // ready for the next try
        }
    });
    if let Some(notice) = &session.board.notice {
        ui.add(egui::Label::new(RichText::new(notice).size(14.5).color(CORAL)).truncate());
    }
}

/// The big card: a large picture with everything about the character.
fn character_card(ui: &mut Ui, session: &mut Session, view: &View, player: &Player, index: usize, info: &Character) {
    let area = ui.max_rect();
    let me = player.id == view.you;
    let color = seat_color(player.id);
    // The whole picture, framed like a card.
    let space = vec2(area.width() * 0.5, area.height());
    let shape = session.picture(index).map_or(vec2(1.0, 1.25), |t| t.resolution_vec2());
    let border = 9.0;
    let scale = ((space.x - border * 2.0) / shape.x).min((space.y - border * 2.0) / shape.y);
    let size = shape * scale;
    let panel_left = area.left() + size.x + border * 2.0;
    // Narrow pictures leave more room for the words, up to a readable width.
    let words = (area.right() - panel_left - 14.0).min(560.0);
    let left = area.left() + (area.width() - (size.x + border * 2.0 + 14.0 + words)) / 2.0;
    let frame = Rect::from_min_size(pos2(left, area.center().y - size.y / 2.0 - border), size + vec2(border, border) * 2.0);
    let painter = ui.painter();
    painter.rect_filled(frame.translate(vec2(0.0, 7.0)), CornerRadius::same(18), Color32::from_black_alpha(110));
    painter.rect_filled(frame, CornerRadius::same(18), Color32::from_rgb(0xF6, 0xF4, 0xEC));
    let picture = frame.shrink(border);
    match session.picture(index) {
        Some(texture) => egui::Image::new(texture).corner_radius(11).paint_at(ui, picture),
        None => paint_portrait(ui, None, index, &info.name, picture, 1.0),
    }
    ui.painter().rect_stroke(picture, CornerRadius::same(11), Stroke::new(3.0, color), egui::StrokeKind::Middle);

    if session.picture(index).is_some() {
        let response = ui.interact(frame, ui.scope_id().with("enlarge"), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Enlarge picture"));
        if response.on_hover_cursor(egui::CursorIcon::ZoomIn).on_hover_text("Click to enlarge").clicked() {
            session.board.enlarged = true;
        }
    }
    enlarged_picture(ui.ctx(), session, index, color);

    let side = Rect::from_min_size(pos2(frame.right() + 14.0, area.top()), vec2(words, area.height()));
    ui.scope_builder(UiBuilder::new().max_rect(side), |ui| {
        plate_frame().show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            let who = if me { "You are".to_string() } else { format!("{} is", player.name) };
            let answers = session.board.show_answers;
            ui.horizontal(|ui| {
                ui.label(RichText::new(who).size(15.0).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let text = match (answers, side.width() < 300.0) {
                        (true, true) => "Details",
                        (true, false) => "Show details",
                        (false, true) => "Answers",
                        (false, false) => "Show answer sheet",
                    };
                    if ui.button(text).clicked() {
                        session.board.show_answers = !answers;
                    }
                });
            });
            ui.label(RichText::new(&info.name).font(heavy(if side.width() < 340.0 { 22.0 } else { 28.0 })).color(ACCENT));
            ScrollArea::vertical().id_salt(("card", index, answers)).auto_shrink(false).show(ui, |ui| {
                ui.set_width(ui.available_width() - 10.0);
                if answers {
                    let mut numbers = view.questions.clone();
                    numbers.sort_unstable();
                    for question in numbers.into_iter().filter_map(|n| session.question(n)) {
                        question_row(ui, &question.text, Some(info.has(&question.id)), false);
                    }
                    return;
                }
                ui.label(RichText::new(&info.about).size(16.5));
                ui.add_space(8.0);
                for (label, value) in &info.details {
                    ui.label(RichText::new(label).size(13.0).color(MUTED));
                    ui.label(RichText::new(value).size(16.0));
                    ui.add_space(4.0);
                }
            });
        });
    });
}

/// The picture over everything else, until the next click.
fn enlarged_picture(ctx: &egui::Context, session: &mut Session, index: usize, color: Color32) {
    if !session.board.enlarged {
        return;
    }
    let Some(texture) = session.picture(index) else { return };
    let whole = ctx.content_rect();
    let close = egui::Area::new(egui::Id::unique("enlarged")).order(egui::Order::Foreground).fixed_pos(whole.min).show(ctx, |ui| {
        let (_, response) = ui.allocate_exact_size(whole.size(), Sense::click());
        ui.painter().rect_filled(whole, CornerRadius::ZERO, Color32::from_black_alpha(190));
        let shape = texture.resolution_vec2();
        let room = whole.size() - vec2(90.0, 90.0);
        let picture = Rect::from_center_size(whole.center(), shape * (room.x / shape.x).min(room.y / shape.y));
        ui.painter().rect_filled(picture.expand(12.0), CornerRadius::same(24), Color32::from_rgb(0xF6, 0xF4, 0xEC));
        egui::Image::new(texture).corner_radius(14).paint_at(ui, picture);
        ui.painter().rect_stroke(picture, CornerRadius::same(14), Stroke::new(4.0, color), egui::StrokeKind::Middle);
        response.on_hover_cursor(egui::CursorIcon::ZoomOut).clicked()
    });
    if close.inner || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        session.board.enlarged = false;
    }
}

/// The middle of the table on this player's turn: their hidden card.
fn deck(ui: &mut Ui, view: &View, playing: bool) {
    let area = ui.max_rect();
    let painter = ui.painter();
    let below = 84.0;
    let width = ((area.height() - below) / TALL * 0.94).min(230.0).min(area.width() * 0.5);
    let center = pos2(area.center().x, area.top() + (area.height() - below) / 2.0);
    for i in (0..4).rev() {
        let i = i as f32;
        card_back(painter, Pose::new(center + vec2(i * 3.0, i * 2.0), width).turned(0.05 * i - 0.03));
    }
    let hint = match (&view.group, playing) {
        (_, false) => "Watching this round".to_string(),
        (Some(group), _) => group.clone(),
        (None, _) => "Who are you?".to_string(),
    };
    let galley = painter.layout_no_wrap(hint, heavy(21.0), BG);
    let plate = Rect::from_center_size(pos2(center.x, area.bottom() - 48.0), galley.size() + vec2(44.0, 16.0));
    painter.rect_filled(plate.translate(vec2(0.0, 4.0)), CornerRadius::same(20), Color32::from_black_alpha(100));
    painter.rect_filled(plate, CornerRadius::same(20), ACCENT);
    painter.galley(plate.center() - galley.size() / 2.0, galley, BG);
    let tip = if playing && view.group.is_some() { "You're in this category. Click any card to see who they are." } else { "Click any card to see who they are." };
    painter.text(pos2(center.x, area.bottom() - 12.0), Align2::CENTER_CENTER, tip, semibold(14.0), TEXT);
}

/// Computer mode: click a question to have it answered.
fn computer_questions(ui: &mut Ui, session: &Session, view: &View, my_turn: bool) {
    ScrollArea::vertical().id_salt("ask").auto_shrink(false).show(ui, |ui| {
        ui.set_width(ui.available_width() - 12.0);
        let mut number = 0;
        for category in &session.categories {
            let numbers: Vec<usize> = (number..number + category.questions.len()).collect();
            number += category.questions.len();
            if !numbers.iter().any(|n| view.questions.contains(n)) {
                continue;
            }
            ui.label(RichText::new(&category.name).size(16.0).color(MUTED));
            for (n, question) in numbers.into_iter().zip(&category.questions) {
                if view.questions.contains(&n) && question_row(ui, &question.text, view.answers.get(&n).copied(), my_turn) {
                    session.client.send(ToServer::Ask(n));
                }
            }
            ui.add_space(8.0);
        }
    });
}

/// One question, showing its answer if there is one. Returns true when clicked.
fn question_row(ui: &mut Ui, text: &str, answer: Option<bool>, my_turn: bool) -> bool {
    let can_ask = my_turn && answer.is_none();
    let width = ui.available_width();
    let color = if can_ask || answer.is_some() { TEXT } else { MUTED };
    let galley = ui.painter().layout(text.to_string(), FontId::proportional(15.0), color, width - 66.0);
    let sense = if can_ask { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(width, galley.size().y + 10.0), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_ask, text));
    let fill = match can_ask {
        true if response.hovered() || response.has_focus() => HOVER,
        _ => RAISED,
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    ui.painter().galley(rect.min + vec2(10.0, 5.0), galley, color);
    let chip = rect.right_center() - vec2(12.0, 0.0);
    if let Some(answer) = answer {
        let (word, color) = if answer { ("YES", GREEN) } else { ("NO", CORAL) };
        ui.painter().text(chip, Align2::RIGHT_CENTER, word, FontId::proportional(16.0), color);
    }
    can_ask && response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

// ------------------------------------------------------------------ Results

pub fn reveal(ui: &mut Ui, session: &mut Session, view: &View, host: bool) {
    let area = ui.max_rect();
    room(ui.painter(), area);
    let last = view.round >= view.rounds;
    let bottom = Rect::from_min_max(pos2(area.left(), area.bottom() - 88.0), area.max);
    ui.scope_builder(UiBuilder::new().max_rect(bottom).layout(Layout::top_down(Align::Center)), |ui| {
        if !host {
            ui.add_space(14.0);
            ui.label(RichText::new("Waiting for the host to continue").font(semibold(18.0)));
        } else if ui.add(Chunky::new(if last { "See final scores" } else { "Next round" }, GOLD).min_size(vec2(230.0, 50.0)).font(21.0)).clicked() {
            session.client.send(ToServer::Next);
        }
    });

    if host && !last && !session.groups.is_empty() {
        let next = view.round as usize;
        let middle = bottom.top() + 26.0;
        let right = area.center().x - 115.0 - 18.0;
        let label = pos2(right - 226.0, middle);
        ui.painter().text(label, Align2::RIGHT_CENTER, "Next category", semibold(15.0), TEXT);
        let mut choice = session.plan.get(next).cloned().flatten();
        let spot = Rect::from_min_max(pos2(right - 216.0, middle - 17.0), pos2(right, middle + 17.0));
        let changed = ui
            .scope_builder(UiBuilder::new().max_rect(spot).layout(Layout::left_to_right(Align::Center)), |ui| {
                category_picker(ui, next, &session.groups, &mut choice, 216.0)
            })
            .inner;
        if changed {
            if session.plan.len() <= next {
                session.plan.resize(next + 1, None);
            }
            session.plan[next] = choice.clone();
            session.client.send(ToServer::Choose { round: next as u32 + 1, category: choice });
        }
    }

    // Clicking a card opens its details here too.
    let focus = session.board.focus.and_then(|f| view.players.iter().find(|p| p.id == f));
    if let Some((player, c)) = focus.and_then(|p| Some((p, p.character?))) {
        if let Some(info) = session.cards.get(&c).cloned() {
            let inner = Rect::from_min_max(area.min + vec2(70.0, 70.0), pos2(area.right() - 70.0, bottom.top() - 8.0));
            let back = Rect::from_min_size(area.min + vec2(70.0, 26.0), vec2(130.0, 32.0));
            if ui.put(back, Button::new("Back to results")).clicked() {
                session.board.focus = None;
            }
            ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| character_card(ui, session, view, player, c, &info));
            return;
        }
    }

    let mut players: Vec<Player> = view.players.iter().filter(|p| p.playing && p.character.is_some()).cloned().collect();
    players.sort_by_key(|p| std::cmp::Reverse(p.solved));
    let shared = view.mode == Mode::Computer;
    let title = if shared { "The mystery character" } else { "Identities revealed" };
    ui.painter().text(pos2(area.center().x, area.top() + 70.0), Align2::CENTER_CENTER, title, heavy(34.0), TEXT);
    if shared {
        players.truncate(1);
    }
    if players.is_empty() {
        return;
    }
    let space = Rect::from_min_max(area.min + vec2(60.0, 104.0), pos2(area.right() - 60.0, bottom.top() - 6.0));
    let rows = if players.len() > 5 { 2 } else { 1 };
    let across = players.len().div_ceil(rows);
    let under = if shared { 60.0 } else { 40.0 };
    let width = (space.width() / across as f32 - 22.0).min((space.height() / rows as f32 - under - 8.0) / TALL).min(215.0);
    for (i, p) in players.iter().enumerate() {
        let (row, place) = (i / across, i % across);
        let in_row = if row + 1 < rows { across } else { players.len() - across * (rows - 1) };
        let step = width + 22.0;
        let x = space.center().x + (place as f32 - (in_row as f32 - 1.0) / 2.0) * step;
        let y = space.top() + (row as f32 + 0.5) * space.height() / rows as f32 - under / 2.0;
        let (pose, clicked) = touch(ui, Pose::new(pos2(x, y), width), &p.name, p.id);
        let turned = progress(session.began, REVEAL_WAIT + i as f32 * REVEAL_GAP, 0.5);
        if turned < 1.0 {
            animate(ui.ctx());
        }
        match session.face(p) {
            Some(face) => card_turning(ui.painter(), pose, face, turned),
            None => card_back(ui.painter(), pose),
        }
        if clicked {
            session.board.focus = Some(p.id);
        }
        if shared {
            let winners: Vec<String> = view.players.iter().filter_map(|p| Some(format!("{} +{}", p.name, p.solved?))).collect();
            let text = if winners.is_empty() { "Nobody got it".to_string() } else { winners.join("     ") };
            ui.painter().text(pos2(x, pose.rect().bottom() + 32.0), Align2::CENTER_CENTER, text, heavy(20.0), GREEN);
            continue;
        }
        if turned >= 1.0 {
            match p.solved {
                Some(points) => ribbon(ui.painter(), pose, &format!("+{points}"), GREEN),
                None => ribbon(ui.painter(), pose, "Didn't get it", CORAL),
            }
        }
        let name = if p.id == view.you { "You" } else { &p.name };
        name_plate(ui.painter(), pose, name, session.avatars.get(&p.id), seat_color(p.id), p.id == view.you);
        session.emotes.spots.insert(p.id, pose);
    }
}

pub fn final_scores(ui: &mut Ui, session: &mut Session, view: &View, host: bool) {
    let area = ui.max_rect();
    room(ui.painter(), area);
    let mut ranked = view.players.clone();
    ranked.sort_by_key(|p| std::cmp::Reverse(p.score));
    let best = ranked.first().map_or(0, |p| p.score);
    let winners: Vec<&str> = ranked.iter().filter(|p| p.score == best).map(|p| p.name.as_str()).collect();
    let headline = match winners.as_slice() {
        _ if best == 0 => "Nobody scored".to_string(),
        [_] if ranked[0].id == view.you => "You win!".to_string(),
        [one] => format!("{one} wins!"),
        many => format!("It's a tie: {}", many.join(", ")),
    };
    let size = (area.width() / headline.chars().count() as f32 * 1.3).min(46.0);
    ui.painter().text(pos2(area.center().x, area.top() + 44.0), Align2::CENTER_CENTER, headline, heavy(size), ACCENT);

    let place_of = |p: &Player| 1 + ranked.iter().filter(|o| o.score > p.score).count();
    let rest = &ranked[ranked.len().min(3)..];
    let floor = area.bottom() - 90.0 - if rest.is_empty() { 0.0 } else { 40.0 };
    let tallest = ((floor - area.top()) * 0.27).min(190.0);
    let block = (area.width() * 0.2).clamp(150.0, 210.0);
    let card = ((floor - area.top() - 90.0 - tallest) / TALL - 6.0).min(block * 0.75);
    for (slot, p) in ranked.iter().take(3).enumerate() {
        let place = place_of(p);
        let tall = tallest * [1.0, 0.7, 0.48][place.min(3) - 1];
        // Winner in the middle, second on the left, third on the right.
        let x = area.center().x + [0.0, -1.0, 1.0][slot] * (block + 8.0);
        let rise = ease(progress(session.began, [1.0, 0.6, 0.2][slot], 0.6));
        let top = floor - tall * rise;
        let color = [GOLD, Color32::from_rgb(0xB9, 0xC6, 0xD0), Color32::from_rgb(0xC9, 0x85, 0x55)][place.min(3) - 1];
        let step = Rect::from_min_max(pos2(x - block / 2.0, top), pos2(x + block / 2.0, floor));
        let round = CornerRadius { nw: 14, ne: 14, sw: 0, se: 0 };
        let painter = ui.painter();
        painter.rect_filled(step, round, table::blend(color, BG, 0.45));
        painter.rect_filled(Rect::from_min_size(step.min, vec2(block, (10.0f32).min(step.height()))), round, color);
        if rise >= 1.0 {
            painter.text(step.center() + vec2(0.0, -6.0), Align2::CENTER_CENTER, place, heavy(tall * 0.42), color);
            painter.text(pos2(x, floor - 16.0), Align2::CENTER_CENTER, format!("{} points", p.score), semibold(16.0), TEXT);
        }
        let pose = Pose::new(pos2(x, top - 34.0 - card * TALL / 2.0), card);
        session.emotes.spots.insert(p.id, pose);
        let face = Face { texture: session.avatars.get(&p.id), name: &p.name, color: seat_color(p.id) };
        card_turning(painter, pose, face, progress(session.began, [1.5, 1.1, 0.7][slot], 0.4));
        if place == 1 && best > 0 && rise >= 1.0 {
            let cup = Rect::from_center_size(pose.rect().right_top() + vec2(-2.0, 8.0), vec2(58.0, 58.0));
            paint_icon(ui, &art().rank, cup, 1.0);
        }
    }
    let line: Vec<String> = rest.iter().map(|p| format!("{}. {}  {}", place_of(p), p.name, p.score)).collect();
    if !line.is_empty() {
        let mut job = egui::text::LayoutJob::simple(line.join("      "), semibold(15.0), TEXT, area.width() - 80.0);
        job.halign = Align::Center;
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(pos2(area.center().x, floor + 10.0), galley, TEXT);
    }
    let bottom = Rect::from_min_max(pos2(area.left(), area.bottom() - 74.0), area.max);
    ui.scope_builder(UiBuilder::new().max_rect(bottom).layout(Layout::top_down(Align::Center)), |ui| {
        if !host {
            ui.add_space(10.0);
            ui.label(RichText::new("Waiting for the host").font(semibold(18.0)));
        } else if ui.add(Chunky::new("Play again", GOLD).min_size(vec2(210.0, 48.0)).font(21.0)).clicked() {
            session.client.send(ToServer::BackToLobby);
        }
    });
    let age = session.began.elapsed().as_secs_f32();
    if age < CONFETTI_SECS + 1.6 {
        animate(ui.ctx());
        if best > 0 && age > 1.6 {
            confetti(ui.painter(), area, age - 1.6);
        }
    }
}
