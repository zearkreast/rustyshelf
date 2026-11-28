//! Which key and which controller button does what on the shelf (Settings → Controls → Button mapping), kept as
//! `ui.keyMap` and `ui.padMap`. The arrows, Enter and Esc, the d-pad and stick, the confirm and back buttons, Start
//! and Guide aren't among them, so the menus can always be got round.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, RwLock};

use bevy::prelude::*;
use serde_json::{Map, Value};

/// The keyboard's actions: (id in `ui.keyMap`, name, the key it has unless another is chosen). The shelf's other keys
/// for the same things (↑ ↓, Page Up / Down, D for Details, F1 for Settings, Ctrl+F for Find, Home) stay as well.
pub const KEYS: [(&str, &str, KeyCode); 17] = [
    ("flip", "Turn the case round", KeyCode::KeyF),
    ("favorite", "Favorite", KeyCode::KeyH),
    ("hide", "Hide", KeyCode::KeyX),
    ("unhide", "Put a hidden game back", KeyCode::KeyU),
    ("details", "Details", KeyCode::KeyI),
    ("inspect", "Inspect", KeyCode::KeyV),
    ("surprise", "Surprise me", KeyCode::KeyR),
    ("find", "Find a game", KeyCode::Slash),
    ("sort", "Sort and filter", KeyCode::KeyG),
    ("quick", "Quick menu", KeyCode::Tab),
    ("settings", "Settings", KeyCode::KeyS),
    ("trophies", "Trophies", KeyCode::KeyT),
    ("home", "Home menu", KeyCode::KeyP),
    ("nextShelf", "Next console", KeyCode::KeyE),
    ("prevShelf", "Previous console", KeyCode::KeyQ),
    ("nextLetter", "Next letter", KeyCode::KeyC),
    ("prevLetter", "Previous letter", KeyCode::KeyZ),
];
pub const FLIP: usize = 0;
pub const FAVORITE: usize = 1;
pub const HIDE: usize = 2;
pub const UNHIDE: usize = 3;
pub const DETAILS: usize = 4;
pub const INSPECT: usize = 5;
pub const SURPRISE: usize = 6;
pub const FIND: usize = 7;
pub const SORT: usize = 8;
pub const QUICK: usize = 9;
pub const SETTINGS: usize = 10;
pub const TROPHIES: usize = 11;
pub const HOME: usize = 12;
pub const NEXT_SHELF: usize = 13;
pub const PREV_SHELF: usize = 14;
pub const NEXT_LETTER: usize = 15;
pub const PREV_LETTER: usize = 16;

/// The controller's: (id in `ui.padMap`, name, the button it has unless another is chosen). A button that does one
/// thing tapped and another held moves as one.
pub const BUTTONS: [(&str, &str, GamepadButton); 9] = [
    ("flipFavorite", "Turn the case round · hold: Favorite", GamepadButton::North),
    ("detailsHide", "Details · hold: Hide", GamepadButton::West),
    ("surpriseFind", "Surprise me · hold: Find a game", GamepadButton::LeftThumb),
    ("inspect", "Inspect", GamepadButton::RightThumb),
    ("nextShelf", "Next console", GamepadButton::RightTrigger2),
    ("prevShelf", "Previous console", GamepadButton::LeftTrigger2),
    ("nextLetter", "Next letter", GamepadButton::RightTrigger),
    ("prevLetter", "Previous letter", GamepadButton::LeftTrigger),
    ("details", "Details", GamepadButton::Select),
];
pub const P_FLIP_FAVORITE: usize = 0;
pub const P_DETAILS_HIDE: usize = 1;
pub const P_SURPRISE_FIND: usize = 2;
pub const P_INSPECT: usize = 3;
pub const P_NEXT_SHELF: usize = 4;
pub const P_PREV_SHELF: usize = 5;
pub const P_NEXT_LETTER: usize = 6;
pub const P_PREV_LETTER: usize = 7;
pub const P_DETAILS: usize = 8;

