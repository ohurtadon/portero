//! Exercises the compiled CLI against a real HTTP listener in a temporary Git project, and
//! against a socket served like the app's.

#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use portero_core::{
    Category, HttpProbeResult, Listener, ProcessId, Project, ProjectGroup, Protocol, Snapshot,
    SnapshotListener,
};
use portero_daemon::DaemonState;
use portero_daemon::socket::protocol::{ErrorReason, ServiceList};
use portero_daemon::socket::{ServiceVerb, Services, SocketServer, SocketSources};
use tokio::sync::{broadcast, watch};

const CHILD_FLAG: &str = "PORTERO_CLI_TEST_HTTP_SERVER";
const PORT_FILE: &str = "ready-port";
const TITLE: &str = "Portero integration fixture";

#[test]
fn cli_finds_an_http_server_in_its_git_project() {
    let temp = TempDir::new();
    let root = temp.0.join("my-app");
    let cwd = root.join("packages/web");
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature/search\n").unwrap();
    fs::create_dir_all(&cwd).unwrap();
    let mut server = Server::start(&cwd);
    let port = server.wait_for_port(&cwd);

    let socket = temp.0.join("absent.sock");
    let cli = |args: &[&str]| success(&portero(args, &temp.0, &socket));
    let listing = cli(&["ls", "--json"]);
    let listing: serde_json::Value = serde_json::from_str(&listing).unwrap();
    assert_eq!(listing["version"], 1);
    let root = root.canonicalize().unwrap();
    let group = listing["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["root"] == root.to_string_lossy().as_ref())
        .expect("HTTP fixture repository should be listed");
    assert_eq!(group["name"], "my-app");
    assert_eq!(group["branch"], "feature/search");
    let listener = group["listeners"]
        .as_array()
        .unwrap()
        .iter()
        .find(|listener| listener["port"] == port && listener["process_id"]["pid"] == server.0.id())
        .expect("HTTP fixture listener should be grouped under its repository");
    assert_eq!(listener["http"]["status"], 200);
    assert_eq!(listener["http"]["title"], TITLE);

    let info = cli(&["info", &port.to_string()]);
    assert!(info.contains("Project: my-app"));
    assert!(info.contains("Branch: feature/search"));
    assert!(info.contains("HTTP status: 200"));
    assert!(info.contains(TITLE));
}

#[test]
fn cli_asks_the_app_socket_and_needs_it_for_service_commands() {
    let temp = TempDir::new();
    let repo = temp.0.join("app");
    fs::create_dir_all(repo.join(".git/objects")).unwrap();
    fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let nested = repo.join("src");
    fs::create_dir(&nested).unwrap();
    let socket = temp.0.join("portero.sock");

    let offline = portero(&["start", "web"], &repo, &socket);
    assert!(!offline.status.success());
    assert!(String::from_utf8_lossy(&offline.stderr).contains("the Portero app is not running"));

    let (_runtime, _server, services) = serve_fixture(&socket);
    let listing: serde_json::Value =
        serde_json::from_str(&success(&portero(&["ls", "--json"], &repo, &socket))).unwrap();
    assert_eq!(listing["projects"][0]["root"], "/fixture/app");
    assert_eq!(listing["projects"][0]["listeners"][0]["port"], 4321);
    let info = success(&portero(&["info", "4321"], &repo, &socket));
    assert!(info.contains("Title: Served by the app"));

    let refused = portero(&["start", "web"], &nested, &socket);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr)
            .contains("manifest requires approval in the Portero app")
    );
    let unknown = portero(&["restart", "missing", "--project", "src"], &repo, &socket);
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("no service `missing`"));
    assert_eq!(
        success(&portero(&["stop", "db"], &nested, &socket)),
        "Stopped `db`.\n"
    );
    let root = repo.canonicalize().unwrap().to_str().unwrap().to_owned();
    assert_eq!(
        *services.0.lock().unwrap(),
        [
            (root.clone(), "web".into(), ServiceVerb::Start),
            (root.clone(), "missing".into(), ServiceVerb::Restart),
            (root, "db".into(), ServiceVerb::Stop),
        ]
    );

    assert_eq!(
        success(&portero(&["logs", "db", "-n", "2"], &repo, &socket)),
        "second\nthird \\u{1b}[2J\n"
    );
}

