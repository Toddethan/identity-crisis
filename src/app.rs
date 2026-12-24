//! The game window.

use crate::art::{self, art, brackets, heading, heavy, icon_button, paint_icon, pattern, semibold};
use crate::pictures_screen::PicturesScreen;
use crate::sound;
use eframe::egui::{
    self, vec2, Align, Align2, Button, Color32, CornerRadius, FontId, Frame, Layout, Margin, Rect, RichText, ScrollArea,
    Sense, Stroke, TextEdit, TextureHandle, Ui,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use identity_crisis::characters::{Category, Character, Database, Pack, Question};
use identity_crisis::game::{Entry, Mode, Phase, Player, PlayerId, View, MAX_NAME};
use identity_crisis::net::{self, Client, Finder, FoundGame, FromServer, Me, Server, ToServer};
use identity_crisis::online::{self, Invite, Status};
use identity_crisis::pictures;
use identity_crisis::update::{self, Progress, Update};

pub const BG: Color32 = Color32::from_rgb(0x0F, 0x12, 0x17);
pub const PANEL: Color32 = Color32::from_rgb(0x15, 0x1B, 0x22);
pub const RAISED: Color32 = Color32::from_rgb(0x1F, 0x29, 0x32);
pub const HOVER: Color32 = Color32::from_rgb(0x2E, 0x3D, 0x49);
pub const TEXT: Color32 = Color32::from_rgb(0xED, 0xF1, 0xF4);
pub const MUTED: Color32 = Color32::from_rgb(0x9A, 0xAA, 0xB7);
/// The logo's green.
pub const ACCENT: Color32 = Color32::from_rgb(0x2F, 0xE3, 0x8E);
/// The trophy's gold, for scores.
const GOLD: Color32 = Color32::from_rgb(0xE8, 0xBC, 0x62);
pub const GREEN: Color32 = ACCENT;
pub const CORAL: Color32 = Color32::from_rgb(0xFF, 0x7D, 0x72);

/// A game this player is connected to, or connecting to.
struct Session {
    client: Client,
    /// Present on the host's computer. Dropping it closes the game. It goes
    /// before the invite, so internet players hear the goodbye.
    server: Option<Server>,
    invite: Option<Invite>,
    categories: Vec<Category>,
    view: Option<View>,
    turn_ends: Option<Instant>,
    /// Characters this player has been shown.
    cards: HashMap<usize, Character>,
    gallery: Gallery,
    board: Board,
}

/// This player's own things. Cleared each round.
#[derive(Default)]
struct Board {
    round: u32,
    /// Whose character is on show. `None` means your own.
    focus: Option<PlayerId>,
    guess: String,
    notice: Option<String>,
    /// Answers noted from suggested questions: the question, and yes or no.
    known: Vec<(String, bool)>,
    notes: String,
    suggestion: Option<usize>,
    suggested: HashSet<usize>,
    show_answers: bool,
}

/// Pictures received from the host.
#[derive(Default)]
struct Gallery {
    waiting: VecDeque<usize>,
    busy: bool,
    textures: HashMap<usize, TextureHandle>,
}

impl Gallery {
    fn ask_for_next(&mut self, client: &Client) {
        if !self.busy {
            if let Some(character) = self.waiting.pop_front() {
                self.busy = true;
                client.send(ToServer::Picture(character));
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Setup {
    pack: Pack,
    internet: bool,
    mode: Mode,
    rounds: u32,
    turn_secs: u32,
}

pub struct App {
    me: Me,
    /// The lobby code or address box. Always empty on returning to the menu.
    place: String,
    /// Puts the cursor in the name box when the game opens.
    focus_name: bool,
    /// Where to rejoin after a dropped connection.
    dropped_from: Option<String>,
    current_place: Option<String>,
    error: Option<String>,
    setup: Setup,
    muted: bool,
    update: Option<Update>,
    /// How many characters in the chosen pack have a picture.
    picture_count: (usize, usize),
    picture_check: Option<Instant>,
    pictures: Option<PicturesScreen>,
    session: Option<Session>,
    finder: Option<Finder>,
    found: Vec<FoundGame>,
    my_ip: Option<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        art::load(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx);
        Self {
            me: Me::new(""),
            place: String::new(),
            focus_name: true,
            dropped_from: None,
            current_place: None,
            error: None,
            setup: Setup { pack: Pack::PopCulture, internet: true, mode: Mode::Voice, rounds: 5, turn_secs: 0 },
            muted: false,
            update: None,
            picture_count: (0, 0),
            picture_check: None,
            pictures: None,
            session: None,
            finder: None,
            found: Vec::new(),
            my_ip: net::local_ip(),
        }
    }

    fn host(&mut self, ctx: &egui::Context) {
        let started = Database::load(self.setup.pack).and_then(|db| {
            Server::start(net::GAME_PORT, db, self.me.name.trim()).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AddrInUse {
                    "This computer is already hosting a game. Join that one, or close it first.".to_string()
                } else {
                    format!("Could not start hosting: {e}")
                }
            })
        });
        match started {
            Ok(server) => {
                self.my_ip = net::local_ip();
                let address = format!("127.0.0.1:{}", server.port);
                let waker = ctx.clone();
                let client = Client::connect(&address, &self.me, Some(server.host_key), move || waker.request_repaint());
                let waker = ctx.clone();
                let invite = self.setup.internet.then(|| {
                    Invite::open(server.port, online::public_network(), move || waker.request_repaint())
                });
                self.enter(client, invite.and_then(Result::ok), Some(server));
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn join(&mut self, ctx: &egui::Context, place: &str) {
        let waker = ctx.clone();
        let client = Client::join(place, &self.me, move || waker.request_repaint());
        self.enter(client, None, None);
        self.current_place = Some(place.to_string());
    }

    fn enter(&mut self, client: Client, invite: Option<Invite>, server: Option<Server>) {
        self.error = None;
        self.finder = None;
        self.dropped_from = None;
        self.current_place = None;
        self.session = Some(Session {
            client,
            server,
            invite,
            categories: Vec::new(),
            view: None,
            turn_ends: None,
            cards: HashMap::new(),
            gallery: Gallery::default(),
            board: Board::default(),
        });
    }

    fn back_to_menu(&mut self) {
        self.session = None;
        self.place.clear();
        self.picture_check = None;
    }

    fn read_network(&mut self, ctx: &egui::Context) {
        if let Some(finder) = &self.finder {
            while let Ok(found) = finder.inbox.try_recv() {
                self.found = found;
            }
        }
        let Some(session) = &mut self.session else { return };
        while let Ok(news) = session.client.inbox.try_recv() {
            match news {
                FromServer::Welcome(categories) => session.categories = categories,
                FromServer::State(view) => {
                    if session.update(*view, ctx) && !self.muted {
                        sound::play_chime();
                    }
                }
                FromServer::Card { character, info } => {
                    session.cards.insert(character, info);
                    session.gallery.waiting.push_back(character);
                    session.gallery.ask_for_next(&session.client);
                }
                FromServer::Picture { character, jpeg } => {
                    if let Some(p) = jpeg.and_then(|j| pictures::decode(&j)) {
                        let size = [p.width() as usize, p.height() as usize];
                        let image = egui::ColorImage::from_rgba_unmultiplied(size, &p);
                        let options = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
                        let texture = ctx.load_texture(format!("character {character}"), image, options);
                        session.gallery.textures.insert(character, texture);
                    }
                    session.gallery.busy = false;
                    session.gallery.ask_for_next(&session.client);
                }
                FromServer::Notice(text) => session.board.notice = Some(text),
                FromServer::Closed { reason, dropped } => {
                    self.error = Some(reason);
                    self.dropped_from = self.current_place.take().filter(|_| dropped);
                    self.back_to_menu();
                    return;
                }
            }
        }
    }

    // ---------------------------------------------------------- Home screen

    fn home(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if self.finder.is_none() {
            let waker = ctx.clone();
            self.found.clear();
            self.finder = Some(Finder::start(move || waker.request_repaint()));
        }
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                let space = ui.available_height();
                let height = (space - 420.0).clamp(200.0, 360.0);
                // Sits in the middle of windows that are tall and narrow.
                ui.add_space(((space - height - 420.0) / 2.0).max(0.0));
                let (banner, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                art::fit(ui, &art().banner, banner);
                ui.label(RichText::new("Ask yes or no questions. Be the first to work out who you are.").size(17.0).color(MUTED));
                ui.add_space(14.0);
                if let Some(error) = self.error.clone() {
                    let mut rejoin = false;
                    Frame::new().fill(RAISED).stroke(Stroke::new(1.0, CORAL)).corner_radius(8).inner_margin(12).show(ui, |ui| {
                        ui.set_max_width(640.0);
                        ui.label(RichText::new(error).color(CORAL));
                        if self.dropped_from.is_some() {
                            ui.add_space(4.0);
                            rejoin = ui.add(primary("Rejoin")).clicked();
                        }
                    });
                    ui.add_space(12.0);
                    if rejoin {
                        if let Some(place) = self.dropped_from.clone() {
                            self.join(&ctx, &place);
                        }
                        return;
                    }
                }
                ui.allocate_ui(vec2(840.0, 40.0), |ui| {
                    ui.allocate_ui_with_layout(vec2(840.0, 40.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.label(RichText::new("Your name").size(17.0));
                        let field = TextEdit::singleline(&mut self.me.name)
                            .hint_text("Enter your name to host or join")
                            .char_limit(MAX_NAME)
                            .desired_width(ui.available_width())
                            .margin(10);
                        let field = ui.add(field);
                        if std::mem::take(&mut self.focus_name) {
                            field.request_focus();
                        }
                    });
                });
                ui.add_space(16.0);
                let ready = !self.me.name.trim().is_empty();
                ui.allocate_ui(vec2(840.0, 300.0), |ui| {
                    ui.columns(2, |col| {
                        card(&mut col[0], |ui| self.host_card(ui, &ctx, ready));
                        card(&mut col[1], |ui| self.join_card(ui, &ctx, ready));
                    });
                });
            });
        });
    }

    /// The version and update button in the menu's bottom corner.
    fn update_corner(&mut self, ctx: &egui::Context) {
        let progress = self.update.as_ref().map(Update::progress);
        if let Some(Progress::Ready(program)) = &progress {
            match std::process::Command::new(program).spawn() {
                Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(_) => self.error = Some("The update is installed. Close the game and open it again.".into()),
            }
            self.update = None;
            return;
        }
        egui::Area::new(egui::Id::unique("update")).anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -14.0)).show(ctx, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let busy = matches!(progress, Some(Progress::Checking | Progress::Downloading(..)));
                if ui.add_enabled(!busy, Button::new("Check for updates")).clicked() {
                    let waker = ctx.clone();
                    self.update = Some(Update::start(move || waker.request_repaint()));
                }
                let (text, color) = match progress {
                    None | Some(Progress::Ready(_)) => (format!("Version {}", update::VERSION), MUTED),
                    Some(Progress::Checking) => ("Checking for updates".into(), MUTED),
                    Some(Progress::UpToDate) => (format!("You have the latest version, {}", update::VERSION), GREEN),
                    Some(Progress::Downloading(version, done)) => {
                        (format!("Updating to {version}: {:.0}%. The game will restart.", done * 100.0), GREEN)
                    }
                    Some(Progress::Failed(why)) => (why, CORAL),
                };
                ui.label(RichText::new(text).color(color));
            });
        });
    }

    fn host_card(&mut self, ui: &mut Ui, ctx: &egui::Context, ready: bool) {
        heading(ui, &art().settings, "Host a game");
        ui.label(RichText::new("The game runs on this computer. Keep it open while everyone plays.").color(MUTED));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for pack in Pack::ALL {
                if ui.selectable_value(&mut self.setup.pack, pack, pack.title()).changed() {
                    self.picture_check = None;
                }
            }
        });
        ui.checkbox(&mut self.setup.internet, "Let friends join over the internet");
        // Checks again every couple of seconds, so new files are counted.
        if self.picture_check.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.picture_check = Some(Instant::now());
            let names = Database::load(self.setup.pack).map(|db| db.names()).unwrap_or_default();
            self.picture_count = (pictures::find(&names).len(), names.len());
        }
        let (have, all) = self.picture_count;
        ui.horizontal(|ui| {
            if ui.button("Add pictures").clicked() {
                match PicturesScreen::open(self.setup.pack, ctx) {
                    Ok(screen) => self.pictures = Some(screen),
                    Err(e) => self.error = Some(e),
                }
            }
            if ui.button("Choose folder").on_hover_text("Pick the folder that holds your character pictures").clicked() {
                if let Some(folder) = pick_folder() {
                    if let Err(e) = pictures::choose_folder(&folder) {
                        self.error = Some(format!("Could not remember that folder: {e}"));
                    }
                    self.picture_check = None;
                }
            }
        });
        let (text, color) = if have == 0 {
            ("No pictures found, so players will only see initials. Click Choose folder to find yours.".to_string(), CORAL)
        } else {
            (format!("{have} of {all} characters have a picture"), MUTED)
        };
        ui.label(RichText::new(text).color(color));
        ui.add_space(8.0);
        if ui.add_enabled(ready, primary("Host a game")).clicked() {
            self.host(ctx);
        }
    }

    fn join_card(&mut self, ui: &mut Ui, ctx: &egui::Context, ready: bool) {
        heading(ui, &art().lobby, "Join a game");
        ui.label(RichText::new("Type the lobby code your friend gave you").color(MUTED));
        let mut join = None;
        ui.horizontal(|ui| {
            let field = ui.add(
                TextEdit::singleline(&mut self.place)
                    .hint_text("K7M4QX")
                    .font(FontId::proportional(28.0))
                    .desired_width(210.0)
                    .margin(8),
            );
            if field.changed() && self.place.len() <= online::CODE_LENGTH && !self.place.contains('.') {
                self.place = self.place.to_uppercase();
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ok = ready && !self.place.trim().is_empty();
            let pressed = ui.add_enabled(ok, primary("Join")).clicked();
            if ok && (pressed || enter) {
                let plain = self.place.trim();
                if plain.len() == online::CODE_LENGTH && online::Code::parse(plain).is_none() && !plain.contains(['.', ':']) {
                    self.error = Some("Lobby codes never use O, 0, I or 1. Check the code and try again.".into());
                } else {
                    join = Some(self.place.clone());
                }
            }
        });
        ui.add_space(10.0);
        if self.found.is_empty() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Looking for games on your network").color(MUTED));
            });
        }
        for game in &self.found {
            let plural = if game.players == 1 { "player" } else { "players" };
            let label = format!("Join {}'s game ({} {plural})", game.host, game.players);
            if ui.add_enabled(ready, primary(&label)).on_hover_text(&game.address).clicked() {
                join = Some(game.address.clone());
            }
        }
        if let Some(place) = join {
            self.join(ctx, &place);
        }
    }

    // ---------------------------------------------------------- Game screens

    fn in_game(&mut self, ui: &mut Ui) {
        let session = self.session.as_mut().unwrap();
        let mut leave = false;
        let Some(view) = session.view.clone().filter(|_| !session.categories.is_empty()) else {
            ui.vertical_centered(|ui| {
                ui.add_space(220.0);
                ui.spinner();
                ui.label("Connecting to the host");
                leave = ui.button("Cancel").clicked();
            });
            if leave {
                self.back_to_menu();
            }
            return;
        };
        let host = view.players.iter().any(|p| p.id == view.you && p.host);

        egui::Panel::top("header").frame(Frame::new().fill(BG).inner_margin(Margin::symmetric(18, 10))).show(ui, |ui| {
            ui.horizontal(|ui| {
                let (logo, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
                paint_icon(ui, &art().logo, logo, 1.0);
                ui.label(RichText::new("IDENTITY").font(heavy(20.0)));
                ui.label(RichText::new("CRISIS").font(heavy(20.0)).color(ACCENT));
                if matches!(view.phase, Phase::Playing | Phase::Reveal) {
                    ui.add_space(10.0);
                    ui.label(RichText::new(format!("Round {} of {}", view.round, view.rounds)).size(17.0).color(MUTED));
                    if let Some(group) = &view.group {
                        ui.add_space(6.0);
                        Frame::new().fill(ACCENT).corner_radius(14).inner_margin(Margin::symmetric(14, 4)).show(ui, |ui| {
                            ui.label(RichText::new(format!("Category: {group}")).font(semibold(16.0)).color(BG));
                        });
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let text = if session.server.is_some() { "Close game" } else { "Leave game" };
                    // A second click is needed, so a slip cannot end everyone's game.
                    ui.menu_button(text, |ui| {
                        ui.label(if session.server.is_some() { "This ends the game for everyone." } else { "You can rejoin with the same name." });
                        leave = ui.button(text).clicked();
                    });
                    if host && view.phase == Phase::Playing {
                        ui.menu_button("Skip round", |ui| {
                            ui.label("This ends the round and shows the answers.");
                            if ui.button("Skip round").clicked() {
                                session.client.send(ToServer::EndRound);
                                ui.close();
                            }
                        });
                    }
                    let label = if self.muted { "Chime off" } else { "Chime on" };
                    let chime = icon_button(ui, &art().audio, label, vec2(122.0, 34.0), !self.muted);
                    if chime.on_hover_text("The sound when it's your turn").clicked() {
                        self.muted = !self.muted;
                        if !self.muted {
                            sound::play_chime();
                        }
                    }
                    if let Some(invite) = session.invite.as_ref().filter(|_| view.phase != Phase::Lobby) {
                        let code = invite.code().text();
                        if ui.button(format!("Code: {code}")).on_hover_text("Click to copy").clicked() {
                            ui.ctx().copy_text(code.to_string());
                        }
                    }
                });
            });
        });
        egui::Panel::left("players")
            .resizable(false)
            .exact_size(272.0)
            .frame(Frame::new().fill(PANEL).inner_margin(14))
            .show(ui, |ui| sidebar(ui, session, &view, host));
        if view.phase == Phase::Playing {
            egui::Panel::right("notes")
                .resizable(false)
                .exact_size(276.0)
                .frame(Frame::new().fill(PANEL).inner_margin(14))
                .show(ui, |ui| notes(ui, &mut session.board));
        }
        egui::CentralPanel::default().frame(Frame::new().fill(BG).inner_margin(18)).show(ui, |ui| {
            let (texture, strength) = match view.phase {
                Phase::Lobby => (&art().prints, 0.35),
                Phase::Playing => (&art().grid, 0.5),
                Phase::Reveal | Phase::Final => (&art().shards, 0.45),
            };
            pattern(ui.painter(), ui.max_rect().expand(18.0), texture, strength);
            match view.phase {
            Phase::Lobby => {
                let address = session.server.as_ref().map(|s| {
                    let ip = self.my_ip.clone().unwrap_or_else(|| "this computer's IP address".into());
                    if s.port == net::GAME_PORT { ip } else { format!("{ip}:{}", s.port) }
                });
                lobby(ui, session, &view, host, address, &mut self.setup);
            }
            Phase::Playing => playing(ui, session, &view),
            Phase::Reveal => reveal(ui, session, &view, host),
            Phase::Final => final_scores(ui, &session.client, &view, host),
            }
        });
        if view.phase == Phase::Playing {
            suggestion_popup(ui.ctx(), session, &view);
        }
        if leave {
            self.back_to_menu();
        }
    }
}

