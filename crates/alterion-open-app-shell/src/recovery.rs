//! Keeping unsaved work through a crash, a kill, or a forgotten window.
//!
//! Saving is something a person has to remember to do, and the moments when
//! they most need the document back are exactly the ones where they were never
//! asked: a crash, a power cut, `kill -9`, a compositor restart. So the
//! document is written to a snapshot beside the settings on a timer, entirely
//! separately from wherever the user saves it, and that snapshot is offered
//! back on the next start.
//!
//! A snapshot is not a save. It never touches the user's file, it is not what
//! Save As writes, and accepting one leaves the document unsaved so that the
//! user still chooses where it lands. Its only job is that nothing is ever
//! lost between one save and the next.
//!
//! The mechanism is the shell's; what a snapshot holds and how it is written
//! is the application's, through [`Snapshot`].

use std::path::{Path, PathBuf};

/// A document the application can snapshot.
pub trait Snapshot {
    /// The ending a snapshot is written with, which is also how one is
    /// recognised: `xlsx`.
    const EXTENSION: &'static str;
    /// What a document that was never saved is called when it is offered back.
    const UNTITLED: &'static str;

    /// Write the document to `path`.
    fn write_to(&self, path: &Path) -> Result<(), String>;

    /// Whether the file at `path` opens as a document.
    fn opens(path: &Path) -> bool;

    /// What the document at `path` calls itself, for asking about it. `None`,
    /// the default, names it after the file it came from.
    fn name_of(_path: &Path) -> Option<String> {
        None
    }
}

/// How long between snapshots while there is unsaved work.
///
/// Short enough that a crash costs little, long enough that a large document
/// is not being serialised constantly. Nothing is written at all while the
/// document is unchanged.
pub const INTERVAL_SECONDS: u64 = 30;

/// Where snapshots live: beside the other application state, not beside the
/// user's documents, so a recovery file never turns up among them.
fn directory() -> Option<PathBuf> {
    let base = crate::settings::config_root()?;
    Some(base.join("recovery"))
}

/// This session's snapshot, named for the process that owns it.
///
/// Naming it after the process is what lets a later start tell a snapshot left
/// by a crash from one belonging to a copy of the application that is still
/// running, so two open windows never offer each other's work back.
fn snapshot_path<S: Snapshot>() -> Option<PathBuf> {
    Some(directory()?.join(format!("session-{}.{}", session_id(), S::EXTENSION)))
}

/// What names this session's snapshot: the process id on the desktop. A
/// browser tab has no process id of its own to give, so it draws a number
/// once instead.
#[cfg(not(target_family = "wasm"))]
fn session_id() -> u32 {
    std::process::id()
}

#[cfg(target_family = "wasm")]
fn session_id() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| {
        let mut bytes = [0u8; 4];
        let _ = getrandom::fill(&mut bytes);
        u32::from_le_bytes(bytes) | 1
    })
}

/// Where the document came from, remembered alongside the snapshot.
fn origin_path(snapshot: &Path) -> PathBuf {
    snapshot.with_extension("origin")
}

/// A snapshot left behind by a session that did not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovered {
    /// The snapshot itself.
    pub snapshot: PathBuf,
    /// The file the document had been opened from, if it had one.
    pub origin: Option<PathBuf>,
    /// What the document was called, for the sake of asking about it.
    pub name: String,
}

/// Write the document to this session's snapshot.
///
/// Failures are deliberately quiet. This runs on a timer behind the user's
/// back, and a warning about a snapshot they did not ask for would interrupt
/// work to report something that has not gone wrong from their point of view.
/// The next tick tries again.
pub fn write<S: Snapshot>(document: &S, origin: Option<&Path>) {
    let Some(path) = snapshot_path::<S>() else { return };
    let Some(parent) = path.parent() else { return };
    if alterion_fs::create_dir_all(parent).is_err() {
        return;
    }

    if document.write_to(&path).is_err() {
        return;
    }
    // Only once the document itself is safely down is it worth recording
    // where it came from, so the two can never disagree.
    match origin {
        Some(origin) => {
            let _ = alterion_fs::write(origin_path(&path), origin.to_string_lossy().as_bytes());
        }
        None => {
            let _ = alterion_fs::remove_file(origin_path(&path));
        }
    }
}

/// Drop this session's snapshot, once there is nothing left to recover.
pub fn discard<S: Snapshot>() {
    let Some(path) = snapshot_path::<S>() else { return };
    let _ = alterion_fs::remove_file(&path);
    let _ = alterion_fs::remove_file(origin_path(&path));
}

