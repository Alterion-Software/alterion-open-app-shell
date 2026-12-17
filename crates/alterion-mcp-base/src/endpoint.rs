//! The application's side: a loopback listener that only talks to a bridge
//! holding the token, and only serves it once the planner has said yes.
//!
//! ```text
//!   accept thread ──> one thread per connection
//!                       read greeting, check token (wrong: close, say nothing)
//!                       register, say where consent stands
//!                       read calls ──> one short thread per call
//!                                        wait for consent (or refuse)
//!                                        wait_for_changes: answered here
//!                                        anything else: queued for the
//!                                        interface thread, answer awaited
//!                       writer thread <── replies and events, in order
//! ```
//!
//! **Why calls are queued rather than run here.** The plan belongs to the
//! interface thread, as everything else in the application does. A call is a
//! [`Request`] put in a queue the application drains on a timer, carried out
//! there through the same paths a click takes, and answered through a
//! channel. Nothing in this module ever touches application state.
//!
//! **Consent.** The first connection of a session that has not been decided
//! raises the question in the application ([`Endpoint::asking`]) and waits for
//! [`Endpoint::decide`]. Until then a call is held for a while and then
//! refused, never queued for later: a call the bridge has given up on must not
//! quietly happen once somebody clicks Allow, or the assistant would retry it
//! and do the work twice. No event is sent to a connection that has not been
//! allowed, since events describe the plan.

use std::collections::BTreeMap;
use std::io::{BufReader, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use web_time::Instant;

use serde_json::{Value, json};

use crate::events::EventLog;
use crate::secret;
use crate::ticket::{self, Ticket};
use crate::wire::{self, Call, Consent, FromApp, Hello, Line, Reply, ToolError};

/// How long a new connection has to say who it is.
const HELLO_PATIENCE: Duration = Duration::from_secs(3);

/// How many connections may be open at once. One assistant uses one; the
/// limit only stops something that opens sockets in a loop from tying up
/// threads.
const MOST_CONNECTIONS: usize = 8;

/// The longest a `wait_for_changes` may hold a call open.
pub const LONGEST_WAIT: Duration = Duration::from_secs(300);

/// What the application decides when the question is put to the planner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Allowed until the application closes, or until Disconnect.
    AllowSession,
    /// Allowed now and remembered, so later sessions are not asked.
    AllowAlways,
    /// Refused for the rest of the session. Forget asks again.
    Deny,
}

/// How the endpoint starts.
#[derive(Debug, Clone)]
pub struct EndpointConfig {
    /// The application's key, as in [`crate::apps`]. Both greetings carry it.
    pub app: String,
    /// Where to write the ticket. `None` writes nothing, which only tests
    /// want: they connect with the port and token they are handed.
    pub ticket_path: Option<PathBuf>,
    /// Whether "Always allow" was remembered from an earlier session.
    pub always_allow: bool,
    /// Whether AI access is on at all.
    pub enabled: bool,
    /// How long a call waits for the planner to answer the consent question
    /// before it is refused.
    pub consent_patience: Duration,
    /// How long a call waits for the application to carry it out.
    pub call_patience: Duration,
}

impl EndpointConfig {
    pub fn new(app: &str) -> Self {
        EndpointConfig {
            app: app.to_string(),
            ticket_path: None,
            always_allow: false,
            enabled: true,
            consent_patience: Duration::from_secs(90),
            call_patience: Duration::from_secs(120),
        }
    }
}

/// One call waiting for the application to carry it out.
pub struct Request {
    pub tool: String,
    pub args: Value,
    answer: Sender<Result<Value, ToolError>>,
}

