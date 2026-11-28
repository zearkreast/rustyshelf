//! What's new: the first start of a new native build shows its highlights once, on the shelf (a fresh install only
//! remembers the build). The build last seen is kept in data/native-whatsnew.json: the Electron app keeps its own
//! version in the settings, and the two would undo each other there.

use bevy::prelude::*;
use rustyshelf_core::paths;

use crate::card::{Card, Content, Outcome};
use crate::loading::{LibraryRes, LibraryState};
use crate::play::Playing;
use crate::settings::{Notes, Settings};

#[derive(Resource, Default)]
pub struct WhatsNew {
    checked: bool,
    showing: bool,
}

/// The shelf is up and nothing else is: a card may show.
pub fn quiet(lib: &LibraryRes, settings: &Settings, playing: &Playing, card: &Card) -> bool {
    matches!(lib.0, LibraryState::Ready(_)) && !settings.open && !settings.keys_taken && !settings.just_closed && playing.title.is_none() && !card.is_open() && !crate::tour::ON.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn run(time: Res<Time>, lib: Res<LibraryRes>, mut wn: ResMut<WhatsNew>, mut card: ResMut<Card>, mut settings: ResMut<Settings>, playing: Res<Playing>) {
    if wn.showing {
        if let Some(o) = card.take() {
            wn.showing = false;
            if o == Outcome::Picked(1) {
                settings.open_whatsnew();
            }
        }
        return;
    }
    if wn.checked || time.elapsed_secs() < 5.0 || !quiet(&lib, &settings, &playing, &card) {
        return;
    }
    wn.checked = true;
    let notes = crate::settings::notes();
    let Some(top) = notes.first() else { return };
    let file = paths::data_dir(&paths::app_root()).join("native-whatsnew.json");
    let seen = rustyshelf_core::files::read_json(&file).and_then(|v| v["seen"].as_str().map(str::to_string)).unwrap_or_default();
    if seen == top.version {
        return;
    }
    let _ = rustyshelf_core::files::write_atomic(&file, serde_json::json!({ "seen": top.version }).to_string());
    if !settings.setup_done() {
        return;
    }
    let new = since(&notes, &seen);
    let (title, sub) = match new {
        [one] => (format!("What's new in {}", one.name), one.title.clone()),
        _ => (format!("What's new since {seen}"), new.iter().rev().map(|n| n.name.as_str()).collect::<Vec<_>>().join(" · ")),
    };
    let sections = merged(new);
    card.show(Content {
        kick: "Updated".into(),
        title,
        sub,
        // (versions with no sections: the newest one's highlights)
        items: if sections.is_empty() { top.highlights.iter().take(5).cloned().collect() } else { Vec::new() },
        sections,
        keys: Vec::new(),
        buttons: vec!["Got it".into(), "All the notes".into()],
        ..Default::default()
    });
    wn.showing = true;
}

/// A version as numbers to compare, an alpha before the release it leads to: "0.2.0-alpha.6" → (0, 2, 0, 0, 6).
fn rank(v: &str) -> Option<(u32, u32, u32, u32, u32)> {
    let (base, alpha) = match v.split_once("-alpha.") {
        Some((b, n)) => (b, Some(n.parse().ok()?)),
        None => (v, None),
    };
    let mut n = base.split('.').map(|p| p.parse::<u32>().ok());
    let (a, b, c) = (n.next()??, n.next()??, n.next()??);
    Some((a, b, c, alpha.is_none() as u32, alpha.unwrap_or(0)))
}

/// The notes of every version newer than the one seen last, newest first: updating over several versions shows
/// all they brought. With nothing seen before, or a version that can't be read, only the newest.
fn since<'a>(notes: &'a [Notes], seen: &str) -> &'a [Notes] {
    let end = match (notes.iter().position(|n| n.version == seen), rank(seen)) {
        (Some(i), _) => i,
        (None, Some(old)) => notes.iter().take_while(|n| rank(&n.version).is_some_and(|v| v > old)).count(),
        (None, None) => 1,
    };
    &notes[..end.clamp(1, notes.len())]
}

/// The versions' sections put together by their heading (New, Changed, Fixed), in the order they first come, the
/// newest version's items first in each.
fn merged(notes: &[Notes]) -> Vec<(String, Vec<(String, String)>)> {
    let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for sec in notes.iter().flat_map(|n| &n.sections) {
        match out.iter_mut().find(|(h, _)| *h == sec.h) {
            Some((_, items)) => items.extend(sec.items.iter().cloned()),
            None => out.push((sec.h.clone(), sec.items.clone())),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes() -> Vec<Notes> {
        crate::settings::notes()
    }

    #[test]
    fn updating_over_several_versions_shows_them_all() {
        let all = notes();
        let names = |n: &[Notes]| n.iter().map(|v| v.version.clone()).collect::<Vec<_>>();
        let at = all.iter().position(|n| n.version == "0.6.7").unwrap();
        assert_eq!(names(since(&all, "0.6.7")), names(&all[..at]));
        assert_eq!(since(&all, &all[1].version).len(), 1);
        assert_eq!(since(&all, "").len(), 1);
        assert_eq!(since(&all, "nonsense").len(), 1);
        // a version that never had notes: every one after it
        assert_eq!(names(since(&all, "0.6.2")), names(&all[..all.iter().position(|n| n.version == "0.6.1").unwrap()]));
    }

    #[test]
    fn an_alpha_comes_before_its_release() {
        assert!(rank("0.2.0-alpha.6") < rank("0.2.0"));
        assert!(rank("0.1.0-alpha.5") < rank("0.2.0-alpha.6"));
        assert!(rank("0.6.8") < rank("0.7.0"));
        assert_eq!(rank("x"), None);
    }

    #[test]
    fn the_sections_go_together_by_heading() {
        let all = notes();
        let at = all.iter().position(|n| n.version == "0.6.7").unwrap();
        let sections = merged(since(&all, "0.6.7"));
        let heads: Vec<&str> = sections.iter().map(|s| s.0.as_str()).collect();
        assert!(heads.iter().enumerate().all(|(i, h)| !heads[i + 1..].contains(h)), "a heading twice");
        let count: usize = all[..at].iter().flat_map(|n| &n.sections).map(|s| s.items.len()).sum();
        assert_eq!(sections.iter().map(|s| s.1.len()).sum::<usize>(), count);
        assert_eq!(sections[0].1[0], all[0].sections[0].items[0]);
    }
}
