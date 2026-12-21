//! Subtitles: the title card at the start (the name and version) and each
//! world's name as it begins (its human name, the technical one in
//! brackets), in white letters outlined in black, fading in and out.
//!
//! The lettering is Cinzel (Natanael Gama and the Cinzel Project Authors,
//! SIL Open Font License 1.1, `fonts/Cinzel-OFL.txt`): capitals after the
//! Roman inscriptions, its lower case small capitals. A caption is
//! rasterised here once, on the CPU, into a premultiplied RGBA image the
//! display lays over the frame; only its opacity changes per frame.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, VariableFont, point};

use crate::preset::Preset;

/// Cinzel, the variable font (weights 400-900).
pub const FONT: &[u8] = include_bytes!("../fonts/Cinzel.ttf");

/// The weight the captions use: between regular and bold, so the thin
/// serifs survive the outline.
const WEIGHT: f32 = 600.0;

/// The outline's radius, as a share of the larger letters' size.
const OUTLINE: f32 = 0.07;

/// How long the title card shows, and a world's name, in seconds (fades
/// included).
pub const TITLE_SECONDS: f64 = 3.0;
/// See [`TITLE_SECONDS`].
pub const WORLD_SECONDS: f64 = 6.0;
/// How long a caption takes to fade in, and out.
pub const FADE_SECONDS: f64 = 1.0;

/// A run of text at a size (a share of the caption's letter height).
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    /// The text.
    pub text: String,
    /// Its size, 1 for the main letters.
    pub scale: f32,
}

/// What a caption says: runs on one line.
#[derive(Debug, Clone, PartialEq)]
pub struct Caption {
    /// The runs, left to right.
    pub runs: Vec<Run>,
}

impl Caption {
    /// The title card: the name and version.
    pub fn title(name: &str, version: &str) -> Caption {
        Caption {
            runs: vec![
                Run {
                    text: name.to_owned(),
                    scale: 1.0,
                },
                Run {
                    text: format!("  {version}"),
                    scale: 0.6,
                },
            ],
        }
    }

    /// A world's caption: its human name, the technical one in brackets,
    /// smaller.
    pub fn world(human: &str, technical: &str) -> Caption {
        let mut runs = vec![Run {
            text: human.to_owned(),
            scale: 1.0,
        }];
        if !technical.is_empty() {
            runs.push(Run {
                text: format!("  ({technical})"),
                scale: 0.6,
            });
        }
        Caption { runs }
    }

    /// All its text, for logs and tests.
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

/// A preset's name as a caption says it: its words apart, split where a
/// capital follows a small letter, where an acronym's last capital starts a
/// word, and before a number after a word ("HungryHungryHippos" "Hungry
/// Hungry Hippos", "Medusa5" "Medusa 5"); run together, the letters crowd
/// and their outlines merge.
pub fn spoken(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (i, &c) in chars.iter().enumerate() {
        if i > 0 {
            let p = chars[i - 1];
            let next_small = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            let word = (p.is_lowercase() && c.is_uppercase())
                || (p.is_uppercase() && c.is_uppercase() && next_small)
                || (p.is_alphabetic()
                    && i > 1
                    && chars[i - 2].is_alphabetic()
                    && c.is_ascii_digit());
            if word {
                out.push(' ');
            }
        }
        out.push(c);
    }
    out
}

/// The caption of a world led by `lead` with `others` in it.
pub fn of_world(lead: &Preset, others: &[&Preset]) -> Caption {
    let mut human = spoken(&lead.name);
    for o in others {
        human.push_str(" with ");
        human.push_str(&spoken(&o.name));
    }
    Caption::world(&human, &technical(lead))
}

/// A preset's technical name: a find's candidate (the last of its lineage,
/// "s3-0122", "c8-0225" for a cell-type search's), an ecosystem's species ("Mycelium + Mandalas") when its name
/// does not already say so, or the collection an upstream preset comes
/// from.
pub fn technical(preset: &Preset) -> String {
    let notes = &preset.saved.notes;
    if let Some(lineage) = notes.split("Lineage:").nth(1) {
        let last = lineage.split('\u{2192}').next_back().unwrap_or("").trim();
        let id = last.split_whitespace().next().unwrap_or("");
        return id.trim_end_matches('.').to_owned();
    }
    if preset.category == "Found" {
        return String::new();
    }
    format!("Fluoddity {}", preset.category)
}

/// How opaque a caption shown for `lasts` seconds is `elapsed` seconds in:
/// fading in and out over [`FADE_SECONDS`], smoothly; 0 outside.
pub fn opacity(elapsed: f64, lasts: f64) -> f32 {
    if !(0.0..lasts).contains(&elapsed) {
        return 0.0;
    }
    let fade = FADE_SECONDS.min(lasts / 2.0).max(1e-6);
    let t = (elapsed / fade)
        .min((lasts - elapsed) / fade)
        .clamp(0.0, 1.0);
    (t * t * (3.0 - 2.0 * t)) as f32
}

/// When captions show: each from its start for its length, a later one
/// never before the one showing has gone.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timeline {
    shows: Vec<(Caption, f64, f64)>,
}