impl Request {
    /// Send the outcome back to the bridge. A bridge that has gone is not an
    /// error: the work was still done, and the log has it.
    pub fn answer(self, outcome: Result<Value, ToolError>) {
        let _ = self.answer.send(outcome);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Session {
    Undecided,
    Allowed,
    Denied,
}

struct Connection {
    out: Sender<String>,
    stream: TcpStream,
    allowed: bool,
}

struct State {
    session: Session,
    always: bool,
    enabled: bool,
    connections: BTreeMap<u64, Connection>,
    next_connection: u64,
    requests: Vec<Request>,
}

struct Hub {
    app: String,
    token: String,
    port: u16,
    ticket_path: Option<PathBuf>,
    consent_patience: Duration,
    call_patience: Duration,
    state: Mutex<State>,
    decided: Condvar,
    events: EventLog,
    /// Set whenever a request is queued, so the application's timer can tell
    /// there is work without taking the lock.
    queued: AtomicBool,
}

/// A running endpoint. Cheap to clone; every clone is the same endpoint.
#[derive(Clone)]
pub struct Endpoint {
    hub: Arc<Hub>,
}

impl Endpoint {
    /// Listen on a fresh loopback port, write the ticket, and start serving.
    pub fn start(config: EndpointConfig) -> std::io::Result<Endpoint> {
        // The loopback address and nothing else. Binding every interface would
        // put the plan one token away from anybody on the same network.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let token = secret::fresh_token()?;
        if let Some(path) = &config.ticket_path {
            ticket::write(path, &Ticket { app: config.app.clone(), port, token: token.clone(), pid: std::process::id() })?;
        }
        let hub = Arc::new(Hub {
            app: config.app,
            token,
            port,
            ticket_path: config.ticket_path,
            consent_patience: config.consent_patience,
            call_patience: config.call_patience,
            state: Mutex::new(State {
                session: Session::Undecided,
                always: config.always_allow,
                enabled: config.enabled,
                connections: BTreeMap::new(),
                next_connection: 1,
                requests: Vec::new(),
            }),
            decided: Condvar::new(),
            events: EventLog::new(),
            queued: AtomicBool::new(false),
        });
        let accepting = Arc::clone(&hub);
        std::thread::Builder::new().name("alterion-mcp-accept".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let hub = Arc::clone(&accepting);
                let _ = std::thread::Builder::new().name("alterion-mcp-conn".into()).spawn(move || serve(&hub, stream));
            }
        })?;
        Ok(Endpoint { hub })
    }

    pub fn port(&self) -> u16 {
        self.hub.port
    }

    /// The token, for tests that connect without a ticket file.
    pub fn token(&self) -> &str {
        &self.hub.token
    }

    /// Whether a connection is waiting on the planner's answer.
    pub fn asking(&self) -> bool {
        let state = self.hub.lock();
        state.session == Session::Undecided && state.connections.values().any(|c| !c.allowed)
    }

    /// The planner's answer to the consent question.
    pub fn decide(&self, decision: Decision) {
        let mut state = self.hub.lock();
        match decision {
            Decision::AllowSession => state.session = Session::Allowed,
            Decision::AllowAlways => {
                state.session = Session::Allowed;
                state.always = true;
            }
            Decision::Deny => state.session = Session::Denied,
        }
        let allowed = state.session == Session::Allowed;
        let mut refused = Vec::new();
        for (id, connection) in state.connections.iter_mut() {
            if allowed {
                if !connection.allowed {
                    connection.allowed = true;
                    let _ = connection.out.send(wire::line_of(&FromApp::Consent(Consent::Allowed)));
                }
            } else {
                let _ = connection.out.send(wire::line_of(&FromApp::Consent(Consent::Denied)));
                refused.push(*id);
            }
        }
        for id in refused {
            close(&mut state, id);
        }
        drop(state);
        self.hub.decided.notify_all();
    }

    /// Whether "Always allow" is remembered. The application keeps this in its
    /// settings and says so here when Options changes it.
    pub fn set_always(&self, always: bool) {
        self.hub.lock().always = always;
    }

    /// Turn AI access on or off. Off closes every connection.
    pub fn set_enabled(&self, enabled: bool) {
        let mut state = self.hub.lock();
        if state.enabled == enabled {
            return;
        }
        state.enabled = enabled;
        if !enabled {
            for connection in state.connections.values() {
                let _ = connection.out.send(wire::line_of(&FromApp::Consent(Consent::Off)));
            }
            close_all(&mut state);
        }
        drop(state);
        self.hub.decided.notify_all();
    }

    /// Close every connection and put the session back to undecided, so the
    /// next connection asks again.
    pub fn disconnect(&self) {
        let mut state = self.hub.lock();
        state.session = Session::Undecided;
        close_all(&mut state);
        drop(state);
        self.hub.decided.notify_all();
    }

