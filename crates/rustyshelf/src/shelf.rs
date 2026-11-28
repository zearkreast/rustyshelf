// Based on Boxshelf by sassiestrhihno (https://github.com/sassiestrhihno/boxshelf-source, GPL-3.0): the shelf is laid
// out as Boxshelf's renderer/app.js (measure, place) and renderer/style.css lay it out, as RustyShelf has them.
//! The shelf: the chosen game's case forward in the middle, the rest in two angled stacks beside it, over the
//! theme's backdrop. Everything is measured in the Electron app's CSS pixels, seen through its perspective.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use bevy::asset::RenderAssetUsages;
use bevy::camera::{ClearColorConfig, SubCameraView};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use rustyshelf_core::drawn::Picture;
use rustyshelf_core::looks::{self, Rgba};
use rustyshelf_core::scanner::{Source, Tile};
use rustyshelf_core::themefx as themes_fx;
use rustyshelf_core::themes;

use crate::loading::{to_image, Art, ArtLoader, LibraryRes, LibraryState};
use crate::threads::Later;

/// How far the eye is from the shelf, and how far down the window it looks (style.css: #scene's perspective).
const EYE: f32 = 1800.0;
const EYE_Y: f32 = 0.42;
/// how far a printed sheet sits off the case under it, for the case's height
const SKIN: f32 = 0.0008;
/// cases further from the chosen one than this aren't shown (app.js WIN, less the two that fade)
const IN_VIEW: usize = 13;
/// cases this near the chosen one wear their pictures (a few past those shown, so a step along finds them on); one
/// further than `BARE` gives them back, so a long shelf holds a few dozen on the card
const DRESSED: usize = IN_VIEW + 8;
const BARE: usize = IN_VIEW + 16;
/// seconds a case takes to its place, and to turn round (style.css: .slot and .box)
const SLIDE: f32 = 0.55;
const TURN: f32 = 0.75;
/// how much of a cover shows again under the chosen case, and how strongly at its top (setup.css: the front's
/// -webkit-box-reflect)
const MIRRORED: f32 = 0.42;
/// (.3 in the browser: a light picture over the dark floor is this strong in linear light)
const MIRROR_TOP: f32 = 0.11;
/// White blended in linear light comes out stronger than a browser's: this much of a CSS white's alpha looks the
/// same over a cover.
const WHITE: f32 = 0.7;

/// Which game is chosen, on which shelf.
#[derive(Resource)]
pub struct Cursor {
    pub shelf: usize,
    pub game: usize,
    /// the shelf whose boxes are standing now
    pub built: Option<usize>,
    /// the chosen case shows its back
    pub flipped: bool,
    /// a shelf just come to: its first game is chosen (past the shelf's own cases) when it's stood up
    pub land: bool,
}

impl Default for Cursor {
    fn default() -> Self {
        Cursor { shelf: 0, game: 0, built: None, flipped: false, land: true }
    }
}

/// The hue the floor, the halo and the tabs are lit in: the theme's, for the shelf's colour under the chosen case.
#[derive(Resource, Default)]
pub struct Lit {
    pub glow: f32,
    /// the shelf's own colour there, before the theme turns it
    pub shelf: f32,
}

/// The window and a case on the shelf, in CSS pixels (app.js measure()).
#[derive(Resource, Clone, Copy, PartialEq, Default)]
pub struct Stage {
    pub w: f32,
    pub h: f32,
    pub bw: f32,
    pub bh: f32,
    pub bd: f32,
}

/// Where a case stands: across, toward the eye, and turned (degrees).
#[derive(Clone, Copy, PartialEq, Default)]
struct Place {
    x: f32,
    z: f32,
    ry: f32,
}

/// A value on its way from one number to another.
#[derive(Clone, Copy)]
pub struct Eased {
    from: f32,
    to: f32,
    since: f32,
}

impl Eased {
    fn at(v: f32) -> Eased {
        Eased { from: v, to: v, since: f32::MIN }
    }

    /// Where it is `now`, on a CSS cubic-bezier curve `seconds` long.
    fn now(&self, now: f32, seconds: f32, curve: [f32; 4]) -> f32 {
        self.from + (self.to - self.from) * bezier(curve, (now - self.since) / seconds)
    }

    fn head_for(&mut self, to: f32, here: f32, now: f32) {
        if to != self.to {
            *self = Eased { from: here, to, since: now };
        }
    }
}

#[derive(Component)]
pub struct Slot {
    pub index: usize,
    /// the game's own colour: its title's, then its cover's once that's loaded
    hue: f32,
    front_key: PathBuf,
    from: Place,
    to: Place,
    since: f32,
    /// how far round it's turned, in degrees
    turn: Eased,
    /// how dark the film over its cover is
    dim: Eased,
    front: Handle<StandardMaterial>,
    /// its cover again, in the floor, and the shape of the sheet both are on
    mirrored: Handle<StandardMaterial>,
    sheet: f32,
    glare: Handle<StandardMaterial>,
    /// its back and its spine's picture, asked for once it's chosen: each one's picture, and the sheet it goes on
    late: Vec<(Art, Sheet)>,
    /// those asked for since, given back with the rest once it's far off
    worn: Vec<(Art, Sheet)>,
    /// its cover (on its front and in the floor) and its painted spine, worn while it's near the chosen one
    near: Vec<(Art, Sheet)>,
    dressed: bool,
    inner: Inner,
}

/// What Inspect opens a case to: its width and depth and its printed sheet's size (for its height), its colours
/// and its console.
#[derive(Clone)]
struct Inner {
    w: f32,
    d: f32,
    sheet: Vec2,
    case: Rgba,
    side: Rgba,
    console: String,
}

/// The part of a case that turns round.
#[derive(Component)]
pub struct Turning;

/// Inspect: the chosen case held up to be turned and looked at from every side.
#[derive(Resource)]
pub struct Inspect {
    pub on: bool,
    /// how it's turned, in degrees: round, and tipped toward the eye
    yaw: f32,
    pitch: f32,
    /// how many times bigger it looks than when it's first held up, on its way to `zoom_to`
    zoom: f32,
    zoom_to: f32,
    /// how far it's moved aside when zoomed in, on its way to `pan_to`: at 1 (either way, across or up and down)
    /// its corner is in the middle
    pan: Vec2,
    pan_to: Vec2,
    /// how far it's held up, from 0 (on the shelf) to 1
    held: Eased,
    /// how far it's opened: its step, how far its lid is open and its disc (or cartridge) out, from 0 to 1
    step: Step,
    lid: Eased,
    out: Eased,
    /// how the disc out of its case is turned, in degrees: round, and tipped
    spin: Vec2,
    /// how far round it's turning to face the eye, on its own, as it opens
    face: Option<f32>,
    /// when Enter (or A) went down to play it, the disc out
    hold_since: Option<f32>,
    /// when the disc out was last nudged
    bump: f32,
    /// the opening before a game starts (Settings → Look → Opening): when it began, and how fast it plays
    opening: Option<(f32, f32)>,
    /// how far round the disc out has spun in its own plane, in degrees, as a drive spins it up
    whirl: f32,
    /// when the light that ends the opening began, and how fast it plays, until it's faded off the game
    curtain: Option<(f32, f32)>,
}

impl Default for Inspect {
    fn default() -> Self {
        Inspect {
            on: false,
            yaw: 0.0,
            pitch: 0.0,
            zoom: 1.0,
            zoom_to: 1.0,
            pan: Vec2::ZERO,
            pan_to: Vec2::ZERO,
            held: Eased::at(0.0),
            step: Step::Closed,
            lid: Eased::at(0.0),
            out: Eased::at(0.0),
            spin: Vec2::ZERO,
            face: None,
            hold_since: None,
            bump: f32::MIN,
            opening: None,
            whirl: 0.0,
            curtain: None,
        }
    }
}

/// The opening's moments, in seconds at its normal speed (romain167's boxshelf fork: lift, open, take out, spin up,
/// a burst of light into the game).
const OPEN_AT: f32 = 0.7;
const OUT_AT: f32 = 1.5;
const SPIN_FROM: f32 = 1.9;
const LIGHT_AT: f32 = 3.3;
/// the light: white over `LIGHT_UP`, then black over `LIGHT_DOWN`, when the game is asked for; it stays black
/// `LIGHT_HOLD` more and fades off over `LIGHT_OFF`
const LIGHT_UP: f32 = 0.35;
const LIGHT_DOWN: f32 = 0.35;
const LIGHT_HOLD: f32 = 0.8;
const LIGHT_OFF: f32 = 0.5;

/// What the opening asks for, this frame.
#[derive(Debug, PartialEq)]
enum Cue {
    Nothing,
    Open,
    TakeOut,
    Play,
}

/// How far a case held up is opened (app.js isp.state): shut, open, its disc (or cartridge) out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Closed,
    Open,
    Out,
}

/// What Enter (or A, or a click) does in Inspect.
#[derive(Debug, PartialEq)]
enum Advance {
    Opened,
    TookOut,
    /// the disc's out: a tap nudges it, held it plays
    Out,
    /// a case that doesn't open plays at once
    Play,
}

impl Inspect {
    /// Holds the chosen case up, as V does.
    pub fn hold(&mut self, now: f32) {
        if !self.on {
            let held = self.held.now(now, HOLD_UP, EASE);
            *self = Inspect { on: true, held: Eased { from: held, to: 1.0, since: now }, ..Inspect::default() };
        }
    }

    /// Starts the opening: the case is held up, then opens on its own (`speed` 1 normal, more is faster).
    fn start_opening(&mut self, now: f32, speed: f32) {
        self.hold(now);
        (self.opening, self.whirl, self.curtain) = (Some((now, speed.max(0.1))), 0.0, None);
    }

    /// One frame of the opening: what it asks for now. The disc spins up in its own plane, slow then about ten times
    /// faster; a cartridge only turns once, slowly.
    fn opening_step(&mut self, now: f32, dt: f32, cart: bool) -> Cue {
        let Some((since, speed)) = self.opening else { return Cue::Nothing };
        let t = (now - since) * speed;
        let cue = match self.step {
            Step::Closed if t >= OPEN_AT => Cue::Open,
            Step::Open if t >= OUT_AT => Cue::TakeOut,
            _ if t >= LIGHT_AT + LIGHT_UP + LIGHT_DOWN => Cue::Play,
            _ => Cue::Nothing,
        };
        if self.step == Step::Out && t >= SPIN_FROM {
            let p = ((t - SPIN_FROM) / (LIGHT_AT + LIGHT_UP - SPIN_FROM)).clamp(0.0, 1.0);
            if cart {
                self.spin.x = (self.spin.x + 360.0 / (LIGHT_AT - SPIN_FROM) * speed * dt).min(360.0);
            } else {
                self.whirl = (self.whirl + (120.0 + 1300.0 * p * p) * speed * dt).rem_euclid(360.0);
            }
        }
        if t >= LIGHT_AT && self.curtain.is_none() {
            self.curtain = Some((since + LIGHT_AT / speed, speed));
        }
        cue
    }

    /// The light over the screen now: how much it covers (0 to 1) and how white it is (1 white, 0 black).
    pub fn light(&self, now: f32) -> (f32, f32) {
        let Some((from, speed)) = self.curtain else { return (0.0, 0.0) };
        let t = (now - from) * speed;
        if t < LIGHT_UP {
            ((t / LIGHT_UP).powf(1.5), 1.0)
        } else if t < LIGHT_UP + LIGHT_DOWN {
            (1.0, 1.0 - (t - LIGHT_UP) / LIGHT_DOWN)
        } else if t < LIGHT_UP + LIGHT_DOWN + LIGHT_HOLD {
            (1.0, 0.0)
        } else {
            (1.0 - ((t - LIGHT_UP - LIGHT_DOWN - LIGHT_HOLD) / LIGHT_OFF).clamp(0.0, 1.0), 0.0)
        }
    }

    /// Puts it back on the shelf, as Esc does.
    pub fn put_down(&mut self, now: f32) {
        if self.on {
            let held = self.held.now(now, HOLD_UP, EASE);
            (self.on, self.held) = (false, Eased { from: held, to: 0.0, since: now });
            // (it lands shut, as it stands on the shelf)
            self.go_to(Step::Closed, now);
        }
    }

    fn go_to(&mut self, step: Step, now: f32) {
        self.step = step;
        self.hold_since = None;
        let (lid, out) = self.opened(now);
        self.lid.head_for(if step == Step::Closed { 0.0 } else { 1.0 }, lid, now);
        self.out.head_for(if step == Step::Out { 1.0 } else { 0.0 }, out, now);
    }

    /// How far its lid is open and its disc out, now.
    fn opened(&self, now: f32) -> (f32, f32) {
        (self.lid.now(now, LID, EASE_IN_OUT), self.out.now(now, LID, EASE_IN_OUT))
    }

    /// Enter: a case that `opens` opens, then its disc comes out (app.js ispAdvance).
    fn advance(&mut self, opens: bool, now: f32) -> Advance {
        if !opens {
            return Advance::Play;
        }
        let next = match self.step {
            Step::Closed => Step::Open,
            Step::Open => Step::Out,
            Step::Out => return Advance::Out,
        };
        self.go_to(next, now);
        (self.face, self.zoom_to, self.pan_to) = (Some(0.0), 1.0, Vec2::ZERO);
        if next == Step::Out {
            self.spin = Vec2::ZERO;
            Advance::TookOut
        } else {
            Advance::Opened
        }
    }

    /// Escape: the disc goes back in, the case shuts; false when it's shut already, for it to be put down
    /// (app.js ispBack).
    fn back(&mut self, now: f32) -> bool {
        let last = match self.step {
            Step::Out => Step::Open,
            Step::Open => Step::Closed,
            Step::Closed => return false,
        };
        self.go_to(last, now);
        true
    }

    /// Turns it toward `target` degrees round at Inspect's own speed; false once it's there.
    pub fn turn_toward(&mut self, target: f32, dt: f32) -> bool {
        let left = (target - self.yaw + 540.0).rem_euclid(360.0) - 180.0;
        if left.abs() < 0.5 {
            self.yaw = target.rem_euclid(360.0);
            return false;
        }
        self.yaw = (self.yaw + left.signum() * (SPIN * dt).min(left.abs())).rem_euclid(360.0);
        true
    }

    /// Brings it nearer by `steps` of the wheel (further when negative), each `ZOOM_STEP` times bigger
    /// (app.js ispZoom).
    fn zoom_by(&mut self, steps: f32) {
        self.zoom_to = (self.zoom_to * ZOOM_STEP.powf(steps)).clamp(ZOOM.0, ZOOM.1);
        // (zoomed out past its first size, it goes all the way out)
        if steps < 0.0 && self.zoom_to <= 0.9 {
            self.zoom_to = ZOOM.0;
        }
        if self.zoom_to <= 1.0 {
            self.pan_to = Vec2::ZERO;
        }
    }

    /// Moves it aside by `by` (see `pan`), only while it's zoomed in.
    fn pan_by(&mut self, by: Vec2) {
        self.pan_to = if self.zoom_to <= 1.0 { Vec2::ZERO } else { (self.pan_to + by).clamp(Vec2::NEG_ONE, Vec2::ONE) };
    }

    /// Turns the case by `by` degrees, round and tipped, or the disc when it's out.
    fn turn_by(&mut self, by: Vec2) {
        if by == Vec2::ZERO {
            return;
        }
        self.face = None;
        if self.step == Step::Out {
            self.spin = Vec2::new((self.spin.x + by.x).rem_euclid(360.0), (self.spin.y + by.y).clamp(-85.0, 85.0));
        } else {
            self.yaw = (self.yaw + by.x).rem_euclid(360.0);
            self.pitch = (self.pitch + by.y).clamp(-70.0, 70.0);
        }
    }

