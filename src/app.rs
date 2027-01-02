//! The game window.

use crate::art::{self, art, heading, heavy, icon_button, paint_icon, pattern, semibold};
use crate::emotes;
use crate::friends_window::{self, FriendsWindow};
use crate::pictures_screen::PicturesScreen;
use crate::privacy;
use crate::screens::{self, avatar_texture, Session};
use crate::splash::Splash;
use crate::sound::{self, Effect, Track, Volume};
use crate::table::{animate, drifting_cards, filling, initials, medal, plate_frame, room, seat_color, Chunky};
use eframe::egui::{
    self, vec2, Align, Align2, Button, Color32, CornerRadius, FontId, Frame, Layout, Margin, Rect, RichText, ScrollArea, Sense,
    Stroke, TextEdit, TextureHandle, Ui,
};
use identity_crisis::bots::Bots;
use identity_crisis::characters::Database;
use identity_crisis::discord::{self, Discord};
use identity_crisis::friends::{self, Friends, Overview, Place};
use identity_crisis::game::{Ending, Mode, Phase, MAX_NAME, MAX_PLAYERS, MAX_ROUNDS};
use identity_crisis::net::{self, Client, Finder, FoundGame, FromServer, Me, Server, ToServer};
use identity_crisis::online::{self, Invite};
use identity_crisis::pictures;
use identity_crisis::update::{self, Progress, Update};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const BG: Color32 = Color32::from_rgb(0x0F, 0x12, 0x17);
pub const PANEL: Color32 = Color32::from_rgb(0x15, 0x1B, 0x22);
pub const RAISED: Color32 = Color32::from_rgb(0x1F, 0x29, 0x32);
pub const HOVER: Color32 = Color32::from_rgb(0x2E, 0x3D, 0x49);
pub const TEXT: Color32 = Color32::from_rgb(0xED, 0xF1, 0xF4);
pub const MUTED: Color32 = Color32::from_rgb(0x9A, 0xAA, 0xB7);
/// The logo's green.
pub const ACCENT: Color32 = Color32::from_rgb(0x2F, 0xE3, 0x8E);
/// The trophy's gold, for scores.
pub const GOLD: Color32 = Color32::from_rgb(0xE8, 0xBC, 0x62);
pub const GREEN: Color32 = ACCENT;
pub const CORAL: Color32 = Color32::from_rgb(0xFF, 0x7D, 0x72);

pub struct Setup {
    internet: bool,
    pub mode: Mode,
    pub rounds: u32,
    pub turn_secs: u32,
    /// Who has to guess right before a round ends.
    pub ending: Ending,
    /// Whether the host picks categories. Otherwise they're all random.
    pub choosing: bool,
    /// The category picked for each round. `None` is random.
    pub categories: Vec<Option<String>>,
}

pub struct App {
    me: Me,
    /// The lobby code or address box. Always empty on returning to the menu.
    place: String,
    /// Nobody has set a name on this computer yet, so the menu asks for one.
    naming: bool,
    /// The name box in Settings.
    new_name: String,
    /// Puts the cursor in the name box when the game opens.
    focus_name: bool,
    /// Where to rejoin after a dropped connection.
    dropped_from: Option<String>,
    current_place: Option<String>,
    error: Option<String>,
    setup: Setup,
    /// The settings page is open.
    settings: bool,
    /// The privacy policy or the terms, open over the settings page.
    document: Option<&'static privacy::Document>,
    show_notes: bool,
    update: Option<Update>,
    /// How many characters have a picture.
    picture_count: (usize, usize),
    picture_check: Option<Instant>,
    pictures: Option<PicturesScreen>,
    session: Option<Session>,
    /// The player's Discord picture, and how it looks in Settings.
    discord: Discord,
    discord_preview: Option<(String, Option<egui::TextureHandle>)>,
    friends: Arc<Friends>,
    friends_window: FriendsWindow,
    friends_tried: Instant,
    finder: Option<Finder>,
    found: Vec<FoundGame>,
    my_ip: Option<String>,
}