    /// Forget "Always allow" and this session's answer, and disconnect.
    pub fn forget(&self) {
        self.hub.lock().always = false;
        self.disconnect();
    }

    /// How many allowed connections are open.
    pub fn connected(&self) -> usize {
        self.hub.lock().connections.values().filter(|c| c.allowed).count()
    }

    /// Whether any calls are waiting. Lock free, for a timer that runs often.
    pub fn has_requests(&self) -> bool {
        self.hub.queued.load(Ordering::Acquire)
    }

    /// The calls waiting to be carried out, oldest first.
    pub fn take_requests(&self) -> Vec<Request> {
        let mut state = self.hub.lock();
        self.hub.queued.store(false, Ordering::Release);
        std::mem::take(&mut state.requests)
    }

    /// Record something the planner did, and send it to every allowed
    /// connection.
    pub fn publish(&self, kind: &str, data: Value) {
        let event = self.hub.events.push(kind, data);
        let line = wire::line_of(&FromApp::Event(event));
        for connection in self.hub.lock().connections.values().filter(|c| c.allowed) {
            let _ = connection.out.send(line.clone());
        }
    }

    /// The newest event number, for an application that wants to say where
    /// the stream stands.
    pub fn head(&self) -> u64 {
        self.hub.events.head()
    }