    /// Where it's held, for a case `bw` × `bh`: across, up and toward the eye, that last at least `clear` short of
    /// the eye's nearest.
    fn held_at(&self, bw: f32, bh: f32, clear: f32) -> Vec3 {
        let z = held_z(self.zoom, bw, clear);
        // (a little above the middle by the same on screen at any zoom)
        let shrink = (EYE - z) / (EYE - held_z(1.0, bw, 0.0));
        Vec3::new(self.pan.x * bw / 2.0, 0.13 * bh * shrink + self.pan.y * bh / 2.0, z)
    }
}

/// The eye's nearest: what's nearer isn't drawn.
const NEAR: f32 = 50.0;
/// How far toward the eye a case held up stands to look `zoom` times as big as at 1 (where it stands 1.75 of its
/// widths out), but at least `clear` short of `NEAR`.
fn held_z(zoom: f32, bw: f32, clear: f32) -> f32 {
    (EYE - (EYE - 1.75 * bw) / zoom).min(EYE - NEAR - clear)
}

/// seconds a case takes up into the hand and back
const HOLD_UP: f32 = 0.45;
/// seconds its lid takes to open or shut, and its disc to come out or go back
const LID: f32 = 0.6;
/// how far its lid opens, in degrees
const LID_OPEN: f32 = 160.0;
/// how far the disc out comes toward the eye, and how much bigger a disc and a cartridge grow (app.js), for the
/// case's height
const LIFT: f32 = 0.35;
const GROW: [f32; 2] = [0.55, 0.9];
/// seconds Enter is held, the disc out, to play (app.js holdTick)
const HOLD_TO_PLAY: f32 = 0.8;
/// seconds the chosen cover's rim light takes to fade out or back in
const RIM_FADE: f32 = 0.3;
/// degrees a second a held direction turns the case
const SPIN: f32 = 150.0;
/// Inspect's furthest and nearest, and how much nearer each step of the wheel or a key brings it (app.js ispZoom)
const ZOOM: (f32, f32) = (0.88, 3.0);
const ZOOM_STEP: f32 = 1.12;
/// steps a second a held key or a trigger pulled all the way zooms
const ZOOM_HELD: f32 = 6.0;
/// how far (see `Inspect::pan`) a held key or a stick moves it a second
const PAN_SPEED: f32 = 1.2;
/// degrees a pixel of a drag turns it, round and tipped
const DRAG: Vec2 = Vec2::new(0.35, 0.3);
/// seconds between a double-click's clicks, and pixels a click may move and still be one
const DOUBLE_CLICK: f32 = 0.4;
const CLICK_SLOP: f32 = 6.0;

#[derive(Component)]
pub struct InspectKeys;

/// The mouse in Inspect: the last click on the shelf (when, and how far the pointer has moved since), and the left
/// button held down in Inspect (how far it has dragged).
#[derive(Default)]
pub struct InspectMouse {
    click: Option<(f32, f32)>,
    drag: Option<f32>,
}

/// Inspect's keys: V or the right stick's click (or a double-click) holds the chosen case up; the arrows, the right
/// stick or a drag turn it, F shows its other side, Page Up and Page Down (or the triggers, or the wheel) zoom, and
/// zoomed in W A S D or the left stick move it; M reads its manual, Enter plays it, Escape (or a right-click) puts it
/// back.
pub fn inspect(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    (mouse, motion, scroll): (Res<ButtonInput<MouseButton>>, Res<bevy::input::mouse::AccumulatedMouseMotion>, Res<bevy::input::mouse::AccumulatedMouseScroll>),
    lib: Res<LibraryRes>,
    cursor: Res<Cursor>,
    playing: Res<crate::play::Playing>,
    mut settings: ResMut<crate::settings::Settings>,
    mut sounds: ResMut<crate::sound::Sounds>,
    mut inspect: ResMut<Inspect>,
    mut hint: Query<(&mut Visibility, &mut Text), With<InspectKeys>>,
    reader: Res<crate::reader::Reader>,
    mut pointer: Local<InspectMouse>,
) {
    let (now, dt) = (time.elapsed_secs(), time.delta_secs());
    // (its manual is open over it, or was until this frame's key; or the Home menu is up: the keys are theirs)
    if reader.is_open() || settings.keys_taken {
        pointer.drag = None;
        return;
    }
    // the chosen game, and the shelf whose case it has
    let here = match &lib.0 {
        LibraryState::Ready(l) => l.shelves.get(cursor.shelf).and_then(|s| Some((s.games.get(cursor.game)?, l.own_shelf(s, cursor.game).unwrap_or(s)))),
        _ => None,
    };
    let manual = here.map(|(g, _)| g.art.manual.clone()).filter(|m| !m.is_empty());
    let pad = |b: GamepadButton| pads.iter().any(|p| p.just_pressed(b));
    let (confirm, back) = settings.confirm();
    let game = here.is_some_and(|(g, _)| !matches!(g.source, Source::Tile(_)));
    // (a Steam, store or added game's case, and a media app's, doesn't open)
    let opens = here.is_some_and(|(g, _)| g.source == Source::Rom);
    let media = here.map_or_else(|| "disc".into(), |(_, s)| looks::media_word_lower(&s.id));
    let toggle = keys.just_pressed(crate::bindings::key(crate::bindings::INSPECT)) || pad(crate::bindings::button(crate::bindings::P_INSPECT));
    // (the quick menu's or Details' Inspect: they closed on the key that chose it)
    let asked = std::mem::take(&mut settings.inspect_asked);
    // a game asked to start with its opening: it plays here, then the game is asked for again
    if std::mem::take(&mut settings.opening_asked) && !inspect.on {
        match settings.opening().filter(|_| game && opens && playing.title.is_none()) {
            Some(speed) => {
                inspect.start_opening(now, speed);
                sounds.play("open", 1);
            }
            None => settings.play = game,
        }
    }
    if !inspect.on {
        pointer.drag = None;
        let bare = !settings.open && !settings.panels.is_open() && !settings.just_closed;
        let mut double = false;
        if let Some((at, moved)) = &mut pointer.click {
            *moved += motion.delta.length();
            if now - *at > DOUBLE_CLICK || *moved > CLICK_SLOP {
                pointer.click = None;
            }
        }
        if mouse.just_pressed(MouseButton::Left) {
            double = pointer.click.take().is_some();
            if !double {
                pointer.click = Some((now, 0.0));
            }
        }
        let keyed = (toggle || double) && bare;
        if (keyed || asked) && game && !settings.open && playing.title.is_none() {
            inspect.hold(now);
            sounds.play("open", 1);
        }
    } else if let Some((_, speed)) = inspect.opening {
        // the opening plays by itself; any key, button or click skips to the game
        settings.keys_taken = true;
        pointer.click = None;
        let skip = keys.get_just_pressed().next().is_some() || pads.iter().any(|p| p.get_just_pressed().next().is_some()) || mouse.just_pressed(MouseButton::Left);
        let cue = inspect.opening_step(now, dt, media != "disc");
        match cue {
            Cue::Open => {
                inspect.advance(true, now);
                sounds.play("caseOpen", 1);
            }
            Cue::TakeOut => {
                inspect.advance(true, now);
                sounds.play("discOut", 1);
            }
            _ => {}
        }
        if skip || cue == Cue::Play || !game {
            if cue != Cue::Play {
                // (skipped: straight to the dark the light ends in)
                inspect.curtain = Some((now - (LIGHT_UP + LIGHT_DOWN) / speed, speed));
            }
            inspect.opening = None;
            inspect.put_down(now);
            settings.just_closed = true;
            settings.play = game;
        }
        if let Ok((mut seen, _)) = hint.single_mut() {
            seen.set_if_neq(Visibility::Hidden);
        }
        return;
    } else {
        settings.keys_taken = true;
        pointer.click = None;
        let zoomed = inspect.zoom_to > 1.0;
        let axis = |minus: KeyCode, plus: KeyCode| (keys.pressed(plus) as i32 - keys.pressed(minus) as i32) as f32;
        let big = |v: Vec2| if v.length() > 0.3 { v } else { Vec2::ZERO };
        let left: Vec2 = pads.iter().map(|p| big(p.left_stick())).sum();
        let right: Vec2 = pads.iter().map(|p| big(p.right_stick()) + p.dpad()).sum();
        let arrows = Vec2::new(axis(KeyCode::ArrowLeft, KeyCode::ArrowRight), axis(KeyCode::ArrowDown, KeyCode::ArrowUp));
        let turn = (arrows + right + if zoomed { Vec2::ZERO } else { left }).clamp(Vec2::NEG_ONE, Vec2::ONE);
        inspect.turn_by(Vec2::new(turn.x * SPIN, -turn.y * SPIN * 0.6) * dt);
        if let Some(face) = inspect.face {
            let pitch = inspect.pitch;
            inspect.pitch = pitch - pitch.signum() * (SPIN * 2.0 * dt).min(pitch.abs());
            if !inspect.turn_toward(face, dt * 2.0) && inspect.pitch == 0.0 {
                inspect.face = None;
            }
        }
        let wasd = Vec2::new(axis(KeyCode::KeyA, KeyCode::KeyD), axis(KeyCode::KeyS, KeyCode::KeyW));
        let pan = (wasd + if zoomed { left } else { Vec2::ZERO }).clamp(Vec2::NEG_ONE, Vec2::ONE);
        // (W or the stick pushed up shows the case's top: it moves down)
        inspect.pan_by(-pan * PAN_SPEED * dt);
        if keys.just_pressed(KeyCode::KeyF) || pad(GamepadButton::North) {
            inspect.turn_by(Vec2::new(180.0, 0.0));
            sounds.play("flip", 1);
        }
        let step = |near: [KeyCode; 3]| near.iter().map(|k| if keys.just_pressed(*k) { 1.0 } else if keys.pressed(*k) { ZOOM_HELD * dt } else { 0.0 }).sum::<f32>();
        let trigger = |b: GamepadButton| pads.iter().map(|p| p.get(b).unwrap_or(0.0).max(f32::from(u8::from(p.pressed(b))))).fold(0.0, f32::max) * ZOOM_HELD * dt;
        let wheel = match scroll.unit {
            bevy::input::mouse::MouseScrollUnit::Line => scroll.delta.y,
            bevy::input::mouse::MouseScrollUnit::Pixel => scroll.delta.y / 100.0,
        };
        let steps = step([KeyCode::PageUp, KeyCode::Equal, KeyCode::NumpadAdd]) - step([KeyCode::PageDown, KeyCode::Minus, KeyCode::NumpadSubtract]) + trigger(GamepadButton::RightTrigger2) - trigger(GamepadButton::LeftTrigger2) + wheel;
        if steps != 0.0 {
            inspect.zoom_by(steps);
        }
        // (zoomed in, a drag turns it less: the pointer stays on the part it's on)
        let mut click = false;
        if mouse.just_pressed(MouseButton::Left) {
            pointer.drag = Some(0.0);
        }
        if let Some(moved) = &mut pointer.drag {
            *moved += motion.delta.length();
            let by = motion.delta * DRAG / inspect.zoom.max(1.0);
            inspect.turn_by(by);
            if !mouse.pressed(MouseButton::Left) {
                click = *moved <= CLICK_SLOP;
                pointer.drag = None;
            }
        }
        let ease = 1.0 - (-dt * 10.0).exp();
        let (zoom, pan) = (inspect.zoom + (inspect.zoom_to - inspect.zoom) * ease, inspect.pan + (inspect.pan_to - inspect.pan) * ease);
        (inspect.zoom, inspect.pan) = (zoom, pan);
        if let Some(pages) = manual.clone().filter(|_| keys.just_pressed(KeyCode::KeyM) || pad(GamepadButton::West)) {
            settings.manual = Some(pages);
        }
        let enter = keys.just_pressed(KeyCode::Enter) || pad(confirm);
        let mut play = false;
        if let Some(since) = inspect.hold_since {
            if !(keys.pressed(KeyCode::Enter) || pads.iter().any(|p| p.pressed(confirm))) {
                // a tap only nudges the disc
                (inspect.hold_since, inspect.bump) = (None, now);
            } else if now - since >= HOLD_TO_PLAY {
                play = true;
            }
        } else if enter || (click && opens) {
            match inspect.advance(opens, now) {
                Advance::Play => play = true,
                Advance::Opened => sounds.play("caseOpen", 1),
                Advance::TookOut => sounds.play("discOut", 1),
                Advance::Out if enter => {
                    inspect.hold_since = Some(now);
                    sounds.play("hold", 1);
                }
                Advance::Out => inspect.bump = now,
            }
        }
        let escape = keys.just_pressed(KeyCode::Escape) || keys.just_pressed(KeyCode::Backspace) || pad(back) || mouse.just_pressed(MouseButton::Right);
        let stepped_back = escape && !play && inspect.back(now);
        if stepped_back {
            sounds.play("back", 1);
        }
        if play || toggle || !game || (escape && !stepped_back) {
            inspect.put_down(now);
            sounds.play("back", 1);
            // (the key that put it back isn't the shelf's too)
            settings.just_closed = true;
            settings.play = play && game;
        }
    }
    if let Ok((mut seen, mut text)) = hint.single_mut() {
        seen.set_if_neq(if inspect.on { Visibility::Inherited } else { Visibility::Hidden });
        if inspect.on {
            let pads = settings.pad_prompts();
            let k = |kbd: &'static str, pad: &'static str| if pads { settings.cap(pad) } else { kbd };
            let turn = match (pads, inspect.zoom_to > 1.0) {
                (true, true) => format!("{} · ✛", settings.cap("R")),
                (true, false) => "Sticks · ✛".into(),
                _ => "◀ ▶ ▲ ▼".into(),
            };
            let near = if pads { format!("{} · {}", settings.cap("L2"), settings.cap("R2")) } else { "PgUp · PgDn".into() };
            let pan = if inspect.zoom_to > 1.0 { format!("      {}  Move", k("W A S D", "L")) } else { String::new() };
            let read = if manual.is_some() { format!("      {}  Manual", k("M", "sq")) } else { String::new() };
            let (next, last) = match (opens, inspect.step) {
                (false, _) => ("Play".to_string(), "Put it back".to_string()),
                (true, Step::Closed) => ("Open the case".into(), "Put it back".into()),
                (true, Step::Open) => (format!("Take out the {media}"), "Shut the case".into()),
                (true, Step::Out) => {
                    let done = inspect.hold_since.map_or(0, |since| (((now - since) / HOLD_TO_PLAY).clamp(0.0, 1.0) * 10.0).round() as usize);
                    let bar = if inspect.hold_since.is_some() { format!(" {}{}", "█".repeat(done), "░".repeat(10 - done)) } else { String::new() };
                    (format!("Hold to play{bar}"), format!("Put the {media} back"))
                }
            };
            let other = if inspect.step == Step::Out { "Turn over" } else { "Other side" };
            let keys = format!("{turn}  Turn      {}  {other}      {near}  Zoom{pan}{read}      {}  {next}      {}  {last}", k("F", "tri"), k("Enter", "x"), k("Esc", "o"));
            if text.0 != keys {
                text.0 = keys;
            }
        }
    }
}

/// The light that ends the opening, over the whole screen.
#[derive(Component)]
pub struct OpeningLight;

