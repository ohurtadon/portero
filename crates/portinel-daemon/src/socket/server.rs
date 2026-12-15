//! The app's Unix socket: same-user peers only, JSON-RPC 2.0 with one message per line.

use std::collections::VecDeque;
use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Semaphore, broadcast, watch};
use tokio::task::JoinHandle;

use super::protocol::{
    Cleared, DEFAULT_LOG_LINES, DeclaredPort, ErrorReason, EventNotice, Hello, Listing,
    MAX_LOG_LINES, PROTOCOL_VERSION, PortAnnotateParams, PortClearParams, PortFree, PortFreeParams,
    PortInfo, PortInfoParams, PortsListParams, ProjectParams, Request, Response, RpcError,
    ServiceList, ServiceLogs, ServiceLogsParams, ServiceParams, method,
};
use crate::{AnnotateError, AnnotationRequest, AnnotationStore, DaemonState, SnapshotUpdate};

/// Longest request line, newline excluded.
pub const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const MAX_CONNECTIONS: usize = 32;
/// Annotation writes allowed per connection in one second.
const WRITES_PER_SECOND: usize = 10;
const DEFAULT_RANGE: (u16, u16) = (3000, 9999);

/// A lifecycle action requested over the socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceVerb {
    /// `service_start`.
    Start,
    /// `service_stop`.
    Stop,
    /// `service_restart`.
    Restart,
}

/// Manifest services as seen by the app. Implementations enforce trust: the socket can only
/// act on services whose manifest the user approved in the app, and nothing here grants trust.
///
/// Calls run on a blocking thread and may take as long as the service's commands.
pub trait Services: Send + Sync + 'static {
    /// The project's declared services and trust state.
    ///
    /// # Errors
    /// Returns the reason the project or its manifest is unavailable.
    fn list(&self, root: &str) -> Result<ServiceList, ErrorReason>;

    /// Starts, stops or restarts a service from a trusted manifest.
    ///
    /// # Errors
    /// Returns the reason the action was refused or failed.
    fn act(&self, root: &str, id: &str, verb: ServiceVerb) -> Result<(), ErrorReason>;

    /// The last `lines` lines of the service's log, oldest first.
    ///
    /// # Errors
    /// Returns the reason the log is unavailable.
    fn logs(&self, root: &str, id: &str, lines: usize) -> Result<Vec<String>, ErrorReason>;

    /// Ports declared by discovered manifests, to name the service of a listener.
    fn declared_ports(&self) -> Vec<DeclaredPort> {
        Vec::new()
    }
}

/// What the socket serves.
pub struct SocketSources {
    /// The daemon's latest state.
    pub state: watch::Receiver<DaemonState>,
    /// Listener events for `subscribe`.
    pub events: broadcast::Receiver<Arc<SnapshotUpdate>>,
    /// Manifest services.
    pub services: Arc<dyn Services>,
    /// Live annotations, pruned on every new snapshot.
    pub annotations: Arc<AnnotationStore>,
}

