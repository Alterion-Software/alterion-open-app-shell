//! ureq's blocking client, as far as the Alterion applications use it, for the
//! browser.
//!
//! A browser has no sockets for a program to open. What it does have is
//! `XMLHttpRequest`, which can still be asked to wait for its answer, and the
//! applications already make every call off the interface's thread through
//! `alterion_shell::background::off_thread`, which in the browser build runs
//! the call where it stands. So the call sites keep their shape and the
//! browser does the networking: TLS, redirects and certificates included.
//!
//! What a blocking browser request cannot do is noted where it matters: it
//! follows redirects itself, it cannot time out, and a cross origin answer is
//! only readable when the server allows it (CORS). A refused or unreachable
//! request comes back as [`Error::ConnectionFailed`].
//!
//! On the desktop this crate is ureq, re-exported, and none of the rest of it
//! is compiled.

#[cfg(not(target_family = "wasm"))]
pub use real_ureq::*;

#[cfg(target_family = "wasm")]
mod web;
#[cfg(target_family = "wasm")]
pub use web::*;