impl Session {
    /// Takes in the latest state. Returns true when it has just become this
    /// player's turn.
    fn update(&mut self, view: View, ctx: &egui::Context) -> bool {
        let old = self.view.take();
        if view.phase == Phase::Playing
            && (view.round != self.board.round || old.as_ref().is_none_or(|v| matches!(v.phase, Phase::Lobby | Phase::Final)))
        {
            self.board = Board { round: view.round, ..Default::default() };
        }
        let new_turn = old.as_ref().is_none_or(|v| v.turn != view.turn || v.phase != view.phase);
        if new_turn {
            // Show whoever is asking, since they're who you need to answer.
            self.board.focus = view.turn.filter(|t| *t != view.you);
            self.board.notice = None;
            self.board.suggestion = None;
        }
        let mine = view.turn == Some(view.you);
        let started = mine && old.as_ref().is_none_or(|v| v.turn != Some(v.you) || v.round != view.round);
        if started && !ctx.input(|i| i.focused) {
            // Flashes the taskbar button.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        }
        self.turn_ends = view.turn_ms_left.map(|ms| Instant::now() + Duration::from_millis(ms));
        self.view = Some(view);
        started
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
}

fn pick_folder() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    return rfd::FileDialog::new().set_title("Choose your character pictures folder").pick_folder();
    #[cfg(not(windows))]
    None
}

/// Makes the main menu grow and shrink with the window. Other screens use the
/// extra room to show more instead.
fn scale(ctx: &egui::Context, on_menu: bool) {
    let mut zoom = 1.0;
    if on_menu {
        // Undo the current zoom to get the window's real size.
        let size = ctx.content_rect().size() * ctx.zoom_factor();
        let fit = (size.x / 900.0).min(size.y / 820.0).clamp(0.7, 3.0);
        // In small steps, since text is redrawn at each new size.
        zoom = (fit * 40.0).round() / 40.0;
    }
    if (ctx.zoom_factor() - zoom).abs() > 0.001 {
        ctx.set_zoom_factor(zoom);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.read_network(&ctx);
        let on_menu = self.session.is_none() && self.pictures.is_none();
        scale(&ctx, on_menu);
        if self.session.is_some() {
            self.in_game(ui);
            return;
        }
        egui::CentralPanel::default().frame(Frame::new().fill(BG).inner_margin(18)).show(ui, |ui| {
            pattern(ui.painter(), ui.max_rect().expand(18.0), &art().grid, 0.4);
            let Some(screen) = &mut self.pictures else {
                self.home(ui);
                return self.update_corner(&ctx);
            };
            if screen.show(ui) {
                self.setup.pack = screen.pack();
                self.pictures = None;
                self.picture_check = None;
            }
        });
    }
}

// ------------------------------------------------------------ Side panels

fn sidebar(ui: &mut Ui, session: &mut Session, view: &View, host: bool) {
    if view.phase == Phase::Playing {
        egui::Panel::bottom("suggest").show_separator_line(false).frame(Frame::new().fill(PANEL)).show(ui, |ui| {
            ui.add_space(6.0);
            let size = vec2(ui.available_width(), 52.0);
            if icon_button(ui, &art().ask, "Suggest a question", size, true).clicked() {
                next_suggestion(&mut session.board, view);
            }
        });
    }
    heading(ui, &art().lobby, "Players");
    ui.add_space(4.0);
    let list_height = if view.phase == Phase::Playing { ui.available_height() * 0.68 } else { ui.available_height() };
    ScrollArea::vertical().id_salt("players").max_height(list_height).auto_shrink([false, true]).show(ui, |ui| {
        for p in &view.players {
            player_row(ui, session, view, p, host);
        }
    });
    if view.log.is_empty() || view.phase == Phase::Lobby {
        return;
    }
    ui.add_space(8.0);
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

fn player_row(ui: &mut Ui, session: &mut Session, view: &View, p: &Player, host: bool) {
    let in_round = matches!(view.phase, Phase::Playing | Phase::Reveal);
    let me = p.id == view.you;
    let focused = in_round && if me { session.board.focus.is_none() } else { session.board.focus == Some(p.id) };
    let turn = view.turn == Some(p.id);
    let height = if in_round { 62.0 } else { 44.0 };
    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), height), if in_round { Sense::click() } else { Sense::hover() });
    row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, in_round, &p.name));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let fill = if focused { RAISED } else if in_round && row.hovered() { HOVER } else { PANEL };
    let edge = if turn { Stroke::new(2.0, ACCENT) } else { Stroke::new(1.0, RAISED) };
    ui.painter().rect(rect, CornerRadius::same(8), fill, edge, egui::StrokeKind::Inside);

    let mut left = rect.left() + 10.0;
    if in_round {
        let thumb = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(50.0, 50.0));
        match p.character.filter(|_| p.playing) {
            Some(c) => paint_portrait(ui, session.picture(c), c, session.name(c), thumb, 1.0),
            None => paint_mystery(ui, thumb),
        }
        left = thumb.right() + 10.0;
    }
    let small = match (view.phase, p.solved) {
        (Phase::Playing | Phase::Reveal, Some(points)) => Some((format!("Got it, +{points}"), GREEN)),
        (Phase::Playing, None) if !p.playing => Some(("Joins next round".to_string(), MUTED)),
        (Phase::Playing | Phase::Reveal, None) => {
            Some((p.character.map_or("Identity unknown", |c| session.name(c)).to_string(), MUTED))
        }
        (Phase::Lobby, _) if p.host => Some(("Host".to_string(), MUTED)),
        _ => None,
    };
    let score = if view.phase == Phase::Lobby { String::new() } else { p.score.to_string() };
    let menu_space = if host && !me { 26.0 } else { 0.0 };
    let score_at = rect.right_center() - vec2(10.0 + menu_space, 0.0);
    let score = ui.painter().text(score_at, Align2::RIGHT_CENTER, score, semibold(18.0), GOLD);
    let line = |text: String, size: f32, color: Color32, y: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text, FontId::proportional(size), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width((score.left() - left - 6.0).max(20.0));
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(egui::pos2(left, y - galley.size().y / 2.0), galley, color);
    };
    let name = if me { format!("{} (you)", p.name) } else { p.name.clone() };
    match small {
        Some((text, color)) => {
            line(name, 16.0, TEXT, rect.center().y - 10.0);
            line(text, 13.5, color, rect.center().y + 11.0);
        }
        None => line(name, 16.0, TEXT, rect.center().y),
    }
    if menu_space > 0.0 {
        let spot = Rect::from_center_size(rect.right_center() - vec2(17.0, 0.0), vec2(24.0, 28.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(spot), |ui| {
            ui.spacing_mut().button_padding = vec2(4.0, 2.0);
            ui.menu_button(RichText::new("...").size(14.0), |ui| {
                ui.label(format!("Remove {} from the game?", p.name));
                if ui.button("Remove player").clicked() {
                    session.client.send(ToServer::Remove(p.id));
                    ui.close();
                }
            });
        });
    }
    if in_round && row.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        session.board.focus = (!me).then_some(p.id);
    }
}