/// The keys an action can have, as they're written: the letters, the digits, F2 to F12, the punctuation keys, Tab,
/// Insert and Delete.
const ASSIGNABLE: &[(KeyCode, &str)] = &[
    (KeyCode::KeyA, "A"), (KeyCode::KeyB, "B"), (KeyCode::KeyC, "C"), (KeyCode::KeyD, "D"), (KeyCode::KeyE, "E"), (KeyCode::KeyF, "F"),
    (KeyCode::KeyG, "G"), (KeyCode::KeyH, "H"), (KeyCode::KeyI, "I"), (KeyCode::KeyJ, "J"), (KeyCode::KeyK, "K"), (KeyCode::KeyL, "L"),
    (KeyCode::KeyM, "M"), (KeyCode::KeyN, "N"), (KeyCode::KeyO, "O"), (KeyCode::KeyP, "P"), (KeyCode::KeyQ, "Q"), (KeyCode::KeyR, "R"),
    (KeyCode::KeyS, "S"), (KeyCode::KeyT, "T"), (KeyCode::KeyU, "U"), (KeyCode::KeyV, "V"), (KeyCode::KeyW, "W"), (KeyCode::KeyX, "X"),
    (KeyCode::KeyY, "Y"), (KeyCode::KeyZ, "Z"),
    (KeyCode::Digit0, "0"), (KeyCode::Digit1, "1"), (KeyCode::Digit2, "2"), (KeyCode::Digit3, "3"), (KeyCode::Digit4, "4"),
    (KeyCode::Digit5, "5"), (KeyCode::Digit6, "6"), (KeyCode::Digit7, "7"), (KeyCode::Digit8, "8"), (KeyCode::Digit9, "9"),
    (KeyCode::F2, "F2"), (KeyCode::F3, "F3"), (KeyCode::F4, "F4"), (KeyCode::F5, "F5"), (KeyCode::F6, "F6"), (KeyCode::F7, "F7"),
    (KeyCode::F8, "F8"), (KeyCode::F9, "F9"), (KeyCode::F10, "F10"), (KeyCode::F11, "F11"), (KeyCode::F12, "F12"),
    (KeyCode::Slash, "/"), (KeyCode::Backslash, "\\"), (KeyCode::Comma, ","), (KeyCode::Period, "."), (KeyCode::Semicolon, ";"),
    (KeyCode::Quote, "'"), (KeyCode::BracketLeft, "["), (KeyCode::BracketRight, "]"), (KeyCode::Minus, "-"), (KeyCode::Equal, "="),
    (KeyCode::Backquote, "`"), (KeyCode::Tab, "Tab"), (KeyCode::Insert, "Insert"), (KeyCode::Delete, "Delete"),
];

/// The buttons an action can have, by the name `pads::cap` writes them with: the face buttons that aren't confirm
/// and back, the shoulders, the triggers, the sticks' clicks and View / Select.
const PAD_ASSIGNABLE: &[(GamepadButton, &str)] = &[
    (GamepadButton::North, "tri"),
    (GamepadButton::West, "sq"),
    (GamepadButton::LeftTrigger, "L1"),
    (GamepadButton::RightTrigger, "R1"),
    (GamepadButton::LeftTrigger2, "L2"),
    (GamepadButton::RightTrigger2, "R2"),
    (GamepadButton::LeftThumb, "L3"),
    (GamepadButton::RightThumb, "R3"),
    (GamepadButton::Select, "⧉"),
];

type Map2 = ([KeyCode; KEYS.len()], [GamepadButton; BUTTONS.len()]);

fn usual() -> Map2 {
    (KEYS.map(|k| k.2), BUTTONS.map(|b| b.2))
}

static MAP: LazyLock<RwLock<Map2>> = LazyLock::new(|| RwLock::new(usual()));
/// one more each time the mapping changes: the key hints are drawn again
static GEN: AtomicU32 = AtomicU32::new(0);

pub fn key(action: usize) -> KeyCode {
    MAP.read().unwrap().0[action]
}

pub fn button(action: usize) -> GamepadButton {
    MAP.read().unwrap().1[action]
}

pub fn keys() -> [KeyCode; KEYS.len()] {
    MAP.read().unwrap().0
}

pub fn buttons() -> [GamepadButton; BUTTONS.len()] {
    MAP.read().unwrap().1
}

pub fn gen() -> u32 {
    GEN.load(Ordering::Relaxed)
}

/// How a key is written, None for one an action can't have.
pub fn key_name(k: KeyCode) -> Option<&'static str> {
    ASSIGNABLE.iter().find(|a| a.0 == k).map(|a| a.1)
}

/// A button's name for `pads::cap`, None for one an action can't have.
pub fn button_cap(b: GamepadButton) -> Option<&'static str> {
    PAD_ASSIGNABLE.iter().find(|a| a.0 == b).map(|a| a.1)
}

