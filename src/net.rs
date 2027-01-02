//! Host and player networking: one line of JSON per message over TCP, plus a
//! small UDP exchange that finds games on the local network. Internet games use
//! the same messages, carried by `online.rs`.

use crate::characters::{Category, Character, Database};
use crate::game::{Ending, Game, Mode, PlayerId, View};
use crate::online::{self, Tunnel};
use crate::pictures;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// Raise this when the messages below change, so old copies get a clear error.
pub const VERSION: u32 = 3;
pub const GAME_PORT: u16 = 7878;
pub const FINDER_PORT: u16 = 7879;

/// How many emotes there are. They're sent by number, counting from 0.
pub const EMOTES: u8 = 8;
/// The least time between one player's emotes, so nobody can flood the table.
const EMOTE_GAP: Duration = Duration::from_millis(500);

/// The least time between one player's changes of picture.
pub const AVATAR_GAP: Duration = Duration::from_secs(2);
/// The longest line a player can send. Their own picture is the longest.
const MAX_LINE: u64 = pictures::AVATAR_LETTERS as u64 + 100;

const PING_EVERY: Duration = Duration::from_secs(4);
const GIVE_UP_AFTER: Duration = Duration::from_secs(15);
const MAX_CONNECTIONS: usize = 40;
// Unseen by players, and unchanged so older copies can still find games.
const FINDER_CALL: &[u8] = b"WHO-AM-I?";
const FINDER_REPLY: &str = "WHO-AM-I!";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ToServer {
    Hello {
        version: u32,
        name: String,
        host_key: Option<u64>,
        /// The same each time one copy of the game connects, so someone who
        /// reconnects replaces their old connection.
        #[serde(default)]
        device: u64,
        /// Lets the other players add this one as a friend.
        #[serde(default)]
        friend: Option<String>,
        /// Whether this copy understands emotes. Older ones would disconnect.
        #[serde(default)]
        emotes: bool,
        /// Whether it understands players' own pictures, in the same way.
        #[serde(default)]
        avatars: bool,
    },
    /// `categories` has the choice for each round. `None` is random.
    Start { mode: Mode, rounds: u32, turn_secs: u32, categories: Vec<Option<String>>, ending: Ending },
    /// Changes the category of a coming round.
    Choose { round: u32, category: Option<String> },
    Ask(usize),
    Guess(String),
    EndTurn,
    /// Asks for this player's one hint of the round.
    Hint,
    /// Asks for the picture of a character this player has been shown. Players
    /// fetch them one at a time, so pictures never hold up the game.
    Picture(usize),
    /// Shows everyone an emote. Only for hosts whose `View` says they have them.
    Emote(u8),
    /// This player's own picture, or `None` to take it down. Only for hosts
    /// whose `View` says they pass them on.
    Avatar(Option<String>),
    /// The host sends someone away.
    Remove(PlayerId),
    Next,
    EndRound,
    BackToLobby,
    Ping,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ToPlayer {
    Welcome(Vec<Category>),
    /// The connection is over, and why.
    Refused(String),
    State(Box<View>),
    /// Everything about a character, sent just before the first state that
    /// shows it. A player's copy never holds a character they shouldn't know.
    Card { character: usize, info: Character },
    /// No picture is `None`.
    Picture { character: usize, jpeg: Option<String> },
    /// A message for this player alone.
    Notice(String),
    /// Someone used an emote.
    Emote { player: PlayerId, emote: u8 },
    /// A player's own picture, or `None` once they've taken it down.
    Avatar { player: PlayerId, jpeg: Option<String> },
    Ping,
}

pub(crate) fn encode<T: Serialize>(message: &T) -> String {
    let mut line = serde_json::to_string(message).expect("messages always encode");
    line.push('\n');
    line
}

/// Reads one message, refusing any line longer than `limit` bytes.
fn read_message<T: DeserializeOwned>(reader: &mut impl BufRead, limit: u64) -> io::Result<T> {
    let mut line = Vec::new();
    reader.take(limit).read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    serde_json::from_slice(&line).map_err(io::Error::from)
}

// ---------------------------------------------------------------- Host side

enum Event {
    Connected { id: PlayerId, out: SyncSender<String>, stream: TcpStream },
    Message { id: PlayerId, message: ToServer },
    Gone { id: PlayerId },
    /// A picture has been read from disk and is ready to send.
    PictureReady { character: usize, message: String },
}

/// A running game host. Dropping it closes the game for everyone.
pub struct Server {
    pub port: u16,
    pub host_key: u64,
    stop: Arc<AtomicBool>,
    game: Option<thread::JoinHandle<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Waits until everyone has been told, which takes a moment at most.
        if let Some(game) = self.game.take() {
            let _ = game.join();
        }
    }
}

