use serde::{Deserialize, Serialize};

use crate::service_control::ServiceState;

/// Trust status of a discovered manifest.
#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum TrustStatus {
    /// The user has not approved the current manifest.
    Untrusted,
    /// The current executable fields match the approved hash.
    Trusted,
    /// The executable fields differ from the approved hash.
    Changed,
    /// The manifest could not be read or validated.
    Invalid,
    /// The approval store could not be opened safely.
    StoreUnavailable,
}

/// Execution fields safe to display during review. Raw environment values are excluded.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, uniffi::Record)]
#[serde(deny_unknown_fields)]
pub struct ExecutionSummary {
    /// The declaration's stable ID.
    pub id: String,
    /// Whether the declaration is a stack.
    pub stack: bool,
    /// Normalized repository-relative working directory.
    pub directory: String,
    /// Start argument array with sensitive values masked.
    pub start: Vec<String>,
    /// Stop argument array with sensitive values masked.
    pub stop: Option<Vec<String>>,
    /// Names of environment overrides in sorted order.
    pub environment_keys: Vec<String>,
}

/// Exact manifest revision and safe command comparison presented for approval.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ManifestReview {
    /// Canonical project root.
    pub root: String,
    /// Hash of the version shown for review.
    pub revision: String,
    /// Last approved execution fields, when present.
    pub previous: Option<Vec<ExecutionSummary>>,
    /// Current execution fields.
    pub current: Vec<ExecutionSummary>,
}

/// Declared endpoint and the matching observed local listener, if any.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ManifestEndpoint {
    /// Stable within its service.
    pub id: String,
    /// Display name supplied by the project.
    pub name: String,
    /// Declared TCP port.
    pub port: u16,
    /// Optional link explicitly opened by the user.
    pub url: Option<String>,
    /// Whether an unambiguous listener from this repository holds the port.
    pub listening: bool,
}

/// Declared process or stack shown by the app.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ManifestService {
    /// ID unique within the project.
    pub id: String,
    /// Manifest display name.
    pub name: String,
    /// Optional service link.
    pub url: Option<String>,
    /// Declared port and component ports.
    pub endpoints: Vec<ManifestEndpoint>,
    /// Current observed or managed state.
    pub state: ServiceState,
    /// A supported stop action is available for the live service.
    pub can_stop: bool,
    /// The stack declares a stop command.
    pub has_stack_stop: bool,
    /// A private app-managed log exists for this service.
    pub has_logs: bool,
}

/// A display cell or an opaque handle to a value revealed explicitly in the app.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum PanelCell {
    /// Plain text.
    Text { value: String },
    /// Value unavailable until the user clicks Reveal.
    Hidden { id: String },
}

/// Badge tone safe to map to native UI styles.
#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum PanelTone {
    /// Informational.
    Info,
    /// Successful.
    Ok,
    /// Warning.
    Warn,
    /// Error.
    Error,
}

/// Fixed panel block with an explicit rendering type.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum PanelBlock {
    /// Plain text.
    Text { value: String },
    /// Labeled list of text pairs.
    Kv { rows: Vec<Vec<String>> },
    /// Text table with typed cells.
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<PanelCell>>,
    },
    /// Link opened by an explicit user action.
    Link { label: String, url: String },
    /// Labeled status.
    Badge { text: String, tone: PanelTone },
    /// Label and opaque handle. Only the reveal call returns a value.
    Secret { label: String, id: String },
}

/// One collapsible fixed panel.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ManifestPanel {
    /// Stable panel ID.
    pub id: String,
    /// User-supplied display title.
    pub title: String,
    /// Available typed blocks.
    pub blocks: Vec<PanelBlock>,
    /// Whether the source could be loaded and parsed.
    pub unavailable: bool,
}

/// Manifest data safe to include in the app's live menu snapshot.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ManifestView {
    /// Current approval state.
    pub status: TrustStatus,
    /// Optional location of invalid input.
    pub invalid_location: Option<ManifestLocation>,
    /// Current executable hash, when the manifest validates.
    pub revision: Option<String>,
    /// Declared services in display order.
    pub services: Vec<ManifestService>,
    /// Fixed panels with secrets held only in the Rust session.
    pub panels: Vec<ManifestPanel>,
}

/// A field and source position safe to report without any input values.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct ManifestLocation {
    /// JSON field path.
    pub field: String,
    /// Decoder line, when known.
    pub line: Option<u64>,
    /// Decoder column, when known.
    pub column: Option<u64>,
}
