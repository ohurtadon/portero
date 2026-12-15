//! Wire types shared by the socket server, the CLI and `portinel ls --json`.
//!
//! Every document carries `"version": 1`. Adding a field is compatible; removing or changing
//! one requires a new version (design, section 3).

use std::net::IpAddr;
use std::path::Path;

use portinel_core::{
    Category, HttpProbeResult, ProcessId, ProjectGroup, Protocol, Snapshot, SnapshotListener,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Annotation, AnnotationBlock, Event, Tone};

/// Version of the socket protocol and of the JSON documents it carries.
pub const PROTOCOL_VERSION: u8 = 1;
/// Most log lines a single `service_logs` call returns.
pub const MAX_LOG_LINES: usize = 2_000;
/// Log lines returned when a request does not ask for a count.
pub const DEFAULT_LOG_LINES: usize = 200;

/// JSON-RPC method names served on the socket.
pub mod method {
    /// Protocol handshake.
    pub const HELLO: &str = "hello";
    /// Listening ports grouped by project.
    pub const PORTS_LIST: &str = "ports_list";
    /// Details of one port.
    pub const PORT_INFO: &str = "port_info";
    /// Manifest services of one project.
    pub const SERVICE_LIST: &str = "service_list";
    /// Start a trusted service.
    pub const SERVICE_START: &str = "service_start";
    /// Stop a trusted service.
    pub const SERVICE_STOP: &str = "service_stop";
    /// Restart a trusted service.
    pub const SERVICE_RESTART: &str = "service_restart";
    /// Last lines of a launched service's log.
    pub const SERVICE_LOGS: &str = "service_logs";
    /// Whether a port is free, and a free port to use.
    pub const PORT_FREE: &str = "port_free";
    /// Create or replace the caller's annotation on a port.
    pub const PORT_ANNOTATE: &str = "port_annotate";
    /// Remove the caller's annotation from a port.
    pub const PORT_CLEAR_ANNOTATION: &str = "port_clear_annotation";
    /// Receive listener events as `event` notifications.
    pub const SUBSCRIBE: &str = "subscribe";
    /// Notification name for listener events.
    pub const EVENT: &str = "event";
}

/// A JSON-RPC 2.0 request or notification.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// Always `"2.0"`.
    pub jsonrpc: String,
    /// Absent for notifications, which get no response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    /// Method name.
    pub method: String,
    /// Named parameters, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// A JSON-RPC 2.0 response or server notification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    /// Always `"2.0"`.
    pub jsonrpc: String,
    /// Request ID; `null` when the request could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    /// Successful result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
    /// Set on notifications from the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// Notification parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl Response {
    pub(crate) fn success(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id: Some(id),
            result: Some(result),
            error: None,
            method: None,
            params: None,
        }
    }

    pub(crate) fn failure(id: Value, error: RpcError) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id: Some(id),
            result: None,
            error: Some(error),
            method: None,
            params: None,
        }
    }

    pub(crate) fn notification(method: &str, params: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id: None,
            result: None,
            error: None,
            method: Some(method.into()),
            params: Some(params),
        }
    }
}

/// A JSON-RPC error. `data.reason` carries a stable machine-readable reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
pub struct RpcError {
    /// JSON-RPC error code.
    pub code: i64,
    /// Short English description without user data.
    pub message: String,
    /// `{"reason": …}` for errors defined by Portinel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<ErrorData>,
}

/// Machine-readable error details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorData {
    /// Stable reason identifier.
    pub reason: ErrorReason,
}

