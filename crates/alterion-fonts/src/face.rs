//! A downloaded file, checked before it is kept: its name is safe to put in a
//! path, and its bytes are a font.
//!
//! A server that answers with an error page, a truncated transfer or a file
//! that is not what it claims to be is caught here, before anything is written
//! to disk or handed to a text system.

use skrifa::MetadataProvider;
use skrifa::raw::{FileRef, FontRef, TableProvider};
use skrifa::string::StringId;

/// A font file that has been read and checked.
#[derive(Clone, Debug)]
pub struct FontFile {
    /// The name it is written under, checked by [`safe_file_name`].
    pub file_name: String,
    pub bytes: Vec<u8>,
    /// The families its faces belong to, as their name tables say, once each.
    pub families: Vec<String>,
}

impl FontFile {
    /// Check a downloaded file. Refused unless the name is a plain file name
    /// with a font extension and the bytes read as a font.
    pub fn read(file_name: &str, bytes: Vec<u8>) -> Result<FontFile, String> {
        let file_name = safe_file_name(file_name)?.to_string();
        let families = families_in(&bytes).map_err(|why| format!("{file_name} is not a usable font: {why}"))?;
        Ok(FontFile { file_name, bytes, families })
    }
}

/// The file extensions kept. Web font wrappers (WOFF, WOFF2) are not: a
/// desktop text system wants the font itself.
const EXTENSIONS: [&str; 3] = [".ttf", ".otf", ".ttc"];

/// Names Windows keeps for devices, which no file may have whatever follows
/// the dot.
const RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1",
    "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// A file name as a server gave it, accepted only if it can be joined to a
/// folder without leaving that folder or meaning anything but a file in it.
///
/// No separators of either kind, no drive or stream colon, no `..`, nothing
/// starting with a dot, no control characters, not one of Windows's device
/// names, at most 200 bytes, and ending in a font extension.
pub fn safe_file_name(name: &str) -> Result<&str, String> {
    let refuse = |why: &str| Err(format!("The file name {name:?} was refused: {why}."));
    if name.is_empty() || name.len() > 200 {
        return refuse("it is empty or too long");
    }
    if name.contains(['/', '\\', ':']) {
        return refuse("it names a folder or a drive");
    }
    if name.contains("..") || name.starts_with('.') {
        return refuse("it could reach outside the font folder");
    }
    if name.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*')) {
        return refuse("it has characters a file name may not");
    }
    if name.ends_with([' ', '.']) || name.starts_with(' ') {
        return refuse("it starts or ends with a space or a dot");
    }
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default();
    if RESERVED.contains(&stem) {
        return refuse("Windows keeps that name for a device");
    }
    if !EXTENSIONS.iter().any(|extension| lower.ends_with(extension)) {
        return refuse("it is not a TrueType or OpenType font file");
    }
    Ok(name)
}

/// A family name made fit to be a folder: letters, digits, spaces, hyphens
/// and underscores, trimmed, and never empty.
pub fn folder_name(family: &str) -> String {
    let kept: String = family
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .collect();
    let kept = kept.trim().trim_start_matches(['-', '_']).to_string();
    if kept.is_empty() { "Font".to_string() } else { kept.chars().take(80).collect() }
}

/// The families the faces in a file belong to, or why it is not a font.
///
/// Every face has to have the tables a text system cannot draw without: a
/// header, a glyph count above zero, a character map, a name, and outlines
/// (TrueType or CFF).
pub fn families_in(bytes: &[u8]) -> Result<Vec<String>, String> {
    // The first four bytes say what kind of file it is. Anything else, an
    // HTML error page or an archive, stops here.
    let magic = bytes.get(..4).ok_or("the file is empty")?;
    let known: [&[u8]; 4] = [&[0, 1, 0, 0], b"OTTO", b"true", b"ttcf"];
    if !known.contains(&magic) {
        return Err("it does not start like a TrueType or OpenType font".into());
    }
    let file = FileRef::new(bytes).map_err(|why| format!("it could not be read ({why})"))?;
    let mut families = Vec::new();
    let mut faces = 0;
    for face in file.fonts() {
        let face = face.map_err(|why| format!("a face in it could not be read ({why})"))?;
        let family = check(&face)?;
        if !families.contains(&family) {
            families.push(family);
        }
        faces += 1;
    }
    if faces == 0 {
        return Err("it holds no faces".into());
    }
    Ok(families)
}