/// The opening's light: white, then black as the game starts, then off.
pub fn opening_light(mut commands: Commands, time: Res<Time>, inspect: Res<Inspect>, mut light: Query<(&mut BackgroundColor, &mut Visibility), With<OpeningLight>>) {
    let (cover, white) = inspect.light(time.elapsed_secs());
    let Ok((mut colour, mut seen)) = light.single_mut() else {
        commands.spawn((OpeningLight, Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() }, BackgroundColor(Color::NONE), GlobalZIndex(70), Visibility::Hidden, Pickable::IGNORE));
        return;
    };
    seen.set_if_neq(if cover > 0.0 { Visibility::Inherited } else { Visibility::Hidden });
    if cover > 0.0 {
        colour.set_if_neq(BackgroundColor(Color::srgba(0.93 * white, 0.95 * white, white, cover)));
    }
}

/// A layer that looks one way on the chosen case and another on the rest: the plastic over a cover, a spine's
/// shading.
#[derive(Component)]
pub struct Either([Handle<StandardMaterial>; 2]);

/// What only the chosen case wears: the light inside its covers' edges, its cover mirrored in the floor.
#[derive(Component)]
pub struct OnChosen;

/// The pale strip of floor under a case, left on the shelf when Inspect holds it up.
#[derive(Component)]
pub struct Floor;

/// The light inside the chosen case's cover edges, which fades rather than popping when Inspect picks the case up or
/// sets it down.
#[derive(Component)]
pub struct Rim;

#[derive(Component)]
pub struct ShelfCamera;

/// The backdrop's two pictures (the one fading in over the other), what moves over them in the theme, and the glow
/// behind the chosen case.
#[derive(Component)]
pub enum Behind {
    Old,
    New,
    Moving,
    Halo,
}

/// A sheet waiting for its picture: its material, and its width for its height (the picture is cut to it; a sheet
/// of no shape takes the picture whole).
pub type Sheet = (Handle<StandardMaterial>, f32);

/// Pictures in flight or loaded: which sheets wait for which file.
#[derive(Resource, Default)]
pub struct Covers {
    waiting: HashMap<PathBuf, Vec<Sheet>>,
    loaded: HashMap<PathBuf, Option<(Handle<Image>, f32)>>,
    /// a cover's most colourful colour, as a hue
    hues: HashMap<PathBuf, f32>,
    /// a cover shrunk to a few pixels, for the backdrop
    swatches: HashMap<PathBuf, Arc<Vec<u8>>>,
    /// pictures decoded and not yet put on their cases
    landing: std::collections::VecDeque<crate::loading::Decoded>,
    /// the ask count at each picture's last ask
    used: HashMap<PathBuf, u64>,
    asks: u64,
}

/// decoded pictures kept at most (a cover is about 0.7 MB of video memory): the cases near the chosen one and the
/// last few dozen passed, so stepping back finds them ready
const KEPT: usize = 240;

impl Covers {
    /// Lets go of a picture whose file has changed: it's read again the next time it's wanted.
    pub fn forget(&mut self, path: &std::path::Path) {
        self.loaded.remove(path);
        self.hues.remove(path);
        self.swatches.remove(path);
    }

    /// A game's cover as it's on the shelf `own`, once it's loaded.
    pub fn of(&self, g: &rustyshelf_core::scanner::Game, own: &str) -> Option<Handle<Image>> {
        let key = cover_of(g, own, &looks::look_for(own, g)).0.key();
        self.loaded.get(&key).and_then(|c| c.as_ref()).map(|c| c.0.clone())
    }

    /// Stops a sheet waiting for its picture: the case it's on is far off now.
    fn unwant(&mut self, sheet: &Handle<StandardMaterial>) {
        // (the key stays, so the picture in flight isn't asked for twice)
        for sheets in self.waiting.values_mut() {
            sheets.retain(|s| s.0 != *sheet);
        }
    }

    /// Puts a picture on a sheet: at once when it's loaded, else when it arrives.
    pub fn want(&mut self, art: Art, sheet: Sheet, loader: &ArtLoader, materials: &mut Assets<StandardMaterial>) {
        let key = art.key();
        self.asks += 1;
        self.used.insert(key.clone(), self.asks);
        match self.loaded.get(&key) {
            Some(Some((img, aspect))) => show(materials, &sheet, img, *aspect),
            Some(None) => {}
            None => {
                if !self.waiting.contains_key(&key) {
                    loader.request(art);
                }
                self.waiting.entry(key).or_default().push(sheet);
            }
        }
    }
}

/// A picture on its sheet, cut to the sheet's shape from its middle (never stretched).
fn show(materials: &mut Assets<StandardMaterial>, sheet: &Sheet, img: &Handle<Image>, aspect: f32) {
    let Some(mut m) = materials.get_mut(&sheet.0) else { return };
    let (scale, offset) = if sheet.1 <= 0.0 {
        (Vec2::ONE, Vec2::ZERO)
    } else if aspect > sheet.1 {
        let part = sheet.1 / aspect;
        (Vec2::new(part, 1.0), Vec2::new((1.0 - part) / 2.0, 0.0))
    } else {
        let part = aspect / sheet.1;
        (Vec2::new(1.0, part), Vec2::new(0.0, (1.0 - part) / 2.0))
    };
    m.base_color_texture = Some(img.clone());
    m.uv_transform = bevy::math::Affine2::from_scale_angle_translation(scale, 0.0, offset);
    // (a sheet that waits clear, as a spine's own picture does, shows once its picture is on)
    if m.base_color == Color::NONE {
        m.base_color = Color::WHITE;
    }
}

pub fn color(c: Rgba) -> Color {
    Color::srgba(c[0], c[1], c[2], c[3])
}

/// CSS's hsl(hue, 95%, 62%): the colour the floor, the halo and a cover's glow are lit in.
fn lit(hue: f32, saturation: f32) -> Color {
    Color::hsl(hue.rem_euclid(360.0), saturation, 0.62)
}

/// A CSS cubic-bezier(x1, y1, x2, y2) timing curve at `t`.
pub fn bezier([x1, y1, x2, y2]: [f32; 4], t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let at = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s) * (1.0 - s) + 3.0 * b * s * s * (1.0 - s) + s * s * s;
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..20 {
        let mid = (lo + hi) / 2.0;
        if at(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(y1, y2, (lo + hi) / 2.0)
}

/// CSS's "ease", "ease-in-out", and the curves a case slides and turns on.
const EASE: [f32; 4] = [0.25, 0.1, 0.25, 1.0];
const EASE_IN_OUT: [f32; 4] = [0.42, 0.0, 0.58, 1.0];
const SLIDE_CURVE: [f32; 4] = [0.22, 0.9, 0.25, 1.0];
const TURN_CURVE: [f32; 4] = [0.3, 0.95, 0.25, 1.0];

/// The most colourful bright colour of a picture seen 12 pixels across, as a hue (app.js hueOf).
pub fn hue_of(w: u32, h: u32, rgba: &[u8]) -> Option<f32> {
    let (mut best, mut most) = (None, -1.0);
    for cy in 0..12 {
        for cx in 0..12 {
            let (x0, y0) = (cx * w / 12, cy * h / 12);
            let (x1, y1) = (((cx + 1) * w / 12).max(x0 + 1).min(w), ((cy + 1) * h / 12).max(y0 + 1).min(h));
            let mut sum = [0.0f32; 3];
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    for (c, total) in sum.iter_mut().enumerate() {
                        *total += f32::from(rgba[i + c]);
                    }
                }
            }
            let n = ((x1.saturating_sub(x0)) * (y1.saturating_sub(y0))).max(1) as f32 * 255.0;
            let (r, g, b) = (sum[0] / n, sum[1] / n, sum[2] / n);
            let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
            let s = mx - mn;
            if s > most && mx > 0.25 {
                most = s;
                let hue = if s == 0.0 {
                    0.0
                } else if mx == r {
                    ((g - b) / s) % 6.0
                } else if mx == g {
                    (b - r) / s + 2.0
                } else {
                    (r - g) / s + 4.0
                };
                best = Some(((hue * 60.0).round() + 360.0) % 360.0);
            }
        }
    }
    best
}

fn picture(images: &mut Assets<Image>, p: Picture) -> Handle<Image> {
    images.add(to_image(p.width, p.height, p.rgba))
}

/// A CSS background of white and black over a cover, at twice the pixels it's shown in, its alpha set for
/// blending in linear light: a black as dark as the browser's, a white as bright.
fn overlay(images: &mut Assets<Image>, css: &str, w: f32, h: f32) -> Handle<Image> {
    let mut p = rustyshelf_core::cssbg::paint(css, (w * 2.0).round().max(2.0) as u32, (h * 2.0).round().max(2.0) as u32, 2.0);
    for px in p.rgba.as_chunks_mut::<4>().0 {
        let a = f32::from(px[3]) / 255.0;
        px[3] = (if px[0] > 128 { a * WHITE } else { 1.0 - (1.0 - a).powf(2.2) } * 255.0) as u8;
    }
    picture(images, p)
}

/// The band of light across a cover (style.css .glare), for a face `bw` × `bh`: the layer is 1.2 faces wide.
fn glare_css(bw: f32, bh: f32) -> String {
    let angle = 104f32.to_radians();
    let len = (1.2 * bw * angle.sin()).abs() + (bh * angle.cos()).abs();
    let at = |part: f32, faces: f32| format!("{:.2}px", part / 100.0 * len + faces * bw);
    format!(
        "linear-gradient(104deg,transparent {},rgba(255,255,255,.07) {},rgba(255,255,255,.34) {},rgba(255,255,255,.30) {},rgba(255,255,255,.06) {},transparent {}),linear-gradient(104deg,transparent {},rgba(255,255,255,.12) {},transparent {})",
        at(41.3, -0.151948),
        at(46.3, -0.064622),
        at(49.7, -0.00524),
        at(50.3, 0.00524),
        at(53.3, 0.057636),
        at(58.0, 0.139723),
        at(54.7, 0.082087),
        at(56.7, 0.117018),
        at(58.3, 0.144962)
    )
}

fn erf(x: f32) -> f32 {
    let a = 0.147;
    x.signum() * (1.0 - (-x * x * (4.0 / PI + a * x * x) / (1.0 + a * x * x)).exp()).sqrt()
}

/// The light inside the edges of the chosen case's cover (setup.css .slot.sel's inset box-shadow: 22px wide, 4px
/// back from the edge), white for the game's colour to tint: a face `w` × `h` pixels.
fn rim_picture(w: f32, h: f32) -> Picture {
    let (pw, ph) = (w.round().max(1.0) as u32, h.round().max(1.0) as u32);
    let mut rgba = vec![255u8; (pw * ph * 4) as usize];
    // what's left of the face's own shape, grown 4px, under a Gaussian 11px wide
    let clear = |at: f32, len: f32| 0.5 * (erf((at + 4.0) / (11.0 * std::f32::consts::SQRT_2)) + erf((len + 4.0 - at) / (11.0 * std::f32::consts::SQRT_2)));
    for y in 0..ph {
        for x in 0..pw {
            let a = 1.0 - clear(x as f32 + 0.5, w) * clear(y as f32 + 0.5, h);
            rgba[((y * pw + x) * 4 + 3) as usize] = (a * 255.0) as u8;
        }
    }
    Picture { width: pw, height: ph, rgba }
}

/// A cover's sheet mirrored below it: as wide, `MIRRORED` as tall, fading out downward.
fn mirror() -> Mesh {
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[-0.5, 0.0, 0.0], [0.5, 0.0, 0.0], [0.5, -MIRRORED, 0.0], [-0.5, -MIRRORED, 0.0]])
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 1.0], [1.0, 1.0], [1.0, 1.0 - MIRRORED], [0.0, 1.0 - MIRRORED]])
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0, 1.0, 1.0, MIRROR_TOP], [1.0, 1.0, 1.0, MIRROR_TOP], [1.0, 1.0, 1.0, 0.0], [1.0, 1.0, 1.0, 0.0]])
        .with_inserted_indices(Indices::U32(vec![0, 3, 2, 0, 2, 1]))
}

/// sizes of case whose light is kept painted
const PAINTED_KEPT: usize = 6;

/// What every case is made of: the shape of its faces, the plastic and the light.
#[derive(Resource)]
pub struct Kit {
    face: Handle<Mesh>,
    /// over the chosen case, and over the rest
    plastic: [Handle<StandardMaterial>; 2],
    glare: Handle<Image>,
    /// the light inside the chosen cover's edges, in its game's colour
    rim: Handle<StandardMaterial>,
    /// a left spine's shading on the chosen case and on the rest, and a right spine's
    shade: [Handle<StandardMaterial>; 3],
    /// the pale strip of floor that mirrors a case
    strip: Handle<StandardMaterial>,
    mirror: Handle<Mesh>,
    heart: Handle<StandardMaterial>,
    cloud: Handle<StandardMaterial>,
    /// the case the plastic and the light were painted for
    made_for: (f32, f32, f32),
    /// the plastic and the light for the sizes of case met lately
    painted: HashMap<(u32, u32, u32), CaseLight>,
    /// the heart and the cloud have their pictures
    marks: bool,
}

/// The pictures that light a case of one size: the plastic's sheen, the band of glare, the light inside the chosen
/// cover's edges, the spines' curve and the floor's strip.
#[derive(Clone)]
struct CaseLight {
    plastic: Handle<Image>,
    glare: Handle<Image>,
    rim: Handle<Image>,
    shade: [Handle<Image>; 3],
    strip: Handle<Image>,
}

/// A custom theme's picture for the backdrop: its file, how much darker it's made, whether it's softened, how
/// bright the floor's glow is and that glow's hue.
#[derive(Clone, PartialEq)]
struct WallJob {
    file: PathBuf,
    shade: f64,
    blur: bool,
    glow: f64,
    hue: f64,
}

/// The custom themes in the folder beside RustyShelf, each with its glow's hue; looked for off the frame.
#[derive(Resource, Default)]
pub struct Customs {
    list: Vec<(rustyshelf_core::customthemes::Custom, f64)>,
    looking: Option<Later<Vec<(rustyshelf_core::customthemes::Custom, f64)>>>,
    looked: bool,
}

/// Looks for the custom themes at the start, and again when Settings asks.
pub fn customs(mut found: ResMut<Customs>, mut settings: ResMut<crate::settings::Settings>) {
    if let Some(list) = found.looking.as_ref().and_then(Later::poll) {
        settings.custom_themes = list.iter().map(|(t, _)| (t.id.clone(), t.name.clone())).collect();
        (found.list, found.looking) = (list, None);
    }
    if (found.looked && !settings.reload_themes) || found.looking.is_some() {
        return;
    }
    (found.looked, settings.reload_themes) = (true, false);
    found.looking = Some(Later::spawn(move || {
        let root = rustyshelf_core::customthemes::root(&rustyshelf_core::paths::app_root());
        let mut shelves: Vec<&str> = rustyshelf_core::systems::systems().consoles.iter().map(|c| c.id.as_str()).collect();
        shelves.extend(["home", "media"]);
        rustyshelf_core::customthemes::list(&root, &shelves)
            .into_iter()
            .map(|t| {
                // the glow takes the theme's accent, or the picture's average colour
                let accent = t.accent.clone().or_else(|| {
                    let one = image::ImageReader::open(&t.bg).ok()?.with_guessed_format().ok()?.decode().ok()?.resize_exact(1, 1, image::imageops::FilterType::Triangle).into_rgb8();
                    let p = one.get_pixel(0, 0);
                    Some(format!("#{:02x}{:02x}{:02x}", p[0], p[1], p[2]))
                });
                let hue = themes::hex_hue(accent.as_deref().unwrap_or("#6b8cff"));
                (t, hue)
            })
            .collect()
    }));
}