/// Stable reasons for Portinel's own errors (code `-32000`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorReason {
    /// No scan is available yet, or the last one failed.
    Unavailable,
    /// The project, manifest or service is unknown.
    NotFound,
    /// The manifest is not trusted in the app, or its commands changed since approval.
    Untrusted,
    /// The manifest is trusted, but the user has not allowed the CLI and agents to control
    /// its services.
    NotAllowed,
    /// A service listed in `requires` is not running.
    DependencyUnavailable,
    /// The app listed in `requires_app` is not running.
    AppUnavailable,
    /// Another action owns the service, or it is already active.
    Busy,
    /// Portinel does not own the service's process and it has no stop command.
    CannotStop,
    /// A command could not be launched or exited unsuccessfully.
    Failed,
    /// No log exists for this service.
    LogsUnavailable,
    /// Too many connections; try again later.
    Overloaded,
    /// Several processes listen on the port.
    Ambiguous,
    /// The process already has the most annotations allowed.
    LimitExceeded,
    /// More than 10 writes per second on this connection.
    RateLimited,
    /// A reason this client does not know yet.
    #[serde(other)]
    Unknown,
}

impl ErrorReason {
    fn message(self) -> &'static str {
        match self {
            Self::Unavailable => "no listener scan is available",
            Self::NotFound => "unknown project or service",
            Self::Untrusted => "manifest requires approval in the Portinel app",
            Self::NotAllowed => {
                "the user has not allowed the CLI and agents to control this project's services; \
                 only the user can allow it, in the Portinel app"
            }
            Self::DependencyUnavailable => "a required service is not running",
            Self::AppUnavailable => "a required app is not running",
            Self::Busy => "service is already active or busy",
            Self::CannotStop => "Portinel cannot stop this service",
            Self::Failed => "service command failed",
            Self::LogsUnavailable => "logs are unavailable",
            Self::Overloaded => "too many connections",
            Self::Ambiguous => "several processes listen on this port",
            Self::LimitExceeded => "the process has too many annotations",
            Self::RateLimited => "too many writes; wait a second",
            Self::Unknown => "unknown error",
        }
    }
}

impl RpcError {
    /// Code for Portinel's own errors; the reason is in `data`.
    pub const SERVER: i64 = -32_000;
    /// The line is not valid JSON.
    pub const PARSE: i64 = -32_700;
    /// The JSON is not a valid request.
    pub const INVALID_REQUEST: i64 = -32_600;
    /// The method does not exist.
    pub const METHOD_NOT_FOUND: i64 = -32_601;
    /// The parameters are invalid.
    pub const INVALID_PARAMS: i64 = -32_602;

    /// A Portinel error with a stable reason.
    #[must_use]
    pub fn reason(reason: ErrorReason) -> Self {
        Self {
            code: Self::SERVER,
            message: reason.message().into(),
            data: Some(ErrorData { reason }),
        }
    }

    pub(crate) fn standard(code: i64, message: &str) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// The Portinel reason, if this is one of Portinel's own errors.
    #[must_use]
    pub fn portinel_reason(&self) -> Option<ErrorReason> {
        self.data.as_ref().map(|data| data.reason)
    }
}

/// `hello` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// [`PROTOCOL_VERSION`].
    pub protocol: u8,
    /// Version of the serving app.
    pub server_version: String,
}

/// `ports_list` parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortsListParams {
    /// Include system listeners.
    #[serde(default)]
    pub include_system: bool,
    /// Only this project, by repository root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

/// `port_info` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortInfoParams {
    /// TCP port.
    pub port: u16,
}

/// Parameters that name one project by its canonical repository root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectParams {
    /// Canonical repository root.
    pub root: String,
}

/// Parameters that name one manifest service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceParams {
    /// Canonical repository root.
    pub root: String,
    /// Service ID from `portinel.json`.
    pub id: String,
}

/// `service_logs` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceLogsParams {
    /// Canonical repository root.
    pub root: String,
    /// Service ID from `portinel.json`.
    pub id: String,
    /// Number of lines, at most [`MAX_LOG_LINES`].
    #[serde(default)]
    pub lines: Option<usize>,
}

/// `port_free` parameters. Without a port, only a suggestion is returned.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortFreeParams {
    /// Port to check; also the first candidate for the suggestion.
    #[serde(default)]
    pub port: Option<u16>,
    /// First port of the search range (default 3000).
    #[serde(default)]
    pub range_start: Option<u16>,
    /// Last port of the search range (default 9999).
    #[serde(default)]
    pub range_end: Option<u16>,
}

