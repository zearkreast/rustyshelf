//! What the app holds in memory, for finding what makes it big: with `RUSTYSHELF_MEMORY=1` every 10 seconds the
//! heap Rust has asked for, the pictures (their bytes kept in RAM and the ones on the graphics card), the text's glyph
//! atlases, the meshes and the sounds are logged, with the largest pictures. Off, the heap count costs an atomic add
//! per allocation and nothing else runs.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::text::FontAtlasSet;

/// The system allocator, counting the bytes it has handed out and not had back.
pub struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            LIVE.fetch_add(new_size, Ordering::Relaxed);
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        }
        p
    }
}

pub fn plugin(app: &mut App) {
    if std::env::var_os("RUSTYSHELF_MEMORY").is_some_and(|v| !v.is_empty() && v != "0") {
        app.add_systems(Last, report);
    }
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
    images: Res<Assets<Image>>,
    meshes: Res<Assets<Mesh>>,
    materials: Res<Assets<StandardMaterial>>,
    audio: Res<Assets<AudioSource>>,
    atlases: Option<Res<FontAtlasSet>>,
    entities: Query<Entity>,
) {
    let now = time.elapsed_secs();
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
        "memory: heap {:.0} MB | {n} pictures, {:.0} MB in RAM, {:.0} MB on the card | glyph atlases: {keys} fonts and sizes, {pages} pages, {:.0} MB | {} meshes, {verts} vertices and {:.1} MB kept in RAM | {} materials | {} sounds, {:.1} MB | {} entities",
        LIVE.load(Ordering::Relaxed) as f64 / MB,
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
    for (what, count, bytes) in sizes.iter().take(12) {
        info!("memory:   {count} x {what}: {:.1} MB", *bytes as f64 / MB);
    }
}
