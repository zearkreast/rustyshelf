// Based on Boxshelf by sassiestrhihno (https://github.com/sassiestrhihno/boxshelf-source, GPL-3.0): laid out as the
// shelf's top bar, title and hint bar in Boxshelf's renderer/index.html, style.css and app.js, as RustyShelf has them.
//! What's written over the shelf: the console's name, the consoles' tabs, the clock, the chosen game and the keys.

use std::sync::mpsc::Receiver;
use std::sync::Mutex;

use bevy::prelude::*;
use bevy::text::{FontSize, FontSource, FontWeight, FontWidth, LetterSpacing};
use rustyshelf_core::{looks, pads};
use rustyshelf_core::scanner::{Game, Source, Tile};

use crate::loading::{to_image, LibraryRes, LibraryState};
use crate::play::Playing;
use crate::shelf::{Cursor, Stage};
use crate::threads::Later;

const INK: Color = crate::style::INK;
const INK_DIM: Color = Color::srgba(0.953, 0.961, 0.984, 0.62);
const GLASS: Color = Color::srgba(0.031, 0.039, 0.078, 0.46);
const LINE: Color = Color::srgba(1.0, 1.0, 1.0, 0.16);
const ON_PAPER: Color = crate::style::ON_PAPER;

#[cfg(test)]
mod tests {
    #[test]
    fn playtime() {
        assert_eq!(super::played(125), "2.1 h played");
        assert_eq!(super::played(45), "0.8 h played");
        assert_eq!(super::played(15), "0.3 h played");
        assert_eq!(super::played(9), "0.1 h played");
        assert_eq!(super::played(75), "1.3 h played");
        assert_eq!(super::played(57), "0.9 h played");
        assert_eq!(super::played(0), "Not played yet");
    }
}


/// The pieces of the bar whose words change.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    /// the line under the console's name, and the count of its games
    Tag,
    Count,
    Date,
    Time,
    Counter,
    Title,
    Meta,
    Notice,
}

/// The HUD's whole tree (attract mode hides it).
#[derive(Component)]
pub struct HudRoot;

/// The console's name, lettered; the consoles' tabs; one tab; the keys' bar; what hides while Settings is open.
#[derive(Component)]
pub struct Word;
#[derive(Component)]
pub struct Tabs;
#[derive(Component)]
pub struct Tab(usize);
#[derive(Component)]
pub struct Hints;
#[derive(Component)]
pub struct Info;
#[derive(Component)]
pub struct NoticePill;
#[derive(Component)]
pub struct NoticeIcon;
/// A part of a tab in its full colour (its text's, its fill's or its picture's); a tab not chosen shows it faded.
#[derive(Component)]
pub enum Faded {
    Text(Color),
    Fill(Color),
    Picture(Color),
}

/// A message shown for a few seconds (a game that didn't start).
#[derive(Resource, Default)]
pub struct Toast {
    pub text: String,
    pub until: f32,
    /// the icon before it (`crate::icons`), empty for none
    pub icon: &'static str,
}

impl Toast {
    /// Shows `text` for `secs` seconds from `now`.
    pub fn show(&mut self, text: impl Into<String>, now: f32, secs: f32) {
        self.show_with("", text, now, secs);
    }

    /// Shows `text` after an icon.
    pub fn show_with(&mut self, icon: &'static str, text: impl Into<String>, now: f32, secs: f32) {
        self.text = text.into();
        self.until = now + secs;
        self.icon = icon;
    }
}

/// The font Settings is written in.
#[derive(Resource)]
pub struct Face(pub Handle<Font>);

/// Mona Sans, the shelf's font: its Latin and Latin Extended files, at any weight, then DejaVu for the symbols it
/// hasn't got (★ ♥ ← …). Without that last one a missing letter is drawn as Mona Sans's own "no such letter" mark,
/// which is GitHub's logo.
#[derive(Resource)]
pub struct MonaSans([Handle<Font>; 3]);

impl MonaSans {
    pub fn font(&self, weight: u32, size: f32) -> TextFont {
        // small light letters on the dark shelf come out heavier here than in the browser: a weight lighter
        let weight = if size < 16.0 { weight.saturating_sub(100).max(300) } else { weight };
        let mut font = TextFont::from_font_size(FontSize::Px(size));
        font.font = FontSource::List(self.0.iter().cloned().map(FontSource::Handle).collect());
        font.weight = FontWeight(weight.clamp(200, 900) as u16);
        font
    }

    /// At a size relative to the window, with `also` (in place of DejaVu) for the symbols Mona Sans hasn't got.
    pub fn sized(&self, weight: u32, size: FontSize, also: &Handle<Font>) -> TextFont {
        let mut font = TextFont::from_font_size(size);
        font.font = FontSource::List(self.0[..2].iter().chain([also]).cloned().map(FontSource::Handle).collect());
        font.weight = FontWeight(weight.clamp(200, 900) as u16);
        font
    }

    /// A title, in the font's wide cut.
    pub fn wide(&self, weight: u32, size: f32) -> TextFont {
        TextFont { width: FontWidth::EXPANDED, ..self.font(weight, size) }
    }
}

