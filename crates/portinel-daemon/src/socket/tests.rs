use std::fs;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use portinel_core::{
    Category, HttpProbeResult, Listener, ProcessId, Project, ProjectGroup, Protocol, Snapshot,
    SnapshotListener,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{broadcast, watch};

use super::protocol::{
    ErrorReason, EventKind, EventNotice, Hello, Listing, ManifestTrust, PortInfo, RpcError,
    ServiceList, ServiceLogs, method,
};
use super::{BindError, Client, ClientError, ServiceVerb, Services, SocketServer, SocketSources};
use crate::{AnnotationStore, DaemonState, Event, SnapshotUpdate};

fn private_tempdir() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
    directory
}

fn listener(port: u16, pid: u32) -> SnapshotListener {
    SnapshotListener {
        listener: Listener {
            port,
            protocol: Protocol::Tcp,
            addresses: vec!["127.0.0.1".parse().unwrap()],
            process: ProcessId { pid, start: 7 },
        },
        process: None,
        category: Category::Development,
        http: Some(HttpProbeResult {
            status: 200,
            title: Some("Fixture".into()),
            favicon_url: None,
        }),
        container: None,
    }
}

fn snapshot() -> Snapshot {
    Snapshot {
        projects: vec![ProjectGroup {
            project: Project {
                root: "/work/app".into(),
                name: "app".into(),
                branch: Some("main".into()),
            },
            listeners: vec![listener(3000, 30)],
        }],
        no_project: vec![],
        system: vec![SnapshotListener {
            category: Category::System,
            http: None,
            ..listener(5000, 50)
        }],
    }
}

#[derive(Default)]
struct FakeServices {
    actions: Mutex<Vec<(String, String, ServiceVerb)>>,
}

impl Services for FakeServices {
    fn list(&self, root: &str) -> Result<ServiceList, ErrorReason> {
        if root != "/work/app" {
            return Err(ErrorReason::NotFound);
        }
        Ok(ServiceList {
            version: 1,
            root: root.into(),
            name: "app".into(),
            trust: ManifestTrust::Untrusted,
            services: vec![],
            external_control: false,
            untrusted: true,
        })
    }

    fn act(&self, root: &str, id: &str, verb: ServiceVerb) -> Result<(), ErrorReason> {
        self.actions
            .lock()
            .unwrap()
            .push((root.into(), id.into(), verb));
        if id == "web" {
            Err(ErrorReason::Untrusted)
        } else {
            Ok(())
        }
    }

    fn logs(&self, _root: &str, _id: &str, lines: usize) -> Result<Vec<String>, ErrorReason> {
        Ok((0..lines).map(|line| format!("line {line}")).collect())
    }

    fn declared_ports(&self) -> Vec<super::protocol::DeclaredPort> {
        vec![super::protocol::DeclaredPort {
            root: "/work/app".into(),
            service: "web".into(),
            port: 3000,
        }]
    }
}

struct Fixture {
    _directory: tempfile::TempDir,
    path: PathBuf,
    server: SocketServer,
    events: broadcast::Sender<Arc<SnapshotUpdate>>,
    services: Arc<FakeServices>,
    annotations: Arc<AnnotationStore>,
    state: watch::Sender<DaemonState>,
}

fn serve() -> Fixture {
    let directory = private_tempdir();
    let path = directory.path().join("portinel.sock");
    let (state_sender, state) = watch::channel(DaemonState {
        snapshot: Some(Arc::new(snapshot())),
        scan_error: None,
    });
    let (events, receiver) = broadcast::channel(8);
    let services = Arc::new(FakeServices::default());
    let annotations = Arc::new(AnnotationStore::default());
    let server = SocketServer::bind(
        &path,
        SocketSources {
            state,
            events: receiver,
            services: Arc::clone(&services) as Arc<dyn Services>,
            annotations: Arc::clone(&annotations),
        },
    )
    .unwrap();
    Fixture {
        _directory: directory,
        path,
        server,
        events,
        services,
        annotations,
        state: state_sender,
    }
}

async fn client_call<T: serde::de::DeserializeOwned + Send + 'static>(
    path: &Path,
    method: &'static str,
    params: Option<Value>,
) -> Result<T, ClientError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || Client::connect(&path)?.call(method, params))
        .await
        .unwrap()
}

struct Raw {
    reader: BufReader<tokio::net::unix::OwnedReadHalf>,
    writer: tokio::net::unix::OwnedWriteHalf,
}

impl Raw {
    async fn connect(path: &Path) -> Self {
        let (read, writer) = UnixStream::connect(path).await.unwrap().into_split();
        Self {
            reader: BufReader::new(read),
            writer,
        }
    }