/// `port_free` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortFree {
    /// [`PROTOCOL_VERSION`].
    pub version: u8,
    /// The checked port, when one was given.
    pub port: Option<u16>,
    /// Whether the checked port is free.
    pub free: Option<bool>,
    /// A free port in the range, if any.
    pub suggestion: Option<u16>,
}

/// `port_annotate` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortAnnotateParams {
    /// Client name shown in the app, such as "Claude Code".
    pub origin: String,
    /// Annotated port.
    pub port: u16,
    /// Title.
    pub title: String,
    /// Typed blocks (design, section 5.3).
    #[serde(default = "empty_blocks")]
    pub blocks: Value,
    /// Optional lifetime, at most 86,400 seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_seconds: Option<u64>,
}

fn empty_blocks() -> Value {
    Value::Array(Vec::new())
}

/// `port_clear_annotation` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortClearParams {
    /// Client name used when annotating.
    pub origin: String,
    /// Annotated port.
    pub port: u16,
}

/// `port_clear_annotation` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cleared {
    /// Whether an annotation was removed.
    pub cleared: bool,
}

/// A port that a trusted or untrusted manifest declares for one of its services.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredPort {
    /// Canonical repository root.
    pub root: String,
    /// Service ID.
    pub service: String,
    /// Declared port.
    pub port: u16,
}

/// `ports_list` result and the `portinel ls --json` document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    /// [`PROTOCOL_VERSION`].
    pub version: u8,
    /// Development listeners grouped by repository.
    pub projects: Vec<ProjectRow>,
    /// Listeners outside a project.
    pub no_project: Vec<ListenerRow>,
    /// System listeners; empty unless requested.
    pub system: Vec<ListenerRow>,
}

impl Listing {
    /// Attaches live annotations to the listeners they are bound to.
    pub fn attach(&mut self, annotations: &[Annotation]) {
        for row in self.rows_mut() {
            row.attach(annotations);
        }
    }

    /// Names the manifest service that declares each project listener's port.
    pub fn name_services(&mut self, declared: &[DeclaredPort]) {
        for group in &mut self.projects {
            let root = canonical(&group.root);
            for row in &mut group.listeners {
                row.service = declared
                    .iter()
                    .find(|port| {
                        port.port == row.port
                            && (port.root == group.root || Some(&port.root) == root.as_ref())
                    })
                    .map(|port| ServiceTag {
                        id: port.service.clone(),
                        untrusted: true,
                    });
            }
        }
    }

    /// Keeps only the project with this root.
    pub fn only_project(&mut self, root: &str) {
        let wanted = canonical(root);
        self.projects.retain(|group| {
            group.root == root || (wanted.is_some() && canonical(&group.root) == wanted)
        });
        self.no_project.clear();
        self.system.clear();
    }

    fn rows_mut(&mut self) -> impl Iterator<Item = &mut ListenerRow> {
        self.projects
            .iter_mut()
            .flat_map(|group| &mut group.listeners)
            .chain(&mut self.no_project)
            .chain(&mut self.system)
    }

    /// Builds the listing document from a snapshot.
    #[must_use]
    pub fn new(snapshot: &Snapshot, include_system: bool) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            projects: snapshot.projects.iter().map(ProjectRow::from).collect(),
            no_project: snapshot.no_project.iter().map(ListenerRow::from).collect(),
            system: if include_system {
                snapshot.system.iter().map(ListenerRow::from).collect()
            } else {
                Vec::new()
            },
        }
    }
}

/// Listeners in one repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRow {
    /// Repository root.
    pub root: String,
    /// Display name.
    pub name: String,
    /// Current branch, when known.
    pub branch: Option<String>,
    /// Listeners in scan order.
    pub listeners: Vec<ListenerRow>,
}