/// Everything in the window. The game itself, which goes online as soon as it
/// exists, isn't made until the player has accepted the privacy policy and terms.
pub struct Root {
    /// The studio logo, until it has played.
    splash: Option<Splash>,
    ask: privacy::Ask,
    app: Option<App>,
}

impl Root {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        art::load(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx);
        let ask = privacy::Ask::new();
        let app = ask.done().then(|| App::new(&cc.egui_ctx));
        Self { splash: Some(Splash::new(&cc.egui_ctx)), ask, app }
    }
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        let friends = start_friends(ctx);
        let mut me = Me::new(&friends.my_name());
        let naming = me.name.is_empty();
        me.friend = Some(friends.id());
        let waker = ctx.clone();
        Self {
            me,
            discord: Discord::new(move || waker.request_repaint()),
            discord_preview: None,
            friends,
            friends_tried: Instant::now(),
            friends_window: FriendsWindow::default(),
            place: String::new(),
            naming,
            new_name: String::new(),
            focus_name: true,
            dropped_from: None,
            current_place: None,
            error: None,
            setup: Setup {
                internet: true,
                mode: Mode::Voice,
                rounds: 5,
                turn_secs: 0,
                ending: Ending::default(),
                choosing: false,
                categories: vec![None; MAX_ROUNDS as usize],
            },
            settings: false,
            document: None,
            show_notes: true,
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
        let started = Database::load_all().and_then(|db| {
            let groups = db.groups.clone();
            Server::start(net::GAME_PORT, db, self.me.name.trim()).map(|server| (server, groups)).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AddrInUse {
                    "This computer is already hosting a game. Join that one, or close it first.".to_string()
                } else {
                    format!("Could not start hosting: {e}")
                }
            })
        });
        match started {
            Ok((server, groups)) => {
                self.my_ip = net::local_ip();
                let address = format!("127.0.0.1:{}", server.port);
                let waker = ctx.clone();
                let client = Client::connect(&address, &self.me, Some(server.host_key), move || waker.request_repaint());
                let waker = ctx.clone();
                let invite = self.setup.internet.then(|| {
                    Invite::open(server.port, online::public_network(), move || waker.request_repaint())
                });
                self.session = Some(Session::new(client, Some(server), invite.and_then(Result::ok), None).with_groups(groups).with_friends(&self.friends));
                self.entered();
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn join(&mut self, ctx: &egui::Context, place: &str) {
        if friends::friend_code(place).is_some() {
            self.error = Some("That's a friend code. Add it under Friends. Lobby codes have 6 characters.".into());
            return;
        }
        let waker = ctx.clone();
        let client = Client::join(place, &self.me, move || waker.request_repaint());
        self.session = Some(Session::new(client, None, None, None).with_friends(&self.friends));
        self.entered();
        self.current_place = Some(place.to_string());
    }

    /// Starts a game on this computer alone, with bots as the other players.
    fn test_with_bots(&mut self, ctx: &egui::Context) {
        let started = Database::load_all()
            .and_then(|db| Ok((Server::start_private(db.clone()).map_err(|e| format!("Could not start a test game: {e}"))?, db)));
        match started {
            Ok((server, db)) => {
                let mut me = self.me.clone();
                if me.name.trim().is_empty() {
                    me.name = "You".into();
                }
                let waker = ctx.clone();
                let address = format!("127.0.0.1:{}", server.port);
                let client = Client::connect(&address, &me, Some(server.host_key), move || waker.request_repaint());
                let groups = db.groups.clone();
                let mut bots = Bots::new(server.port, db, 1.0);
                for _ in 0..3 {
                    bots.add();
                }
                self.session = Some(Session::new(client, Some(server), None, Some(bots)).with_groups(groups));
                self.entered();
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// The game this player is in, if friends could join it by code.
    fn place(&self) -> Option<Place> {
        let session = self.session.as_ref().filter(|s| s.bots.is_none())?;
        let view = session.view.as_ref().filter(|v| v.players.len() < MAX_PLAYERS)?;
        let code = match &session.invite {
            Some(invite) => (invite.status() == online::Status::Ready).then(|| invite.code().clone()),
            None => online::Code::parse(self.current_place.as_deref()?),
        }?;
        Some(Place { code: code.text().into(), players: view.players.len(), started: view.phase != Phase::Lobby })
    }

    fn friends_layer(&mut self, ctx: &egui::Context) {
        // After an update, the old copy can take a moment to close and let go.
        if self.friends.busy && self.session.is_none() && self.friends_tried.elapsed() > Duration::from_secs(3) {
            self.friends_tried = Instant::now();
            self.friends = start_friends(ctx);
            self.me.friend = Some(self.friends.id());
        }
        let here = self.place();
        self.friends.set_place(here.clone());
        if let Some(session) = &mut self.session {
            self.friends_window.open |= std::mem::take(&mut session.invite_friends);
        }
        let overview = self.friends.overview();
        if self.friends_window.has_news(&overview) {
            sound::play(Effect::Join);
            if !ctx.input(|i| i.focused) {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            }
        }
        let joining = match &self.session {
            Some(s) if s.server.is_some() => "Close my game and join",
            Some(_) => "Leave this game and join",
            None => "Join",
        };
        let friends = self.friends.clone();
        if let Some(code) = self.friends_window.show(ctx, &friends, &overview, here.as_ref(), joining) {
            self.join_friend(ctx, &code);
        }
    }

    fn join_friend(&mut self, ctx: &egui::Context, code: &str) {
        if self.session.is_some() {
            self.back_to_menu();
        }
        self.settings = false;
        self.pictures = None;
        self.friends_window.open = false;
        if self.me.name.trim().is_empty() {
            self.me.name = self.friends.my_name();
        }
        if self.me.name.trim().is_empty() {
            self.error = Some(format!("Type your name, then join with the code {code}."));
            self.place = code.to_string();
            self.focus_name = true;
            return;
        }
        self.join(ctx, code);
    }

    fn entered(&mut self) {
        self.keep_name();
        self.error = None;
        self.finder = None;
        self.dropped_from = None;
        self.current_place = None;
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
        session.share_avatar(self.discord.picture(), ctx);
        while let Ok(news) = session.client.inbox.try_recv() {
            match news {
                FromServer::Welcome(categories) => session.categories = categories,
                FromServer::State(view) => {
                    session.update(*view, ctx);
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
                FromServer::Emote { player, emote } => session.emotes.show(player, emote),
                FromServer::Avatar { player, jpeg } => session.show_avatar(player, jpeg, ctx),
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
                if self.naming {
                    self.first_name(ui);
                } else {
                    let mut line = egui::text::LayoutJob::default();
                    let part = |font, color| egui::TextFormat { font_id: font, color, valign: Align::Center, ..Default::default() };
                    line.append("Playing as ", 0.0, part(FontId::proportional(18.0), MUTED));
                    line.append(&self.me.name, 0.0, part(heavy(22.0), ACCENT));
                    ui.label(line).on_hover_text("You can change your name in Settings");
                }
                ui.add_space(16.0);
                let ready = !self.me.name.trim().is_empty();
                ui.allocate_ui(vec2(840.0, 300.0), |ui| {
                    ui.columns(2, |col| {
                        card(&mut col[0], |ui| self.host_card(ui, &ctx, ready));
                        card(&mut col[1], |ui| self.join_card(ui, &ctx, ready));
                    });
                });
                ui.add_space(14.0);
                ui.allocate_ui_with_layout(vec2(348.0, 48.0), Layout::left_to_right(Align::Center), |ui| {
                    let overview = self.friends.overview();
                    let friends = Chunky::new(&friends_window::button_text(&overview), seat_color(0)).min_size(vec2(170.0, 42.0));
                    if ui.add(friends).clicked() {
                        self.friends_window.open = !self.friends_window.open;
                    }
                    if ui.add(Chunky::new("Settings", seat_color(5)).min_size(vec2(170.0, 42.0))).clicked() {
                        self.settings = true;
                        self.new_name = self.me.name.clone();
                        self.error = None;
                    }
                });
            });
        });
    }

    /// Asks for a name, the first time only.
    fn first_name(&mut self, ui: &mut Ui) {
        ui.allocate_ui_with_layout(vec2(840.0, 48.0), Layout::left_to_right(Align::Center), |ui| {
            ui.label(RichText::new("Your name").size(17.0));
            let field = TextEdit::singleline(&mut self.me.name)
                .hint_text("Type your name once and the game remembers it")
                .char_limit(MAX_NAME)
                .desired_width(ui.available_width() - 130.0)
                .margin(10);
            let field = ui.add(field);
            if std::mem::take(&mut self.focus_name) {
                field.request_focus();
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = !self.me.name.trim().is_empty();
            let saved = ui.add_enabled(ready, primary("Save").min_size(vec2(92.0, 38.0))).clicked();
            if ready && (enter || saved) {
                self.keep_name();
            }
        });
    }

    /// Remembers the name for good.
    fn keep_name(&mut self) {
        self.me.name = self.me.name.trim().to_string();
        if !self.me.name.is_empty() {
            self.friends.set_name(&self.me.name);
            self.naming = false;
        }
    }

    fn name_settings(&mut self, ui: &mut Ui) {
        heading(ui, &art().audio, "Your name");
        ui.horizontal(|ui| {
            let field = ui.add(TextEdit::singleline(&mut self.new_name).char_limit(MAX_NAME).desired_width(300.0).margin(10));
            let changed = !self.new_name.trim().is_empty() && self.new_name.trim() != self.me.name;
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let clicked = ui.add_enabled(changed, primary("Save").min_size(vec2(92.0, 38.0))).clicked();
            if changed && (enter || clicked) {
                self.me.name = self.new_name.clone();
                self.keep_name();
            }
        });
        ui.label(RichText::new("The game remembers this until you change it here.").color(MUTED));
    }

    fn discord_settings(&mut self, ui: &mut Ui) {
        heading(ui, &art().lobby, "Discord picture");
        let state = self.discord.state();
        match state {
            discord::State::Off => {
                ui.label(RichText::new("Everyone in your games will see it by your name. They won't see your Discord account.").color(MUTED));
                ui.add_space(6.0);
                if ui.add(Chunky::new("Use my picture", seat_color(5)).min_size(vec2(170.0, 42.0))).clicked() {
                    self.discord.set(true);
                }
                return;
            }
            discord::State::Looking => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Asking Discord").color(MUTED));
                });
            }
            discord::State::Waiting(why) => {
                ui.label(RichText::new(why).color(CORAL));
            }
            discord::State::Ready { name, picture } => {
                if self.discord_preview.as_ref().is_none_or(|(p, _)| *p != picture) {
                    let texture = avatar_texture(ui.ctx(), &picture);
                    self.discord_preview = Some((picture, texture));
                }
                ui.horizontal(|ui| {
                    if let Some((_, Some(texture))) = &self.discord_preview {
                        let (rect, _) = ui.allocate_exact_size(vec2(54.0, 54.0), egui::Sense::hover());
                        medal(ui.painter(), rect.center(), 48.0, texture, ACCENT);
                    }
                    ui.label(RichText::new(format!("Signed in to Discord as {name}")).color(GREEN));
                });
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Turn off").clicked() {
                self.discord.set(false);
            }
            let ready = self.discord.picture().is_some();
            if ready && ui.button("Refresh").on_hover_text("Get it again after changing it on Discord").clicked() {
                self.discord.search();
            }
        });
    }

    /// Restarts into a new version once it has been installed.
    fn finish_update(&mut self, ctx: &egui::Context) {
        if let Some(Progress::Ready(program)) = self.update.as_ref().map(Update::progress) {
            match std::process::Command::new(&program).spawn() {
                Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(_) => self.error = Some("The update is installed. Close the game and open it again.".into()),
            }
            self.update = None;
        }
    }

    fn update_settings(&mut self, ui: &mut Ui) {
        let progress = self.update.as_ref().map(Update::progress);
        heading(ui, &art().timer, "Updates");
        ui.horizontal(|ui| {
            let busy = matches!(progress, Some(Progress::Checking | Progress::Downloading(..)));
            let button = Chunky::new("Check for updates", ACCENT).min_size(vec2(170.0, 42.0)).font(15.0);
            if ui.add_enabled(!busy, button).clicked() {
                let waker = ui.ctx().clone();
                self.update = Some(Update::start(move || waker.request_repaint()));
            }
            let (text, color) = match progress {
                None | Some(Progress::Ready(_)) => (format!("You have version {}", update::VERSION), MUTED),
                Some(Progress::Checking) => ("Checking for updates".into(), MUTED),
                Some(Progress::UpToDate) => (format!("You have the latest version, {}", update::VERSION), GREEN),
                Some(Progress::Downloading(version, done)) => {
                    (format!("Updating to {version}: {:.0}%. The game will restart.", done * 100.0), GREEN)
                }
                Some(Progress::Failed(why)) => (why, CORAL),
            };
            ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
        });
    }

    fn host_card(&mut self, ui: &mut Ui, ctx: &egui::Context, ready: bool) {
        heading(ui, &art().settings, "Host a game");
        ui.label(RichText::new("The game runs on this computer. Keep it open while everyone plays.").color(MUTED));
        ui.add_space(6.0);
        ui.checkbox(&mut self.setup.internet, "Let friends join over the internet");
        self.count_pictures();
        if self.picture_count.0 == 0 {
            ui.label(RichText::new("No pictures found, so players will only see initials. Add them in Settings.").color(CORAL));
        }
        ui.add_space(8.0);
        if ui.add_enabled(ready, primary("Host a game").min_size(vec2(170.0, 46.0)).font(19.0)).clicked() {
            self.host(ctx);
        }
    }

    /// Checks again every couple of seconds, so new files are counted.
    fn count_pictures(&mut self) {
        if self.picture_check.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.picture_check = Some(Instant::now());
            let names = Database::load_all().map(|db| db.names()).unwrap_or_default();
            self.picture_count = (pictures::find(&names).len(), names.len());
        }
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.set_max_width(620.0);
                ui.add_space(((ui.available_height() - if self.discord.available() { 911.0 } else { 776.0 }) / 2.0).max(0.0));
                ui.label(RichText::new("Settings").font(heavy(40.0)).color(ACCENT));
                ui.add_space(12.0);
                if let Some(error) = &self.error {
                    ui.label(RichText::new(error).color(CORAL));
                    ui.add_space(8.0);
                }
                card(ui, |ui| self.name_settings(ui));
                ui.add_space(12.0);
                if self.discord.available() {
                    card(ui, |ui| self.discord_settings(ui));
                    ui.add_space(12.0);
                }
                card(ui, |ui| self.picture_settings(ui, &ctx));
                ui.add_space(12.0);
                card(ui, |ui| {
                    heading(ui, &art().lobby, "Test with bots");
                    ui.label(RichText::new("Try the game without another player. Three bots join a game only you can see.").color(MUTED));
                    ui.add_space(6.0);
                    if ui.add(Chunky::new("Test with bots", seat_color(2)).min_size(vec2(170.0, 42.0))).clicked() {
                        self.test_with_bots(&ctx);
                    }
                });
                ui.add_space(12.0);
                card(ui, |ui| self.update_settings(ui));
                ui.add_space(12.0);
                ui.allocate_ui_with_layout(vec2(308.0, 34.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui.add(Button::new("Privacy policy").min_size(vec2(150.0, 34.0))).clicked() {
                        self.document = Some(&privacy::PRIVACY);
                    }
                    if ui.add(Button::new("Terms of service").min_size(vec2(150.0, 34.0))).clicked() {
                        self.document = Some(&privacy::TERMS);
                    }
                });
                ui.add_space(12.0);
            });
        });
        if let Some(document) = self.document {
            // Escape closes this, not the page behind it.
            if privacy::reader(&ctx, document) {
                self.document = None;
            }
            return;
        }
        // Stays put while the page scrolls.
        let back = egui::Area::new(egui::Id::unique("back")).anchor(Align2::LEFT_TOP, vec2(16.0, 16.0)).show(&ctx, |ui| {
            ui.add(primary("Back").min_size(vec2(110.0, 38.0))).clicked()
        });
        if back.inner || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if !self.new_name.trim().is_empty() {
                self.me.name = self.new_name.clone();
                self.keep_name();
            }
            self.settings = false;
            self.error = None;
        }
    }

    fn picture_settings(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        self.count_pictures();
        heading(ui, &art().settings, "Character pictures");
        let (have, all) = self.picture_count;
        let (text, color) = if have == 0 {
            ("No pictures found, so players will only see initials. Click Choose folder to find yours.".to_string(), CORAL)
        } else {
            (format!("{have} of {all} characters have a picture. Only the host needs them."), MUTED)
        };
        ui.label(RichText::new(text).color(color));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.add(Chunky::new("Add pictures", seat_color(5)).min_size(vec2(170.0, 42.0))).clicked() {
                match PicturesScreen::open(ctx) {
                    Ok(screen) => self.pictures = Some(screen),
                    Err(e) => self.error = Some(e),
                }
            }
            let folder = Button::new("Choose folder").min_size(vec2(130.0, 42.0));
            if ui.add(folder).on_hover_text("Pick the folder that holds your character pictures").clicked() {
                if let Some(folder) = pick_folder() {
                    if let Err(e) = pictures::choose_folder(&folder) {
                        self.error = Some(format!("Could not remember that folder: {e}"));
                    }
                    self.picture_check = None;
                }
            }
        });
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
                ui.set_min_height(38.0);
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
                    sound_controls(ui);
                    if session.bots.is_none() {
                        let overview: Overview = self.friends.overview();
                        if ui.button(friends_window::button_text(&overview)).clicked() {
                            self.friends_window.open = !self.friends_window.open;
                        }
                    }
                    if view.phase == Phase::Playing {
                        let text = if self.show_notes { "Hide notes" } else { "Show notes" };
                        if ui.button(text).clicked() {
                            self.show_notes = !self.show_notes;
                        }
                    }
                    if let Some(bots) = session.bots.as_ref().filter(|_| view.phase == Phase::Playing && view.mode == Mode::Voice) {
                        ui.menu_button("Peek at my card", |ui| {
                            ui.label(bots.peek(view.you).unwrap_or_else(|| "The bots haven't seen it yet".into()));
                        });
                    }
                    if let Some(invite) = session.invite.as_ref().filter(|_| view.phase != Phase::Lobby) {
                        let code = invite.code().text();
                        if ui.button(format!("Code: {code}")).on_hover_text("Click to copy").clicked() {
                            ui.ctx().copy_text(code.to_string());
                        }
                    }
                    // Whatever room is left goes to the title and category.
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let (logo, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
                        paint_icon(ui, &art().logo, logo, 1.0);
                        let in_round = matches!(view.phase, Phase::Playing | Phase::Reveal);
                        if !in_round || ui.available_width() > 560.0 {
                            ui.label(RichText::new("IDENTITY").font(heavy(20.0)));
                            ui.label(RichText::new("CRISIS").font(heavy(20.0)).color(ACCENT));
                            ui.add_space(10.0);
                        }
                        if !in_round {
                            return;
                        }
                        ui.label(RichText::new(format!("Round {} of {}", view.round, view.rounds)).size(17.0).color(MUTED));
                        // The category is also by the guess box, so it can go when space is short.
                        if let Some(group) = view.group.as_ref().filter(|_| ui.available_width() > 130.0) {
                            Frame::new().fill(ACCENT).corner_radius(14).inner_margin(Margin::symmetric(14, 4)).show(ui, |ui| {
                                let text = RichText::new(format!("Category: {group}")).font(semibold(16.0)).color(BG);
                                ui.add(egui::Label::new(text).truncate());
                            });
                        }
                    });
                });
            });
        });
        if view.phase == Phase::Playing && self.show_notes {
            egui::Panel::right("notes")
                .resizable(false)
                .exact_size(258.0)
                .frame(Frame::new().fill(PANEL).inner_margin(12))
                .show(ui, |ui| screens::notes(ui, session, &view));
        }
        egui::CentralPanel::default().frame(Frame::new().fill(BG)).show(ui, |ui| {
            ui.set_clip_rect(ui.max_rect());
            session.emotes.spots.clear();
            match view.phase {
                Phase::Lobby => {
                    let address = session.server.as_ref().map(|s| {
                        let ip = self.my_ip.clone().unwrap_or_else(|| "this computer's IP address".into());
                        if s.port == net::GAME_PORT { ip } else { format!("{ip}:{}", s.port) }
                    });
                    screens::lobby(ui, session, &view, host, address, &mut self.setup);
                }
                Phase::Playing => screens::playing(ui, session, &view),
                Phase::Reveal => screens::reveal(ui, session, &view, host),
                Phase::Final => screens::final_scores(ui, session, &view, host),
            }
            emotes::layer(ui, session, &view);
        });
        if leave {
            self.back_to_menu();
        }
    }
}

