//! Plays real matches over real sockets.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};
use identity_crisis::bots::Bots;
use identity_crisis::characters::{Character, Database, Pack};
use identity_crisis::game::{Ending, Mode, Phase, View};
use identity_crisis::net::{Client, FromServer, Me, Server, ToServer, AVATAR_GAP, VERSION};
use identity_crisis::pictures;

struct Tester {
    client: Client,
    view: Option<Box<View>>,
    cards: HashMap<usize, Character>,
    notices: Vec<String>,
    emotes: Vec<(u64, u8)>,
    avatars: HashMap<u64, Option<String>>,
    closed: Option<(String, bool)>,
}

impl Tester {
    fn join(server: &Server, name: &str, host: bool) -> Self {
        let mut t = Self::connect(server, &Me::new(name), host);
        t.until("joining", |t| t.view.is_some());
        t
    }

    fn connect(server: &Server, me: &Me, host: bool) -> Self {
        let address = format!("127.0.0.1:{}", server.port);
        let client = Client::connect(&address, me, host.then_some(server.host_key), || {});
        Self { client, view: None, cards: HashMap::new(), notices: Vec::new(), emotes: Vec::new(), avatars: HashMap::new(), closed: None }
    }

    fn read(&mut self) {
        while let Ok(news) = self.client.inbox.try_recv() {
            match news {
                FromServer::Welcome(categories) => assert!(!categories.is_empty()),
                FromServer::State(v) => self.view = Some(v),
                FromServer::Card { character, info } => drop(self.cards.insert(character, info)),
                FromServer::Picture { .. } => {}
                FromServer::Emote { player, emote } => self.emotes.push((player, emote)),
                FromServer::Avatar { player, jpeg } => drop(self.avatars.insert(player, jpeg)),
                FromServer::Notice(text) => self.notices.push(text),
                FromServer::Closed { reason, dropped } => self.closed = Some((reason, dropped)),
            }
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(2));
            self.read();
        }
    }

    fn view(&self) -> &View {
        self.view.as_ref().unwrap()
    }
}

fn server() -> Server {
    Server::start(0, Database::built_in(Pack::PopCulture), "Host").unwrap()
}

#[test]
fn four_friends_play_a_voice_match() {
    let server = server();
    let mut players: Vec<Tester> =
        ["Ana", "Ben", "Cy", "Di"].iter().enumerate().map(|(i, n)| Tester::join(&server, n, i == 0)).collect();
    players[0].until("everyone in", |t| t.view().players.len() == 4);
    players[1].client.send(ToServer::Start { mode: Mode::Voice, rounds: 9, turn_secs: 0, categories: vec![], ending: Ending::default() }); // not the host
    players[0].client.send(ToServer::Start { mode: Mode::Voice, rounds: 2, turn_secs: 0, categories: vec![], ending: Ending::default() });

    for round in 1..=2 {
        for p in &mut players {
            p.until("round", |t| t.view().round == round && t.view().phase == Phase::Playing);
            let view = p.view().clone();
            assert!(view.group.is_some());
            // Everyone else's card has arrived, and nothing reveals their own.
            for other in &view.players {
                match other.character {
                    Some(c) => assert!(other.id != view.you && !p.cards[&c].details.is_empty()),
                    None => assert_eq!(other.id, view.you),
                }
            }
        }
        for _ in 0..3 {
            let turn = players[0].view().turn.unwrap();
            let at = players.iter().position(|p| p.view().you == turn).unwrap();
            let friend = &players[(at + 1) % 4];
            let secret = friend.view().players.iter().find(|p| p.id == turn).unwrap().character.unwrap();
            let name = friend.cards[&secret].name.clone();
            let asker = &mut players[at];
            asker.notices.clear();
            asker.client.send(ToServer::Guess("qqqqqq".into()));
            asker.client.send(ToServer::Guess(name));
            asker.until("solved", |t| t.view().players.iter().any(|p| p.id == turn && p.solved.is_some()));
            assert_eq!(asker.notices.len(), 1);
            assert_eq!(asker.cards.contains_key(&secret), true);
            for p in &mut players {
                p.until("turn moved on", |t| t.view().turn != Some(turn));
            }
        }
        players[0].until("round over", |t| t.view().phase == Phase::Reveal);
        let mut won: Vec<u32> = players[0].view().players.iter().map(|p| p.solved.unwrap_or(0)).collect();
        won.sort_unstable();
        assert_eq!(won, [0, 100, 200, 300]);
        players[0].client.send(ToServer::Next);
    }
    players[3].until("final", |t| t.view().phase == Phase::Final);
}