impl From<&ProjectGroup> for ProjectRow {
    fn from(group: &ProjectGroup) -> Self {
        Self {
            root: path_text(&group.project.root),
            name: group.project.name.clone(),
            branch: group.project.branch.clone(),
            listeners: group.listeners.iter().map(ListenerRow::from).collect(),
        }
    }
}

/// One listener in a listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenerRow {
    /// Port number.
    pub port: u16,
    /// Transport protocol.
    pub protocol: Protocol,
    /// Bound local addresses.
    pub addresses: Vec<IpAddr>,
    /// Owning process identity.
    pub process_id: ProcessId,
    /// Owning process name, when known.
    pub process_name: Option<String>,
    /// Classification.
    pub category: Category,
    /// HTTP probe result. Title and favicon are untrusted page content.
    pub http: Option<HttpRow>,
    /// Manifest service that declares this port, when known. Its ID comes from the repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<ServiceTag>,
    /// Live annotations from agents. Their content is untrusted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<AnnotationRow>,
}

impl ListenerRow {
    fn attach(&mut self, annotations: &[Annotation]) {
        self.annotations = annotations
            .iter()
            .filter(|annotation| {
                annotation.port == self.port && annotation.process == self.process_id
            })
            .map(AnnotationRow::from)
            .collect();
    }
}

impl From<&SnapshotListener> for ListenerRow {
    fn from(entry: &SnapshotListener) -> Self {
        Self {
            port: entry.listener.port,
            protocol: entry.listener.protocol,
            addresses: entry.listener.addresses.clone(),
            process_id: entry.listener.process,
            process_name: entry.process.as_ref().map(|process| process.name.clone()),
            category: entry.category,
            http: entry.http.as_ref().map(HttpRow::from),
            service: None,
            annotations: Vec::new(),
        }
    }
}

/// An annotation as clients see it: secret values are never included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnotationRow {
    /// Self-declared client name.
    pub origin: String,
    /// Title.
    pub title: String,
    /// Typed blocks with secrets withheld.
    pub blocks: Vec<BlockRow>,
    /// Unix time in seconds when the annotation expires.
    pub expires_at: Option<u64>,
    /// Always `true`: written by a client, not by Portinel.
    pub untrusted: bool,
}

impl From<&Annotation> for AnnotationRow {
    fn from(annotation: &Annotation) -> Self {
        Self {
            origin: annotation.origin.clone(),
            title: annotation.title.clone(),
            blocks: annotation.blocks.iter().map(BlockRow::from).collect(),
            expires_at: annotation.expires_at,
            untrusted: true,
        }
    }
}

/// A typed block. Secret values and secret table cells are withheld (`null`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BlockRow {
    /// Plain text.
    Text {
        /// Text.
        text: String,
    },
    /// Key-value pairs.
    Kv {
        /// Pairs.
        items: Vec<[String; 2]>,
    },
    /// A table; cells of secret columns are `null`.
    Table {
        /// Headings.
        columns: Vec<String>,
        /// Cells.
        rows: Vec<Vec<Option<String>>>,
        /// Headings whose cells are withheld.
        secret_columns: Vec<String>,
    },
    /// A link.
    Link {
        /// Label.
        label: String,
        /// Target.
        url: String,
    },
    /// A badge.
    Badge {
        /// Text.
        text: String,
        /// Tone.
        tone: Tone,
    },
    /// A secret; only the user can reveal it, in the app.
    Secret {
        /// Label.
        label: String,
    },
}

