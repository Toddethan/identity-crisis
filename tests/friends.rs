//! Friends finding, inviting and joining each other, over a private relay and
//! name server on this computer in place of the public ones.

use identity_crisis::characters::{Database, Pack};
use identity_crisis::friends::{Friends, Invitation, Place, State, Status};
use identity_crisis::game::View;
use identity_crisis::net::{Client, FromServer, Me, Server};
use identity_crisis::online::{self, Code, Invite, Network};
use iroh::test_utils::{run_relay_server, DnsPkarrServer};
use iroh::tls::CaTlsConfig;
use iroh::{endpoint::presets, Endpoint, RelayMode};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn wait<T>(what: &str, mut get: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        if let Some(value) = get() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn state(friends: &Friends, of: &Friends) -> Option<State> {
    friends.overview().rows.into_iter().find(|r| r.id == of.code()).map(|r| r.state)
}

fn until(what: &str, friends: &Friends, of: &Friends, wanted: Option<State>) {
    wait(what, || (state(friends, of) == wanted).then_some(()));
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("friends-test-{}", fastrand::u64(..)));
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn file(&self, name: &str) -> Option<PathBuf> {
        Some(self.0.join(format!("{name}.json")))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn friends_meet_invite_and_part() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (relays, _url, _relay) = runtime.block_on(run_relay_server()).unwrap();
    let names = Arc::new(runtime.block_on(DnsPkarrServer::run()).unwrap());
    let network: Network = Arc::new(move || {
        Endpoint::builder(presets::Minimal)
            .preset(names.preset())
            .relay_mode(RelayMode::Custom(relays.clone()))
            .ca_tls_config(CaTlsConfig::insecure_skip_verify())
    });
    let folder = Folder::new();
    let start = |name: &str| {
        let friends = Friends::start(folder.file(name), network.clone(), || {});
        friends.set_name(name);
        friends
    };
    let todd = start("Todd");
    let priya = start("Priya");
    let mallory = start("Mallory");
    for f in [&todd, &priya, &mallory] {
        wait("online", || (f.overview().status == Status::Ready).then_some(()));
    }

    // Nonsense is turned away.
    assert!(todd.add("hello", "x").is_err());
    assert!(todd.add(&todd.code(), "me").is_err());

    // Todd asks, Priya sees who it is and says yes.
    todd.add(&format!(" {} ", priya.code().to_uppercase()), "Priya").unwrap();
    assert_eq!(state(&todd, &priya), Some(State::Waiting));
    until("request arrives", &priya, &todd, Some(State::Request));
    assert_eq!(priya.overview().rows[0].name, "Todd");
    assert_eq!(priya.overview().news, 1);
    priya.add(&todd.code(), "").unwrap();
    until("Todd sees Priya", &todd, &priya, Some(State::Online(None)));
    until("Priya sees Todd", &priya, &todd, Some(State::Online(None)));

    // Someone who only knows the code learns nothing until they're accepted.
    mallory.add(&todd.code(), "Todd").unwrap();
    until("Mallory asks", &todd, &mallory, Some(State::Request));
    assert_eq!(state(&mallory, &todd), Some(State::Waiting));
    todd.remove(&mallory.code());
    until("Mallory is turned down", &mallory, &todd, None);
    mallory.add(&todd.code(), "Todd").unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(state(&todd, &mallory), None, "no pestering");

    // Todd hosts. Priya sees the game, gets invited, and joins it.
    assert!(!todd.invite(&priya.code()), "no game to invite to yet");
    let server = Server::start(0, Database::built_in(Pack::PopCulture), "Todd").unwrap();
    let mut me = Me::new("Todd");
    me.friend = Some(todd.code());
    let host = Client::connect(&format!("127.0.0.1:{}", server.port), &me, Some(server.host_key), || {});
    let lobby = Invite::open(server.port, network.clone(), || {}).unwrap();
    wait("lobby open", || (lobby.status() == online::Status::Ready).then_some(()));
    let place = Place { code: lobby.code().text().into(), players: 1, started: false };
    todd.set_place(Some(place.clone()));
    until("Priya sees the game", &priya, &todd, Some(State::Online(Some(place.clone()))));
    assert!(todd.invite(&priya.code()));
    let invitation: Invitation = wait("invitation", || priya.overview().invitations.pop());
    assert_eq!((invitation.name.as_str(), &invitation.code), ("Todd", &place.code));
    priya.dismiss(&invitation);
    assert!(priya.overview().invitations.is_empty());
    let mut me = Me::new("Priya");
    me.friend = Some(priya.code());
    let joined = Client::join_online(Code::parse(&invitation.code).unwrap(), &me, network.clone(), || {});
    let view: Box<View> = wait("both in the game", || match host.inbox.try_recv() {
        Ok(FromServer::State(v)) if v.players.len() == 2 => Some(v),
        _ => None,
    });
    // Players can be added from the game, since it passes the codes along.
    let codes: Vec<_> = view.players.iter().map(|p| p.friend.clone()).collect();
    assert_eq!(codes, [Some(todd.code()), Some(priya.code())]);
    assert!(todd.knows(&priya.code()) && !todd.knows(&mallory.code()));
    drop(joined);
    todd.set_place(None);
    until("game over", &priya, &todd, Some(State::Online(None)));

    // Only one copy can use a list at a time.
    let twin = Friends::start(folder.file("Todd"), network.clone(), || {});
    assert!(twin.busy && matches!(twin.overview().status, Status::Failed(_)));
    drop(twin);

    // Leaving shows quickly, and coming back finds friends again by itself.
    let code = todd.code();
    drop(todd);
    let offline = |f: &Friends| f.overview().rows.iter().find(|r| r.id == code).map(|r| r.state.clone()) == Some(State::Offline);
    wait("Todd left", || offline(&priya).then_some(()));
    let todd = Friends::start(folder.file("Todd"), network.clone(), || {});
    assert_eq!((todd.code(), todd.my_name()), (code, "Todd".to_string()), "same code as before");
    until("Todd is back", &priya, &todd, Some(State::Online(None)));
    until("Priya is there", &todd, &priya, Some(State::Online(None)));

    // Unfriending works both ways, even if the other one was away.
    drop(priya);
    wait("Priya left", || (todd.overview().rows[0].state == State::Offline).then_some(()));
    let id = todd.overview().rows[0].id.clone();
    todd.remove(&id);
    let priya = Friends::start(folder.file("Priya"), network.clone(), || {});
    until("Priya hears about it", &priya, &todd, None);
}
