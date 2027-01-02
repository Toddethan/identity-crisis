//! The player's Discord picture.
//!
//! Discord's desktop app tells programs on the same computer who is signed in.
//! There's no password or login, and nothing here can read messages or change
//! the account. The picture is then downloaded, shrunk, and passed to other
//! players by the host, so they never learn anyone's Discord account.

use crate::pictures;
use serde::Deserialize;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

/// Identifies this game to Discord. Not a secret. It's the Application ID from
/// https://discord.com/developers/applications
const APP_ID: &str = "1588837667452358739";
const PICTURES: &str = "https://cdn.discordapp.com";
/// How long Discord gets to answer.
const PATIENCE: Duration = Duration::from_secs(8);
/// How long to wait before trying again, such as when Discord isn't open.
const RETRY: Duration = Duration::from_secs(10);
const LARGEST_FRAME: u32 = 64 << 10;
const LARGEST_PICTURE: u64 = 4 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Off,
    Looking,
    /// Their name on Discord, and their picture ready to send.
    Ready { name: String, picture: String },
    /// Still trying, and why it hasn't worked yet.
    Waiting(String),
}

/// Keeps the picture, and whether the player wants it shown.
pub struct Discord {
    app: String,
    state: Arc<Mutex<State>>,
    /// Goes up with each switch on or off, which ends the older search.
    turn: Arc<AtomicU64>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Discord {
    /// Starts looking right away if it was on last time.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let app = std::env::var("IDENTITY_CRISIS_DISCORD_APP").unwrap_or_else(|_| APP_ID.to_string());
        let discord = Self { app, state: Arc::new(Mutex::new(State::Off)), turn: Arc::default(), wake: Arc::new(wake) };
        let on = choice_file().and_then(|file| std::fs::read_to_string(file).ok()).is_some_and(|text| text.trim() == "on");
        if on && discord.available() {
            discord.search();
        }
        discord
    }

    /// False in copies built without an Application ID.
    pub fn available(&self) -> bool {
        !self.app.is_empty()
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    pub fn picture(&self) -> Option<String> {
        match &*self.state.lock().unwrap() {
            State::Ready { picture, .. } => Some(picture.clone()),
            _ => None,
        }
    }

    /// Turns it on or off, and remembers that for next time.
    pub fn set(&self, on: bool) {
        if let Some(file) = choice_file() {
            let _ = file.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(file, if on { "on" } else { "off" });
        }
        if on {
            self.search();
        } else {
            self.turn.fetch_add(1, Ordering::Relaxed);
            *self.state.lock().unwrap() = State::Off;
        }
    }

    /// Gets the picture again, in case it has changed.
    pub fn search(&self) {
        let mine = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        *self.state.lock().unwrap() = State::Looking;
        let (app, state, turn, wake) = (self.app.clone(), self.state.clone(), self.turn.clone(), self.wake.clone());
        thread::spawn(move || loop {
            let found = ask(&app).and_then(|user| Ok((user.shown_name(), user.picture(PICTURES)?)));
            let done = found.is_ok();
            {
                let mut state = state.lock().unwrap();
                if turn.load(Ordering::Relaxed) != mine {
                    return;
                }
                *state = match found {
                    Ok((name, picture)) => State::Ready { name, picture },
                    Err(why) => State::Waiting(why),
                };
            }
            wake();
            if done {
                return;
            }
            thread::sleep(RETRY);
            if turn.load(Ordering::Relaxed) != mine {
                return;
            }
        });
    }
}

fn choice_file() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    let base = base.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("identity-crisis").join("discord.txt"))
}

#[derive(Clone, Debug, Deserialize)]
struct User {
    id: String,
    username: String,
    #[serde(default)]
    global_name: Option<String>,
    #[serde(default)]
    avatar: Option<String>,
}