    /// Stop advertising this endpoint: remove the ticket if it is still ours.
    pub fn withdraw(&self) {
        if let Some(path) = &self.hub.ticket_path {
            ticket::withdraw(path, self.hub.port);
        }
    }
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wait until connection `id` may be served, or say why it may not.
    fn admitted(&self, id: u64) -> Result<(), ToolError> {
        let deadline = Instant::now() + self.consent_patience;
        let mut state = self.lock();
        loop {
            if !state.enabled {
                return Err(ToolError::new("consent_off", "AI access is turned off in the application's Options."));
            }
            match state.connections.get(&id) {
                None => return Err(ToolError::new("disconnected", "The application closed this connection.")),
                Some(connection) if connection.allowed => return Ok(()),
                Some(_) => {}
            }
            if state.session == Session::Denied {
                return Err(ToolError::new("consent_denied", "The user declined to let the assistant read or edit their plans."));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(ToolError::new(
                    "consent_pending",
                    "Waiting for the user to allow access in the application window. Ask them to answer the prompt there, then try again.",
                ));
            }
            state = self.decided.wait_timeout(state, deadline - now).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

/// Forget a connection. Its reading half is shut at once so its thread stops
/// taking calls; the writer still sends whatever was queued for it (a refusal,
/// say) and then shuts the whole socket, which is what the bridge sees.
fn close(state: &mut State, id: u64) {
    if let Some(connection) = state.connections.remove(&id) {
        let _ = connection.stream.shutdown(Shutdown::Read);
    }
}

fn close_all(state: &mut State) {
    let ids: Vec<u64> = state.connections.keys().copied().collect();
    for id in ids {
        close(state, id);
    }
}

/// Everything about one connection, from greeting to close.
fn serve(hub: &Arc<Hub>, stream: TcpStream) {
    let Some((id, reader)) = greet(hub, stream) else {
        return;
    };
    let mut reader = reader;
    loop {
        match wire::read_line(&mut reader, wire::LONGEST_CALL) {
            Ok(Line::Text(text)) if text.trim().is_empty() => continue,
            Ok(Line::Text(text)) => {
                let Ok(call) = serde_json::from_str::<Call>(&text) else {
                    // Not one of ours, or not in step. Nothing after it can be
                    // trusted to line up, so the connection goes.
                    break;
                };
                let hub = Arc::clone(hub);
                let _ = std::thread::Builder::new().name("alterion-mcp-call".into()).spawn(move || answer(&hub, id, call));
            }
            Ok(Line::End | Line::TooLong) | Err(_) => break,
        }
    }
    let mut state = hub.lock();
    close(&mut state, id);
}

/// Check the greeting, register the connection and say where consent stands.
/// `None` closes the connection without a word.
fn greet(hub: &Arc<Hub>, stream: TcpStream) -> Option<(u64, BufReader<TcpStream>)> {
    stream.set_read_timeout(Some(HELLO_PATIENCE)).ok()?;
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let Ok(Line::Text(text)) = wire::read_line(&mut reader, wire::LONGEST_HELLO) else {
        return None;
    };
    let hello: Hello = serde_json::from_str(&text).ok()?;
    let token = hello.token.as_deref().unwrap_or("");
    // All three checked before anything is said, so a caller with the wrong
    // token learns nothing, not even which application is listening.
    let right = secret::same(token, &hub.token) & (hello.hello == wire::PROTOCOL) & (hello.app == hub.app);
    if !right {
        let _ = stream.shutdown(Shutdown::Both);
        return None;
    }
    // A greeted connection may sit idle for as long as the assistant likes.
    stream.set_read_timeout(None).ok()?;

    let (out, outgoing) = mpsc::channel::<String>();
    let mut state = hub.lock();
    if state.connections.len() >= MOST_CONNECTIONS {
        let _ = stream.shutdown(Shutdown::Both);
        return None;
    }
    let id = state.next_connection;
    state.next_connection += 1;
    let writer = stream.try_clone().ok()?;
    std::thread::Builder::new().name("alterion-mcp-write".into()).spawn(move || write_out(writer, outgoing)).ok()?;

    let _ = out.send(wire::line_of(&Hello { hello: wire::PROTOCOL.into(), app: hub.app.clone(), token: None }));
    let (consent, allowed) = if !state.enabled {
        (Consent::Off, false)
    } else if state.always || state.session == Session::Allowed {
        (Consent::Allowed, true)
    } else if state.session == Session::Denied {
        (Consent::Denied, false)
    } else {
        (Consent::Pending, false)
    };
    let _ = out.send(wire::line_of(&FromApp::Consent(consent)));
    if matches!(consent, Consent::Off | Consent::Denied) {
        // Said, then closed: the bridge learns why rather than seeing a
        // connection that simply drops. The writer drains what was queued
        // before it sees the channel close.
        drop(out);
        let _ = stream.shutdown(Shutdown::Read);
        return None;
    }
    state.connections.insert(id, Connection { out, stream, allowed });
    drop(state);
    // A connection let in by "Always allow" changes nothing a waiter cares
    // about, but one waiting for an answer is something the application's
    // timer will now notice through `asking`.
    hub.decided.notify_all();
    Some((id, reader))
}

/// Write what is queued for a connection, in order, until it closes.
fn write_out(mut stream: TcpStream, outgoing: Receiver<String>) {
    for line in outgoing {
        if stream.write_all(line.as_bytes()).and_then(|_| stream.flush()).is_err() {
            break;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

/// Carry out one call and send its reply.
fn answer(hub: &Arc<Hub>, id: u64, call: Call) {
    let result = match hub.admitted(id) {
        Err(refusal) => Err(refusal),
        Ok(()) if call.call == "wait_for_changes" => wait_for_changes(hub, &call.args),
        Ok(()) => queue(hub, call.call, call.args),
    };
    let line = wire::line_of(&FromApp::Reply(Reply { id: call.id, result }));
    if let Some(connection) = hub.lock().connections.get(&id) {
        let _ = connection.out.send(line);
    }
}

/// Hand a call to the application and wait for its answer.
fn queue(hub: &Arc<Hub>, tool: String, args: Value) -> Result<Value, ToolError> {
    let (answer, answered) = mpsc::channel();
    hub.lock().requests.push(Request { tool, args, answer });
    hub.queued.store(true, Ordering::Release);
    match answered.recv_timeout(hub.call_patience) {
        Ok(outcome) => outcome,
        Err(_) => Err(ToolError::new(
            "timeout",
            "The application did not answer in time. It may be busy or showing a dialog; check the window and try again.",
        )),
    }
}

/// The long poll, answered on this thread without the application.
fn wait_for_changes(hub: &Arc<Hub>, args: &Value) -> Result<Value, ToolError> {
    let since = match args.get("since") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_u64().ok_or_else(|| ToolError::invalid("since must be a whole number, the cursor from an earlier answer"))?),
    };
    let seconds = match args.get("timeout_seconds") {
        None | Some(Value::Null) => 30.0,
        Some(value) => value.as_f64().filter(|s| *s >= 0.0).ok_or_else(|| ToolError::invalid("timeout_seconds must be a number of seconds, 0 or more"))?,
    };
    let patience = Duration::from_secs_f64(seconds).min(LONGEST_WAIT);
    let batch = hub.events.wait_since(since, patience);
    Ok(json!(batch))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, Connect};
    use std::sync::atomic::AtomicUsize;

    fn quick(app: &str) -> EndpointConfig {
        EndpointConfig {
            consent_patience: Duration::from_millis(300),
            call_patience: Duration::from_secs(5),
            ..EndpointConfig::new(app)
        }
    }

    fn ticket_for(endpoint: &Endpoint, token: &str) -> Ticket {
        Ticket { app: "project".into(), port: endpoint.port(), token: token.into(), pid: 0 }
    }

    /// Answer every queued call the way an application would, on a thread of
    /// its own, until told to stop.
    fn pretend_application(endpoint: Endpoint, served: Arc<AtomicUsize>) -> Arc<AtomicBool> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        std::thread::spawn(move || {
            while !stopping.load(Ordering::Acquire) {
                for request in endpoint.take_requests() {
                    served.fetch_add(1, Ordering::SeqCst);
                    let echo = json!({"tool": request.tool, "args": request.args});
                    request.answer(Ok(echo));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        stop
    }

    #[test]
    fn a_wrong_token_is_closed_without_a_word() {
        let endpoint = Endpoint::start(quick("project")).expect("listening");
        let wrong = secret::fresh_token().expect("randomness");
        let refused = Client::connect(&ticket_for(&endpoint, &wrong), "project", |_| {});
        assert!(matches!(refused, Err(Connect::Refused)), "the bridge sees a refusal, not a greeting");
        assert_eq!(endpoint.connected(), 0);
        assert!(!endpoint.asking(), "a wrong token never reaches the planner");

        let right = Client::connect(&ticket_for(&endpoint, endpoint.token()), "project", |_| {});
        assert!(right.is_ok(), "the right token is greeted");
    }

    #[test]
    fn a_greeting_for_another_application_is_refused_both_ways() {
        let endpoint = Endpoint::start(quick("project")).expect("listening");
        let token = endpoint.token().to_string();
        let mut ticket = ticket_for(&endpoint, &token);
        ticket.app = "sheets".into();
        assert!(Client::connect(&ticket, "sheets", |_| {}).is_err());
    }

    #[test]
    fn nothing_is_served_before_the_planner_allows_it() {
        let endpoint = Endpoint::start(quick("project")).expect("listening");
        let served = Arc::new(AtomicUsize::new(0));
        let stop = pretend_application(endpoint.clone(), Arc::clone(&served));
        let client = Client::connect(&ticket_for(&endpoint, endpoint.token()), "project", |_| {}).expect("greeted");

        // Asked, and refused once the patience runs out, with nothing queued.
        let early = client.call("list_tasks", json!({}), Duration::from_secs(5));
        assert_eq!(early.expect_err("not yet allowed").code, "consent_pending");
        assert!(endpoint.asking());
        assert_eq!(served.load(Ordering::SeqCst), 0, "no call reached the application");

        // Events are not sent to a connection nobody has allowed either.
        endpoint.publish("task_added", json!({"uid": 1}));

        endpoint.decide(Decision::AllowSession);
        assert!(!endpoint.asking());
        let later = client.call("list_tasks", json!({"limit": 3}), Duration::from_secs(5)).expect("served");
        assert_eq!(later["tool"], "list_tasks");
        assert_eq!(later["args"]["limit"], 3);
        assert_eq!(served.load(Ordering::SeqCst), 1);
        assert_eq!(endpoint.connected(), 1);
        stop.store(true, Ordering::Release);
    }

    #[test]
    fn a_call_held_while_asking_goes_through_once_allowed() {
        let mut config = quick("project");
        config.consent_patience = Duration::from_secs(10);
        let endpoint = Endpoint::start(config).expect("listening");
        let served = Arc::new(AtomicUsize::new(0));
        let stop = pretend_application(endpoint.clone(), Arc::clone(&served));
        let client = Client::connect(&ticket_for(&endpoint, endpoint.token()), "project", |_| {}).expect("greeted");
        let deciding = endpoint.clone();
        let decider = std::thread::spawn(move || {
            while !deciding.asking() {
                std::thread::sleep(Duration::from_millis(5));
            }
            deciding.decide(Decision::AllowAlways);
        });
        let outcome = client.call("get_project", json!({}), Duration::from_secs(10));
        decider.join().expect("decided");
        assert!(outcome.is_ok());
        stop.store(true, Ordering::Release);

        // Always allow lets the next connection straight in.
        let second = Client::connect(&ticket_for(&endpoint, endpoint.token()), "project", |_| {}).expect("greeted");
        assert!(!endpoint.asking());
        drop(second);
    }

    #[test]
    fn a_denied_session_refuses_and_closes() {
        let endpoint = Endpoint::start(quick("project")).expect("listening");
        let client = Client::connect(&ticket_for(&endpoint, endpoint.token()), "project", |_| {}).expect("greeted");
        endpoint.decide(Decision::Deny);
        let refused = client.call("get_project", json!({}), Duration::from_secs(5)).expect_err("denied");
        assert!(matches!(refused.code.as_str(), "consent_denied" | "disconnected"), "{refused}");
        assert_eq!(endpoint.connected(), 0);
        // The next connection in the same session is told at once.
        match Client::connect(&ticket_for(&endpoint, endpoint.token()), "project", |_| {}) {
            Ok(again) => assert_eq!(
                again.call("get_project", json!({}), Duration::from_secs(5)).expect_err("still denied").code,
                "consent_denied"
            ),
            Err(error) => assert!(matches!(error, Connect::Denied), "{error:?}"),
        }
    }

    #[test]
    fn events_reach_an_allowed_bridge_and_the_cursor_catches_up() {
        let mut config = quick("project");
        config.always_allow = true;
        let endpoint = Endpoint::start(config).expect("listening");
        let (seen, heard) = mpsc::channel();
        let client = Client::connect(&ticket_for(&endpoint, endpoint.token()), "project", move |event| {
            let _ = seen.send(event);
        })
        .expect("greeted");
        // The connection is registered before its greeting is answered, so
        // publishing now reaches it.
        endpoint.publish("task_added", json!({"uid": 4}));
        let pushed = heard.recv_timeout(Duration::from_secs(5)).expect("pushed");
        assert_eq!(pushed.kind, "task_added");

        endpoint.publish("task_removed", json!({"uid": 4}));
        let batch = client
            .call("wait_for_changes", json!({"since": pushed.seq, "timeout_seconds": 1}), Duration::from_secs(5))
            .expect("answered");
        assert_eq!(batch["events"][0]["kind"], "task_removed");
        assert_eq!(batch["cursor"], pushed.seq + 1);
    }

    #[test]
    fn disconnect_closes_the_bridge_and_asks_again_next_time() {
        let endpoint = Endpoint::start(quick("project")).expect("listening");
        let client = Client::connect(&ticket_for(&endpoint, endpoint.token()), "project", |_| {}).expect("greeted");
        endpoint.decide(Decision::AllowSession);
        assert_eq!(endpoint.connected(), 1);
        endpoint.disconnect();
        assert_eq!(endpoint.connected(), 0);
        let deadline = Instant::now() + Duration::from_secs(5);
        while client.alive() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!client.alive(), "the bridge sees the connection close");
        let _again = Client::connect(&ticket_for(&endpoint, endpoint.token()), "project", |_| {}).expect("greeted");
        assert!(endpoint.asking(), "a disconnect puts the question back");
    }

    #[test]
    fn turned_off_refuses_every_connection() {
        let mut config = quick("project");
        config.enabled = false;
        let endpoint = Endpoint::start(config).expect("listening");
        assert!(matches!(
            Client::connect(&ticket_for(&endpoint, endpoint.token()), "project", |_| {}),
            Err(Connect::Off)
        ));
        assert!(!endpoint.asking());
    }
}
