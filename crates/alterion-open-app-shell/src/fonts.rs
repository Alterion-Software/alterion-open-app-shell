//! The font the application draws with, carried rather than hoped for.
//!
//! The stylesheet has always named Inter first. Naming a font is a request,
//! and whether it is honoured depends on the machine: Inter is not installed
//! on most of them, Windows stops at Segoe UI, macOS at neither, and this
//! Linux box has no Inter at all. Three platforms, three faces.
//!
//! That is not only a matter of looks. Text metrics decide how wide a column
//! has to be and where a line breaks, so the same plan lays out differently
//! for each person looking at it, and a printed page does not match the screen
//! it was checked on.
//!
//! It also fails worse than it sounds. A request for a family nobody has is
//! answered by whatever the matcher considers closest, and on this machine
//! `Inter` matched `CustomTkinter_shapes_font`, a shapes font sitting in the
//! user font directory. The chart drew its dates in Greek letters: `Aug`
//! became three Greek glyphs, and the days of the week came out as sigmas and
//! omegas. Latin codepoints, Greek shapes, no error anywhere.
//!
//! So the font travels with the program. One variable file covers every weight
//! the interface uses, which is why there is one of these and not four.
//!
//! Inter is licensed under the SIL Open Font License 1.1. The licence sits
//! beside the font in `assets/fonts/` and has to keep travelling with it.

use std::collections::HashSet;
use std::sync::OnceLock;


/// Inter, variable, covering every weight the interface asks for.
pub const UI: &[u8] = include_bytes!("../assets/fonts/InterVariable.ttf");

/// The family name to ask for, which has to be the name inside the file above
/// rather than a name we would like it to have.
/// The family name in the file's name table, with a space. "InterVariable" is
/// its PostScript name, and the text system matches by family, so asking for
/// that found no face at any weight and every label fell back to another font.
pub const UI_FAMILY: &str = "Inter Variable";

/// Which codepoints the bundled font can actually draw.
///
/// Reading the font's own character map, because the alternative is trusting
/// that it has whatever the interface happens to ask for, and that is exactly
/// what went wrong: six dropdown carets and five close crosses were typed as
/// codepoints the bundled font does not contain, there is no system fallback
/// by design, and so they were not drawn at all. Nothing reported it. A
/// missing glyph is the quietest possible failure.
fn coverage() -> Vec<(u32, u32)> {
    fn u16_at(d: &[u8], at: usize) -> u32 {
        u16::from_be_bytes([d[at], d[at + 1]]) as u32
    }
    fn u32_at(d: &[u8], at: usize) -> u32 {
        u32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
    }

    let d = UI;
    let tables = u16_at(d, 4) as usize;
    let mut cmap = None;
    for i in 0..tables {
        let at = 12 + i * 16;
        if &d[at..at + 4] == b"cmap" {
            cmap = Some(u32_at(d, at + 8) as usize);
        }
    }
    let cmap = cmap.expect("the bundled font has a character map");

    // Prefer a full Unicode subtable over a basic-plane one, so a codepoint
    // above the first plane is not reported missing merely because the older
    // table cannot describe it.
    let mut chosen = None;
    for i in 0..u16_at(d, cmap + 2) as usize {
        let at = cmap + 4 + i * 8;
        let (platform, encoding) = (u16_at(d, at), u16_at(d, at + 2));
        let sub = cmap + u32_at(d, at + 4) as usize;
        let full = matches!((platform, encoding), (3, 10) | (0, 4));
        if full || chosen.is_none() {
            chosen = Some(sub);
        }
        if full {
            break;
        }
    }
    let sub = chosen.expect("a usable subtable");

    let mut ranges = Vec::new();
    match u16_at(d, sub) {
        12 => {
            for i in 0..u32_at(d, sub + 12) as usize {
                let at = sub + 16 + i * 12;
                ranges.push((u32_at(d, at), u32_at(d, at + 4)));
            }
        }
        4 => {
            let segments = u16_at(d, sub + 6) as usize / 2;
            for i in 0..segments {
                let end = u16_at(d, sub + 14 + i * 2);
                let start = u16_at(d, sub + 16 + segments * 2 + i * 2);
                ranges.push((start, end));
            }
        }
        other => panic!("character map format {other} is not one this reads"),
    }
    ranges
}

