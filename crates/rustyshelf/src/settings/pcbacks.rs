// Based on ZakAuMiel/boxshelf-source (https://github.com/ZakAuMiel/boxshelf-source, GPL-3.0), Zak's fork of Boxshelf by
// sassiestrhihno (https://github.com/sassiestrhihno/boxshelf-source): the rows and their wording follow the back of
// the box choices of its renderer/app.js cover picker.
//! A PC game's back of the box from Details: a picture of yours, LaunchBox's, or the made-up one again; and
//! LaunchBox's PC games downloaded from Settings → PC games, only when asked for.

use rustyshelf_core::pcbacks::{self, Got, Want};
use rustyshelf_core::{boxart, pccovers};

use super::*;

#[derive(Default)]
pub(super) struct PcBacksUi {
    /// LaunchBox's database downloaded again with its PC games: what it's doing, and how it ended
    pub(super) get: Option<Staged>,
    /// "Back from LaunchBox": the game's id and title, and what came back
    looking: Option<(String, String, Later<Got>)>,
    /// the download's row value as last drawn, and when
    shown: (String, f32),
}

impl Settings {
    /// Details' rows for the back of a PC game's box, unless it's on a console's shelf.
    pub(super) fn pc_back_rows(&self) -> Vec<Row> {
        let Some(c) = self.chosen.as_ref().filter(|c| matches!(c.game.source, Source::Steam { .. } | Source::Pc(_)) && systems().console(&c.console).is_none()) else { return Vec::new() };
        let (data, id) = (paths::data_dir(&self.app_root), &c.game.id);
        let mut rows = vec![Row { label: "Back of the box…".into(), hint: "A picture of yours".into(), press: Some(Box::new(|s: &mut Settings| s.pick(Pick::OwnBack, "Choose the back of the box", false))), ..Row::default() }];
        // a console box's case never wears LaunchBox's back
        if c.game.box_plat.is_none() {
            rows.push(Row {
                label: "Back from LaunchBox".into(),
                value: if self.pc_backs.looking.is_some() { "Looking…".into() } else { String::new() },
                hint: "Found by name".into(),
                press: Some(Box::new(|s: &mut Settings| s.launchbox_back())),
                step: None,
            });
        }
        let made_up = pccovers::back(&data, id).is_none() && (c.game.box_plat.is_some() || pccovers::made_up_back(&data, id) || pccovers::auto_back(&data, id).is_none());
        rows.push(Row {
            label: "Made-up back".into(),
            value: if made_up { "In use".into() } else { String::new() },
            hint: "The back RustyShelf draws from what it knows of the game, instead of a picture.".into(),
            press: Some(Box::new(|s: &mut Settings| s.made_up_back())),
            ..Row::default()
        });
        rows
    }

    /// Details' Made-up back for a game whose box art the Art Studio keeps: a console game, or a PC game on a
    /// console's shelf.
    pub(super) fn console_back_row(&self) -> Option<Row> {
        let c = self.chosen.as_ref()?;
        if matches!(c.game.source, Source::Steam { .. } | Source::Pc(_)) && systems().console(&c.console).is_none() {
            return None;
        }
        let g = self.art_game()?;
        Some(Row {
            label: "Made-up back".into(),
            value: if g.current[1].is_none() { "In use".into() } else { String::new() },
            hint: "The back RustyShelf draws from what it knows of the game, instead of a picture. The picture goes to the replaced folder: Box art → Back → Put the earlier picture back brings it back.".into(),
            press: Some(Box::new(|s: &mut Settings| s.console_made_up_back())),
            ..Row::default()
        })
    }

    /// A console game's back out of use, so its case draws the made-up one; kept that way, so the box art check
    /// doesn't fetch another.
    fn console_made_up_back(&mut self) {
        let Some(mut g) = self.art_game() else { return };
        let title = self.chosen.as_ref().map_or(g.title.clone(), |c| c.game.title.clone());
        match rustyshelf_core::artstudio::Studio::new(&paths::data_dir(&self.app_root)).retire(&mut g, "back") {
            Ok(true) => {
                // (a look the settings keep: "exact", by a key no picture has)
                self.lock_part(&g, "back", json!({ "look": "exact", "key": "made-up", "at": rustyshelf_core::js::date_now() }));
                self.art_now(&g);
                self.changed = true;
                self.say(format!("{title} has its made-up back now; the shelf shows it when Settings closes"));
            }
            Ok(false) => self.say(format!("{title} has its made-up back already")),
            Err(why) => self.say(why),
        }
        self.redraw = true;
    }

