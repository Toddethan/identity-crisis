//! The friends list.
//!
//! There's no server of ours that knows who is online. Each copy of the game
//! has a permanent key pair, and the public half is the player's ID. While the
//! game is open it stays reachable under that ID, and friends' copies connect to each other to say who's online, what they're playing, and
//! to send invitations. Friends join games with the ordinary lobby code, which
//! is passed along for them.
//!
//! IDs are too long to read out, so each player also has a short friend code.
//! Both sides turn it into the same key pair, as with lobby codes. The player's
//! game waits there too, and tells whoever asks what the real ID is. The code
//! isn't used again after that.
//!
//! These connections always go through a relay, so adding someone doesn't show
//! them your IP address.

use crate::game::MAX_NAME;
use crate::online::{key_from, random_letters, read_letters, Code, Network, Worker};
use iroh::endpoint::{Connection, RecvStream};
use iroh::{Endpoint, PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::Notify;
use tokio::time::timeout;

const PROTOCOL: &[u8] = b"identity-crisis/friends/1";
/// For asking who a friend code belongs to.
const LOOKUP: &[u8] = b"identity-crisis/friend-code/1";
const SHORT_LENGTH: usize = 8;
const DIAL_LIMIT: Duration = Duration::from_secs(15);
/// Friends who come online connect by themselves, so this is only a backup.
const DIAL_EVERY: Duration = Duration::from_secs(25);
/// Someone is probably waiting, having just read their code out.
const LOOKUP_EVERY: Duration = Duration::from_secs(10);
const PING_EVERY: Duration = Duration::from_secs(6);
const GIVE_UP_AFTER: Duration = Duration::from_secs(20);
const INVITE_LASTS: Duration = Duration::from_secs(120);
const MAX_LINE: u64 = 2_000;
const MAX_FRIENDS: usize = 200;
/// Strangers' requests waiting for an answer.
const MAX_REQUESTS: usize = 20;
const MAX_LINKS: usize = 300;
/// Friend codes typed in and not found online yet.
const MAX_LOOKUPS: usize = 20;

/// A game that friends can join.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub code: String,
    pub players: usize,
    pub started: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum Message {
    /// "I'm online, and this is what I'm doing." Only sent to friends.
    Here { name: String, place: Option<Place> },
    /// "Can we be friends?"
    Ask { name: String },
    Yes { name: String },
    /// "We aren't friends", or not any more.
    No,
    Invite { code: String },
    Ping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Bond {
    Friends,
    /// This player asked them.
    Asked,
    /// They asked this player.
    AskedMe,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Saved {
    id: PublicKey,
    name: String,
    bond: Bond,
}

/// What's kept between games.
#[derive(Serialize, Deserialize)]
struct Book {
    /// Whoever has this can pose as the player, so it's never shown or sent.
    key: String,
    /// The last name this player used.
    #[serde(default)]
    name: String,
    #[serde(default)]
    people: Vec<Saved>,
    /// This player's own friend code, without the dash.
    #[serde(default)]
    short: String,
    /// Friend codes this player typed in, whose owners haven't been online yet.
    #[serde(default)]
    lookups: Vec<String>,
}

/// One line of the friends list.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Their ID, or their friend code until that's known.
    pub id: String,
    pub name: String,
    pub state: State,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Wants to be friends.
    Request,
    Online(Option<Place>),
    Offline,
    /// Hasn't answered this player's request yet.
    Waiting,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Invitation {
    /// The ID of whoever sent it.
    pub from: String,
    pub name: String,
    pub code: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Connecting,
    Ready,
    Failed(String),
}

/// Everything the friends window shows.
#[derive(Clone, Debug)]
pub struct Overview {
    pub status: Status,
    /// Requests first, then online friends, then the rest.
    pub rows: Vec<Row>,
    pub invitations: Vec<Invitation>,
    /// Goes up with each request or invitation that arrives.
    pub news: u64,
}

struct Shared {
    file: Option<PathBuf>,
    book: Book,
    place: Option<Place>,
    status: Status,
    links: HashMap<PublicKey, Vec<(u64, UnboundedSender<Message>)>>,
    next_link: u64,
    /// What each friend last said they're doing.
    seen: HashMap<PublicKey, Option<Place>>,
    invitations: Vec<(PublicKey, String, Instant)>,
    /// Turned down since the game opened. They don't get to ask again.
    declined: Vec<PublicKey>,
    news: u64,
}

pub struct Friends {
    id: PublicKey,
    shared: Arc<Mutex<Shared>>,
    dial: Arc<Notify>,
    /// Another window has the list.
    pub busy: bool,
    _worker: Option<Worker>,
    /// Held while running, so two copies on one computer don't fight over one ID.
    _lock: Option<File>,
}

fn tidy(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    if name.is_empty() { "Player".into() } else { name }
}

/// Reads a typed friend code.
pub fn friend_code(text: &str) -> Option<String> {
    read_letters(text, SHORT_LENGTH)
}

/// Adds the dash that makes a friend code easier to read.
fn dashed(short: &str) -> String {
    let (a, b) = short.split_at(SHORT_LENGTH / 2);
    format!("{a}-{b}")
}

async fn lookup_key(short: String) -> SecretKey {
    tokio::task::spawn_blocking(move || key_from(&short, b"identity-crisis friend")).await.expect("making a key can't fail")
}

/// Reads an ID.
fn parse(code: &str) -> Option<PublicKey> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    (code.len() == 64).then(|| code.to_lowercase().parse().ok()).flatten()
}

impl Book {
    fn new() -> Self {
        let key = SecretKey::generate().to_bytes().iter().map(|b| format!("{b:02x}")).collect();
        Self { key, name: String::new(), people: Vec::new(), short: random_letters(SHORT_LENGTH), lookups: Vec::new() }
    }

    fn load(file: &PathBuf) -> Self {
        let Ok(text) = std::fs::read_to_string(file) else { return Self::new() };
        match serde_json::from_str::<Self>(&text) {
            Ok(book) if book.key.parse::<SecretKey>().is_ok() => book,
            _ => {
                // Keeps a damaged list aside instead of writing over it.
                let _ = std::fs::rename(file, file.with_extension("damaged.json"));
                Self::new()
            }
        }
    }
}

impl Shared {
    fn save(&self) {
        let Some(file) = &self.file else { return };
        let Ok(text) = serde_json::to_string_pretty(&self.book) else { return };
        // Written beside it and swapped in, so a crash can't leave half a list.
        let draft = file.with_extension("new");
        if std::fs::write(&draft, text).is_ok() {
            let _ = std::fs::rename(&draft, file);
        }
    }

    fn person(&mut self, id: PublicKey) -> Option<&mut Saved> {
        self.book.people.iter_mut().find(|p| p.id == id)
    }

    fn bond(&self, id: PublicKey) -> Option<Bond> {
        self.book.people.iter().find(|p| p.id == id).map(|p| p.bond)
    }

    fn send(&self, id: PublicKey, message: &Message) -> bool {
        let links = self.links.get(&id).map(Vec::as_slice).unwrap_or_default();
        links.iter().filter(|(_, out)| out.send(message.clone()).is_ok()).count() > 0
    }

    fn name(&self) -> String {
        tidy(&self.book.name)
    }

    fn here(&self) -> Message {
        Message::Here { name: self.name(), place: self.place.clone() }
    }

    /// Tells every friend who's connected what this player is doing.
    fn announce(&self) {
        let here = self.here();
        for p in self.book.people.iter().filter(|p| p.bond == Bond::Friends) {
            self.send(p.id, &here);
        }
    }

    fn forget(&mut self, id: PublicKey) {
        self.book.people.retain(|p| p.id != id);
        self.seen.remove(&id);
        self.invitations.retain(|(from, ..)| *from != id);
        self.save();
    }

    fn befriend(&mut self, id: PublicKey, name: &str) {
        if let Some(p) = self.person(id) {
            p.bond = Bond::Friends;
            p.name = tidy(name);
        }
        self.save();
        self.send(id, &self.here());
    }

    fn add(&mut self, id: PublicKey, name: &str) -> Result<(), &'static str> {
        self.declined.retain(|d| *d != id);
        match self.bond(id) {
            Some(Bond::Friends) => return Err("You're already friends."),
            Some(Bond::Asked) => return Err(ALREADY_ASKED),
            Some(Bond::AskedMe) => {
                let name = self.person(id).map(|p| p.name.clone()).unwrap_or_default();
                self.send(id, &Message::Yes { name: self.name() });
                self.befriend(id, &name);
            }
            None if self.book.people.len() >= MAX_FRIENDS => return Err("Your friends list is full."),
            None => {
                self.book.people.push(Saved { id, name: tidy(name), bond: Bond::Asked });
                self.save();
                self.send(id, &Message::Ask { name: self.name() });
            }
        }
        Ok(())
    }

    /// What to say first to someone.
    fn greeting(&self, id: PublicKey) -> Message {
        match self.bond(id) {
            Some(Bond::Friends) => self.here(),
            Some(Bond::Asked) => Message::Ask { name: self.name() },
            _ => Message::Ping,
        }
    }

    /// Acts on a message. Returns false to hang up.
    fn hear(&mut self, id: PublicKey, message: Message) -> bool {
        let bond = self.bond(id);
        match (message, bond) {
            (Message::Ping, _) => {}
            // They may have lost their list, or both asked at once.
            (Message::Ask { name }, Some(Bond::Friends | Bond::Asked)) => {
                self.send(id, &Message::Yes { name: self.name() });
                self.befriend(id, &name);
            }
            (Message::Ask { name }, Some(Bond::AskedMe)) => {
                if let Some(p) = self.person(id) {
                    p.name = tidy(&name);
                }
            }
            (Message::Ask { name }, None) => {
                if self.declined.contains(&id) {
                    // Also stops their game from asking again by itself.
                    self.send(id, &Message::No);
                    return true;
                }
                let waiting = self.book.people.iter().filter(|p| p.bond == Bond::AskedMe).count();
                if waiting >= MAX_REQUESTS {
                    return false;
                }
                self.book.people.push(Saved { id, name: tidy(&name), bond: Bond::AskedMe });
                self.news += 1;
                self.save();
            }
            (Message::Yes { name }, Some(Bond::Asked)) => self.befriend(id, &name),
            (Message::Here { name, place }, Some(Bond::Friends | Bond::Asked)) => {
                if bond == Some(Bond::Asked) {
                    // They already count this player as a friend.
                    self.befriend(id, &name);
                }
                let name = tidy(&name);
                if let Some(p) = self.person(id).filter(|p| p.name != name) {
                    p.name = name;
                    self.save();
                }
                let place = place.filter(|p| Code::parse(&p.code).is_some());
                self.seen.insert(id, place);
            }
            (Message::Here { .. }, None) => {
                self.send(id, &Message::No);
            }
            // Turned down, unfriended, or they took back their request.
            (Message::No, Some(_)) => self.forget(id),
            (Message::Invite { code }, Some(Bond::Friends)) => {
                if let Some(code) = Code::parse(&code) {
                    self.invitations.retain(|(from, ..)| *from != id);
                    self.invitations.push((id, code.text().to_string(), Instant::now()));
                    self.news += 1;
                }
            }
            _ => {}
        }
        true
    }
}

const ALREADY_ASKED: &str = "You already asked them. They'll see it when they're online.";

fn open(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|broken| broken.into_inner())
}