/// Whether the keys shown are the pad's: the last thing pressed was on one.
#[derive(Resource, Default)]
pub struct Prompts {
    pub pad: bool,
    /// a key was pressed since the start
    keyed: bool,
    /// the controller last pressed
    in_use: Option<Entity>,
    /// the controllers there were when the real ones plugged in were last asked for, those, and an answer on its way
    pads: usize,
    real: Vec<pads::Real>,
    asking: Option<Later<Vec<pads::Real>>>,
}

pub fn setup(mut commands: Commands, mut fonts: ResMut<Assets<Font>>) {
    // the default font has no ◀ ▶ or ·
    let face = fonts.add(Font::from_bytes(rustyshelf_core::drawn::DEJAVU_BOLD.to_vec()));
    commands.insert_resource(Face(face.clone()));
    let [latin, ext] = rustyshelf_core::drawn::mona_sans().map(|file| fonts.add(Font::from_bytes(file.to_vec())));
    let mona = MonaSans([latin, ext, face.clone()]);
    let text = |line: Line, weight: u32, size: f32, color: Color, spacing: f32| (line, Text::default(), mona.font(weight, size), TextColor(color), LetterSpacing::Px(spacing * size));
    commands.spawn((
        Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() },
        Pickable::IGNORE,
        HudRoot,
        Visibility::Inherited,
        children![
            // the top bar: the console, the tabs, the clock
            (
                Node { position_type: PositionType::Absolute, left: px(32), top: px(26), flex_direction: FlexDirection::Column, align_items: AlignItems::FlexStart, ..default() },
                children![
                    (Word, Node::default(), ImageNode::default().with_color(Color::NONE)),
                    (Node { margin: UiRect::top(px(7)), ..default() }, text(Line::Tag, 600, 9.0, INK_DIM, 0.38)),
                    (Node { margin: UiRect::top(px(8)), ..default() }, text(Line::Count, 500, 11.0, INK_DIM, 0.24)),
                ]
            ),
            (
                Node { position_type: PositionType::Absolute, top: px(26), width: percent(100), justify_content: JustifyContent::Center, ..default() },
                children![(
                    Tabs,
                    Node { max_width: vw(58), padding: UiRect::all(px(4)), column_gap: px(4), border: UiRect::all(px(1)), border_radius: BorderRadius::MAX, overflow: Overflow::clip_x(), ..default() },
                    BackgroundColor(GLASS),
                    BorderColor::all(LINE),
                )]
            ),
            (
                Node { position_type: PositionType::Absolute, right: px(32), top: px(26), flex_direction: FlexDirection::Column, align_items: AlignItems::FlexEnd, row_gap: px(10), ..default() },
                children![
                    (
                        Node { align_items: AlignItems::Baseline, column_gap: px(8), ..default() },
                        children![text(Line::Date, 500, 13.0, INK_DIM, 0.08), text(Line::Time, 700, 15.0, INK, 0.08)]
                    ),
                    text(Line::Counter, 500, 14.0, INK, 0.06),
                ]
            ),
            // a message, under the consoles' tabs
            (
                Node { position_type: PositionType::Absolute, top: px(82), width: percent(100), justify_content: JustifyContent::Center, ..default() },
                children![(
                    NoticePill,
                    Node { padding: UiRect::axes(px(16), px(9)), column_gap: px(8), align_items: AlignItems::Center, border_radius: BorderRadius::MAX, display: Display::None, ..default() },
                    BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.95)),
                    children![(NoticeIcon, Node { width: px(18), height: px(18), display: Display::None, ..default() }, ImageNode::default()), text(Line::Notice, 600, 13.0, ON_PAPER, 0.0)],
                )]
            ),
            // the chosen game, under its case
            (
                Info,
                Node { position_type: PositionType::Absolute, width: percent(100), padding: UiRect::horizontal(px(16)), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(6), ..default() },
                children![
                    (text(Line::Title, 500, 38.0, INK, -0.005), TextLayout::justify(Justify::Center)),
                    (text(Line::Meta, 400, 13.0, INK_DIM, 0.04), TextLayout::justify(Justify::Center)),
                ]
            ),
            // the keys
            (
                Node { position_type: PositionType::Absolute, bottom: px(24), width: percent(100), padding: UiRect::horizontal(px(32)), ..default() },
                children![(
                    Hints,
                    Node { width: percent(100), column_gap: px(24), align_items: AlignItems::FlexEnd, justify_content: JustifyContent::SpaceBetween, ..default() },
                )]
            ),
            // Inspect's keys, in their place
            (
                Node { position_type: PositionType::Absolute, bottom: px(32), width: percent(100), justify_content: JustifyContent::Center, ..default() },
                children![(crate::shelf::InspectKeys, Text::default(), TextFont::from_font_size(FontSize::Px(12.0)).with_font(face), TextColor(INK), Visibility::Hidden)]
            ),
        ],
    ));
    commands.insert_resource(mona);
}

pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        String::new()
    }
}

/// A Steam game's playtime as the Electron app writes it: hours to one decimal, as JS toFixed(1) rounds them.
fn played(minutes: u64) -> String {
    if minutes == 0 {
        return "Not played yet".into();
    }
    // Rust rounds the double as JS does, except on an exact half (a quarter hour, 1.25), which JS rounds up
    let h = if minutes.is_multiple_of(15) && !(minutes / 15).is_multiple_of(2) { format!("{}.{}", (minutes + 3) / 60, (minutes + 3) / 6 % 10) } else { format!("{:.1}", minutes as f64 / 60.0) };
    format!("{h} h played")
}