    /// Settings → PC games: LaunchBox's database downloaded again with its PC games in, asking twice before it starts.
    pub(super) fn launchbox_pc_row(&self) -> Row {
        let cache = paths::boxart_cache(&paths::data_dir(&self.app_root));
        let value = if let Some(job) = &self.pc_backs.get {
            launchbox_value(&job.stage())
        } else if boxart::has_pc_games(&cache) {
            "Added".into()
        } else {
            "About 110 MB".into()
        };
        let hint = if self.pc_backs.get.is_some() {
            "Takes a few minutes, with the saving at the end. You can close Settings and carry on: it goes on behind the shelf and says when it's done"
        } else {
            "LaunchBox's free database again, with its PC games in, for the backs of their boxes: a download of about 110 MB"
        };
        Row {
            label: "Add LaunchBox's PC games".into(),
            value,
            hint: hint.into(),
            press: Some(Box::new(|s: &mut Settings| s.add_launchbox_pc())),
            step: None,
        }
    }

    fn add_launchbox_pc(&mut self) {
        let cache = paths::boxart_cache(&paths::data_dir(&self.app_root));
        if self.pc_backs.get.is_some() || self.launchbox_downloading() {
            self.say("LaunchBox's database is downloading already".into());
            return;
        }
        if boxart::has_pc_games(&cache) {
            self.say("LaunchBox's PC games are in already".into());
            return;
        }
        if self.asked != "lbpc-sure" {
            if self.twice("lbpc", "This downloads LaunchBox's database again: about 110 MB. Press again to go on") {
                self.asked = "lbpc-sure".into();
                self.say("Press once more to start the download".into());
            }
            return;
        }
        self.asked.clear();
        self.pc_backs.get = Some(Staged::spawn("Starting the download…", move |set| {
            let _ = std::fs::create_dir_all(&cache);
            boxart::with_pc_games(&cache, &mut |s| set(s.to_string())).map(|_| ())
        }));
        self.say("LaunchBox's PC games: downloading…".into());
    }

    /// A picture of the player's own as the chosen game's back.
    pub(super) fn own_back(&mut self, file: &Path) {
        let Some((id, title)) = self.chosen.as_ref().map(|c| (c.game.id.clone(), c.game.title.clone())) else { return };
        match pccovers::own_back(&paths::data_dir(&self.app_root), &id, file) {
            Ok(f) => {
                self.back_now(&id, Some(f));
                self.say(format!("New back for {title}. Flip the case to see it"));
            }
            Err(why) => self.say(why),
        }
    }

    fn made_up_back(&mut self) {
        let Some((id, title)) = self.chosen.as_ref().map(|c| (c.game.id.clone(), c.game.title.clone())) else { return };
        match pccovers::reset_back(&paths::data_dir(&self.app_root), &id) {
            Ok(()) => {
                self.back_now(&id, None);
                self.say(format!("{title} has its made-up back again"));
            }
            Err(why) => self.say(why),
        }
    }

    fn launchbox_back(&mut self) {
        let Some(want) = self.chosen.as_ref().filter(|c| c.game.box_plat.is_none()).and_then(|c| Want::of(&c.game)).filter(|_| self.pc_backs.looking.is_none()) else { return };
        let (data, region) = (paths::data_dir(&self.app_root), self.art_region());
        let (id, title) = (want.id.clone(), want.title.clone());
        self.pc_backs.looking = Some((id, title, Later::spawn(move || pcbacks::fetch(&data, &paths::boxart_cache(&data), &want, &region))));
        self.say("Looking for the back of the box…".into());
    }

    /// The back the chosen game has now, until the shelves are read again when Settings closes.
    fn back_now(&mut self, id: &str, back: Option<PathBuf>) {
        if let Some(c) = self.chosen.as_mut().filter(|c| c.game.id == id) {
            (c.game.art.back, c.game.art.made_back) = (back, false);
        }
        self.changed = true;
        self.redraw = true;
    }

    pub(super) fn pc_backs_busy(&self) -> bool {
        self.pc_backs.get.is_some()
    }

    /// What the back looked up and LaunchBox's download came to since the last frame.
    pub(super) fn poll_pc_backs(&mut self, now: f32) {
        let looked = self.pc_backs.looking.as_ref().map(|(_, _, job)| job.try_recv());
        match looked {
            Some(Ok(got)) => {
                let (id, title, _) = self.pc_backs.looking.take().expect("a back looked up");
                match got {
                    Got::Back(f, _) => {
                        self.back_now(&id, Some(f));
                        self.say(format!("New back for {title}. Flip the case to see it"));
                    }
                    Got::Miss => self.say("LaunchBox has no back for this name. Try a picture of yours.".into()),
                    Got::NotReady => self.say("LaunchBox's PC games aren't here yet: Settings → PC games and apps → Add LaunchBox's PC games".into()),
                }
            }
            Some(Err(TryRecvError::Disconnected)) => self.pc_backs.looking = None,
            _ => {}
        }
        let Some(job) = &self.pc_backs.get else { return };
        let ended = job.poll();
        // at most four redraws a second; the note under the page is left to the chosen row
        let value = launchbox_value(&job.stage());
        if ended.is_none() && value != self.pc_backs.shown.0 && now - self.pc_backs.shown.1 >= 0.25 && self.stack.last().is_some_and(|p| p.0 == Screen::Pc) {
            self.pc_backs.shown = (value, now);
            self.redraw = true;
        }
        let Some(ended) = ended else { return };
        self.pc_backs.get = None;
        let said = match ended {
            Ok(()) => {
                self.changed |= self.flag(&["pc", "autoBacks"], false);
                "LaunchBox's PC games are in. The backs of the boxes come in behind the shelf, 30 games at a time".to_string()
            }
            Err(why) => format!("LaunchBox's PC games didn't download: {why}"),
        };
        if self.open {
            self.say(said);
        } else {
            self.toast = Some(said);
        }
    }
}