/// Right-hand panel: what this player has worked out about themselves.
fn notes(ui: &mut Ui, board: &mut Board) {
    heading(ui, &art().clue, "What I know");
    let half = ui.available_height() * 0.5;
    ScrollArea::vertical().id_salt("known").max_height(half - 20.0).min_scrolled_height(half - 20.0).auto_shrink([false, false]).show(ui, |ui| {
        if board.known.is_empty() {
            ui.label(RichText::new("Answer Yes or No on a suggested question and it shows up here.").color(MUTED));
        }
        let mut remove = None;
        for (i, (question, answer)) in board.known.iter_mut().enumerate() {
            Frame::new().fill(RAISED).corner_radius(6).inner_margin(Margin::symmetric(8, 5)).show(ui, |ui| {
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
    ui.add_space(8.0);
    ui.label(RichText::new("My notes").font(semibold(17.0)));
    ScrollArea::vertical().id_salt("notes").auto_shrink(false).show(ui, |ui| {
        ui.add_sized(
            ui.available_size(),
            TextEdit::multiline(&mut board.notes).hint_text("Type anything you want to remember. Only you can see this.").margin(8),
        );
    });
}

fn next_suggestion(board: &mut Board, view: &View) {
    let fresh: Vec<usize> = view.questions.iter().copied().filter(|q| !board.suggested.contains(q)).collect();
    // The most useful questions come first, with a little variety.
    board.suggestion = fresh.get(fastrand::usize(..fresh.len().clamp(1, 6))).copied();
    match board.suggestion {
        Some(q) => drop(board.suggested.insert(q)),
        None => board.notice = Some("That was every suggestion for this round.".into()),
    }
}

fn suggestion_popup(ctx: &egui::Context, session: &mut Session, view: &View) {
    let Some(number) = session.board.suggestion else { return };
    let Some(question) = session.question(number) else { return };
    let text = question.say.clone().unwrap_or_else(|| question.text.clone());
    egui::Area::new(egui::Id::unique("suggestion"))
        .anchor(Align2::LEFT_BOTTOM, vec2(14.0, -72.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            Frame::new().fill(BG).stroke(Stroke::new(2.0, ACCENT)).corner_radius(12).inner_margin(16).shadow(ui.visuals().popup_shadow).show(ui, |ui| {
                ui.set_width(330.0);
                heading(ui, &art().ask, "Try asking");
                ui.label(RichText::new(&text).size(22.0));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    for (answer, word, color) in [(true, "Yes", GREEN), (false, "No", CORAL)] {
                        let button = Button::new(RichText::new(word).size(16.0).color(BG)).fill(color).min_size(vec2(56.0, 34.0));
                        if ui.add(button).on_hover_text("Save the answer to What I know").clicked() {
                            session.board.known.push((text.clone(), answer));
                            session.board.suggestion = None;
                        }
                    }
                    if ui.add(Button::new("Another").min_size(vec2(76.0, 34.0))).clicked() {
                        next_suggestion(&mut session.board, view);
                    }
                    if ui.add(Button::new("Close").min_size(vec2(60.0, 34.0))).clicked() {
                        session.board.suggestion = None;
                    }
                });
            });
        });
}

// ------------------------------------------------------------------ Screens

fn lobby(ui: &mut Ui, session: &Session, view: &View, host: bool, address: Option<String>, setup: &mut Setup) {
    if let Some(address) = address {
        card(ui, |ui| {
            heading(ui, &art().lobby, "Invite players");
            if let Some(invite) = &session.invite {
                let code = invite.code().text();
                match invite.status() {
                    Status::Ready => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Lobby code").size(18.0).color(MUTED));
                            ui.label(RichText::new(code).font(heavy(48.0)).color(ACCENT));
                            if ui.button("Copy").clicked() {
                                ui.ctx().copy_text(code.to_string());
                            }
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
            }
            let text = format!("On the same Wi-Fi or network, your game appears by itself. If not, they can type {address}");
            ui.label(RichText::new(text).color(MUTED));
        });
        ui.add_space(12.0);
    }
    card(ui, |ui| {
        heading(ui, &art().ask, "How to play");
        if host {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut setup.mode, Mode::Voice, "Voice chat");
                ui.selectable_value(&mut setup.mode, Mode::Computer, "Computer answers");
            });
        }
        if setup.mode == Mode::Voice || !host {
            ui.label("Everyone gets a secret character. You see everyone's except your own.");
            ui.label("On your turn, ask the others yes or no questions out loud and type who you think you are. Press Next turn when you're done.");
        } else {
            ui.label("Everyone hunts the same hidden character. On your turn, click a question for the computer to answer, or type a guess.");
        }
        ui.label("Each round has a random category. Wrong guesses cost nothing.");
        ui.label("The first to get it scores the most, and the last scores nothing.");
    });
    ui.add_space(12.0);
    if !host {
        ui.label(RichText::new("Waiting for the host to start").size(18.0).color(MUTED));
        return;
    }
    card(ui, |ui| {
        heading(ui, &art().settings, "Game settings");
        ui.horizontal(|ui| {
            ui.label("Rounds");
            ui.add(egui::Slider::new(&mut setup.rounds, 1..=20));
            ui.add_space(20.0);
            ui.label("Time per turn");
            for (secs, label) in [(0, "No limit"), (45, "45 s"), (90, "90 s"), (180, "3 min")] {
                ui.selectable_value(&mut setup.turn_secs, secs, label);
            }
        });
        ui.add_space(8.0);
        let ready = view.players.len() >= 2 || setup.mode == Mode::Computer;
        ui.horizontal(|ui| {
            if ui.add_enabled(ready, primary("Start game")).clicked() {
                session.client.send(ToServer::Start { mode: setup.mode, rounds: setup.rounds, turn_secs: setup.turn_secs });
            }
            if !ready {
                ui.label(RichText::new("Waiting for another player. To practice alone, pick Computer answers.").color(MUTED));
            }
        });
    });
}

fn playing(ui: &mut Ui, session: &mut Session, view: &View) {
    let my_turn = view.turn == Some(view.you);
    let voice = view.mode == Mode::Voice;
    let me = view.players.iter().find(|p| p.id == view.you);
    let turn_name = view.players.iter().find(|p| Some(p.id) == view.turn).map_or("", |p| &p.name);
    let (headline, color) = match me {
        _ if my_turn && voice => ("Your turn! Ask out loud".to_string(), ACCENT),
        _ if my_turn => ("Your turn: ask or guess".to_string(), ACCENT),
        Some(p) if p.solved.is_some() => (format!("You got it! {turn_name} is asking"), GREEN),
        Some(p) if !p.playing => ("You join when the next round starts".to_string(), MUTED),
        _ if voice => (format!("{turn_name} is asking"), TEXT),
        _ => (format!("{turn_name} is thinking"), TEXT),
    };
    ui.horizontal(|ui| {
        ui.set_min_height(42.0);
        ui.label(RichText::new(headline).font(semibold(25.0)).color(color));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if my_turn {
                if ui.add(primary("Next turn")).clicked() {
                    session.client.send(ToServer::EndTurn);
                }
            } else if me.is_some_and(|p| p.host) && ui.button("Skip their turn").clicked() {
                session.client.send(ToServer::EndTurn);
            }
            if let Some(ends) = session.turn_ends {
                let left = ends.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32;
                let color = if left <= 10 { CORAL } else { MUTED };
                ui.label(RichText::new(format!("{left} s")).font(semibold(24.0)).color(color));
                let (icon, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
                paint_icon(ui, &art().timer, icon, 1.0);
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            }
        });
    });
    if my_turn {
        guess_box(ui, session);
    }
    ui.add_space(8.0);

    let shown = session.board.focus.and_then(|f| view.players.iter().find(|p| p.id == f)).or(me);
    let Some(player) = shown else { return };
    if let Some(info) = player.character.and_then(|c| Some((c, session.cards.get(&c)?.clone()))) {
        character_card(ui, session, view, player, info.0, &info.1);
    } else if voice {
        mystery(ui, view, player.id == view.you && player.playing);
    } else {
        computer_questions(ui, session, view, my_turn);
    }
}

