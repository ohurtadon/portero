//! Live annotations from agents (design, section 5.2).
//!
//! An annotation is bound to the `(pid, start)` identity of the process that listened on the port
//! when it was written. It disappears when that process no longer holds the port, when its TTL
//! expires, or when its origin clears it. Nothing is persisted.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use portinel_core::{ProcessId, Snapshot};
use portinel_manifest::{BadgeTone, Block, parse_panel_blocks};
use serde_json::Value;
use tokio::sync::watch;

/// Largest annotation: title and blocks as JSON.
pub const MAX_ANNOTATION_BYTES: usize = 32 * 1024;
/// Most annotations bound to one process.
pub const MAX_PER_PROCESS: usize = 20;
/// Longest TTL.
pub const MAX_TTL_SECONDS: u64 = 24 * 60 * 60;
/// Longest origin name, in characters.
pub const MAX_ORIGIN_CHARS: usize = 64;
/// Longest title, in characters.
pub const MAX_TITLE_CHARS: usize = 200;

/// Presentation tone of a badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    /// Informational.
    Info,
    /// Successful.
    Ok,
    /// Warning.
    Warn,
    /// Error.
    Error,
}

/// A validated typed block (design, section 5.3). Secret values stay in the store: only the app
/// reveals them, on an explicit user action.
#[derive(Clone, PartialEq, Eq)]
pub enum AnnotationBlock {
    /// Plain text.
    Text(String),
    /// Key-value pairs.
    Kv(Vec<[String; 2]>),
    /// A text table.
    Table {
        /// Column headings.
        columns: Vec<String>,
        /// One cell per column.
        rows: Vec<Vec<String>>,
        /// Headings whose cells are secret.
        secret_columns: Vec<String>,
    },
    /// An HTTP or HTTPS link.
    Link {
        /// Display label.
        label: String,
        /// Target.
        url: String,
    },
    /// A status badge.
    Badge {
        /// Short text.
        text: String,
        /// Tone.
        tone: Tone,
    },
    /// A hidden value.
    Secret {
        /// Display label.
        label: String,
        /// Sensitive value.
        value: String,
    },
}

impl fmt::Debug for AnnotationBlock {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self {
            Self::Text(_) => "text",
            Self::Kv(_) => "kv",
            Self::Table { .. } => "table",
            Self::Link { .. } => "link",
            Self::Badge { .. } => "badge",
            Self::Secret { .. } => "secret",
        };
        formatter
            .debug_tuple("AnnotationBlock")
            .field(&kind)
            .finish()
    }
}

impl From<Block> for AnnotationBlock {
    fn from(block: Block) -> Self {
        match block {
            Block::Text { text } => Self::Text(text),
            Block::Kv { items } => Self::Kv(items),
            Block::Table {
                columns,
                rows,
                secret_columns,
            } => Self::Table {
                columns,
                rows,
                secret_columns,
            },
            Block::Link { label, url } => Self::Link { label, url },
            Block::Badge { text, tone } => Self::Badge {
                text,
                tone: match tone {
                    BadgeTone::Info => Tone::Info,
                    BadgeTone::Ok => Tone::Ok,
                    BadgeTone::Warn => Tone::Warn,
                    BadgeTone::Error => Tone::Error,
                },
            },
            Block::Secret { label, value } => Self::Secret { label, value },
        }
    }
}

/// One live annotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    /// Name of the client that wrote it, such as "Claude Code". Self-declared by the client.
    pub origin: String,
    /// Annotated port.
    pub port: u16,
    /// Process that held the port when the annotation was written.
    pub process: ProcessId,
    /// Title.
    pub title: String,
    /// Typed content.
    pub blocks: Vec<AnnotationBlock>,
    /// Unix time in seconds after which the annotation is dropped.
    pub expires_at: Option<u64>,
}

