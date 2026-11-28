// Based on Boxshelf by sassiestrhihno (https://github.com/sassiestrhihno/boxshelf-source, GPL-3.0): ported from
// Boxshelf's main/logofind.js and the logo part of main/themes.js, as RustyShelf has them.
//! A console's logo: a hand-picked list of official logos on Wikimedia Commons (each checked by hand to be Public
//! domain or CC0, at Commons' own 960px PNG render), downloaded only when asked and kept a week in
//! `data/logo-find/<console>/`; the chosen one is put in `themes/<console>/logo.png` beside the app, where a logo of
//! the user's own goes too.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// where Commons hands out its files and renders; a render the first refuses is tried once on the second
const HOSTS: [&str; 2] = ["https://upload.wikimedia.org/wikipedia/commons/", "https://thumb.wikimedia.org/wikipedia/commons/"];
const WEEK_MS: u64 = 7 * 86_400_000;
const MOST_BYTES: usize = 6 * 1_048_576;
const LOGO_EXT: [&str; 4] = ["png", "svg", "webp", "jpg"];

/// (label, licence, path under /wikipedia/commons/)
type Logo = (&'static str, &'static str, &'static str);

/// per console, best first
const CON: &[(&str, &[Logo])] = &[
    ("gc", &[
        ("GameCube wordmark", "Public domain", "thumb/2/29/Nintendo_GameCube_Official_Logo.svg/960px-Nintendo_GameCube_Official_Logo.svg.png"),
        ("GameCube cube symbol", "CC0", "thumb/7/72/Nintendo_GameCube_symbol_logo.svg/960px-Nintendo_GameCube_symbol_logo.svg.png"),
    ]),
    ("wii", &[
        ("Wii logo", "Public domain", "thumb/b/bc/Wii.svg/960px-Wii.svg.png"),
    ]),
    ("wiiu", &[
        ("Wii U logo", "Public domain", "thumb/7/7e/WiiU.svg/960px-WiiU.svg.png"),
    ]),
    ("sw", &[
        ("Switch logo, wide", "Public domain", "a/a0/Nintendo_Switch_logo%2C_horizontal.png"),
        ("Switch logo, stacked", "Public domain", "thumb/5/5d/Nintendo_Switch_Logo.svg/960px-Nintendo_Switch_Logo.svg.png"),
        ("Switch logo, red", "Public domain", "thumb/f/f0/Nintendo_Switch_logo.svg/960px-Nintendo_Switch_logo.svg.png"),
    ]),
    ("n3ds", &[
        ("3DS logo", "Public domain", "thumb/8/89/Nintendo_3DS_logo.svg/960px-Nintendo_3DS_logo.svg.png"),
        ("3DS XL logo", "Public domain", "thumb/9/9e/Nintendo_3DS_XL_logo.svg/960px-Nintendo_3DS_XL_logo.svg.png"),
        ("New 3DS logo", "Public domain", "thumb/b/be/New_Nintendo_3DS_logo.svg/960px-New_Nintendo_3DS_logo.svg.png"),
    ]),
    ("ps2", &[
        ("PS2 logo", "Public domain", "thumb/7/76/PlayStation_2_logo.svg/960px-PlayStation_2_logo.svg.png"),
        ("PlayStation 2 wordmark", "Public domain", "thumb/8/8a/PlayStation_2_wordmark.svg/960px-PlayStation_2_wordmark.svg.png"),
    ]),
    ("ps3", &[
        ("PS3 logo", "Public domain", "thumb/0/05/PlayStation_3_logo_%282009%29.svg/960px-PlayStation_3_logo_%282009%29.svg.png"),
        ("PS3 logo, wide", "Public domain", "thumb/d/d9/PlayStation_3_Logo.svg/960px-PlayStation_3_Logo.svg.png"),
        ("PlayStation 3 launch wordmark", "Public domain", "thumb/a/a3/Logo_of_the_PlayStation_3_%282006%E2%80%932009%29.svg/960px-Logo_of_the_PlayStation_3_%282006%E2%80%932009%29.svg.png"),
    ]),
    ("ps4", &[
        ("PS4 logo with symbol", "Public domain", "thumb/8/87/PlayStation_4_logo_and_wordmark.svg/960px-PlayStation_4_logo_and_wordmark.svg.png"),
        ("PS4 logo", "Public domain", "thumb/c/c4/PlayStation_4_-_Logo.svg/960px-PlayStation_4_-_Logo.svg.png"),
    ]),
    ("psp", &[
        ("PSP logo", "Public domain", "thumb/0/0e/PSP_Logo.svg/960px-PSP_Logo.svg.png"),
    ]),
    ("x360", &[
        ("Xbox 360 logo", "Public domain", "thumb/1/1b/Xbox_360_logo.svg/960px-Xbox_360_logo.svg.png"),
        ("Xbox 360 logo with TM", "Public domain", "thumb/1/18/Xbox_360_wordmark.svg/960px-Xbox_360_wordmark.svg.png"),
        ("Xbox 360 logo, alternate", "Public domain", "thumb/8/85/X_Box_360_logo.svg/960px-X_Box_360_logo.svg.png"),
    ]),
];

/// The logos offered for a console, as (label, licence); empty for one without any.
pub fn offered(id: &str) -> Vec<(&'static str, &'static str)> {
    CON.iter().find(|c| c.0 == id).map(|c| c.1.iter().map(|l| (l.0, l.1)).collect()).unwrap_or_default()
}

fn dir(app_root: &Path, id: &str) -> Option<PathBuf> {
    (!id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then(|| app_root.join("themes").join(id))
}

/// The console's logo in `themes/<console>/`, whatever its kind.
pub fn logo_file(app_root: &Path, id: &str) -> Option<PathBuf> {
    let d = dir(app_root, id)?;
    LOGO_EXT.iter().map(|e| d.join(format!("logo.{e}"))).find(|f| f.is_file())
}

fn is_picture(b: &[u8]) -> bool {
    b.len() > 64 && (b.starts_with(&[0x89, b'P', b'N', b'G']) || b.starts_with(&[0xff, 0xd8]))
}

/// The `at`-th offered logo, downloaded (or the copy from the last week): its file.
pub fn fetch(data_dir: &Path, id: &str, at: usize) -> Result<PathBuf, String> {
    let item = CON.iter().find(|c| c.0 == id).and_then(|c| c.1.get(at)).ok_or("That logo is no longer offered.")?;
    let f = data_dir.join("logo-find").join(id).join(format!("cm-{id}-{at}.png"));
    let have = std::fs::metadata(&f).is_ok_and(|m| m.len() > 64);
    let now = crate::now_ms();
    if have && crate::files::mtime_ms(&f).is_some_and(|t| now.saturating_sub(t) < WEEK_MS) {
        return Ok(f);
    }
    let agent = format!("{} (personal emulator front end for TVs)", crate::net::agent());
    let hosts = if item.2.starts_with("thumb/") { &HOSTS[..] } else { &HOSTS[..1] };
    let mut last = String::from("Couldn't get that logo.");
    for host in hosts {
        match crate::net::get(&format!("{host}{}", item.2), Duration::from_secs(15), MOST_BYTES + 1, &agent) {
            Err(_) => last = "Couldn't reach Wikimedia Commons. Check the internet connection and try again.".into(),
            Ok((200, b)) if b.len() <= MOST_BYTES && is_picture(&b) => {
                if let Some(d) = f.parent() {
                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                crate::files::write_atomic(&f, b).map_err(|e| e.to_string())?;
                return Ok(f);
            }
            Ok((200, _)) => last = "That file isn't a picture.".into(),
            Ok((code, _)) => last = format!("Wikimedia Commons answered {code}"),
        }
    }
    // offline (or refused) a week later: the copy from last time still serves
    if have {
        return Ok(f);
    }
    Err(last)
}

/// Makes `picture` the console's logo, taking out a logo of another kind it had.
pub fn set(app_root: &Path, id: &str, picture: &Path) -> std::io::Result<PathBuf> {
    let d = dir(app_root, id).ok_or_else(|| std::io::Error::other("Unknown console."))?;
    let ext = picture.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).filter(|e| LOGO_EXT.contains(&e.as_str())).unwrap_or_else(|| "png".into());
    let to = d.join(format!("logo.{ext}"));
    std::fs::create_dir_all(&d)?;
    crate::files::copy_atomic(picture, &to)?;
    for e in LOGO_EXT.iter().filter(|e| **e != ext) {
        let _ = std::fs::remove_file(d.join(format!("logo.{e}")));
    }
    Ok(to)
}

/// Takes the console's logo away.
pub fn remove(app_root: &Path, id: &str) {
    if let Some(d) = dir(app_root, id) {
        for e in LOGO_EXT {
            let _ = std::fs::remove_file(d.join(format!("logo.{e}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_logo_is_set_found_and_taken_away() {
        let dir = tempfile::tempdir().unwrap();
        let (root, src) = (dir.path().join("app"), dir.path().join("mine.svg"));
        std::fs::write(&src, "<svg/>").unwrap();
        assert!(logo_file(&root, "ps2").is_none());
        set(&root, "ps2", &src).unwrap();
        std::fs::write(dir.path().join("a.png"), [0x89, b'P', b'N', b'G']).unwrap();
        set(&root, "ps2", &dir.path().join("a.png")).unwrap();
        assert_eq!(logo_file(&root, "ps2"), Some(root.join("themes/ps2/logo.png")));
        assert!(!root.join("themes/ps2/logo.svg").exists(), "one logo at a time");
        remove(&root, "ps2");
        assert!(logo_file(&root, "ps2").is_none());
        assert!(logo_file(&root, "../x").is_none() && set(&root, "a/b", &src).is_err());
    }

    #[test]
    fn the_offered_logos_are_commons_renders() {
        assert_eq!(offered("gc").len(), 2);
        assert!(offered("nes").is_empty());
        assert!(CON.iter().flat_map(|c| c.1.iter()).all(|l| l.2.ends_with(".png") && matches!(l.1, "Public domain" | "CC0")));
    }
}
