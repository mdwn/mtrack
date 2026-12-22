// Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License along with
// this program. If not, see <https://www.gnu.org/licenses/>.
//
//! The ring buffer of recent log events that the TUI log pane, the web UI's
//! log stream and gRPC `Watch` all read.

use parking_lot::Mutex;
use std::collections::VecDeque;
use std::fmt::{self, Write as _};
use std::sync::{Arc, OnceLock};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

static LOG_BUFFER: OnceLock<Arc<LogBuffer>> = OnceLock::new();

/// The process's log buffer, once [`init_log_buffer`] has run.
pub fn log_buffer() -> Option<Arc<LogBuffer>> {
    LOG_BUFFER.get().cloned()
}

/// Creates the process's log buffer and returns the layer that fills it.
/// Panics if called twice.
pub fn init_log_buffer(capacity: usize) -> LogLayer {
    let buffer = Arc::new(LogBuffer::new(capacity));
    LOG_BUFFER
        .set(buffer.clone())
        .expect("log buffer already initialized");
    LogLayer { buffer }
}

/// The process's log buffer, created on first use, for tests that read the
/// global one.
#[cfg(test)]
pub(crate) fn shared_test_buffer() -> Arc<LogBuffer> {
    LOG_BUFFER
        .get_or_init(|| Arc::new(LogBuffer::new(100)))
        .clone()
}

/// A layer that captures log events into a buffer of its own, for tests that
/// need to see what was logged.
#[cfg(test)]
pub(crate) fn capture_layer(capacity: usize) -> (LogLayer, Arc<LogBuffer>) {
    let buffer = Arc::new(LogBuffer::new(capacity));
    (
        LogLayer {
            buffer: buffer.clone(),
        },
        buffer,
    )
}

/// One captured event.
#[derive(Clone, Debug)]
pub struct LogEntry {
    pub level: Level,
    pub target: String,
    /// The event's message, then its other fields as `key=value` the way the
    /// journal line shows them.
    pub message: String,
}

impl fmt::Display for LogEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}: {}", self.level, self.target, self.message)
    }
}

#[derive(Debug)]
struct Inner {
    entries: VecDeque<LogEntry>,
    /// The sequence number the next pushed entry gets. Entry `i` of
    /// `entries` has sequence `next_seq - entries.len() + i`.
    next_seq: u64,
}

/// The most recent `capacity` events. Every pushed entry takes the next
/// sequence number, so a reader that remembers the last one it saw is not
/// confused by eviction.
#[derive(Debug)]
pub struct LogBuffer {
    inner: Mutex<Inner>,
    capacity: usize,
}

impl LogBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(Inner {
                entries: VecDeque::with_capacity(capacity),
                next_seq: 0,
            }),
            capacity,
        }
    }

    /// Appends an entry, evicting the oldest when the buffer is full.
    pub fn push(&self, entry: LogEntry) {
        let mut inner = self.inner.lock();
        if inner.entries.len() >= self.capacity {
            inner.entries.pop_front();
        }
        inner.entries.push_back(entry);
        inner.next_seq += 1;
    }

    /// The entries with sequence `seq` or later that are still held, and the
    /// sequence to ask for next. A reader that fell behind past evicted
    /// entries gets what remains. Start at 0 to read everything held.
    pub fn entries_since(&self, seq: u64) -> (Vec<LogEntry>, u64) {
        let inner = self.inner.lock();
        let first_held = inner.next_seq - inner.entries.len() as u64;
        let skip = seq.saturating_sub(first_held) as usize;
        (
            inner.entries.iter().skip(skip).cloned().collect(),
            inner.next_seq,
        )
    }
}

/// A tracing layer that records events into a [`LogBuffer`].
pub struct LogLayer {
    buffer: Arc<LogBuffer>,
}

/// Writes an event the way `tracing_subscriber`'s default formatter does:
/// the message bare, then `key=value` for each other field, with strings
/// and `Debug` values as the formatter writes them.
#[derive(Default)]
struct EventVisitor {
    message: String,
    fields: String,
}

impl EventVisitor {
    fn into_message(self) -> String {
        match (self.message.is_empty(), self.fields.is_empty()) {
            (_, true) => self.message,
            (true, false) => self.fields,
            (false, false) => format!("{} {}", self.message, self.fields),
        }
    }
}

impl Visit for EventVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        } else {
            self.record_debug(field, &value);
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let name = field.name();
        if name == "message" {
            self.message = format!("{value:?}");
        } else {
            if !self.fields.is_empty() {
                self.fields.push(' ');
            }
            let _ = write!(
                self.fields,
                "{}={value:?}",
                name.strip_prefix("r#").unwrap_or(name)
            );
        }
    }
}

