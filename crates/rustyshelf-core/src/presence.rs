// Ported from RustyShelf's main/presence.js.
//! Discord Rich Presence: while a game runs, Discord shows "Playing <title>" with the shelf's name, and clears it
//! when the game closes. Talks to Discord's own app over its local socket; nothing is sent anywhere else. Shown under
//! RustyShelf's own Discord application unless Settings gives another id; off unless it's switched on. If Discord
//! isn't running it says nothing and tries again later.

use std::io::{Read, Write};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

use serde_json::{json, Value};

use crate::js;

/// RustyShelf's Discord application: its name and icon are what Discord shows above the game. An application id is
/// public, not a secret; Settings → Playing can give another.
pub const APP_ID: &str = "1504146858996535486";

const HANDSHAKE: i32 = 0;
const FRAME: i32 = 1;

/// Where Discord's socket can be: ten pipes on Windows; elsewhere ten sockets in each runtime folder, and the
/// Flatpak's and the Snap's one folder further down.
pub fn socket_paths(var: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    if cfg!(windows) {
        return (0..10).map(|n| format!(r"\\.\pipe\discord-ipc-{n}")).collect();
    }
    let mut dirs: Vec<String> = Vec::new();
    for d in [var("XDG_RUNTIME_DIR"), var("TMPDIR"), Some("/tmp".to_string())].into_iter().flatten().filter(|d| !d.is_empty()) {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    let mut list: Vec<String> = dirs.iter().flat_map(|d| (0..10).map(move |n| js::join(&[d, &format!("discord-ipc-{n}")]))).collect();
    for d in &dirs {
        list.push(js::join(&[d, "app", "com.discordapp.Discord", "discord-ipc-0"]));
        list.push(js::join(&[d, "snap.discord", "discord-ipc-0"]));
    }
    list
}

/// A message as Discord's socket takes it: the kind and the length (little-endian), then JSON.
pub fn frame(op: i32, obj: &Value) -> Vec<u8> {
    let body = obj.to_string().into_bytes();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend(op.to_le_bytes());
    out.extend((body.len() as i32).to_le_bytes());
    out.extend(body);
    out
}

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

fn open(path: &str) -> Option<Box<dyn Pipe>> {
    #[cfg(unix)]
    {
        let s = std::os::unix::net::UnixStream::connect(path).ok()?;
        // a Discord that stops answering mustn't hold the next game's message back for good
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        Some(Box::new(s))
    }
    #[cfg(not(unix))]
    {
        Some(Box::new(std::fs::OpenOptions::new().read(true).write(true).open(path).ok()?))
    }
}

fn read_frame(pipe: &mut dyn Pipe) -> Option<Value> {
    let mut head = [0u8; 8];
    pipe.read_exact(&mut head).ok()?;
    let len = i32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    let mut body = vec![0u8; usize::try_from(len).ok().filter(|l| *l <= 1 << 20)?];
    pipe.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

enum Msg {
    Configure { enabled: bool, app_id: String },
    Game { title: String, shelf: String, cover: String, console: String },
    /// the shelf being looked through, while no game runs
    Browse { shelf: String, console: String },
    Clear,
}

struct Worker {
    paths: Vec<String>,
    /// covers asked for this session: whether Discord can fetch each
    covers: std::collections::HashMap<String, bool>,
    on: bool,
    id: String,
    pipe: Option<Box<dyn Pipe>>,
    /// what Discord should show; None: nothing
    want: Option<Value>,
    /// what it shows while no game runs: the shelf being looked through
    browsing: Option<Value>,
    /// a game is running
    playing: bool,
    /// when RustyShelf started, the time shown while browsing
    opened: u64,
    retries: u32,
    retry: Option<Duration>,
}

impl Worker {
    fn connect(&mut self) {
        if self.pipe.is_some() || !self.on || self.id.is_empty() {
            return;
        }
        for p in &self.paths {
            let Some(mut pipe) = open(p) else { continue };
            if pipe.write_all(&frame(HANDSHAKE, &json!({ "v": 1, "client_id": self.id }))).is_err() {
                continue;
            }
            let ready = (0..8).map_while(|_| read_frame(pipe.as_mut())).any(|m| m["evt"] == "READY");
            if ready {
                self.pipe = Some(pipe);
                self.retries = 0;
                self.retry = None;
                self.flush();
                return;
            }
        }
        // Discord isn't running: a quiet retry, longer each time
        self.retries += 1;
        self.retry = Some(Duration::from_millis(u64::from(self.retries.min(12)) * 5000));
    }

    fn flush(&mut self) {
        let Some(pipe) = self.pipe.as_mut() else { return };
        let nonce = crate::now_ms().to_string();
        let msg = json!({ "cmd": "SET_ACTIVITY", "args": { "pid": std::process::id(), "activity": self.want }, "nonce": nonce });
        // its answer is read so the socket never fills
        if pipe.write_all(&frame(FRAME, &msg)).is_err() || read_frame(pipe.as_mut()).is_none() {
            self.pipe = None;
            self.retries += 1;
            self.retry = Some(Duration::from_millis(5000));
        }
    }

    /// `cover`, if its address still gives a picture (a link that broke since: none, and RustyShelf's icon shows).
    fn reachable(&mut self, cover: String) -> String {
        let ok = *self.covers.entry(cover.clone()).or_insert_with(|| {
            crate::net::get(&cover, Duration::from_secs(8), 32 << 20, crate::net::agent()).is_ok_and(|(status, b)| status == 200 && crate::steamart::is_image(&b))
        });
        if ok { cover } else { String::new() }
    }

    /// Has Discord show `want`, connecting first when it isn't yet.
    fn show(&mut self, want: Option<Value>) {
        self.want = want;
        if self.pipe.is_some() {
            self.flush();
        } else if self.want.is_some() {
            self.connect();
        }
    }

    fn take(&mut self, msg: Msg) {
        match msg {
            Msg::Configure { enabled, app_id } => {
                let id = client_id(&app_id);
                if id != self.id {
                    self.pipe = None;
                }
                self.on = enabled && !id.is_empty();
                self.id = id;
                if !self.on {
                    self.retry = None;
                    self.pipe = None;
                    self.want = None;
                } else {
                    if self.want.is_none() && !self.playing {
                        self.want = self.browsing.clone();
                    }
                    if self.want.is_some() {
                        self.connect();
                    }
                }
            }
            Msg::Game { title, shelf, cover, console } if self.on => {
                let start = crate::now_ms() / 1000;
                let cover = if cover.is_empty() { cover } else { self.reachable(cover) };
                self.playing = true;
                self.show(Some(activity(&title, &shelf, &cover, &console, start)));
            }
            Msg::Browse { shelf, console } => {
                self.browsing = Some(browsing(&shelf, &console, self.opened));
                if self.on && !self.playing {
                    self.show(self.browsing.clone());
                }
            }
            Msg::Clear if self.on => {
                self.playing = false;
                self.show(self.browsing.clone());
            }
            Msg::Game { .. } | Msg::Clear => self.playing = false,
        }
    }
}

/// The application id to show under: the one given (its digits), else RustyShelf's.
fn client_id(given: &str) -> String {
    let id: String = given.chars().filter(char::is_ascii_digit).take(25).collect();
    if id.is_empty() { APP_ID.to_string() } else { id }
}

/// Where Discord fetches the pictures from: RustyShelf's repository.
const RAW: &str = "https://raw.githubusercontent.com/zearkreast/rustyshelf/rustyshelf/crates/rustyshelf/assets";
/// RustyShelf's icon, the large picture.
const ICON: &str = "https://raw.githubusercontent.com/zearkreast/rustyshelf/rustyshelf/crates/rustyshelf/assets/app-icon.png";
/// The consoles with a badge in assets/discord (scripts/discord-badges.py draws them from data/looks.json).
const BADGES: &[&str] = &[
    "gc", "wii", "wiiu", "sw", "sw2", "ps4", "ps5", "ps3", "ps2", "x360", "xboxone", "psp", "n3ds", "pc", "custom", "ports", "xsx", "xone", "nes", "fds", "snes", "n64", "gb", "gbc", "gba", "nds", "psx",
    "dreamcast", "saturn", "megadrive", "mastersystem", "gamegear", "pcengine", "neogeo", "arcade", "segacd", "sega32x", "atari2600", "atarilynx", "wonderswan", "dos", "ngp", "ngpc", "gamecom", "psvita", "xbox",
];

fn badge(console: &str) -> Option<String> {
    BADGES.contains(&console).then(|| format!("{RAW}/discord/{console}.png"))
}

/// What Discord shows: the game's cover (`cover`, the address the shelf's cover came from), else RustyShelf's icon,
/// with the console's badge on its corner; beside it the game's title (also on the line under your name in the member
/// list), where it runs (`shelf`: the console and its emulator, or the store) and the time it began.
fn activity(title: &str, shelf: &str, cover: &str, console: &str, start: u64) -> Value {
    let title = if title.is_empty() { "a game" } else { js::slice(title, 120) };
    let shelf = if shelf.is_empty() { "RustyShelf" } else { js::slice(shelf, 120) };
    let good = cover.starts_with("https://") && !cover.contains(char::is_whitespace) && cover.encode_utf16().count() <= 256;
    let (large, large_text) = if good { (cover, title) } else { (ICON, "RustyShelf") };
    let assets = match badge(console) {
        Some(b) => json!({ "large_image": large, "large_text": large_text, "small_image": b, "small_text": shelf }),
        None => json!({ "large_image": large, "large_text": large_text }),
    };
    json!({
        "type": 0,
        "status_display_type": 2,
        "details": title,
        "state": shelf,
        "timestamps": { "start": start },
        "assets": assets,
        "instance": false,
    })
}

/// What Discord shows while no game runs: RustyShelf's icon with the shelf's badge, "Browsing the shelf", the shelf,
/// and how long RustyShelf has been open. The member list says RustyShelf.
fn browsing(shelf: &str, console: &str, opened: u64) -> Value {
    let shelf = if shelf.is_empty() { "RustyShelf" } else { js::slice(shelf, 120) };
    let assets = match badge(console) {
        Some(b) => json!({ "large_image": ICON, "large_text": "RustyShelf", "small_image": b, "small_text": shelf }),
        None => json!({ "large_image": ICON, "large_text": "RustyShelf" }),
    };
    json!({ "type": 0, "status_display_type": 0, "details": "Browsing the shelf", "state": shelf, "timestamps": { "start": opened }, "assets": assets, "instance": false })
}

/// What's shown on Discord, kept on a thread of its own: the socket never makes a frame wait.
pub struct Presence(Sender<Msg>);

impl Presence {
    pub fn start(var: &dyn Fn(&str) -> Option<String>) -> Presence {
        Presence::at(socket_paths(var))
    }

    /// With the sockets to try.
    pub fn at(paths: Vec<String>) -> Presence {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut w = Worker { paths, covers: std::collections::HashMap::new(), browsing: None, playing: false, opened: crate::now_ms() / 1000, on: false, id: String::new(), pipe: None, want: None, retries: 0, retry: None };
            loop {
                let msg = match w.retry {
                    Some(wait) => rx.recv_timeout(wait),
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match msg {
                    Ok(m) => w.take(m),
                    Err(RecvTimeoutError::Timeout) => {
                        w.retry = None;
                        w.connect();
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Presence(tx)
    }

    /// The settings' switch and application id; called at the start and whenever they change.
    pub fn configure(&self, enabled: bool, app_id: &str) {
        let _ = self.0.send(Msg::Configure { enabled, app_id: app_id.to_string() });
    }

    /// A game started: "Playing <title>" with where it runs, the time it began, its cover (an https address) and
    /// `console`'s badge (a look's id from data/looks.json: "ps2", "pc").
    pub fn set_game(&self, title: &str, shelf: &str, cover: Option<&str>, console: &str) {
        let _ = self.0.send(Msg::Game { title: title.to_string(), shelf: shelf.to_string(), cover: cover.unwrap_or("").to_string(), console: console.to_string() });
    }

    /// The shelf being looked through while no game runs (its name, and its look's id for the badge); shown until a
    /// game starts, and again once it ends.
    pub fn browse(&self, shelf: &str, console: &str) {
        let _ = self.0.send(Msg::Browse { shelf: shelf.to_string(), console: console.to_string() });
    }

    /// The game closed: the shelf being looked through again, or nothing.
    pub fn clear(&self) {
        let _ = self.0.send(Msg::Clear);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_paths() {
        assert_eq!(frame(1, &json!({ "a": 1 })), [&[1, 0, 0, 0, 7, 0, 0, 0][..], b"{\"a\":1}"].concat());
        if cfg!(unix) {
            let var = |k: &str| (k == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".to_string());
            let p = socket_paths(&var);
            assert_eq!(p.len(), 24);
            assert_eq!((p[0].as_str(), p[19].as_str()), ("/run/user/1000/discord-ipc-0", "/tmp/discord-ipc-9"));
            assert_eq!(p[20], "/run/user/1000/app/com.discordapp.Discord/discord-ipc-0");
            assert_eq!(p[23], "/tmp/snap.discord/discord-ipc-0");
        }
    }

    #[test]
    fn rustyshelf_s_own_application_unless_another_is_given() {
        assert_eq!(client_id(""), APP_ID);
        assert_eq!(client_id("  "), APP_ID);
        assert_eq!(client_id("id 12345"), "12345");
    }

    #[test]
    fn rustyshelf_s_icon_with_the_console_s_badge() {
        let a = activity("Okami", "PlayStation 2 · PCSX2", "", "ps2", 1);
        assert_eq!((a["details"].as_str(), a["state"].as_str(), a["status_display_type"].as_u64()), (Some("Okami"), Some("PlayStation 2 · PCSX2"), Some(2)));
        assert_eq!((a["assets"]["large_image"].as_str(), a["assets"]["small_image"].as_str()), (Some(ICON), Some(format!("{RAW}/discord/ps2.png").as_str())));
        let covered = activity("Okami", "PlayStation 2 · PCSX2", "https://images.example/okami.png", "ps2", 1);
        assert_eq!((covered["assets"]["large_image"].as_str(), covered["assets"]["large_text"].as_str()), (Some("https://images.example/okami.png"), Some("Okami")));
        assert_eq!(activity("Okami", "", "C:/covers/okami.png", "ps2", 1)["assets"]["large_image"].as_str(), Some(ICON), "only an internet address");
        let unknown = activity("Okami", "", "", "nope", 1);
        assert_eq!((unknown["assets"]["large_image"].as_str(), unknown["assets"]["small_image"].as_str(), unknown["state"].as_str()), (Some(ICON), None, Some("RustyShelf")));
    }

    #[test]
    fn browsing_says_the_shelf_and_rustyshelf() {
        let b = browsing("PlayStation 2", "ps2", 1_800_000_000);
        assert_eq!((b["details"].as_str(), b["state"].as_str(), b["status_display_type"].as_u64()), (Some("Browsing the shelf"), Some("PlayStation 2"), Some(0)));
        assert_eq!((b["assets"]["large_image"].as_str(), b["timestamps"]["start"].as_u64()), (Some(ICON), Some(1_800_000_000)));
        assert_eq!(browsing("Home", "home", 1)["assets"]["small_image"], Value::Null);
    }

    #[test]
    fn every_badge_is_drawn() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../rustyshelf/assets/discord");
        for b in BADGES {
            assert!(dir.join(format!("{b}.png")).is_file(), "{b}.png");
        }
    }

    #[cfg(unix)]
    #[test]
    fn tells_discord_what_is_played() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("discord-ipc-0");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let p = Presence::at(vec![tmp.path().join("nothing").to_string_lossy().into_owned(), path.to_string_lossy().into_owned()]);
        // off: nothing is said
        p.set_game("Zeta Run", "GameCube", None, "gc");
        p.configure(true, "id 12345");
        p.set_game("Zeta Run", "GameCube · Dolphin", None, "gc");
        p.clear();
        let (mut s, _) = listener.accept().unwrap();
        let hello = read_frame(&mut s).unwrap();
        assert_eq!(hello, json!({ "v": 1, "client_id": "12345" }));
        s.write_all(&frame(FRAME, &json!({ "evt": "READY" }))).unwrap();
        let set = read_frame(&mut s).unwrap();
        assert_eq!(set["cmd"], "SET_ACTIVITY");
        assert_eq!(set["args"]["pid"], std::process::id());
        let a = &set["args"]["activity"];
        assert_eq!((a["details"].as_str(), a["state"].as_str(), a["instance"].as_bool()), (Some("Zeta Run"), Some("GameCube · Dolphin"), Some(false)));
        assert_eq!((a["assets"]["large_image"].as_str(), a["assets"]["small_image"].as_str()), (Some(ICON), Some(format!("{RAW}/discord/gc.png").as_str())));
        assert!(a["timestamps"]["start"].as_u64().unwrap() > 1_700_000_000);
        s.write_all(&frame(FRAME, &json!({ "evt": null }))).unwrap();
        let cleared = read_frame(&mut s).unwrap();
        assert_eq!(cleared["args"]["activity"], Value::Null);
        s.write_all(&frame(FRAME, &json!({ "evt": null }))).unwrap();
    }
}
