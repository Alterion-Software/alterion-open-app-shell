//! Fonts a document names that this machine does not have, and getting them.
//!
//! Shared by every Alterion application and free of gpui, so a renderer on a
//! server can use the catalogue and the installer too. The pieces, in the
//! order a download goes through them:
//!
//! - [`catalogue`]: what may be offered for a name. A Google Fonts family
//!   under its own name, a free substitute for a Microsoft font that cannot
//!   be redistributed, or nothing, with the reason.
//! - [`fetch`]: the download. HTTPS to a fixed list of hosts only, a size cap
//!   per family, timeouts, and no redirect that leaves the list.
//! - [`face`]: every file is read as a font before it is kept, and its file
//!   name is checked before it becomes part of a path.
//! - [`install`]: into the current user's own font folder, no administrator
//!   needed.
//!
//! Nothing here runs anything it downloaded, and nothing touches the network
//! unless an application calls [`fetch::download`], which it does only when
//! somebody asks for a font, and off its interface thread.

pub mod catalogue;
pub mod face;
#[cfg(feature = "net")]
pub mod fetch;
pub mod install;

pub use catalogue::{Family, Kind, Licence, Offer};
pub use face::FontFile;