/// Where a PC game comes from: its store, or the folder it was found in.
pub fn source_name(pc: &rustyshelf_core::pcgames::PcGame) -> &'static str {
    if pc.port && pc.source == "folder" {
        "Ports & recomps folder"
    } else if pc.source == "playnite" {
        rustyshelf_core::notinstalled::store_name(&pc.store)
    } else {
        store_name(pc.source)
    }
}

/// Where a PC game comes from, as the Electron app names it (renderer/app.js PC_SRC, keep in sync).
pub fn store_name(source: &str) -> &'static str {
    match source {
        "epic" => "Epic Games",
        "folder" => "PC games folder",
        "quiver" => "Quiver",
        "custom" => "Custom",
        "gog" => "GOG",
        "ubisoft" => "Ubisoft",
        "ea" => "EA",
        "xbox" => "Xbox",
        "hoyoplay" => "HoYoPlay",
        "moonlight" => "Moonlight",
        "flatpak" => "Flatpak",
        _ => "Steam",
    }
}

/// What's written under a game's title, a piece at a time (app.js metaFor). `shelf`: its shelf's name; `ok`: the
/// key that chooses, as the bar of keys names it.
fn meta(g: &Game, shelf: &str, ok: &str) -> Vec<String> {
    let parts = match &g.source {
        Source::Tile(Tile::Emulator) => vec!["Emulator".to_string(), "Open settings".into()],
        Source::Tile(Tile::AddCustom) => vec!["Add games".to_string(), format!("{ok} adds several at once, a whole folder, or your Playnite library")],
        Source::Tile(Tile::AddGames) => vec![format!("No {shelf} games yet"), format!("{ok} opens {shelf} settings to add a games folder")],
        Source::Tile(Tile::Surprise) => vec!["Shuffle".to_string(), "Lands on a random game".into()],
        Source::Steam { minutes, .. } => vec!["Steam".to_string(), played(*minutes), size(g.size_bytes)],
        // TODO: the playtime RustyShelf keeps for the games it starts itself (the Electron app's history)
        Source::Pc(pc) => vec![source_name(pc).to_string(), if g.not_installed { "Not installed".into() } else { played(0) }, size(g.size_bytes)],
        Source::App { .. } => vec!["Streaming app".to_string()],
        Source::Rom => vec![
            g.region.clone(),
            g.ext.to_uppercase(),
            size(g.size_bytes),
            if g.discs.len() > 1 { format!("{} discs", g.discs.len()) } else { String::new() },
            if !g.art.manual.is_empty() || g.art.manual_pdf.is_some() { "Manual".into() } else { String::new() },
        ],
    };
    parts.into_iter().filter(|p| !p.is_empty()).collect()
}

/// The keys the bar shows: for the keyboard, and for a pad.
const KEYS: [(&[&str], &str); 13] = [
    (&["Z", "C"], "Letter"),
    (&["↑", "↓"], "System"),
    (&["F"], "Flip"),
    (&["V"], "Inspect"),
    (&["H"], "♥ Favorite"),
    (&["X"], "Hide"),
    (&["I"], "Details"),
    (&["Enter"], "Play"),
    (&["R"], "Shuffle"),
    (&["/"], "Find"),
    (&["G"], "Sort"),
    (&["S"], "Settings"),
    (&["Esc"], "Quick menu"),
];
/// the keys kept large on the shelf, the rest said quietly beside them
const MAIN_KEYS: [&str; 6] = ["Play", "Install", "Details", "Details · hold Hide", "Quick menu", "Sort · Settings"];
/// (the pad's buttons by `pads::cap`'s keys)
const PAD_KEYS: [(&[&str], &str); 9] = [
    (&["L1", "R1"], "Letter"),
    (&["L2", "R2"], "System"),
    (&["tri"], "Flip · hold ♥"),
    (&["R3"], "Inspect"),
    (&["sq"], "Details · hold Hide"),
    (&["x"], "Play"),
    (&["L3"], "Shuffle · hold Find"),
    (&["☰"], "Sort · Settings"),
    (&["o"], "Back"),
];

/// The date and the time as the Electron app's clock writes them in English: "Sat, Nov 14" and "5:16 PM" (or
/// "17:16").
pub fn clock(now: chrono::DateTime<chrono::Local>, day_too: bool, twenty_four: bool) -> (String, String) {
    let date = if day_too { now.format("%a, %b %-d").to_string() } else { String::new() };
    (date, if twenty_four { now.format("%H:%M").to_string() } else { now.format("%-I:%M %p").to_string() })
}