/// Why an annotation was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AnnotateError {
    /// The content is invalid; the field path never contains input values.
    #[error("invalid annotation at {0}")]
    Invalid(String),
    /// The annotation exceeds [`MAX_ANNOTATION_BYTES`].
    #[error("annotation exceeds 32 KiB")]
    TooLarge,
    /// No listener holds the port.
    #[error("no listener on this port")]
    NotListening,
    /// Several processes hold the port, so the owner is ambiguous.
    #[error("several processes listen on this port")]
    Ambiguous,
    /// The process already has [`MAX_PER_PROCESS`] annotations.
    #[error("the process has too many annotations")]
    LimitExceeded,
}

/// What a client asks to show on a port.
pub struct AnnotationRequest<'a> {
    /// Client name.
    pub origin: &'a str,
    /// Port to annotate.
    pub port: u16,
    /// Title.
    pub title: &'a str,
    /// Raw JSON array of typed blocks.
    pub blocks: &'a Value,
    /// Optional TTL in seconds, at most [`MAX_TTL_SECONDS`].
    pub ttl_seconds: Option<u64>,
}

type Key = (String, u16);

/// In-memory annotations shared by the socket and the app.
#[derive(Debug)]
pub struct AnnotationStore {
    entries: Mutex<BTreeMap<Key, Annotation>>,
    changed: watch::Sender<u64>,
}

impl Default for AnnotationStore {
    fn default() -> Self {
        Self {
            entries: Mutex::default(),
            changed: watch::Sender::new(0),
        }
    }
}

impl AnnotationStore {
    /// Creates or replaces the origin's annotation on a port of the given snapshot.
    ///
    /// # Errors
    /// Returns an error if the content is invalid or too large, the port has no single owner,
    /// or its process already has too many annotations.
    pub fn annotate(
        &self,
        request: &AnnotationRequest<'_>,
        snapshot: &Snapshot,
    ) -> Result<(), AnnotateError> {
        self.annotate_at(request, snapshot, unix_now())
    }

    fn annotate_at(
        &self,
        request: &AnnotationRequest<'_>,
        snapshot: &Snapshot,
        now: u64,
    ) -> Result<(), AnnotateError> {
        let origin = request.origin.trim();
        if origin.is_empty()
            || origin.chars().count() > MAX_ORIGIN_CHARS
            || origin.chars().any(char::is_control)
        {
            return Err(AnnotateError::Invalid("origin".into()));
        }
        if request.title.trim().is_empty()
            || request.title.chars().count() > MAX_TITLE_CHARS
            || request.title.chars().any(char::is_control)
        {
            return Err(AnnotateError::Invalid("title".into()));
        }
        let ttl = match request.ttl_seconds {
            Some(0) => return Err(AnnotateError::Invalid("ttl_seconds".into())),
            Some(ttl) if ttl > MAX_TTL_SECONDS => {
                return Err(AnnotateError::Invalid("ttl_seconds".into()));
            }
            ttl => ttl,
        };
        let blocks_json = serde_json::to_string(request.blocks)
            .map_err(|_| AnnotateError::Invalid("blocks".into()))?;
        if blocks_json.len() + request.title.len() > MAX_ANNOTATION_BYTES {
            return Err(AnnotateError::TooLarge);
        }
        let blocks = parse_panel_blocks(&blocks_json)
            .map_err(|error| AnnotateError::Invalid(error.field().replacen('$', "blocks", 1)))?
            .into_iter()
            .map(AnnotationBlock::from)
            .collect();
        let process = owner(snapshot, request.port)?;

        let key = (origin.to_owned(), request.port);
        let mut entries = lock(&self.entries);
        let bound = entries
            .iter()
            .filter(|(entry, annotation)| **entry != key && annotation.process == process)
            .count();
        if bound >= MAX_PER_PROCESS {
            return Err(AnnotateError::LimitExceeded);
        }
        entries.insert(
            key,
            Annotation {
                origin: origin.to_owned(),
                port: request.port,
                process,
                title: request.title.to_owned(),
                blocks,
                expires_at: ttl.map(|ttl| now.saturating_add(ttl)),
            },
        );
        drop(entries);
        self.bump();
        Ok(())
    }