impl Timeline {
    /// Show `caption` for `lasts` seconds from `at` (seconds on the
    /// timeline's clock), or once the caption before it has gone; captions
    /// waiting their turn are dropped (a world gone before its name showed
    /// needs no name).
    pub fn show(&mut self, caption: Caption, at: f64, lasts: f64) {
        self.shows.retain(|&(_, start, _)| start <= at);
        let start = self.shows.last().map_or(at, |&(_, s, l)| at.max(s + l));
        self.shows.push((caption, start, lasts));
    }

    /// Show `caption` for `lasts` seconds from `at`, over whatever shows
    /// then (a new world's name: the old one's is over); waiting captions
    /// are dropped.
    pub fn cut_in(&mut self, caption: Caption, at: f64, lasts: f64) {
        self.shows.retain(|&(_, start, _)| start <= at);
        self.shows.push((caption, at, lasts));
    }

    /// The caption showing at `t` and its opacity.
    pub fn at(&self, t: f64) -> Option<(&Caption, f32)> {
        self.shows
            .iter()
            .rev()
            .find(|&&(_, start, lasts)| t >= start && t < start + lasts)
            .map(|(c, start, lasts)| (c, opacity(t - start, *lasts)))
    }
}

/// A rasterised caption: premultiplied RGBA, row 0 at the top.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// Premultiplied RGBA, 4 bytes a pixel.
    pub rgba: Vec<u8>,
}

