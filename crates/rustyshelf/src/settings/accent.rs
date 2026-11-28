//! Settings → Look → Accent colour: the colour of what's chosen and what's on, everywhere in RustyShelf. A grid of
//! presets, the colour's code typed, and its hue, saturation and brightness stepped.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::style::{hsv_of, parse_hex, rgb_of, RUST};

/// The presets, two rows of eight under each other, the rust of the name first.
const PRESETS: [[(&str, u32); 8]; 2] = [
    [("Rust", RUST), ("Red", 0xe5484d), ("Coral", 0xff7a59), ("Amber", 0xf5a524), ("Yellow", 0xe8c83f), ("Lime", 0x9acd32), ("Green", 0x2fbf71), ("Mint", 0x3dd6a3)],
    [("Teal", 0x14b8a6), ("Cyan", 0x22c3e6), ("Sky", 0x38a7f8), ("Blue", 0x3b7bf6), ("Indigo", 0x6366f1), ("Violet", 0x8b5cf6), ("Pink", 0xe85aad), ("Rose", 0xf43f6e)],
];
/// The column chosen in the presets. Both rows keep it, so up and down go to the preset really above or below.
static COLUMN: AtomicUsize = AtomicUsize::new(0);
/// how far ◀ ▶ step the hue (degrees), and the saturation and brightness
const HUE_STEP: f32 = 10.0;
const STEP: f32 = 0.05;

/// A row's value drawn as swatches rather than words: `swatch:<lit>:<rrggbb>,…`, the lit one ringed (`-` for none).
pub(super) fn swatches(lit: Option<usize>, colours: &[u32]) -> String {
    let lit = lit.map_or("-".to_string(), |i| i.to_string());
    format!("swatch:{lit}:{}", colours.iter().map(|c| format!("{c:06x}")).collect::<Vec<_>>().join(","))
}

/// The swatches a row's value stands for, and the lit one; None for a value that's words.
pub(super) fn read_swatches(value: &str) -> Option<(Option<usize>, Vec<Color>)> {
    let (lit, colours) = value.strip_prefix("swatch:")?.split_once(':')?;
    let colours = colours.split(',').map(|c| parse_hex(c).map(|rgb| Color::srgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))).collect::<Option<Vec<_>>>()?;
    Some((lit.parse().ok(), colours))
}

impl Settings {
    fn set_accent_rgb(&mut self, rgb: u32) {
        self.set(&["ui", "accent"], json!(format!("#{rgb:06x}")));
    }

    /// Settings → Look's row that opens the page.
    pub(super) fn accent_row(&self) -> Row {
        Row {
            label: "Accent colour".into(),
            value: swatches(None, &[self.accent_rgb()]),
            hint: "The colour of what's chosen and what's on, everywhere in RustyShelf: the ring round a chosen row, switches, the shelf's tabs, the phone's page.".into(),
            press: Some(Box::new(|s: &mut Settings| s.go(Screen::Accent))),
            step: None,
        }
    }