    async fn send(&mut self, line: &[u8]) {
        self.writer.write_all(line).await.unwrap();
        self.writer.write_all(b"\n").await.unwrap();
    }

    async fn receive(&mut self) -> Option<Value> {
        let mut line = String::new();
        let read = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            self.reader.read_line(&mut line),
        )
        .await
        .unwrap()
        .unwrap();
        (read > 0).then(|| serde_json::from_str(&line).unwrap())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_hello_listing_and_port_details() {
    let fixture = serve();
    let hello: Hello = client_call(&fixture.path, method::HELLO, None)
        .await
        .unwrap();
    assert_eq!(hello.protocol, 1);

    let listing: Listing = client_call(&fixture.path, method::PORTS_LIST, None)
        .await
        .unwrap();
    assert_eq!(listing.version, 1);
    assert_eq!(listing.projects[0].root, "/work/app");
    assert_eq!(listing.projects[0].listeners[0].port, 3000);
    assert_eq!(listing.system.len(), 0);
    let all: Listing = client_call(
        &fixture.path,
        method::PORTS_LIST,
        Some(json!({ "include_system": true })),
    )
    .await
    .unwrap();
    assert_eq!(all.system[0].port, 5000);

    let info: PortInfo = client_call(
        &fixture.path,
        method::PORT_INFO,
        Some(json!({ "port": 3000 })),
    )
    .await
    .unwrap();
    assert_eq!(info.listeners.len(), 1);
    assert_eq!(
        info.listeners[0]
            .row
            .http
            .as_ref()
            .unwrap()
            .title
            .as_deref(),
        Some("Fixture")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn forwards_service_calls_and_reports_refusals_by_reason() {
    let fixture = serve();
    let error = client_call::<Value>(
        &fixture.path,
        method::SERVICE_START,
        Some(json!({ "root": "/work/app", "id": "web" })),
    )
    .await
    .unwrap_err();
    let ClientError::Rpc(error) = error else {
        panic!("expected an RPC error, got {error:?}");
    };
    assert_eq!(error.code, RpcError::SERVER);
    assert_eq!(error.portinel_reason(), Some(ErrorReason::Untrusted));

    client_call::<Value>(
        &fixture.path,
        method::SERVICE_RESTART,
        Some(json!({ "root": "/work/app", "id": "db" })),
    )
    .await
    .unwrap();
    assert_eq!(
        *fixture.services.actions.lock().unwrap(),
        [
            ("/work/app".into(), "web".into(), ServiceVerb::Start),
            ("/work/app".into(), "db".into(), ServiceVerb::Restart),
        ]
    );

    let missing = client_call::<ServiceList>(
        &fixture.path,
        method::SERVICE_LIST,
        Some(json!({ "root": "/elsewhere" })),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(missing, ClientError::Rpc(error) if error.portinel_reason() == Some(ErrorReason::NotFound))
    );

    let logs: ServiceLogs = client_call(
        &fixture.path,
        method::SERVICE_LOGS,
        Some(json!({ "root": "/work/app", "id": "db", "lines": 3 })),
    )
    .await
    .unwrap();
    assert_eq!(logs.lines, ["line 0", "line 1", "line 2"]);
    assert!(logs.untrusted);
    for lines in [0, 2_001] {
        let error = client_call::<ServiceLogs>(
            &fixture.path,
            method::SERVICE_LOGS,
            Some(json!({ "root": "/work/app", "id": "db", "lines": lines })),
        )
        .await
        .unwrap_err();
        assert!(matches!(error, ClientError::Rpc(error) if error.code == RpcError::INVALID_PARAMS));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn subscribers_receive_event_notifications() {
    let fixture = serve();
    let mut raw = Raw::connect(&fixture.path).await;
    raw.send(br#"{"jsonrpc":"2.0","id":"s","method":"subscribe"}"#)
        .await;
    assert_eq!(
        raw.receive().await.unwrap(),
        json!({ "jsonrpc": "2.0", "id": "s", "result": { "subscribed": true } })
    );
    let opened = listener(4000, 40);
    fixture
        .events
        .send(Arc::new(SnapshotUpdate {
            snapshot: Arc::new(snapshot()),
            events: vec![Event::PortOpened(Box::new(opened))],
        }))
        .unwrap();
    let notice = raw.receive().await.unwrap();
    assert_eq!(notice["method"], method::EVENT);
    assert!(notice.get("id").is_none());
    let notice: EventNotice = serde_json::from_value(notice["params"].clone()).unwrap();
    assert_eq!(notice.kind, EventKind::PortOpened);
    assert_eq!(notice.listener.port, 4000);

    raw.send(br#"{"jsonrpc":"2.0","id":2,"method":"hello"}"#)
        .await;
    assert_eq!(raw.receive().await.unwrap()["result"]["protocol"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_malformed_requests_with_standard_codes() {
    let fixture = serve();
    let mut raw = Raw::connect(&fixture.path).await;
    let cases: [(&[u8], Value, i64); 6] = [
        (b"{not json", Value::Null, RpcError::PARSE),
        (b"[]", Value::Null, RpcError::INVALID_REQUEST),
        (
            br#"{"jsonrpc":"1.0","id":1,"method":"hello"}"#,
            json!(1),
            RpcError::INVALID_REQUEST,
        ),
        (
            br#"{"jsonrpc":"2.0","id":2,"method":"trust_manifest","params":{}}"#,
            json!(2),
            RpcError::METHOD_NOT_FOUND,
        ),
        (
            br#"{"jsonrpc":"2.0","id":3,"method":"port_info","params":{"port":0}}"#,
            json!(3),
            RpcError::INVALID_PARAMS,
        ),
        (
            br#"{"jsonrpc":"2.0","id":4,"method":"ports_list","params":{"extra":true}}"#,
            json!(4),
            RpcError::INVALID_PARAMS,
        ),
    ];
    for (line, id, code) in cases {
        raw.send(line).await;
        let response = raw.receive().await.unwrap();
        assert_eq!(response["id"], id, "{}", String::from_utf8_lossy(line));
        assert_eq!(response["error"]["code"], code);
    }

    raw.send(br#"{"jsonrpc":"2.0","method":"hello"}"#).await;
    raw.send(br#"{"jsonrpc":"2.0","id":5,"method":"hello"}"#)
        .await;
    assert_eq!(raw.receive().await.unwrap()["id"], 5);

    // Exactly one byte over the limit, so the server reads everything before it closes.
    let oversized = vec![b' '; super::MAX_REQUEST_BYTES + 1];
    raw.writer.write_all(&oversized).await.unwrap();
    let response = raw.receive().await.unwrap();
    assert_eq!(response["error"]["code"], RpcError::INVALID_REQUEST);
    assert_eq!(raw.receive().await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_an_unavailable_scan() {
    let directory = private_tempdir();
    let path = directory.path().join("portinel.sock");
    let (_state_sender, state) = watch::channel(DaemonState::default());
    let (_events, receiver) = broadcast::channel(1);
    let _server = SocketServer::bind(
        &path,
        SocketSources {
            state,
            events: receiver,
            services: Arc::new(FakeServices::default()),
            annotations: Arc::default(),
        },
    )
    .unwrap();
    let error = client_call::<Listing>(&path, method::PORTS_LIST, None)
        .await
        .unwrap_err();
    assert!(
        matches!(error, ClientError::Rpc(error) if error.portinel_reason() == Some(ErrorReason::Unavailable))
    );
}

fn sources() -> SocketSources {
    let (_state_sender, state) = watch::channel(DaemonState::default());
    let (_events, receiver) = broadcast::channel(1);
    SocketSources {
        state,
        events: receiver,
        services: Arc::new(FakeServices::default()),
        annotations: Arc::default(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn binds_privately_and_never_takes_over_a_live_socket() {
    let fixture = serve();
    let metadata = fs::symlink_metadata(&fixture.path).unwrap();
    assert!(metadata.file_type().is_socket());
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    assert!(matches!(
        SocketServer::bind(&fixture.path, sources()),
        Err(BindError::AlreadyRunning)
    ));

    let path = fixture.path.clone();
    drop(fixture.server);
    assert!(!path.exists());
    assert!(matches!(
        Client::connect(&path),
        Err(ClientError::NotRunning)
    ));

    let stale = std::os::unix::net::UnixListener::bind(&path).unwrap();
    drop(stale);
    let replaced = SocketServer::bind(&path, sources()).unwrap();
    assert_eq!(replaced.path(), path);
    drop(replaced);

    fs::write(&path, b"not a socket").unwrap();
    assert!(matches!(
        SocketServer::bind(&path, sources()),
        Err(BindError::NotASocket)
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_shared_directories_on_both_ends() {
    let directory = private_tempdir();
    let shared = directory.path().join("shared");
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).unwrap();
    let path = shared.join("portinel.sock");
    assert!(matches!(
        SocketServer::bind(&path, sources()),
        Err(BindError::InsecureDirectory)
    ));
    let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    assert!(matches!(
        Client::connect(&path),
        Err(ClientError::InsecureDirectory)
    ));

    let created = directory.path().join("new/portinel");
    let _server = SocketServer::bind(&created.join("portinel.sock"), sources()).unwrap();
    assert_eq!(
        fs::metadata(&created).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn annotations_are_listed_without_secrets_and_dropped_with_their_process() {
    let fixture = serve();
    let mut raw = Raw::connect(&fixture.path).await;
    let annotate = json!({
        "jsonrpc": "2.0", "id": 1, "method": "port_annotate",
        "params": {
            "origin": "Claude Code", "port": 3000, "title": "Search API", "ttl_seconds": 3600,
            "blocks": [
                {"type": "secret", "label": "Token", "value": "fixture-hidden"},
                {"type": "table", "columns": ["User", "PIN"], "rows": [["ana", "fixture-pin"]], "secret_columns": ["PIN"]}
            ]
        }
    });
    raw.send(annotate.to_string().as_bytes()).await;
    assert_eq!(raw.receive().await.unwrap()["result"], json!({}));

    let listing: Listing = client_call(&fixture.path, method::PORTS_LIST, None)
        .await
        .unwrap();
    let row = &listing.projects[0].listeners[0];
    let service = row.service.as_ref().unwrap();
    assert_eq!(service.id, "web");
    assert!(service.untrusted);
    assert_eq!(row.annotations.len(), 1);
    assert!(row.annotations[0].untrusted);
    assert!(row.http.as_ref().unwrap().untrusted);
    let text = serde_json::to_string(&listing).unwrap();
    assert!(text.contains("Search API") && text.contains("ana"));
    assert!(!text.contains("fixture-hidden") && !text.contains("fixture-pin"));
    let info: PortInfo = client_call(
        &fixture.path,
        method::PORT_INFO,
        Some(json!({ "port": 3000 })),
    )
    .await
    .unwrap();
    assert_eq!(info.listeners[0].row.annotations[0].title, "Search API");

    let filtered: Listing = client_call(
        &fixture.path,
        method::PORTS_LIST,
        Some(json!({ "project": "/elsewhere" })),
    )
    .await
    .unwrap();
    assert!(filtered.projects.is_empty() && filtered.no_project.is_empty());

    let mut restarted = snapshot();
    restarted.projects[0].listeners[0].listener.process.start = 8;
    fixture.state.send_replace(DaemonState {
        snapshot: Some(Arc::new(restarted)),
        scan_error: None,
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !fixture.annotations.live(&snapshot()).is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "annotation was not pruned"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    raw.send(br#"{"jsonrpc":"2.0","id":2,"method":"port_annotate","params":{"origin":"Claude Code","port":4999,"title":"x"}}"#).await;
    assert_eq!(
        raw.receive().await.unwrap()["error"]["data"]["reason"],
        "not_found"
    );
    raw.send(br#"{"jsonrpc":"2.0","id":3,"method":"port_annotate","params":{"origin":"Claude Code","port":3000,"title":"x","blocks":[{"type":"html"}]}}"#).await;
    let invalid = raw.receive().await.unwrap();
    assert_eq!(invalid["error"]["code"], RpcError::INVALID_PARAMS);
    assert_eq!(
        invalid["error"]["message"],
        "invalid annotation at blocks[0].type"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn limits_annotation_writes_per_connection() {
    let fixture = serve();
    let mut raw = Raw::connect(&fixture.path).await;
    let clear = br#"{"jsonrpc":"2.0","id":1,"method":"port_clear_annotation","params":{"origin":"Codex","port":3000}}"#;
    for _ in 0..10 {
        raw.send(clear).await;
        assert_eq!(
            raw.receive().await.unwrap()["result"],
            json!({ "cleared": false })
        );
    }
    raw.send(clear).await;
    assert_eq!(
        raw.receive().await.unwrap()["error"]["data"]["reason"],
        "rate_limited"
    );
    let mut other = Raw::connect(&fixture.path).await;
    other.send(clear).await;
    assert_eq!(other.receive().await.unwrap()["result"]["cleared"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn suggests_free_ports_and_reports_used_ones() {
    let fixture = serve();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bound = taken.local_addr().unwrap().port();
    let check = |params: Value| {
        client_call::<super::protocol::PortFree>(&fixture.path, method::PORT_FREE, Some(params))
    };
    let used = check(json!({ "port": 3000, "range_start": 3000, "range_end": 3001 }))
        .await
        .unwrap();
    assert_eq!(used.free, Some(false));
    assert_ne!(used.suggestion, Some(3000));
    let held = check(json!({ "port": bound, "range_start": bound, "range_end": bound }))
        .await
        .unwrap();
    assert_eq!((held.free, held.suggestion), (Some(false), None));
    let error = check(json!({ "range_start": 5000, "range_end": 4000 }))
        .await
        .unwrap_err();
    assert!(matches!(error, ClientError::Rpc(error) if error.code == RpcError::INVALID_PARAMS));
}
