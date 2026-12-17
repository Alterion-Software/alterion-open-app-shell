//! The MCP server: lists the application's tools and passes calls through.
//!
//! The tool list comes from the catalogue in `alterion-mcp-base`, not from the
//! application, so the assistant can see every tool, `open_app` included, while
//! the application is closed. A call is carried to the application as it is;
//! the application checks every argument, because only it knows what a task id
//! refers to, and the bridge would only be guessing.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use alterion_mcp_base::apps::AppIdentity;
use alterion_mcp_base::client::{Client, Connect};
use alterion_mcp_base::{ToolError, ToolSpec, ticket};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, ListResourcesResult,
    ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult,
    Resource, ResourceContents, ServerCapabilities, ServerConfig, SubscriptionFilter, Tool, ToolAnnotations,
};
use rmcp::service::{RequestContext, SubscriptionContext};
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use serde_json::{Value, json};
use tokio::sync::broadcast;

/// How long a call may take, end to end. Covers the endpoint holding a call
/// while the user answers the consent prompt (90 seconds) and the application
/// carrying it out (120), with room to spare, so the bridge never gives up on
/// a call the application may still do.
const CALL_PATIENCE: Duration = Duration::from_secs(240);

/// The connection to the application, made when first needed and made again
/// after it drops.
pub struct Link {
    app: &'static AppIdentity,
    client: Mutex<Option<Arc<Client>>>,
    /// Rung for every event the application pushes, so a subscription can tell
    /// the client the changes resource has moved on.
    changed: broadcast::Sender<()>,
}

impl Link {
    fn new(app: &'static AppIdentity) -> Self {
        Link { app, client: Mutex::new(None), changed: broadcast::channel(64).0 }
    }

    /// The open connection, or a new one from the ticket.
    pub fn client(&self) -> Result<Arc<Client>, ToolError> {
        let mut held = self.client.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(client) = held.as_ref().filter(|client| client.alive()) {
            return Ok(Arc::clone(client));
        }
        *held = None;
        let not_running = || {
            ToolError::new(
                "not_running",
                format!("{} is not running. Call open_app to start it, or ask the user to open it.", self.app.name),
            )
        };
        let ticket = self.app.ticket_path().and_then(|path| ticket::read(&path)).ok_or_else(not_running)?;
        let changed = self.changed.clone();
        let client = Client::connect(&ticket, self.app.key, move |_| {
            let _ = changed.send(());
        })
        .map_err(|why| match why {
            Connect::NotRunning => not_running(),
            Connect::Refused => ToolError::new(
                "refused",
                format!("{} did not accept the connection. If it was restarted, try again; otherwise ask the user to restart it.", self.app.name),
            ),
            Connect::Denied => ToolError::new("consent_denied", "The user declined to let the assistant read or edit their plans in this session."),
            Connect::Off => ToolError::new("consent_off", format!("AI access is turned off in {} Options.", self.app.name)),
        })?;
        let client = Arc::new(client);
        *held = Some(Arc::clone(&client));
        Ok(client)
    }

    /// Carry one call to the application.
    pub fn call(&self, tool: &str, args: Value) -> Result<Value, ToolError> {
        let patience = match tool {
            "wait_for_changes" => {
                let wait = args.get("timeout_seconds").and_then(Value::as_f64).unwrap_or(30.0).clamp(0.0, 300.0);
                Duration::from_secs_f64(wait) + CALL_PATIENCE
            }
            _ => CALL_PATIENCE,
        };
        // Never retried. A call that failed part way may already have been
        // carried out, and doing an edit twice is worse than reporting that
        // the connection dropped.
        self.client()?.call(tool, args, patience)
    }