    pub(super) fn accent_page(&self) -> Page {
        let now = self.accent_rgb();
        let at = self.stack.last().map_or(0, |p| p.1);
        let column = COLUMN.load(Ordering::Relaxed).min(7);
        let mut rows = vec![Row { label: "— Presets —".into(), ..Row::default() }];
        for (n, line) in PRESETS.iter().enumerate() {
            let colours = line.map(|p| p.1);
            let chosen = at == rows.len();
            // on the row being moved along, the column; on the other, the colour in use when it's there
            let lit = if chosen { Some(column) } else { colours.iter().position(|c| *c == now) };
            let (name, rgb) = line[lit.unwrap_or(column)];
            rows.push(Row {
                label: if n == 0 { "Colours" } else { "More colours" }.into(),
                value: swatches(lit, &colours),
                hint: format!("{name} · #{rgb:06x}. ◀ ▶ choose one, ▲ ▼ the one above or below."),
                press: Some(Box::new(move |s: &mut Settings| s.set_accent_rgb(colours[COLUMN.load(Ordering::Relaxed).min(7)]))),
                step: Some(Box::new(move |s: &mut Settings, d: i32| {
                    let next = (COLUMN.load(Ordering::Relaxed).min(7) as i32 + d).rem_euclid(8) as usize;
                    COLUMN.store(next, Ordering::Relaxed);
                    s.set_accent_rgb(colours[next]);
                })),
            });
        }
        let (h, sat, v) = hsv_of(now);
        let hex = format!("#{now:06x}");
        rows.push(Row { label: "— Your colour —".into(), ..Row::default() });
        rows.push(Row {
            label: "Code".into(),
            value: hex.clone(),
            hint: "The colour as a code, #rrggbb: type one in, as from a picture editor.".into(),
            press: Some(Box::new(move |s: &mut Settings| {
                s.edit(
                    "Code",
                    "A colour code, #rrggbb (the # can be left off).",
                    hex.clone(),
                    Box::new(|s: &mut Settings, typed: String| match parse_hex(&typed) {
                        Some(rgb) => s.set_accent_rgb(rgb),
                        None => s.say(format!("\"{typed}\" isn't a colour code: six of 0–9 and a–f, like #22c3e6.")),
                    }),
                );
            })),
            step: None,
        });
        rows.push(Row::turning("Hue", format!("{}°", h.round() as i32), "Round the colour wheel: red, yellow, green, cyan, blue, magenta and back.", move |s: &mut Settings, d: i32| {
            let (h, sat, v) = hsv_of(s.accent_rgb());
            s.set_accent_rgb(rgb_of(h + HUE_STEP * d as f32, sat, v));
        }));
        rows.push(Row::turning("Saturation", format!("{}%", (sat * 100.0).round() as i32), "How strong the colour is, from grey to its fullest.", move |s: &mut Settings, d: i32| {
            let (h, sat, v) = hsv_of(s.accent_rgb());
            s.set_accent_rgb(rgb_of(h, (sat + STEP * d as f32).clamp(0.0, 1.0), v));
        }));
        rows.push(Row::turning("Brightness", format!("{}%", (v * 100.0).round() as i32), "How light the colour is. Too dark and what's chosen is hard to see.", move |s: &mut Settings, d: i32| {
            let (h, sat, v) = hsv_of(s.accent_rgb());
            s.set_accent_rgb(rgb_of(h, sat, (v + STEP * d as f32).clamp(0.2, 1.0)));
        }));
        if now != RUST {
            rows.push(Row {
                label: "Back to rust".into(),
                hint: "RustyShelf's own colour again, #ef6d41.".into(),
                press: Some(Box::new(|s: &mut Settings| s.set(&["ui", "accent"], json!("")))),
                ..Row::default()
            });
        }
        Page { title: "Accent colour".into(), lead: "The colour of what's chosen and what's on, everywhere in RustyShelf.".into(), rows }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swatches_are_written_and_read_back() {
        let value = swatches(Some(2), &[RUST, 0x22c3e6, 0x000000]);
        assert_eq!(value, "swatch:2:ef6d41,22c3e6,000000");
        let (lit, colours) = read_swatches(&value).unwrap();
        assert_eq!((lit, colours.len()), (Some(2), 3));
        assert_eq!(read_swatches(&swatches(None, &[RUST])).unwrap().0, None);
        assert!(read_swatches("Spectrum").is_none());
    }

    #[test]
    fn the_presets_are_a_grid_with_the_rust_first() {
        assert_eq!(PRESETS[0][0].1, RUST);
        assert!(PRESETS.iter().all(|row| row.len() == 8));
        let all: Vec<u32> = PRESETS.iter().flatten().map(|p| p.1).collect();
        assert!(all.iter().enumerate().all(|(i, c)| !all[i + 1..].contains(c)), "a preset twice");
    }
}
