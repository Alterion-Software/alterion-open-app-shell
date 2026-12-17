//! `std::fs`, as the Alterion applications use it, on every platform they run
//! on.
//!
//! On the desktop this crate is `std::fs`, re-exported: nothing is wrapped and
//! nothing behaves differently. In the browser there is no file system for a
//! program to reach, so this crate keeps one: a tree of folders and files in
//! memory, mirrored into the page's IndexedDB so it is still there on the next
//! visit. Settings, autosave, recovery snapshots, recent files, saved plans
//! and everything else the applications keep by path keep working, under the
//! same paths, without each of them learning about the browser.
//!
//! The browser build calls [`mount`] once, before the application starts, to
//! read the stored disk back into memory. Reads are then synchronous, as they
//! are on the desktop; writes land in memory at once and reach IndexedDB a
//! moment later.

#[cfg(not(target_family = "wasm"))]
pub use std::fs::*;

#[cfg(target_family = "wasm")]
mod web;
#[cfg(target_family = "wasm")]
pub use web::*;

/// Read the stored disk into memory. A no-op on the desktop.
#[cfg(not(target_family = "wasm"))]
pub async fn mount() {}

/// `path.exists()`, asked of this crate's disk. On the desktop it is exactly
/// `Path::exists`; in the browser `Path::exists` would ask a file system the
/// page does not have.
pub fn path_exists(path: impl AsRef<std::path::Path>) -> bool {
    metadata(path).is_ok()
}

/// `path.is_file()`, asked of this crate's disk.
pub fn is_file(path: impl AsRef<std::path::Path>) -> bool {
    metadata(path).is_ok_and(|meta| meta.is_file())
}

/// `path.is_dir()`, asked of this crate's disk.
pub fn is_dir(path: impl AsRef<std::path::Path>) -> bool {
    metadata(path).is_ok_and(|meta| meta.is_dir())
}
