//! The look every screen shares: its inks, its one accent and the glass its panels are made of.

use std::sync::atomic::{AtomicU32, Ordering};

use bevy::prelude::*;

/// text
pub const INK: Color = Color::srgb(0.953, 0.961, 0.984);
/// text a step quieter: a row's label that isn't chosen
pub const INK2: Color = Color::srgb(0.835, 0.851, 0.902);
/// what's said about the text: values, leads, what a key does
pub const DIM: Color = Color::srgb(0.643, 0.671, 0.749);
/// the faintest text still read: headings over a group, the version
pub const FAINT: Color = Color::srgb(0.486, 0.514, 0.6);
/// a hairline between things
pub const LINE: Color = Color::srgba(1.0, 1.0, 1.0, 0.07);
/// the accent unless another is chosen (Settings → Look → Accent colour): the rust of the name, #ef6d41
pub const RUST: u32 = 0xef6d41;
static ACCENT_RGB: AtomicU32 = AtomicU32::new(RUST);
/// one more each time the accent changes: what's drawn once in it (the icons, the key hints) is drawn again
static ACCENT_GEN: AtomicU32 = AtomicU32::new(0);

/// The one accent: what's chosen, what's on.
pub fn accent() -> Color {
    let rgb = ACCENT_RGB.load(Ordering::Relaxed);
    Color::srgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// The accent lighter, for text on the dark.
pub fn accent_soft() -> Color {
    let c = accent().to_srgba();
    let up = |v: f32| v + (1.0 - v) * 0.38;
    Color::srgb(up(c.red), up(c.green), up(c.blue))
}

/// Makes `rgb` (0xrrggbb) the accent; true when that's a change.
pub fn set_accent(rgb: u32) -> bool {
    let changed = ACCENT_RGB.swap(rgb & 0xff_ffff, Ordering::Relaxed) != rgb & 0xff_ffff;
    if changed {
        ACCENT_GEN.fetch_add(1, Ordering::Relaxed);
    }
    changed
}

/// How many times the accent has changed.
pub fn accent_gen() -> u32 {
    ACCENT_GEN.load(Ordering::Relaxed)
}

/// The icons drawn again once the accent changes.
pub fn follow_accent(mut images: ResMut<Assets<Image>>, mut seen: Local<u32>) {
    let now = accent_gen();
    if *seen != now {
        *seen = now;
        crate::icons::redraw_all(&mut images);
    }
}

/// The accent as `#rrggbb`.
pub fn accent_hex() -> String {
    format!("#{:06x}", ACCENT_RGB.load(Ordering::Relaxed))
}

/// A colour written `#rrggbb` (or `rrggbb`, any case), as 0xrrggbb.
pub fn parse_hex(text: &str) -> Option<u32> {
    let t = text.trim().trim_start_matches('#');
    (t.len() == 6 && t.chars().all(|c| c.is_ascii_hexdigit())).then(|| u32::from_str_radix(t, 16).ok()).flatten()
}

/// a pane of dark glass over a picture
pub const GLASS: Color = Color::srgba(0.031, 0.024, 0.055, 0.72);
/// the glass's edge
pub const GLASS_EDGE: Color = Color::srgba(1.0, 1.0, 1.0, 0.10);
// (the UI blends in linear light: a white wash shows about four times as strong as its alpha says)
/// a tile at rest on the glass
pub const TILE: Color = Color::srgba(1.0, 1.0, 1.0, 0.012);
/// a chosen tile, under its ring of the accent
pub const TILE_LIT: Color = Color::srgba(1.0, 1.0, 1.0, 0.06);
/// dark text on a light or warm fill
pub const ON_PAPER: Color = Color::srgb(0.063, 0.071, 0.102);

/// The shadow that lifts a chosen tile off the glass.
pub fn lift() -> BoxShadow {
    BoxShadow(vec![ShadowStyle { color: Color::srgba(0.0, 0.0, 0.0, 0.45), x_offset: Val::Px(0.0), y_offset: Val::Px(10.0), spread_radius: Val::Px(-8.0), blur_radius: Val::Px(26.0) }])
}

/// 0xrrggbb as hue (0 to 360), saturation and brightness (0 to 1).
pub fn hsv_of(rgb: u32) -> (f32, f32, f32) {
    let [r, g, b] = [(rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff].map(|c| c as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if max == 0.0 { 0.0 } else { d / max }, max)
}

/// Hue (0 to 360), saturation and brightness (0 to 1) as 0xrrggbb.
pub fn rgb_of(h: f32, s: f32, v: f32) -> u32 {
    let (h, s, v) = (h.rem_euclid(360.0), s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let byte = |n: f32| ((n + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    (byte(r) << 16) | (byte(g) << 8) | byte(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_go_to_hue_saturation_brightness_and_back() {
        for rgb in [RUST, 0x22c3e6, 0xff0000, 0x00ff00, 0x0000ff, 0xffffff, 0x000000, 0x808080, 0x8b5cf6] {
            let (h, s, v) = hsv_of(rgb);
            assert_eq!(rgb_of(h, s, v), rgb, "#{rgb:06x}");
        }
        assert_eq!(hsv_of(0x00ffff), (180.0, 1.0, 1.0));
    }

    #[test]
    fn a_colour_code_reads_with_or_without_its_hash() {
        assert_eq!(parse_hex("#22C3E6"), Some(0x22c3e6));
        assert_eq!(parse_hex(" 22c3e6 "), Some(0x22c3e6));
        assert_eq!(parse_hex("#22c3e"), None);
        assert_eq!(parse_hex("cyan!!"), None);
    }
}