/// What's written: the console's count, the clock, the chosen game and any message.
pub fn update(
    lib: Res<LibraryRes>,
    cursor: Res<Cursor>,
    stage: Res<Stage>,
    playing: Res<Playing>,
    toast: Res<Toast>,
    time: Res<Time>,
    settings: Res<crate::settings::Settings>,
    prompts: Res<Prompts>,
    surprise: Res<crate::play::Surprise>,
    cheevos: Res<crate::cheevos::Cheevos>,
    mona: Res<MonaSans>,
    face: Res<Face>,
    mut lines: Query<(&mut Text, &mut TextFont, &Line)>,
    mut info: Query<(&mut Node, &mut Visibility), (With<Info>, Without<NoticePill>)>,
    mut pill: Query<&mut Node, (With<NoticePill>, Without<Info>)>,
    (picker, inspect, mut sign): (Res<crate::coverpick::CoverPick>, Res<crate::shelf::Inspect>, Query<(&mut Node, &mut ImageNode), (With<NoticeIcon>, Without<NoticePill>, Without<Info>)>),
) {
    let [mut tag, mut count, mut counter, mut title, mut note] = [const { String::new() }; 5];
    let mut under: Vec<String> = Vec::new();
    match &lib.0 {
        LibraryState::Loading(_) => note = "Reading your games…".into(),
        LibraryState::Failed(e) => note = format!("Your settings couldn't be read ({e})."),
        LibraryState::Ready(l) if l.shelves.is_empty() => {
            title = "Nothing on the shelf yet".into();
            under = vec![format!("Connect your emulators and game folders in Settings ({})", if prompts.pad { settings.cap("☰") } else { "S" })];
        }
        LibraryState::Ready(l) => {
            let shelf = &l.shelves[cursor.shelf.min(l.shelves.len() - 1)];
            // the shelf's own cases are counted among its cases, not among its games, and so are games added to it
            let mixed = matches!(shelf.kind, rustyshelf_core::library::ShelfKind::Mixed);
            let own = |i: usize| mixed || shelf.from.get(i).is_none_or(|f| *f == shelf.id);
            let (cases, n) = (shelf.games.len(), shelf.games.iter().enumerate().filter(|(i, g)| !matches!(g.source, Source::Tile(_)) && own(*i)).count());
            let pc = matches!(shelf.kind, rustyshelf_core::library::ShelfKind::Pc);
            let what = if shelf.id == "media" { if n == 1 { "app" } else { "apps" } } else if pc { "installed" } else if n == 1 { "game" } else { "games" };
            count = format!("{n} {what}").to_uppercase();
            tag = looks::wordmark(&shelf.id).map_or(String::new(), |w| w.1.to_uppercase());
            match shelf.games.get(cursor.game) {
                Some(g) => {
                    let ok = if prompts.pad { pads::button_word(true, settings.glyphs(), settings.swap()) } else { "Enter" };
                    // the Surprise me case shows the game it landed on
                    let picked = surprise.on(&shelf.id).filter(|_| g.source == Source::Tile(Tile::Surprise)).and_then(|i| shelf.games.get(i));
                    title = picked.map_or(&g.title, |p| &p.title).clone();
                    counter = format!("{} / {cases}", cursor.game + 1);
                    under = match picked {
                        Some(p) => [format!("Surprise pick · {}", shelf.name)].into_iter().chain(meta(p, &shelf.name, ok).into_iter().take(2)).chain([format!("{} rolls again", if prompts.pad { pads::pad_word("L3", settings.glyphs()) } else { "R" })]).collect(),
                        None => meta(g, &shelf.name, ok),
                    };
                    // on Home, All or a collection: the shelf it's from first
                    let own = l.own_shelf(shelf, cursor.game);
                    if let Some(own) = own {
                        under.insert(0, own.name.clone());
                    }
                    if let Some(mark) = cheevos.mark(&own.unwrap_or(shelf).id, &picked.unwrap_or(g).title) {
                        under.push(mark);
                    }
                }
                None => {
                    title = "No games match this filter".into();
                    under = vec![format!("Press {} to change the filter", if prompts.pad { pads::pad_word("menu", settings.glyphs()) } else { "G" })];
                }
            }
        }
    }
    let mut icon = "";
    if let Some(p) = &playing.title {
        note = if playing.is_starting() { format!("Starting {p}…") } else { format!("Playing {p}. The shelf comes back when it closes.") };
        icon = "resume";
    }
    if time.elapsed_secs() < toast.until {
        note = toast.text.clone();
        icon = toast.icon;
    }
    if let Ok((mut node, mut img)) = sign.single_mut() {
        let want = if icon.is_empty() { Display::None } else { Display::Flex };
        if node.display != want {
            node.display = want;
        }
        let h = crate::icons::get(icon, crate::icons::Tone::Dark);
        if img.image != h {
            img.image = h;
        }
    }
    // (the quick menu lies over the top right corner)
    let (date, hour) = match settings.clock().filter(|_| !settings.panels.is_open()) {
        Some((day_too, twenty_four)) => clock(chrono::Local::now(), day_too, twenty_four),
        None => Default::default(),
    };
    if settings.panels.is_open() {
        counter.clear();
    }
    let under = under.join("  ·  ");
    for (mut text, mut font, line) in &mut lines {
        let want = match line {
            Line::Tag => &tag,
            Line::Count => &count,
            Line::Date => &date,
            Line::Time => &hour,
            Line::Counter => &counter,
            Line::Title => &title,
            Line::Meta => &under,
            Line::Notice => &note,
        };
        if text.0 != *want {
            text.0 = want.clone();
            // Mona Sans has the Latin letters only: a line with anything else is set in the font with more
            let (weight, size) = match line {
                Line::Title => (500, 38.0),
                Line::Meta => (400, 13.0),
                Line::Notice => (600, 13.0),
                _ => (0, 0.0),
            };
            if weight > 0 {
                let latin = want.chars().all(|c| (c as u32) < 0x250 || matches!(c, '·' | '…' | '–' | '—' | '‘' | '’' | '“' | '”' | '★'));
                let shown = font.font_size;
                *font = if !latin { TextFont::default().with_font(face.0.clone()) } else if matches!(line, Line::Title) { mona.wide(weight, size) } else { mona.font(weight, size) };
                font.font_size = if matches!(line, Line::Notice) { FontSize::Px(size) } else { shown };
            }
        }
        // the title: 3% of the window's width, 22 to 44 pixels; the line under it 1%, 11 to 14
        let size = match line {
            Line::Title => Some((stage.w * 0.03).clamp(22.0, 44.0)),
            Line::Meta => Some((stage.w * 0.01).clamp(11.0, 14.0)),
            _ => None,
        };
        if let Some(size) = size.map(FontSize::Px).filter(|s| *s != font.font_size) {
            font.font_size = size;
        }
    }
    if let Ok(mut pill) = pill.single_mut() {
        let want = if note.is_empty() { Display::None } else { Display::Flex };
        if pill.display != want {
            pill.display = want;
        }
    }
    if let Ok((mut node, mut seen)) = info.single_mut() {
        let top = px(stage.h * 0.42 + stage.bh / 2.0 + stage.h * 0.08);
        if node.top != top {
            node.top = top;
        }
        // (the quick menu takes the game's line away as the shelf steps aside; Inspect, as the case comes up over it)
        seen.set_if_neq(if settings.open || settings.panels.is_open() || picker.is_open() || inspect.on { Visibility::Hidden } else { Visibility::Inherited });
    }
}