impl<S: Subscriber> Layer<S> for LogLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let metadata = event.metadata();
        let mut visitor = EventVisitor::default();
        event.record(&mut visitor);
        self.buffer.push(LogEntry {
            level: *metadata.level(),
            target: metadata.target().to_string(),
            message: visitor.into_message(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::Registry;
    use tracing_subscriber::layer::SubscriberExt;

    fn entry(message: &str) -> LogEntry {
        LogEntry {
            level: Level::INFO,
            target: "t".to_string(),
            message: message.to_string(),
        }
    }

    fn messages(entries: &[LogEntry]) -> Vec<&str> {
        entries.iter().map(|e| e.message.as_str()).collect()
    }

    mod ring_buffer_tests {
        use super::*;

        #[test]
        fn holds_entries_within_capacity() {
            let buffer = LogBuffer::new(3);
            for m in ["a", "b", "c"] {
                buffer.push(entry(m));
            }
            let (entries, next) = buffer.entries_since(0);
            assert_eq!(messages(&entries), ["a", "b", "c"]);
            assert_eq!(next, 3);
        }

        #[test]
        fn evicts_oldest_when_at_capacity() {
            let buffer = LogBuffer::new(2);
            for m in ["first", "second", "third"] {
                buffer.push(entry(m));
            }
            let (entries, next) = buffer.entries_since(0);
            assert_eq!(messages(&entries), ["second", "third"]);
            assert_eq!(next, 3);
        }

        #[test]
        fn capacity_one_always_has_latest() {
            let buffer = LogBuffer::new(1);
            for m in ["a", "b", "c"] {
                buffer.push(entry(m));
            }
            assert_eq!(messages(&buffer.entries_since(0).0), ["c"]);
        }

        #[test]
        fn a_reader_gets_only_what_is_new() {
            let buffer = LogBuffer::new(5);
            buffer.push(entry("a"));
            let (_, next) = buffer.entries_since(0);
            buffer.push(entry("b"));
            let (entries, next) = buffer.entries_since(next);
            assert_eq!(messages(&entries), ["b"]);
            assert!(buffer.entries_since(next).0.is_empty());
        }

        #[test]
        fn a_reader_keeps_up_after_the_buffer_is_full() {
            let buffer = LogBuffer::new(3);
            let mut next = 0;
            let mut seen = Vec::new();
            for i in 0..10 {
                buffer.push(entry(&format!("line {i}")));
                let (entries, n) = buffer.entries_since(next);
                next = n;
                seen.extend(entries.into_iter().map(|e| e.message));
            }
            let expected: Vec<String> = (0..10).map(|i| format!("line {i}")).collect();
            assert_eq!(seen, expected);
        }

        #[test]
        fn a_reader_that_fell_behind_gets_what_remains() {
            let buffer = LogBuffer::new(2);
            for m in ["a", "b", "c", "d"] {
                buffer.push(entry(m));
            }
            let (entries, next) = buffer.entries_since(1);
            assert_eq!(messages(&entries), ["c", "d"]);
            assert_eq!(next, 4);
        }
    }

    mod layer_tests {
        use super::*;

        fn capture(emit: impl FnOnce()) -> Vec<LogEntry> {
            let (layer, buffer) = capture_layer(10);
            let subscriber = Registry::default().with(layer);
            tracing::subscriber::with_default(subscriber, emit);
            buffer.entries_since(0).0
        }

        #[test]
        fn captures_level_target_and_message() {
            let entries = capture(|| tracing::warn!("warning message"));
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].level, Level::WARN);
            assert!(entries[0].target.contains("mtrack"), "{:?}", entries[0]);
            assert_eq!(entries[0].message, "warning message");
        }

        #[test]
        fn fields_follow_the_message_as_the_journal_shows_them() {
            let path = std::path::Path::new("shows/ambient.light");
            let err = std::io::Error::other("no such file");
            let entries = capture(|| {
                tracing::error!(show = %path.display(), err = %err, "Ambient light failed");
            });
            assert_eq!(
                entries[0].message,
                "Ambient light failed show=shows/ambient.light err=no such file"
            );
        }

        #[test]
        fn string_and_debug_fields_are_quoted_and_numbers_are_not() {
            let entries = capture(|| {
                tracing::info!(name = "a b", count = 3, flag = true, list = ?[1, 2], "done");
            });
            assert_eq!(
                entries[0].message,
                r#"done name="a b" count=3 flag=true list=[1, 2]"#
            );
        }

        #[test]
        fn an_event_with_fields_and_no_message_shows_the_fields() {
            let entries = capture(|| tracing::info!(count = 3, name = "x"));
            assert_eq!(entries[0].message, r#"count=3 name="x""#);
        }
    }
}