/// Whether the bundled font can draw this codepoint.
///
/// Only tests ask, the shell's and the applications' through [`undrawn`].
/// Nothing at run time should need to: what the font can draw is decided when
/// a program is written, not while it is running.
pub fn draws(codepoint: u32) -> bool {
    coverage().iter().any(|(a, b)| *a <= codepoint && codepoint <= *b)
}

/// Characters the interface types that the bundled font cannot draw, and
/// which therefore depend on the machine having a font that can.
///
/// Depending on that is a decision rather than an accident: the collection
/// keeps the system fonts precisely so these get drawn by something. What
/// it costs is that they are drawn by a **different** something on each
/// platform, at a different weight and baseline, so the list should stay
/// short and every entry should be one nobody minds varying.
///
/// The dropdown caret is deliberately not here. It sits beside text at a
/// size where a font's own baseline shows, so it is drawn in
/// `crate::icons` and looks the same everywhere.
pub const DRAWN_BY_THE_SYSTEM: &[u32] = &[
    0x2691, // flag, on a critical-path indicator
    0x2714, // heavy tick, on a completed one
    0x270E, // pencil, on a manually scheduled one
    0x25C9, // fisheye, on a deliverable
    0x2935, // turning arrow, the ribbon group launcher
    0x2715, // multiplication x, close buttons
];

/// Every `\u{...}` escape in `sources` that the bundled font cannot draw and
/// that is not on [`DRAWN_BY_THE_SYSTEM`], written out for a test failure.
///
/// The shell checks its own files with it; an application checks the files
/// it puts characters on the screen from, with the same list.
pub fn undrawn(sources: &[&str]) -> Vec<String> {
    let mut unlisted = Vec::new();
    for source in sources {
        let mut rest = *source;
        while let Some(at) = rest.find("\\u{") {
            rest = &rest[at + 3..];
            let Some(close) = rest.find('}') else { break };
            if let Ok(cp) = u32::from_str_radix(&rest[..close], 16)
                && cp > 0x7F
                && !draws(cp)
                && !DRAWN_BY_THE_SYSTEM.contains(&cp)
            {
                let shown = char::from_u32(cp).unwrap_or('?');
                unlisted.push(format!("U+{cp:04X} {shown}"));
            }
            rest = &rest[close..];
        }
    }
    unlisted.sort();
    unlisted.dedup();
    unlisted
}

#[cfg(test)]
mod tests {
    use super::*;


    /// The family the theme asks for is the one the file declares, so the
    /// text system finds it rather than falling back to another font.
    #[test]
    fn the_family_asked_for_is_the_family_in_the_file() {
        fn u16_at(d: &[u8], at: usize) -> usize {
            u16::from_be_bytes([d[at], d[at + 1]]) as usize
        }
        let d = UI;
        let name = (0..u16_at(d, 4))
            .map(|i| 12 + i * 16)
            .find(|at| &d[*at..*at + 4] == b"name")
            .map(|at| u32::from_be_bytes([d[at + 8], d[at + 9], d[at + 10], d[at + 11]]) as usize)
            .expect("the bundled font has a name table");
        let strings = name + u16_at(d, name + 4);
        let families: Vec<String> = (0..u16_at(d, name + 2))
            .map(|i| name + 6 + i * 12)
            // Windows platform, Unicode, name ID 1: the family.
            .filter(|at| u16_at(d, *at) == 3 && u16_at(d, at + 6) == 1)
            .map(|at| {
                let (len, off) = (u16_at(d, at + 8), u16_at(d, at + 10));
                let units: Vec<u16> = d[strings + off..strings + off + len]
                    .chunks(2)
                    .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            })
            .collect();
        assert!(
            families.iter().any(|family| family == UI_FAMILY),
            "the file declares {families:?}, not {UI_FAMILY:?}"
        );
    }

