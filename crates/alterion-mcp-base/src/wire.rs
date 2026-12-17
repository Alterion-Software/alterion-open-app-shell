//! The line protocol between the bridge and an application's endpoint.
//!
//! One JSON value per line in each direction, so either end can be read with
//! nothing more than a line reader, and a capture of the conversation is
//! readable as it stands.
//!
//! ```text
//!   bridge                                       application
//!   {"hello":"alterion-mcp/1","app":"project","token":"..."}  -->
//!                                   (wrong token: the socket closes, nothing said)
//!                <--  {"hello":"alterion-mcp/1","app":"project"}
//!                <--  {"consent":"pending"}  later  {"consent":"allowed"}
//!   {"id":1,"call":"list_tasks","args":{}}   -->
//!                <--  {"reply":{"id":1,"result":{"Ok":{...}}}}
//!                <--  {"event":{"seq":7,"kind":"task_changed",...}}
//! ```
//!
//! The greeting is checked in both directions, as the single instance channel
//! checks its own: the port in a ticket may since have been handed to another
//! program, and neither end should talk to something that is not the other.

use std::io::{BufRead, Read};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::events::Event;

/// The protocol both ends name in their greeting.
pub const PROTOCOL: &str = "alterion-mcp/1";

/// The longest greeting the endpoint will read before deciding.
///
/// A greeting is a protocol name, an application key and a 64 character
/// token. Anything much longer is not a greeting.
pub const LONGEST_HELLO: usize = 1024;

/// The longest single request the endpoint will read.
///
/// A batch of a few thousand tasks fits comfortably. A line without end is
/// somebody feeding the socket, and the connection is dropped rather than
/// read into memory.
pub const LONGEST_CALL: usize = 8 * 1024 * 1024;

/// The greeting each end sends first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub hello: String,
    pub app: String,
    /// Sent by the bridge only. The endpoint never echoes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// One tool call, from the bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub id: u64,
    pub call: String,
    #[serde(default)]
    pub args: Value,
}

/// Why a tool call did not do what was asked.
///
/// The code is for a program to branch on and the message for the assistant
/// to read and act on, so the message says what to do about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolError {
    pub code: String,
    pub message: String,
}

impl ToolError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        ToolError { code: code.to_string(), message: message.into() }
    }

    /// An argument is missing, of the wrong shape, or out of range.
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_argument", message)
    }

    /// Something the call names is not there.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new("not_found", message)
    }

    /// The call was understood and refused, with the plan left as it was.
    pub fn refused(message: impl Into<String>) -> Self {
        Self::new("refused", message)
    }
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ToolError {}

/// Where the planner stands on letting the assistant in, as the endpoint tells
/// the bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Consent {
    /// The application is asking the planner now.
    Pending,
    Allowed,
    Denied,
    /// AI access is turned off in the application's Options.
    Off,
}

/// The answer to one call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub id: u64,
    pub result: Result<Value, ToolError>,
}

/// Every line the endpoint sends after its greeting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FromApp {
    Reply(Reply),
    Event(Event),
    Consent(Consent),
}

/// What reading one line found.
#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    Text(String),
    /// The other end closed the connection.
    End,
    /// The line ran past the limit. The connection is no longer in step and
    /// is dropped.
    TooLong,
}

/// Read one line of at most `limit` bytes, without its line ending.
///
/// `BufRead::read_line` would read a line of any length into memory, which is
/// a way for anything that can open the socket to exhaust it.
pub fn read_line(reader: &mut impl BufRead, limit: usize) -> std::io::Result<Line> {
    let mut bytes = Vec::new();
    let read = reader.by_ref().take(limit as u64 + 1).read_until(b'\n', &mut bytes)?;
    if read == 0 {
        return Ok(Line::End);
    }
    if bytes.last() != Some(&b'\n') {
        // Either the limit was reached, or the stream ended part way through a
        // line. Both leave nothing usable.
        return Ok(if bytes.len() > limit { Line::TooLong } else { Line::End });
    }
    bytes.pop();
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    String::from_utf8(bytes).map(Line::Text).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// A value as one line of the protocol, line ending included.
pub fn line_of<T: Serialize>(value: &T) -> String {
    // Everything sent is built from plain JSON values, which always serialise.
    let mut line = serde_json::to_string(value).unwrap_or_else(|_| "null".into());
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_read_whole_and_long_ones_refused() {
        let mut input = std::io::Cursor::new(b"one\r\ntwo\nthree-is-too-long\nfour".to_vec());
        assert_eq!(read_line(&mut input, 8).expect("reads"), Line::Text("one".into()));
        assert_eq!(read_line(&mut input, 8).expect("reads"), Line::Text("two".into()));
        assert_eq!(read_line(&mut input, 8).expect("reads"), Line::TooLong);
    }

    #[test]
    fn a_line_cut_off_by_the_end_of_the_stream_is_the_end() {
        let mut input = std::io::Cursor::new(b"half a li".to_vec());
        assert_eq!(read_line(&mut input, 64).expect("reads"), Line::End);
        assert_eq!(read_line(&mut input, 64).expect("reads"), Line::End);
    }

    #[test]
    fn what_the_app_sends_round_trips() {
        for sent in [
            FromApp::Consent(Consent::Pending),
            FromApp::Reply(Reply { id: 4, result: Ok(serde_json::json!({"a": 1})) }),
            FromApp::Reply(Reply { id: 5, result: Err(ToolError::not_found("no task 9")) }),
        ] {
            let line = line_of(&sent);
            assert!(line.ends_with('\n') && !line[..line.len() - 1].contains('\n'));
            let back: FromApp = serde_json::from_str(line.trim_end()).expect("reads back");
            assert_eq!(back, sent);
        }
    }
}