impl User {
    fn shown_name(&self) -> String {
        self.global_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| self.username.clone())
    }

    /// Where their picture is, or the plain one Discord gives people without.
    fn address(&self, site: &str) -> Option<String> {
        let id: u64 = self.id.parse().ok()?;
        Some(match &self.avatar {
            Some(hash) if !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => {
                format!("{site}/avatars/{id}/{hash}.png?size=256")
            }
            _ => format!("{site}/embed/avatars/{}.png", (id >> 22) % 6),
        })
    }

    fn picture(&self, site: &str) -> Result<String, String> {
        const FAILED: &str = "Couldn't download your picture from Discord. Trying again.";
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .https_only(site.starts_with("https:"))
            .build()
            .into();
        let address = self.address(site).ok_or(FAILED)?;
        let bytes = agent
            .get(address)
            .call()
            .and_then(|mut r| r.body_mut().with_config().limit(LARGEST_PICTURE).read_to_vec())
            .map_err(|_| FAILED)?;
        pictures::encode_avatar(&bytes).ok_or_else(|| FAILED.to_string())
    }
}

/// Asks the Discord app who is signed in.
fn ask(app: &str) -> Result<User, String> {
    let (answer, inbox) = mpsc::channel();
    let app = app.to_string();
    // Reading from Discord can't time out by itself, so it gets its own thread.
    thread::spawn(move || {
        let result = open().ok_or_else(|| "Open the Discord app on this computer, and your picture will show up.".to_string()).and_then(
            |mut pipe| greet(&mut pipe, &app).map_err(|e| match e.kind() {
                io::ErrorKind::PermissionDenied => format!("Discord said no: {e}"),
                _ => "Discord didn't answer. Make sure you're signed in to it.".to_string(),
            }),
        );
        let _ = answer.send(result);
    });
    inbox.recv_timeout(PATIENCE).unwrap_or_else(|_| Err("Discord didn't answer. Make sure you're signed in to it.".into()))
}