fn start_friends(ctx: &egui::Context) -> Arc<Friends> {
    let waker = ctx.clone();
    Arc::new(Friends::start(Friends::file(), online::public_network(), move || waker.request_repaint()))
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

impl eframe::App for Root {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.splash.as_mut().is_some_and(|s| s.covers(&ctx)) {
            scale(&ctx, true);
            self.ask.wait();
            return;
        }
        match &mut self.app {
            Some(app) => app.show(ui, frame),
            None => {
                scale(&ctx, true);
                if self.ask.show(ui) {
                    self.app = Some(App::new(&ctx));
                }
            }
        }
        // The last chips fall past the menu.
        self.splash.take_if(|s| s.finish(&ctx));
        // Every button in the game clicks. Cards make their own sound.
        let clicked = ctx.output(|o| {
            o.events.iter().any(|event| match event {
                egui::output::OutputEvent::Clicked(info) => {
                    !matches!(info.role, egui::Role::Label | egui::Role::Slider | egui::Role::TextInput | egui::Role::MultilineTextInput | egui::Role::ListItem)
                }
                _ => false,
            })
        });
        if clicked {
            sound::play(Effect::Click);
        }
    }
}

impl App {
    fn show(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.read_network(&ctx);
        self.screen(ui, frame);
        self.friends_layer(&ctx);
        sound::music(match &self.session {
            Some(session) => session.music(),
            None => Some(Track::Menu),
        });
    }

