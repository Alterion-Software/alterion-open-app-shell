//! What the planner did, numbered, so an assistant can ask "what changed since
//! I last looked".
//!
//! Every event gets the next number in one sequence. A cursor is simply the
//! last number somebody has seen, which makes the question cheap to ask and
//! impossible to answer twice: whatever came after the cursor, in order, and
//! the new cursor to ask with next time.
//!
//! The log is a ring. An assistant that stops asking for an afternoon has its
//! cursor fall off the back, and the answer says so (`missed`) rather than
//! quietly pretending the gap was empty, so it knows to read the plan again
//! instead of trusting a partial picture.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;
use web_time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How many events are kept for a cursor to catch up from.
pub const KEPT: usize = 2000;

/// The most events one answer carries. More waiting is said with `more`.
pub const PER_ANSWER: usize = 200;

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Its place in the sequence, from 1.
    pub seq: u64,
    /// What sort of thing: `task_added`, `selection_changed`, and so on. The
    /// application decides the kinds; this module only numbers them.
    pub kind: String,
    /// When, as milliseconds since the Unix epoch.
    pub at_ms: u64,
    /// The details, in whatever shape the kind calls for.
    pub data: Value,
}

/// The answer to "what happened after this cursor".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Batch {
    /// What to pass as `since` next time.
    pub cursor: u64,
    pub events: Vec<Event>,
    /// Events between the cursor asked about and the oldest one kept were
    /// dropped. Read the plan again rather than trusting this batch to be
    /// everything.
    pub missed: bool,
    /// More events are waiting than one answer carries. Ask again at once.
    pub more: bool,
}

struct Ring {
    events: VecDeque<Event>,
    next: u64,
}

/// The numbered log, shared between the thread that adds to it and the ones
/// waiting on it.
pub struct EventLog {
    ring: Mutex<Ring>,
    arrived: Condvar,
}

impl Default for EventLog {
    fn default() -> Self {
        Self::new()
    }
}

impl EventLog {
    pub fn new() -> Self {
        EventLog { ring: Mutex::new(Ring { events: VecDeque::new(), next: 1 }), arrived: Condvar::new() }
    }

    /// Add an event, wake anybody waiting, and return it as numbered.
    pub fn push(&self, kind: &str, data: Value) -> Event {
        let at_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        let event = Event { seq: ring.next, kind: kind.to_string(), at_ms, data };
        ring.next += 1;
        ring.events.push_back(event.clone());
        while ring.events.len() > KEPT {
            ring.events.pop_front();
        }
        drop(ring);
        self.arrived.notify_all();
        event
    }

    /// The newest number handed out, or 0 before anything has happened.
    pub fn head(&self) -> u64 {
        self.ring.lock().unwrap_or_else(PoisonError::into_inner).next - 1
    }

    /// Everything after `since`, waiting up to `patience` for something to
    /// arrive when nothing has yet.
    ///
    /// `None` means "from now": the caller has no cursor yet and wants the
    /// next thing that happens, not the whole backlog.
    pub fn wait_since(&self, since: Option<u64>, patience: Duration) -> Batch {
        let deadline = Instant::now() + patience;
        let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        let since = since.unwrap_or(ring.next - 1);
        loop {
            let batch = Self::collect(&ring, since);
            if !batch.events.is_empty() || batch.missed {
                return batch;
            }
            let now = Instant::now();
            if now >= deadline {
                return batch;
            }
            ring = self
                .arrived
                .wait_timeout(ring, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn collect(ring: &Ring, since: u64) -> Batch {
        let head = ring.next - 1;
        // A cursor from the future is one from an earlier run of the
        // application, whose numbering started again. Everything kept is
        // newer than whatever it saw, and some of it may have gone.
        let since = if since > head { 0 } else { since };
        let oldest = ring.events.front().map_or(ring.next, |event| event.seq);
        let missed = since + 1 < oldest && since < head;
        let mut events: Vec<Event> = ring.events.iter().filter(|event| event.seq > since).cloned().collect();
        let more = events.len() > PER_ANSWER;
        events.truncate(PER_ANSWER);
        let cursor = events.last().map_or(since.max(oldest.saturating_sub(1)).min(head), |event| event.seq);
        Batch { cursor, events, missed, more }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_cursor_returns_only_what_came_after_it() {
        let log = EventLog::new();
        assert_eq!(log.head(), 0);
        log.push("task_added", json!({"uid": 1}));
        log.push("task_added", json!({"uid": 2}));
        let first = log.wait_since(Some(0), Duration::ZERO);
        assert_eq!(first.events.len(), 2);
        assert_eq!(first.cursor, 2);
        assert!(!first.missed && !first.more);

        log.push("task_removed", json!({"uid": 1}));
        let second = log.wait_since(Some(first.cursor), Duration::ZERO);
        assert_eq!(second.events.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), ["task_removed"]);
        assert_eq!(second.cursor, 3);

        let nothing = log.wait_since(Some(second.cursor), Duration::ZERO);
        assert!(nothing.events.is_empty());
        assert_eq!(nothing.cursor, 3);
    }

    #[test]
    fn no_cursor_means_from_now() {
        let log = EventLog::new();
        log.push("old", Value::Null);
        let batch = log.wait_since(None, Duration::ZERO);
        assert!(batch.events.is_empty());
        assert_eq!(batch.cursor, 1);
    }

    #[test]
    fn a_waiter_is_woken_by_the_next_event() {
        let log = std::sync::Arc::new(EventLog::new());
        let writer = std::sync::Arc::clone(&log);
        let pusher = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            writer.push("selection_changed", json!({"uids": [3]}));
        });
        let started = Instant::now();
        let batch = log.wait_since(Some(0), Duration::from_secs(10));
        pusher.join().expect("the pusher finishes");
        assert_eq!(batch.events.len(), 1);
        assert!(started.elapsed() < Duration::from_secs(5), "woken, not timed out");
    }

    #[test]
    fn a_cursor_that_fell_off_the_ring_says_so() {
        let log = EventLog::new();
        for n in 0..(KEPT + 10) {
            log.push("tick", json!(n));
        }
        let batch = log.wait_since(Some(3), Duration::ZERO);
        assert!(batch.missed);
        assert!(batch.more);
        assert_eq!(batch.events.len(), PER_ANSWER);
        assert_eq!(batch.events[0].seq, 11);
        assert_eq!(batch.cursor, 10 + PER_ANSWER as u64);
    }

    #[test]
    fn a_cursor_from_an_earlier_run_starts_again() {
        let log = EventLog::new();
        log.push("one", Value::Null);
        let batch = log.wait_since(Some(500), Duration::ZERO);
        assert_eq!(batch.events.len(), 1);
        assert_eq!(batch.cursor, 1);
    }
}
