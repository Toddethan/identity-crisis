//! Pretend players, for trying the game out alone.
//!
//! Each bot joins like a real player. In a voice game a bot can't see its own
//! character, so the bots tell each other what they see, which lets one of them
//! eventually guess right. It also lets them answer the real player's questions.

use crate::characters::{Character, Database};
use crate::game::{Entry, Mode, Phase, PlayerId, View};
use crate::net::{Client, FromServer, Me, ToServer, EMOTES};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const NAMES: [&str; 11] = ["Ada", "Max", "Zoe", "Finn", "Ruby", "Hugo", "Ivy", "Theo", "Nell", "Otis", "Wren"];

/// Ends every bot's name.
const BOT: &str = " (bot)";

type Seen = Arc<Mutex<HashMap<PlayerId, Character>>>;

pub struct Bots {
    address: String,
    db: Arc<Database>,
    /// Who everyone is this round, as told by the bots who can see them.
    seen: Seen,
    stop: Arc<AtomicBool>,
    count: usize,
    /// How long bots wait before acting. 1 is a natural pace.
    pace: f32,
}

impl Bots {
    pub fn new(port: u16, db: Database, pace: f32) -> Self {
        Self {
            address: format!("127.0.0.1:{port}"),
            db: Arc::new(db),
            seen: Seen::default(),
            stop: Arc::default(),
            count: 0,
            pace,
        }
    }

    pub fn add(&mut self) {
        let me = Me::new(&format!("{}{BOT}", NAMES[self.count % NAMES.len()]));
        self.count += 1;
        let client = Client::connect(&self.address, &me, None, || {});
        let (db, seen, stop, pace) = (self.db.clone(), self.seen.clone(), self.stop.clone(), self.pace);
        thread::spawn(move || play(&client, &db, &seen, &stop, pace));
    }

    /// Answers a question about a player, the way friends would.
    pub fn answer(&self, player: PlayerId, question: &str) -> Option<bool> {
        self.seen.lock().unwrap().get(&player).map(|c| c.has(question))
    }

    /// The name of a player's character.
    pub fn peek(&self, player: PlayerId) -> Option<String> {
        self.seen.lock().unwrap().get(&player).map(|c| c.name.clone())
    }
}

impl Drop for Bots {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy)]
enum Step {
    Act,
    Finish,
}

fn play(client: &Client, db: &Database, seen: &Seen, stop: &AtomicBool, pace: f32) {
    let wait = |low: f32, high: f32| Instant::now() + Duration::from_secs_f32((low + fastrand::f32() * (high - low)) * pace);
    let mut cards: HashMap<usize, Character> = HashMap::new();
    let mut view: Option<View> = None;
    let mut plan: Option<(Instant, Step)> = None;
    let mut turns = 0;
    let mut emote: Option<(Instant, u8)> = None;
    while !stop.load(Ordering::Relaxed) {
        match client.inbox.recv_timeout(Duration::from_millis(20)) {
            Ok(FromServer::Card { character, info }) => drop(cards.insert(character, info)),
            Ok(FromServer::State(new)) => {
                let mine = |v: &View| v.phase == Phase::Playing && v.turn == Some(v.you);
                let new_round = view.as_ref().is_none_or(|v| v.round != new.round || v.phase != Phase::Playing);
                if new_round {
                    turns = 0;
                }
                if !mine(&new) {
                    plan = None;
                } else if new_round || !view.as_ref().is_some_and(mine) {
                    plan = Some((wait(1.6, 3.2), Step::Act));
                }
                let mut seen = seen.lock().unwrap();
                for p in &new.players {
                    if let Some(card) = p.character.and_then(|c| cards.get(&c)) {
                        seen.insert(p.id, card.clone());
                    }
                }
                // Now and then, a reaction to a guess.
                if let Some(old) = view.as_ref().filter(|v| v.round == new.round && new.phase != Phase::Lobby) {
                    let faces: &[u8] = match new.log.get(old.log.len()..).unwrap_or_default().last() {
                        Some(Entry::Solved { .. }) => &[2, 3, 5, 6],
                        Some(Entry::Wrong { .. }) => &[0, 1, 4],
                        _ => &[],
                    };
                    if let Some(face) = fastrand::choice(faces).filter(|_| fastrand::f32() < 0.2) {
                        emote = Some((wait(0.4, 1.4), *face));
                    }
                }
                view = Some(*new);
            }
            // Often answers a real player's emote. Bots ignore each other's.
            Ok(FromServer::Emote { player, .. }) => {
                let person = view.as_ref().is_some_and(|v| v.players.iter().any(|p| p.id == player && !p.name.ends_with(BOT)));
                if person && fastrand::f32() < 0.5 {
                    emote = Some((wait(0.5, 1.6), fastrand::u8(..EMOTES)));
                }
            }
            Ok(FromServer::Closed { .. }) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
        }
        if let Some((_, face)) = emote.take_if(|(at, _)| Instant::now() >= *at) {
            client.send(ToServer::Emote(face));
        }
        let (Some((at, step)), Some(v)) = (plan, &view) else { continue };
        if Instant::now() < at {
            continue;
        }
        match step {
            Step::Act => {
                turns += 1;
                act(client, db, seen, v, turns);
                plan = Some((wait(1.2, 2.0), Step::Finish));
            }
            Step::Finish => {
                client.send(ToServer::EndTurn);
                // The last one left keeps the turn. Otherwise the next state clears this.
                plan = Some((wait(2.5, 4.0), Step::Act));
            }
        }
    }
}

fn act(client: &Client, db: &Database, seen: &Seen, view: &View, turns: usize) {
    if view.mode == Mode::Computer {
        // Asking ends the turn. With nothing left to ask, the turn just passes.
        let open: Vec<usize> = view.questions.iter().copied().filter(|q| !view.answers.contains_key(q)).collect();
        if let Some(question) = fastrand::choice(&open) {
            client.send(ToServer::Ask(*question));
        }
        return;
    }
    // More likely to get it the longer the round goes on.
    if fastrand::f32() < 0.04 + 0.07 * turns as f32 {
        if let Some(me) = seen.lock().unwrap().get(&view.you) {
            client.send(ToServer::Guess(me.name.clone()));
            return;
        }
    }
    let group = db.groups.iter().find(|g| Some(&g.name) == view.group.as_ref());
    let pool = group.map_or_else(|| (0..db.characters.len()).collect(), |g| db.members(&g.tag));
    if let Some(guess) = fastrand::choice(&pool) {
        client.send(ToServer::Guess(db.characters[*guess].name.clone()));
    }
}
