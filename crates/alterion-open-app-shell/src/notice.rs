//! Saying that a file was written, where the person is looking.
//!
//! A save from the File menu used to report itself in the status bar, which
//! the File menu covers. The file was written and nothing on screen said so,
//! which reads exactly like a save that did nothing. [`Saved`] is the one
//! record of "this file was just written", and [`saved_toast`] draws it as a
//! card over whatever is on screen, the File menu included, with the two
//! things people do next: open the file, or find it.

use std::path::{Path, PathBuf};
use std::time::Duration;
use web_time::Instant;

use gpui::{App, Div, FontWeight, SharedString, Window, div, prelude::*, px};

use crate::controls::Button;
use crate::theme::ActiveTheme;

/// How long a Save button reads "Saved" after it worked.
pub const SAVED_FLASH: Duration = Duration::from_secs(2);

/// How long the card stays up when nobody closes it.
pub const TOAST_LIFETIME: Duration = Duration::from_secs(10);

/// A file that was just written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub path: PathBuf,
    /// When it was written. Also what tells one save from the next, so the
    /// timer that takes the card down takes down only its own.
    pub at: Instant,
}

impl Saved {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), at: Instant::now() }
    }

    /// The file's own name, which is what the card leads with: the folder
    /// is the person's choice and they already know it.
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    /// Whether a Save button should still be showing its tick.
    pub fn is_fresh(&self) -> bool {
        self.at.elapsed() < SAVED_FLASH
    }

    /// Whether the card has been up long enough to go by itself.
    pub fn has_expired(&self) -> bool {
        self.at.elapsed() >= TOAST_LIFETIME
    }
}

/// Redraw every window once `after` has passed, so a tick or a card that
/// depends on the time goes away without waiting for the mouse to move.
pub fn redraw_after(after: Duration, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(after).await;
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// The card saying a file was written, with Open and Show in folder.
///
/// Absolutely placed at the bottom right of its parent, so the parent has to
/// be the window's root (or anything else that covers the window). `dismiss`
/// is the close button.
pub fn saved_toast(
    saved: &Saved,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let c = *cx.colours();
    let name: SharedString = saved.file_name().into();
    let folder: SharedString = saved
        .path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default()
        .into();
    let to_open = saved.path.clone();
    let to_show = saved.path.clone();
    div()
        .absolute()
        .right(px(24.0))
        .bottom(px(24.0))
        .w(px(380.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .p(px(14.0))
        .bg(c.surface)
        .border_1()
        .border_color(c.accent_line)
        .rounded(px(10.0))
        .shadow_lg()
        .occlude()
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(10.0))
                .child(
                    div()
                        .size(px(28.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(999.0))
                        .bg(c.accent)
                        .child(crate::icons::icon("check", 16.0, cx).text_color(c.on_accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.ink)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(SharedString::from(format!("Saved {name}"))),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(c.ink_faint)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(folder),
                        ),
                )
                .child(
                    Button::icon_only("saved-toast-close", "x")
                        .tooltip("Close")
                        .on_click(move |_, window, cx| dismiss(window, cx)),
                ),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .child(
                    // In the browser the file is on the page's own disk, and
                    // what a person wants from it there is a copy on theirs.
                    Button::new("saved-toast-reveal", if cfg!(target_family = "wasm") { "Download" } else { "Show in folder" })
                        .icon("folder-open")
                        .on_click(move |_, _, _| report("show", &to_show, show_in_folder(&to_show))),
                )
                .child(
                    Button::new("saved-toast-open", "Open")
                        .primary()
                        .icon("open")
                        .on_click(move |_, _, _| report("open", &to_open, open(&to_open))),
                ),
        )
}

/// A file opener that failed is worth a line in the log and nothing more: the
/// file is written either way, and the card already said where.
fn report(what: &str, path: &Path, outcome: std::io::Result<()>) {
    if let Err(error) = outcome {
        log::warn!("could not {what} {}: {error}", path.display());
    }
}

/// Open a file in whatever the desktop opens that kind of file with.
#[cfg(not(target_family = "wasm"))]
pub fn open(path: &Path) -> std::io::Result<()> {
    desktop_open(path.as_os_str(), false)
}

/// Show the file in the file manager: selected where the platform can do
/// that, otherwise its folder opened.
/// In the browser: a page, a PDF or a picture opens in a tab of its own;
/// anything else is downloaded, which is what opening it means there.
#[cfg(target_family = "wasm")]
pub fn open(path: &Path) -> std::io::Result<()> {
    crate::web::open_file(path).map_err(std::io::Error::other)
}

/// In the browser: download the file from the page's disk.
#[cfg(target_family = "wasm")]
pub fn show_in_folder(path: &Path) -> std::io::Result<()> {
    crate::web::download_file(path).map_err(std::io::Error::other)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub fn show_in_folder(path: &Path) -> std::io::Result<()> {
    desktop_open(path.as_os_str(), true)
}

/// Show the file in the file manager: selected where the desktop can do
/// that, otherwise its folder opened.
#[cfg(not(any(target_os = "windows", target_os = "macos", target_family = "wasm")))]
pub fn show_in_folder(path: &Path) -> std::io::Result<()> {
    // The freedesktop file manager interface selects the file; not every
    // desktop has it, and then the folder is what can be shown.
    if select_over_dbus(path) {
        return Ok(());
    }
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    desktop_open(folder.as_os_str(), false)
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_family = "wasm")))]
fn select_over_dbus(path: &Path) -> bool {
    use std::process::{Command, Stdio};

    use crate::quiet::Quiet;

    let Ok(absolute) = alterion_fs::canonicalize(path) else {
        return false;
    };
    let uri = format!("file://{}", absolute.display());
    Command::new("dbus-send")
        .quiet()
        .args([
            "--session",
            "--print-reply",
            "--dest=org.freedesktop.FileManager1",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(format!("array:string:{uri}"))
        .arg("string:")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Hand a path to the desktop's opener. `select` asks the file manager to
/// show the file selected in its folder rather than to open it, where the
/// platform's opener has a way to say so.
#[cfg(not(target_family = "wasm"))]
fn desktop_open(target: &std::ffi::OsStr, select: bool) -> std::io::Result<()> {
    use std::process::{Command, Stdio};

    use crate::quiet::Quiet;

    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("explorer.exe");
        if select {
            let mut argument = std::ffi::OsString::from("/select,");
            argument.push(target);
            command.arg(argument);
        } else {
            command.arg(target);
        }
        command
    };

    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        if select {
            command.arg("-R");
        }
        command.arg(target);
        command
    };

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut command = {
        let _ = select;
        let mut command = Command::new("xdg-open");
        command.arg(target);
        command
    };

    command
        .quiet()
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_leads_with_the_file_name() {
        let saved = Saved::new("/home/someone/Documents/Plan.pdf");
        assert_eq!(saved.file_name(), "Plan.pdf");
    }

    #[test]
    fn a_new_save_is_fresh_and_has_not_expired() {
        let saved = Saved::new("plan.pdf");
        assert!(saved.is_fresh());
        assert!(!saved.has_expired());
    }

    #[test]
    fn an_old_save_is_neither_fresh_nor_kept() {
        let saved = Saved { path: "plan.pdf".into(), at: Instant::now() - TOAST_LIFETIME };
        assert!(!saved.is_fresh());
        assert!(saved.has_expired());
    }
}