fn guess_box(ui: &mut Ui, session: &mut Session) {
    ui.horizontal(|ui| {
        let (icon, _) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::hover());
        paint_icon(ui, &art().guess, icon, 1.0);
        let field = ui.add(
            TextEdit::singleline(&mut session.board.guess)
                .id_salt("guess")
                .hint_text("Type who you think you are")
                .font(FontId::proportional(20.0))
                .char_limit(60)
                .desired_width(ui.available_width() - 150.0)
                .margin(10),
        );
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let ready = !session.board.guess.trim().is_empty();
        let clicked = ui.add_enabled(ready, primary("Guess").min_size(vec2(130.0, 42.0))).clicked();
        if ready && (enter || clicked) {
            session.client.send(ToServer::Guess(std::mem::take(&mut session.board.guess)));
            session.board.notice = None;
        }
        if enter || clicked {
            field.request_focus(); // ready for the next try
        }
    });
    if let Some(notice) = &session.board.notice {
        ui.label(RichText::new(notice).size(16.0).color(CORAL));
    }
}

/// The big card: a large picture with everything about the character.
fn character_card(ui: &mut Ui, session: &mut Session, view: &View, player: &Player, index: usize, info: &Character) {
    let space = ui.available_size();
    let me = player.id == view.you;
    Frame::new().fill(PANEL).corner_radius(14).inner_margin(16).show(ui, |ui| {
        ui.set_min_size(space - vec2(32.0, 32.0));
        let inner = ui.available_size();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            let (rect, _) = ui.allocate_exact_size(vec2(inner.x * 0.5, inner.y), Sense::hover());
            paint_large(ui, session.picture(index), index, &info.name, rect);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), inner.y), Layout::top_down(Align::Min), |ui| {
                let who = if me { "You are".to_string() } else { format!("{} is", player.name) };
                ui.label(RichText::new(who).size(16.0).color(MUTED));
                ui.label(RichText::new(&info.name).font(heavy(30.0)).color(ACCENT));
                let answers = session.board.show_answers;
                if ui.button(if answers { "Show details" } else { "Show answer sheet" }).clicked() {
                    session.board.show_answers = !answers;
                }
                ui.add_space(6.0);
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
                    ui.label(RichText::new(&info.about).size(17.0));
                    ui.add_space(8.0);
                    for (label, value) in &info.details {
                        ui.label(RichText::new(label).size(13.0).color(MUTED));
                        ui.label(RichText::new(value).size(16.0));
                        ui.add_space(5.0);
                    }
                });
            });
        });
    });
    brackets(ui.painter(), Rect::from_min_size(ui.min_rect().left_bottom() - vec2(0.0, space.y), space));
}

