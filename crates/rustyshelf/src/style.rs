//! The look every screen shares: its inks, its one accent and the glass its panels are made of.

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
/// the one accent, the rust of the name: what's chosen, what's on
pub const ACCENT: Color = Color::srgb(0.937, 0.427, 0.255);
/// the accent lighter, for text on the dark
pub const ACCENT_SOFT: Color = Color::srgb(0.969, 0.643, 0.525);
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