#[derive(Default)]
struct Fixture(Mutex<Vec<(String, String, ServiceVerb)>>);

impl Services for Fixture {
    fn list(&self, _root: &str) -> Result<ServiceList, ErrorReason> {
        Err(ErrorReason::NotFound)
    }

    fn act(&self, root: &str, id: &str, verb: ServiceVerb) -> Result<(), ErrorReason> {
        self.0.lock().unwrap().push((root.into(), id.into(), verb));
        match id {
            "web" => Err(ErrorReason::Untrusted),
            "db" => Ok(()),
            _ => Err(ErrorReason::NotFound),
        }
    }

    fn logs(&self, _root: &str, _id: &str, lines: usize) -> Result<Vec<String>, ErrorReason> {
        let all = ["first", "second", "third \x1b[2J"];
        Ok(all[all.len() - lines.min(all.len())..]
            .iter()
            .map(|line| (*line).to_owned())
            .collect())
    }
}

fn serve_fixture(socket: &Path) -> (tokio::runtime::Runtime, SocketServer, Arc<Fixture>) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let context = runtime.enter();
    let listener = SnapshotListener {
        listener: Listener {
            port: 4321,
            protocol: Protocol::Tcp,
            addresses: vec!["127.0.0.1".parse().unwrap()],
            process: ProcessId { pid: 77, start: 1 },
        },
        process: None,
        category: Category::Development,
        http: Some(HttpProbeResult {
            status: 200,
            title: Some("Served by the app".into()),
            favicon_url: None,
        }),
        container: None,
    };
    let (_state, state) = watch::channel(DaemonState {
        snapshot: Some(Arc::new(Snapshot {
            projects: vec![ProjectGroup {
                project: Project {
                    root: "/fixture/app".into(),
                    name: "fixture".into(),
                    branch: None,
                },
                listeners: vec![listener],
            }],
            ..Snapshot::default()
        })),
        scan_error: None,
    });
    let (_events, events) = broadcast::channel(1);
    let services = Arc::new(Fixture::default());
    let server = SocketServer::bind(
        socket,
        SocketSources {
            state,
            events,
            services: Arc::clone(&services) as Arc<dyn Services>,
        },
    )
    .unwrap();
    drop(context);
    (runtime, server, services)
}

fn portero(args: &[&str], cwd: &Path, socket: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_portero"))
        .args(args)
        .current_dir(cwd)
        .env("PORTERO_SOCKET", socket)
        .output()
        .unwrap()
}

fn success(output: &Output) -> String {
    assert!(
        output.status.success(),
        "portero: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).unwrap()
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!(
                "portero-cli-test-{}-{sequence}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => {
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
                    return Self(path);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("cannot create temporary directory: {error}"),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Server(Child);

impl Server {
    fn start(cwd: &Path) -> Self {
        let child = Command::new(env::current_exe().unwrap())
            .args(["--exact", "serve_http_fixture", "--ignored"])
            .env(CHILD_FLAG, "1")
            .current_dir(cwd)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Self(child)
    }

    fn wait_for_port(&mut self, cwd: &Path) -> u16 {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match fs::read_to_string(cwd.join(PORT_FILE)) {
                Ok(contents) => return contents.parse().unwrap(),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => panic!("cannot read fixture port: {error}"),
            }
            assert_eq!(
                self.0.try_wait().unwrap(),
                None,
                "HTTP fixture exited before it was ready"
            );
            assert!(
                Instant::now() < deadline,
                "HTTP fixture did not start in time"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "run in the child process so only the HTTP fixture changes directory"]
fn serve_http_fixture() {
    if env::var(CHILD_FLAG).as_deref() != Ok("1") {
        return;
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    fs::write(
        "ready-port.tmp",
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    fs::rename("ready-port.tmp", PORT_FILE).unwrap();
    for stream in listener.incoming() {
        let _ = respond(stream.expect("cannot accept a fixture connection"));
    }
}

fn respond(mut stream: TcpStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut reader = BufReader::new(&mut stream);
    let mut line = String::new();
    loop {
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        if line == "\r\n" {
            break;
        }
        line.clear();
    }
    let body = format!("<title>{TITLE}</title>");
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