fn mystery(ui: &mut Ui, view: &View, playing: bool) {
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(14), PANEL);
    pattern(ui.painter(), rect.shrink(4.0), &art().masks, 0.5);
    brackets(ui.painter(), rect);
    let size = (rect.height() * 0.55).min(320.0);
    let logo = Rect::from_center_size(rect.center() - vec2(0.0, 48.0), vec2(size, size));
    egui::Image::new(&art().logo).paint_at(ui, logo);
    let below = egui::pos2(rect.center().x, logo.bottom() + 44.0);
    let plate = Rect::from_center_size(below + vec2(0.0, 14.0), vec2(rect.width().min(560.0) - 24.0, 80.0));
    ui.painter().rect_filled(plate, CornerRadius::same(12), BG.gamma_multiply(0.92));
    let hint = match (&view.group, playing) {
        (_, false) => "Watching this round".to_string(),
        (Some(group), _) => format!("You're in this category: {group}"),
        (None, _) => "Who are you?".to_string(),
    };
    ui.painter().text(below, Align2::CENTER_CENTER, hint, semibold(21.0), TEXT);
    let tip = "Click a player on the left to see who they are";
    ui.painter().text(below + vec2(0.0, 32.0), Align2::CENTER_CENTER, tip, FontId::proportional(15.0), MUTED);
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

