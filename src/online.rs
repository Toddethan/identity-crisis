//! Internet play.
//!
//! The host gets a short lobby code. Both sides turn the code into the same
//! key pair, so a player who types it can work out who to look for without any
//! server of ours to look codes up. The `iroh` library then connects players
//! directly when their routers allow it, and through a free public relay when
//! they don't. Either way the traffic is encrypted between the two players, and
//! nobody has to change router settings.
//!
//! This file only carries bytes. Each internet player is piped into the host's
//! ordinary local game port, so the rules and messages are the same as for a
//! local game.

use crate::net::{encode, ToPlayer};
use iroh::endpoint::{presets, Builder, Connection, RecvStream, SendStream};
use iroh::{Endpoint, PublicKey, SecretKey};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// The game's first name lives on here and in `Code::key`, where players never
/// see it. Changing either would stop older copies from joining.
const PROTOCOL: &[u8] = b"who-am-i/3";
/// Shorter than the 15 seconds a player waits before giving up on a host.
const CONNECT_LIMIT: Duration = Duration::from_secs(12);
const GOODBYE_LIMIT: Duration = Duration::from_millis(1500);

/// Letters and digits that can't be mistaken for one another: no O, 0, I or 1.
const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
pub const CODE_LENGTH: usize = 6;

/// A lobby code, such as K7M4QX.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code(String);

impl Code {
    /// A fresh one for each game.
    pub fn new() -> Self {
        Self(random_letters(CODE_LENGTH))
    }

    /// Reads a typed code, in any case and with any spaces or dashes.
    pub fn parse(text: &str) -> Option<Self> {
        read_letters(text, CODE_LENGTH).map(Self)
    }

    pub fn text(&self) -> &str {
        &self.0
    }

    fn key(&self) -> SecretKey {
        key_from(&self.0, b"who-am-i lobby")
    }
}

pub(crate) fn random_letters(length: usize) -> String {
    // The key generator is a convenient source of secure random bytes.
    let random = SecretKey::generate().to_bytes();
    random[..length].iter().map(|b| LETTERS[usize::from(b % 32)] as char).collect()
}

pub(crate) fn read_letters(text: &str, length: usize) -> Option<String> {
    let clean: String =
        text.chars().filter(|c| !c.is_whitespace() && *c != '-').map(|c| c.to_ascii_uppercase()).collect();
    let valid = clean.len() == length && clean.bytes().all(|b| LETTERS.contains(&b));
    valid.then_some(clean)
}

/// Turns a code into a key. Slow on purpose, so nobody can quickly try every
/// code to find people.
pub(crate) fn key_from(code: &str, purpose: &[u8]) -> SecretKey {
    let mut key = [0; 32];
    argon2::Argon2::default().hash_password_into(code.as_bytes(), purpose, &mut key).expect("the settings are valid");
    SecretKey::from_bytes(&key)
}

impl Default for Code {
    fn default() -> Self {
        Self::new()
    }
}

async fn key_for(code: Code) -> SecretKey {
    tokio::task::spawn_blocking(move || code.key()).await.expect("making a key can't fail")
}

/// How to reach the internet. Tests swap in a private network.
pub type Network = Arc<dyn Fn() -> Builder + Send + Sync>;

pub fn public_network() -> Network {
    Arc::new(|| Endpoint::builder(presets::N0))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Connecting,
    /// Friends can join.
    Ready,
    Failed(String),
}

/// Background work that says goodbye properly when dropped.
pub(crate) struct Worker {
    runtime: Option<Runtime>,
    stop: Arc<Notify>,
    task: Option<JoinHandle<()>>,
}

impl Worker {
    pub(crate) fn start<F: std::future::Future<Output = ()> + Send + 'static>(
        work: impl FnOnce(Arc<Notify>) -> F,
    ) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let stop = Arc::new(Notify::new());
        let task = Some(runtime.spawn(work(stop.clone())));
        Ok(Self { runtime: Some(runtime), stop, task })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.notify_one();
        if let (Some(runtime), Some(task)) = (self.runtime.take(), self.task.take()) {
            // Without this pause the other side would wait to notice we left.
            let _ = runtime.block_on(async { timeout(GOODBYE_LIMIT, task).await });
            runtime.shutdown_background();
        }
    }
}

// ---------------------------------------------------------------- Host side

/// Makes the game on `port` reachable by lobby code until dropped.
pub struct Invite {
    code: Code,
    status: Arc<Mutex<Status>>,
    _worker: Worker,
}