    #[test]
    fn the_bundled_font_is_a_font() {
        assert!(UI.len() > 100_000, "that is not a font file");
        assert_eq!(&UI[..4], b"\x00\x01\x00\x00", "not TrueType");
    }

    #[test]
    fn it_draws_the_letters_a_plan_is_written_in() {
        for c in ['A', 'z', '0', '9', ' ', '-', '/', '\u{e9}'] {
            assert!(draws(c as u32), "{c:?} is missing from the bundled font");
        }
    }

    #[test]
    fn the_font_still_cannot_draw_the_ones_we_said_it_could_not() {
        // A guard that has never failed proves nothing. If this starts failing
        // it means the bundled font has grown a glyph, which is good news, and
        // the entry should come off the list.
        for codepoint in DRAWN_BY_THE_SYSTEM {
            assert!(
                !draws(*codepoint),
                "U+{codepoint:04X} is in the bundled font now; take it off the list"
            );
        }
    }

    #[test]
    fn nothing_new_quietly_starts_depending_on_the_machine() {
        // Every codepoint typed into the interface is either one the bundled
        // font draws, or one on the list above with a reason beside it. A new
        // one appearing unlisted is somebody adding a character whose shape
        // will differ on every platform, which deserves a moment's thought
        // rather than turning up in a screenshot.
        //
        // This started life as a stricter test, when the font collection held
        // nothing but the bundled font and a glyph it lacked was not drawn at
        // all: six dropdown carets and five close crosses were simply absent
        // and nothing said so. The collection keeps the system fonts now, so
        // the failure is no longer silence, it is inconsistency.
        let unlisted = undrawn(SOURCES);
        assert!(
            unlisted.is_empty(),
            "typed in the interface, absent from the bundled font, and not on \
             DRAWN_BY_THE_SYSTEM: {}. Either draw it in `crate::icons`, or add \
             it to that list with a note saying why varying by platform is \
             acceptable for it.",
            unlisted.join(", ")
        );
    }

    /// Every file that puts characters on the screen.
    const SOURCES: &[&str] = &[
        include_str!("controls.rs"),
        include_str!("floating.rs"),
        include_str!("fontlist.rs"),
        include_str!("colour_picker.rs"),
        include_str!("chrome.rs"),
        include_str!("ribbon.rs"),
        include_str!("dialogs.rs"),
        include_str!("backstage.rs"),
        include_str!("welcome.rs"),
        include_str!("launcher.rs"),
    ];
}

/// Hand the carried font to gpui's text system, beside whatever the machine
/// has.
///
/// Added to the system fonts rather than used instead of them, and that is
/// worth naming. A font is not a character set. Inter covers the letters a
/// plan is written in and does not cover, for instance, the small triangle a
/// dropdown draws for its caret, and a glyph with no font to draw it and
/// nothing to fall back to is simply not drawn. What is carried still decides
/// the look, because the theme names it as the family; the rest is there to
/// answer for anything it cannot draw.
pub fn register(cx: &mut gpui::App) {
    if let Err(why) = cx
        .text_system()
        .add_fonts(vec![std::borrow::Cow::Borrowed(UI)])
    {
        crate::applog::applog!("fonts: the carried font could not be registered: {why}");
    }
    // The machine's fonts, its default family and which of its fonts are
    // symbols are read once, here, while the window is still being built,
    // rather than the first time the ribbon or the font list asks and has to
    // wait for them.
    //
    // Not in the browser, which has no threads to spare and no machine fonts
    // to list: there the carried font is the whole catalogue, and so also
    // what any family the page cannot find falls back to.
    #[cfg(target_family = "wasm")]
    cx.text_system().add_fallback_font(gpui::font(UI_FAMILY));
    #[cfg(not(target_family = "wasm"))]
    std::thread::spawn(|| {
        system_default();
        spells_its_name(UI_FAMILY);
    });
}