fn reveal(ui: &mut Ui, session: &mut Session, view: &View, host: bool) {
    let last = view.round >= view.rounds;
    egui::Panel::bottom("next").show_separator_line(false).frame(Frame::new().inner_margin(Margin::symmetric(0, 8))).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            if !host {
                ui.label(RichText::new("Waiting for the host to continue").size(17.0).color(MUTED));
            } else if ui.add(primary(if last { "See final scores" } else { "Next round" })).clicked() {
                session.client.send(ToServer::Next);
            }
        });
    });
    // Clicking a player opens their card here too.
    let focus = session.board.focus.and_then(|f| view.players.iter().find(|p| p.id == f));
    if let Some((player, c)) = focus.and_then(|p| Some((p, p.character?))) {
        if let Some(info) = session.cards.get(&c).cloned() {
            if ui.button("Back to results").clicked() {
                session.board.focus = None;
            }
            character_card(ui, session, view, player, c, &info);
            return;
        }
    }
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            let mut players: Vec<(&Player, usize)> =
                view.players.iter().filter(|p| p.playing).filter_map(|p| Some((p, p.character?))).collect();
            players.sort_by_key(|(p, _)| std::cmp::Reverse(p.solved));
            let shared = view.mode == Mode::Computer;
            if shared {
                ui.label(RichText::new("The mystery character was").size(20.0).color(MUTED));
                players.truncate(1);
            } else {
                let (icon, _) = ui.allocate_exact_size(vec2(96.0, 96.0), Sense::hover());
                paint_icon(ui, &art().reveal, icon, 1.0);
                ui.label(RichText::new("Identities revealed").font(heavy(34.0)).color(ACCENT));
            }
            ui.add_space(8.0);
            let across = ((ui.available_width() / 210.0) as usize).clamp(1, 5);
            for row in players.chunks(across) {
                ui.allocate_ui(vec2(row.len() as f32 * 208.0, 270.0), |ui| {
                    ui.horizontal_top(|ui| {
                        for (p, character) in row {
                            ui.allocate_ui_with_layout(vec2(200.0, 270.0), Layout::top_down(Align::Center), |ui| {
                                ui.set_width(200.0);
                                let (rect, _) = ui.allocate_exact_size(vec2(170.0, 170.0), Sense::hover());
                                let name = session.name(*character);
                                paint_portrait(ui, session.picture(*character), *character, name, rect, 1.0);
                                if shared {
                                    ui.label(RichText::new(name).font(heavy(24.0)).color(ACCENT));
                                    return;
                                }
                                ui.label(RichText::new(format!("{} was", p.name)).size(14.0).color(MUTED));
                                ui.label(RichText::new(name).size(18.0));
                                match p.solved {
                                    Some(points) => ui.label(RichText::new(format!("Got it, +{points}")).color(GREEN)),
                                    None => ui.label(RichText::new("Didn't get it").color(CORAL)),
                                };
                            });
                        }
                    });
                });
            }
            if shared {
                for p in &view.players {
                    if let Some(points) = p.solved {
                        ui.label(RichText::new(format!("{} +{points}", p.name)).size(18.0).color(GREEN));
                    }
                }
            }
        });
    });
}

