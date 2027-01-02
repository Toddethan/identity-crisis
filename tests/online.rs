//! Plays over the internet code path, using a private relay and name server on
//! this computer in place of the public ones.

use iroh::test_utils::{run_relay_server, DnsPkarrServer};
use iroh::tls::CaTlsConfig;
use iroh::{endpoint::presets, Endpoint, RelayMode};
use std::sync::Arc;
use std::time::{Duration, Instant};
use identity_crisis::characters::{Database, Pack};
use identity_crisis::game::{Ending, Mode, Phase, View};
use identity_crisis::net::{Client, FromServer, Me, Server, ToServer};
use identity_crisis::online::{Code, Invite, Network, Status};

fn wait<T>(what: &str, mut get: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(value) = get() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn view_where(client: &Client, what: &str, ok: impl Fn(&View) -> bool) -> Box<View> {
    wait(what, || match client.inbox.try_recv() {
        Ok(FromServer::State(v)) if ok(&v) => Some(v),
        Ok(FromServer::Closed { reason, .. }) => panic!("{what}: closed: {reason}"),
        _ => None,
    })
}

#[test]
fn friends_join_by_code_through_a_relay() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (relays, _url, _relay) = runtime.block_on(run_relay_server()).unwrap();
    let names = Arc::new(runtime.block_on(DnsPkarrServer::run()).unwrap());
    let network: Network = {
        let names = names.clone();
        Arc::new(move || {
            // No direct addresses, as when both routers block them.
            Endpoint::builder(presets::Minimal)
                .preset(names.preset())
                .relay_mode(RelayMode::Custom(relays.clone()))
                .ca_tls_config(CaTlsConfig::insecure_skip_verify())
                .clear_ip_transports()
        })
    };

    let network2 = network.clone();
    let server = Server::start(0, Database::built_in(Pack::PopCulture), "Host").unwrap();
    let host = Client::connect(&format!("127.0.0.1:{}", server.port), &Me::new("Host"), Some(server.host_key), || {});
    let invite = Invite::open(server.port, network.clone(), || {}).unwrap();
    wait("internet", || match invite.status() {
        Status::Ready => Some(()),
        Status::Failed(e) => panic!("{e}"),
        Status::Connecting => None,
    });
    // As typed by someone listening on voice chat.
    let code = Code::parse(&invite.code().text().to_lowercase()).unwrap();

    let friend = Client::join_online(code.clone(), &Me::new("Friend"), network.clone(), || {});
    view_where(&host, "friend joined", |v| v.players.len() == 2);
    host.send(ToServer::Start { mode: Mode::Voice, rounds: 1, turn_secs: 0, categories: vec![], ending: Ending::default() });
    view_where(&friend, "round began", |v| v.phase == Phase::Playing);
    host.send(ToServer::EndTurn);
    view_where(&friend, "friend's turn", |v| v.turn == Some(v.you));
    friend.send(ToServer::Guess("no such person".into()));
    friend.send(ToServer::EndTurn);
    view_where(&host, "turn came back", |v| v.turn == Some(v.you));

    // Leaving is noticed at once rather than after a timeout.
    let left = Instant::now();
    drop(friend);
    view_where(&host, "friend left", |v| v.players.len() == 1);
    assert!(left.elapsed() < Duration::from_secs(4), "took {:?}", left.elapsed());

    // A code for a game that isn't open gives a useful message.
    let lost = Client::join_online(Code::new(), &Me::new("Lost"), network, || {});
    let reason = wait("bad code reported", || match lost.inbox.try_recv() {
        Ok(FromServer::Closed { reason, .. }) => Some(reason),
        _ => None,
    });
    assert!(reason.contains("lobby code"), "{reason}");

    // When the host closes the game, internet players hear why.
    let friend = Client::join_online(code, &Me::new("Back"), network2, || {});
    view_where(&friend, "joined again", |_| true);
    drop(server);
    drop(invite);
    let reason = wait("goodbye", || match friend.inbox.try_recv() {
        Ok(FromServer::Closed { reason, .. }) => Some(reason),
        _ => None,
    });
    assert_eq!(reason, "The host closed the game.");
}
