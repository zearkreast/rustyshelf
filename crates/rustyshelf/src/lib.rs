//! RustyShelf, the native app: the games of every console from the Electron app's settings, on a 3D shelf.
// Bevy systems take their data as arguments, and queries are types
#![allow(clippy::too_many_arguments, clippy::type_complexity)]
// (the desktop's launching, emulator setup and boot slide aren't used on Android yet)
#![cfg_attr(target_os = "android", allow(dead_code, unused_variables, unused_mut))]

#[cfg(target_os = "android")]
mod android_pad;
#[cfg(target_os = "android")]
mod android_saf;
mod appicon;
mod background;
mod bindings;
mod boot;
mod card;
mod coverpick;
mod cheevos;
mod deck;
mod dialog;
mod frames;
mod motion;
mod home;
mod hud;
mod icons;
mod idle;
mod loading;
mod memstat;
mod music;
mod osk;
mod padwatch;
mod place;
mod phone;
mod play;
mod reader;
mod romm;
mod rumble;
mod settings;
mod shelf;
mod sound;
mod style;
mod touch;
mod threads;
mod tour;
mod whatsnew;
mod wiimote;

#[global_allocator]
static ALLOC: memstat::Counting = memstat::Counting;

use bevy::prelude::*;
use bevy::window::{MonitorSelection, WindowMode};
use rustyshelf_core::config::Config;
use rustyshelf_core::paths;

/// Fullscreen unless `--windowed` or Settings → Display says otherwise, as in the Electron app.
fn window_mode() -> WindowMode {
    if std::env::args().any(|a| a == "--windowed") {
        return WindowMode::Windowed;
    }
    let cfg = Config::load(&paths::data_dir(&paths::app_root())).unwrap_or_default();
    let full = cfg.raw().get("ui").and_then(|u| u.get("startFullscreen")).and_then(|v| v.as_bool()).unwrap_or(true);
    if full {
        WindowMode::BorderlessFullscreen(MonitorSelection::Current)
    } else {
        WindowMode::Windowed
    }
}

/// The app on Android: GameActivity loads librustyshelf.so and calls this.
#[cfg(target_os = "android")]
#[bevy::prelude::bevy_main]
fn main() {
    // the app's own storage holds data/ (settings, art, history); HTTPS trusts the system's certificates
    if let Some(dir) = bevy::android::ANDROID_APP.get().and_then(|a| a.internal_data_path()) {
        // SAFETY: set before any other thread is started
        unsafe { std::env::set_var("RUSTYSHELF_ROOT", dir) };
    }
    if std::env::var_os("SSL_CERT_DIR").is_none() {
        unsafe { std::env::set_var("SSL_CERT_DIR", "/system/etc/security/cacerts") };
    }
    rustyshelf_core::android::set_lister(android_saf::list);
    run();
}

/// Android's controller and Back key in Bevy's input, and its games started in emulator apps (nothing elsewhere).
fn android_input(app: &mut App) {
    #[cfg(target_os = "android")]
    app.add_systems(PreUpdate, (android_pad::feed.before(bevy::input::InputSystems), android_pad::back_is_esc.after(bevy::input::InputSystems)));
    #[cfg(target_os = "android")]
    app.add_systems(Update, android_saf::poll);
    #[cfg(not(target_os = "android"))]
    let _ = app;
}

/// The settings written in the background are on disk before the app ends or Android sets it aside.
fn settings_on_disk(mut exit: MessageReader<AppExit>, mut life: MessageReader<bevy::window::AppLifecycle>) {
    let ending = exit.read().count() > 0;
    let leaving = life.read().any(|l| matches!(l, bevy::window::AppLifecycle::WillSuspend));
    if ending || leaving {
        rustyshelf_core::settings::flush();
    }
}

/// The renderer on one graphics API rather than every one there is. Bevy opens Vulkan, DX12 and OpenGL together to
/// choose among them, which on a laptop with two GPUs loads four drivers that stay in memory for nothing. On Windows
/// it's Vulkan when the system has it, else DX12; WGPU_BACKEND still picks another. The allocator takes smaller
/// blocks, so less memory is set aside that isn't used.
fn gpu_settings() -> bevy::render::settings::WgpuSettings {
    use bevy::render::settings::{Backends, MemoryHints, WgpuSettings};
    let mut s = WgpuSettings { memory_hints: MemoryHints::MemoryUsage, ..default() };
    if cfg!(windows) && Backends::from_env().is_none() {
        let system = std::env::var_os("SystemRoot").map_or_else(|| std::path::PathBuf::from(r"C:\Windows"), std::path::PathBuf::from);
        s.backends = Some(if system.join("System32").join("vulkan-1.dll").is_file() { Backends::VULKAN } else { Backends::DX12 });
    }
    s
}