/// The consoles' names lettered in their colours, painted off the frame: every shelf's once the library is in, so a
/// shelf change only shows a picture that's ready.
#[derive(Resource)]
pub struct Wordmarks {
    ask: std::sync::mpsc::Sender<(String, String, String, f32)>,
    done: Mutex<Receiver<(String, rustyshelf_core::drawn::Picture)>>,
    made: std::collections::HashMap<String, Handle<Image>>,
    asked: std::collections::HashSet<String>,
    /// the window width the pictures were asked for
    width: f32,
}

impl Default for Wordmarks {
    fn default() -> Self {
        let (ask, done) = crate::threads::worker(false, |(key, id, name, w): (String, String, String, f32)| {
            Some((key, rustyshelf_core::drawn::wordmark(looks::wordmark(&id).map_or(name.as_str(), |w| w.0), looks::lettering(&id), w, 2.0)))
        });
        Wordmarks { ask, done, made: Default::default(), asked: Default::default(), width: 0.0 }
    }
}

impl Wordmarks {
    fn want(&mut self, id: &str, name: &str, w: f32) -> String {
        let key = format!("{id}|{name}|{w}");
        if self.asked.insert(key.clone()) {
            let _ = self.ask.send((key.clone(), id.to_string(), name.to_string(), w));
        }
        key
    }
}

