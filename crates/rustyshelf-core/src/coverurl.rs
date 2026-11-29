//! Where a picture on disk was downloaded from, so Discord can show the very cover the shelf shows (Discord fetches a
//! picture by its https address; it can't see the computer's files): `data/cover-urls.json`, each file's path to its
//! address, noted as the box art check, the Steam art and the PC covers download. A PC cover with its address in the
//! `.from` file beside it needs no entry. `fill_missing` finds the addresses of the covers downloaded before the
//! addresses were noted, once.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::library::{Library, ShelfKind};
use crate::scanner::Source;

/// The addresses as read, whether they changed since written, and when they were last written.
struct Book {
    urls: Map<String, Value>,
    filled: bool,
    dirty: bool,
    written: Option<Instant>,
}

static BOOK: LazyLock<Mutex<Option<Book>>> = LazyLock::new(|| Mutex::new(None));
/// a burst of downloads writes the file at most this often; `flush` writes the rest
const EVERY: Duration = Duration::from_secs(3);
/// a download this big isn't a cover
const MOST: usize = 32 << 20;

fn file() -> PathBuf {
    crate::paths::data_dir(&crate::paths::app_root()).join("cover-urls.json")
}

fn key(f: &Path) -> String {
    f.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn with<T>(f: impl FnOnce(&mut Book) -> T) -> T {
    let mut book = BOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let b = book.get_or_insert_with(|| {
        let v = crate::files::read_json(&file()).unwrap_or(Value::Null);
        Book { urls: v["urls"].as_object().cloned().unwrap_or_default(), filled: v["filled"] == true, dirty: false, written: None }
    });
    f(b)
}

fn write(b: &mut Book) {
    if crate::files::write_atomic(&file(), json!({ "v": 1, "filled": b.filled, "urls": b.urls }).to_string()).is_ok() {
        b.dirty = false;
        b.written = Some(Instant::now());
    }
}

/// Notes that `picture` was downloaded from `url`.
pub fn record(picture: &Path, url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    with(|b| {
        b.urls.insert(key(picture), json!(url));
        b.dirty = true;
        if b.written.is_none_or(|t| t.elapsed() >= EVERY) {
            write(b);
        }
    });
}

/// Writes the addresses noted since the file was last written.
pub fn flush() {
    with(|b| {
        if b.dirty {
            write(b);
        }
    });
}

/// The address `picture` was downloaded from: as noted, or in the `.from` file beside it.
pub fn url_of(picture: &Path) -> Option<String> {
    let noted = with(|b| b.urls.get(&key(picture)).and_then(Value::as_str).map(String::from));
    noted.or_else(|| {
        let from = std::fs::read_to_string(picture.with_extension("from")).ok()?;
        let from = from.trim();
        from.starts_with("https://").then(|| from.to_string())
    })
}

/// The first of `urls` whose picture is `picture`, byte for byte.
fn same_as(picture: &Path, urls: &[String]) -> Option<String> {
    let have = std::fs::read(picture).ok()?;
    urls.iter()
        .find(|u| crate::net::get(u, Duration::from_secs(30), MOST, crate::net::agent()).is_ok_and(|(status, b)| status == 200 && b == have))
        .cloned()
}

/// Finds, once, the addresses of the covers downloaded before addresses were noted: a Steam game's from Steam's
/// pictures of it, a console game's from the sources the box art check asks. Each candidate is downloaded and kept
/// only when it's the picture on disk byte for byte, so nothing on the shelf changes. A cover of your own has no
/// address and is skipped. Returns how many were found.
pub fn fill_missing(lib: &Library) -> usize {
    if with(|b| b.filled) || !crate::net::online() {
        return 0;
    }
    let cache_dir = crate::paths::data_dir(&lib.app_root).join("boxart-cache");
    let mut found = 0;
    let mut consoles: HashMap<String, Vec<(crate::scanner::Game, PathBuf)>> = HashMap::new();
    for shelf in &lib.shelves {
        for g in &shelf.games {
            let Some(front) = g.art.front.clone() else { continue };
            if url_of(&front).is_some() {
                continue;
            }
            match (&g.source, &shelf.kind) {
                (Source::Steam { appid, .. }, _) => {
                    let urls = [crate::steamart::asset(appid, "library_600x900_2x.jpg"), crate::steamart::asset(appid, "library_600x900.jpg")].concat();
                    if let Some(u) = same_as(&front, &urls) {
                        record(&front, &u);
                        found += 1;
                    }
                }
                (_, ShelfKind::Console { console, .. }) if crate::provenance::origin_of(&front) != Some("own") => consoles.entry(console.id.clone()).or_default().push((g.clone(), front)),
                _ => {}
            }
        }
    }
    for (console, games) in consoles {
        for (front, url) in crate::boxart::front_sources(&cache_dir, &console, &games, &|f, urls| same_as(f, urls)) {
            record(&front, &url);
            found += 1;
        }
    }
    with(|b| {
        b.filled = true;
        write(b);
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pc_cover_s_address_is_the_one_beside_it() {
        let tmp = tempfile::tempdir().unwrap();
        let cover = tmp.path().join("port-zeta.png");
        std::fs::write(&cover, b"png").unwrap();
        assert_eq!(url_of(&cover), None);
        std::fs::write(tmp.path().join("port-zeta.from"), "https://cdn2.steamgriddb.com/grid/zeta.png\n").unwrap();
        assert_eq!(url_of(&cover).as_deref(), Some("https://cdn2.steamgriddb.com/grid/zeta.png"));
        std::fs::write(tmp.path().join("port-zeta.from"), "C:/Users/me/zeta.png").unwrap();
        assert_eq!(url_of(&cover), None, "only an internet address");
    }

    #[test]
    fn paths_are_the_same_key_however_written() {
        assert_eq!(key(Path::new(r"C:\Games\Covers\Okami.JPG")), key(Path::new("c:/games/covers/okami.jpg")));
    }
}
