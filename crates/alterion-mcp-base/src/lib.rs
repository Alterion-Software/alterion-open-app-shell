//! What an Alterion application and the AI bridge share.
//!
//! An AI assistant reaches a running application in two hops:
//!
//! ```text
//!   AI client  --stdio, MCP-->  alterion-mcp  --127.0.0.1, token-->  the application
//!                               (the bridge)                         (the endpoint)
//! ```
//!
//! Everything in this crate is the part of that which does not care which
//! application is on the far end: the ticket file that says where the endpoint
//! listens and what its secret is, the line protocol between bridge and
//! endpoint, the consent gate, the stream of edits the planner makes, and the
//! catalogue of tools each application offers. Nothing here knows what a task
//! or a spreadsheet cell is. The applications execute the tools; the bridge
//! only carries them.
//!
//! It is its own crate, with no dependency on any application, because the
//! sibling applications (Open Docs, Open Sheets, Open Deck) will use the same
//! endpoint and the same bridge, each with a tool set of its own.

pub mod apps;
pub mod catalogue;
pub mod client;
pub mod endpoint;
pub mod events;
pub mod secret;
pub mod ticket;
pub mod wire;

pub use apps::AppIdentity;
pub use catalogue::ToolSpec;
pub use endpoint::{Decision, Endpoint, EndpointConfig, Request};
pub use events::{Batch, Event};
pub use wire::ToolError;