/// A custom theme's picture, read and scaled to cover `pixels`: its red, green and blue, and its size. A softened
/// one is kept small, so stretching it softens it.
fn wall_picture(file: &std::path::Path, (pw, ph): (u32, u32), blur: bool) -> Option<(Vec<u8>, (usize, usize))> {
    let rgb = |rgba: &[u8]| rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<u8>>();
    let small = if blur { 33 } else { 1 };
    if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
        let p = rustyshelf_core::cssbg::svg(&std::fs::read_to_string(file).ok()?, (pw / small).max(2), (ph / small).max(2))?;
        return Some((rgb(&p.rgba), (p.width as usize, p.height as usize)));
    }
    let img = image::ImageReader::open(file).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let fit = (pw as f32 / img.width() as f32).max(ph as f32 / img.height() as f32).min(1.0) / small as f32;
    let img = img.resize_exact(((img.width() as f32 * fit) as u32).max(2), ((img.height() as f32 * fit) as u32).max(2), image::imageops::FilterType::Triangle).into_rgb8();
    let size = (img.width() as usize, img.height() as usize);
    Some((img.into_raw(), size))
}

#[derive(Clone)]
struct Wanted {
    theme: String,
    sh: f64,
    hue: f64,
    wall: Option<WallJob>,
    /// the chosen game's cover, and its swatch once that's made
    cover: (PathBuf, Option<Arc<Vec<u8>>>),
    /// the chosen game's own picture, for the themes that are made of it
    art: Option<(PathBuf, OwnArt)>,
    stage: Stage,
    pixels: (u32, u32),
}

/// How a theme takes the chosen game's own picture: Artwork fills the screen with wide art, or stands the cover
/// at the right; Blur softens wide art into the whole backdrop.
#[derive(Clone, Copy, PartialEq)]
enum OwnArt {
    Wide,
    Poster,
    Soft,
}

impl PartialEq for Wanted {
    fn eq(&self, o: &Wanted) -> bool {
        (&self.theme, self.sh, self.hue, &self.wall, &self.cover.0, self.cover.1.is_some(), &self.art, self.stage, self.pixels) == (&o.theme, o.sh, o.hue, &o.wall, &o.cover.0, o.cover.1.is_some(), &o.art, o.stage, o.pixels)
    }
}

/// The chosen game's cover shrunk to a swatch, for the soft picture behind Settings.
#[derive(Resource, Default)]
pub struct ChosenSwatch(pub Option<Arc<Vec<u8>>>);

/// What paints the backdrop, off the frame: the newest one asked for is the one painted.
#[derive(Resource)]
pub struct Backdrop {
    ask: Sender<Wanted>,
    done: Mutex<Receiver<Picture>>,
    asked: Option<Wanted>,
    shown: bool,
    /// when the newest picture began to fade in
    since: f32,
    /// the size the halo's picture was painted for
    halo: (f32, f32),
}

impl Default for Backdrop {
    fn default() -> Self {
        // the last custom theme's picture read, for the size it was read for
        let mut read: Option<(PathBuf, (u32, u32), bool, Vec<u8>, (usize, usize))> = None;
        // the last game's own picture read: its file, the size and the way it was read for, and what it gave
        let mut own: Option<(PathBuf, (u32, u32), OwnArt, Option<(Vec<u8>, (usize, usize))>)> = None;
        let (ask, done) = crate::threads::worker(true, move |job: Wanted| {
            if let Some(w) = &job.wall {
                if read.as_ref().is_none_or(|r| (&r.0, r.1, r.2) != (&w.file, job.pixels, w.blur)) {
                    read = wall_picture(&w.file, job.pixels, w.blur).map(|(rgb, size)| (w.file.clone(), job.pixels, w.blur, rgb, size));
                }
            }
            let wall = job.wall.as_ref().and_then(|w| read.as_ref().filter(|r| r.0 == w.file).map(|r| themes::Wall { rgb: &r.3, size: r.4, shade: w.shade, blur: w.blur, glow: w.glow, hue: w.hue }));
            let stage = themes::Stage { w: job.stage.w, h: job.stage.h, case_h: job.stage.bh };
            // the game's own picture, read again only when it's another or the window has changed
            if let Some((file, kind)) = &job.art {
                if own.as_ref().is_none_or(|o| (&o.0, o.1, o.2) != (file, job.pixels, *kind)) {
                    let got = match kind {
                        OwnArt::Wide => wall_picture(file, job.pixels, false),
                        // (a cover is as tall as the window)
                        OwnArt::Poster => wall_picture(file, (1, job.pixels.1), false),
                        OwnArt::Soft => image::ImageReader::open(file).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.decode().ok()).map(|img| {
                            let small = img.thumbnail(144, 144).into_rgba8();
                            (themes::swatch(small.width(), small.height(), small.as_raw()), themes::SWATCH)
                        }),
                    };
                    own = Some((file.clone(), job.pixels, *kind, got));
                }
            }
            let read_art = job.art.as_ref().and(own.as_ref()).and_then(|o| o.3.as_ref().map(|(rgb, size)| (o.2, rgb, *size)));
            let art = match &read_art {
                Some((OwnArt::Wide, rgb, size)) => Some(themes::Art::Wide(rgb, *size)),
                Some((OwnArt::Poster, rgb, size)) => Some(themes::Art::Poster(rgb, *size)),
                _ => None,
            };
            let cover = match &read_art {
                Some((OwnArt::Soft, rgb, _)) => Some(rgb.as_slice()),
                _ => job.cover.1.as_ref().map(|c| c.as_slice()),
            };
            Some(themes::backdrop(&job.theme, job.sh, job.hue, None, cover, wall.as_ref(), art.as_ref(), stage, job.pixels))
        });
        Backdrop { ask, done, asked: None, shown: false, since: 0.0, halo: (0.0, 0.0) }
    }
}

pub fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<StandardMaterial>>) {
    commands.insert_resource(ClearColor(Color::srgb_u8(7, 7, 12)));
    let behind = commands.spawn((Camera2d, Camera { order: 0, ..default() })).id();
    commands.spawn((ShelfCamera, Camera3d::default(), Camera { order: 1, clear_color: ClearColorConfig::None, ..default() }, IsDefaultUiCamera, Transform::from_xyz(0.0, 0.0, EYE)));
    let whole = || Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() };
    commands.spawn((
        whole(),
        UiTargetCamera(behind),
        children![
            (Behind::Old, whole(), ImageNode::default().with_color(Color::NONE)),
            (Behind::New, whole(), ImageNode::default().with_color(Color::NONE)),
            (Behind::Moving, whole(), ImageNode::default().with_color(Color::NONE)),
            (Behind::Halo, Node { position_type: PositionType::Absolute, ..default() }, ImageNode::default().with_color(Color::NONE)),
        ],
    ));
    let clear = |m: &mut Assets<StandardMaterial>, c: Color| m.add(StandardMaterial { base_color: c, unlit: true, alpha_mode: AlphaMode::Blend, ..default() });
    commands.insert_resource(Kit {
        face: meshes.add(Rectangle::new(1.0, 1.0)),
        plastic: [clear(&mut materials, Color::WHITE), clear(&mut materials, Color::srgba(1.0, 1.0, 1.0, 0.55))],
        glare: Handle::default(),
        rim: clear(&mut materials, Color::NONE),
        shade: [clear(&mut materials, Color::WHITE), clear(&mut materials, Color::WHITE), clear(&mut materials, Color::WHITE)],
        strip: materials.add(StandardMaterial { unlit: true, alpha_mode: AlphaMode::Blend, cull_mode: None, double_sided: true, ..default() }),
        mirror: meshes.add(mirror()),
        heart: clear(&mut materials, Color::WHITE),
        cloud: clear(&mut materials, Color::WHITE),
        made_for: (0.0, 0.0, 0.0),
        painted: HashMap::new(),
        marks: false,
    });
}

/// The window's and the cases' measures, and the eye looking at the shelf through them.
pub fn measure(
    lib: Res<LibraryRes>,
    mut cursor: ResMut<Cursor>,
    settings: Res<crate::settings::Settings>,
    window: Query<&Window, With<PrimaryWindow>>,
    mut stage: ResMut<Stage>,
    mut camera: Query<(&mut Camera, &mut Projection), With<ShelfCamera>>,
    mut kit: ResMut<Kit>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Ok(window) = window.single() else { return };
    let (vw, vh) = (window.width().max(1.0), window.height().max(1.0));
    let shelf = match &lib.0 {
        LibraryState::Ready(library) => library.shelves.get(cursor.shelf).map_or("home", |s| s.id.as_str()),
        _ => "home",
    };
    let look = looks::look(shelf);
    let bh = if vw < 760.0 { (vh * 0.32).min(vw * 0.42 / look.ratio) } else { (vh * 0.4).min(vw * 0.22 / look.ratio).min(620.0) } * settings.box_scale(shelf);
    let now = Stage { w: vw, h: vh, bw: bh * look.ratio, bh, bd: bh * look.on_shelf(shelf).depth };
    if *stage == now {
        return;
    }
    *stage = now;
    if let Ok((mut cam, mut projection)) = camera.single_mut() {
        // the eye looks 42% of the way down the window: the window is that part of a taller view
        let below = 1.0 - EYE_Y;
        *projection = Projection::Perspective(PerspectiveProjection { fov: 2.0 * (vh * below / EYE).atan(), near: NEAR, far: 20_000.0, ..default() });
        let (w, h) = (vw.round() as u32, vh.round() as u32);
        cam.sub_camera_view = Some(SubCameraView {
            full_size: UVec2::new(w * 100, h * (below * 200.0).round() as u32),
            offset: Vec2::new(0.0, h as f32 * (below * 200.0 - 100.0).round()),
            size: UVec2::new(w * 100, h * 100),
        });
    }
    if kit.made_for != (now.bw, now.bh, now.bd) {
        kit.made_for = (now.bw, now.bh, now.bd);
        // the cases standing wear the old size's light
        cursor.built = None;
        // (painted once for each size of case: shelves of the same case shape share them)
        let key = (now.bw.round() as u32, now.bh.round() as u32, now.bd.round() as u32);
        let painted = match kit.painted.get(&key) {
            Some(p) => p.clone(),
            None => {
                let _span = crate::frames::span("case light");
                let p = CaseLight {
                    plastic: overlay(
                        &mut images,
                        "linear-gradient(180deg,rgba(255,255,255,.16),rgba(255,255,255,.04) 18%,transparent 34%),linear-gradient(90deg,rgba(0,0,0,.14),transparent 10%,transparent 88%,rgba(0,0,0,.18))",
                        now.bw,
                        now.bh,
                    ),
                    glare: overlay(&mut images, &glare_css(now.bw, now.bh), now.bw * 1.2, now.bh),
                    rim: picture(&mut images, rim_picture(now.bw, now.bh)),
                    // the curve of a spine, as style.css and setup.css shade it (.f-left::after chosen and not, .f-right::after)
                    shade: [
                        "linear-gradient(90deg,rgba(0,0,0,.15),rgba(255,255,255,.14) 45%,rgba(0,0,0,.2))",
                        "linear-gradient(90deg,rgba(0,0,0,.35),rgba(255,255,255,.06) 45%,rgba(0,0,0,.25))",
                        "linear-gradient(90deg,rgba(0,0,0,.25),rgba(255,255,255,.06) 55%,rgba(0,0,0,.35))",
                    ]
                    .map(|css| overlay(&mut images, css, now.bd, 8.0)),
                    strip: overlay(&mut images, "linear-gradient(180deg,rgba(255,255,255,.08),transparent 80%)", 8.0, now.bh * 0.38),
                };
                // (a window dragged wider paints a set at every step: only the last few sizes are kept)
                if kit.painted.len() >= PAINTED_KEPT {
                    kit.painted.clear();
                }
                kit.painted.insert(key, p.clone());
                p
            }
        };
        let mut wear = |m: &Handle<StandardMaterial>, image: &Handle<Image>| {
            if let Some(mut m) = materials.get_mut(m) {
                m.base_color_texture = Some(image.clone());
            }
        };
        for m in &kit.plastic {
            wear(m, &painted.plastic);
        }
        kit.glare = painted.glare.clone();
        wear(&kit.rim, &painted.rim);
        for (m, image) in kit.shade.iter().zip(&painted.shade) {
            wear(m, image);
        }
        wear(&kit.strip, &painted.strip);
        // (the same at every size)
        if !kit.marks {
            kit.marks = true;
            wear(&kit.heart, &picture(&mut images, rustyshelf_core::drawn::heart(104)));
            wear(&kit.cloud, &picture(&mut images, rustyshelf_core::drawn::cloud(104)));
        }
    }
}

/// The shelf stepping aside for the quick menu, as #scene does in quickshelf.css (translateX(-17vw) scale(.92)): the
/// camera's part of its view moved and grown, so the cases move as one flat picture.
pub fn aside(time: Res<Time>, settings: Res<crate::settings::Settings>, stage: Res<Stage>, mut camera: Query<&mut Camera, With<ShelfCamera>>, mut last: Local<f32>) {
    let k = settings.panels.aside(time.elapsed_secs());
    if (k - *last).abs() < 1e-4 && !stage.is_changed() {
        return;
    }
    *last = k;
    let Ok(mut cam) = camera.single_mut() else { return };
    let (w, h) = (stage.w.round().max(1.0), stage.h.round().max(1.0));
    let below = 1.0 - EYE_Y;
    let scale = 1.0 - 0.08 * k;
    let full = Vec2::new(w * 100.0, h * (below * 200.0).round()) * scale;
    let size = Vec2::new(w * 100.0, h * 100.0);
    let centre = (Vec2::new(0.0, h * (below * 200.0 - 100.0).round()) + size / 2.0) * scale;
    cam.sub_camera_view = Some(SubCameraView { full_size: full.round().as_uvec2(), offset: centre - size / 2.0 + Vec2::new(0.17 * w * 100.0 * k, 0.0), size: size.as_uvec2() });
}

/// The colour a media app's drawn cover is made around, for the apps that have their own.
fn app_hue(app: &str) -> Option<f32> {
    match app {
        "stremio" => Some(265.0),
        "nuvio" => Some(200.0),
        _ => None,
    }
}

/// A game's cover on the shelf `own`, and the colour that's the game's until its cover is seen: its own picture,
/// or one drawn from its title; the shelf's own cases have theirs (the emulator's has its icon, else is drawn from
/// its name and its shelf's).
pub fn cover_of(g: &rustyshelf_core::scanner::Game, own: &str, look: &looks::Look) -> (Art, f32) {
    let tile = match g.source {
        Source::Tile(t) => Some(t),
        _ => None,
    };
    let app = matches!(g.source, Source::App { .. }) || tile == Some(Tile::Emulator);
    let hue = g.id.strip_prefix("app-").filter(|_| app).and_then(app_hue);
    let seed = tile.map(|_| rustyshelf_core::drawn::hash(&format!("{}{own}", g.title)));
    let cover = match (g.art.front.clone(), tile) {
        (Some(path), _) => Art::File(path),
        (None, Some(t)) if t != Tile::Emulator => Art::Tile { look: Box::new(look.clone()), tile: t },
        (None, _) => Art::Front { look: Box::new(look.clone()), title: g.title.clone(), region: g.region.clone(), scene: app.then_some("media"), hue, seed },
    };
    let cover = match cover {
        Art::Front { .. } if tile == Some(Tile::Emulator) && !g.file.as_os_str().is_empty() => {
            Art::Emulator { look: Box::new(look.clone()), name: g.title.strip_prefix("Open ").unwrap_or(&g.title).to_string(), exe: g.file.clone(), drawn: Box::new(cover) }
        }
        other => other,
    };
    (cover, hue.unwrap_or((seed.unwrap_or_else(|| rustyshelf_core::drawn::hash(&g.title)) % 360) as f32))
}