/// The console's name lettered in its colours, and the consoles' tabs with the chosen one on white.
pub fn top(
    mut commands: Commands,
    lib: Res<LibraryRes>,
    cursor: Res<Cursor>,
    stage: Res<Stage>,
    mona: Res<MonaSans>,
    mut images: ResMut<Assets<Image>>,
    mut word: Query<(&mut ImageNode, &mut Node), With<Word>>,
    lit: Res<crate::shelf::Lit>,
    mut tabs: Query<(Entity, &mut BackgroundColor, &mut BorderColor), (With<Tabs>, Without<Tab>)>,
    mut tab: Query<(Entity, &Tab, &mut BorderColor)>,
    (mut faded, below, settings): (Query<(&Faded, Option<&mut TextColor>, Option<&mut BackgroundColor>, Option<&mut ImageNode>), (Without<Tabs>, Without<Word>)>, Query<&Children>, Res<crate::settings::Settings>),
    mut shown: Local<(String, String)>,
    mut logos: Local<(u32, std::collections::HashMap<String, Option<Handle<Image>>>)>,
    mut marks: ResMut<Wordmarks>,
) {
    let (shelves, id, name): (Vec<(String, String)>, String, String) = match &lib.0 {
        LibraryState::Ready(l) if !l.shelves.is_empty() => {
            let shelf = &l.shelves[cursor.shelf.min(l.shelves.len() - 1)];
            (l.shelves.iter().map(|s| (s.id.clone(), s.name.clone())).collect(), shelf.id.clone(), shelf.name.clone())
        }
        _ => Default::default(),
    };
    if let (LibraryState::Ready(l), true) = (&lib.0, marks.width != stage.w && stage.w > 0.0) {
        marks.width = stage.w;
        // the shelf in view first, then the rest
        marks.want(&id, &name, stage.w);
        for s in &l.shelves {
            marks.want(&s.id, &s.name, stage.w);
        }
    }
    let came: Vec<_> = marks.done.lock().map(|d| d.try_iter().collect()).unwrap_or_default();
    for (key, p) in came {
        marks.made.insert(key, images.add(to_image(p.width, p.height, p.rgba)));
    }
    let wanted = if id.is_empty() { String::new() } else { marks.want(&id, &name, stage.w) };
    if id.is_empty() {
        shown.0.clear();
        if let Ok((mut image, _)) = word.single_mut() {
            image.color = Color::NONE;
        }
    } else if shown.0 != wanted {
        if let Ok((mut image, mut node)) = word.single_mut() {
            match marks.made.get(&wanted).and_then(|h| Some((h.clone(), images.get(h)?.size()))) {
                Some((handle, size)) => {
                    shown.0 = wanted;
                    // the glow's room round the letters hangs outside the bar's own lines
                    (node.width, node.height, node.margin) = (px(size.x as f32 / 2.0), px(size.y as f32 / 2.0), UiRect::all(px(-rustyshelf_core::drawn::WORD_ROOM)));
                    image.image = handle;
                    image.color = Color::WHITE;
                }
                // (not painted yet: nothing rather than the last shelf's name)
                None => image.color = Color::NONE,
            }
        }
    }
    let look = settings.tab_look();
    // a lettered tab is drawn once its shelf's lettering is painted
    let painted = if look == "lettering" { marks.made.len() } else { 0 };
    let all = format!("{look}\u{2}{painted}\u{2}{}\u{2}{}", settings.logo_gen(), shelves.iter().map(|s| format!("{}\u{3}{}", s.0, s.1)).collect::<Vec<_>>().join("\u{1}"));
    if shown.1 != all {
        shown.1 = all;
        if look == "logo" {
            if logos.0 != settings.logo_gen() {
                *logos = (settings.logo_gen(), Default::default());
            }
            for (sid, _) in &shelves {
                logos.1.entry(sid.clone()).or_insert_with(|| settings.console_logo(sid).and_then(|f| logo_picture(&f)).map(one_ink).map(|(w, h, px)| images.add(to_image(w, h, px))));
            }
        }
        if let Ok((bar, ..)) = tabs.single() {
            commands.entity(bar).despawn_related::<Children>().with_children(|b| {
                for (i, (sid, name)) in shelves.iter().enumerate() {
                    let console = rustyshelf_core::systems::systems().console(sid).is_some();
                    b.spawn((
                        Tab(i),
                        Node { padding: UiRect::new(px(10), px(10), px(5), px(4)), margin: UiRect::horizontal(px(2)), border: UiRect::bottom(px(3)), column_gap: px(6), align_items: AlignItems::Center, flex_shrink: 0.0, ..default() },
                        BackgroundColor(Color::NONE),
                        BorderColor::all(Color::NONE),
                    ))
                    .with_children(|t| {
                        if !console {
                            t.spawn((Faded::Picture(Color::WHITE), crate::icons::node(shelf_icon(sid), crate::icons::Tone::Ink, px(14))));
                            t.spawn((Faded::Text(INK), Text::new(name.clone()), mona.font(600, 12.0), TextColor(INK_DIM)));
                            return;
                        }
                        if let Some(Some(logo)) = logos.1.get(sid).filter(|_| look == "logo") {
                            let size = images.get(logo).map_or(Vec2::ONE, |i| i.size().as_vec2());
                            t.spawn((Faded::Picture(Color::WHITE), Node { height: px(18), width: px(18.0 * size.x / size.y.max(1.0)), ..default() }, ImageNode::new(logo.clone())));
                            return;
                        }
                        if look == "lettering" {
                            let key = marks.want(sid, name, stage.w);
                            if let Some((h, size)) = marks.made.get(&key).and_then(|h| Some((h.clone(), images.get(h)?.size().as_vec2()))) {
                                // the painting has room round the letters for their glow
                                let tall = 22.0;
                                t.spawn((Faded::Picture(Color::WHITE), Node { height: px(tall), width: px(tall * size.x / size.y.max(1.0)), margin: UiRect::vertical(px(-4)), ..default() }, ImageNode::new(h)));
                                return;
                            }
                        }
                        let look = rustyshelf_core::looks::look(sid);
                        let colour = |c: [f32; 4]| Color::srgba(c[0], c[1], c[2], c[3]);
                        match look.band.as_ref().or(look.spine_band.as_ref()) {
                            Some(band) => {
                                t.spawn((Faded::Fill(colour(band.bg)), Node { padding: UiRect::axes(px(7), px(3)), border_radius: BorderRadius::all(px(4)), ..default() }, BackgroundColor(colour(band.bg))))
                                    .with_children(|c| {
                                        c.spawn((Faded::Text(colour(band.fg)), Text::new(band.label.to_uppercase()), mona.font(800, 10.0), TextColor(colour(band.fg)), LetterSpacing::Px(0.6)));
                                    });
                            }
                            None => {
                                t.spawn((Faded::Text(INK), Text::new(name.clone()), mona.font(600, 12.0), TextColor(INK_DIM)));
                            }
                        }
                    });
                }
            });
        }
    }
    // the bar takes the colour of the glow behind the shelf (setup.css: color-mix of the glow at .62 and the glass)
    if let Ok((_, mut bg, mut border)) = tabs.single_mut() {
        let glow = Color::hsl(lit.glow.rem_euclid(360.0), 0.95, 0.62).to_srgba();
        let mix = |part: f32, with: [f32; 4]| {
            let (a, b) = (part * 0.62, (1.0 - part) * with[3]);
            Color::srgba((a * glow.red + b * with[0]) / (a + b), (a * glow.green + b * with[1]) / (a + b), (a * glow.blue + b * with[2]) / (a + b), a + b)
        };
        let (want, edge) = (mix(0.3, [8.0 / 255.0, 10.0 / 255.0, 20.0 / 255.0, 0.4]), mix(0.45, [1.0, 1.0, 1.0, 0.1]));
        if bg.0 != want {
            bg.0 = want;
            *border = BorderColor::all(edge);
        }
    }
    for (e, t, mut line) in &mut tab {
        let on = t.0 == cursor.shelf;
        let want = if on { crate::style::accent() } else { Color::NONE };
        if line.bottom != want {
            *line = BorderColor::all(want);
        }
        for part in below.iter_descendants(e) {
            let Ok((faded, text, back, image)) = faded.get_mut(part) else { continue };
            let fade = |full: &Color| if on { *full } else { full.with_alpha(full.alpha() * 0.35) };
            match faded {
                Faded::Text(full) => {
                    if let Some(mut c) = text.filter(|c| c.0 != fade(full)) {
                        c.0 = fade(full);
                    }
                }
                Faded::Fill(full) => {
                    if let Some(mut c) = back.filter(|c| c.0 != fade(full)) {
                        c.0 = fade(full);
                    }
                }
                Faded::Picture(full) => {
                    if let Some(mut c) = image.filter(|c| c.color != fade(full)) {
                        c.color = fade(full);
                    }
                }
            }
        }
    }
}