/// The key a hint written with an action's usual key stands for now: "F" is whatever turns the case round.
pub fn shown_key(usual: &'static str) -> &'static str {
    KEYS.iter().position(|k| key_name(k.2) == Some(usual)).and_then(|i| key_name(key(i))).unwrap_or(usual)
}

/// The same for a button, by its `pads::cap` name.
pub fn shown_button(usual: &'static str) -> &'static str {
    BUTTONS.iter().position(|b| button_cap(b.2) == Some(usual)).and_then(|i| button_cap(button(i))).unwrap_or(usual)
}

/// The mapping in the settings, over the usual one: a key or button that isn't one an action can have is left out.
pub fn read(cfg: &Value) -> Map2 {
    let (mut keys, mut buttons) = usual();
    for (i, (id, _, _)) in KEYS.iter().enumerate() {
        if let Some(k) = cfg["ui"]["keyMap"][id].as_str().and_then(|n| ASSIGNABLE.iter().find(|a| a.1 == n)) {
            keys[i] = k.0;
        }
    }
    for (i, (id, _, _)) in BUTTONS.iter().enumerate() {
        if let Some(b) = cfg["ui"]["padMap"][id].as_str().and_then(|n| PAD_ASSIGNABLE.iter().find(|a| a.1 == n)) {
            buttons[i] = b.0;
        }
    }
    (keys, buttons)
}

/// Takes the settings' mapping into use.
pub fn load(cfg: &Value) {
    let now = read(cfg);
    let mut map = MAP.write().unwrap();
    if *map != now {
        *map = now;
        GEN.fetch_add(1, Ordering::Relaxed);
    }
}

/// `keys` with `action` on `k`, and the action that had `k` on the key `action` had: a key does one thing.
pub fn with_key(mut keys: [KeyCode; KEYS.len()], action: usize, k: KeyCode) -> [KeyCode; KEYS.len()] {
    if let Some(other) = keys.iter().position(|x| *x == k) {
        keys[other] = keys[action];
    }
    keys[action] = k;
    keys
}

pub fn with_button(mut buttons: [GamepadButton; BUTTONS.len()], action: usize, b: GamepadButton) -> [GamepadButton; BUTTONS.len()] {
    if let Some(other) = buttons.iter().position(|x| *x == b) {
        buttons[other] = buttons[action];
    }
    buttons[action] = b;
    buttons
}

/// The keys as `ui.keyMap` keeps them.
pub fn keys_json(keys: &[KeyCode; KEYS.len()]) -> Value {
    Value::Object(KEYS.iter().zip(keys).filter_map(|(a, k)| Some((a.0.to_string(), Value::from(key_name(*k)?)))).collect::<Map<_, _>>())
}

pub fn buttons_json(buttons: &[GamepadButton; BUTTONS.len()]) -> Value {
    Value::Object(BUTTONS.iter().zip(buttons).filter_map(|(a, b)| Some((a.0.to_string(), Value::from(button_cap(*b)?)))).collect::<Map<_, _>>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_usual_key_and_button_can_be_given_and_none_twice() {
        for (_, name, k) in KEYS {
            assert!(key_name(k).is_some(), "{name}");
        }
        for (_, name, b) in BUTTONS {
            assert!(button_cap(b).is_some(), "{name}");
        }
        let (keys, buttons) = usual();
        assert!(keys.iter().enumerate().all(|(i, k)| !keys[i + 1..].contains(k)));
        assert!(buttons.iter().enumerate().all(|(i, b)| !buttons[i + 1..].contains(b)));
    }

    #[test]
    fn a_key_taken_from_another_action_swaps_with_it() {
        let keys = with_key(usual().0, FLIP, KeyCode::KeyH);
        assert_eq!((keys[FLIP], keys[FAVORITE]), (KeyCode::KeyH, KeyCode::KeyF));
        let buttons = with_button(usual().1, P_INSPECT, GamepadButton::North);
        assert_eq!((buttons[P_INSPECT], buttons[P_FLIP_FAVORITE]), (GamepadButton::North, GamepadButton::RightThumb));
    }

    #[test]
    fn the_mapping_is_kept_and_read_back() {
        let keys = with_key(usual().0, FIND, KeyCode::KeyK);
        let buttons = with_button(usual().1, P_INSPECT, GamepadButton::Select);
        let cfg = json!({ "ui": { "keyMap": keys_json(&keys), "padMap": buttons_json(&buttons) } });
        assert_eq!(read(&cfg), (keys, buttons));
        // what can't be given is left as usual
        let odd = json!({ "ui": { "keyMap": { "find": "Enter" }, "padMap": { "inspect": "x" } } });
        assert_eq!(read(&odd), usual());
    }
}