/// The Surprise me case wears the cover of the game it landed on, and its own again once that's played.
pub fn reveal(
    lib: Res<LibraryRes>,
    cursor: Res<Cursor>,
    surprise: Res<crate::play::Surprise>,
    loader: Res<ArtLoader>,
    mut covers: ResMut<Covers>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    slots: Query<&Slot>,
    mut worn: Local<Option<(String, usize)>>,
) {
    if surprise.pick == *worn {
        return;
    }
    *worn = surprise.pick.clone();
    let LibraryState::Ready(library) = &lib.0 else { return };
    let Some(shelf) = library.shelves.get(cursor.shelf) else { return };
    let Some(at) = shelf.games.iter().position(|g| g.source == Source::Tile(Tile::Surprise)) else { return };
    let Some(slot) = slots.iter().find(|s| s.index == at) else { return };
    let shows = surprise.on(&shelf.id).and_then(|i| shelf.games.get(i)).unwrap_or(&shelf.games[at]);
    let (cover, _) = cover_of(shows, &shelf.id, &looks::look_for(&shelf.id, shows));
    covers.want(cover.clone(), (slot.front.clone(), slot.sheet), &loader, &mut materials);
    covers.want(cover, (slot.mirrored.clone(), slot.sheet), &loader, &mut materials);
}

