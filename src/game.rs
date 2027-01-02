//! The rules. Nothing here knows about windows or networks.

use crate::characters::{Database, Match, Question};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub type PlayerId = u64;
pub const MAX_PLAYERS: usize = 12;
pub const MAX_NAME: usize = 18;
pub const MAX_ROUNDS: u32 = 20;
const MAX_GUESS: usize = 60;
/// A hint leaves at least this many characters it could be, when it can.
const HINT_LEAVES: f32 = 4.0;
/// Taken off what a player earns for a character once they've had a hint.
pub const HINT_COST: u32 = 10;
/// Points for each rival you beat to the answer.
pub const POINTS_PER_RIVAL: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Lobby,
    Playing,
    Reveal,
    Final,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// Everyone has their own character, which only they can't see. Questions
    /// and answers are spoken.
    Voice,
    /// Everyone hunts the same hidden character, and the computer answers.
    Computer,
}

/// Who has to name their character before a round ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ending {
    /// The first person to get it ends the round.
    First,
    /// The round ends when one person is left.
    #[default]
    AllButLast,
    Everyone,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Entry {
    Asked { player: String, question: usize, answer: bool },
    Wrong { player: String, guess: String },
    Solved { player: String, points: u32 },
    Note(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Player {
    pub id: PlayerId,
    pub name: String,
    pub score: u32,
    pub host: bool,
    /// False for someone who joined after the round began.
    pub playing: bool,
    /// Points won this round, once they have named the character.
    pub solved: Option<u32>,
    /// The hint they took this round. Only shown to them.
    #[serde(default)]
    pub hint: Option<String>,
    /// Their friend code, so others can add them.
    #[serde(default)]
    pub friend: Option<String>,
    /// Who they are this round. Left out of a view when that viewer must not know.
    pub character: Option<usize>,
}

/// Everything one player is allowed to see.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct View {
    pub you: PlayerId,
    pub phase: Phase,
    pub mode: Mode,
    pub round: u32,
    pub rounds: u32,
    /// What this round's characters have in common.
    pub group: Option<String>,
    pub players: Vec<Player>,
    pub turn: Option<PlayerId>,
    pub turn_ms_left: Option<u64>,
    /// Questions worth asking this round, most useful first.
    pub questions: Vec<usize>,
    /// Answers given by the computer, by question number.
    pub answers: HashMap<usize, bool>,
    pub log: Vec<Entry>,
    /// Whether this host can give hints. Older ones can't.
    #[serde(default)]
    pub hints: bool,
    /// Whether this host passes on emotes. Older ones would disconnect.
    #[serde(default)]
    pub emotes: bool,
    /// Whether it passes on players' own pictures, in the same way.
    #[serde(default)]
    pub avatars: bool,
}

pub struct Game {
    db: Database,
    players: Vec<Player>,
    phase: Phase,
    mode: Mode,
    ending: Ending,
    round: u32,
    rounds: u32,
    turn_time: Option<Duration>,
    turn: Option<PlayerId>,
    deadline: Option<Instant>,
    group: Option<usize>,
    /// The host's choice of category for each round. `None` is random.
    plan: Vec<Option<usize>>,
    /// Categories still to come before any repeats.
    group_deck: Vec<usize>,
    /// Characters dealt lately, avoided while there are others to deal.
    used: HashSet<usize>,
    questions: Vec<usize>,
    answers: HashMap<usize, bool>,
    log: Vec<Entry>,
    /// How many people started this round. Fixes what each place is worth.
    starters: u32,
    /// People who dropped out, and the round they left in. They get their
    /// score back if they rejoin by name, and their character if it is still
    /// the same round.
    away: HashMap<String, (u32, Player)>,
}

impl Game {
    pub fn new(db: Database) -> Self {
        Self {
            db,
            players: Vec::new(),
            phase: Phase::Lobby,
            mode: Mode::Voice,
            ending: Ending::default(),
            round: 0,
            rounds: 5,
            turn_time: None,
            turn: None,
            deadline: None,
            group: None,
            plan: Vec::new(),
            group_deck: Vec::new(),
            used: HashSet::new(),
            questions: Vec::new(),
            answers: HashMap::new(),
            log: Vec::new(),
            starters: 0,
            away: HashMap::new(),
        }
    }

    pub fn player_count(&self) -> usize {
        self.players.len()
    }

    pub fn join(&mut self, id: PlayerId, name: &str, host: bool) -> Result<(), String> {
        if self.players.len() >= MAX_PLAYERS {
            return Err(format!("This game is full ({MAX_PLAYERS} players)."));
        }
        let name = self.free_name(name);
        let mut player = Player { id, name: name.clone(), score: 0, host, playing: false, solved: None, hint: None, friend: None, character: None };
        if let Some((round, old)) = self.away.remove(&name.to_lowercase()) {
            player.score = old.score;
            if round == self.round && self.phase == Phase::Playing {
                (player.playing, player.solved, player.character) = (old.playing, old.solved, old.character);
                player.hint = old.hint;
            }
        }
        self.log.push(Entry::Note(format!("{name} joined")));
        self.players.push(player);
        Ok(())
    }

    pub fn set_friend_code(&mut self, id: PlayerId, code: Option<String>) {
        if let Some(p) = self.players.iter_mut().find(|p| p.id == id) {
            p.friend = code.filter(|c| c.len() == 64 && c.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }

    fn free_name(&self, wanted: &str) -> String {
        let clean: String = wanted.chars().filter(|c| !c.is_control()).collect();
        let clean: String = clean.trim().chars().take(MAX_NAME).collect();
        let base = if clean.is_empty() { "Player".to_string() } else { clean };
        let taken = |n: &str| self.players.iter().any(|p| p.name.to_lowercase() == n.to_lowercase());
        if !taken(&base) {
            return base;
        }
        (2..).map(|n| format!("{base} {n}")).find(|n| !taken(n)).unwrap()
    }

    pub fn leave(&mut self, id: PlayerId, now: Instant) {
        let Some(player) = self.player(id).cloned() else { return };
        if self.turn == Some(id) {
            self.pass_turn(now);
        }
        self.players.retain(|p| p.id != id);
        if self.turn == Some(id) {
            self.turn = None;
            self.deadline = None;
        }
        self.log.push(Entry::Note(format!("{} left", player.name)));
        if self.phase != Phase::Lobby {
            self.away.insert(player.name.to_lowercase(), (self.round, player));
        }
        if self.phase == Phase::Playing {
            self.end_round_if_settled();
        }
    }

    // ---- Host controls ----

    pub fn start(&mut self, id: PlayerId, mode: Mode, rounds: u32, turn_secs: u32, ending: Ending, now: Instant) {
        if !self.is_host(id) || !matches!(self.phase, Phase::Lobby | Phase::Final) {
            return;
        }
        if mode == Mode::Voice && self.players.len() < 2 {
            return; // nobody to answer the questions
        }
        self.mode = mode;
        self.ending = ending;
        self.rounds = rounds.clamp(1, MAX_ROUNDS);
        self.turn_time = (turn_secs > 0).then(|| Duration::from_secs(turn_secs.clamp(10, 600).into()));
        self.round = 0;
        self.away.clear();
        for p in &mut self.players {
            p.score = 0;
        }
        self.begin_round(now);
    }

    /// Chooses the category for each round of the next game, by name. Anything
    /// left out or unknown is random.
    pub fn choose_all(&mut self, id: PlayerId, categories: &[Option<String>]) {
        if self.is_host(id) && matches!(self.phase, Phase::Lobby | Phase::Final) {
            self.plan = categories.iter().take(MAX_ROUNDS as usize).map(|c| self.group_named(c.as_deref())).collect();
        }
    }

    /// Changes the category of a round that hasn't begun. Rounds count from 1.
    pub fn choose(&mut self, id: PlayerId, round: u32, category: Option<&str>) {
        if self.is_host(id) && round > self.round && round <= self.rounds {
            let at = round as usize - 1;
            if self.plan.len() <= at {
                self.plan.resize(at + 1, None);
            }
            self.plan[at] = self.group_named(category);
        }
    }

    fn group_named(&self, name: Option<&str>) -> Option<usize> {
        self.db.groups.iter().position(|g| Some(g.name.as_str()) == name)
    }

    pub fn next(&mut self, id: PlayerId, now: Instant) {
        if !self.is_host(id) || self.phase != Phase::Reveal {
            return;
        }
        if self.round >= self.rounds {
            self.phase = Phase::Final;
        } else {
            self.begin_round(now);
        }
    }

    /// Lets the host show the answers when everyone is stuck.
    pub fn end_round(&mut self, id: PlayerId) {
        if self.is_host(id) && self.phase == Phase::Playing {
            self.finish_round();
        }
    }

    pub fn back_to_lobby(&mut self, id: PlayerId) {
        if self.is_host(id) && self.phase == Phase::Final {
            self.phase = Phase::Lobby;
        }
    }

    pub fn may_remove(&self, host: PlayerId, target: PlayerId) -> bool {
        self.is_host(host) && host != target
    }

    // ---- Turns ----

    pub fn ask(&mut self, id: PlayerId, question: usize, now: Instant) {
        if self.mode != Mode::Computer || self.phase != Phase::Playing || self.turn != Some(id) {
            return;
        }
        if !self.questions.contains(&question) || self.answers.contains_key(&question) {
            return;
        }
        let Some(secret) = self.player(id).and_then(|p| p.character) else { return };
        let Some(answer) = self.db.questions().nth(question).map(|q| self.db.characters[secret].has(&q.id)) else {
            return;
        };
        self.answers.insert(question, answer);
        self.log.push(Entry::Asked { player: self.name_of(id), question, answer });
        self.pass_turn(now);
    }

    /// The "Next turn" button. The host can also press it for someone who has
    /// wandered off.
    pub fn end_turn(&mut self, id: PlayerId, now: Instant) {
        if self.phase == Phase::Playing && (self.turn == Some(id) || self.is_host(id)) {
            self.pass_turn(now);
        }
    }

    /// Gives a player their one hint for the round, whoever's turn it is.
    /// Returns a message if there isn't one to give.
    pub fn hint(&mut self, id: PlayerId) -> Option<String> {
        let ready = |p: &&Player| p.playing && p.solved.is_none() && p.hint.is_none();
        let character = self.player(id).filter(ready).filter(|_| self.phase == Phase::Playing)?.character?;
        let hint = self.hint_for(id, character);
        let Some(hint) = hint else { return Some("There's no hint for this character, so it cost you nothing.".into()) };
        let name = self.name_of(id);
        if let Some(p) = self.players.iter_mut().find(|p| p.id == id) {
            p.hint = Some(hint);
        }
        self.log.push(Entry::Note(format!("{name} used their hint")));
        None
    }

    /// Checks a typed guess. A wrong one costs nothing and the turn goes on.
    /// Returns a message for the guesser alone.
    pub fn guess(&mut self, id: PlayerId, text: &str, now: Instant) -> Option<String> {
        if self.phase != Phase::Playing || self.turn != Some(id) || text.trim().is_empty() {
            return None;
        }
        let text: String = text.trim().chars().take(MAX_GUESS).collect();
        let found = match self.db.find(&text, self.extra_round()) {
            Match::Found(i) => i,
            Match::Unclear => return Some(format!("\"{text}\" could be more than one character. Try the full name.")),
            Match::Unknown => return Some(format!("There's no \"{text}\" in this round. Check the spelling?")),
        };
        let player = self.name_of(id);
        if self.player(id).and_then(|p| p.character) != Some(found) {
            let guess = self.db.characters[found].name.clone();
            let message = format!("Not {guess}. Guess again, or press Next turn.");
            self.log.push(Entry::Wrong { player, guess });
            return Some(message);
        }
        let place = 1 + self.solved_count();
        let hinted = self.player(id).is_some_and(|p| p.hint.is_some());
        let points = points_for(place, self.starters).saturating_sub(if hinted { HINT_COST } else { 0 });
        if let Some(p) = self.players.iter_mut().find(|p| p.id == id) {
            p.solved = Some(points);
            p.score += points;
        }
        self.log.push(Entry::Solved { player, points });
        self.pass_turn(now);
        self.end_round_if_settled();
        None
    }

    /// Skips a player who has run out of time. Returns true if anything changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        match (self.turn, self.deadline) {
            (Some(id), Some(deadline)) if self.phase == Phase::Playing && now >= deadline => {
                let name = self.name_of(id);
                self.log.push(Entry::Note(format!("{name} ran out of time")));
                self.pass_turn(now);
                true
            }
            _ => false,
        }
    }

    pub fn view_for(&self, id: PlayerId, now: Instant) -> View {
        let over = self.phase != Phase::Playing;
        let mut players = self.players.clone();
        for p in &mut players {
            // In a voice game you see everyone's character but your own.
            let known = over
                || match self.mode {
                    Mode::Voice => p.id != id || p.solved.is_some(),
                    Mode::Computer => self.player(id).is_some_and(|me| me.solved.is_some()),
                };
            if !known {
                p.character = None;
            }
            if p.id != id {
                p.hint = None;
            }
        }
        View {
            you: id,
            phase: self.phase,
            mode: self.mode,
            round: self.round,
            rounds: self.rounds,
            group: self.group.map(|g| self.db.groups[g].name.clone()),
            players,
            turn: self.turn,
            turn_ms_left: self.deadline.map(|d| d.saturating_duration_since(now).as_millis() as u64),
            questions: self.questions.clone(),
            answers: self.answers.clone(),
            log: self.log.clone(),
            hints: true,
            emotes: true,
            avatars: true,
        }
    }

    // ---- Internals ----

    fn begin_round(&mut self, now: Instant) {
        let needed = if self.mode == Mode::Voice { self.players.len() } else { 1 };
        let chosen = self.plan.get(self.round as usize).copied().flatten();
        let fits = chosen.filter(|g| self.members_of(*g).len() >= needed);
        self.group = fits.or_else(|| self.pick_group(needed));
        // A chosen category has had its turn, so random rounds skip it too.
        self.group_deck.retain(|g| Some(*g) != fits);
        let pool = match self.group {
            Some(g) => self.members_of(g),
            None => self.db.everyone(false),
        };
        self.questions = self.useful_questions(&pool, self.extra_round());

        let mut dealt = pool.clone();
        fastrand::shuffle(&mut dealt);
        // Fresh faces first.
        dealt.sort_by_key(|c| self.used.contains(c));
        let shared = dealt[0];
        self.round += 1;
        self.phase = Phase::Playing;
        self.answers.clear();
        self.log.clear();
        if let Some(small) = chosen.filter(|_| fits.is_none()) {
            let name = &self.db.groups[small].name;
            self.log.push(Entry::Note(format!("{name} doesn't have enough characters for everyone, so this round is random")));
        }
        match self.ending {
            Ending::First => self.log.push(Entry::Note("The first right guess ends the round".into())),
            Ending::AllButLast => {}
            Ending::Everyone => self.log.push(Entry::Note("The round ends when everyone has guessed right".into())),
        }
        self.starters = self.players.len() as u32;
        for (i, p) in self.players.iter_mut().enumerate() {
            p.playing = true;
            p.solved = None;
            p.hint = None;
            // Characters only repeat if a custom list is too short.
            p.character = Some(if self.mode == Mode::Voice { dealt[i % dealt.len()] } else { shared });
        }
        if dealt.iter().take(needed).any(|c| self.used.contains(c)) {
            self.used.retain(|c| !pool.contains(c));
        }
        self.used.extend(self.players.iter().filter_map(|p| p.character));
        // A different player opens each round.
        let first = (self.round as usize - 1) % self.players.len();
        self.turn = Some(self.players[first].id);
        self.restart_clock(now);
    }

    /// A random category with enough characters to go round.
    fn pick_group(&mut self, needed: usize) -> Option<usize> {
        let big_enough = |g: &usize| self.db.members(&self.db.groups[*g].tag).len() >= needed;
        if !self.group_deck.iter().any(big_enough) {
            let mut deck: Vec<usize> = (0..self.db.groups.len()).filter(|g| Some(*g) != self.group && !self.db.groups[*g].extra).collect();
            fastrand::shuffle(&mut deck);
            // Last resort, for lists with only one category that fits.
            deck.splice(0..0, self.group.filter(|g| !self.db.groups[*g].extra));
            self.group_deck = deck;
        }
        // Leaves the ones the host has chosen for later rounds, if it can.
        let later = self.plan.get(self.round as usize + 1..).unwrap_or_default();
        let free = |g: &usize| big_enough(g) && !later.contains(&Some(*g));
        let deck = &self.group_deck;
        let at = deck.iter().rposition(free).or_else(|| deck.iter().rposition(big_enough))?;
        Some(self.group_deck.remove(at))
    }

    fn members_of(&self, group: usize) -> Vec<usize> {
        self.db.members(&self.db.groups[group].tag)
    }

    /// True when this round's characters come from the history list.
    fn extra_round(&self) -> bool {
        self.group.is_some_and(|g| self.db.groups[g].extra)
    }

    /// Questions that split this round's characters, so nobody is told to ask
    /// something the category already answers.
    fn useful_questions(&self, pool: &[usize], extra: bool) -> Vec<usize> {
        let share = |tag: &str| pool.iter().filter(|&&c| self.db.characters[c].has(tag)).count() as f32 / pool.len() as f32;
        let mut ranked: Vec<(f32, usize)> = Vec::new();
        for (number, q) in self.db.questions().enumerate() {
            if Database::is_extra(q) != extra {
                continue;
            }
            if q.needs.as_ref().is_some_and(|tag| share(tag) < 1.0) {
                continue;
            }
            let yes = share(&q.id);
            if (0.05..=0.95).contains(&yes) {
                ranked.push((yes.min(1.0 - yes) + fastrand::f32() * 0.2, number));
            }
        }
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        ranked.into_iter().map(|(_, number)| number).collect()
    }

    /// Answers to one or two of this round's questions, chosen so that every
    /// hint is about as strong: it leaves a small part of the category, and
    /// always a few characters to tell apart.
    fn hint_for(&self, id: PlayerId, character: usize) -> Option<String> {
        let mut pool = self.group.map_or_else(|| self.db.everyone(false), |g| self.members_of(g));
        if self.mode == Mode::Voice {
            // They can see these, so they already know they aren't one.
            let seen: Vec<usize> = self.players.iter().filter(|p| p.id != id).filter_map(|p| p.character).collect();
            pool.retain(|c| *c == character || !seen.contains(c));
        }
        let all: Vec<&Question> = self.db.questions().collect();
        // For each question, the characters with the same answer as theirs.
        let facts: Vec<(&Question, bool, Vec<bool>)> = self
            .questions
            .iter()
            .filter(|n| !self.answers.contains_key(n))
            .map(|&n| {
                let yes = self.db.characters[character].has(&all[n].id);
                (all[n], yes, pool.iter().map(|&c| self.db.characters[c].has(&all[n].id) == yes).collect())
            })
            .collect();
        let size = pool.len() as f32;
        let (low, high) = ((size * 0.12).max(HINT_LEAVES), (size * 0.3).max(HINT_LEAVES + 2.0));
        let mut best: Option<(f32, String)> = None;
        for (i, (q, yes, same)) in facts.iter().enumerate() {
            let alone = same.iter().filter(|s| **s).count() as f32;
            let say = |q: &Question, yes: bool| format!("{} {}", q.say.as_ref().unwrap_or(&q.text), if yes { "Yes" } else { "No" });
            let mut consider = |left: f32, noes: u8, text: &dyn Fn() -> String| {
                // Too strong is much worse than too weak. "Yes" is nicer to hear.
                let off = (low - left).max(0.0) * 100.0 + (left - high).max(0.0);
                let cost = off + f32::from(noes) * 0.6 + fastrand::f32();
                if best.as_ref().is_none_or(|(least, _)| cost < *least) {
                    best = Some((cost, text()));
                }
            };
            consider(alone, u8::from(!yes), &|| say(q, *yes));
            for (other, other_yes, also) in &facts[i + 1..] {
                let left = same.iter().zip(also).filter(|(a, b)| **a && **b).count() as f32;
                // Each half has to add something.
                let smaller = alone.min(also.iter().filter(|s| **s).count() as f32);
                if left <= smaller * 0.8 {
                    consider(left, u8::from(!yes) + u8::from(!other_yes), &|| format!("{}\n{}", say(q, *yes), say(other, *other_yes)));
                }
            }
        }
        best.map(|(_, text)| text)
    }

    fn restart_clock(&mut self, now: Instant) {
        self.deadline = self.turn.and(self.turn_time).map(|t| now + t);
    }

    fn pass_turn(&mut self, now: Instant) {
        let n = self.players.len();
        let at = self.players.iter().position(|p| Some(p.id) == self.turn).unwrap_or(0);
        // Offset n comes back to the same player, who may be the only one left.
        self.turn = (1..=n)
            .map(|step| &self.players[(at + step) % n])
            .find(|p| p.playing && p.solved.is_none())
            .map(|p| p.id);
        self.restart_clock(now);
    }

    fn solved_count(&self) -> u32 {
        self.log.iter().filter(|e| matches!(e, Entry::Solved { .. })).count() as u32
    }

    fn end_round_if_settled(&mut self) {
        let waiting = self.players.iter().filter(|p| p.playing && p.solved.is_none()).count();
        let enough = match self.ending {
            Ending::First => true,
            Ending::AllButLast => waiting <= 1,
            Ending::Everyone => false,
        };
        if waiting == 0 || (enough && self.solved_count() > 0) {
            self.finish_round();
        }
    }

    fn finish_round(&mut self) {
        self.phase = Phase::Reveal;
        self.turn = None;
        self.deadline = None;
    }

    fn player(&self, id: PlayerId) -> Option<&Player> {
        self.players.iter().find(|p| p.id == id)
    }

    fn name_of(&self, id: PlayerId) -> String {
        self.player(id).map(|p| p.name.clone()).unwrap_or_default()
    }

    fn is_host(&self, id: PlayerId) -> bool {
        self.player(id).is_some_and(|p| p.host)
    }
}

/// First place earns the most and last place earns nothing.
fn points_for(place: u32, starters: u32) -> u32 {
    if starters <= 1 {
        POINTS_PER_RIVAL // practising alone
    } else {
        starters.saturating_sub(place) * POINTS_PER_RIVAL
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::characters::Pack;

    fn game(mode: Mode, players: u64) -> (Game, Instant) {
        let now = Instant::now();
        let mut g = Game::new(Database::built_in(Pack::PopCulture));
        for id in 1..=players {
            g.join(id, &format!("P{id}"), id == 1).unwrap();
        }
        g.start(1, mode, 20, 30, Ending::default(), now);
        (g, now)
    }

    fn secret(g: &Game, id: PlayerId) -> String {
        g.db.characters[g.player(id).unwrap().character.unwrap()].name.clone()
    }

    fn solve(g: &mut Game, id: PlayerId, now: Instant) {
        let name = secret(g, id);
        assert_eq!(g.guess(id, &name, now), None);
    }

    fn score(g: &Game, id: PlayerId) -> u32 {
        g.player(id).unwrap().score
    }

    #[test]
    fn first_gets_most_and_last_gets_nothing() {
        let (mut g, now) = game(Mode::Voice, 4);
        solve(&mut g, 1, now);
        solve(&mut g, 2, now);
        assert_eq!(g.phase, Phase::Playing);
        solve(&mut g, 3, now);
        assert_eq!(g.phase, Phase::Reveal);
        assert_eq!([1, 2, 3, 4].map(|id| score(&g, id)), [300, 200, 100, 0]);
    }

    #[test]
    fn a_wrong_guess_costs_nothing() {
        let (mut g, now) = game(Mode::Voice, 3);
        let theirs = secret(&g, 2);
        for _ in 0..5 {
            assert!(g.guess(1, &theirs, now).unwrap().contains("Not"));
            assert!(g.guess(1, "zzzzzz", now).unwrap().contains("no \"zzzzzz\""));
        }
        assert_eq!((g.turn, g.phase, score(&g, 1)), (Some(1), Phase::Playing, 0));
        // Unknown names stay private; wrong ones are shown to everyone.
        assert_eq!(g.log.iter().filter(|e| matches!(e, Entry::Wrong { .. })).count(), 5);
        solve(&mut g, 1, now);
        assert_eq!(score(&g, 1), 200);
    }

    #[test]
    fn guesses_out_of_turn_are_ignored() {
        let (mut g, now) = game(Mode::Voice, 3);
        let mine = secret(&g, 2);
        assert_eq!(g.guess(2, &mine, now), None);
        assert_eq!(score(&g, 2), 0);
    }

    #[test]
    fn everyone_is_dealt_from_the_category_without_repeats() {
        let (mut g, now) = game(Mode::Voice, 12);
        let mut seen = HashSet::new();
        for _ in 0..20 {
            let group = g.group.unwrap();
            assert!(seen.insert(group), "category repeated");
            let pool = g.db.members(&g.db.groups[group].tag);
            let dealt: HashSet<usize> = g.players.iter().map(|p| p.character.unwrap()).collect();
            assert_eq!(dealt.len(), 12);
            assert!(dealt.iter().all(|c| pool.contains(c)));
            g.end_round(1);
            g.next(1, now);
        }
    }

    #[test]
    fn a_list_with_one_category_keeps_using_it() {
        let now = Instant::now();
        let mut db = Database::built_in(Pack::PopCulture);
        db.groups.truncate(1);
        let mut g = Game::new(db);
        g.join(1, "A", true).unwrap();
        g.start(1, Mode::Computer, 3, 0, Ending::default(), now);
        for _ in 0..3 {
            assert_eq!(g.group, Some(0));
            g.end_round(1);
            g.next(1, now);
        }
    }

    #[test]
    fn the_host_can_choose_each_category() {
        let now = Instant::now();
        let mut g = Game::new(Database::load_all().unwrap());
        let history: Vec<usize> = (0..g.db.groups.len()).filter(|&i| g.db.groups[i].extra).collect();
        assert!(history.len() >= 8);
        for (id, name) in [(1, "A"), (2, "B"), (3, "C")] {
            g.join(id, name, id == 1).unwrap();
        }
        let name = |g: &Game| g.view_for(2, now).group.unwrap();
        let pick = |s: &str| Some(s.to_string());
        g.choose_all(2, &[pick("Memes")]); // not the host
        assert!(g.plan.is_empty());
        g.choose_all(1, &[pick("Green"), None, pick("Rulers and leaders"), pick("No such thing")]);
        g.start(1, Mode::Voice, 20, 0, Ending::default(), now);
        assert_eq!(name(&g), "Green");
        g.choose(1, 1, Some("Memes")); // already under way
        g.choose(2, 5, Some("Red")); // not the host
        g.choose(1, 5, Some("Memes"));
        let mut seen = vec![name(&g)];
        for round in 2..=20 {
            g.end_round(1);
            g.next(1, now);
            assert_eq!(g.round, round);
            let group = g.group.unwrap();
            assert!(g.players.iter().all(|p| g.db.characters[p.character.unwrap()].has(&g.db.groups[group].tag)));
            assert_eq!(g.extra_round(), round == 3, "history only comes up when it's chosen");
            assert!(g.questions.len() >= 5);
            let extra = g.db.questions().map(Database::is_extra).collect::<Vec<_>>();
            assert!(g.questions.iter().all(|&q| extra[q] == (round == 3)));
            seen.push(name(&g));
        }
        assert_eq!((seen[2].as_str(), seen[4].as_str()), ("Rulers and leaders", "Memes"));
        let different: HashSet<&String> = seen.iter().collect();
        assert_eq!(different.len(), 20, "random rounds steer around the chosen ones");
    }

    #[test]
    fn a_choice_too_small_for_everyone_becomes_random() {
        let now = Instant::now();
        let mut db = Database::built_in(Pack::PopCulture);
        let tag = db.groups[0].tag.clone();
        for c in db.characters.iter_mut().filter(|c| c.has(&tag)).skip(2) {
            c.yes.retain(|t| *t != tag);
        }
        let mut g = Game::new(db);
        for id in 1..=3 {
            g.join(id, "P", id == 1).unwrap();
        }
        g.choose_all(1, &[Some(g.db.groups[0].name.clone())]);
        g.start(1, Mode::Voice, 1, 0, Ending::default(), now);
        assert_ne!(g.group, Some(0));
        assert!(matches!(&g.log[0], Entry::Note(n) if n.contains("random")));
    }

    #[test]
    fn a_hint_costs_ten_points_and_stays_private() {
        let now = Instant::now();
        let mut g = Game::new(Database::built_in(Pack::PopCulture));
        for id in 1..=4 {
            g.join(id, &format!("P{id}"), id == 1).unwrap();
        }
        assert_eq!(g.hint(1), None);
        assert!(g.players[0].hint.is_none(), "not in the lobby");
        g.start(1, Mode::Voice, 2, 0, Ending::default(), now);
        // Out of turn is fine, and asking again gives nothing new.
        g.hint(3);
        let hint = g.players[2].hint.clone().expect("a hint");
        g.hint(3);
        assert_eq!(g.players[2].hint.as_ref(), Some(&hint));
        assert_eq!(g.view_for(3, now).players[2].hint, Some(hint.clone()));
        assert!(g.view_for(2, now).players.iter().all(|p| p.hint.is_none()));
        assert_eq!(g.log.iter().filter(|e| matches!(e, Entry::Note(n) if n == "P3 used their hint")).count(), 1);
        // It survives a dropped connection.
        g.leave(3, now);
        g.join(9, "P3", false).unwrap();
        assert_eq!(g.view_for(9, now).players.last().unwrap().hint, Some(hint));

        let solve = |g: &mut Game, id: PlayerId| {
            let name = g.db.characters[g.player(id).unwrap().character.unwrap()].name.clone();
            g.turn = Some(id);
            assert_eq!(g.guess(id, &name, now), None);
            g.player(id).unwrap().solved
        };
        assert_eq!(solve(&mut g, 1), Some(300), "no hint, full points");
        assert_eq!(solve(&mut g, 9), Some(190), "200 without the hint");
        g.hint(9);
        g.hint(4);
        assert_eq!(solve(&mut g, 4), Some(90));
        assert_eq!(g.phase, Phase::Reveal);
        g.next(1, now);
        assert!(g.players.iter().all(|p| p.hint.is_none()), "a new hint each round");
    }

    #[test]
    fn hints_are_about_as_strong_for_everyone() {
        let now = Instant::now();
        let mut g = Game::new(Database::load_all().unwrap());
        for id in 1..=4 {
            g.join(id, &format!("P{id}"), id == 1).unwrap();
        }
        let groups: Vec<String> = g.db.groups.iter().map(|g| g.name.clone()).collect();
        let (mut shares, mut few) = (Vec::new(), 0);
        for name in &groups {
            g.choose_all(1, &[Some(name.clone())]);
            g.start(1, Mode::Voice, 1, 0, Ending::default(), now);
            let pool = g.members_of(g.group.unwrap());
            for &character in &pool {
                let others: Vec<usize> = pool.iter().copied().filter(|c| *c != character).take(3).collect();
                g.players[0].character = Some(character);
                for (p, c) in g.players[1..].iter_mut().zip(&others) {
                    p.character = Some(*c);
                }
                let hint = g.hint_for(1, character).expect("a hint");
                let fits = |c: usize| {
                    hint.lines().all(|line| {
                        let (ask, answer) = line.rsplit_once(' ').unwrap();
                        let q = g.db.questions().enumerate().find(|(n, q)| g.questions.contains(n) && q.say.as_deref() == Some(ask)).unwrap().1;
                        g.db.characters[c].has(&q.id) == (answer == "Yes")
                    })
                };
                assert!(fits(character), "{hint} isn't true");
                let left = pool.iter().filter(|c| !others.contains(c) && fits(**c)).count();
                if left < 4 {
                    few += 1;
                }
                assert!(left >= 2, "{name}: {} is given away by {hint}", g.db.characters[character].name);
                let share = left as f32 / (pool.len() - 3) as f32;
                if std::env::var_os("SHOW_HINTS").is_some() {
                    println!("{name}\t{}\t{left} of {}\t{}", g.db.characters[character].name, pool.len() - 3, hint.replace('\n', " / "));
                }
                shares.push(share);
            }
            g.end_round(1);
            g.next(1, now);
        }
        assert_eq!(few, 0, "of {}", shares.len());
        let fair = shares.iter().filter(|s| (0.1..=0.6).contains(*s)).count();
        assert!(fair * 100 >= shares.len() * 97, "{fair} of {}", shares.len());
    }

    #[test]
    fn the_host_picks_how_many_have_to_guess() {
        let now = Instant::now();
        let play = |ending: Ending| {
            let mut g = Game::new(Database::built_in(Pack::PopCulture));
            for id in 1..=4 {
                g.join(id, &format!("P{id}"), id == 1).unwrap();
            }
            g.start(1, Mode::Voice, 1, 0, ending, now);
            let mut right = 0;
            while g.phase == Phase::Playing {
                let id = g.turn.expect("someone's turn");
                solve(&mut g, id, now);
                right += 1;
            }
            (right, [1, 2, 3, 4].map(|id| score(&g, id)))
        };
        assert_eq!(play(Ending::First), (1, [300, 0, 0, 0]));
        assert_eq!(play(Ending::AllButLast), (3, [300, 200, 100, 0]));
        assert_eq!(play(Ending::Everyone), (4, [300, 200, 100, 0]));
    }

    #[test]
    fn the_last_player_keeps_the_turn_until_they_get_it() {
        let now = Instant::now();
        let mut g = Game::new(Database::built_in(Pack::PopCulture));
        for id in 1..=3 {
            g.join(id, &format!("P{id}"), id == 1).unwrap();
        }
        g.start(1, Mode::Voice, 1, 30, Ending::Everyone, now);
        solve(&mut g, 1, now);
        solve(&mut g, 2, now);
        g.end_turn(3, now);
        assert!(g.tick(now + Duration::from_secs(30)));
        assert_eq!((g.turn, g.phase), (Some(3), Phase::Playing));
        // Nobody is left to wait for.
        g.leave(3, now);
        assert_eq!(g.phase, Phase::Reveal);
    }

    #[test]
    fn suggestions_never_repeat_the_category() {
        let g = Game::new(Database::built_in(Pack::PopCulture));
        let ids: Vec<&str> = g.db.questions().map(|q| q.id.as_str()).collect();
        for group in &g.db.groups {
            let questions = g.useful_questions(&g.db.members(&group.tag), false);
            assert!(questions.len() >= 12, "{} has only {}", group.name, questions.len());
            assert!(questions.iter().all(|&q| ids[q] != group.tag), "{}", group.name);
        }
    }

    #[test]
    fn voice_players_see_every_character_but_their_own() {
        let (mut g, now) = game(Mode::Voice, 3);
        let mine = g.view_for(1, now);
        assert!(mine.players.iter().all(|p| p.character.is_some() == (p.id != 1)));
        solve(&mut g, 1, now);
        assert!(g.view_for(1, now).players[0].character.is_some());
        assert!(g.view_for(2, now).players[1].character.is_none());
        g.end_round(1);
        assert!(g.view_for(2, now).players[1].character.is_some());
    }

    #[test]
    fn computer_mode_hides_the_shared_character_and_answers_truthfully() {
        let (mut g, now) = game(Mode::Computer, 2);
        assert!(g.view_for(2, now).players.iter().all(|p| p.character.is_none()));
        let q = g.questions[0];
        g.ask(2, q, now); // out of turn
        assert!(g.answers.is_empty());
        g.ask(1, q, now);
        assert_eq!(g.turn, Some(2));
        let id = g.db.questions().nth(q).unwrap().id.clone();
        let c = g.player(1).unwrap().character.unwrap();
        assert_eq!(g.answers[&q], g.db.characters[c].has(&id));
    }

    #[test]
    fn slow_players_are_skipped() {
        let (mut g, now) = game(Mode::Voice, 2);
        assert!(!g.tick(now + Duration::from_secs(29)));
        assert!(g.tick(now + Duration::from_secs(30)));
        assert_eq!(g.turn, Some(2));
    }

    #[test]
    fn a_dropped_player_gets_their_round_back() {
        let (mut g, now) = game(Mode::Voice, 3);
        let before = secret(&g, 1);
        g.leave(1, now);
        assert_eq!(g.turn, Some(2));
        g.join(9, "p1", false).unwrap();
        assert_eq!(secret(&g, 9), before);
        assert!(g.player(9).unwrap().playing);
        // A stranger under a new name waits for the next round.
        g.join(10, "New", false).unwrap();
        assert!(!g.player(10).unwrap().playing);
        for id in [2, 3, 9, 10] {
            g.leave(id, now); // the room emptying must not panic
        }
        assert_eq!(g.player_count(), 0);
    }

    #[test]
    fn next_turn_works_for_the_asker_and_the_host_only() {
        let (mut g, now) = game(Mode::Voice, 3);
        g.end_turn(2, now);
        assert_eq!(g.turn, Some(1));
        g.end_turn(1, now);
        assert_eq!(g.turn, Some(2));
        g.end_turn(3, now);
        assert_eq!(g.turn, Some(2));
        g.end_turn(1, now);
        assert_eq!(g.turn, Some(3));
    }

    #[test]
    fn only_the_host_controls_the_match() {
        let (mut g, now) = game(Mode::Voice, 2);
        g.end_round(2);
        assert_eq!(g.phase, Phase::Playing);
        assert!(g.may_remove(1, 2) && !g.may_remove(2, 1) && !g.may_remove(1, 1));
        g.end_round(1);
        g.next(2, now);
        assert_eq!(g.phase, Phase::Reveal);
        g.next(1, now);
        assert_eq!(g.turn, Some(2)); // the opening turn moves round
    }

    #[test]
    fn a_voice_game_needs_someone_to_answer() {
        assert_eq!(game(Mode::Voice, 1).0.phase, Phase::Lobby);
        assert_eq!(game(Mode::Computer, 1).0.phase, Phase::Playing);
    }

    #[test]
    fn duplicate_and_blank_names_are_fixed() {
        let mut g = Game::new(Database::built_in(Pack::PopCulture));
        g.join(1, "Sam", true).unwrap();
        g.join(2, " sam ", false).unwrap();
        g.join(3, "\n", false).unwrap();
        let names: Vec<_> = g.players.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Sam", "sam 2", "Player"]);
    }
}
