//! Downloading the fonts a document names that this machine lacks.
//!
//! The catalogue (what may be offered for a name, under what licence), the
//! allow-listed HTTPS fetch, the font check and the per-user install are the
//! `alterion-fonts` crate, re-exported here; it has no gpui in it, so an
//! application not yet on the shell (Open Docs) uses it directly. What this
//! module adds is the interface's side: the download as one job for
//! [`crate::background::off_thread`], and handing what it installed to gpui so
//! the running application draws with it at once.
//!
//! An application then throws away whatever it measured text with before,
//! and lays its document out again.

pub use alterion_fonts::{FontFile, Kind, Licence, Offer, catalogue, face, fetch, install};

/// Download one family and install it for this user. Blocking network and
/// disk work: run it through [`crate::background::off_thread`].
///
/// Installed under the family name its files carry, which is the name the
/// text system will know it by, rather than however the document spelled it.
pub fn fetch_and_install(family: &catalogue::Family) -> Result<install::Installed, String> {
    let files = fetch::download(&fetch::Https::default(), family, &mut |_| {})?;
    let name = files
        .first()
        .and_then(|file| file.families.first())
        .cloned()
        .unwrap_or_else(|| family.name.clone());
    install::install(&name, files)
}

/// Hand fonts just installed to gpui's text system, and redraw every window.
pub fn load(files: &[FontFile], cx: &mut gpui::App) {
    let bytes = files.iter().map(|file| std::borrow::Cow::Owned(file.bytes.clone())).collect();
    if let Err(why) = cx.text_system().add_fonts(bytes) {
        crate::applog::applog!("fonts: a downloaded font could not be registered: {why}");
    }
    cx.refresh_windows();
}
