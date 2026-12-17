//! `open_app`: start the application, or hand a file to the one running.
//!
//! The application is started through its launcher, the same program the
//! desktop menu entry runs, so it gets its splash, its single instance check
//! and its update handshake exactly as if the user had started it. When it is
//! already running the launcher hands the file over to the open window and
//! exits, which is also exactly what happens when the user double clicks one.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use alterion_mcp_base::apps::AppIdentity;
use alterion_mcp_base::{ToolError, ticket};
use serde_json::{Value, json};

use crate::bridge::Link;

/// How long to wait for a freshly started application to be listening. A
/// cold start shows a splash and reads fonts first.
const START_PATIENCE: Duration = Duration::from_secs(45);

/// Start the application if need be, and report whether it can be reached.
pub async fn open_app(app: &'static AppIdentity, link: &std::sync::Arc<Link>, args: &Value) -> Result<Value, ToolError> {
    let file = match args.get("file") {
        None | Some(Value::Null) => None,
        Some(Value::String(path)) => {
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                return Err(ToolError::invalid("file must be an absolute path."));
            }
            if !path.is_file() {
                return Err(ToolError::not_found(format!("There is no file at {}.", path.display())));
            }
            Some(path)
        }
        Some(_) => return Err(ToolError::invalid("file must be a path, as text.")),
    };

    let running = {
        let link = std::sync::Arc::clone(link);
        tokio::task::spawn_blocking(move || link.client().is_ok()).await.unwrap_or(false)
    };
    if running && file.is_none() {
        return Ok(json!({"running": true, "started": false, "message": format!("{} is already running.", app.name)}));
    }

    let launcher = launcher_path(app);
    let mut command = std::process::Command::new(&launcher);
    if let Some(file) = &file {
        command.arg(file);
    }
    // The launcher must not write into the protocol stream, and it outlives
    // this call, so it gets no stdio of ours at all.
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    command
        .spawn()
        .map_err(|why| ToolError::new("failed", format!("Could not start {} ({}): {why}", app.name, launcher.display())))?;

    if running {
        return Ok(json!({"running": true, "started": false, "message": "The file was handed to the open window."}));
    }

    // Wait for a ticket that answers. The old ticket of an application that
    // has gone names a dead port, so "the file exists" is not enough.
    let deadline = Instant::now() + START_PATIENCE;
    let path = app.ticket_path();
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let answering = path.as_deref().and_then(ticket::read).is_some_and(|ticket| listening(ticket.port));
        if answering {
            return Ok(json!({
                "running": true,
                "started": true,
                "message": format!("{} has started. The first call asks the user to allow access in its window.", app.name)
            }));
        }
    }
    Err(ToolError::new(
        "timeout",
        format!("{} was started but is not answering yet. Wait a moment and try a tool again.", app.name),
    ))
}

/// Whether something is listening on a loopback port. Connecting and hanging
/// up without a greeting is harmless: the endpoint drops it unanswered.
fn listening(port: u16) -> bool {
    let address = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
    std::net::TcpStream::connect_timeout(&address, Duration::from_millis(300)).is_ok()
}

/// The launcher beside this program, which is where every package puts it,
/// or else whatever the `PATH` finds.
fn launcher_path(app: &AppIdentity) -> PathBuf {
    let name = format!("{}{}", app.launcher, std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .map(|dir| dir.join(&name))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}