/// Stands the chosen shelf's games up, after the old shelf's cases are cleared away.
pub fn build_shelf(
    mut commands: Commands,
    lib: Res<LibraryRes>,
    mut cursor: ResMut<Cursor>,
    mut covers: ResMut<Covers>,
    loader: Res<ArtLoader>,
    kit: Res<Kit>,
    stage: Res<Stage>,
    plays: Res<crate::play::Plays>,
    mut surprise: ResMut<crate::play::Surprise>,
    old: Query<Entity, With<Slot>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let LibraryState::Ready(library) = &lib.0 else { return };
    if cursor.built == Some(cursor.shelf) || library.shelves.is_empty() || stage.bh <= 0.0 {
        return;
    }
    let _span = crate::frames::span("shelf build");
    for e in &old {
        commands.entity(e).despawn();
    }
    covers.waiting.clear();
    let shelf = &library.shelves[cursor.shelf];
    cursor.built = Some(cursor.shelf);
    if std::mem::take(&mut cursor.land) {
        cursor.game = shelf.games.iter().position(|g| !matches!(g.source, Source::Tile(_))).unwrap_or(0);
    }
    cursor.game = cursor.game.min(shelf.games.len().saturating_sub(1));
    let favourites: Vec<&str> = library.config.raw().get("ui").and_then(|u| u.get("favorites")).and_then(|f| f.as_array()).map(|f| f.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
    cursor.flipped = false;
    surprise.pick = None;

    let plain = |m: &mut Assets<StandardMaterial>, c: Color| m.add(StandardMaterial { base_color: c, unlit: true, alpha_mode: if c.alpha() < 1.0 { AlphaMode::Blend } else { AlphaMode::Opaque }, ..default() });
    let mut cases: HashMap<String, [Handle<StandardMaterial>; 2]> = HashMap::new();
    // nearest the chosen case first: its neighbours' pictures are asked for (and land) before the far end's
    let mut order: Vec<usize> = (0..shelf.games.len()).collect();
    order.sort_by_key(|&i| i.abs_diff(cursor.game));
    for (i, g) in order.into_iter().map(|i| (i, &shelf.games[i])) {
        // on Home, All or a collection each game keeps its own shelf's case; one added to another shelf takes that one's
        let own = match shelf.kind {
            rustyshelf_core::library::ShelfKind::Mixed => library.own_shelf(shelf, i),
            _ => None,
        }
        .unwrap_or(shelf);
        let look = looks::look_for(&own.id, g);
        let shape = look.on_shelf(&own.id);
        let (w, d) = (look.ratio, shape.depth);
        // a PC game's case has no border round its cover
        let (edge, edge_in) = if look.edge == 0.0 { (0.0, 0.0) } else { (shape.edge, shape.edge_in) };
        let (sheet_w, sheet_h, sheet_x) = (w - edge - edge_in, 1.0 - 2.0 * edge, (edge_in - edge) / 2.0);
        let [case, paper] = cases.entry(look.id.clone()).or_insert_with(|| [plain(&mut materials, color(look.case_color)), plain(&mut materials, color(look.paper()))]).clone();
        let front = plain(&mut materials, Color::WHITE);
        let back = plain(&mut materials, Color::WHITE);
        let spine = plain(&mut materials, Color::WHITE);
        let glare = materials.add(StandardMaterial { base_color: Color::srgba(1.0, 1.0, 1.0, 0.55), base_color_texture: Some(kit.glare.clone()), unlit: true, alpha_mode: AlphaMode::Blend, ..default() });
        let mirrored = materials.add(StandardMaterial { unlit: true, alpha_mode: AlphaMode::Blend, ..default() });

        let tile = match g.source {
            Source::Tile(t) => Some(t),
            _ => None,
        };
        let (cover, hue) = cover_of(g, &own.id, &look);
        // a game that isn't installed stands in greys (style.css .slot.notinst)
        let grey = |art: Art, bright: f32, contrast: f32| if g.not_installed { Art::Grey(Box::new(art), bright, contrast) } else { art };
        let cover = grey(cover, 0.55, 0.9);
        let front_key = cover.key();
        // painted at twice the pixels it stands in: the chosen case comes nearer
        let label = match tile {
            Some(Tile::Emulator) => "EMU".into(),
            Some(Tile::AddGames | Tile::AddCustom) => "ADD".into(),
            _ => look.spine_band.as_ref().map_or(String::new(), |b| b.label.clone()),
        };
        let drawn = Art::Spine { look: Box::new(look.clone()), title: g.title.clone(), label, width: (stage.bh * d * 2.0).round().max(2.0) as u32, height: (stage.bh * 2.0).round().max(2.0) as u32, edge: edge * stage.bh };
        let near = vec![(cover.clone(), (front.clone(), sheet_w / sheet_h)), (cover, (mirrored.clone(), sheet_w / sheet_h)), (grey(drawn, 0.6, 1.0), (spine.clone(), 0.0))];
        // (the rest are dressed as the chosen one comes near them)
        let dressed = i.abs_diff(cursor.game) <= DRESSED;
        if dressed {
            for (art, sheet) in near.iter().cloned() {
                covers.want(art, sheet, &loader, &mut materials);
            }
        }
        let mut late = vec![(
            match g.art.back.clone() {
                Some(path) => Art::File(path),
                None => {
                    let facts = crate::settings::facts_of(g, &crate::settings::emulator_of(own), rustyshelf_core::shelfview::played(g, &plays.0));
                    Art::Back {
                        look: Box::new(look.clone()),
                        title: g.title.clone(),
                        facts: facts.into_iter().take(5).collect(),
                        blurb: g.info.as_ref().and_then(|i| i.description()).unwrap_or_default(),
                        shots: g.info.as_ref().map_or(Vec::new(), |i| i.shots.iter().take(6).cloned().collect()),
                    }
                }
            },
            (back.clone(), sheet_w / sheet_h),
        )];
        // a picture of the spine lies over the painted one, stretched to the sheet
        let spine_art = g.art.spine.clone().map(|path| {
            let sheet = materials.add(StandardMaterial { base_color: Color::NONE, unlit: true, alpha_mode: AlphaMode::Blend, ..default() });
            late.push((grey(Art::File(path), 0.6, 1.0), (sheet.clone(), 0.0)));
            sheet
        });

        let at = |x: f32, z: f32, turn: f32, sx: f32, sy: f32| Transform::from_xyz(x, 0.0, z).with_rotation(Quat::from_rotation_y(turn)).with_scale(Vec3::new(sx, sy, 1.0));
        let mesh = || Mesh3d(kit.face.clone());
        let slot = Slot {
            index: i,
            // (a case of the shelf's own has its own colour: app.js prepare())
            hue: match tile {
                Some(Tile::Surprise) => 300.0,
                Some(Tile::AddGames | Tile::AddCustom) => 210.0,
                _ => hue,
            },
            front_key,
            from: Place::default(),
            to: Place::default(),
            since: f32::MIN,
            turn: Eased::at(0.0),
            dim: Eased::at(0.34),
            front: front.clone(),
            mirrored: mirrored.clone(),
            sheet: sheet_w / sheet_h,
            glare: glare.clone(),
            late,
            worn: Vec::new(),
            near,
            dressed,
            inner: Inner { w, d, sheet: Vec2::new(sheet_w, sheet_h), case: look.case_color, side: look.case_side, console: own.id.clone() },
        };
        commands.spawn((slot, Transform::default(), Visibility::Hidden)).with_children(|s| {
            s.spawn((Turning, Transform::default(), Visibility::default())).with_children(|b| {
                let either = || Either([kit.plastic[0].clone(), kit.plastic[1].clone()]);
                // the front, on a lid hinged at the spine: the case's border, the printed sheet in it, the plastic and
                // the band of light over them
                b.spawn((Lid, Transform::from_xyz(-w / 2.0, 0.0, d / 2.0), Visibility::default())).with_children(|lid| {
                    let at = |x: f32, z: f32, sx: f32, sy: f32| at(x + w / 2.0, z, 0.0, sx, sy);
                    lid.spawn((mesh(), MeshMaterial3d(case.clone()), at(0.0, 0.0, w, 1.0)));
                    lid.spawn((mesh(), MeshMaterial3d(front), at(sheet_x, SKIN, sheet_w, sheet_h)));
                    lid.spawn((either(), mesh(), MeshMaterial3d(kit.plastic[1].clone()), at(0.0, 2.0 * SKIN, w, 1.0)));
                    lid.spawn((mesh(), MeshMaterial3d(glare), at(0.0, 3.0 * SKIN, w, 1.0)));
                    lid.spawn((OnChosen, Rim, mesh(), MeshMaterial3d(kit.rim.clone()), at(0.0, 4.0 * SKIN, w, 1.0), Visibility::Hidden));
                    // a favourite's heart, in the corner of its cover: 26px across, 8px in
                    let (size, inset) = (26.0 / stage.bh, 21.0 / stage.bh);
                    if favourites.contains(&g.id.as_str()) {
                        lid.spawn((mesh(), MeshMaterial3d(kit.heart.clone()), Transform::from_xyz(w - inset, 0.5 - inset, 5.0 * SKIN).with_scale(Vec3::new(size, size, 1.0))));
                    }
                    // a RomM game not on this device yet: a cloud in the other corner (Play downloads it first)
                    if g.romm.is_some_and(|r| r.cloud) {
                        lid.spawn((mesh(), MeshMaterial3d(kit.cloud.clone()), Transform::from_xyz(inset, 0.5 - inset, 5.0 * SKIN).with_scale(Vec3::new(size, size, 1.0))));
                    }
                });
                // the back, the spine's side on its right
                b.spawn((mesh(), MeshMaterial3d(case.clone()), at(0.0, -d / 2.0, PI, w, 1.0)));
                b.spawn((mesh(), MeshMaterial3d(back), at(-sheet_x, -d / 2.0 - SKIN, PI, sheet_w, sheet_h)));
                b.spawn((either(), mesh(), MeshMaterial3d(kit.plastic[1].clone()), at(0.0, -d / 2.0 - 2.0 * SKIN, PI, w, 1.0)));
                // its top and bottom edges, so a case turned on end or tipped over isn't open
                for (y, tip) in [(0.5, -PI / 2.0), (-0.5, PI / 2.0)] {
                    b.spawn((mesh(), MeshMaterial3d(case.clone()), Transform::from_xyz(0.0, y, 0.0).with_rotation(Quat::from_rotation_x(tip)).with_scale(Vec3::new(w, d, 1.0))));
                }
                // a spine on either side: the left stack shows the one, the right stack the other
                for (x, turn, shade) in [(-w / 2.0, -PI / 2.0, 1), (w / 2.0, PI / 2.0, 2)] {
                    let side = |out: f32, m: &Handle<StandardMaterial>, tall: f32| (mesh(), MeshMaterial3d(m.clone()), Transform::from_xyz(x + x.signum() * out, 0.0, 0.0).with_rotation(Quat::from_rotation_y(turn)).with_scale(Vec3::new(d, tall, 1.0)));
                    b.spawn(side(0.0, &paper, 1.0));
                    b.spawn(side(SKIN, &spine, 1.0));
                    if let Some(art) = &spine_art {
                        b.spawn(side(2.0 * SKIN, art, sheet_h));
                    }
                    let shaded = b.spawn(side(3.0 * SKIN, &kit.shade[shade], 1.0)).id();
                    if shade == 1 {
                        b.commands().entity(shaded).insert(Either([kit.shade[0].clone(), kit.shade[1].clone()]));
                    }
                }
                // the chosen case: light inside its back's edges, and its cover mirrored in the floor
                b.spawn((OnChosen, Rim, mesh(), MeshMaterial3d(kit.rim.clone()), at(0.0, -d / 2.0 - 4.0 * SKIN, PI, w, 1.0), Visibility::Hidden));
                let floor = -0.5 - 3.0 / stage.bh;
                b.spawn((OnChosen, Mesh3d(kit.mirror.clone()), MeshMaterial3d(mirrored), Transform::from_xyz(sheet_x, floor - edge, d / 2.0).with_scale(Vec3::new(sheet_w, sheet_h, 1.0)), Visibility::Hidden));
                // every case: a pale strip of floor under it
                b.spawn((Floor, mesh(), MeshMaterial3d(kit.strip.clone()), Transform::from_xyz(0.0, floor - 0.19, d / 2.0).with_scale(Vec3::new(w, 0.38, 1.0))));
            });
        });
    }
}

/// Pictures decoded since the last frame go onto the sheets that wait for them; the chosen case's back and spine
/// are asked for when it's chosen.
pub fn apply_covers(
    loader: Res<ArtLoader>,
    cursor: Res<Cursor>,
    mut covers: ResMut<Covers>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut slots: Query<&mut Slot>,
) {
    covers.landing.extend(loader.finished());
    // a shelf's worth of pictures lands over a few frames rather than all in one
    let start = std::time::Instant::now();
    let mut count = 0;
    while let Some(d) = covers.landing.pop_front() {
        count += 1;
        if let Some(hue) = d.hue {
            covers.hues.insert(d.path.clone(), hue);
        }
        if let Some(swatch) = d.swatch {
            covers.swatches.insert(d.path.clone(), swatch);
        }
        let done = d.image.map(|(w, h, data)| (images.add(to_image(w, h, data)), w as f32 / h as f32));
        for sheet in covers.waiting.remove(&d.path).unwrap_or_default() {
            if let Some((img, aspect)) = &done {
                show(&mut materials, &sheet, img, *aspect);
            }
        }
        covers.loaded.insert(d.path, done);
        // (each is a texture for the GPU to take in this frame too)
        if start.elapsed() > LANDING || count >= LANDING_MOST {
            break;
        }
    }
    if count > 0 {
        crate::frames::note(format!("{count} pictures landed"));
    }
    // a picture a case still wears stays on the card: its material holds it
    if covers.loaded.len() > KEPT {
        let mut by_age: Vec<(u64, PathBuf)> = covers.loaded.keys().map(|k| (covers.used.get(k).copied().unwrap_or(0), k.clone())).collect();
        by_age.sort_unstable_by_key(|x| x.0);
        for (_, k) in by_age.into_iter().take(KEPT / 4) {
            covers.loaded.remove(&k);
            covers.used.remove(&k);
        }
    }
    let mut dress: Vec<Mut<Slot>> = slots.iter_mut().filter(|s| !s.dressed && s.index.abs_diff(cursor.game) <= DRESSED).collect();
    dress.sort_by_key(|s| s.index.abs_diff(cursor.game));
    for mut s in dress {
        s.dressed = true;
        for (art, sheet) in s.near.clone() {
            covers.want(art, sheet, &loader, &mut materials);
        }
    }
    for mut s in slots.iter_mut().filter(|s| s.dressed && s.index.abs_diff(cursor.game) > BARE) {
        s.dressed = false;
        let worn = std::mem::take(&mut s.worn);
        for (i, (_, sheet)) in s.near.iter().chain(&worn).enumerate() {
            covers.unwant(&sheet.0);
            if let Some(mut m) = materials.get_mut(&sheet.0) {
                m.base_color_texture = None;
                // (a spine's own picture lies over the painted one: bare, it's clear again rather than white)
                if i >= s.near.len() && m.alpha_mode == AlphaMode::Blend {
                    m.base_color = Color::NONE;
                }
            }
        }
        s.late.extend(worn);
    }
    for mut s in slots.iter_mut().filter(|s| s.index == cursor.game && !s.late.is_empty()) {
        let late = std::mem::take(&mut s.late);
        for (art, sheet) in late.iter().cloned() {
            covers.want(art, sheet, &loader, &mut materials);
        }
        s.worn.extend(late);
    }
}

/// how long a frame spends putting decoded pictures on cases
const LANDING: std::time::Duration = std::time::Duration::from_millis(2);
/// and how many it puts on at most
const LANDING_MOST: usize = 6;

/// Where a case stands when `chosen` is the chosen one (app.js place()).
fn place(index: usize, chosen: usize, stage: &Stage) -> Place {
    let d = index as f32 - chosen as f32;
    if d == 0.0 {
        return Place { x: 0.0, z: stage.bw * 1.05, ry: 22.0 };
    }
    let (away, side) = (d.abs(), d.signum());
    Place { x: side * (stage.bw * 1.22 + (away - 1.0) * (stage.bw * 0.22 + stage.bd * 0.9)), z: -stage.bw * 0.7 - away * 6.0, ry: -side * 60.0 }
}

/// Eases every case toward its place: the chosen one forward and turned a little (round to its back when that's
/// asked for), the rest in the two stacks, under a darker film.
pub fn arrange(
    time: Res<Time>,
    cursor: Res<Cursor>,
    stage: Res<Stage>,
    kit: Res<Kit>,
    covers: Res<Covers>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut slots: Query<(&mut Slot, &mut Transform, &mut Visibility, &Children), (Without<Turning>, Without<OnChosen>)>,
    mut turning: Query<(&mut Transform, &Children), With<Turning>>,
    mut either: Query<(&Either, &mut MeshMaterial3d<StandardMaterial>)>,
    mut worn: Query<(&mut Visibility, Has<Rim>), (With<OnChosen>, Without<Slot>)>,
    mut floors: Query<&mut Visibility, (With<Floor>, Without<Slot>, Without<OnChosen>)>,
    lids: Query<&Children, With<Lid>>,
    inspect: Res<Inspect>,
    settings: Res<crate::settings::Settings>,
    mut rim: Local<Option<Eased>>,
) {
    let now = time.elapsed_secs();
    let held = inspect.held.now(now, HOLD_UP, EASE);
    // under an opaque Settings or Details nothing of the shelf is drawn
    let covered = settings.covers_shelf();
    // out as Inspect picks the case up, back once it's set down
    let rim = rim.get_or_insert(Eased::at(1.0));
    let glow = rim.now(now, RIM_FADE, EASE).clamp(0.0, 1.0);
    rim.head_for(if inspect.on || held > 0.0 { 0.0 } else { 1.0 }, glow, now);
    for (mut s, mut t, mut seen, children) in &mut slots {
        let chosen = s.index == cursor.game;
        let to = place(s.index, cursor.game, &stage);
        let here = |s: &Slot| {
            let k = bezier(SLIDE_CURVE, (now - s.since) / SLIDE);
            Place { x: s.from.x + (s.to.x - s.from.x) * k, z: s.from.z + (s.to.z - s.from.z) * k, ry: s.from.ry + (s.to.ry - s.from.ry) * k }
        };
        if s.since == f32::MIN {
            // a new shelf's cases appear in place
            (s.from, s.to, s.since) = (to, to, now - SLIDE);
        } else if to != s.to {
            (s.from, s.to, s.since) = (here(&s), to, now);
        }
        let in_view = s.index.abs_diff(cursor.game) <= IN_VIEW;
        seen.set_if_neq(if in_view && !covered { Visibility::Visible } else { Visibility::Hidden });
        // (a case out of sight keeps its slide going above, and is placed and lit again once it's back)
        if !in_view || covered {
            continue;
        }
        let at = here(&s);
        let mut placed = Transform { translation: Vec3::new(at.x, 0.0, at.z), rotation: Quat::from_rotation_y(at.ry.to_radians()), scale: Vec3::splat(stage.bh) };
        if chosen && held > 0.0 {
            // up from its place into the hand: nearer, a little higher, facing the eye
            // (kept clear of the eye: further once it's open or its disc is out)
            let (lid, out) = inspect.opened(now);
            placed.translation = placed.translation.lerp(inspect.held_at(stage.bw, stage.bh, stage.bh * (0.7 + 0.2 * lid + 0.5 * out)), held);
            placed.rotation = Quat::from_rotation_y((at.ry * (1.0 - held)).to_radians());
        }
        t.set_if_neq(placed);

        let film = s.dim.now(now, 0.45, EASE);
        s.dim.head_for(if chosen { 0.0 } else if inspect.on { 0.72 } else { 0.34 }, film, now);
        if let Some(mut m) = materials.get_mut(&s.front) {
            let want = Color::srgb(1.0 - film, 1.0 - film, 1.0 - film);
            if m.base_color != want {
                m.base_color = want;
            }
        }
        if let Some(hue) = covers.hues.get(&s.front_key) {
            s.hue = *hue;
        }
        // the band of light slides with the case's angle and place
        let slide = (-at.ry / 110.0 - at.x / (stage.bw * 7.0)) * 0.8325;
        let (uv, tint) = (bevy::math::Affine2::from_scale_angle_translation(Vec2::new(1.0 / 1.2, 1.0), 0.0, Vec2::new(0.1 / 1.2 - slide, 0.0)), Color::srgba(1.0, 1.0, 1.0, if chosen { 1.0 } else { 0.55 }));
        // (written only when it changes: every write has the material prepared again for the GPU)
        if materials.get(&s.glare).is_some_and(|m| m.uv_transform != uv || m.base_color != tint) {
            if let Some(mut m) = materials.get_mut(&s.glare) {
                (m.uv_transform, m.base_color) = (uv, tint);
            }
        }

        let angle = s.turn.now(now, TURN, TURN_CURVE);
        s.turn.head_for(if chosen && cursor.flipped { 180.0 } else { 0.0 }, angle, now);
        for child in children.iter() {
            let Ok((mut turn, parts)) = turning.get_mut(child) else { continue };
            let rotation = if chosen && held > 0.0 {
                Quat::from_euler(EulerRot::XYZ, (inspect.pitch * held).to_radians(), (angle + inspect.yaw * held).to_radians(), 0.0)
            } else {
                Quat::from_rotation_y(angle.to_radians())
            };
            if turn.rotation != rotation {
                turn.rotation = rotation;
            }
            // (the front's parts are on its lid)
            for part in parts.iter().flat_map(|p| std::iter::once(p).chain(lids.get(p).into_iter().flat_map(|c| c.iter()))) {
                if let Ok((looks, mut m)) = either.get_mut(part) {
                    let want = &looks.0[usize::from(!chosen)];
                    if m.0 != *want {
                        m.0 = want.clone();
                    }
                }
                if let Ok((mut seen, is_rim)) = worn.get_mut(part) {
                    // (its light on the floor and its mirror image stay on the shelf)
                    let on = chosen && if is_rim { glow > 0.0 } else { held == 0.0 };
                    seen.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
                }
                if let Ok(mut seen) = floors.get_mut(part) {
                    seen.set_if_neq(if chosen && held > 0.0 { Visibility::Hidden } else { Visibility::Inherited });
                }
            }
        }
        if chosen {
            if let Some(mut m) = materials.get_mut(&kit.rim) {
                let want = lit(s.hue, 0.9).with_alpha(glow);
                if m.base_color != want {
                    m.base_color = want;
                }
            }
        }
    }
}

/// The front of a case, hinged at its spine to open in Inspect.
#[derive(Component)]
pub struct Lid;

/// The disc or cartridge in the case Inspect holds.
#[derive(Component)]
pub struct Media;

/// The case Inspect holds open: its slot, the parts made for its inside, its lid, the part of it that turns and its
/// disc or cartridge (its width, and whether it's a cartridge).
#[derive(Default)]
pub struct Opened {
    slot: Option<Entity>,
    parts: Vec<Entity>,
    lid: Option<Entity>,
    turning: Option<Entity>,
    media: Option<OpenMedia>,
}

/// The disc or cartridge out of the open case: its holder, its width, whether it's a cartridge, and its half height
/// and its thickness, in its widths.
#[derive(Clone, Copy)]
struct OpenMedia {
    holder: Entity,
    across: f32,
    cart: bool,
    half_tall: f32,
    thick: f32,
}

/// A disc's thickness and how far it lies off the tray's floor, in its widths: as thick as a real one (1.2 mm across
/// 120 mm) and a little more, so it reads as a disc and not a sheet when it's turned.
const DISC_THICK: f32 = 0.014;
const DISC_OFF: f32 = 0.004;
/// how far in front of the case (and its open lid) a turned disc or cartridge's back edge stays, in case heights
const CLEAR: f32 = 0.03;

/// How much further toward the eye than `ahead` a disc or cartridge turned by `rotation` at `scale` must come for
/// its far edge to stay in front of `front`: turned, that edge swings back by up to its radius (or, for a
/// cartridge, its half width and half height), and through its thickness.
fn forward_to_clear(m: &OpenMedia, rotation: Quat, scale: f32, ahead: f32, front: f32) -> f32 {
    let (ax, ay, az) = ((rotation * Vec3::X).z, (rotation * Vec3::Y).z, (rotation * Vec3::Z).z);
    let reach = if m.cart { 0.5 * ax.abs() + m.half_tall * ay.abs() } else { 0.5 * ax.hypot(ay) };
    let deepest = scale * (reach - (az * m.thick).min(0.0));
    (front - (ahead - deepest)).max(0.0)
}

/// The wall of a round edge, `r` across its middle, from z 0 to `depth`: a disc's rim, or its hole's.
fn disc_edge(r: f32, depth: f32) -> Mesh {
    const N: u32 = 96;
    let (mut pos, mut normal, mut uv, mut idx) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for i in 0..=N {
        let a = i as f32 / N as f32 * 2.0 * PI;
        let (s, c) = a.sin_cos();
        for z in [0.0, depth] {
            pos.push([c * r, s * r, z]);
            normal.push([c, s, 0.0]);
            uv.push([i as f32 / N as f32, z / depth.max(f32::EPSILON)]);
        }
        if i < N {
            let k = i * 2;
            idx.extend([k, k + 2, k + 1, k + 1, k + 2, k + 3]);
        }
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normal)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(Indices::U32(idx))
}

/// A disc's underside, `size` pixels across, as inspect3d.js discBackTexture draws it in the tint of the console's
/// format, under a faint rainbow sheen: the Electron app's disc was iridescent, and nothing here is lit.
fn disc_back_picture(size: u32, console: &str) -> Picture {
    let base = match console {
        "ps3" | "ps4" | "ps5" | "wiiu" => [196.0, 200.0, 232.0],
        "gc" => [214.0, 210.0, 226.0],
        _ => [226.0, 218.0, 196.0],
    }
    .map(|v: f32| v / 255.0);
    let clear = ([0.85, 0.87, 0.9], 0.45);
    let tint = |k: f32| base.map(|v| (v * k).clamp(0.0, 1.0));
    // a hue from 0 to 1, fully saturated
    let rainbow = |h: f32| [0.0f32, 1.0 / 3.0, 2.0 / 3.0].map(|o| (0.5 + 0.5 * (2.0 * PI * (h + o)).cos()).clamp(0.0, 1.0));
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - Vec2::splat(size as f32 / 2.0);
            // from the middle (0) to the edge (1)
            let r = d.length() / (size as f32 / 2.0);
            let (c, a) = match r {
                r if !(0.14..=1.0).contains(&r) => continue,
                r if r < 0.2 || r > 0.985 => clear,
                r if r < 0.355 => (tint(1.12), 1.0),
                r if r < 0.365 => (tint(0.75), 1.0),
                r if (0.876..0.884).contains(&r) => (tint(0.7), 1.0),
                r if r >= 0.884 => (tint(1.0 - 0.55 * 0.14), 1.0),
                r => (tint(1.0 + 0.35 * (0.12 * (r * 190.0).sin() - 0.1)), 1.0),
            };
            let c = if a < 1.0 {
                c
            } else {
                // brightest in two lobes across the disc, its colours running round it and outward
                let angle = d.y.atan2(d.x);
                let lobe = 0.5 + 0.5 * (2.0 * angle).cos();
                let sheen = rainbow(angle / PI + r * 0.6);
                let k = 0.22 * lobe;
                [0, 1, 2].map(|i| c[i] * (1.0 - k) + sheen[i] * k)
            };
            let i = ((y * size + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], a].map(|v| (v * 255.0).round() as u8));
        }
    }
    Picture { width: size, height: size, rgba }
}

/// A plain disc's printed side, `size` pixels across, in a colour, its middle clear round the hole and its rim silver.
fn disc_picture(size: u32, label: Rgba) -> Picture {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let silver = [0.8, 0.81, 0.84];
    for y in 0..size {
        for x in 0..size {
            let r = Vec2::new(x as f32 + 0.5, y as f32 + 0.5).distance(Vec2::splat(size as f32 / 2.0)) / size as f32;
            let (c, a) = match r {
                r if !(0.075..=0.5).contains(&r) => continue,
                r if r < 0.17 => ([0.85, 0.87, 0.9], 0.45),
                r if r < 0.485 => ([label[0], label[1], label[2]].map(|v| v * 0.8 + 0.2), 1.0),
                _ => (silver, 1.0),
            };
            let i = ((y * size + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], a].map(|v| (v * 255.0).round() as u8));
        }
    }
    Picture { width: size, height: size, rgba }
}