/// Discord listens at the first of these names that was free when it started.
#[cfg(windows)]
fn open() -> Option<std::fs::File> {
    (0..10).find_map(|n| std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{n}")).ok())
}

#[cfg(not(windows))]
fn open() -> Option<std::os::unix::net::UnixStream> {
    let folder = ["XDG_RUNTIME_DIR", "TMPDIR"].iter().find_map(std::env::var_os).map_or_else(|| "/tmp".into(), PathBuf::from);
    (0..10).find_map(|n| std::os::unix::net::UnixStream::connect(folder.join(format!("discord-ipc-{n}"))).ok())
}

const HELLO: u32 = 0;
const MESSAGE: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;

/// Each message is a kind, a length and some JSON.
fn send(pipe: &mut impl Write, kind: u32, json: &[u8]) -> io::Result<()> {
    let mut frame = Vec::with_capacity(8 + json.len());
    frame.extend(kind.to_le_bytes());
    frame.extend((json.len() as u32).to_le_bytes());
    frame.extend(json);
    pipe.write_all(&frame)?;
    pipe.flush()
}

fn receive(pipe: &mut impl Read) -> io::Result<(u32, Vec<u8>)> {
    let mut head = [0; 8];
    pipe.read_exact(&mut head)?;
    let number = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    if number(4) > LARGEST_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut json = vec![0; number(4) as usize];
    pipe.read_exact(&mut json)?;
    Ok((number(0), json))
}

/// Says hello. Discord's reply says who is signed in.
fn greet(pipe: &mut (impl Read + Write), app: &str) -> io::Result<User> {
    #[derive(Deserialize)]
    struct Reply {
        #[serde(default)]
        evt: Option<String>,
        #[serde(default)]
        data: Option<Data>,
        #[serde(default)]
        message: Option<String>,
    }
    #[derive(Deserialize)]
    struct Data {
        #[serde(default)]
        user: Option<User>,
    }
    send(pipe, HELLO, serde_json::json!({ "v": 1, "client_id": app }).to_string().as_bytes())?;
    for _ in 0..20 {
        let (kind, json) = receive(pipe)?;
        if kind == PING {
            send(pipe, PONG, &json)?;
            continue;
        }
        let reply: Reply = serde_json::from_slice(&json)?;
        if kind == CLOSE {
            let why = reply.message.unwrap_or_else(|| "no reason given".into());
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, why));
        }
        if kind == MESSAGE && reply.evt.as_deref() == Some("READY") {
            return reply.data.and_then(|d| d.user).ok_or_else(|| io::ErrorKind::InvalidData.into());
        }
    }
    Err(io::ErrorKind::InvalidData.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Cursor};
    use std::net::TcpListener;

    /// Plays Discord's side from a script, and keeps what it was sent.
    struct Fake {
        says: Cursor<Vec<u8>>,
        heard: Vec<u8>,
    }

    impl Read for Fake {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.says.read(buffer)
        }
    }

    impl Write for Fake {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.heard.extend(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn fake(frames: &[(u32, &str)]) -> Fake {
        let mut says = Vec::new();
        for (kind, json) in frames {
            send(&mut says, *kind, json.as_bytes()).unwrap();
        }
        Fake { says: Cursor::new(says), heard: Vec::new() }
    }

    const READY: &str = r#"{"cmd":"DISPATCH","data":{"v":1,"config":{"cdn_host":"cdn.discordapp.com"},"user":{"id":"80351110224678912","username":"nelly","discriminator":"0","global_name":"Nelly","avatar":"a_8342729096ea3675442027381ff50dfe","bot":false}},"evt":"READY","nonce":null}"#;

    #[test]
    fn discord_says_who_is_signed_in() {
        let mut pipe = fake(&[(PING, "{}"), (MESSAGE, READY)]);
        let user = greet(&mut pipe, "123").unwrap();
        assert_eq!(user.shown_name(), "Nelly");
        assert_eq!(user.address("https://x").unwrap(), "https://x/avatars/80351110224678912/a_8342729096ea3675442027381ff50dfe.png?size=256");
        let mut heard = Cursor::new(pipe.heard);
        let (kind, json) = receive(&mut heard).unwrap();
        assert_eq!((kind, serde_json::from_slice::<serde_json::Value>(&json).unwrap()), (HELLO, serde_json::json!({"v": 1, "client_id": "123"})));
        assert_eq!(receive(&mut heard).unwrap(), (PONG, b"{}".to_vec()));
    }

    #[test]
    fn refusals_and_nonsense_are_errors() {
        let refused = greet(&mut fake(&[(CLOSE, r#"{"code":4000,"message":"Invalid Client ID"}"#)]), "1").unwrap_err();
        assert!(refused.to_string().contains("Invalid Client ID"));
        assert!(greet(&mut fake(&[(MESSAGE, "nonsense")]), "1").is_err());
        assert!(greet(&mut fake(&[]), "1").is_err());
        let huge = [MESSAGE.to_le_bytes(), u32::MAX.to_le_bytes()].concat();
        assert!(receive(&mut Cursor::new(huge)).is_err());
    }

    #[test]
    fn people_without_a_picture_get_the_plain_one() {
        let mut user = User { id: "80351110224678912".into(), username: "nelly".into(), global_name: None, avatar: None };
        assert_eq!(user.address("x").unwrap(), format!("x/embed/avatars/{}.png", (80351110224678912u64 >> 22) % 6));
        assert_eq!(user.shown_name(), "nelly");
        user.avatar = Some("../../elsewhere".into());
        assert!(user.address("x").unwrap().contains("embed"));
        user.id = "me".into();
        assert!(user.address("x").is_none());
    }

    #[test]
    fn the_picture_is_downloaded_and_shrunk() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(256, 256, image::Rgba([220, 30, 30, 255])).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let site = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let first = lines.next().unwrap().unwrap();
            while !lines.next().unwrap().unwrap().is_empty() {}
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", png.len()).unwrap();
            stream.write_all(&png).unwrap();
            first
        });
        let user = User { id: "5".into(), username: "n".into(), global_name: None, avatar: Some("abc".into()) };
        let got = pictures::decode_avatar(&user.picture(&site).unwrap()).unwrap();
        assert_eq!(server.join().unwrap(), "GET /avatars/5/abc.png?size=256 HTTP/1.1");
        assert_eq!((got.width(), got.height()), (pictures::AVATAR, pictures::AVATAR));
        assert!(got.get_pixel(50, 50)[0] > 180);
    }
}
