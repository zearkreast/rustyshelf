//! What the app holds in memory, for finding what makes it big: with `RUSTYSHELF_MEMORY=1` every 10 seconds the
//! heap Rust has asked for, the pictures (their bytes kept in RAM and the ones on the graphics card), the text's glyph
//! atlases, the meshes and the sounds are logged, with the largest pictures. Off, the heap count costs an atomic add
//! per allocation and nothing else runs.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::{ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::text::FontAtlasSet;
use bevy::ui::UiSystems;

/// The system allocator, counting the bytes it has handed out and not had back.
pub struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
/// the same for allocations under 1 MB: a moving theme's frames (a few MB each, freed a frame later) drown the rest
static SMALL: AtomicUsize = AtomicUsize::new(0);
const LARGE: usize = 1 << 20;

/// live allocations by size: 8-byte steps up to 1 KB, then powers of two
static BY_SIZE: [std::sync::atomic::AtomicI64; 192] = [const { std::sync::atomic::AtomicI64::new(0) }; 192];

fn bucket(size: usize) -> usize {
    if size <= 1024 { size.div_ceil(8) } else { 129 + (usize::BITS - 1 - size.leading_zeros()) as usize }.min(191)
}

fn bucket_name(i: usize) -> String {
    if i <= 128 { format!("{}-{} B", (i * 8).saturating_sub(7), i * 8) } else { format!("{}-{} KB", (1usize << (i - 129)) / 1024, (1usize << (i - 128)) / 1024) }
}

fn took(size: usize) {
    BY_SIZE[bucket(size)].fetch_add(1, Ordering::Relaxed);
    LIVE.fetch_add(size, Ordering::Relaxed);
    if size < LARGE {
        SMALL.fetch_add(size, Ordering::Relaxed);
    }
}

fn gave(size: usize) {
    BY_SIZE[bucket(size)].fetch_sub(1, Ordering::Relaxed);
    LIVE.fetch_sub(size, Ordering::Relaxed);
    if size < LARGE {
        SMALL.fetch_sub(size, Ordering::Relaxed);
    }
}

// Where the live allocations of the sizes being watched were made: which thread, in which part of the frame. A table
// of fixed size (nothing in it allocates), filled only while the report is on.
const WATCH: std::ops::Range<usize> = (128 << 10)..(256 << 10);
const SLOTS: usize = 1 << 14;
static TRACKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PART: AtomicUsize = AtomicUsize::new(0);
static PTRS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
/// part | thread << 8 | size << 20
static INFO: [std::sync::atomic::AtomicU64; SLOTS] = [const { std::sync::atomic::AtomicU64::new(0) }; SLOTS];
static NEXT_THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
static NAMES: std::sync::Mutex<[[u8; 40]; 256]> = std::sync::Mutex::new([[0; 40]; 256]);
const GONE: usize = 1;