impl Server {
    pub fn start(port: u16, db: Database, host_name: &str) -> io::Result<Self> {
        Self::launch(TcpListener::bind(("0.0.0.0", port))?, db, Some(host_name))
    }

    /// A game only this computer can join, for playing with bots.
    pub fn start_private(db: Database) -> io::Result<Self> {
        Self::launch(TcpListener::bind(("127.0.0.1", 0))?, db, None)
    }

    fn launch(listener: TcpListener, db: Database, announce_as: Option<&str>) -> io::Result<Self> {
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let host_key = fastrand::u64(..);
        let players = Arc::new(AtomicUsize::new(0));
        let (events, inbox) = mpsc::channel();

        {
            let (stop, events) = (stop.clone(), events.clone());
            thread::spawn(move || accept_players(listener, events, stop));
        }
        let game = {
            let (stop, players) = (stop.clone(), players.clone());
            thread::spawn(move || run_game(db, events, inbox, host_key, stop, players))
        };
        if let Some(name) = announce_as {
            let (stop, name) = (stop.clone(), name.to_string());
            thread::spawn(move || answer_finders(name, port, stop, players));
        }
        Ok(Self { port, host_key, stop, game: Some(game) })
    }
}

fn accept_players(listener: TcpListener, events: Sender<Event>, stop: Arc<AtomicBool>) {
    let open = Arc::new(AtomicUsize::new(0));
    let mut next_id = 1;
    while !stop.load(Ordering::Relaxed) {
        let Ok((stream, _)) = listener.accept() else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        if open.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
            continue;
        }
        let id = next_id;
        next_id += 1;
        let (events, open) = (events.clone(), open.clone());
        open.fetch_add(1, Ordering::Relaxed);
        thread::spawn(move || {
            let _ = serve_player(id, stream, &events);
            let _ = events.send(Event::Gone { id });
            open.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

fn serve_player(id: PlayerId, stream: TcpStream, events: &Sender<Event>) -> io::Result<()> {
    // On Windows an accepted socket inherits the listener's non-blocking mode.
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(GIVE_UP_AFTER))?;
    stream.set_write_timeout(Some(GIVE_UP_AFTER))?;

    let (out, lines) = mpsc::sync_channel::<String>(64);
    let writer = stream.try_clone()?;
    thread::spawn(move || write_lines(writer, lines, encode(&ToPlayer::Ping)));

    let _ = events.send(Event::Connected { id, out, stream: stream.try_clone()? });
    let mut reader = BufReader::new(stream);
    loop {
        let message = read_message(&mut reader, MAX_LINE)?;
        if events.send(Event::Message { id, message }).is_err() {
            return Ok(());
        }
    }
}

/// Sends queued lines, and a ping whenever it has been quiet for a while.
fn write_lines(mut stream: TcpStream, lines: Receiver<String>, ping: String) {
    loop {
        let line = match lines.recv_timeout(PING_EVERY) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => ping.clone(),
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if stream.write_all(line.as_bytes()).is_err() {
            break;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

struct Connection {
    out: SyncSender<String>,
    stream: TcpStream,
    joined: bool,
    /// Whether their copy understands emotes, and when they last used one.
    emotes: bool,
    emoted: Option<Instant>,
    /// Whether their copy understands players' own pictures, when they last
    /// changed theirs, and the message that shows it.
    avatars: bool,
    pictured: Option<Instant>,
    avatar: Option<String>,
    device: u64,
    /// Characters this player has been shown.
    shown: HashSet<usize>,
    /// Pictures they asked for that are still being read from disk.
    waiting: HashSet<usize>,
}

/// Owns the game. Every change goes through this one thread, so two players
/// clicking at the same moment are always handled in a definite order.
fn run_game(
    db: Database,
    events: Sender<Event>,
    inbox: Receiver<Event>,
    host_key: u64,
    stop: Arc<AtomicBool>,
    player_count: Arc<AtomicUsize>,
) {
    let welcome = encode(&ToPlayer::Welcome(db.categories.clone()));
    let names = db.names();
    let characters = db.characters.clone();
    // Looked up once per round, so pictures added between rounds are used.
    let mut files: HashMap<usize, PathBuf> = pictures::find(&names);
    let mut files_round = 0;
    let mut removed: HashSet<u64> = HashSet::new();
    let mut game = Game::new(db);
    let mut connections: HashMap<PlayerId, Connection> = HashMap::new();
    let mut pictures: HashMap<usize, String> = HashMap::new();

    while !stop.load(Ordering::Relaxed) {
        let event = inbox.recv_timeout(Duration::from_millis(100));
        let now = Instant::now();
        let mut changed = game.tick(now);
        match event {
            Ok(Event::Connected { id, out, stream }) => {
                connections.insert(id, Connection { out, stream, joined: false, emotes: false, emoted: None, avatars: false, pictured: None, avatar: None, device: 0, shown: HashSet::new(), waiting: HashSet::new() });
            }
            Ok(Event::PictureReady { character, message }) => {
                for c in connections.values_mut().filter(|c| c.waiting.contains(&character)) {
                    c.waiting.remove(&character);
                    let _ = c.out.try_send(message.clone());
                }
                pictures.insert(character, message);
            }
            Ok(Event::Gone { id }) => {
                if connections.remove(&id).is_some_and(|c| c.joined) {
                    game.leave(id, now);
                    changed = true;
                }
            }
            Ok(Event::Message { id, message }) => {
                if let ToServer::Hello { device, .. } = &message {
                    // After a dropped connection, the old one can linger for a
                    // while. Retire it so its score and name are free again.
                    let old = connections.iter().find(|(i, c)| **i != id && c.joined && c.device == *device);
                    if let Some(old) = old.map(|(i, _)| *i).filter(|_| *device != 0) {
                        if let Some(c) = connections.remove(&old) {
                            let _ = c.stream.shutdown(Shutdown::Both);
                        }
                        game.leave(old, now);
                        changed = true;
                    }
                }
                let Some(connection) = connections.get_mut(&id) else { continue };
                match (connection.joined, message) {
                    (_, ToServer::Ping) => {}
                    (false, ToServer::Hello { version, name, host_key: key, device, friend, emotes, avatars }) => {
                        let result = if removed.contains(&device) && device != 0 {
                            Err("The host removed you from this game.".to_string())
                        } else if version == VERSION {
                            game.join(id, &name, key == Some(host_key))
                        } else {
                            Err("The host has a different version of the game. Everyone should press Check for updates in Settings.".into())
                        };
                        match result {
                            Ok(()) => {
                                connection.joined = true;
                                game.set_friend_code(id, friend);
                                connection.device = device;
                                connection.emotes = emotes;
                                connection.avatars = avatars;
                                changed = true;
                                let out = connection.out.clone();
                                let _ = out.try_send(welcome.clone());
                                if avatars {
                                    for avatar in connections.values().filter_map(|c| c.avatar.clone()) {
                                        let _ = out.try_send(avatar);
                                    }
                                }
                            }
                            Err(reason) => {
                                let _ = connection.out.try_send(encode(&ToPlayer::Refused(reason)));
                                // Dropping the sender closes the socket after that line is sent.
                                connections.remove(&id);
                            }
                        }
                    }
                    (true, ToServer::Picture(character)) if connection.shown.contains(&character) => {
                        if let Some(message) = pictures.get(&character) {
                            let _ = connection.out.try_send(message.clone());
                        } else if let Some(path) = files.get(&character).cloned() {
                            let started = connections.values().any(|c| c.waiting.contains(&character));
                            if let Some(c) = connections.get_mut(&id) {
                                c.waiting.insert(character);
                            }
                            if !started {
                                let events = events.clone();
                                thread::spawn(move || {
                                    let jpeg = pictures::encode(&path);
                                    let message = encode(&ToPlayer::Picture { character, jpeg });
                                    let _ = events.send(Event::PictureReady { character, message });
                                });
                            }
                        } else {
                            let _ = connection.out.try_send(encode(&ToPlayer::Picture { character, jpeg: None }));
                        }
                    }
                    (true, ToServer::Guess(text)) => {
                        if let Some(notice) = game.guess(id, &text, now) {
                            let _ = connection.out.try_send(encode(&ToPlayer::Notice(notice)));
                        }
                        changed = true;
                    }
                    (true, ToServer::Hint) => {
                        if let Some(notice) = game.hint(id) {
                            let _ = connection.out.try_send(encode(&ToPlayer::Notice(notice)));
                        }
                        changed = true;
                    }
                    (true, ToServer::Emote(emote)) => {
                        let ready = connection.emoted.is_none_or(|at| now.duration_since(at) >= EMOTE_GAP);
                        if emote < EMOTES && ready {
                            connection.emoted = Some(now);
                            let message = encode(&ToPlayer::Emote { player: id, emote });
                            for c in connections.values().filter(|c| c.joined && c.emotes) {
                                // Not worth disconnecting anyone who's behind.
                                let _ = c.out.try_send(message.clone());
                            }
                        }
                    }
                    (true, ToServer::Avatar(jpeg)) => {
                        let ready = connection.pictured.is_none_or(|at| now.duration_since(at) >= AVATAR_GAP);
                        // Nobody is sent a picture that doesn't open.
                        if ready && jpeg.as_ref().is_none_or(|j| pictures::decode_avatar(j).is_some()) {
                            connection.pictured = Some(now);
                            let shown = jpeg.is_some();
                            let message = encode(&ToPlayer::Avatar { player: id, jpeg });
                            connection.avatar = shown.then(|| message.clone());
                            for c in connections.values().filter(|c| c.joined && c.avatars) {
                                let _ = c.out.try_send(message.clone());
                            }
                        }
                    }
                    (true, ToServer::Remove(target)) => {
                        if game.may_remove(id, target) {
                            if let Some(c) = connections.remove(&target) {
                                removed.insert(c.device);
                                let reason = ToPlayer::Refused("The host removed you from this game.".into());
                                let _ = c.out.try_send(encode(&reason));
                                game.leave(target, now);
                                changed = true;
                            }
                        }
                    }
                    (true, message) => {
                        match message {
                            ToServer::Start { mode, rounds, turn_secs, categories, ending } => {
                                game.choose_all(id, &categories);
                                game.start(id, mode, rounds, turn_secs, ending, now);
                            }
                            ToServer::Choose { round, category } => game.choose(id, round, category.as_deref()),
                            ToServer::Ask(question) => game.ask(id, question, now),
                            ToServer::EndTurn => game.end_turn(id, now),
                            ToServer::Next => game.next(id, now),
                            ToServer::EndRound => game.end_round(id),
                            ToServer::BackToLobby => game.back_to_lobby(id),
                            ToServer::Hello { .. }
                            | ToServer::Guess(_)
                            | ToServer::Hint
                            | ToServer::Picture(_)
                            | ToServer::Emote(_)
                            | ToServer::Avatar(_)
                            | ToServer::Remove(_)
                            | ToServer::Ping => {}
                        }
                        changed = true;
                    }
                    (false, _) => {
                        let _ = connection.stream.shutdown(Shutdown::Both);
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if changed {
            player_count.store(game.player_count(), Ordering::Relaxed);
            for (id, c) in connections.iter_mut().filter(|(_, c)| c.joined) {
                let view = game.view_for(*id, now);
                if view.round != files_round {
                    files_round = view.round;
                    files = pictures::find(&names);
                    pictures.clear();
                }
                for character in view.players.iter().filter_map(|p| p.character) {
                    if c.shown.insert(character) {
                        let info = characters[character].clone();
                        let _ = c.out.try_send(encode(&ToPlayer::Card { character, info }));
                    }
                }
                if c.out.try_send(encode(&ToPlayer::State(Box::new(view)))).is_err() {
                    // Too far behind to catch up; its reader will report it gone.
                    let _ = c.stream.shutdown(Shutdown::Both);
                }
            }
        }
    }
    // Each connection closes itself once this last line has gone out.
    let goodbye = encode(&ToPlayer::Refused("The host closed the game.".into()));
    for c in connections.values() {
        let _ = c.out.try_send(goodbye.clone());
    }
    drop(connections);
    thread::sleep(Duration::from_millis(150));
}

fn answer_finders(name: String, port: u16, stop: Arc<AtomicBool>, players: Arc<AtomicUsize>) {
    // Without this port, people can still join by typing the address.
    let Ok(socket) = UdpSocket::bind(("0.0.0.0", FINDER_PORT)) else { return };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(300)));
    let mut buffer = [0; 64];
    while !stop.load(Ordering::Relaxed) {
        if let Ok((n, from)) = socket.recv_from(&mut buffer) {
            if &buffer[..n] == FINDER_CALL {
                let count = players.load(Ordering::Relaxed);
                let reply = format!("{FINDER_REPLY}\t{port}\t{count}\t{name}");
                let _ = socket.send_to(reply.as_bytes(), from);
            }
        }
    }
}

// -------------------------------------------------------------- Player side

pub enum FromServer {
    Welcome(Vec<Category>),
    State(Box<View>),
    Card { character: usize, info: Character },
    Picture { character: usize, jpeg: Option<String> },
    Notice(String),
    Emote { player: PlayerId, emote: u8 },
    Avatar { player: PlayerId, jpeg: Option<String> },
    /// The connection is over, with a reason to show the player. `dropped` is
    /// true when a working connection failed, so rejoining makes sense.
    Closed { reason: String, dropped: bool },
}

/// A player's connection. Dropping it leaves the game.
pub struct Client {
    out: Sender<String>,
    pub inbox: Receiver<FromServer>,
    /// Set when playing over the internet. Declared last so it closes last.
    _tunnel: Option<Tunnel>,
}

/// Who is connecting.
#[derive(Clone, Debug)]
pub struct Me {
    pub name: String,
    /// Identifies this running copy of the game.
    pub device: u64,
    /// This player's friend code.
    pub friend: Option<String>,
}

impl Me {
    pub fn new(name: &str) -> Self {
        Self { name: name.trim().to_string(), device: fastrand::u64(1..), friend: None }
    }
}

impl Client {
    /// Joins with a lobby code, or with an address on the local network.
    pub fn join(place: &str, me: &Me, wake: impl Fn() + Send + 'static) -> Self {
        match online::Code::parse(place) {
            Some(code) => Self::join_online(code, me, online::public_network(), wake),
            None => Self::connect(place, me, None, wake),
        }
    }

    /// Runs the ordinary connection through an internet tunnel.
    pub fn join_online(
        code: online::Code,
        me: &Me,
        network: online::Network,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        match Tunnel::open(code, network) {
            Ok(tunnel) => {
                let mut client = Self::connect(&format!("127.0.0.1:{}", tunnel.port), me, None, wake);
                client._tunnel = Some(tunnel);
                client
            }
            Err(e) => {
                let (news, inbox) = mpsc::channel();
                let _ = news.send(FromServer::Closed {
                    reason: format!("Could not start an internet connection: {e}"),
                    dropped: false,
                });
                Self { out: mpsc::channel().0, inbox, _tunnel: None }
            }
        }
    }

    /// Connects in the background. `wake` runs whenever there is news.
    pub fn connect(
        address: &str,
        me: &Me,
        host_key: Option<u64>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (out, lines) = mpsc::channel::<String>();
        let (news, inbox) = mpsc::channel();
        let hello = ToServer::Hello { version: VERSION, name: me.name.clone(), host_key, device: me.device, friend: me.friend.clone(), emotes: true, avatars: true };
        let _ = out.send(encode(&hello));
        let address = address.trim().to_string();
        thread::spawn(move || {
            let (reason, dropped) = match open(&address) {
                Err(reason) => (reason, false),
                Ok(stream) => listen(stream, lines, &news, &wake),
            };
            let _ = news.send(FromServer::Closed { reason, dropped });
            wake();
        });
        Self { out, inbox, _tunnel: None }
    }

    pub fn send(&self, message: ToServer) {
        let _ = self.out.send(encode(&message));
    }
}

fn open(address: &str) -> Result<TcpStream, String> {
    let full = if address.contains(':') { address.to_string() } else { format!("{address}:{GAME_PORT}") };
    let targets = full
        .to_socket_addrs()
        .map_err(|_| format!("\"{address}\" is not an address this computer can find."))?;
    for target in targets.filter(SocketAddr::is_ipv4) {
        if let Ok(stream) = TcpStream::connect_timeout(&target, Duration::from_secs(5)) {
            return Ok(stream);
        }
    }
    Err(format!(
        "No game answered at {address}. Check the address, and that the host allowed the game through Windows Firewall."
    ))
}

fn listen(
    stream: TcpStream,
    lines: Receiver<String>,
    news: &Sender<FromServer>,
    wake: &impl Fn(),
) -> (String, bool) {
    const LOST: &str = "The connection to the host was lost.";
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(GIVE_UP_AFTER));
    let _ = stream.set_write_timeout(Some(GIVE_UP_AFTER));
    let Ok(writer) = stream.try_clone() else { return (LOST.into(), false) };
    // The writer stops, and closes the socket, when the `Client` is dropped.
    let (relay, queue) = mpsc::sync_channel(64);
    thread::spawn(move || write_lines(writer, queue, encode(&ToServer::Ping)));
    thread::spawn(move || {
        for line in lines {
            if relay.send(line).is_err() {
                break;
            }
        }
    });
    let mut reader = BufReader::new(stream);
    let mut joined = false;
    loop {
        let update = match read_message(&mut reader, 4 << 20) {
            Ok(ToPlayer::Ping) => continue,
            Ok(ToPlayer::Welcome(categories)) => {
                joined = true;
                FromServer::Welcome(categories)
            }
            Ok(ToPlayer::State(view)) => FromServer::State(view),
            Ok(ToPlayer::Card { character, info }) => FromServer::Card { character, info },
            Ok(ToPlayer::Notice(text)) => FromServer::Notice(text),
            Ok(ToPlayer::Emote { player, emote }) => FromServer::Emote { player, emote },
            Ok(ToPlayer::Avatar { player, jpeg }) => FromServer::Avatar { player, jpeg },
            Ok(ToPlayer::Picture { character, jpeg }) => FromServer::Picture { character, jpeg },
            Ok(ToPlayer::Refused(reason)) => return (reason, false),
            Err(_) => return (LOST.into(), joined),
        };
        if news.send(update).is_err() {
            return (LOST.into(), false);
        }
        wake();
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FoundGame {
    pub address: String,
    pub host: String,
    pub players: usize,
}

/// Looks for games on the local network until dropped.
pub struct Finder {
    pub inbox: Receiver<Vec<FoundGame>>,
}

impl Finder {
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (news, inbox) = mpsc::channel();
        thread::spawn(move || {
            let Ok(socket) = UdpSocket::bind(("0.0.0.0", 0)) else { return };
            let _ = socket.set_broadcast(true);
            let _ = socket.set_read_timeout(Some(Duration::from_millis(100)));
            loop {
                for target in ["255.255.255.255", "127.0.0.1"] {
                    let _ = socket.send_to(FINDER_CALL, (target, FINDER_PORT));
                }
                let mut found: Vec<FoundGame> = Vec::new();
                let until = Instant::now() + Duration::from_millis(1200);
                let mut buffer = [0; 256];
                while Instant::now() < until {
                    let Ok((n, from)) = socket.recv_from(&mut buffer) else {
                        // Windows can fail at once here if a target refused us.
                        thread::sleep(Duration::from_millis(10));
                        continue;
                    };
                    if let Some(game) = parse_reply(&buffer[..n], from) {
                        if !found.iter().any(|g| g.address == game.address) {
                            found.push(game);
                        }
                    }
                }
                // A game on this computer answers twice; keep its network address.
                if found.len() > 1 {
                    let own = local_ip();
                    let on_lan = own.is_some_and(|ip| found.iter().any(|g| g.address.starts_with(&format!("{ip}:"))));
                    found.retain(|g| !(on_lan && g.address.starts_with("127.")));
                }
                found.sort_by(|a, b| a.address.cmp(&b.address));
                if news.send(found).is_err() {
                    return;
                }
                wake();
            }
        });
        Self { inbox }
    }
}

fn parse_reply(reply: &[u8], from: SocketAddr) -> Option<FoundGame> {
    let text = std::str::from_utf8(reply).ok()?;
    let mut parts = text.splitn(4, '\t');
    if parts.next()? != FINDER_REPLY {
        return None;
    }
    let port: u16 = parts.next()?.parse().ok()?;
    let players = parts.next()?.parse().ok()?;
    let host = parts.next()?.chars().filter(|c| !c.is_control()).take(crate::game::MAX_NAME).collect();
    Some(FoundGame { address: format!("{}:{port}", from.ip()), host, players })
}

/// This computer's address on the local network. Connecting a UDP socket only
/// picks a route; it sends nothing.
pub fn local_ip() -> Option<String> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("8.8.8.8", 80)).ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}