/// Why the socket could not be served.
#[derive(Debug, thiserror::Error)]
pub enum BindError {
    /// The socket directory is not a private directory owned by this user.
    #[error("socket directory is not private")]
    InsecureDirectory,
    /// Another instance is serving the socket.
    #[error("another Portinel instance is running")]
    AlreadyRunning,
    /// Something other than a socket exists at the path.
    #[error("socket path is not a socket")]
    NotASocket,
    /// The operating system refused an operation.
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// A running socket server. Dropping it stops accepting and removes the socket file.
#[must_use]
pub struct SocketServer {
    task: JoinHandle<()>,
    path: PathBuf,
    identity: (u64, u64),
}

impl SocketServer {
    /// Binds `path` and serves it on the current Tokio runtime.
    ///
    /// The parent directory is created with mode `0700` if missing, and must be owned by this
    /// user with mode `0700`. A stale socket is replaced; a live one is left
    /// alone and reported as [`BindError::AlreadyRunning`].
    ///
    /// # Errors
    /// Returns an error if the directory is not private, another instance is serving, or the
    /// socket cannot be bound.
    ///
    /// # Panics
    /// Panics if called outside a Tokio runtime with I/O enabled.
    pub fn bind(path: &Path, sources: SocketSources) -> Result<Self, BindError> {
        let directory = path.parent().ok_or(BindError::InsecureDirectory)?;
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
        if !private_directory(directory)? {
            return Err(BindError::InsecureDirectory);
        }
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(metadata) if !metadata.file_type().is_socket() => {
                return Err(BindError::NotASocket);
            }
            Ok(_) => match std::os::unix::net::UnixStream::connect(path) {
                Ok(_) => return Err(BindError::AlreadyRunning),
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                    fs::remove_file(path)?;
                }
                Err(error) => return Err(error.into()),
            },
        }
        let listener = UnixListener::bind(path)?;
        fs::set_permissions(path, Permissions::from_mode(0o600))?;
        let metadata = fs::symlink_metadata(path)?;
        let shared = Arc::new(Shared {
            state: sources.state,
            events: sources.events,
            services: sources.services,
            annotations: sources.annotations,
        });
        Ok(Self {
            task: tokio::spawn(serve(listener, shared, current_uid())),
            path: path.into(),
            identity: (metadata.dev(), metadata.ino()),
        })
    }

    /// Path of the served socket.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SocketServer {
    fn drop(&mut self) {
        self.task.abort();
        if fs::symlink_metadata(&self.path)
            .is_ok_and(|metadata| (metadata.dev(), metadata.ino()) == self.identity)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub(crate) fn current_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

pub(crate) fn private_directory(directory: &Path) -> io::Result<bool> {
    let metadata = fs::symlink_metadata(directory)?;
    Ok(metadata.is_dir() && metadata.uid() == current_uid() && metadata.mode() & 0o777 == 0o700)
}

/// Whether a peer may use the socket: only the user running the app.
fn peer_allowed(peer: Option<u32>, own: u32) -> bool {
    peer == Some(own)
}

struct Shared {
    state: watch::Receiver<DaemonState>,
    events: broadcast::Receiver<Arc<SnapshotUpdate>>,
    services: Arc<dyn Services>,
    annotations: Arc<AnnotationStore>,
}

async fn serve(listener: UnixListener, shared: Arc<Shared>, own: u32) {
    let pruning = tokio::spawn(prune(Arc::clone(&shared)));
    accept(listener, shared, own).await;
    pruning.abort();
}

/// Drops annotations of processes that died in the same cycle as the scan that saw it.
async fn prune(shared: Arc<Shared>) {
    let mut state = shared.state.clone();
    loop {
        if let Some(snapshot) = state.borrow_and_update().snapshot.clone() {
            shared.annotations.live(&snapshot);
        }
        if state.changed().await.is_err() {
            return;
        }
    }
}

async fn accept(listener: UnixListener, shared: Arc<Shared>, own: u32) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let peer = stream.peer_cred().ok().map(|credentials| credentials.uid());
        if !peer_allowed(peer, own) {
            continue;
        }
        let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
            let busy = Response::failure(Value::Null, RpcError::reason(ErrorReason::Overloaded));
            let _ = stream.try_write(&encode(&busy));
            continue;
        };
        let shared = Arc::clone(&shared);
        tokio::spawn(async move {
            let _slot = slot;
            let _ = connection(stream, &shared).await;
        });
    }
}

enum Line {
    Complete,
    TooLong,
    End,
}

enum Step {
    Read(io::Result<Line>),
    Update(Option<Arc<SnapshotUpdate>>),
}

async fn connection(stream: UnixStream, shared: &Shared) -> io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    let mut events = None;
    let mut writes = Writes::default();
    let mut line = Vec::new();
    loop {
        let step = tokio::select! {
            read = read_line(&mut reader, &mut line) => Step::Read(read),
            update = next_update(&mut events) => Step::Update(update),
        };
        match step {
            Step::Read(read) => match read? {
                Line::End => return Ok(()),
                Line::TooLong => {
                    let error = RpcError::standard(RpcError::INVALID_REQUEST, "request too large");
                    write_response(&mut write, &Response::failure(Value::Null, error)).await?;
                    return Ok(());
                }
                Line::Complete => {
                    let handled = handle(shared, &line, &mut writes).await;
                    line.clear();
                    if handled.subscribe {
                        events = Some(shared.events.resubscribe());
                    }
                    if let Some(response) = handled.response {
                        write_response(&mut write, &response).await?;
                    }
                }
            },
            Step::Update(Some(update)) => {
                for event in &update.events {
                    let notice = serde_json::to_value(EventNotice::from(event))?;
                    write_response(&mut write, &Response::notification(method::EVENT, notice))
                        .await?;
                }
            }
            Step::Update(None) => events = None,
        }
    }
}

/// Reads one line into `line`, without its newline. Cancel-safe: partial input stays in `line`.
async fn read_line(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
) -> io::Result<Line> {
    loop {
        let remaining = (MAX_REQUEST_BYTES + 1).saturating_sub(line.len());
        if remaining == 0 {
            return Ok(Line::TooLong);
        }
        let read = (&mut *reader)
            .take(remaining as u64)
            .read_until(b'\n', line)
            .await?;
        if line.last() == Some(&b'\n') {
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.iter().all(u8::is_ascii_whitespace) {
                line.clear();
                continue;
            }
            return Ok(Line::Complete);
        }
        if read == 0 {
            return Ok(if line.len() > MAX_REQUEST_BYTES {
                Line::TooLong
            } else {
                Line::End
            });
        }
    }
}