    /// Forget the connection, so the next call makes a new one.
    pub fn drop_connection(&self) {
        *self.client.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// The server one MCP session talks to.
#[derive(Clone)]
pub struct Bridge {
    app: &'static AppIdentity,
    tools: Arc<Vec<ToolSpec>>,
    link: Arc<Link>,
}

impl Bridge {
    pub fn new(app: &'static AppIdentity) -> Self {
        Bridge { app, tools: Arc::new((app.tools)()), link: Arc::new(Link::new(app)) }
    }

    /// The URI of the resource that reports changes.
    fn changes_uri(&self) -> String {
        format!("alterion://{}/changes", self.app.key)
    }

    async fn carry(&self, tool: String, args: Value) -> Result<Value, ToolError> {
        let link = Arc::clone(&self.link);
        match tokio::task::spawn_blocking(move || link.call(&tool, args)).await {
            Ok(outcome) => outcome,
            Err(_) => Err(ToolError::new("failed", "The bridge lost track of the call.")),
        }
    }
}

/// A tool in the shape MCP lists it.
fn listed(spec: &ToolSpec) -> Tool {
    let schema = match &spec.schema {
        Value::Object(map) => map.clone(),
        _ => serde_json::Map::new(),
    };
    let mut tool = Tool::new(spec.name, spec.description, Arc::new(schema));
    tool.title = Some(spec.title.to_string());
    tool.annotations = Some(
        ToolAnnotations::with_title(spec.title)
            .read_only(spec.read_only)
            .destructive(spec.destructive)
            // Everything here acts on the user's own machine and nowhere else.
            .open_world(false),
    );
    tool
}

/// A tool's outcome as MCP reports it: compact JSON as text, and the same
/// value as structured content when it is an object. A refusal is a tool
/// error the assistant reads, not a protocol error it never sees.
fn reported(outcome: Result<Value, ToolError>) -> CallToolResult {
    match outcome {
        Ok(value) => {
            let mut result = CallToolResult::success(vec![ContentBlock::text(value.to_string())]);
            if value.is_object() {
                result.structured_content = Some(value);
            }
            result
        }
        Err(error) => CallToolResult::error(vec![ContentBlock::text(json!({"error": error.code, "message": error.message}).to_string())]),
    }
}

impl ServerHandler for Bridge {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder().enable_tools().enable_resources().enable_resources_subscribe().build();
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new("alterion-mcp", env!("CARGO_PKG_VERSION")))
            .with_instructions(self.app.guide)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(self.tools.iter().map(listed).collect()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.iter().find(|spec| spec.name == name).map(listed)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let name = request.name.to_string();
        let args = Value::Object(request.arguments.unwrap_or_default());
        let Some(spec) = self.tools.iter().find(|spec| spec.name == name) else {
            return Ok(reported(Err(ToolError::new("unknown_tool", format!("There is no tool called {name}.")))).into());
        };
        let outcome = if spec.local {
            crate::launch::open_app(self.app, &self.link, &args).await
        } else {
            self.carry(name, args).await
        };
        if outcome.as_ref().is_err_and(|error| matches!(error.code.as_str(), "disconnected" | "consent_denied" | "consent_off")) {
            self.link.drop_connection();
        }
        Ok(reported(outcome).into())
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        let mut changes = Resource::new(self.changes_uri(), "changes");
        changes.title = Some(format!("Recent changes in {}", self.app.name));
        changes.description = Some("The user's recent edits, selection changes and file events, newest last. Subscribe to hear when it changes; read it, or call wait_for_changes, for the details.".into());
        changes.mime_type = Some("application/json".into());
        Ok(ListResourcesResult::with_all_items(vec![changes]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        if request.uri != self.changes_uri() {
            return Err(McpError::resource_not_found(format!("no resource {}", request.uri), None));
        }
        let recent = self.carry("wait_for_changes".into(), json!({"since": 0, "timeout_seconds": 0})).await;
        let text = match recent {
            Ok(value) => value.to_string(),
            Err(error) => json!({"error": error.code, "message": error.message}).to_string(),
        };
        Ok(ReadResourceResult::new(vec![ResourceContents::text(text, request.uri)]).into())
    }

    fn accepted_subscription_filter(&self, requested: &SubscriptionFilter) -> Option<SubscriptionFilter> {
        let ours = self.changes_uri();
        let wanted = requested.resource_subscriptions.as_ref().is_some_and(|uris| uris.contains(&ours));
        wanted.then(|| SubscriptionFilter::builder().resource_subscriptions([ours]).build())
    }

    async fn listen(&self, context: SubscriptionContext) -> Result<(), McpError> {
        let uri = self.changes_uri();
        let mut changed = self.link.changed.subscribe();
        // Events only arrive over an open connection, so one is opened now if
        // the application is running. If it is not, the first tool call opens
        // it later and the subscription starts hearing from then.
        let link = Arc::clone(&self.link);
        let _ = tokio::task::spawn_blocking(move || link.client()).await;
        loop {
            tokio::select! {
                _ = context.cancelled() => return Ok(()),
                heard = changed.recv() => match heard {
                    Ok(()) | Err(broadcast::error::RecvError::Lagged(_)) => {
                        if context.sink().notify_resource_updated(uri.clone()).await.is_err() {
                            return Ok(());
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalogue_tool_lists_with_its_schema() {
        let bridge = Bridge::new(&alterion_mcp_base::apps::PROJECT);
        for spec in bridge.tools.iter() {
            let tool = listed(spec);
            assert_eq!(tool.name, spec.name);
            assert_eq!(tool.input_schema.get("type"), Some(&json!("object")));
            assert_eq!(tool.annotations.as_ref().and_then(|a| a.read_only_hint), Some(spec.read_only));
        }
        assert!(bridge.tools.iter().any(|spec| spec.name == "open_app" && spec.local));
    }

    #[test]
    fn a_refusal_is_a_tool_error_the_assistant_reads() {
        let result = reported(Err(ToolError::not_found("There is no task with uid 9.")));
        assert_eq!(result.is_error, Some(true));
        let ok = reported(Ok(json!({"uid": 3})));
        assert_eq!(ok.is_error, Some(false));
        assert_eq!(ok.structured_content, Some(json!({"uid": 3})));
    }

    #[test]
    fn with_no_application_running_a_call_says_how_to_start_it() {
        // A ticket naming a port nobody listens on is what a crashed
        // application leaves behind, and it must read as "not running".
        let dead = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).expect("a port");
        let port = dead.local_addr().expect("its address").port();
        drop(dead);
        let ticket = ticket::Ticket { app: "project".into(), port, token: "00".repeat(32), pid: 0 };
        let refused = Client::connect(&ticket, "project", |_| {});
        assert!(matches!(refused, Err(Connect::NotRunning)));
    }
}