pub fn run() {
    memstat::mark_start();
    paths::quiet_drive_errors();
    // before anything reads the settings: a waiting change put in, a new version's safety copy
    rustyshelf_core::keepsetup::at_start(&paths::app_root(), rustyshelf_core::VERSION, &paths::env_var);
    std::thread::spawn(|| rustyshelf_core::emucfg::init(&paths::env_var));
    App::new()
        .add_plugins({
            let plugins = DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "RustyShelf".into(),
                        mode: window_mode(),
                        resolution: (1280, 720).into(),
                        ..default()
                    }),
                    ..default()
                })
                .set(bevy::render::RenderPlugin { render_creation: bevy::render::settings::RenderCreation::Automatic(Box::new(gpu_settings())), ..default() });
            // (the memory report wants the render world's allocations in a part of the frame of their own)
            if memstat::wanted() { plugins.disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>() } else { plugins }
        })
        .insert_resource(loading::start_library())
        .init_resource::<loading::Refresh>()
        .init_resource::<loading::Base>()
        .init_resource::<loading::Reshow>()
        .init_resource::<loading::Reshower>()
        .insert_resource(loading::ArtLoader::start())
        .init_resource::<shelf::Cursor>()
        .init_resource::<shelf::Covers>()
        .init_resource::<shelf::ChosenSwatch>()
        .init_resource::<shelf::Stage>()
        .init_resource::<shelf::Lit>()
        .init_resource::<shelf::Backdrop>()
        .init_resource::<shelf::Moving>()
        .init_resource::<shelf::Customs>()
        .init_resource::<shelf::Inspect>()
        .init_resource::<play::Playing>()
        .init_resource::<play::Plays>()
        .init_resource::<play::Surprise>()
        .init_resource::<play::Discord>()
        .init_resource::<sound::Sounds>()
        .init_resource::<play::Repeat>()
        .init_resource::<hud::Toast>()
        .init_resource::<boot::Slide>()
        .init_resource::<cheevos::Cheevos>()
        .init_resource::<hud::Prompts>()
        .init_resource::<hud::Wordmarks>()
        .init_resource::<settings::Settings>()
        .init_resource::<home::Home>()
        .init_resource::<reader::Reader>()
        .init_resource::<idle::Idle>()
        .init_resource::<romm::Sync>()
        .init_resource::<wiimote::Remote>()
        .init_resource::<card::Card>()
        .init_resource::<deck::DeckHint>()
        .init_resource::<whatsnew::WhatsNew>()
        .init_resource::<tour::Tour>()
        .init_resource::<tour::TourRects>()
        .init_resource::<rumble::Rumble>()
        .init_resource::<coverpick::CoverPick>()
        .init_resource::<coverpick::BoxMaker>()
        .add_plugins((music::plugin, frames::plugin, memstat::plugin))
        .add_systems(Last, settings_on_disk)
        .add_systems(Startup, (icons::draw_all, shelf::setup, hud::setup, boot::setup, home::setup, reader::setup, phone::setup, idle::setup, card::setup, tour::setup, wiimote::setup, deck::log_start).chain())
        .init_resource::<background::Background>()
        .add_systems(Update, (appicon::set, background::run, rumble::send, place::keep, settings::apply_scale, style::follow_accent))
        .add_systems(PostUpdate, (settings::motion::measure, (settings::panels::measure, settings::panels::tint).chain(), coverpick::scroll, tour::measure.after(bevy::transform::TransformSystems::Propagate)).after(bevy::ui::UiSystems::Layout))
        .add_systems(PreUpdate, phone::keys.before(bevy::input::InputSystems))
        .add_plugins(android_input)
        .add_systems(PreUpdate, touch::run.after(bevy::input::InputSystems))
        .add_systems(
            Update,
            (
                (loading::poll_library, loading::take_reshown).chain(),
                (loading::recheck_folders, loading::reread, loading::owned_watch, coverpick::make_boxes),
                (romm::run, wiimote::run, wiimote::pointer),
                play::watch_game,
                phone::run,
                idle::run,
                home::run,
                (card::run, coverpick::run, coverpick::animate, play::pick_build, whatsnew::run, deck::run, tour::run).chain(),
                reader::run,
                (shelf::inspect, shelf::opening_light).chain(),
                settings::input,
                play::navigate,
                sound::run,
                music::run,
                (shelf::measure, shelf::aside).chain(),
                shelf::build_shelf,
                (shelf::apply_covers, shelf::reveal).chain(),
                (shelf::arrange, shelf::open_case).chain(),
                (shelf::customs, shelf::backdrop, shelf::moving).chain(),
                (cheevos::run, hud::update, hud::top, hud::hints, settings::draw, settings::motion::animate, settings::motion::fade, settings::panels::rebuild, settings::panels::draw, settings::panels::chip_places, boot::run, home::draw).chain(),
            )
                .chain(),
        )
        .run();
}