fn final_scores(ui: &mut Ui, client: &Client, view: &View, host: bool) {
    let mut ranked = view.players.clone();
    ranked.sort_by_key(|p| std::cmp::Reverse(p.score));
    let best = ranked.first().map_or(0, |p| p.score);
    let winners: Vec<&str> = ranked.iter().filter(|p| p.score == best).map(|p| p.name.as_str()).collect();
    let headline = match winners.as_slice() {
        _ if best == 0 => "Nobody scored".to_string(),
        [one] => format!("{one} wins!"),
        many => format!("It's a tie: {}", many.join(", ")),
    };
    ui.vertical_centered(|ui| {
        ui.add_space(20.0);
        let (icon, _) = ui.allocate_exact_size(vec2(150.0, 150.0), Sense::hover());
        paint_icon(ui, &art().rank, icon, 1.0);
        ui.label(RichText::new(headline).font(heavy(42.0)).color(ACCENT));
        ui.add_space(16.0);
        ui.allocate_ui(vec2(420.0, 200.0), |ui| {
            card(ui, |ui| {
                for p in &ranked {
                    let place = 1 + ranked.iter().filter(|o| o.score > p.score).count();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{place}.  {}", p.name)).size(20.0));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(p.score.to_string()).font(semibold(20.0)).color(GOLD));
                        });
                    });
                }
            });
        });
        ui.add_space(18.0);
        if !host {
            ui.label(RichText::new("Waiting for the host").color(MUTED));
        } else if ui.add(primary("Play again")).clicked() {
            client.send(ToServer::BackToLobby);
        }
    });
}

