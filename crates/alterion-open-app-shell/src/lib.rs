//! The shared base of the Alterion office applications.
//!
//! Every application (Open Project, Open Docs, Open Sheets, Open Deck) is the
//! same shell around a different editor: the same title bar and window
//! buttons, theme, icons, text inputs and menus, the same ribbon and File menu
//! frames, the same account, update, handoff, crash recovery and settings
//! machinery, and the same splash launcher. This crate is that shell, written
//! once. An application names itself in an [`identity::AppIdentity`], hands it
//! to [`identity::init`] first thing in `main`, and supplies only what is its
//! own: the editor, its ribbon tabs, its File menu pages and its dialogs.
//!
//! See `README.md` at the repository root for how an application uses it.

pub mod applog;
pub mod background;
pub mod backstage;
pub mod brand;
pub mod chrome;
pub mod colour_picker;
pub mod controls;
pub mod dialogs;
pub mod floating;
pub mod font_download;
pub mod fontlist;
pub mod fonts;
pub mod handoff;
pub mod icons;
pub mod identity;
pub mod keymap;
pub mod launcher;
pub mod net;
pub mod notice;
pub mod preview;
pub mod quiet;
pub mod recovery;
pub mod ribbon;
pub mod settings;
pub mod theme;
pub mod updates;
pub mod viewport;
pub mod welcome;

/// What the browser build stands on: the page's storage and windows.
#[cfg(target_family = "wasm")]
pub mod web;

#[cfg(feature = "cloud")]
pub mod cloud;
#[cfg(feature = "print")]
pub mod spooler;

/// The MCP base: the wire format, the per-application catalogue and the
/// socket an application's bridge reaches it on.
#[cfg(feature = "mcp")]
pub use alterion_mcp_base as mcp;