/// `caption` rasterised with its main letters `size` pixels tall (the
/// font's em), white outlined in black. None for an empty caption.
pub fn rasterise(caption: &Caption, size: f32) -> Option<Image> {
    let mut font = FontRef::try_from_slice(FONT).ok()?;
    font.set_variation(b"wght", WEIGHT);
    let outline = (size * OUTLINE).max(1.0);
    let pad = outline.ceil() as i32 + 1;
    let main = font.as_scaled(PxScale::from(size));
    let ascent = main.ascent();
    let line = (ascent - main.descent()).ceil() as i32;

    // Lay the glyphs out on one baseline, each run at its own size.
    let mut glyphs = Vec::new();
    let mut x = 0.0f32;
    for run in &caption.runs {
        let scaled = font.as_scaled(PxScale::from(size * run.scale));
        let mut previous = None;
        for c in run.text.chars() {
            let id = scaled.glyph_id(c);
            if let Some(p) = previous {
                x += scaled.kern(p, id);
            }
            glyphs.push(id.with_scale_and_position(size * run.scale, point(x, ascent)));
            x += scaled.h_advance(id);
            previous = Some(id);
        }
    }
    let width = x.ceil() as i32 + 2 * pad;
    let height = line + 2 * pad;
    if width <= 2 * pad || height <= 0 {
        return None;
    }
    let (w, h) = (width as usize, height as usize);

    // Coverage of the letters.
    let mut fill = vec![0f32; w * h];
    for g in glyphs {
        if let Some(o) = font.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, c| {
                let px = gx as i32 + b.min.x as i32 + pad;
                let py = gy as i32 + b.min.y as i32 + pad;
                if (0..width).contains(&px) && (0..height).contains(&py) {
                    let i = py as usize * w + px as usize;
                    fill[i] = (fill[i] + c).min(1.0);
                }
            });
        }
    }

    // The outline: the coverage grown by a disc of radius `outline`.
    let r = outline.ceil() as i32;
    let disc: Vec<(i32, i32)> = (-r..=r)
        .flat_map(|dy| (-r..=r).map(move |dx| (dx, dy)))
        .filter(|&(dx, dy)| ((dx * dx + dy * dy) as f32).sqrt() <= outline + 0.5)
        .collect();
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..height {
        for x in 0..width {
            let mut grown = 0f32;
            for &(dx, dy) in &disc {
                let (sx, sy) = (x + dx, y + dy);
                if (0..width).contains(&sx) && (0..height).contains(&sy) {
                    grown = grown.max(fill[sy as usize * w + sx as usize]);
                    if grown >= 1.0 {
                        break;
                    }
                }
            }
            let f = fill[y as usize * w + x as usize];
            let alpha = grown.max(f);
            // White over black, premultiplied: the colour is the fill.
            let i = (y as usize * w + x as usize) * 4;
            let to_byte = |v: f32| (v * 255.0).round() as u8;
            rgba[i..i + 4].copy_from_slice(&[to_byte(f), to_byte(f), to_byte(f), to_byte(alpha)]);
        }
    }
    Some(Image {
        width: width as u32,
        height: height as u32,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_spoken_as_words() {
        for (name, said) in [
            ("HungryHungryHippos", "Hungry Hungry Hippos"),
            ("AnemoneMeadow", "Anemone Meadow"),
            ("Medusa5", "Medusa 5"),
            ("NegativeSpace2", "Negative Space 2"),
            ("Caterpillars", "Caterpillars"),
            ("Q-tips", "Q-tips"),
            ("UFOSwarm", "UFO Swarm"),
            ("s3-0122", "s3-0122"),
        ] {
            assert_eq!(spoken(name), said);
        }
        let hippos = crate::preset::find("HungryHungryHippos").unwrap();
        assert!(
            of_world(&hippos, &[])
                .text()
                .starts_with("Hungry Hungry Hippos  (")
        );
    }

    #[test]
    fn captions_say_what_they_should() {
        assert_eq!(
            Caption::title("Alien Aquarium", "0.1.0").text(),
            "Alien Aquarium  0.1.0"
        );
        let p = crate::preset::find("Caterpillars").unwrap();
        assert_eq!(technical(&p), "s3-0122");
        assert_eq!(
            Caption::world(&p.name, &technical(&p)).text(),
            "Caterpillars  (s3-0122)"
        );
        let n = crate::preset::find("Peonies").unwrap();
        assert_eq!(
            Caption::world(&n.name, &technical(&n)).text(),
            "Peonies  (NMR1)"
        );
        let o = crate::preset::find("Orchids").unwrap();
        assert_eq!(technical(&o), format!("Fluoddity {}", o.category));
        assert_eq!(Caption::world("X", "").text(), "X");
    }

    #[test]
    fn every_find_has_a_technical_name() {
        for p in crate::preset::shipped()
            .iter()
            .filter(|p| p.category == "Found")
        {
            let t = technical(p);
            // s: a search's, e: an ecosystem pair's, c: a cell-type search's
            // candidate; NMR: the NegativeSpace family's own numbering
            // (NegativeSpace mutant, the owner's label).
            let nmr = t
                .strip_prefix("NMR")
                .is_some_and(|n| n.parse::<u32>().is_ok());
            assert!(
                nmr || (t.len() >= 7 && t.starts_with(['s', 'e', 'c']) && t.contains('-')),
                "{}: {t:?}",
                p.name
            );
        }
    }

    #[test]
    fn the_timeline_queues_and_drops() {
        let title = Caption::title("A", "1");
        let w1 = Caption::world("One", "");
        let w2 = Caption::world("Two", "");
        let mut t = Timeline::default();
        t.show(title.clone(), 0.0, 3.0);
        // The first world starts at once, its name waits for the title.
        t.show(w1.clone(), 0.0, 6.0);
        assert_eq!(t.at(1.5).unwrap(), (&title, 1.0));
        assert_eq!(t.at(6.0).unwrap(), (&w1, 1.0));
        assert!(t.at(9.5).is_none());
        // A world changing while a name shows: the new name follows it.
        t.show(w2.clone(), 5.0, 6.0);
        assert_eq!(t.at(8.5).unwrap().0, &w1);
        assert_eq!(t.at(10.0).unwrap().0, &w2);
        // A waiting name is dropped for a newer one.
        let mut t = Timeline::default();
        t.show(title, 0.0, 3.0);
        t.show(w1, 0.0, 6.0);
        t.show(w2.clone(), 1.0, 6.0);
        assert_eq!(t.at(4.5).unwrap(), (&w2, 1.0));
    }

    #[test]
    fn a_cut_in_caption_shows_at_once() {
        let w1 = Caption::world("One", "");
        let w2 = Caption::world("Two", "");
        let mut t = Timeline::default();
        t.show(w1.clone(), 0.0, 6.0);
        t.cut_in(w2.clone(), 4.0, 6.0);
        assert_eq!(t.at(3.0).unwrap().0, &w1);
        assert_eq!(t.at(4.5).unwrap().0, &w2);
        assert_eq!(t.at(7.0).unwrap(), (&w2, 1.0));
    }

    #[test]
    fn captions_fade_in_hold_and_out() {
        assert_eq!(opacity(-0.1, 3.0), 0.0);
        assert_eq!(opacity(0.0, 3.0), 0.0);
        assert!((opacity(0.5, 3.0) - 0.5).abs() < 1e-6);
        assert_eq!(opacity(1.5, 3.0), 1.0);
        assert!((opacity(2.5, 3.0) - 0.5).abs() < 1e-6);
        assert_eq!(opacity(3.0, 3.0), 0.0);
    }

    #[test]
    fn rasterised_letters_are_white_inside_a_black_outline() {
        let img = rasterise(&Caption::title("Alien Aquarium", "0.1.0"), 48.0).unwrap();
        assert!(
            img.width > 300 && img.height >= 48,
            "{}×{}",
            img.width,
            img.height
        );
        assert_eq!(img.rgba.len(), (img.width * img.height * 4) as usize);
        let px: Vec<&[u8]> = img.rgba.chunks(4).collect();
        // Premultiplied: colour never above alpha; grey (white letters).
        assert!(
            px.iter()
                .all(|p| p[0] <= p[3] && p[0] == p[1] && p[1] == p[2])
        );
        // White letters, and an outline: opaque black pixels.
        let white = px.iter().filter(|p| p[0] > 240 && p[3] > 240).count();
        let black = px.iter().filter(|p| p[0] < 15 && p[3] > 240).count();
        assert!(white > 500 && black > 500, "{white} white, {black} black");
        // The edges are clear (padding).
        assert!(px[..img.width as usize].iter().all(|p| p[3] == 0));
        assert!(rasterise(&Caption { runs: vec![] }, 48.0).is_none());
    }
}