impl Friends {
    /// Where the list is kept.
    pub fn file() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA").map(PathBuf::from);
        let base = base.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
        Some(base.join("identity-crisis").join("friends.json"))
    }

    /// Goes online until dropped. `wake` runs whenever something changes.
    pub fn start(file: Option<PathBuf>, network: Network, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let mut lock = None;
        let mut busy = false;
        if let Some(file) = &file {
            let _ = file.parent().map(std::fs::create_dir_all);
            if let Ok(held) = File::create(file.with_extension("lock")) {
                busy = matches!(held.try_lock(), Err(std::fs::TryLockError::WouldBlock));
                lock = Some(held);
            }
        }
        let mut book = file.as_ref().map_or_else(Book::new, Book::load);
        // Checked after loading, which moves a damaged list out of the way.
        let mut is_new = file.as_ref().is_some_and(|f| !f.exists());
        if friend_code(&book.short).is_none() {
            // Lists from before there were short codes.
            book.short = random_letters(SHORT_LENGTH);
            is_new = true;
        }
        book.lookups.retain(|c| friend_code(c).is_some());
        let key: SecretKey = book.key.parse().expect("checked when it was loaded");
        let status = if busy { Status::Failed("Friends are already open in another window.".into()) } else { Status::Connecting };
        let shared = Shared {
            // The other window owns the list.
            file: file.filter(|_| !busy),
            book,
            place: None,
            status,
            links: HashMap::new(),
            next_link: 0,
            seen: HashMap::new(),
            invitations: Vec::new(),
            declined: Vec::new(),
            news: 0,
        };
        if is_new {
            shared.save();
        }
        let shared = Arc::new(Mutex::new(shared));
        let dial = Arc::new(Notify::new());
        let id = key.public();
        let mut worker = None;
        if !busy {
            let service = Service { shared: shared.clone(), dial: dial.clone(), wake: Arc::new(wake) };
            match Worker::start(move |stop| service.run(key, network, stop)) {
                Ok(running) => worker = Some(running),
                Err(e) => open(&shared).status = Status::Failed(format!("Friends could not start: {e}")),
            }
        }
        Self { id, shared, dial, busy, _worker: worker, _lock: lock }
    }

    /// This player's permanent ID, which games pass to the other players.
    pub fn id(&self) -> String {
        self.id.to_string()
    }

    /// The code to give to someone who wants to add this player.
    pub fn code(&self) -> String {
        dashed(&open(&self.shared).book.short)
    }

    pub fn overview(&self) -> Overview {
        let mut shared = open(&self.shared);
        shared.invitations.retain(|(.., at)| at.elapsed() < INVITE_LASTS);
        let shared = &*shared;
        let mut rows: Vec<Row> = shared
            .book
            .people
            .iter()
            .map(|p| Row {
                id: p.id.to_string(),
                name: p.name.clone(),
                state: match p.bond {
                    Bond::AskedMe => State::Request,
                    Bond::Asked => State::Waiting,
                    Bond::Friends => shared.seen.get(&p.id).map_or(State::Offline, |place| State::Online(place.clone())),
                },
            })
            .collect();
        rows.extend(shared.book.lookups.iter().map(|c| Row { id: dashed(c), name: dashed(c), state: State::Waiting }));
        rows.sort_by_key(|r| {
            let order = match r.state {
                State::Request => 0,
                State::Online(Some(_)) => 1,
                State::Online(None) => 2,
                State::Offline => 3,
                State::Waiting => 4,
            };
            (order, r.name.to_lowercase())
        });
        let invitations = shared.invitations.iter().filter_map(|(from, code, _)| {
            let name = shared.book.people.iter().find(|p| p.id == *from)?.name.clone();
            Some(Invitation { from: from.to_string(), name, code: code.clone() })
        });
        Overview { status: shared.status.clone(), rows, invitations: invitations.collect(), news: shared.news }
    }

    /// The last name this player used. Empty if there hasn't been one.
    pub fn my_name(&self) -> String {
        open(&self.shared).book.name.clone()
    }

    pub fn set_name(&self, name: &str) {
        let name = name.trim();
        let mut shared = open(&self.shared);
        if !name.is_empty() && shared.book.name != name {
            shared.book.name = tidy(name);
            shared.save();
            shared.announce();
        }
    }

    /// Says which game friends can join. Cheap to repeat.
    pub fn set_place(&self, place: Option<Place>) {
        let mut shared = open(&self.shared);
        if shared.place != place {
            shared.place = place;
            shared.announce();
        }
    }

    /// Asks whoever has this friend code to be friends, once they're online.
    pub fn add_code(&self, text: &str) -> Result<(), String> {
        if parse(text).is_some() {
            // The long codes from before still work.
            return self.add(text, "New friend");
        }
        let Some(code) = friend_code(text) else {
            return Err(match Code::parse(text) {
                Some(_) => "That's a lobby code. Type it under Join a game.".into(),
                None => "That isn't a friend code. They look like K7M4-QX9P.".into(),
            });
        };
        let mut shared = open(&self.shared);
        if code == shared.book.short {
            return Err("That's your own friend code.".into());
        }
        if shared.book.lookups.contains(&code) {
            return Err(ALREADY_ASKED.into());
        }
        if shared.book.lookups.len() >= MAX_LOOKUPS {
            return Err("Too many requests are waiting. Cancel one first.".into());
        }
        shared.book.lookups.push(code);
        shared.save();
        drop(shared);
        self.dial.notify_one();
        Ok(())
    }

    /// Asks someone to be friends, or accepts if they asked first.
    pub fn add(&self, id: &str, name: &str) -> Result<(), String> {
        let id = parse(id).ok_or("That isn't a player.")?;
        if id == self.id {
            return Err("That's you.".into());
        }
        let mut shared = open(&self.shared);
        shared.add(id, name)?;
        drop(shared);
        self.dial.notify_one();
        Ok(())
    }

    /// Whether they're a friend, or have been asked.
    pub fn knows(&self, id: &str) -> bool {
        let Some(id) = parse(id) else { return true };
        id == self.id || matches!(open(&self.shared).bond(id), Some(Bond::Friends | Bond::Asked))
    }

    /// Removes a friend, takes back a request, or turns one down.
    pub fn remove(&self, id: &str) {
        let mut shared = open(&self.shared);
        let Some(id) = parse(id) else {
            // Someone who was never found, so there's only their friend code.
            if let Some(code) = friend_code(id) {
                shared.book.lookups.retain(|c| *c != code);
                shared.save();
            }
            return;
        };
        if shared.bond(id) == Some(Bond::AskedMe) {
            shared.declined.push(id);
        }
        shared.send(id, &Message::No);
        shared.forget(id);
    }

    /// Invites a friend to the game this player is in. False if that isn't possible.
    pub fn invite(&self, id: &str) -> bool {
        let shared = open(&self.shared);
        match (parse(id), &shared.place) {
            (Some(id), Some(place)) => shared.send(id, &Message::Invite { code: place.code.clone() }),
            _ => false,
        }
    }

    pub fn dismiss(&self, invitation: &Invitation) {
        let id = parse(&invitation.from);
        open(&self.shared).invitations.retain(|(from, ..)| Some(*from) != id);
    }
}

