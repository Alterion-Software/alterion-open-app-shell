//! The bridge's side of the line protocol: connect with a ticket, check the
//! answer, make calls, and hear events.
//!
//! Blocking and thread based, like the endpoint, so the protocol has one
//! implementation on each side that a test can drive without an async
//! runtime. The bridge calls it from a blocking task.

use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

use crate::events::Event;
use crate::ticket::Ticket;
use crate::wire::{self, Call, Consent, FromApp, Hello, Line, ToolError};

/// How long to wait for the application to pick up and greet. It is on this
/// machine, so it answers at once or not at all.
const PATIENCE: Duration = Duration::from_secs(3);

/// The longest answer the bridge will read. The application is trusted, so
/// this is only a backstop against a stream that has lost its way: a whole
/// plan of ten thousand tasks listed at once is a few megabytes.
const LONGEST_ANSWER: usize = 256 * 1024 * 1024;

/// Why a connection could not be made.
#[derive(Debug)]
pub enum Connect {
    /// Nothing is listening on the ticket's port: the application is not
    /// running, or the ticket is left over from one that has gone.
    NotRunning,
    /// Something answered, but not with this application's greeting. Either
    /// the token was wrong, or the port now belongs to another program.
    Refused,
    /// The planner has declined for this session.
    Denied,
    /// AI access is turned off in the application's Options.
    Off,
}

impl std::fmt::Display for Connect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Connect::NotRunning => "the application is not running",
            Connect::Refused => "the application did not accept the connection",
            Connect::Denied => "the user declined access for this session",
            Connect::Off => "AI access is turned off in the application's Options",
        })
    }
}

type Waiting = Arc<Mutex<HashMap<u64, Sender<Result<Value, ToolError>>>>>;

/// One open connection to an application.
pub struct Client {
    writer: Mutex<TcpStream>,
    waiting: Waiting,
    next: AtomicU64,
    alive: Arc<AtomicBool>,
    consent: Arc<Mutex<Consent>>,
}

impl Client {
    /// Connect to the endpoint a ticket names, as application `app`.
    ///
    /// `on_event` hears every event the application pushes, on the reader
    /// thread, so it should be quick.
    pub fn connect(ticket: &Ticket, app: &str, on_event: impl Fn(Event) + Send + 'static) -> Result<Client, Connect> {
        if ticket.app != app {
            return Err(Connect::Refused);
        }
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, ticket.port));
        let mut stream = TcpStream::connect_timeout(&address, PATIENCE).map_err(|_| Connect::NotRunning)?;
        let _ = stream.set_nodelay(true);
        let hello = Hello { hello: wire::PROTOCOL.into(), app: app.into(), token: Some(ticket.token.clone()) };
        stream.write_all(wire::line_of(&hello).as_bytes()).map_err(|_| Connect::NotRunning)?;
        stream.set_read_timeout(Some(PATIENCE)).map_err(|_| Connect::NotRunning)?;
        let mut reader = BufReader::new(stream.try_clone().map_err(|_| Connect::NotRunning)?);

        // The application's greeting first, checked as carefully as it
        // checked ours: a port can change hands between runs.
        let Ok(Line::Text(text)) = wire::read_line(&mut reader, wire::LONGEST_HELLO) else {
            return Err(Connect::Refused);
        };
        let answer: Hello = serde_json::from_str(&text).map_err(|_| Connect::Refused)?;
        if answer.hello != wire::PROTOCOL || answer.app != app {
            return Err(Connect::Refused);
        }
        // Then where consent stands, which arrives straight after.
        let consent = match wire::read_line(&mut reader, wire::LONGEST_CALL) {
            Ok(Line::Text(text)) => match serde_json::from_str::<FromApp>(&text) {
                Ok(FromApp::Consent(consent)) => consent,
                _ => return Err(Connect::Refused),
            },
            _ => return Err(Connect::Refused),
        };
        match consent {
            Consent::Denied => return Err(Connect::Denied),
            Consent::Off => return Err(Connect::Off),
            Consent::Pending | Consent::Allowed => {}
        }
        stream.set_read_timeout(None).map_err(|_| Connect::NotRunning)?;

        let waiting: Waiting = Arc::default();
        let alive = Arc::new(AtomicBool::new(true));
        let consent = Arc::new(Mutex::new(consent));
        let (reading, living, hearing) = (Arc::clone(&waiting), Arc::clone(&alive), Arc::clone(&consent));
        std::thread::Builder::new()
            .name("alterion-mcp-read".into())
            .spawn(move || {
                while let Ok(Line::Text(text)) = wire::read_line(&mut reader, LONGEST_ANSWER) {
                    match serde_json::from_str::<FromApp>(&text) {
                        Ok(FromApp::Reply(reply)) => {
                            let sender = reading.lock().unwrap_or_else(PoisonError::into_inner).remove(&reply.id);
                            if let Some(sender) = sender {
                                let _ = sender.send(reply.result);
                            }
                        }
                        Ok(FromApp::Event(event)) => on_event(event),
                        Ok(FromApp::Consent(now)) => *hearing.lock().unwrap_or_else(PoisonError::into_inner) = now,
                        Err(_) => break,
                    }
                }
                living.store(false, Ordering::Release);
                // Everybody still waiting hears that nothing is coming, at
                // once, rather than each sitting out a timeout.
                let left: Vec<_> = reading.lock().unwrap_or_else(PoisonError::into_inner).drain().collect();
                let why = match *hearing.lock().unwrap_or_else(PoisonError::into_inner) {
                    Consent::Denied => ToolError::new("consent_denied", "The user declined to let the assistant read or edit their plans."),
                    Consent::Off => ToolError::new("consent_off", "AI access is turned off in the application's Options."),
                    _ => ToolError::new("disconnected", "The application closed the connection."),
                };
                for (_, sender) in left {
                    let _ = sender.send(Err(why.clone()));
                }
            })
            .map_err(|_| Connect::NotRunning)?;

        Ok(Client { writer: Mutex::new(stream), waiting, next: AtomicU64::new(1), alive, consent })
    }

    /// Whether the connection is still open.
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    /// Where consent stood when the application last said.
    pub fn consent(&self) -> Consent {
        *self.consent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Make one call and wait up to `patience` for its answer.
    pub fn call(&self, tool: &str, args: Value, patience: Duration) -> Result<Value, ToolError> {
        if !self.alive() {
            return Err(ToolError::new("disconnected", "The application closed the connection."));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (sender, answer) = mpsc::channel();
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).insert(id, sender);
        let line = wire::line_of(&Call { id, call: tool.to_string(), args });
        let sent = {
            let mut writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
            writer.write_all(line.as_bytes()).and_then(|_| writer.flush())
        };
        if sent.is_err() {
            self.waiting.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
            return Err(ToolError::new("disconnected", "The application closed the connection."));
        }
        match answer.recv_timeout(patience) {
            Ok(outcome) => outcome,
            Err(_) => {
                self.waiting.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
                Err(ToolError::new("timeout", "The application did not answer in time."))
            }
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.writer.lock().unwrap_or_else(PoisonError::into_inner).shutdown(Shutdown::Both);
    }
}