/// What this machine has, asked once.
struct Catalogue {
    /// One entry per family, sorted, with the font this program carries first.
    families: Vec<String>,
    /// Every name a face answers to, lower cased: its family's, and the older
    /// one per weight names ("Fira Sans Compressed Book") the system also
    /// files the same faces under, so a file naming one of those still finds
    /// its font.
    names: HashSet<String>,
}

/// The font families installed on this machine, for the font list to offer.
///
/// Asked rather than assumed. A hard coded list is a guess about somebody
/// else's computer: it offered Calibri and Segoe UI, which no Linux machine
/// has, and Inter, which almost none has either, so most of what it offered
/// could not be used and most of what could be was not offered.
///
/// One entry per family. The system lists a family again under each of the
/// older per weight names its faces carry, so Fira Sans Compressed came back
/// as itself, Fira Sans Compressed Book, Fira Sans Compressed Light and nine
/// more, and the list repeated itself down the screen. Every name is taken
/// back to the family it belongs to and the family is offered once.
///
/// Sorted, and with the font this program carries put first, because that is
/// the one the interface is drawn in and the one a file looks the same in
/// everywhere.
fn installed() -> Catalogue {
    let mut collection = parley::fontique::Collection::new(parley::fontique::CollectionOptions {
        shared: false,
        system_fonts: true,
    });
    let every: Vec<String> = collection
        .family_names()
        .filter(|name| !name.trim().is_empty())
        .map(str::to_string)
        .collect();

    let mut names = HashSet::new();
    let mut seen = HashSet::new();
    let mut families = Vec::new();
    for name in every {
        names.insert(name.to_lowercase());
        let Some(id) = collection.family_id(&name) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        if let Some(family) = collection.family(id) {
            families.push(family.name().to_string());
        }
    }
    families.sort_by_key(|name| name.to_lowercase());
    families.dedup();

    // The carried font leads, then everything else in order.
    if let Some(at) = families.iter().position(|name| name == UI_FAMILY) {
        let ours = families.remove(at);
        families.insert(0, ours);
    } else {
        families.insert(0, UI_FAMILY.to_string());
    }
    names.insert(UI_FAMILY.to_lowercase());
    Catalogue { families, names }
}

/// The families whose letters are pictures, which cannot be shown spelling
/// their own names.
///
/// Apart from the catalogue because it means opening every font file, which
/// only the font list needs, and the catalogue is needed at start up.
fn symbol_families() -> HashSet<String> {
    let mut collection = parley::fontique::Collection::new(parley::fontique::CollectionOptions {
        shared: false,
        system_fonts: true,
    });
    families()
        .iter()
        .filter(|name| {
            collection
                .family_by_name(name)
                .is_some_and(|family| family.default_font().is_some_and(|face| !spells_latin(face)))
        })
        .cloned()
        .collect()
}

/// Whether a face draws the Latin letters, so a list can show its name in it.
///
/// A symbol font answers for a letter with a picture. Either it has nothing
/// for the letter at all, or it is one of the Windows symbol fonts, which
/// keep their pictures in the private use area and answer for `A` with the
/// picture filed at U+F041. A face that cannot be read is given the benefit
/// of the doubt.
fn spells_latin(face: &parley::fontique::FontInfo) -> bool {
    let Some(data) = face.load(None) else {
        return true;
    };
    let Some(map) = face.charmap_index().charmap(data.as_ref()) else {
        return true;
    };
    "AaGg".chars().all(|letter| {
        let drawn = map.map(letter).filter(|glyph| *glyph != 0);
        let picture = map.map(0xF000 + u32::from(letter)).filter(|glyph| *glyph != 0);
        drawn.is_some() && drawn != picture
    })
}

