//! Exercises the compiled CLI and a real HTTP listener in a temporary Git project.

#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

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

fn cli(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_portero"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "portero {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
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
                Ok(()) => return Self(path),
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