impl From<&AnnotationBlock> for BlockRow {
    fn from(block: &AnnotationBlock) -> Self {
        match block {
            AnnotationBlock::Text(text) => Self::Text { text: text.clone() },
            AnnotationBlock::Kv(items) => Self::Kv {
                items: items.clone(),
            },
            AnnotationBlock::Table {
                columns,
                rows,
                secret_columns,
            } => Self::Table {
                columns: columns.clone(),
                rows: rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .zip(columns)
                            .map(|(cell, column)| {
                                (!secret_columns.contains(column)).then(|| cell.clone())
                            })
                            .collect()
                    })
                    .collect(),
                secret_columns: secret_columns.clone(),
            },
            AnnotationBlock::Link { label, url } => Self::Link {
                label: label.clone(),
                url: url.clone(),
            },
            AnnotationBlock::Badge { text, tone } => Self::Badge {
                text: text.clone(),
                tone: *tone,
            },
            AnnotationBlock::Secret { label, .. } => Self::Secret {
                label: label.clone(),
            },
        }
    }
}

/// HTTP probe metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpRow {
    /// Status code.
    pub status: u16,
    /// Untrusted page title.
    pub title: Option<String>,
    /// Untrusted same-origin favicon URL.
    pub favicon_url: Option<String>,
    /// Always `true`: the title and favicon come from the page.
    #[serde(default)]
    pub untrusted: bool,
}

impl From<&HttpProbeResult> for HttpRow {
    fn from(http: &HttpProbeResult) -> Self {
        Self {
            status: http.status,
            title: http.title.clone(),
            favicon_url: http.favicon_url.clone(),
            untrusted: true,
        }
    }
}

/// `port_info` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortInfo {
    /// [`PROTOCOL_VERSION`].
    pub version: u8,
    /// Requested port.
    pub port: u16,
    /// Every listener on the port, possibly none.
    pub listeners: Vec<ListenerDetail>,
}

impl PortInfo {
    /// Attaches live annotations to the listeners they are bound to.
    pub fn attach(&mut self, annotations: &[Annotation]) {
        for listener in &mut self.listeners {
            listener.row.attach(annotations);
        }
    }

    /// Collects every listener on `port`, system ones included.
    #[must_use]
    pub fn new(snapshot: &Snapshot, port: u16) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            port,
            listeners: snapshot
                .projects
                .iter()
                .flat_map(|group| &group.listeners)
                .chain(&snapshot.no_project)
                .chain(&snapshot.system)
                .filter(|entry| entry.listener.port == port)
                .map(ListenerDetail::from)
                .collect(),
        }
    }
}

/// Everything known about one listener. The command line is masked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenerDetail {
    /// Summary fields.
    #[serde(flatten)]
    pub row: ListenerRow,
    /// Process metadata, when it could be read.
    pub process: Option<ProcessDetail>,
    /// Publishing container, when known.
    pub container: Option<ContainerDetail>,
}

impl From<&SnapshotListener> for ListenerDetail {
    fn from(entry: &SnapshotListener) -> Self {
        Self {
            row: ListenerRow::from(entry),
            process: entry.process.as_ref().map(|process| ProcessDetail {
                name: process.name.clone(),
                executable: process.executable.as_deref().map(path_text),
                cwd: process.cwd.as_deref().map(path_text),
                uid: process.uid,
                project: process.project.as_ref().map(|project| ProjectDetail {
                    root: path_text(&project.root),
                    name: project.name.clone(),
                    branch: project.branch.clone(),
                }),
                masked_arguments: process.masked_arguments.clone(),
            }),
            container: entry.container.as_ref().map(|container| ContainerDetail {
                name: container.name.clone(),
                image: container.image.clone(),
                compose_project: container.compose_project.clone(),
            }),
        }
    }
}

/// Process metadata for `port_info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessDetail {
    /// Process name.
    pub name: String,
    /// Executable path.
    pub executable: Option<String>,
    /// Working directory.
    pub cwd: Option<String>,
    /// Owner's user ID.
    pub uid: Option<u32>,
    /// Git project of the working directory.
    pub project: Option<ProjectDetail>,
    /// Arguments with sensitive values masked.
    pub masked_arguments: Vec<String>,
}

/// A Git project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectDetail {
    /// Repository root.
    pub root: String,
    /// Display name.
    pub name: String,
    /// Current branch.
    pub branch: Option<String>,
}