    fn screen(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let on_menu = self.session.is_none() && self.pictures.is_none();
        scale(&ctx, on_menu);
        if self.session.is_some() {
            self.in_game(ui);
            return;
        }
        egui::CentralPanel::default().frame(Frame::new().fill(BG).inner_margin(18)).show(ui, |ui| {
            let whole = ui.max_rect().expand(18.0);
            if self.pictures.is_none() {
                room(ui.painter(), whole);
                drifting_cards(ui.painter(), whole, ui.input(|i| i.time));
                animate(&ctx);
            } else {
                pattern(ui.painter(), whole, &art().grid, 0.4);
            }
            let Some(screen) = &mut self.pictures else {
                if self.settings {
                    self.settings_page(ui);
                } else {
                    self.home(ui);
                }
                egui::Area::new(egui::Id::unique("sound")).anchor(Align2::RIGHT_TOP, vec2(-16.0, 16.0)).show(&ctx, sound_controls);
                return self.finish_update(&ctx);
            };
            if screen.show(ui) {
                self.pictures = None;
                self.picture_check = None;
            }
        });
    }
}

/// The volume slider, beside a button for finer control.
fn sound_controls(ui: &mut Ui) {
    let mut volume = sound::volume();
    let on = volume.all > 0.0;
    Frame::new().fill(PANEL).stroke(Stroke::new(1.0, HOVER)).corner_radius(10).inner_margin(Margin::symmetric(4, 0)).show(ui, |ui| {
        // Reads left to right even in the right-aligned top bar.
        ui.allocate_ui_with_layout(vec2(196.0, 36.0), Layout::left_to_right(Align::Center), |ui| {
            let button = icon_button(ui, &art().audio, "Sound", vec2(92.0, 32.0), on);
            sound_menu(button, volume);
            volume = sound::volume();
            ui.spacing_mut().slider_width = 88.0;
            ui.visuals_mut().selection.bg_fill = ACCENT;
            let slider = ui.add(egui::Slider::new(&mut volume.all, 0.0..=1.0).show_value(false).trailing_fill(true));
            if slider.changed() {
                sound::set_volume(volume);
            }
            if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                volume.save();
                sound::play_at(Effect::Click, 0.05, 1.0, 0.0);
            }
            slider.on_hover_text(format!("Volume {:.0}%", volume.all * 100.0));
        });
    });
}