/// The icon of a shelf that isn't a console's.
fn shelf_icon(id: &str) -> &'static str {
    match id {
        "home" => "home",
        "all" => "grid",
        "favorites" => "fav",
        "pc" => "pc",
        "custom" => "custom",
        "ports" => "ports",
        "media" => "tv",
        "streaming" | "moonlight" => "stream",
        _ => "collection",
    }
}

/// A logo file as (width, height, RGBA), 64px tall at most.
fn logo_picture(f: &std::path::Path) -> Option<(u32, u32, Vec<u8>)> {
    if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
        let text = std::fs::read_to_string(f).ok()?;
        let p = rustyshelf_core::cssbg::svg(&text, 256, 64)?;
        return Some((p.width, p.height, p.rgba));
    }
    crate::loading::decode(f, 64)
}

/// A logo with a see-through ground drawn in one light ink, as the tabs' words are: official logos are often dark
/// or in colours that vanish on the bar.
fn one_ink((w, h, mut px): (u32, u32, Vec<u8>)) -> (u32, u32, Vec<u8>) {
    if px.as_chunks::<4>().0.iter().any(|p| p[3] < 200) {
        for p in px.as_chunks_mut::<4>().0 {
            p[..3].copy_from_slice(&[243, 245, 251]);
        }
    }
    (w, h, px)
}

/// A key's caps and what it does: large in the pill, small and quiet beside it.
fn key_hint(b: &mut ChildSpawnerCommands, font: &dyn Fn(&str, u32, f32) -> TextFont, caps: &[&str], label: &str, big: bool) {
    let (cap_size, label_size, ink) = if big { (12.0, 14.0, INK) } else { (10.0, 12.0, INK_DIM) };
    b.spawn(Node { padding: UiRect::axes(px(if big { 10 } else { 6 }), px(5)), column_gap: px(7), align_items: AlignItems::Center, ..default() }).with_children(|hint| {
        hint.spawn(Node { column_gap: px(3), ..default() }).with_children(|row| {
            for cap in caps {
                // Play's key in the accent
                let first = big && matches!(label, "Play" | "Install");
                row.spawn((
                    Node { min_width: px(if big { 26 } else { 22 }), height: px(if big { 22 } else { 18 }), padding: UiRect::horizontal(px(5)), border: UiRect::all(px(1)), border_radius: BorderRadius::all(px(6)), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() },
                    BackgroundColor(if first { crate::style::accent() } else { Color::NONE }),
                    BorderColor::all(if first { crate::style::accent() } else { Color::srgba(1.0, 1.0, 1.0, if big { 0.55 } else { 0.35 }) }),
                    children![(Text::new(*cap), font(cap, 600, cap_size), TextColor(if first { ON_PAPER } else { ink }))],
                ));
            }
        });
        hint.spawn(Node { column_gap: px(4), align_items: AlignItems::Center, ..default() }).with_children(|words| {
            for (i, part) in label.split('♥').enumerate() {
                if i > 0 {
                    let (n, img) = crate::icons::node("fav", crate::icons::Tone::Ink, px(label_size));
                    words.spawn((n, img.with_color(ink)));
                }
                let part = part.trim();
                if !part.is_empty() {
                    words.spawn((Text::new(part.to_string()), font(part, if big { 600 } else { 500 }, label_size), TextColor(ink)));
                }
            }
        });
    });
}

/// The keys' bar: it follows what was pressed last, the keyboard's keys or the pad's.
/// A controller's id as a browser writes one, for `pads::pad_info`: its name, then its maker and model. A pad
/// Windows shows as an Xbox 360 one (what Steam Input and DS4Windows make of any pad), or without a maker, is
/// an XInput pad there.
fn pad_id(pad: &Gamepad, name: Option<&Name>) -> String {
    let name = name.map_or("", Name::as_str);
    match (pad.vendor_id(), pad.product_id()) {
        (Some(v), Some(p)) if (v, p) != (0x045e, 0x028e) => format!("{name} (Vendor: {v:04x} Product: {p:04x})"),
        _ if cfg!(windows) => format!("{name} (XInput)"),
        _ => name.to_string(),
    }
}