#[test]
fn bad_traffic_and_departures_do_not_stop_the_game() {
    let server = server();
    let mut host = Tester::join(&server, "Host", true);

    let mut stranger = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    stranger.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    stranger.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    assert!(matches!(stranger.read(&mut [0; 8]), Ok(0) | Err(_)));

    let mut guest = Tester::join(&server, "Guest", false);
    let third = Tester::join(&server, "Third", false);
    host.until("guests in", |t| t.view().players.len() == 3);
    host.client.send(ToServer::Start { mode: Mode::Voice, rounds: 1, turn_secs: 0, categories: vec![], ending: Ending::default() });
    host.until("playing", |t| t.view().phase == Phase::Playing);
    drop(third);
    host.until("third gone", |t| t.view().players.len() == 2);
    assert_eq!(host.view().phase, Phase::Playing);

    drop(server);
    guest.until("told the game closed", |t| t.closed.is_some());
    // Closing on purpose is not a dropped connection, so no Rejoin button.
    assert_eq!(guest.closed, Some(("The host closed the game.".into(), false)));
}

#[test]
fn the_host_can_remove_someone_for_good() {
    let server = server();
    let mut host = Tester::join(&server, "Host", true);
    let me = Me::new("Pest");
    let mut pest = Tester::connect(&server, &me, false);
    pest.until("in", |t| t.view.is_some());
    host.until("both in", |t| t.view().players.len() == 2);
    pest.client.send(ToServer::Remove(host.view().you)); // not allowed
    let id = pest.view().you;
    host.client.send(ToServer::Remove(id));
    pest.until("removed", |t| t.closed.is_some());
    host.until("gone", |t| t.view().players.len() == 1);
    let mut again = Tester::connect(&server, &me, false);
    again.until("kept out", |t| t.closed.is_some());
    assert!(again.closed.unwrap().0.contains("removed"));
}