async fn next_update(
    events: &mut Option<broadcast::Receiver<Arc<SnapshotUpdate>>>,
) -> Option<Arc<SnapshotUpdate>> {
    let Some(receiver) = events else {
        return std::future::pending().await;
    };
    loop {
        match receiver.recv().await {
            Ok(update) => return Some(update),
            Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return None,
        }
    }
}

async fn write_response(write: &mut OwnedWriteHalf, response: &Response) -> io::Result<()> {
    write.write_all(&encode(response)).await
}

fn encode(response: &Response) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(response).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// Recent annotation writes on one connection.
#[derive(Default)]
struct Writes(VecDeque<Instant>);

impl Writes {
    fn allow(&mut self, now: Instant) -> bool {
        while self
            .0
            .front()
            .is_some_and(|&write| now.duration_since(write) >= Duration::from_secs(1))
        {
            self.0.pop_front();
        }
        if self.0.len() >= WRITES_PER_SECOND {
            return false;
        }
        self.0.push_back(now);
        true
    }
}

struct Handled {
    response: Option<Response>,
    subscribe: bool,
}

async fn handle(shared: &Shared, line: &[u8], writes: &mut Writes) -> Handled {
    let reply = |response| Handled {
        response: Some(response),
        subscribe: false,
    };
    let Ok(value) = serde_json::from_slice::<Value>(line) else {
        let error = RpcError::standard(RpcError::PARSE, "parse error");
        return reply(Response::failure(Value::Null, error));
    };
    let id = value.get("id").cloned().unwrap_or(Value::Null);
    let request = match serde_json::from_value::<Request>(value) {
        Ok(request) if request.jsonrpc == "2.0" => request,
        _ => {
            let error = RpcError::standard(RpcError::INVALID_REQUEST, "invalid request");
            return reply(Response::failure(id, error));
        }
    };
    let subscribe = request.method == method::SUBSCRIBE;
    let result = dispatch(shared, &request.method, request.params, writes).await;
    let Some(id) = request.id else {
        return Handled {
            response: None,
            subscribe: false,
        };
    };
    Handled {
        subscribe: subscribe && result.is_ok(),
        response: Some(match result {
            Ok(result) => Response::success(id, result),
            Err(error) => Response::failure(id, error),
        }),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoParams {}

async fn dispatch(
    shared: &Shared,
    name: &str,
    params: Option<Value>,
    writes: &mut Writes,
) -> Result<Value, RpcError> {
    match name {
        method::HELLO => {
            parse::<NoParams>(params)?;
            to_value(&Hello {
                protocol: PROTOCOL_VERSION,
                server_version: env!("CARGO_PKG_VERSION").into(),
            })
        }
        method::SUBSCRIBE => {
            parse::<NoParams>(params)?;
            Ok(json!({ "subscribed": true }))
        }
        method::PORTS_LIST => {
            let params: PortsListParams = parse(params)?;
            let state = shared.state.borrow().clone();
            let snapshot = available(&state)?;
            let mut listing = Listing::new(snapshot, params.include_system);
            if let Some(root) = &params.project {
                listing.only_project(root);
            }
            listing.attach(&shared.annotations.live(snapshot));
            let declared = blocking(shared, |services| Ok(services.declared_ports())).await?;
            listing.name_services(&declared);
            to_value(&listing)
        }
        method::PORT_INFO => {
            let params: PortInfoParams = parse(params)?;
            if params.port == 0 {
                return Err(invalid_params());
            }
            let state = shared.state.borrow().clone();
            let snapshot = available(&state)?;
            let mut info = PortInfo::new(snapshot, params.port);
            info.attach(&shared.annotations.live(snapshot));
            to_value(&info)
        }
        method::PORT_FREE => {
            let params: PortFreeParams = parse(params)?;
            let state = shared.state.borrow().clone();
            to_value(&port_free(available(&state)?, &params)?)
        }
        method::PORT_ANNOTATE | method::PORT_CLEAR_ANNOTATION => {
            if !writes.allow(Instant::now()) {
                return Err(RpcError::reason(ErrorReason::RateLimited));
            }
            write_annotation(shared, name, params)
        }
        method::SERVICE_LIST => {
            let ProjectParams { root } = parse(params)?;
            let list = blocking(shared, move |services| services.list(&root)).await?;
            to_value(&list)
        }
        method::SERVICE_START | method::SERVICE_STOP | method::SERVICE_RESTART => {
            let verb = match name {
                method::SERVICE_START => ServiceVerb::Start,
                method::SERVICE_STOP => ServiceVerb::Stop,
                _ => ServiceVerb::Restart,
            };
            let ServiceParams { root, id } = parse(params)?;
            blocking(shared, move |services| services.act(&root, &id, verb)).await?;
            Ok(json!({}))
        }
        method::SERVICE_LOGS => {
            let params: ServiceLogsParams = parse(params)?;
            let lines = params.lines.unwrap_or(DEFAULT_LOG_LINES);
            if lines == 0 || lines > MAX_LOG_LINES {
                return Err(invalid_params());
            }
            let lines = blocking(shared, move |services| {
                services.logs(&params.root, &params.id, lines)
            })
            .await?;
            to_value(&ServiceLogs {
                version: PROTOCOL_VERSION,
                lines,
                untrusted: true,
            })
        }
        _ => Err(RpcError::standard(
            RpcError::METHOD_NOT_FOUND,
            "method not found",
        )),
    }
}

fn write_annotation(shared: &Shared, name: &str, params: Option<Value>) -> Result<Value, RpcError> {
    if name == method::PORT_CLEAR_ANNOTATION {
        let params: PortClearParams = parse(params)?;
        let cleared = shared.annotations.clear(&params.origin, params.port);
        return to_value(&Cleared { cleared });
    }
    let params: PortAnnotateParams = parse(params)?;
    let state = shared.state.borrow().clone();
    let request = AnnotationRequest {
        origin: &params.origin,
        port: params.port,
        title: &params.title,
        blocks: &params.blocks,
        ttl_seconds: params.ttl_seconds,
    };
    shared
        .annotations
        .annotate(&request, available(&state)?)
        .map_err(|error| annotate_error(&error))?;
    Ok(json!({}))
}

fn annotate_error(error: &AnnotateError) -> RpcError {
    match error {
        AnnotateError::Invalid(_) | AnnotateError::TooLarge => {
            RpcError::standard(RpcError::INVALID_PARAMS, &error.to_string())
        }
        AnnotateError::NotListening => RpcError::reason(ErrorReason::NotFound),
        AnnotateError::Ambiguous => RpcError::reason(ErrorReason::Ambiguous),
        AnnotateError::LimitExceeded => RpcError::reason(ErrorReason::LimitExceeded),
    }
}

/// Answers `port_free` from a snapshot and a loopback bind attempt.
///
/// # Errors
/// Returns invalid params for port 0 or an empty range.
pub fn port_free(
    snapshot: &portinel_core::Snapshot,
    params: &PortFreeParams,
) -> Result<PortFree, RpcError> {
    let start = params.range_start.unwrap_or(DEFAULT_RANGE.0);
    let end = params.range_end.unwrap_or(DEFAULT_RANGE.1.max(start));
    if params.port == Some(0) || start == 0 || start > end {
        return Err(invalid_params());
    }
    let used: std::collections::BTreeSet<u16> = snapshot
        .projects
        .iter()
        .flat_map(|group| &group.listeners)
        .chain(&snapshot.no_project)
        .chain(&snapshot.system)
        .map(|entry| entry.listener.port)
        .collect();
    let free =
        |port: u16| !used.contains(&port) && TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok();
    let first = params
        .port
        .filter(|port| (start..=end).contains(port))
        .unwrap_or(start);
    Ok(PortFree {
        version: PROTOCOL_VERSION,
        port: params.port,
        free: params.port.map(free),
        suggestion: (first..=end)
            .chain(start..first)
            .take(2_000)
            .find(|&port| free(port)),
    })
}

fn available(state: &DaemonState) -> Result<&portinel_core::Snapshot, RpcError> {
    match (&state.snapshot, &state.scan_error) {
        (Some(snapshot), None) => Ok(snapshot),
        _ => Err(RpcError::reason(ErrorReason::Unavailable)),
    }
}

async fn blocking<T: Send + 'static>(
    shared: &Shared,
    call: impl FnOnce(&dyn Services) -> Result<T, ErrorReason> + Send + 'static,
) -> Result<T, RpcError> {
    let services = Arc::clone(&shared.services);
    tokio::task::spawn_blocking(move || call(services.as_ref()))
        .await
        .map_err(|_| RpcError::reason(ErrorReason::Failed))?
        .map_err(RpcError::reason)
}

fn parse<T: DeserializeOwned>(params: Option<Value>) -> Result<T, RpcError> {
    let params = params.unwrap_or_else(|| json!({}));
    if !params.is_object() {
        return Err(invalid_params());
    }
    serde_json::from_value(params).map_err(|_| invalid_params())
}

fn invalid_params() -> RpcError {
    RpcError::standard(RpcError::INVALID_PARAMS, "invalid params")
}

fn to_value(value: &impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|_| RpcError::standard(-32_603, "internal error"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_user_may_connect() {
        assert!(peer_allowed(Some(501), 501));
        assert!(!peer_allowed(Some(502), 501));
        assert!(!peer_allowed(Some(0), 501));
        assert!(!peer_allowed(None, 501));
    }
}