/// Opens the case Inspect holds: its lid swings open on the spine, showing the inside of its front (the manual's
/// cover, or a plain insert) and its disc or cartridge in the tray, which comes out toward the eye. Its inside is
/// made when it's held up and cleared once it's back on the shelf, shut.
pub fn open_case(
    mut commands: Commands,
    time: Res<Time>,
    lib: Res<LibraryRes>,
    cursor: Res<Cursor>,
    inspect: Res<Inspect>,
    kit: Res<Kit>,
    loader: Res<ArtLoader>,
    mut covers: ResMut<Covers>,
    (mut meshes, mut materials, mut images): (ResMut<Assets<Mesh>>, ResMut<Assets<StandardMaterial>>, ResMut<Assets<Image>>),
    slots: Query<(Entity, &Slot, &Children)>,
    mut turning: Query<(&mut Transform, &Children), (With<Turning>, Without<Lid>, Without<Media>)>,
    mut lids: Query<&mut Transform, (With<Lid>, Without<Turning>, Without<Media>)>,
    mut media: Query<&mut Transform, (With<Media>, Without<Turning>, Without<Lid>)>,
    mut opened: Local<Opened>,
) {
    let now = time.elapsed_secs();
    let held = inspect.held.now(now, HOLD_UP, EASE);
    let (lid, out) = inspect.opened(now);
    let chosen = slots.iter().find(|(_, s, _)| s.index == cursor.game);
    let want = chosen.filter(|_| inspect.on || held > 0.0 || lid > 0.0).map(|(e, ..)| e);
    if opened.slot != want {
        // (the case before shuts, and loses its inside)
        for part in opened.parts.drain(..) {
            commands.entity(part).try_despawn();
        }
        if let Some(mut t) = opened.lid.and_then(|l| lids.get_mut(l).ok()) {
            t.rotation = Quat::IDENTITY;
        }
        if let Some((mut t, _)) = opened.turning.and_then(|e| turning.get_mut(e).ok()) {
            t.translation = Vec3::ZERO;
        }
        *opened = Opened::default();
        let game = match &lib.0 {
            LibraryState::Ready(l) => l.shelves.get(cursor.shelf).and_then(|s| s.games.get(cursor.game)),
            _ => None,
        };
        if let (Some((slot, s, children)), Some(g)) = (chosen.filter(|_| want.is_some()), game) {
            let Some(turns) = children.iter().find(|c| turning.contains(*c)) else { return };
            let Some(hinge) = turning.get(turns).ok().and_then(|(_, parts)| parts.iter().find(|p| lids.contains(*p))) else { return };
            let Inner { w, d, sheet, case, side, console } = s.inner.clone();
            let plain = |m: &mut Assets<StandardMaterial>, c: Rgba| m.add(StandardMaterial { base_color: color(c), unlit: true, ..default() });
            let face = |m: Handle<StandardMaterial>, t: Transform| (Mesh3d(kit.face.clone()), MeshMaterial3d(m), t);
            let side_m = plain(&mut materials, side);
            let mut parts = Vec::new();
            // the tray: its floor, and the inside of its walls
            let tray = [
                Transform::from_xyz(0.0, 0.0, -d / 2.0 + SKIN).with_scale(Vec3::new(w, 1.0, 1.0)),
                Transform::from_xyz(0.0, 0.5 - SKIN, 0.0).with_rotation(Quat::from_rotation_x(PI / 2.0)).with_scale(Vec3::new(w, d, 1.0)),
                Transform::from_xyz(0.0, -0.5 + SKIN, 0.0).with_rotation(Quat::from_rotation_x(-PI / 2.0)).with_scale(Vec3::new(w, d, 1.0)),
                Transform::from_xyz(w / 2.0 - SKIN, 0.0, 0.0).with_rotation(Quat::from_rotation_y(-PI / 2.0)).with_scale(Vec3::new(d, 1.0, 1.0)),
                Transform::from_xyz(-w / 2.0 + SKIN, 0.0, 0.0).with_rotation(Quat::from_rotation_y(PI / 2.0)).with_scale(Vec3::new(d, 1.0, 1.0)),
            ];
            // (its floor a little darker than its walls, for depth: nothing here is lit)
            let floor = plain(&mut materials, [side[0] * 0.7, side[1] * 0.7, side[2] * 0.7, side[3]]);
            for (i, t) in tray.into_iter().enumerate() {
                parts.push(commands.spawn(face(if i == 0 { floor.clone() } else { side_m.clone() }, t)).insert(ChildOf(turns)).id());
            }
            // inside the lid: the manual's cover, or a plain insert in the case's colour
            let inside = |x: f32, z: f32, sx: f32, sy: f32| Transform::from_xyz(x, 0.0, z).with_rotation(Quat::from_rotation_y(PI)).with_scale(Vec3::new(sx, sy, 1.0));
            parts.push(commands.spawn(face(side_m.clone(), inside(w / 2.0, -SKIN, w, 1.0))).insert(ChildOf(hinge)).id());
            let insert = match g.art.manual.first() {
                Some(page) => {
                    let m = plain(&mut materials, [1.0; 4]);
                    covers.want(Art::File(page.clone()), (m.clone(), sheet.x / sheet.y), &loader, &mut materials);
                    m
                }
                None => plain(&mut materials, case.map(|v| v * 0.85 + 0.15)),
            };
            parts.push(commands.spawn(face(insert, inside(w / 2.0, -2.0 * SKIN, sheet.x, sheet.y))).insert(ChildOf(hinge)).id());
            // in the tray: its disc (its own picture, or a plain one in the case's colour) or its cartridge
            let across = looks::media_size(&console) * w;
            let cart = matches!(looks::media_word(&console), "Cartridge" | "Floppy disk");
            let holder = commands.spawn((Media, Transform::from_xyz(0.0, 0.0, -d / 2.0).with_scale(Vec3::splat(across)), Visibility::default(), ChildOf(turns))).id();
            let mut shape = (0.5, DISC_OFF + DISC_THICK);
            if cart {
                // (a 3.5" floppy is 90 × 94 mm and 3.3 mm thick, in dark plastic: inspect3d.js; a cartridge's cradle
                // there is 1.1 of its widths tall)
                let floppy = looks::media_word(&console) == "Floppy disk";
                let (tall, thick) = if floppy { (94.0 / 90.0, 3.3 / 90.0) } else { (1.1, 0.08) };
                let shell = plain(&mut materials, if floppy { [0.12, 0.12, 0.13, 1.0] } else { [0.32, 0.32, 0.34, 1.0] });
                let body = meshes.add(Cuboid::new(1.0, tall, thick));
                commands.spawn((Mesh3d(body), MeshMaterial3d(shell), Transform::from_xyz(0.0, 0.0, thick / 2.0), ChildOf(holder)));
                let label = Vec2::new(0.84f32.min(0.62 * tall * sheet.x / sheet.y), 0.0);
                let label = Vec2::new(label.x, label.x * sheet.y / sheet.x);
                commands.spawn((face(s.front.clone(), Transform::from_xyz(0.0, tall / 2.0 - 0.08 - label.y / 2.0, thick + 0.004).with_scale(label.extend(1.0))), ChildOf(holder)));
                shape = (tall / 2.0, thick + 0.004);
            } else {
                let round = meshes.add(Circle::new(0.5));
                let top = match &g.art.disc {
                    Some(path) => {
                        let m = materials.add(StandardMaterial { unlit: true, alpha_mode: AlphaMode::Blend, ..default() });
                        covers.want(Art::File(path.clone()), (m.clone(), 0.0), &loader, &mut materials);
                        m
                    }
                    None => materials.add(StandardMaterial { base_color_texture: Some(picture(&mut images, disc_picture(512, case))), unlit: true, alpha_mode: AlphaMode::Blend, ..default() }),
                };
                let under = materials.add(StandardMaterial { base_color_texture: Some(picture(&mut images, disc_back_picture(512, &console))), unlit: true, alpha_mode: AlphaMode::Blend, ..default() });
                commands.spawn((Mesh3d(round.clone()), MeshMaterial3d(top), Transform::from_xyz(0.0, 0.0, DISC_OFF + DISC_THICK), ChildOf(holder)));
                commands.spawn((Mesh3d(round), MeshMaterial3d(under), Transform::from_xyz(0.0, 0.0, DISC_OFF).with_rotation(Quat::from_rotation_y(PI)), ChildOf(holder)));
                let edge = materials.add(StandardMaterial { base_color: Color::srgb(0.66, 0.68, 0.73), unlit: true, double_sided: true, cull_mode: None, ..default() });
                for r in [0.5, 0.07] {
                    commands.spawn((Mesh3d(meshes.add(disc_edge(r, DISC_THICK))), MeshMaterial3d(edge.clone()), Transform::from_xyz(0.0, 0.0, DISC_OFF), ChildOf(holder)));
                }
            }
            parts.push(holder);
            let out_of_case = OpenMedia { holder, across, cart, half_tall: shape.0, thick: shape.1 };
            *opened = Opened { slot: Some(slot), parts, lid: Some(hinge), turning: Some(turns), media: Some(out_of_case) };
        }
    }
    let Some(slot) = opened.slot.and_then(|e| slots.get(e).ok()) else { return };
    let Inner { w, d, .. } = slot.1.inner;
    if let Some(mut t) = opened.lid.and_then(|l| lids.get_mut(l).ok()) {
        let want = Quat::from_rotation_y(-(LID_OPEN * lid).to_radians());
        if t.rotation != want {
            t.rotation = want;
        }
    }
    // the open case turns about its own middle, past the lid out at its side
    let edge = -w / 2.0 + w * (LID_OPEN * lid).to_radians().cos();
    let middle = (edge.min(-w / 2.0) + w / 2.0) / 2.0;
    if let Some((mut t, _)) = opened.turning.and_then(|e| turning.get_mut(e).ok()) {
        let want = t.rotation * Vec3::new(-middle, 0.0, 0.0);
        if t.translation != want {
            t.translation = want;
        }
    }
    if let Some((mut t, m)) = opened.media.and_then(|m| Some((media.get_mut(m.holder).ok()?, m))) {
        let nudge = (PI * ((now - inspect.bump) / 0.3).clamp(0.0, 1.0)).sin() * 0.06;
        let rest = Vec3::new(0.0, 0.0, -d / 2.0 + 2.0 * SKIN);
        let rotation = Quat::from_rotation_y((inspect.spin.x * out).to_radians()) * Quat::from_rotation_x((inspect.spin.y * out).to_radians()) * Quat::from_rotation_z((inspect.whirl * out).to_radians());
        let scale = m.across * (1.0 + GROW[usize::from(m.cart)] * out);
        // in front of the case's front and of the lid open at its side
        let front = d / 2.0 + (w * (LID_OPEN * lid).to_radians().sin()).max(0.0) + CLEAR;
        let ahead = d / 2.0 + LIFT;
        let forward = forward_to_clear(&m, rotation, scale, ahead, front);
        let want = Transform { translation: rest.lerp(Vec3::new(middle, 0.0, ahead + forward), out) + Vec3::Z * nudge, rotation, scale: Vec3::splat(scale) };
        t.set_if_neq(want);
    }
}

/// The backdrop behind the shelf, painted again when the theme, the colour under the chosen case or the window
/// changes, and the glow behind the chosen case.
pub fn backdrop(
    time: Res<Time>,
    lib: Res<LibraryRes>,
    cursor: Res<Cursor>,
    stage: Res<Stage>,
    settings: Res<crate::settings::Settings>,
    window: Query<&Window, With<PrimaryWindow>>,
    mut back: ResMut<Backdrop>,
    mut images: ResMut<Assets<Image>>,
    covers: Res<Covers>,
    customs: Res<Customs>,
    mut lit_in: ResMut<Lit>,
    mut swatch: ResMut<ChosenSwatch>,
    slots: Query<&Slot>,
    mut behind: Query<(&Behind, &mut ImageNode, &mut Node)>,
    mut moved: Local<((usize, usize), f32)>,
) {
    let LibraryState::Ready(library) = &lib.0 else { return };
    let (Some(shelf), Ok(window)) = (library.shelves.get(cursor.shelf), window.single()) else { return };
    if stage.bh <= 0.0 {
        return;
    }
    let now = time.elapsed_secs();
    if moved.0 != (cursor.shelf, cursor.game) {
        *moved = ((cursor.shelf, cursor.game), now);
    }
    let mut theme = settings.theme();
    // a custom theme: its picture, or its own picture for this shelf; one that's gone is Spectrum
    let custom = customs.list.iter().find(|c| c.0.id == theme);
    let wall = custom.map(|(t, hue)| WallJob { file: t.shelves.get(&shelf.id).unwrap_or(&t.bg).clone(), shade: t.shade, blur: t.blur, glow: t.glow, hue: *hue });
    if wall.is_none() && theme.starts_with("custom-") {
        theme = "spectrum".into();
    }
    let chosen = slots.iter().find(|s| s.index == cursor.game);
    let own = chosen.map_or(0.0, |s| s.hue);
    let cover = chosen.map_or_else(Default::default, |s| (s.front_key.clone(), covers.swatches.get(&s.front_key).cloned()));
    let same = match (&swatch.0, &cover.1) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    if !same {
        swatch.0 = cover.1.clone();
    }
    // the shelf's colour walks a little from its first case to its last (app.js shelfHue)
    let along = cursor.game as f64 / (shelf.games.len().max(2) - 1) as f64;
    let sh = f64::from(looks::look(&shelf.id).hue.unwrap_or(own)) + (along * 2.0 - 1.0) * 16.0;
    (lit_in.glow, lit_in.shelf) = (wall.as_ref().map_or_else(|| themes::halo(&theme, sh, None), |w| w.hue) as f32, sh as f32);
    let lit_hue = lit_in.glow;
    // Artwork: the game's wide art, else its cover's own file (a drawn cover has none); Blur: its wide art, when it
    // has some, in the cover's place
    let hero = shelf.games.get(cursor.game).and_then(|g| g.hero.clone());
    let art = match theme.as_str() {
        "artwork" => hero.map(|f| (f, OwnArt::Wide)).or_else(|| Some((cover.0.clone(), OwnArt::Poster)).filter(|c| !["drawn:", "grey:"].iter().any(|made| c.0.to_string_lossy().starts_with(made)))),
        "blur" => hero.map(|f| (f, OwnArt::Soft)),
        _ => None,
    }
    .filter(|_| wall.is_none());
    // a backdrop of soft colours is painted small and stretched
    let part = if themes::fine(&theme) || wall.is_some() || art.as_ref().is_some_and(|a| a.1 != OwnArt::Soft) { window.scale_factor().min(1.5) } else { 0.25 };
    // (a picture doesn't change with the shelf's colour or the chosen cover)
    let (sh_now, own_now, cover) = if wall.is_some() { (0.0, 0.0, Default::default()) } else { ((sh * 2.0).round() / 2.0, f64::from(own), cover) };
    // (a theme without the cover's wash isn't painted again for another cover)
    let cover = if themes::washes(&theme) || art.is_some() { cover } else { Default::default() };
    let wanted = Wanted { theme: theme.clone(), sh: sh_now, hue: own_now, wall, cover, art, stage: *stage, pixels: ((stage.w * part).round().max(2.0) as u32, (stage.h * part).round().max(2.0) as u32) };
    // while the cases slide past, only once they stop
    let settled = now - moved.1 > 0.12 || back.asked.is_none();
    if settled && !settings.covers_shelf() && back.asked.as_ref() != Some(&wanted) {
        back.asked = Some(wanted.clone());
        let _ = back.ask.send(wanted);
    }
    let newest = back.done.lock().ok().and_then(|done| done.try_iter().last());
    if let Some(p) = newest {
        crate::frames::note(format!("backdrop {}×{}", p.width, p.height));
        // the picture that was fading in becomes the one underneath, and the new one is written over the one that
        // was underneath (two textures, reused, rather than a new one each time)
        let was = behind.iter().find(|(which, ..)| matches!(which, Behind::New)).map(|(_, image, _)| image.image.clone());
        let under = behind.iter().find(|(which, ..)| matches!(which, Behind::Old)).map(|(_, image, _)| image.image.clone());
        let spare = under.filter(|u| back.shown && Some(u) != was.as_ref() && images.get(u).is_some_and(|i| i.width() == p.width && i.height() == p.height));
        let fresh = match spare {
            Some(h) => {
                if let Some(mut image) = images.get_mut(&h) {
                    image.data = Some(p.rgba);
                }
                h
            }
            None => picture(&mut images, p),
        };
        for (which, mut image, _) in &mut behind {
            match (which, &was) {
                (Behind::Old, Some(was)) if back.shown => (image.image, image.color) = (was.clone(), Color::WHITE),
                (Behind::New, _) => image.image = fresh.clone(),
                _ => {}
            }
        }
        (back.shown, back.since) = (true, now);
    }
    let fade = if back.shown { bezier(EASE, (now - back.since) / 0.8) } else { 0.0 };
    let (w, h) = (stage.bw * 2.6, stage.bh * 1.9);
    let repaint = back.halo != (w, h);
    back.halo = (w, h);
    for (which, mut image, mut node) in &mut behind {
        match which {
            Behind::Old | Behind::Moving => {}
            Behind::New => image.color = Color::srgba(1.0, 1.0, 1.0, fade),
            Behind::Halo => {
                if repaint {
                    let mut p = rustyshelf_core::cssbg::paint("radial-gradient(closest-side,#fff,transparent)", (w / 2.0).round().max(2.0) as u32, (h / 2.0).round().max(2.0) as u32, 0.5);
                    for px in p.rgba.as_chunks_mut::<4>().0 {
                        // light over a dark backdrop fades faster in linear light than in the browser
                        let a = f32::from(px[3]) / 255.0 * 0.62;
                        px[3] = (a.powf(1.5) * 255.0) as u8;
                    }
                    image.image = picture(&mut images, p);
                }
                // (it steps aside with the shelf for the quick menu)
                let k = settings.panels.aside(now);
                let (w, h) = (w * (1.0 - 0.08 * k), h * (1.0 - 0.08 * k));
                (node.left, node.top, node.width, node.height) = (px(stage.w / 2.0 - w / 2.0 - 0.17 * stage.w * k), px(stage.h * EYE_Y - h / 2.0), px(w), px(h));
                // it breathes: down to .55 and back every 3.4 s
                let beat = (now / 3.4).fract();
                let breath = 1.0 - 0.45 * bezier(EASE_IN_OUT, 1.0 - (beat * 2.0 - 1.0).abs());
                image.color = lit(lit_hue, 0.95).with_alpha(breath * themes::halo_strength(&theme));
            }
        }
    }
}

