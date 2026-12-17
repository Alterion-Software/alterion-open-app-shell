//! `alterion-mcp`: the bridge between an AI assistant and a running Alterion
//! application.
//!
//! The assistant's client starts this program and speaks the Model Context
//! Protocol to it over stdin and stdout. This program speaks the line protocol
//! in `alterion-mcp-base` to the application, over a loopback socket, with the
//! token from the application's ticket file. It holds no state of its own
//! beyond the connection: the plan, the undo history and the change log all
//! stay in the application, where the user can see them.
//!
//! ```text
//!   alterion-mcp project
//! ```
//!
//! Nothing is ever written to stdout except protocol messages, because stdout
//! is the protocol. Diagnostics go to stderr, which MCP clients show in their
//! logs.

mod bridge;
mod launch;

use rmcp::ServiceExt;

#[tokio::main]
async fn main() {
    let mut arguments = std::env::args().skip(1);
    let key = arguments.next().unwrap_or_else(|| "project".into());
    if matches!(key.as_str(), "-h" | "--help" | "help") {
        eprintln!("usage: alterion-mcp <app>\n\nSpeaks the Model Context Protocol on stdin and stdout for a running Alterion application.\nApplications: {}", known());
        return;
    }
    let Some(app) = alterion_mcp_base::apps::by_key(&key) else {
        eprintln!("alterion-mcp: no application called {key:?}. Known: {}", known());
        std::process::exit(2);
    };
    let server = bridge::Bridge::new(app);
    match server.serve(rmcp::transport::stdio()).await {
        Ok(running) => {
            if let Err(why) = running.waiting().await {
                eprintln!("alterion-mcp: the session ended with an error: {why}");
            }
        }
        Err(why) => {
            eprintln!("alterion-mcp: could not start the session: {why}");
            std::process::exit(1);
        }
    }
}

fn known() -> String {
    alterion_mcp_base::apps::ALL.iter().map(|app| app.key).collect::<Vec<_>>().join(", ")
}