impl Invite {
    pub fn open(port: u16, network: Network, wake: impl Fn() + Send + Sync + 'static) -> io::Result<Self> {
        let code = Code::new();
        let own_code = code.clone();
        let status = Arc::new(Mutex::new(Status::Connecting));
        let shared = status.clone();
        let worker = Worker::start(move |stop| async move {
            let set = |new: Status| {
                *shared.lock().unwrap() = new;
                wake();
            };
            let endpoint = match network().secret_key(key_for(own_code).await).alpns(vec![PROTOCOL.to_vec()]).bind().await {
                Ok(endpoint) => endpoint,
                Err(e) => return set(Status::Failed(format!("Internet play could not start: {e}"))),
            };
            tokio::select! {
                _ = stop.notified() => {}
                _ = welcome_players(&endpoint, port) => {}
                _ = async {
                    if timeout(Duration::from_secs(20), endpoint.online()).await.is_err() {
                        set(Status::Failed("Can't reach the internet. Still trying.".into()));
                        endpoint.online().await;
                    }
                    set(Status::Ready);
                    std::future::pending::<()>().await
                } => {}
            }
            // Lets "the host closed the game" reach everyone first.
            tokio::time::sleep(Duration::from_millis(300)).await;
            endpoint.close().await;
        })?;
        Ok(Self { code, status, _worker: worker })
    }

    pub fn code(&self) -> &Code {
        &self.code
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
}

async fn welcome_players(endpoint: &Endpoint, port: u16) {
    while let Some(incoming) = endpoint.accept().await {
        tokio::spawn(async move {
            let Ok(connection) = incoming.await else { return };
            // The player speaks first, so the stream arrives with their hello.
            let Ok(Ok((send, recv))) = timeout(CONNECT_LIMIT, connection.accept_bi()).await else { return };
            let Ok(game) = TcpStream::connect(("127.0.0.1", port)).await else { return };
            pipe(game, send, recv).await;
            // Let the last message, such as a refusal, arrive before closing.
            let _ = timeout(GOODBYE_LIMIT, connection.closed()).await;
        });
    }
}

// -------------------------------------------------------------- Player side

/// Carries one player's connection to a host. The game connects to `port` on
/// this computer, and the bytes come out at the host.
pub struct Tunnel {
    pub port: u16,
    _worker: Worker,
}

impl Tunnel {
    pub fn open(code: Code, network: Network) -> io::Result<Self> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let worker = Worker::start(move |stop| async move {
            let Ok(listener) = TcpListener::from_std(listener) else { return };
            let Ok((mut game, _)) = listener.accept().await else { return };
            drop(listener);
            let endpoint = match network().bind().await {
                Ok(endpoint) => endpoint,
                Err(e) => return refuse(&mut game, &format!("Could not start an internet connection: {e}")).await,
            };
            tokio::select! {
                _ = stop.notified() => {}
                _ = async {
                    match timeout(CONNECT_LIMIT, reach_host(&endpoint, code)).await {
                        Ok((connection, send, recv)) => {
                            pipe(game, send, recv).await;
                            connection.close(0u32.into(), b"bye");
                        }
                        _ => {
                            let why = "Could not find that game. Check the lobby code, that the host still has the game open, and that you are online.";
                            refuse(&mut game, why).await;
                        }
                    }
                } => {}
            }
            endpoint.close().await;
        })?;
        Ok(Self { port, _worker: worker })
    }
}

type Failure = Box<dyn std::error::Error + Send + Sync>;

/// Keeps trying until it gets through, since a brand new game can take a few
/// seconds to become findable.
async fn reach_host(endpoint: &Endpoint, code: Code) -> (Connection, SendStream, RecvStream) {
    let host = key_for(code).await.public();
    loop {
        if let Ok(reached) = try_host(endpoint, host).await {
            return reached;
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
}

async fn try_host(endpoint: &Endpoint, host: PublicKey) -> Result<(Connection, SendStream, RecvStream), Failure> {
    let connection = endpoint.connect(host, PROTOCOL).await?;
    let (send, recv) = connection.open_bi().await?;
    Ok((connection, send, recv))
}

/// Shows the player a reason, the same way a host would.
async fn refuse(game: &mut TcpStream, reason: &str) {
    let _ = game.write_all(encode(&ToPlayer::Refused(reason.into())).as_bytes()).await;
    let _ = game.shutdown().await;
}

/// Copies both ways until both directions have finished.
async fn pipe(game: TcpStream, mut send: SendStream, mut recv: RecvStream) {
    let _ = game.set_nodelay(true);
    let (mut from_game, mut to_game) = game.into_split();
    tokio::join!(
        async {
            let _ = tokio::io::copy(&mut from_game, &mut send).await;
            let _ = send.finish();
        },
        async {
            let _ = tokio::io::copy(&mut recv, &mut to_game).await;
            let _ = to_game.shutdown().await;
        }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_short_and_easy_to_type() {
        for _ in 0..200 {
            let code = Code::new();
            assert_eq!(code.text().len(), 6);
            assert!(!code.text().contains(['O', '0', 'I', '1']));
            assert_eq!(Code::parse(&format!(" {} ", code.text().to_lowercase())), Some(code));
        }
        for text in ["192.168.1.20", "K7M4Q", "K7M4QXX", "K7M4Q1", ""] {
            assert_eq!(Code::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_code_always_leads_to_the_same_host() {
        let code = Code::parse("K7M4QX").unwrap();
        assert_eq!(code.key().public(), code.key().public());
        assert_ne!(code.key().public(), Code::parse("K7M4QY").unwrap().key().public());
    }
}