/// Separate levels for the music and the sounds.
fn sound_menu(button: egui::Response, mut volume: Volume) {
    let on = volume.all > 0.0;
    egui::Popup::menu(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).frame(plate_frame()).show(|ui| {
        ui.set_width(250.0);
        let before = volume;
        let mut done = false;
        egui::Grid::new("volume").num_columns(2).spacing(vec2(12.0, 10.0)).show(ui, |ui| {
            let rows = [
                ("Music", &mut volume.music, None),
                ("Sounds", &mut volume.effects, Some(Effect::Flip)),
                ("Your turn", &mut volume.turn, Some(Effect::Turn)),
            ];
            for (name, level, sample) in rows {
                ui.label(name);
                let mut percent = (*level * 100.0).round() as u32;
                let old = percent;
                let slider = ui.add(egui::Slider::new(&mut percent, 0..=100).suffix("%"));
                if percent != old {
                    *level = percent as f32 / 100.0;
                }
                // Lets go: play it, so they hear what they chose.
                if slider.drag_stopped() || (percent != old && !slider.dragged()) {
                    done = true;
                    if let Some(effect) = sample {
                        sound::play_at(effect, 0.05, 1.0, 0.0);
                    }
                }
                ui.end_row();
            }
        });
        ui.add_space(6.0);
        let text = if on { "Mute all" } else { "Unmute" };
        let clicked = ui.horizontal(|ui| {
            ui.spacing_mut().button_padding = vec2(14.0, 6.0);
            ui.add(Button::new(text).fill(HOVER)).clicked()
        });
        if clicked.inner {
            // Unmuting goes back to what it was.
            let earlier = egui::Id::unique("volume before muting");
            if on {
                ui.data_mut(|d| d.insert_temp(earlier, volume.all));
                volume.all = 0.0;
            } else {
                volume.all = ui.data(|d| d.get_temp(earlier)).unwrap_or(1.0);
            }
            done = true;
        }
        if volume != before {
            sound::set_volume(volume);
        }
        if done {
            volume.save();
        }
    });
}

// ----------------------------------------------------------------- Pictures

/// A square picture that fills its space, or initials when there isn't one.
pub fn paint_portrait(ui: &Ui, texture: Option<&TextureHandle>, index: usize, name: &str, rect: Rect, strength: f32) {
    if let Some(texture) = texture {
        let uv = filling(texture.resolution_vec2(), rect.size());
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
    ui.painter().rect_filled(rect, CornerRadius::same(6), FILLS[index % FILLS.len()].gamma_multiply(strength));
    let font = FontId::proportional(rect.height() * 0.4);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, initials(name), font, TEXT.gamma_multiply(strength));
}

// ------------------------------------------------------------------- Styling

fn card<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    plate_frame()
        .inner_margin(20)
        .show(ui, |ui| {
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.set_width(ui.available_width());
                contents(ui)
            })
            .inner
        })
        .inner
}

pub fn primary(text: &str) -> Chunky {
    Chunky::new(text, ACCENT)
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
            w.corner_radius = CornerRadius::same(10);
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
