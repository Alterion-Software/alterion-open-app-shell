//! The ticket: where a running application listens, and the secret it wants.
//!
//! Written by the application when it starts listening, read by the bridge
//! before it connects. The same idea as the single instance port file, with a
//! token beside the port, because this channel can do far more than hand over
//! a file name: whoever holds the token can read and change the open plan.
//!
//! So the file is the secret's only container, and it is written so that only
//! its owner can read it (mode 0600 on Unix; on Windows the config folder under
//! the profile is already private to the account). It is written whole to a
//! temporary name and renamed into place, so a bridge never reads half of one.

use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// What the ticket file holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    /// Which application wrote it, so a bridge for one application does not
    /// connect to another's endpoint through a misplaced file.
    pub app: String,
    /// The loopback port the endpoint listens on.
    pub port: u16,
    /// The token every connection has to present first.
    pub token: String,
    /// The process that wrote it, for a person reading the file.
    pub pid: u32,
}

/// Write the ticket, readable only by its owner.
pub fn write(path: &Path, ticket: &Ticket) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(ticket).map_err(std::io::Error::other)?;
    let staging = path.with_extension("json.tmp");
    // A stale staging file from a crash may have been made with looser
    // permissions by something else, and opening it would keep them.
    let _ = std::fs::remove_file(&staging);
    {
        let mut file = private_file(&staging)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    std::fs::rename(&staging, path)?;
    tighten(path)
}

/// Read a ticket, if there is one and it is readable.
pub fn read(path: &Path) -> Option<Ticket> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Remove the ticket, if it is still the one this process wrote.
///
/// A second copy of the application may have taken over the file since, and
/// its ticket must not be removed from under it.
pub fn withdraw(path: &Path, port: u16) {
    if read(path).is_some_and(|ticket| ticket.port == port && ticket.pid == std::process::id()) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(unix)]
fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

#[cfg(not(unix))]
fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().write(true).create_new(true).open(path)
}

/// Make sure the file ends up owner only, whatever umask or earlier file it
/// met on the way.
#[cfg(unix)]
fn tighten(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn tighten(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("alterion-mcp-ticket-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a folder to work in");
        dir
    }

    #[test]
    fn a_ticket_reads_back_as_written() {
        let dir = scratch("round");
        let path = dir.join("mcp.json");
        let ticket = Ticket { app: "project".into(), port: 41234, token: "ab".repeat(32), pid: std::process::id() };
        write(&path, &ticket).expect("written");
        assert_eq!(read(&path), Some(ticket.clone()));

        // Withdrawn only by the process and port that wrote it.
        withdraw(&path, 1);
        assert!(path.exists());
        withdraw(&path, ticket.port);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_the_ticket() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("mode");
        let path = dir.join("mcp.json");
        // An earlier file left world readable must not keep that mode.
        std::fs::write(&path, "{}").expect("an old file");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("loosened");
        let ticket = Ticket { app: "project".into(), port: 1, token: "00".repeat(32), pid: 1 };
        write(&path, &ticket).expect("written");
        let mode = std::fs::metadata(&path).expect("there").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