    /// Removes the origin's annotation on a port. Returns whether one existed.
    pub fn clear(&self, origin: &str, port: u16) -> bool {
        let removed = lock(&self.entries)
            .remove(&(origin.trim().to_owned(), port))
            .is_some();
        if removed {
            self.bump();
        }
        removed
    }

    /// Drops annotations whose process no longer holds their port, or whose TTL expired, and
    /// returns the rest in origin and port order.
    pub fn live(&self, snapshot: &Snapshot) -> Vec<Annotation> {
        self.live_at(snapshot, unix_now())
    }

    fn live_at(&self, snapshot: &Snapshot, now: u64) -> Vec<Annotation> {
        let mut entries = lock(&self.entries);
        let before = entries.len();
        entries.retain(|_, annotation| {
            annotation.expires_at.is_none_or(|expiry| expiry > now)
                && holds(snapshot, annotation.port, annotation.process)
        });
        let pruned = entries.len() != before;
        let live = entries.values().cloned().collect();
        drop(entries);
        if pruned {
            self.bump();
        }
        live
    }

    /// Changes whenever an annotation is added, replaced, cleared or dropped.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    fn bump(&self) {
        self.changed
            .send_modify(|version| *version = version.wrapping_add(1));
    }
}

fn listeners(snapshot: &Snapshot) -> impl Iterator<Item = &portinel_core::SnapshotListener> {
    snapshot
        .projects
        .iter()
        .flat_map(|group| &group.listeners)
        .chain(&snapshot.no_project)
        .chain(&snapshot.system)
}

fn owner(snapshot: &Snapshot, port: u16) -> Result<ProcessId, AnnotateError> {
    let mut owners = listeners(snapshot)
        .filter(|entry| entry.listener.port == port)
        .map(|entry| entry.listener.process);
    let first = owners.next().ok_or(AnnotateError::NotListening)?;
    if owners.any(|other| other != first) {
        return Err(AnnotateError::Ambiguous);
    }
    Ok(first)
}