pub fn hints(
    mut commands: Commands,
    lib: Res<LibraryRes>,
    mut settings: ResMut<crate::settings::Settings>,
    mona: Res<MonaSans>,
    face: Res<Face>,
    keys: Res<ButtonInput<KeyCode>>,
    gamepads: Query<(Entity, &Gamepad, Option<&Name>)>,
    mut prompts: ResMut<Prompts>,
    mut bar: Query<(Entity, &mut Visibility), With<Hints>>,
    mut styled: Local<Option<(String, pads::Glyphs)>>,
    mut shown: Local<Option<(bool, pads::Glyphs, bool, bool, u32)>>,
    inspect: Res<crate::shelf::Inspect>,
    picker: Res<crate::coverpick::CoverPick>,
    cursor: Res<Cursor>,
) {
    // the phone's remote isn't a controller of its own: the prompts stay those of the pad there is
    let own = |name: Option<&Name>| name.is_none_or(|n| n.as_str() != crate::phone::REMOTE);
    // a stick pushed counts as much as a button
    let moved = |p: &Gamepad| p.left_stick().length() > 0.5 || p.right_stick().length() > 0.5 || p.get_just_pressed().next().is_some();
    let used = gamepads.iter().find(|(_, p, _)| moved(p));
    if keys.get_just_pressed().next().is_some() {
        (prompts.pad, prompts.keyed) = (false, true);
    } else if let Some((pad, _, name)) = used {
        prompts.pad = true;
        if own(name) {
            prompts.in_use = Some(pad);
        }
    } else if !prompts.keyed && !prompts.pad && gamepads.iter().any(|(_, _, n)| own(n)) {
        // a controller there and no key pressed yet: its buttons from the start
        prompts.pad = true;
    }
    settings.set_pad_prompts(prompts.pad);
    // the real controllers plugged in, asked for again whenever one comes or goes
    let count = gamepads.iter().count();
    if count != prompts.pads && prompts.asking.is_none() {
        prompts.pads = count;
        prompts.asking = Some(Later::spawn(pads::list));
    }
    if let Some(real) = prompts.asking.as_ref().and_then(Later::poll) {
        (prompts.asking, prompts.real) = (None, real);
    }
    // (before any press, the first controller there is)
    if let Some((_, pad, name)) = prompts.in_use.and_then(|e| gamepads.get(e).ok()).or_else(|| gamepads.iter().find(|(_, _, n)| own(*n))) {
        // (the name is matched once per controller, not every frame)
        let id = pad_id(pad, name);
        if styled.as_ref().is_none_or(|s| s.0 != id) {
            let style = pads::style_of(&id, &prompts.real);
            *styled = Some((id, style));
        }
        let style = styled.as_ref().map_or(settings.pad_auto, |s| s.1);
        if settings.pad_auto != style {
            settings.pad_auto = style;
        }
    }
    let Ok((bar, mut seen)) = bar.single_mut() else { return };
    let any = matches!(&lib.0, LibraryState::Ready(l) if !l.shelves.is_empty());
    seen.set_if_neq(if settings.open || settings.panels.is_open() || picker.is_open() || inspect.on || !any { Visibility::Hidden } else { Visibility::Inherited });
    // a game owned but not installed: Play installs it
    let install = match &lib.0 {
        LibraryState::Ready(l) => l.shelves.get(cursor.shelf).and_then(|s| s.games.get(cursor.game)).is_some_and(|g| matches!(&g.source, Source::Pc(pc) if pc.source == "playnite")),
        _ => false,
    };
    let now = (prompts.pad, settings.glyphs(), settings.swap(), install, crate::style::accent_gen() ^ (crate::bindings::gen() << 16));
    if *shown == Some(now) {
        return;
    }
    *shown = Some(now);
    let play = |label: &'static str| if install && label == "Play" { "Install" } else { label };
    let list: Vec<(Vec<&str>, &str)> = if prompts.pad { PAD_KEYS.iter().map(|(caps, label)| (caps.iter().map(|c| settings.cap(crate::bindings::shown_button(*c))).collect(), play(*label))).collect() } else { KEYS.iter().map(|(caps, label)| (caps.iter().map(|c| crate::bindings::shown_key(*c)).collect(), play(*label))).collect() };
    // the arrows and the heart aren't in Mona Sans
    let font = |text: &str, weight: u32, size: f32| if text.is_ascii() { mona.font(weight, size) } else { TextFont::from_font_size(FontSize::Px(size)).with_font(face.0.clone()) };
    let (main, rest): (Vec<_>, Vec<_>) = list.iter().partition(|(_, label)| MAIN_KEYS.contains(label));
    commands.entity(bar).despawn_related::<Children>().with_children(|b| {
        b.spawn(Node { flex_wrap: FlexWrap::Wrap, flex_shrink: 1.0, max_width: percent(64), row_gap: px(2), ..default() }).with_children(|quiet| {
            for (caps, label) in &rest {
                key_hint(quiet, &font, caps, label, false);
            }
        });
        b.spawn((
            Node { flex_shrink: 0.0, padding: UiRect::axes(px(8), px(6)), column_gap: px(4), border: UiRect::all(px(1)), border_radius: BorderRadius::MAX, ..default() },
            BackgroundColor(crate::style::GLASS),
            BorderColor::all(crate::style::GLASS_EDGE),
        ))
        .with_children(|pill| {
            for (caps, label) in &main {
                key_hint(pill, &font, caps, label, true);
            }
        });
    });
}