#[test]
fn player_pictures_reach_everyone_who_can_show_them() {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(64, 64, image::Rgba([9, 200, 90, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let picture = pictures::encode_avatar(&png).unwrap();

    let server = server();
    let mut host = Tester::join(&server, "Host", true);
    let guest = Tester::join(&server, "Guest", false);
    let mut old = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    old.write_all(format!("{{\"Hello\":{{\"version\":{VERSION},\"name\":\"Old\",\"host_key\":null}}}}\n").as_bytes()).unwrap();
    host.until("all in", |t| t.view().players.len() == 3);
    assert!(guest.view().avatars);

    let you = guest.view().you;
    guest.client.send(ToServer::Avatar(Some("not a picture".into())));
    guest.client.send(ToServer::Avatar(Some(picture.clone())));
    host.until("the picture", |t| !t.avatars.is_empty());
    assert_eq!(host.avatars[&you], Some(picture.clone()));
    // Someone who joins later gets it too.
    let mut late = Tester::join(&server, "Late", false);
    late.until("the picture", |t| t.avatars.get(&you) == Some(&Some(picture.clone())));

    std::thread::sleep(AVATAR_GAP + Duration::from_millis(50));
    guest.client.send(ToServer::Avatar(None));
    host.until("taken down", |t| t.avatars[&you].is_none());
    let mut later = Tester::join(&server, "Later", false);
    std::thread::sleep(Duration::from_millis(50));
    later.read();
    assert!(later.avatars.is_empty());

    drop(server);
    let mut heard = String::new();
    old.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let _ = old.read_to_string(&mut heard);
    assert!(heard.contains("State") && !heard.contains("{\"Avatar\""), "{heard}");
}

#[test]
fn emotes_reach_everyone_who_can_show_them() {
    let server = server();
    let mut host = Tester::join(&server, "Host", true);
    let mut guest = Tester::join(&server, "Guest", false);
    // A copy from before emotes, which would disconnect if it got one.
    let mut old = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    old.write_all(format!("{{\"Hello\":{{\"version\":{VERSION},\"name\":\"Old\",\"host_key\":null}}}}\n").as_bytes()).unwrap();
    host.until("all in", |t| t.view().players.len() == 3);
    assert!(guest.view().emotes);

    let you = guest.view().you;
    guest.client.send(ToServer::Emote(200)); // no such emote
    guest.client.send(ToServer::Emote(3));
    for _ in 0..20 {
        guest.client.send(ToServer::Emote(4)); // too soon
    }
    host.until("seen", |t| !t.emotes.is_empty());
    guest.until("seen by the sender", |t| !t.emotes.is_empty());
    std::thread::sleep(Duration::from_millis(600));
    guest.client.send(ToServer::Emote(7));
    host.until("seen again", |t| t.emotes.len() > 1);
    assert_eq!(host.emotes, [(you, 3), (you, 7)]);

    drop(server);
    let mut heard = String::new();
    old.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let _ = old.read_to_string(&mut heard);
    assert!(heard.contains("State") && !heard.contains("Emote\""), "{heard}");
}

#[test]
fn a_full_game_and_an_old_version_are_refused_with_a_reason() {
    let first = server();
    let _players: Vec<Tester> = (0..12).map(|i| Tester::join(&first, &format!("P{i}"), i == 0)).collect();
    let mut extra = Tester::connect(&first, &Me::new("Extra"), false);
    extra.until("refused", |t| t.closed.is_some());
    assert!(extra.closed.unwrap().0.contains("full"));

    let second = server();
    let mut old = TcpStream::connect(("127.0.0.1", second.port)).unwrap();
    old.write_all(b"{\"Hello\":{\"version\":2,\"name\":\"Old\",\"host_key\":null}}\n").unwrap();
    old.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut reply = String::new();
    let _ = old.read_to_string(&mut reply);
    assert!(reply.contains("different version"), "{reply}");
}

#[test]
fn someone_who_reconnects_replaces_their_old_connection() {
    let server = server();
    // Two raw connections from the same device; the first is never closed.
    let hello = |device: u32| {
        let mut s = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
        let line =
            format!("{{\"Hello\":{{\"version\":{VERSION},\"name\":\"Sam\",\"host_key\":null,\"device\":{device}}}}}\n");
        s.write_all(line.as_bytes()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        s
    };
    let _old = hello(5);
    let _new = hello(5);
    let watcher = Tester::join(&server, "Watcher", false);
    let names: Vec<&str> = watcher.view().players.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Sam", "Watcher"]);
}

#[test]
fn bots_play_a_whole_match_and_answer_questions() {
    let db = Database::built_in(Pack::PopCulture);
    let server = Server::start_private(db.clone()).unwrap();
    let mut host = Tester::join(&server, "Me", true);
    let mut bots = Bots::new(server.port, db.clone(), 0.01);
    for _ in 0..3 {
        bots.add();
    }
    host.until("bots in", |t| t.view().players.len() == 4);
    host.client.send(ToServer::Start { mode: Mode::Voice, rounds: 2, turn_secs: 0, categories: vec![], ending: Ending::default() });
    host.until("started", |t| t.view().phase == Phase::Playing);

    let you = host.view().you;
    std::thread::sleep(Duration::from_millis(200));
    let me = db.characters.iter().find(|c| Some(&c.name) == bots.peek(you).as_ref()).expect("the bots can see me");
    assert!(db.questions().all(|q| bots.answer(you, &q.id) == Some(me.has(&q.id))));

    let deadline = Instant::now() + Duration::from_secs(60);
    let mut passed = None;
    while host.view().phase != Phase::Final {
        assert!(Instant::now() < deadline, "the bots never finished");
        host.read();
        let v = host.view().clone();
        if v.phase == Phase::Reveal {
            // I never guess, so the bots take every point.
            assert_eq!(v.players.iter().filter(|p| p.solved.is_some()).count(), 3);
            host.client.send(ToServer::Next);
            host.until("moved on", |t| t.view().phase != Phase::Reveal);
        } else if v.turn == Some(you) && passed != Some((v.round, v.log.len())) {
            passed = Some((v.round, v.log.len()));
            host.client.send(ToServer::EndTurn);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn everyone_has_to_guess_when_the_host_says_so() {
    let db = Database::built_in(Pack::PopCulture);
    let server = Server::start_private(db.clone()).unwrap();
    let mut host = Tester::join(&server, "Me", true);
    let mut bots = Bots::new(server.port, db, 0.01);
    for _ in 0..3 {
        bots.add();
    }
    host.until("bots in", |t| t.view().players.len() == 4);
    host.client.send(ToServer::Start { mode: Mode::Voice, rounds: 1, turn_secs: 0, categories: vec![], ending: Ending::Everyone });
    host.until("my turn", |t| t.view().phase == Phase::Playing && t.view().turn == Some(t.view().you));
    std::thread::sleep(Duration::from_millis(200));
    let you = host.view().you;
    host.client.send(ToServer::Guess(bots.peek(you).expect("the bots can see me")));
    // The last bot keeps the turn, and has to keep trying on its own.
    host.until("everyone done", |t| t.view().phase == Phase::Reveal);
    assert!(host.view().players.iter().all(|p| p.solved.is_some()));
}
