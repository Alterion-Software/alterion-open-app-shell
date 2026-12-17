//! The tools each application offers, described for the assistant.
//!
//! Only descriptions: names, what each does, and the JSON schema of its
//! arguments. The application carries the tools out; the bridge lists them
//! and passes calls through. Keeping the list here rather than asking the
//! running application for it means the assistant sees the tools even before
//! the application is started, which is when it most needs `open_app`.

pub mod docs;
pub mod project;

use serde_json::{Value, json};

/// One tool, as the assistant is told about it.
#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// The JSON schema of the arguments object.
    pub schema: Value,
    /// Reads only. Lets a client run it without asking the user each time.
    pub read_only: bool,
    /// May remove or overwrite something.
    pub destructive: bool,
    /// Carried out by the bridge itself rather than passed to the application.
    pub local: bool,
}

impl ToolSpec {
    pub fn read(name: &'static str, title: &'static str, description: &'static str, schema: Value) -> Self {
        ToolSpec { name, title, description, schema, read_only: true, destructive: false, local: false }
    }

    pub fn edit(name: &'static str, title: &'static str, description: &'static str, schema: Value) -> Self {
        ToolSpec { name, title, description, schema, read_only: false, destructive: false, local: false }
    }

    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    fn local(mut self) -> Self {
        self.local = true;
        self
    }
}

/// An object schema with the given properties, some of them required, and
/// nothing else allowed.
pub fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

/// The tools every application has, whatever it edits.
///
/// `wait_for_changes` is answered by the endpoint from the event stream and
/// `open_app` by the bridge, so neither needs anything from the application's
/// own tool set.
pub fn common() -> Vec<ToolSpec> {
    vec![
        ToolSpec::read(
            "wait_for_changes",
            "Wait for the user's changes",
            "Long poll for what the user has done in the application since a cursor: edits to the plan (each with who made it and a one line summary, and the tasks added, changed or removed), selection changes, and files opened or saved. Your own edits are not reported back to you. Call it with no `since` to get the current cursor (it waits for the next change, up to the timeout), then pass the returned `cursor` as `since` next time. If `missed` is true, changes were dropped from the history kept: read the plan again. If `more` is true, call again at once.",
            object(
                json!({
                    "since": {"type": "integer", "minimum": 0, "description": "The cursor from the last answer. Leave out to start from now."},
                    "timeout_seconds": {"type": "number", "minimum": 0, "maximum": 300, "description": "How long to wait when nothing has happened yet. Default 30, at most 300. 0 answers at once."}
                }),
                &[],
            ),
        ),
        ToolSpec::edit(
            "open_app",
            "Open the application",
            "Start the application if it is not running, optionally opening a file, and wait until it is ready. When it is already running and a file is given, the file is handed to the open window. The user then has to allow access in the window the first time.",
            object(
                json!({
                    "file": {"type": "string", "description": "Absolute path of a file to open."}
                }),
                &[],
            ),
        )
        .local(),
    ]
}