// ----------------------------------------------------------------- Pictures

/// A square picture that fills its space, or initials when there isn't one.
pub fn paint_portrait(ui: &Ui, texture: Option<&TextureHandle>, index: usize, name: &str, rect: Rect, strength: f32) {
    if let Some(texture) = texture {
        // Trims the longer side. Tall pictures are trimmed from the bottom,
        // because faces tend to be near the top.
        let size = texture.resolution_vec2();
        let (w, h) = ((size.y / size.x).min(1.0), (size.x / size.y).min(1.0));
        let uv = Rect::from_min_size(egui::pos2((1.0 - w) / 2.0, 0.0), vec2(w, h));
        egui::Image::new(texture).uv(uv).corner_radius(6).tint(Color32::WHITE.gamma_multiply(strength)).paint_at(ui, rect);
        return;
    }
    const FILLS: [Color32; 5] = [
        Color32::from_rgb(0x1F, 0x6B, 0x4F),
        Color32::from_rgb(0x2B, 0x5A, 0x6E),
        Color32::from_rgb(0x3F, 0x4E, 0x5C),
        Color32::from_rgb(0x2A, 0x7D, 0x6B),
        Color32::from_rgb(0x4A, 0x5B, 0x44),
    ];
    let initials: String = name.split_whitespace().filter_map(|w| w.chars().next()).take(2).collect();
    ui.painter().rect_filled(rect, CornerRadius::same(6), FILLS[index % FILLS.len()].gamma_multiply(strength));
    let font = FontId::proportional(rect.height() * 0.4);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, initials, font, TEXT.gamma_multiply(strength));
}

/// The whole picture, as large as fits.
fn paint_large(ui: &Ui, texture: Option<&TextureHandle>, index: usize, name: &str, rect: Rect) {
    let Some(texture) = texture else {
        let side = rect.width().min(rect.height());
        let square = Rect::from_min_size(rect.min + vec2((rect.width() - side) / 2.0, 0.0), vec2(side, side));
        return paint_portrait(ui, None, index, name, square, 1.0);
    };
    let size = texture.resolution_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    let fitted = Rect::from_min_size(rect.min + vec2((rect.width() - size.x * scale) / 2.0, 0.0), size * scale);
    egui::Image::new(texture).corner_radius(10).paint_at(ui, fitted);
}

fn paint_mystery(ui: &Ui, rect: Rect) {
    paint_icon(ui, &art().logo, rect, 1.0);
}

// ------------------------------------------------------------------- Styling

fn card<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let shown = Frame::new().fill(PANEL).stroke(Stroke::new(1.0, RAISED)).corner_radius(14).inner_margin(20).show(ui, |ui| {
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.set_width(ui.available_width());
            contents(ui)
        })
        .inner
    });
    brackets(ui.painter(), shown.response.rect);
    shown.inner
}

pub fn primary(text: &str) -> Button<'static> {
    let label = RichText::new(text).font(semibold(17.0)).color(BG);
    // Growing space on both sides centers the label.
    Button::new((egui::Atom::grow(), label, egui::Atom::grow())).fill(ACCENT).min_size(vec2(150.0, 40.0))
}

fn apply_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, HOVER);
        v.extreme_bg_color = Color32::from_rgb(0x0A, 0x0D, 0x11);
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = Color32::from_rgb(0x1A, 0x5C, 0x42);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        for (w, fill) in [
            (&mut v.widgets.inactive, RAISED),
            (&mut v.widgets.hovered, HOVER),
            (&mut v.widgets.active, HOVER),
            (&mut v.widgets.open, HOVER),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 5.0);
        for (kind, size) in [
            (egui::TextStyle::Heading, 20.0),
            (egui::TextStyle::Body, 14.5),
            (egui::TextStyle::Button, 14.5),
        ] {
            style.text_styles.insert(kind, FontId::proportional(size));
        }
    });
}