thread_local! {
    static THREAD: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn thread_id() -> u32 {
    THREAD
        .try_with(|t| {
            if t.get() == 0 {
                let id = NEXT_THREAD.fetch_add(1, Ordering::Relaxed).min(255);
                t.set(id);
                let current = std::thread::current();
                let name = current.name().unwrap_or("(unnamed)").as_bytes();
                if let Ok(mut names) = NAMES.lock() {
                    let n = name.len().min(40);
                    names[id as usize][..n].copy_from_slice(&name[..n]);
                }
            }
            t.get()
        })
        .unwrap_or(0)
}

fn watch(p: *mut u8, size: usize) {
    if !TRACKING.load(Ordering::Relaxed) || !WATCH.contains(&size) || INSIDE.try_with(|i| i.replace(true)).unwrap_or(true) {
        return;
    }
    let info = PART.load(Ordering::Relaxed) as u64 | (u64::from(thread_id()) << 8) | ((size as u64) << 20);
    let start = (p as usize >> 4) % SLOTS;
    for k in 0..SLOTS {
        let i = (start + k) % SLOTS;
        let was = PTRS[i].load(Ordering::Relaxed);
        if (was == 0 || was == GONE) && PTRS[i].compare_exchange(was, p as usize, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
            INFO[i].store(info, Ordering::Relaxed);
            break;
        }
    }
    let _ = INSIDE.try_with(|i| i.set(false));
}

fn unwatch(p: *mut u8, size: usize) {
    if !TRACKING.load(Ordering::Relaxed) || !WATCH.contains(&size) {
        return;
    }
    let start = (p as usize >> 4) % SLOTS;
    for k in 0..SLOTS {
        let i = (start + k) % SLOTS;
        let was = PTRS[i].load(Ordering::Relaxed);
        if was == p as usize {
            PTRS[i].store(GONE, Ordering::Relaxed);
            return;
        }
        if was == 0 {
            return;
        }
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            took(layout.size());
            watch(p, layout.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            took(layout.size());
            watch(p, layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unwatch(ptr, layout.size());
        unsafe { System.dealloc(ptr, layout) };
        gave(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        unwatch(ptr, layout.size());
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if p.is_null() {
            watch(ptr, layout.size());
        } else {
            took(new_size);
            gave(layout.size());
            watch(p, new_size);
        }
        p
    }
}

static AT_START: AtomicUsize = AtomicUsize::new(0);

/// Notes the heap as the app starts, before Bevy.
pub fn mark_start() {
    AT_START.store(LIVE.load(Ordering::Relaxed), Ordering::Relaxed);
}

/// The report is asked for.
pub fn wanted() -> bool {
    std::env::var_os("RUSTYSHELF_MEMORY").is_some_and(|v| !v.is_empty() && v != "0")
}

pub fn plugin(app: &mut App) {
    if wanted() {
        TRACKING.store(true, Ordering::Relaxed);
        use crate::{appicon, background, card, cheevos, coverpick, home, idle, loading, music, phone, place, play, reader, romm, rumble, settings, shelf, sound, style, tour, wiimote};
        app.add_systems(Last, report.after(probe::<23>))
            .add_systems(First, probe::<0>)
            .add_systems(PreUpdate, probe::<1>)
            .add_systems(
                Update,
                (
                    probe::<2>.after(appicon::set).after(background::run).after(rumble::send).after(place::keep).after(settings::apply_scale).after(style::follow_accent).before(loading::poll_library),
                    probe::<3>.after(loading::take_reshown).before(loading::recheck_folders).before(loading::reread).before(loading::owned_watch).before(coverpick::make_boxes),
                    probe::<4>.after(loading::recheck_folders).after(loading::reread).after(loading::owned_watch).after(coverpick::make_boxes).before(romm::run),
                    probe::<5>.after(romm::run).after(wiimote::run).after(wiimote::pointer).before(play::watch_game),
                    probe::<6>.after(play::watch_game).before(phone::run),
                    probe::<7>.after(phone::run).before(idle::run),
                    probe::<8>.after(idle::run).before(home::run),
                    probe::<9>.after(home::run).before(card::run),
                    probe::<10>.after(tour::run).before(reader::run),
                    probe::<11>.after(reader::run).before(shelf::inspect),
                ),
            )
            .add_systems(
                Update,
                (
                    probe::<12>.after(shelf::opening_light).before(settings::input),
                    probe::<13>.after(settings::input).before(play::navigate),
                    probe::<14>.after(play::navigate).before(sound::run),
                    probe::<15>.after(sound::run).before(music::run),
                    probe::<16>.after(music::run).before(shelf::measure),
                    probe::<17>.after(shelf::aside).before(shelf::build_shelf),
                    probe::<18>.after(shelf::build_shelf).before(shelf::apply_covers),
                    probe::<19>.after(shelf::reveal).before(shelf::arrange),
                    probe::<20>.after(shelf::open_case).before(shelf::customs),
                    probe::<21>.after(shelf::moving).before(cheevos::run),
                    probe::<22>.after(home::draw),
                ),
            )
            .add_systems(Last, probe::<23>.after(crate::settings_on_disk))
            .add_systems(
                PostUpdate,
                (
                    probe::<24>.before(UiSystems::Prepare),
                    probe::<25>.after(UiSystems::Prepare).before(UiSystems::Propagate),
                    probe::<26>.after(UiSystems::Propagate).before(UiSystems::Content),
                    probe::<27>.after(UiSystems::Content).before(UiSystems::Layout),
                    probe::<28>.after(UiSystems::Layout).before(UiSystems::PostLayout),
                    probe::<29>.after(UiSystems::PostLayout).before(UiSystems::Stack),
                    probe::<30>.after(UiSystems::Stack),
                ),
            );
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(ExtractSchedule, probe::<31>).add_systems(
                Render,
                (
                    probe::<32>.before(RenderSystems::PrepareAssets),
                    probe::<33>.after(RenderSystems::PrepareAssets).before(RenderSystems::Queue),
                    probe::<34>.after(RenderSystems::Queue).before(RenderSystems::Prepare),
                    probe::<35>.after(RenderSystems::Prepare).before(RenderSystems::Render),
                    probe::<36>.after(RenderSystems::Render).before(RenderSystems::Cleanup),
                    probe::<37>.after(RenderSystems::Cleanup),
                ),
            );
        }
    }
}

/// what ran between a probe and the one before it, by the later probe's number; they run 0 to 22, 24 to 30, 23, 31
/// to 37
const PARTS: [&str; 38] = [
    "after the render world's cleanup, to First (presenting, window events)",
    "First",
    "PreUpdate; appicon, background, rumble, place, apply_scale, follow_accent",
    "loading poll_library, take_reshown",
    "loading recheck_folders, reread, owned_watch; coverpick make_boxes",
    "romm, wiimote",
    "play watch_game",
    "phone",
    "idle",
    "home run",
    "card, coverpick, pick_build, whatsnew, deck, tour",
    "reader",
    "shelf inspect, opening_light",
    "settings input",
    "play navigate",
    "sound",
    "music",
    "shelf measure, aside",
    "shelf build_shelf",
    "shelf apply_covers, reveal",
    "shelf arrange, open_case",
    "shelf customs, backdrop, moving",
    "cheevos, hud, settings draw and motion, panels, boot, home draw",
    "PostUpdate after the UI's Stack, and Last",
    "the rest of Update, PostUpdate before the UI",
    "UI Prepare",
    "UI Propagate",
    "UI Content (text)",
    "UI Layout",
    "UI PostLayout (and the app's measures)",
    "UI Stack",
    "Last to the extract (extract schedule)",
    "extract to PrepareAssets (extract commands)",
    "PrepareAssets (uploads)",
    "Queue, PhaseSort",
    "Prepare (buffers, bind groups)",
    "Render (the render graph)",
    "Cleanup",
];

static AT: AtomicUsize = AtomicUsize::new(0);
static GREW: [std::sync::atomic::AtomicI64; 38] = [const { std::sync::atomic::AtomicI64::new(0) }; 38];
/// the same since the start, never set back: a part that keeps what it takes stands out here
static ALL: [std::sync::atomic::AtomicI64; 38] = [const { std::sync::atomic::AtomicI64::new(0) }; 38];

/// Adds the heap's growth since the probe before to part N. Other threads allocate meanwhile too, so a part's
/// figure is only telling when it stands out over many frames.
fn probe<const N: usize>() {
    PART.store(N, Ordering::Relaxed);
    let now = SMALL.load(Ordering::Relaxed);
    let before = AT.swap(now, Ordering::Relaxed);
    GREW[N].fetch_add(now as i64 - before as i64, Ordering::Relaxed);
    ALL[N].fetch_add(now as i64 - before as i64, Ordering::Relaxed);
}

const MB: f64 = 1024.0 * 1024.0;

/// A picture's bytes on the graphics card: every mip level and layer.
fn gpu_bytes(img: &Image) -> u64 {
    let d = &img.texture_descriptor;
    let (bw, bh) = d.format.block_dimensions();
    let block = u64::from(d.format.block_copy_size(None).unwrap_or(4));
    let (mut w, mut h) = (d.size.width.max(1), d.size.height.max(1));
    let mut total = 0;
    for _ in 0..d.mip_level_count.max(1) {
        total += u64::from(w.div_ceil(bw)) * u64::from(h.div_ceil(bh)) * block;
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
    }
    total * u64::from(d.size.depth_or_array_layers.max(1)) * u64::from(d.sample_count.max(1))
}

#[allow(clippy::too_many_arguments)]
fn report(
    time: Res<Time<Real>>,
    mut last: Local<f32>,
    mut counted: Local<Vec<i64>>,
    images: Res<Assets<Image>>,
    meshes: Res<Assets<Mesh>>,
    materials: Res<Assets<StandardMaterial>>,
    audio: Res<Assets<AudioSource>>,
    atlases: Option<Res<FontAtlasSet>>,
    entities: Query<Entity>,
) {
    let now = time.elapsed_secs();
    // the first 20 seconds second by second, to see what the start fills the heap with
    if now < 20.0 && now - *last >= 1.0 {
        *last = now;
        info!("memory: at {now:.0} s: heap {:.1} MB (under 1 MB each: {:.1} MB; before Bevy: {:.1} MB) | {} pictures | {} entities", LIVE.load(Ordering::Relaxed) as f64 / MB, SMALL.load(Ordering::Relaxed) as f64 / MB, AT_START.load(Ordering::Relaxed) as f64 / MB, images.len(), entities.iter().count());
        return;
    }
    if now - *last < 10.0 {
        return;
    }
    *last = now;
    let (mut cpu, mut gpu, mut n) = (0u64, 0u64, 0usize);
    let mut big: Vec<(u64, String)> = Vec::new();
    for (_, img) in images.iter() {
        n += 1;
        let c = img.data.as_ref().map_or(0, |d| d.len() as u64);
        let g = if img.asset_usage.contains(RenderAssetUsages::RENDER_WORLD) { gpu_bytes(img) } else { 0 };
        cpu += c;
        gpu += g;
        let s = img.texture_descriptor.size;
        big.push((c + g, format!("{}x{} {:?}{}", s.width, s.height, img.texture_descriptor.format, if c > 0 { " +RAM" } else { "" })));
    }
    big.sort_by(|a, b| b.0.cmp(&a.0));
    // the same size of picture, counted together: a few hundred covers are one line
    let mut sizes: Vec<(String, usize, u64)> = Vec::new();
    for (b, what) in &big {
        match sizes.iter_mut().find(|s| s.0 == *what) {
            Some(s) => {
                s.1 += 1;
                s.2 += b;
            }
            None => sizes.push((what.clone(), 1, *b)),
        }
    }
    sizes.sort_by(|a, b| b.2.cmp(&a.2));
    let (mut verts, mut kept) = (0usize, 0u64);
    // (a mesh only on the card can't be asked its vertices)
    for (_, m) in meshes.iter().filter(|(_, m)| m.asset_usage.contains(RenderAssetUsages::MAIN_WORLD)) {
        verts += m.count_vertices();
        kept += m.count_vertices() as u64 * m.get_vertex_size();
    }
    let sound: usize = audio.iter().map(|(_, a)| a.bytes.len()).sum();
    let (keys, pages, atlas_bytes) = atlases.as_ref().map_or((0, 0, 0), |a| (a.len(), a.values().map(Vec::len).sum::<usize>(), a.total_bytes(&images)));
    info!(
        "memory: heap {:.0} MB ({:.0} MB under 1 MB each) | {n} pictures, {:.0} MB in RAM, {:.0} MB on the card | glyph atlases: {keys} fonts and sizes, {pages} pages, {:.0} MB | {} meshes, {verts} vertices and {:.1} MB kept in RAM | {} materials | {} sounds, {:.1} MB | {} entities",
        LIVE.load(Ordering::Relaxed) as f64 / MB,
        SMALL.load(Ordering::Relaxed) as f64 / MB,
        cpu as f64 / MB,
        gpu as f64 / MB,
        atlas_bytes as f64 / MB,
        meshes.len(),
        kept as f64 / MB,
        materials.len(),
        audio.len(),
        sound as f64 / MB,
        entities.iter().count(),
    );
    let mut parts: Vec<(i64, &str)> = GREW.iter().zip(PARTS).map(|(g, p)| (g.swap(0, Ordering::Relaxed), p)).collect();
    parts.sort_by(|a, b| b.0.cmp(&a.0));
    for (grew, part) in parts.iter().filter(|p| p.0.abs() >= 64 * 1024) {
        info!("memory:   heap {:+.2} MB in the last 10 s: {part}", *grew as f64 / MB);
    }
    let mut kept: Vec<(i64, &str)> = ALL.iter().zip(PARTS).map(|(g, p)| (g.load(Ordering::Relaxed), p)).collect();
    kept.sort_by(|a, b| b.0.cmp(&a.0));
    let kept: Vec<String> = kept.iter().filter(|p| p.0.abs() >= 256 * 1024).map(|(g, p)| format!("{:+.1} {p}", *g as f64 / MB)).collect();
    info!("memory:   since the start (MB): {}", kept.join(" | "));
    // the sizes whose live allocations grew most since the last report: a leak's size gives away what it is
    let counts: Vec<i64> = BY_SIZE.iter().map(|c| c.load(Ordering::Relaxed)).collect();
    if counted.len() == counts.len() {
        let mut grew: Vec<(usize, i64)> = counts.iter().zip(counted.iter()).enumerate().map(|(i, (n, was))| (i, n - was)).filter(|g| g.1 > 0).collect();
        grew.sort_by_key(|g| -g.1 * if g.0 <= 128 { g.0 as i64 * 8 } else { 1 << (g.0 - 129) });
        let grew: Vec<String> = grew.iter().take(10).map(|(i, n)| format!("{n} more of {}", bucket_name(*i))).collect();
        info!("memory:   live allocations that grew in the last 10 s: {}", grew.join(" | "));
    }
    *counted = counts;
    // the watched sizes' live allocations by where they were made
    let mut wheres: Vec<((u64, u64), usize, u64)> = Vec::new();
    for i in 0..SLOTS {
        let p = PTRS[i].load(Ordering::Relaxed);
        if p > GONE {
            let info = INFO[i].load(Ordering::Relaxed);
            let key = (info & 0xff, (info >> 8) & 0xfff);
            match wheres.iter_mut().find(|w| w.0 == key) {
                Some(w) => {
                    w.1 += 1;
                    w.2 += info >> 20;
                }
                None => wheres.push((key, 1, info >> 20)),
            }
        }
    }
    wheres.sort_by(|a, b| b.1.cmp(&a.1));
    let names = NAMES.lock().map(|n| *n).unwrap_or([[0; 40]; 256]);
    for ((part, thread), n, bytes) in wheres.iter().take(8) {
        let name = String::from_utf8_lossy(&names[(*thread as usize).min(255)]).trim_end_matches(char::from(0)).to_string();
        info!("memory:   {n} live of 128-256 KB ({:.1} MB, {} B each on average) made on thread {thread} \"{name}\" during {}", *bytes as f64 / MB, bytes / *n as u64, PARTS[(*part as usize).min(PARTS.len() - 1)]);
    }
    for (what, count, bytes) in sizes.iter().take(12) {
        info!("memory:   {count} x {what}: {:.1} MB", *bytes as f64 / MB);
    }
}
