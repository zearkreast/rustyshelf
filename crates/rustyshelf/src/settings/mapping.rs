//! Settings → Controls → Button mapping: each of the shelf's actions with its key and its controller button. Choosing
//! a row waits for the next key or button and gives it to that action; one another action had goes to that action
//! in exchange.

use std::sync::Mutex;

use super::*;
use crate::bindings::{self, BUTTONS, KEYS};

/// The row waiting for a key (an action of KEYS) or a button (of BUTTONS).
#[derive(Clone, Copy, PartialEq)]
enum Waiting {
    Key(usize),
    Button(usize),
}

static WAITING: Mutex<Option<Waiting>> = Mutex::new(None);

impl Settings {
    pub(super) fn mapping_row(&self) -> Row {
        Row {
            label: "Button mapping".into(),
            hint: "Which key and which controller button does what on the shelf: Favorite, Hide, Inspect, Find and the rest.".into(),
            press: Some(Box::new(|s: &mut Settings| s.go(Screen::Mapping))),
            ..Row::default()
        }
    }

    pub(super) fn mapping_page(&self) -> Page {
        let waiting = *WAITING.lock().unwrap();
        let mut rows = vec![Row { label: "— Keyboard —".into(), ..Row::default() }];
        for (i, k) in bindings::keys().into_iter().enumerate() {
            rows.push(Row {
                label: KEYS[i].1.into(),
                value: if waiting == Some(Waiting::Key(i)) { "Press a key…".into() } else { bindings::key_name(k).unwrap_or("?").into() },
                hint: "Enter, then the key to use: a letter, a digit, F2 to F12 or a punctuation key. Esc leaves it as it is. A key another action has goes to that action in exchange.".into(),
                press: Some(Box::new(move |s: &mut Settings| s.wait_for(Waiting::Key(i)))),
                step: None,
            });
        }
        rows.push(Row { label: "— Controller —".into(), ..Row::default() });
        for (i, b) in bindings::buttons().into_iter().enumerate() {
            rows.push(Row {
                label: BUTTONS[i].1.into(),
                value: if waiting == Some(Waiting::Button(i)) { "Press a button…".into() } else { bindings::button_cap(b).map_or("?", |c| self.cap(c)).into() },
                hint: "Then the button to use: a face button that isn't confirm or back, a shoulder, a trigger, a stick's click or View. Back leaves it as it is. A button another action has goes to that action in exchange.".into(),
                press: Some(Box::new(move |s: &mut Settings| s.wait_for(Waiting::Button(i)))),
                step: None,
            });
        }
        rows.push(Row {
            label: "Back to the usual keys and buttons".into(),
            hint: "Every action gets the key and the button it came with.".into(),
            press: Some(Box::new(|s: &mut Settings| {
                if s.twice("mapping-reset", "Press again to put every key and button back") {
                    s.set(&["ui", "keyMap"], Value::Null);
                    s.set(&["ui", "padMap"], Value::Null);
                    s.say("Every key and button is back as it came".into());
                }
            })),
            ..Row::default()
        });
        Page {
            title: "Button mapping".into(),
            lead: "The arrows, Enter and Esc, the d-pad, the confirm and back buttons, Start and Guide stay as they are, so the menus can always be got round.".into(),
            rows,
        }
    }

    fn wait_for(&mut self, w: Waiting) {
        *WAITING.lock().unwrap() = Some(w);
        self.note.clear();
        self.redraw = true;
    }

    /// While a row waits for its key or button, the keys and buttons pressed go to it, and nothing else in Settings
    /// sees them. True while it waits.
    pub(super) fn mapping_keys(&mut self, keys: &ButtonInput<KeyCode>, pads: &Query<&Gamepad>) -> bool {
        let Some(w) = *WAITING.lock().unwrap() else { return false };
        let back = self.confirm().1;
        let stop = |s: &mut Settings, said: &str| {
            *WAITING.lock().unwrap() = None;
            if !said.is_empty() {
                s.say(said.into());
            }
            s.redraw = true;
        };
        // left at once, the page gone: nothing waits
        if !self.open || self.stack.last().is_none_or(|p| p.0 != Screen::Mapping) {
            stop(self, "");
            return false;
        }
        if keys.just_pressed(KeyCode::Escape) || pads.iter().any(|p| p.just_pressed(back)) {
            stop(self, "Left as it was");
            return true;
        }
        match w {
            Waiting::Key(i) => {
                let Some(k) = keys.get_just_pressed().next().copied() else { return true };
                if bindings::key_name(k).is_some() {
                    let now = bindings::with_key(bindings::keys(), i, k);
                    self.set(&["ui", "keyMap"], bindings::keys_json(&now));
                    stop(self, "");
                } else if !matches!(k, KeyCode::ShiftLeft | KeyCode::ShiftRight | KeyCode::ControlLeft | KeyCode::ControlRight | KeyCode::AltLeft | KeyCode::AltRight | KeyCode::SuperLeft | KeyCode::SuperRight) {
                    self.say("That key moves round the menus. Choose a letter, a digit, F2 to F12 or a punctuation key.".into());
                }
            }
            Waiting::Button(i) => {
                let Some(b) = pads.iter().find_map(|p| p.get_just_pressed().next().copied()) else { return true };
                if bindings::button_cap(b).is_some() {
                    let now = bindings::with_button(bindings::buttons(), i, b);
                    self.set(&["ui", "padMap"], bindings::buttons_json(&now));
                    stop(self, "");
                } else {
                    self.say("That button moves round the menus. Choose a shoulder, a trigger, a stick's click, View or a face button that isn't confirm or back.".into());
                }
            }
        }
        true
    }
}