fn holds(snapshot: &Snapshot, port: u16, process: ProcessId) -> bool {
    listeners(snapshot)
        .any(|entry| entry.listener.port == port && entry.listener.process == process)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use portinel_core::{Category, Listener, Protocol, SnapshotListener};
    use serde_json::json;

    fn snapshot(listeners: &[(u16, u32, u64)]) -> Snapshot {
        Snapshot {
            no_project: listeners
                .iter()
                .map(|&(port, pid, start)| SnapshotListener {
                    listener: Listener {
                        port,
                        protocol: Protocol::Tcp,
                        addresses: vec![],
                        process: ProcessId { pid, start },
                    },
                    process: None,
                    category: Category::Development,
                    http: None,
                    container: None,
                })
                .collect(),
            ..Snapshot::default()
        }
    }

    fn request<'a>(origin: &'a str, port: u16, blocks: &'a Value) -> AnnotationRequest<'a> {
        AnnotationRequest {
            origin,
            port,
            title: "Search API",
            blocks,
            ttl_seconds: None,
        }
    }

    #[test]
    fn binds_to_the_listening_process_and_replaces_per_origin_and_port() {
        let store = AnnotationStore::default();
        let live = snapshot(&[(3000, 10, 1)]);
        let blocks = json!([
            {"type": "kv", "items": [["Branch", "feature/search"]]},
            {"type": "secret", "label": "Token", "value": "fixture-value"},
            {"type": "table", "columns": ["User", "PIN"], "rows": [["a", "1"]], "secret_columns": ["PIN"]}
        ]);
        let mut changes = store.subscribe();
        store
            .annotate(&request("Claude Code", 3000, &blocks), &live)
            .unwrap();
        assert!(changes.has_changed().unwrap());
        changes.mark_unchanged();
        let empty = json!([]);
        store
            .annotate(&request("Claude Code", 3000, &empty), &live)
            .unwrap();
        store
            .annotate(&request("Codex", 3000, &blocks), &live)
            .unwrap();
        let annotations = store.live(&live);
        assert_eq!(annotations.len(), 2);
        assert_eq!(annotations[0].origin, "Claude Code");
        assert_eq!(annotations[0].blocks, []);
        assert_eq!(annotations[1].process, ProcessId { pid: 10, start: 1 });
        assert!(!format!("{annotations:?}").contains("fixture-value"));

        assert!(store.clear("Codex", 3000));
        assert!(!store.clear("Codex", 3000));
        assert_eq!(store.live(&live).len(), 1);
    }

    #[test]
    fn drops_annotations_when_the_process_dies_or_the_pid_is_reused() {
        let store = AnnotationStore::default();
        let blocks = json!([]);
        store
            .annotate(
                &request("Claude Code", 3000, &blocks),
                &snapshot(&[(3000, 10, 1)]),
            )
            .unwrap();
        let mut changes = store.subscribe();
        changes.mark_unchanged();
        assert_eq!(store.live(&snapshot(&[(3000, 10, 2)])), []);
        assert!(changes.has_changed().unwrap());
        assert_eq!(store.live(&snapshot(&[(3000, 10, 1)])), []);
    }

    #[test]
    fn expires_after_the_ttl() {
        let store = AnnotationStore::default();
        let live = snapshot(&[(3000, 10, 1)]);
        let blocks = json!([]);
        let mut timed = request("Claude Code", 3000, &blocks);
        timed.ttl_seconds = Some(60);
        store.annotate_at(&timed, &live, 1_000).unwrap();
        assert_eq!(store.live_at(&live, 1_059)[0].expires_at, Some(1_060));
        assert_eq!(store.live_at(&live, 1_060), []);
    }

    #[test]
    fn validates_content_ttl_ownership_size_and_per_process_limit() {
        let store = AnnotationStore::default();
        let live = snapshot(&[(3000, 10, 1), (4000, 20, 1), (4000, 21, 1)]);
        let empty = json!([]);
        let invalid = |blocks: Value, field: &str| {
            assert_eq!(
                store.annotate(&request("Claude Code", 3000, &blocks), &live),
                Err(AnnotateError::Invalid(field.into()))
            );
        };
        invalid(
            json!([{"type": "html", "html": "<b>x</b>"}]),
            "blocks[0].type",
        );
        invalid(
            json!([{"type": "link", "label": "x", "url": "javascript:alert(1)"}]),
            "blocks[0].url",
        );
        invalid(
            json!([{"type": "text", "text": "x".repeat(2_001)}]),
            "blocks[0].text",
        );
        invalid(json!({"type": "text"}), "blocks");
        for (origin, title, ttl, field) in [
            ("", "Title", None, "origin"),
            ("Bad\norigin", "Title", None, "origin"),
            ("Claude Code", " ", None, "title"),
            ("Claude Code", "Title", Some(0), "ttl_seconds"),
            (
                "Claude Code",
                "Title",
                Some(MAX_TTL_SECONDS + 1),
                "ttl_seconds",
            ),
        ] {
            let request = AnnotationRequest {
                origin,
                port: 3000,
                title,
                blocks: &empty,
                ttl_seconds: ttl,
            };
            assert_eq!(
                store.annotate(&request, &live),
                Err(AnnotateError::Invalid(field.into()))
            );
        }
        let large = Value::Array(vec![json!({"type": "text", "text": "x".repeat(2_000)}); 17]);
        assert_eq!(
            store.annotate(&request("Claude Code", 3000, &large), &live),
            Err(AnnotateError::TooLarge)
        );
        assert_eq!(
            store.annotate(&request("Claude Code", 5000, &empty), &live),
            Err(AnnotateError::NotListening)
        );
        assert_eq!(
            store.annotate(&request("Claude Code", 4000, &empty), &live),
            Err(AnnotateError::Ambiguous)
        );

        for index in 0..MAX_PER_PROCESS {
            store
                .annotate(&request(&format!("client {index}"), 3000, &empty), &live)
                .unwrap();
        }
        assert_eq!(
            store.annotate(&request("one more", 3000, &empty), &live),
            Err(AnnotateError::LimitExceeded)
        );
        store
            .annotate(&request("client 0", 3000, &empty), &live)
            .unwrap();
    }
}