/// Whether a process is still running.
///
/// A snapshot belonging to a live process is another open window's work in
/// progress, not something to offer back.
#[cfg(target_os = "linux")]
fn is_running(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(not(target_os = "linux"))]
fn is_running(_pid: u32) -> bool {
    // Without a cheap way to ask, assume the session has gone. A snapshot is
    // only ever offered, never applied on its own, so the cost of being wrong
    // is a question the user can decline.
    false
}

/// Pull the process id back out of a snapshot's name.
fn pid_of(path: &Path) -> Option<u32> {
    path.file_stem()?
        .to_string_lossy()
        .strip_prefix("session-")?
        .parse()
        .ok()
}

/// Find work left behind by sessions that never finished.
pub fn find_abandoned<S: Snapshot>() -> Vec<Recovered> {
    let Some(dir) = directory() else {
        return Vec::new();
    };
    let Ok(entries) = alterion_fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some(S::EXTENSION) {
            continue;
        }
        // Our own snapshot, and those of other running copies, are not lost.
        match pid_of(&path) {
            Some(pid) if pid == session_id() || is_running(pid) => continue,
            Some(_) => {}
            None => continue,
        }

        // A snapshot that will not open is worse than none: offering it would
        // promise work back and then fail to produce it.
        if !S::opens(&path) {
            let _ = alterion_fs::remove_file(&path);
            let _ = alterion_fs::remove_file(origin_path(&path));
            continue;
        }

        let origin = alterion_fs::read_to_string(origin_path(&path))
            .ok()
            .map(|text| PathBuf::from(text.trim()))
            .filter(|p| !p.as_os_str().is_empty());

        let name = S::name_of(&path).unwrap_or_else(|| {
            origin
                .as_ref()
                .and_then(|origin| origin.file_name())
                .map_or_else(|| S::UNTITLED.to_string(), |name| name.to_string_lossy().into_owned())
        });
        found.push(Recovered { snapshot: path, origin, name });
    }

    found
}

/// Forget a snapshot the user has decided against, or has already taken back.
pub fn clear(snapshot: &Path) {
    let _ = alterion_fs::remove_file(snapshot);
    let _ = alterion_fs::remove_file(origin_path(snapshot));
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Note;

    impl Snapshot for Note {
        const EXTENSION: &'static str = "xlsx";
        const UNTITLED: &'static str = "Untitled note";

        fn write_to(&self, path: &Path) -> Result<(), String> {
            alterion_fs::write(path, b"note").map_err(|why| why.to_string())
        }

        fn opens(path: &Path) -> bool {
            alterion_fs::read(path).is_ok_and(|bytes| bytes == b"note")
        }
    }

    #[test]
    fn a_snapshot_is_named_for_the_session_that_owns_it() {
        // Two copies of the application running at once must not offer each
        // other's work back as though it had been lost.
        let path = snapshot_path::<Note>().expect("a config directory");
        assert_eq!(pid_of(&path), Some(std::process::id()));
    }

    #[test]
    fn a_name_without_a_session_is_not_treated_as_a_snapshot() {
        assert_eq!(pid_of(Path::new("/tmp/notes.xlsx")), None);
        assert_eq!(pid_of(Path::new("/tmp/session-abc.xlsx")), None);
    }

    #[test]
    fn the_origin_sits_beside_the_snapshot() {
        let snapshot = PathBuf::from("/tmp/session-42.xlsx");
        assert_eq!(origin_path(&snapshot), PathBuf::from("/tmp/session-42.origin"));
    }

    #[test]
    fn this_sessions_own_work_is_never_offered_back_to_it() {
        // It is not lost; it is on screen.
        let ours = snapshot_path::<Note>().expect("a config directory");
        let pid = pid_of(&ours).expect("a session id");
        assert!(is_running(pid), "the process asking is certainly running");
    }

    #[test]
    fn the_application_decides_what_opens() {
        let dir = std::env::temp_dir().join(format!("alterion-recovery-{}", std::process::id()));
        alterion_fs::create_dir_all(&dir).expect("a directory to work in");
        let path = dir.join("session-1.xlsx");
        Note.write_to(&path).expect("written");
        assert!(Note::opens(&path));
        alterion_fs::write(&path, b"torn").expect("written");
        assert!(!Note::opens(&path));
        let _ = alterion_fs::remove_dir_all(&dir);
    }
}