/// A frame of the theme's moving layer to draw.
struct Tick {
    theme: String,
    dt: f32,
    hue: f32,
    /// the layer's size in pixels, how many of them go to a pixel of the window, and how far down it the floor is
    size: (u32, u32),
    scale: f32,
    floor: f32,
}

/// What moves behind the shelf in the theme, drawn off the frame thirty times a second.
#[derive(Resource)]
pub struct Moving {
    ask: Sender<Tick>,
    done: Mutex<Receiver<Picture>>,
    /// a frame is being drawn
    busy: bool,
    last: f32,
    image: Option<Handle<Image>>,
    /// the image is sampled as pixels (Arcade)
    pixels: bool,
}

/// As many pixels as the layer is drawn with at most: a larger window's is drawn smaller and stretched.
const MOVING_PIXELS: f32 = 1280.0 * 720.0;

fn part_of(stage: &Stage) -> f32 {
    (MOVING_PIXELS / (stage.w * stage.h)).sqrt().min(1.0)
}

impl Default for Moving {
    fn default() -> Self {
        // light over a dark backdrop comes out stronger in linear light than in the browser: its alpha, taken down
        let dimmer: Vec<u8> = (0..256).map(|a| ((a as f32 / 255.0).powf(1.6) * 255.0).round() as u8).collect();
        let mut made: Option<(themes_fx::Layer, (u32, u32), String, Vec<u8>)> = None;
        let (ask, done) = crate::threads::worker(false, move |tick: Tick| {
            if made.as_ref().is_none_or(|m| m.1 != tick.size || m.2 != tick.theme) {
                let layer = match made.take() {
                    Some((layer, size, ..)) if size == tick.size => layer,
                    _ => themes_fx::Layer::new(tick.size.0, tick.size.1, tick.scale, tick.floor, tick.hue),
                };
                made = Some((layer, tick.size, tick.theme.clone(), themes::corners(&tick.theme, tick.size.0, tick.size.1)));
            }
            let (layer, _, _, corners) = made.as_mut()?;
            let mut p = layer.frame(&tick.theme, tick.dt, tick.hue, 200.0);
            // the theme's dark corners lie over what moves
            for (px, light) in p.rgba.as_chunks_mut::<4>().0.iter_mut().zip(corners.iter()) {
                if px[3] > 0 {
                    for c in &mut px[..3] {
                        *c = ((u16::from(*c) * u16::from(*light) + 127) / 255) as u8;
                    }
                    px[3] = dimmer[usize::from(px[3])];
                }
            }
            Some(p)
        });
        Moving { ask, done, busy: false, last: 0.0, image: None, pixels: false }
    }
}

/// Draws the theme's moving layer on, while the shelf is the thing on screen.
pub fn moving(
    time: Res<Time>,
    stage: Res<Stage>,
    lit: Res<Lit>,
    settings: Res<crate::settings::Settings>,
    playing: Res<crate::play::Playing>,
    cursor: Res<Cursor>,
    mut moving: ResMut<Moving>,
    mut images: ResMut<Assets<Image>>,
    mut behind: Query<(&Behind, &mut ImageNode)>,
    mut moved: Local<((usize, usize), f32)>,
    mut drawn: Local<Option<(String, (u32, u32), u32)>>,
) {
    let Some((_, mut node)) = behind.iter_mut().find(|(which, _)| matches!(which, Behind::Moving)) else { return };
    let theme = settings.theme();
    if theme.starts_with("custom-") || !themes_fx::moves(&theme) || stage.bh <= 0.0 {
        node.color = Color::NONE;
        return;
    }
    let now = time.elapsed_secs();
    let frame = moving.done.lock().ok().and_then(|done| done.try_iter().last());
    if let Some(p) = frame {
        moving.busy = false;
        // Arcade is made of pixels
        let pixels = theme == "arcade";
        // the same picture written over (one texture, reused), else a new one
        let same = moving.image.as_ref().and_then(|h| images.get(h)).is_some_and(|i| i.width() == p.width && i.height() == p.height) && moving.pixels == pixels;
        let kept = moving.image.clone().filter(|_| same);
        match kept {
            Some(h) => {
                if let Some(mut image) = images.get_mut(&h) {
                    image.data = Some(p.rgba);
                }
            }
            None => {
                let mut image = to_image(p.width, p.height, p.rgba);
                if pixels {
                    image.sampler = bevy::image::ImageSampler::nearest();
                }
                let handle = images.add(image);
                node.image = handle.clone();
                (moving.image, moving.pixels) = (Some(handle), pixels);
            }
        }
        node.color = Color::WHITE;
    }
    if moved.0 != (cursor.shelf, cursor.game) {
        *moved = ((cursor.shelf, cursor.game), now);
    }
    let sliding = !settings.theme_keeps_moving() && now - moved.1 < SLIDE;
    let size = ((stage.w * part_of(&stage)).round() as u32, (stage.h * part_of(&stage)).round() as u32);
    // Reduce motion: one frame of the theme, drawn again only when the theme, size or colour changes
    let still = (theme.clone(), size, lit.shelf.to_bits());
    let held_still = settings.reduce_motion() && moving.image.is_some() && *drawn == Some(still.clone());
    if moving.busy || playing.title.is_some() || settings.covers_shelf() || sliding || held_still || now - moving.last < 1.0 / 30.0 {
        return;
    }
    *drawn = Some(still);
    let part = part_of(&stage);
    let tick = Tick {
        theme,
        dt: (now - moving.last).min(0.1),
        hue: lit.shelf,
        size,
        scale: part,
        floor: (stage.h * EYE_Y + stage.bh / 2.0 - 10.0) / stage.h,
    };
    moving.last = now;
    moving.busy = moving.ask.send(tick).is_ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many times bigger something at `z` looks than at 0.
    fn magnified(z: f32) -> f32 {
        EYE / (EYE - z)
    }

    #[test]
    fn zoom_is_how_much_bigger_it_looks() {
        let bw = 200.0;
        let first = magnified(held_z(1.0, bw, 0.0));
        assert!((held_z(1.0, bw, 0.0) - 1.75 * bw).abs() < 1e-3);
        for zoom in [0.88, 1.5, 2.0, 3.0] {
            assert!((magnified(held_z(zoom, bw, 0.0)) / first - zoom).abs() < 1e-3, "{zoom}");
        }
        // never nearer the eye than its nearest, and what it must keep clear of it
        assert!(held_z(3.0, 600.0, 400.0) <= EYE - NEAR - 400.0);
    }

    #[test]
    fn zoom_steps_and_stays_in_its_range() {
        let mut i = Inspect::default();
        i.zoom_by(1.0);
        assert!((i.zoom_to - 1.12).abs() < 1e-5);
        i.zoom_by(40.0);
        assert_eq!(i.zoom_to, ZOOM.1);
        i.zoom_by(-40.0);
        assert_eq!(i.zoom_to, ZOOM.0);
        // a step out from its first size goes all the way out
        let mut i = Inspect::default();
        i.zoom_by(-1.0);
        assert_eq!(i.zoom_to, ZOOM.0);
    }

    #[test]
    fn it_moves_aside_only_zoomed_in() {
        let mut i = Inspect::default();
        i.pan_by(Vec2::new(0.5, 0.0));
        assert_eq!(i.pan_to, Vec2::ZERO);
        i.zoom_by(4.0);
        i.pan_by(Vec2::new(0.5, -3.0));
        assert_eq!(i.pan_to, Vec2::new(0.5, -1.0));
        // back out to its first size, it's in the middle again
        i.zoom_by(-4.0);
        assert_eq!(i.pan_to, Vec2::ZERO);
    }

    #[test]
    fn a_console_game_s_case_opens_and_its_disc_comes_out() {
        let mut i = Inspect::default();
        i.hold(0.0);
        assert_eq!(i.advance(true, 1.0), Advance::Opened);
        assert_eq!(i.step, Step::Open);
        assert_eq!(i.opened(1.0 + LID), (1.0, 0.0));
        assert_eq!(i.advance(true, 2.0), Advance::TookOut);
        assert_eq!(i.opened(2.0 + LID), (1.0, 1.0));
        // out, Enter is held to play
        assert_eq!(i.advance(true, 3.0), Advance::Out);
        assert_eq!(i.step, Step::Out);
        // back the way it came, then put down
        assert!(i.back(4.0));
        assert_eq!((i.step, i.opened(4.0 + LID)), (Step::Open, (1.0, 0.0)));
        assert!(i.back(5.0));
        assert_eq!((i.step, i.opened(5.0 + LID)), (Step::Closed, (0.0, 0.0)));
        assert!(!i.back(6.0));
        assert!(i.on);
    }

    #[test]
    fn a_pc_game_s_case_plays_at_once() {
        let mut i = Inspect::default();
        i.hold(0.0);
        assert_eq!(i.advance(false, 1.0), Advance::Play);
        assert_eq!((i.step, i.opened(2.0)), (Step::Closed, (0.0, 0.0)));
        assert!(!i.back(2.0));
    }

    #[test]
    fn the_opening_opens_takes_out_spins_up_and_asks_for_the_game() {
        let mut i = Inspect::default();
        i.start_opening(0.0, 1.0);
        assert!(i.on);
        assert_eq!(i.opening_step(0.5, 0.016, false), Cue::Nothing);
        assert_eq!(i.opening_step(0.8, 0.016, false), Cue::Open);
        i.advance(true, 0.8);
        assert_eq!(i.opening_step(1.6, 0.016, false), Cue::TakeOut);
        i.advance(true, 1.6);
        let before = i.whirl;
        i.opening_step(2.5, 0.1, false);
        assert!(i.whirl > before && i.spin.x == 0.0, "a disc spins in its own plane");
        assert_eq!(i.light(3.2), (0.0, 0.0));
        i.opening_step(3.4, 0.016, false);
        let (cover, white) = i.light(3.5);
        assert!(cover > 0.0 && white == 1.0, "the light comes up white");
        assert_eq!(i.opening_step(LIGHT_AT + LIGHT_UP + LIGHT_DOWN + 0.01, 0.016, false), Cue::Play);
        assert_eq!(i.light(LIGHT_AT + LIGHT_UP + LIGHT_DOWN + 0.1), (1.0, 0.0));
        assert_eq!(i.light(LIGHT_AT + LIGHT_UP + LIGHT_DOWN + LIGHT_HOLD + LIGHT_OFF + 0.1).0, 0.0);
        // Short: the same, faster
        let mut short = Inspect::default();
        short.start_opening(0.0, 1.6);
        assert_eq!(short.opening_step(0.5, 0.016, true), Cue::Open);
    }

    #[test]
    fn a_turned_disc_stays_in_front_of_the_case() {
        let disc = OpenMedia { holder: Entity::PLACEHOLDER, across: 0.5, cart: false, half_tall: 0.5, thick: DISC_OFF + DISC_THICK };
        let (scale, ahead, front) = (0.8, 0.4, 0.1);
        // facing the eye it's well clear already
        assert_eq!(forward_to_clear(&disc, Quat::IDENTITY, scale, ahead, front), 0.0);
        // edge on, its far edge is a radius behind its middle: it comes forward by what that leaves short
        let side = Quat::from_rotation_y(PI / 2.0);
        let forward = forward_to_clear(&disc, side, scale, ahead, front);
        assert!((forward - (front - ahead + scale * 0.5)).abs() < 1e-5, "{forward}");
        // and at any turn its far edge ends up in front
        for (yaw, pitch) in [(30.0f32, 0.0f32), (90.0, 40.0), (180.0, -85.0), (250.0, 60.0)] {
            let q = Quat::from_rotation_y(yaw.to_radians()) * Quat::from_rotation_x(pitch.to_radians());
            let z = ahead + forward_to_clear(&disc, q, scale, ahead, front);
            for i in 0..64 {
                let a = i as f32 / 64.0 * 2.0 * PI;
                for depth in [0.0, disc.thick] {
                    let p = q * (Vec3::new(a.cos() * 0.5, a.sin() * 0.5, depth) * scale);
                    assert!(z + p.z >= front - 1e-4, "yaw {yaw} pitch {pitch}: {}", z + p.z);
                }
            }
        }
    }

    #[test]
    fn a_disc_s_underside_has_its_hole_its_data_and_its_clear_rim() {
        let p = disc_back_picture(200, "ps2");
        let alpha = |x: u32, y: u32| p.rgba[((y * 200 + x) * 4 + 3) as usize];
        // the hole, the data side, the clear rim, and outside the disc
        assert_eq!(alpha(100, 100), 0);
        assert_eq!(alpha(100 + 60, 100), 255);
        assert!((1..255).contains(&alpha(100 + 99, 100)));
        assert_eq!(alpha(0, 0), 0);
    }

    #[test]
    fn put_down_it_shuts() {
        let mut i = Inspect::default();
        i.hold(0.0);
        i.advance(true, 1.0);
        i.advance(true, 2.0);
        i.put_down(3.0);
        assert!(!i.on);
        assert_eq!((i.step, i.opened(3.0 + LID)), (Step::Closed, (0.0, 0.0)));
    }
}