/// One face's family name, once it is known to be drawable.
fn check(face: &FontRef) -> Result<String, String> {
    face.head().map_err(|why| format!("it has no usable header ({why})"))?;
    let glyphs = face.maxp().map_err(|why| format!("it has no glyph count ({why})"))?.num_glyphs();
    if glyphs == 0 {
        return Err("it has no glyphs".into());
    }
    face.cmap().map_err(|why| format!("it has no character map ({why})"))?;
    let outlines = (face.glyf().is_ok() && face.loca(None).is_ok()) || face.cff().is_ok() || face.cff2().is_ok();
    if !outlines {
        return Err("it has no outlines".into());
    }
    let name = |id| {
        face.localized_strings(id)
            .english_or_first()
            .map(|name| name.to_string())
            .filter(|name| !name.trim().is_empty())
    };
    name(StringId::TYPOGRAPHIC_FAMILY_NAME)
        .or_else(|| name(StringId::FAMILY_NAME))
        .map(|name| name.trim().to_string())
        .ok_or_else(|| "it has no family name".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real font: the Inter the shell carries.
    const INTER: &[u8] = include_bytes!("../../alterion-open-app-shell/assets/fonts/InterVariable.ttf");

    #[test]
    fn a_font_is_read_and_named() {
        assert_eq!(families_in(INTER).expect("Inter reads"), ["Inter Variable"]);
        let file = FontFile::read("InterVariable.ttf", INTER.to_vec()).expect("kept");
        assert_eq!(file.families, ["Inter Variable"]);
    }

    #[test]
    fn bytes_that_are_not_a_font_are_refused() {
        let html = b"<!DOCTYPE html><html><body>404: Not Found</body></html>".to_vec();
        assert!(FontFile::read("Carlito-Regular.ttf", html).is_err());
        assert!(families_in(b"").is_err());
        assert!(families_in(b"PK\x03\x04 a zip archive").is_err());
        assert!(families_in(b"wOFF0000 a web font").is_err());
        // Right magic, nothing behind it.
        assert!(families_in(&[0, 1, 0, 0, 0, 0]).is_err());
        assert!(families_in(b"OTTO").is_err());
        // A real font cut short in transfer.
        assert!(families_in(&INTER[..200]).is_err());
    }

    #[test]
    fn plain_font_file_names_are_accepted() {
        for name in ["Carlito-Regular.ttf", "Inter[opsz,wght].ttf", "NotoSans-Italic[wdth,wght].TTF", "Font.otf"] {
            assert_eq!(safe_file_name(name), Ok(name));
        }
    }

    #[test]
    fn file_names_that_could_escape_or_mislead_are_refused() {
        for name in [
            "",
            "../evil.ttf",
            "..\\evil.ttf",
            "a/b.ttf",
            "a\\b.ttf",
            "C:evil.ttf",
            "font.ttf:stream",
            "..",
            ".hidden.ttf",
            "fo..nt.ttf",
            "nul.ttf",
            "COM1.otf",
            "font.ttf ",
            "font.ttf.",
            "font\0.ttf",
            "font\n.ttf",
            "font?.ttf",
            "font.exe",
            "font.ttf.sh",
            "font.woff2",
        ] {
            assert!(safe_file_name(name).is_err(), "{name:?} was accepted");
        }
        assert!(safe_file_name(&format!("{}.ttf", "a".repeat(300))).is_err());
    }

    #[test]
    fn family_folders_have_no_path_in_them() {
        assert_eq!(folder_name("Carlito"), "Carlito");
        assert_eq!(folder_name("Noto Sans"), "Noto Sans");
        assert_eq!(folder_name("../../etc"), "etc");
        assert_eq!(folder_name("a/b\\c:d"), "abcd");
        assert_eq!(folder_name("..."), "Font");
        assert_eq!(folder_name(""), "Font");
    }
}