/// The machine's fonts, worked out once.
///
/// Reading the system's font configuration means touching the filesystem, and
/// a ribbon rebuilds constantly, so the answer is kept. Fonts installed while
/// the program is running will not appear until it is restarted, which is the
/// same bargain every other application makes.
fn catalogue() -> &'static Catalogue {
    static CATALOGUE: OnceLock<Catalogue> = OnceLock::new();
    CATALOGUE.get_or_init(installed)
}

/// The installed families, one entry each, the carried font first.
pub fn families() -> &'static [String] {
    &catalogue().families
}

/// Whether this machine has a font by that name, under any name it answers to.
pub fn have(name: &str) -> bool {
    catalogue().names.contains(&name.to_lowercase())
}

/// Whether a family can be shown spelling its own name. A symbol font draws
/// pictures for the letters, so a list shows its name in the interface font
/// instead and says why.
pub fn spells_its_name(family: &str) -> bool {
    static SYMBOLS: OnceLock<HashSet<String>> = OnceLock::new();
    !SYMBOLS.get_or_init(symbol_families).contains(family)
}

/// The family new content is set in when nothing says otherwise: the one this
/// machine itself calls its sans serif.
///
/// Calibri was the default here, and Calibri is a Microsoft font. A machine
/// without it showed a name it could not draw in the font box, and a file
/// written with it as the default told the next computer to use a font that
/// one did not have either. What the system uses for its own text is on the
/// machine by definition, and it is what a person there expects new text to
/// look like.
///
/// Worked out once:
///
/// - Linux and the BSDs ask fontconfig what `sans-serif` is, which is what
///   the desktop's own settings say. A monospaced answer is turned down:
///   `sans-serif` pointed at a terminal face is a configuration accident, and
///   a document set in it looks like a terminal. Then the first of Noto Sans,
///   DejaVu Sans, Liberation Sans and Cantarell the machine has.
/// - Windows: Segoe UI, on every copy since Vista.
/// - macOS: Helvetica Neue, on every copy, then Helvetica.
///
/// If none of that is installed, `sans-serif`, which every text system
/// resolves to something.
///
/// Files that name their own fonts keep them. This is only what new content
/// is given, and what a saved file names as its default so another computer
/// opening it is told a real font rather than nothing.
pub fn system_default() -> &'static str {
    static CHOSEN: OnceLock<String> = OnceLock::new();
    CHOSEN.get_or_init(|| {
        candidates()
            .into_iter()
            .find(|name| have(name))
            .unwrap_or_else(|| "sans-serif".to_string())
    })
}

/// The families to try for the system default, best first.
#[cfg(windows)]
fn candidates() -> Vec<String> {
    vec!["Segoe UI".to_string()]
}

/// The families to try for the system default, best first.
#[cfg(target_os = "macos")]
fn candidates() -> Vec<String> {
    vec!["Helvetica Neue".to_string(), "Helvetica".to_string()]
}

/// The families to try for the system default, best first: what the desktop
/// is set to, then the sans serifs a Linux machine most often has.
#[cfg(not(any(windows, target_os = "macos")))]
fn candidates() -> Vec<String> {
    configured_sans()
        .into_iter()
        .chain(["Noto Sans", "DejaVu Sans", "Liberation Sans", "Cantarell"].map(str::to_string))
        .collect()
}