/// The row's value for a stage of the download: "Downloading… 12%", "Unpacking…", "Reading… 40%", "Saving…".
fn launchbox_value(stage: &str) -> String {
    let pct = stage.split_once("… ").and_then(|(_, r)| r.split_once('%')).map(|(p, _)| p).filter(|p| p.bytes().all(|b| b.is_ascii_digit()));
    match (stage.split(' ').next().unwrap_or(""), pct) {
        ("Reading", Some(p)) => format!("Reading… {p}%"),
        ("Reading", None) => "Reading…".into(),
        ("Unpacking", _) => "Unpacking…".into(),
        ("Saving", _) => "Saving…".into(),
        (_, Some(p)) => format!("Downloading… {p}%"),
        _ => "Downloading…".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launchbox_stages() {
        let v = launchbox_value;
        assert_eq!(v("Starting the download…"), "Downloading…");
        assert_eq!(v("Downloading the LaunchBox game database… 12% · 13 / 105 MB"), "Downloading… 12%");
        assert_eq!(v("Unpacking the game database…"), "Unpacking…");
        assert_eq!(v("Reading the game database… 40%"), "Reading… 40%");
        assert_eq!(v("Saving the game database (a few hundred MB)…"), "Saving…");
    }

    fn root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rustyshelf-pcbacks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn pc_game(id: &str) -> Game {
        Game { id: id.into(), title: "Zeta".into(), source: Source::Pc(Box::new(rustyshelf_core::pcgames::PcGame { id: id.into(), source: "custom", title: "Zeta".into(), ..Default::default() })), ..Game::default() }
    }

    #[test]
    fn a_pc_game_s_back_rows_off_a_console_s_shelf_only() {
        let r = root("rows");
        let mut s = Settings { wizard: false, stack: vec![(Screen::Details, 0)], app_root: r.clone(), ..Settings::default() };
        let labels = |s: &Settings| s.pc_back_rows().into_iter().map(|r| r.label).collect::<Vec<_>>();
        // whether Made-up back says it's the one in use
        let made_up = |s: &Settings| s.pc_back_rows().into_iter().find(|r| r.label == "Made-up back").is_some_and(|r| r.value == "In use");
        s.chosen = Some(Chosen { console: "custom".into(), emulator: String::new(), game: pc_game("custom-zeta"), plays: None });
        assert_eq!(labels(&s), ["Back of the box…", "Back from LaunchBox", "Made-up back"]);
        assert!(made_up(&s));
        std::fs::create_dir_all(r.join("data/pc-covers")).unwrap();
        std::fs::write(r.join("data/pc-covers/custom-zeta.back.jpg"), b"x").unwrap();
        assert!(!made_up(&s));
        s.made_up_back();
        assert_eq!(labels(&s).len(), 3);
        assert!(made_up(&s));
        assert!(s.changed && pccovers::made_up_back(&r.join("data"), "custom-zeta"));
        s.chosen.as_mut().unwrap().game.box_plat = Some("ps5".into());
        assert_eq!(labels(&s), ["Back of the box…", "Made-up back"], "in a console box");
        s.launchbox_back();
        assert!(s.pc_backs.looking.is_none());
        s.chosen.as_mut().unwrap().console = "snes".into();
        assert!(labels(&s).is_empty());
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn the_download_asks_twice_and_starts_over_after_a_move() {
        let mut s = Settings { wizard: false, stack: vec![(Screen::Pc, 0)], app_root: root("get"), ..Settings::default() };
        s.add_launchbox_pc();
        assert_eq!(s.asked, "lbpc");
        s.add_launchbox_pc();
        assert_eq!((s.asked.as_str(), s.note.as_str()), ("lbpc-sure", "Press once more to start the download"));
        s.asked.clear();
        s.add_launchbox_pc();
        assert!(s.asked == "lbpc" && s.pc_backs.get.is_none());
    }
}