/// Container metadata. Labels are untrusted local hints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerDetail {
    /// Container name.
    pub name: String,
    /// Image reference.
    pub image: Option<String>,
    /// Compose project.
    pub compose_project: Option<String>,
}

/// Trust state of a project's manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManifestTrust {
    /// Never approved.
    Untrusted,
    /// Approved and unchanged.
    Trusted,
    /// Executable fields changed since approval.
    Changed,
    /// The manifest is invalid.
    Invalid,
    /// The approval store could not be read safely.
    StoreUnavailable,
}

/// Lifecycle state of a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    /// Not running.
    Stopped,
    /// Running.
    Running,
    /// Some of a stack's ports are up.
    Partial,
    /// An action is in progress.
    Busy,
}

/// `service_list` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceList {
    /// [`PROTOCOL_VERSION`].
    pub version: u8,
    /// Canonical repository root.
    pub root: String,
    /// Project display name.
    pub name: String,
    /// Trust state; only `trusted` services can be started or stopped.
    pub trust: ManifestTrust,
    /// Declared services in manifest order.
    pub services: Vec<ServiceRow>,
    /// The user allowed the CLI and agents to start, stop and restart these services, in the
    /// app. Without it, those requests are refused with `not_allowed` even when trusted.
    #[serde(default)]
    pub external_control: bool,
    /// Always `true`: names and IDs come from the repository's `portinel.json`, which anyone with
    /// write access to it controls, including after the user trusted its commands.
    #[serde(default = "untrusted")]
    pub untrusted: bool,
}

/// The manifest service that declares a listener's port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceTag {
    /// Service ID from the repository's `portinel.json`.
    pub id: String,
    /// Always `true`: the ID is repository content.
    #[serde(default = "untrusted")]
    pub untrusted: bool,
}

const fn untrusted() -> bool {
    true
}

/// One declared service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceRow {
    /// Service ID.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Lifecycle state.
    pub status: ServiceStatus,
    /// Declared ports and whether each is listening.
    pub endpoints: Vec<EndpointRow>,
    /// Whether a stop action is available.
    pub can_stop: bool,
    /// Whether Portinel has a log for this service.
    pub has_logs: bool,
}

/// A declared port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointRow {
    /// Endpoint ID within the service.
    pub id: String,
    /// TCP port.
    pub port: u16,
    /// Whether a listener from this repository holds it.
    pub listening: bool,
}

/// `service_logs` result. Log lines are untrusted process output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceLogs {
    /// [`PROTOCOL_VERSION`].
    pub version: u8,
    /// Log lines, oldest first.
    pub lines: Vec<String>,
    /// Always `true`: the content comes from the service, not from Portinel.
    pub untrusted: bool,
}

/// The change an `event` notification describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// A listener appeared.
    PortOpened,
    /// A listener disappeared.
    PortClosed,
    /// A listener's metadata changed.
    StatusChanged,
}

/// `event` notification parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventNotice {
    /// [`PROTOCOL_VERSION`].
    pub version: u8,
    /// Kind of change.
    pub kind: EventKind,
    /// Current listener, or the last known one when closed.
    pub listener: ListenerRow,
    /// Prior listener for `status_changed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<ListenerRow>,
}

impl From<&Event> for EventNotice {
    fn from(event: &Event) -> Self {
        let (kind, listener, previous) = match event {
            Event::PortOpened(listener) => (EventKind::PortOpened, listener, None),
            Event::PortClosed(listener) => (EventKind::PortClosed, listener, None),
            Event::StatusChanged { previous, current } => (
                EventKind::StatusChanged,
                current,
                Some(ListenerRow::from(previous.as_ref())),
            ),
        };
        Self {
            version: PROTOCOL_VERSION,
            kind,
            listener: ListenerRow::from(listener.as_ref()),
            previous,
        }
    }
}

fn canonical(root: &str) -> Option<String> {
    Path::new(root)
        .canonicalize()
        .ok()
        .and_then(|path| path.into_os_string().into_string().ok())
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