/// What fontconfig says `sans-serif` is, if it can be asked and the answer is
/// a proportional face.
#[cfg(not(any(windows, target_os = "macos")))]
fn configured_sans() -> Option<String> {
    let output = std::process::Command::new("fc-match")
        .args(["-f", "%{family[0]}\t%{spacing}", "sans-serif"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    proportional_answer(&String::from_utf8_lossy(&output.stdout))
}

/// The family in an `fc-match` answer of the form `family<TAB>spacing`, unless
/// the spacing says it is monospaced. Fontconfig gives 90 for dual width, 100
/// for mono and 110 for character cell faces, and nothing at all for a
/// proportional one.
#[cfg(not(any(windows, target_os = "macos")))]
fn proportional_answer(answer: &str) -> Option<String> {
    let (family, spacing) = answer.split_once('\t').unwrap_or((answer, ""));
    let family = family.trim();
    let monospaced = spacing.trim().parse::<u32>().is_ok_and(|spacing| spacing >= 90);
    (!family.is_empty() && !monospaced).then(|| family.to_string())
}

/// What to actually draw a named font in.
///
/// The name if the machine has it. Otherwise a substitute chosen here, and
/// only if that fails, the system default.
///
/// Leaving it to the font matcher is what this replaces, and the reason is in
/// the proposal that found it: it asks for Calibri, this machine has no
/// Calibri, and the matcher answered with a **monospace** face. The whole
/// document came out looking like a terminal. A matcher given a name it does
/// not know has nothing to go on and no obligation to pick something sensible.
///
/// The substitutions are the metric-compatible ones where they exist. Carlito
/// has the same advance widths as Calibri and Caladea the same as Cambria, so
/// a document laid out in one breaks its lines in the same places in the
/// other: the pages match, not merely the look. Where there is no metric
/// twin, the nearest of the same kind is used, which keeps a serif serif and a
/// monospace monospace.
pub fn resolve(name: &str) -> String {
    if have(name) {
        return name.to_string();
    }

    let substitutes: &[&str] = match name.to_lowercase().as_str() {
        // Metric compatible, so the lines break in the same places.
        "calibri" => &["Carlito", "Noto Sans", "DejaVu Sans"],
        "cambria" => &["Caladea", "Noto Serif", "DejaVu Serif"],
        "arial" | "helvetica" | "helvetica neue" => {
            &["Liberation Sans", "Noto Sans", "DejaVu Sans"]
        }
        "times new roman" | "times" => &["Liberation Serif", "Noto Serif", "DejaVu Serif"],
        "courier new" | "courier" => &["Liberation Mono", "Noto Sans Mono", "DejaVu Sans Mono"],
        "georgia" => &["Gelasio", "Noto Serif", "DejaVu Serif"],
        "verdana" => &["DejaVu Sans", "Noto Sans"],
        "segoe ui" => &["Noto Sans", "DejaVu Sans"],
        "garamond" => &["EB Garamond", "Noto Serif", "DejaVu Serif"],
        // A name nothing is known about: keep it sans unless it says serif or
        // mono in its own name, which is a weak signal and better than none.
        other => {
            if other.contains("mono") {
                &["Noto Sans Mono", "DejaVu Sans Mono"]
            } else if other.contains("serif") || other.contains("roman") {
                &["Noto Serif", "DejaVu Serif"]
            } else {
                &["Noto Sans", "DejaVu Sans", "Liberation Sans"]
            }
        }
    };

    for substitute in substitutes {
        if have(substitute) {
            return (*substitute).to_string();
        }
    }
    system_default().to_string()
}

#[cfg(test)]
mod family_tests {
    use super::*;

    #[test]
    fn the_machines_fonts_are_offered_and_the_carried_one_leads() {
        let found = families();
        assert!(
            !found.is_empty(),
            "no font families at all, which no machine that can draw text is true of"
        );
        assert_eq!(
            found[0], UI_FAMILY,
            "the font the program carries has to lead: it is what the interface \
             is drawn in and the only one a file looks the same in everywhere"
        );
        // The list that used to be hard coded named fonts most machines do not
        // have. Whatever is offered now has to be something this one does.
        assert!(found.len() > 1, "only the carried font was found");
    }

    #[test]
    fn it_is_worked_out_once() {
        assert!(std::ptr::eq(families(), families()));
    }

    /// The bug this pins: a family listed again under every per weight name
    /// its faces carry. Each entry has to be a different family.
    #[test]
    fn each_family_is_offered_once() {
        let mut collection = parley::fontique::Collection::new(parley::fontique::CollectionOptions {
            shared: false,
            system_fonts: true,
        });
        let mut seen = HashSet::new();
        for name in families().iter().skip(1) {
            let id = collection.family_id(name).expect("an offered family is installed");
            assert!(seen.insert(id), "{name} is another name for a family already offered");
        }
        let lowered: HashSet<String> = families().iter().map(|name| name.to_lowercase()).collect();
        assert_eq!(lowered.len(), families().len(), "a family is offered twice");
    }

    /// Every name a family answers to still counts as installed, so a file
    /// naming a face by its older per weight name is not told it is missing.
    #[test]
    fn every_offered_family_is_installed() {
        for name in families() {
            assert!(have(name), "{name} is offered and not known");
            assert!(have(&name.to_uppercase()), "{name} is matched case sensitively");
        }
        assert!(!have("No Such Family Anywhere"));
    }

    /// Whatever is chosen has to be a family the machine has, or the whole
    /// point of choosing is lost: a name that matches nothing is answered by
    /// whatever the matcher thinks is nearest.
    #[test]
    fn the_system_default_is_a_font_this_machine_has() {
        let chosen = system_default();
        assert!(!chosen.is_empty());
        assert!(have(chosen) || chosen == "sans-serif", "{chosen} is not installed");
        assert!(spells_its_name(chosen), "{chosen} draws pictures for letters");
    }

    /// Asked twice, answered the same. A default that moved between renders
    /// would relabel the font box while somebody was reading it.
    #[test]
    fn the_system_default_does_not_change() {
        assert!(std::ptr::eq(system_default(), system_default()));
    }

    /// The interface font is a font for words, so it can show its own name.
    #[test]
    fn a_text_font_spells_its_name() {
        assert!(spells_its_name(UI_FAMILY));
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn a_monospaced_sans_serif_is_turned_down() {
        assert_eq!(proportional_answer("Noto Sans\t"), Some("Noto Sans".to_string()));
        assert_eq!(proportional_answer("Cantarell"), Some("Cantarell".to_string()));
        assert_eq!(proportional_answer("Maple Mono NF CN\t90"), None);
        assert_eq!(proportional_answer("DejaVu Sans Mono\t100"), None);
        assert_eq!(proportional_answer("Terminus\t110"), None);
        assert_eq!(proportional_answer("\t"), None);
        assert_eq!(proportional_answer(""), None);
    }

    /// A font this machine has is used as asked. The substitution is for what
    /// is missing and nothing else.
    #[test]
    fn a_font_that_is_installed_is_used_as_named() {
        let have = families();
        let installed = have.iter().find(|name| *name != UI_FAMILY).expect("some font");
        assert_eq!(&resolve(installed), installed);
    }

    /// The bug this pins: the proposal asks for Calibri, this machine has no
    /// Calibri, and the font matcher answered with a monospace face. The whole
    /// document came out looking like a terminal.
    #[test]
    fn a_missing_font_never_falls_back_to_monospace() {
        for asked in ["Calibri", "Cambria", "Segoe UI", "Some Unknown Face"] {
            let chosen = resolve(asked);
            assert!(
                !chosen.to_lowercase().contains("mono"),
                "{asked} resolved to {chosen}"
            );
            assert!(have(&chosen), "{chosen} is not installed either");
        }
    }

    /// A monospace document stays monospace. The rule that keeps a proposal
    /// out of a terminal font must not put code into a proportional one.
    #[test]
    fn a_missing_monospace_font_stays_monospace() {
        let chosen = resolve("Courier New");
        assert!(
            chosen.to_lowercase().contains("mono") || chosen.to_lowercase().contains("courier"),
            "Courier New resolved to {chosen}"
        );
    }

    /// Whatever comes back is a font this machine actually has, or there was
    /// no point substituting at all.
    #[test]
    fn a_substitute_is_always_something_installed() {
        for asked in ["Calibri", "Times New Roman", "Verdana", "Wingdings 3", ""] {
            let chosen = resolve(asked);
            assert!(!chosen.is_empty(), "{asked} resolved to nothing");
            assert!(have(&chosen) || chosen == "sans-serif", "{asked} -> {chosen}");
        }
    }
}