#[derive(Clone)]
struct Service {
    shared: Arc<Mutex<Shared>>,
    dial: Arc<Notify>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Service {
    async fn run(self, key: SecretKey, network: Network, stop: Arc<Notify>) {
        // No direct addresses: friends only ever meet at a relay.
        let door = network.clone();
        let builder = network().secret_key(key).alpns(vec![PROTOCOL.to_vec()]).clear_ip_transports();
        let endpoint = match builder.bind().await {
            Ok(endpoint) => endpoint,
            Err(e) => return self.set_status(Status::Failed(format!("Friends could not start: {e}"))),
        };
        tokio::select! {
            _ = stop.notified() => {}
            _ = self.answer(&endpoint) => {}
            _ = self.keep_dialing(&endpoint) => {}
            _ = self.answer_lookups(door, endpoint.id()) => {}
            _ = async {
                if timeout(Duration::from_secs(20), endpoint.online()).await.is_err() {
                    self.set_status(Status::Failed("Can't reach the internet. Still trying.".into()));
                    endpoint.online().await;
                }
                self.set_status(Status::Ready);
                std::future::pending::<()>().await
            } => {}
        }
        endpoint.close().await;
    }

    fn set_status(&self, status: Status) {
        open(&self.shared).status = status;
        (self.wake)();
    }

    async fn answer(&self, endpoint: &Endpoint) {
        while let Some(incoming) = endpoint.accept().await {
            let service = self.clone();
            tokio::spawn(async move {
                let Ok(Ok(connection)) = timeout(DIAL_LIMIT, incoming).await else { return };
                service.talk(connection, false).await;
            });
        }
    }

    /// Waits under this player's friend code, and gives callers the real ID.
    async fn answer_lookups(&self, network: Network, id: PublicKey) {
        let short = open(&self.shared).book.short.clone();
        let key = lookup_key(short).await;
        loop {
            let builder = network().secret_key(key.clone()).alpns(vec![LOOKUP.to_vec()]).clear_ip_transports();
            if let Ok(endpoint) = builder.bind().await {
                while let Some(incoming) = endpoint.accept().await {
                    tokio::spawn(timeout(DIAL_LIMIT, async move {
                        let Ok(connection) = incoming.await else { return };
                        let Ok(mut send) = connection.open_uni().await else { return };
                        if send.write_all(id.to_string().as_bytes()).await.is_ok() && send.finish().is_ok() {
                            connection.closed().await;
                        }
                    }));
                }
            }
            tokio::time::sleep(DIAL_EVERY).await;
        }
    }

    /// Finds out who a friend code belongs to, if they're online, and asks them.
    async fn look_up(&self, endpoint: &Endpoint, short: String) {
        let found = timeout(DIAL_LIMIT, async {
            let door = lookup_key(short.clone()).await.public();
            let connection = endpoint.connect(door, LOOKUP).await.ok()?;
            let answer = connection.accept_uni().await.ok()?.read_to_end(64).await.ok()?;
            connection.close(0u32.into(), b"thanks");
            parse(std::str::from_utf8(&answer).ok()?)
        });
        let Ok(Some(id)) = found.await else { return };
        {
            let mut shared = open(&self.shared);
            // They may have cancelled while this was looking.
            if !shared.book.lookups.contains(&short) {
                return;
            }
            shared.book.lookups.retain(|c| *c != short);
            if id != endpoint.id() {
                // Already being friends is fine: the code has done its job.
                let _ = shared.add(id, &dashed(&short));
            }
            shared.save();
        }
        self.dial.notify_one();
        (self.wake)();
    }

    async fn keep_dialing(&self, endpoint: &Endpoint) {
        loop {
            let missing: Vec<PublicKey> = {
                let shared = open(&self.shared);
                let people = shared.book.people.iter().filter(|p| p.bond != Bond::AskedMe);
                people.map(|p| p.id).filter(|id| !shared.links.contains_key(id)).collect()
            };
            let lookups = open(&self.shared).book.lookups.clone();
            let wait = if lookups.is_empty() { DIAL_EVERY } else { LOOKUP_EVERY };
            for short in lookups {
                let (service, endpoint) = (self.clone(), endpoint.clone());
                tokio::spawn(async move { service.look_up(&endpoint, short).await });
            }
            for id in missing {
                let (service, endpoint) = (self.clone(), endpoint.clone());
                tokio::spawn(async move {
                    if let Ok(Ok(connection)) = timeout(DIAL_LIMIT, endpoint.connect(id, PROTOCOL)).await {
                        service.talk(connection, true).await;
                    }
                });
            }
            let _ = timeout(wait, self.dial.notified()).await;
        }
    }

    /// Exchanges messages with one person until either side goes.
    async fn talk(&self, connection: Connection, caller: bool) {
        let id = connection.remote_id();
        let streams = async {
            if caller { connection.open_bi().await } else { connection.accept_bi().await }
        };
        let Ok(Ok((mut send, recv))) = timeout(DIAL_LIMIT, streams).await else { return };
        let (out, mut queue) = unbounded_channel();
        let link = {
            let mut shared = open(&self.shared);
            let total: usize = shared.links.values().map(Vec::len).sum();
            if total >= MAX_LINKS || shared.links.get(&id).is_some_and(|l| l.len() >= 4) {
                return;
            }
            let _ = out.send(shared.greeting(id));
            shared.next_link += 1;
            let link = shared.next_link;
            shared.links.entry(id).or_default().push((link, out));
            link
        };

        let writing = async {
            loop {
                let message = match timeout(PING_EVERY, queue.recv()).await {
                    Ok(Some(message)) => message,
                    Ok(None) => return,
                    Err(_) => Message::Ping,
                };
                let last = matches!(message, Message::No);
                let mut line = serde_json::to_string(&message).expect("messages always encode");
                line.push('\n');
                if send.write_all(line.as_bytes()).await.is_err() {
                    return;
                }
                if last {
                    // Gives it time to arrive before hanging up.
                    let _ = send.finish();
                    let _ = timeout(Duration::from_secs(2), connection.closed()).await;
                    return;
                }
            }
        };
        tokio::select! {
            _ = writing => {}
            _ = self.listen(id, recv) => {}
        }
        connection.close(0u32.into(), b"bye");

        let mut shared = open(&self.shared);
        if let Some(links) = shared.links.get_mut(&id) {
            links.retain(|(l, _)| *l != link);
            if links.is_empty() {
                shared.links.remove(&id);
                shared.seen.remove(&id);
            }
        }
        drop(shared);
        (self.wake)();
    }

    async fn listen(&self, id: PublicKey, recv: RecvStream) {
        let mut reader = BufReader::new(recv);
        let mut line = Vec::new();
        loop {
            line.clear();
            let mut limited = (&mut reader).take(MAX_LINE);
            match timeout(GIVE_UP_AFTER, limited.read_until(b'\n', &mut line)).await {
                Ok(Ok(_)) if line.last() == Some(&b'\n') => {}
                _ => return,
            }
            // Newer copies may say things this one doesn't know.
            let Ok(message) = serde_json::from_slice::<Message>(&line) else { continue };
            let quiet = matches!(message, Message::Ping);
            if !open(&self.shared).hear(id, message) {
                return;
            }
            if !quiet {
                (self.wake)();
            }
        }
    }
}
