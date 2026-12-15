use std::collections::BTreeMap;
use std::net::IpAddr;

use portinel_core::{Category, DockerRuntime, Snapshot, SnapshotListener, docker_runtime};
use portinel_daemon::{DaemonState, Event};

use crate::favorites::{docker_scope, project_scope};
use crate::manifest_model::{ManifestView, PanelBlock};

/// A read-only listener row. Service-supplied text is plain and untrusted.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PortRow {
    /// Stable identity for this listener within and across snapshots.
    pub id: String,
    /// Local TCP port.
    pub port: u16,
    /// Listener owner's process ID and start time.
    pub process_id: MenuProcessId,
    /// Owner's user ID when available.
    pub owner_uid: Option<u32>,
    /// Process name when the scan can identify the owner.
    pub process_name: Option<String>,
    /// Whether this socket is owned by a shared Docker port forwarder.
    pub docker_forwarder: bool,
    /// Container display metadata when the local Docker binding is unambiguous.
    pub container: Option<MenuContainer>,
    /// Whether this row counts as development and is eligible for close notifications.
    pub development: bool,
    /// Default HTTP URL if the listener accepts a loopback connection.
    pub loopback_url: Option<String>,
    /// Process working directory if it can be represented as a Swift string.
    pub directory: Option<String>,
    /// HTTP page title when a probe supplied one.
    pub http_title: Option<String>,
    /// HTTP response status when a probe received a response.
    pub http_status: Option<u16>,
    /// Live annotations from agents, as typed blocks with opaque secret handles.
    pub annotations: Vec<MenuAnnotation>,
}

/// An agent's annotation on a listener. All text is untrusted and shown as plain text.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuAnnotation {
    /// Client name, such as "Claude Code".
    pub origin: String,
    /// Title.
    pub title: String,
    /// Typed blocks. Secret values are revealed only through the session.
    pub blocks: Vec<PanelBlock>,
    /// Unix time in seconds when it expires.
    pub expires_at: Option<u64>,
}

/// Display-only container metadata for one published listener.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuContainer {
    /// Container name.
    pub name: String,
    /// Image reference when reported.
    pub image: Option<String>,
    /// Compose project name when reported.
    pub compose_project: Option<String>,
}

/// Process identity for matching rows before applying a destructive action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MenuProcessId {
    /// Process ID allocated by the operating system.
    pub pid: u32,
    /// Process start time in seconds since the Unix epoch.
    pub start: u64,
}

/// One Git project and its listeners.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuGroup {
    /// Favorites scope of this project: the canonical repository root with a prefix.
    pub scope: String,
    /// Repository root, which distinguishes projects with the same name.
    pub root: String,
    /// Display name for the project.
    pub name: String,
    /// Git branch when known.
    pub branch: Option<String>,
    /// Listeners in scan order.
    pub rows: Vec<PortRow>,
    /// Manifest data and approval status when a manifest was discovered.
    pub manifest: Option<ManifestView>,
}

/// Local Docker engine used by a group of published listeners.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MenuDockerRuntime {
    /// Docker Desktop for Mac.
    Desktop,
    /// `OrbStack` on macOS.
    OrbStack,
}

/// Containers that could not be associated with a local Git repository.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuDockerGroup {
    /// Favorites scope of this group.
    pub scope: String,
    /// Group identity scoped to the runtime.
    pub id: String,
    /// Engine that published these ports.
    pub runtime: MenuDockerRuntime,
    /// Compose project name. Standalone containers are grouped under the runtime.
    pub compose_project: Option<String>,
    /// Listeners in scan order.
    pub rows: Vec<PortRow>,
}

/// The read-only view of the most recent successful scan.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuSnapshot {
    /// Listeners organized under their project roots.
    pub projects: Vec<MenuGroup>,
    /// Docker listeners without a Git project, grouped by runtime and Compose project.
    pub docker_groups: Vec<MenuDockerGroup>,
    /// Listeners outside any project.
    pub no_project: Vec<PortRow>,
    /// System listeners, presented separately from development ports.
    pub system: Vec<PortRow>,
    /// Number of development listeners, including those without a project.
    pub development_count: u64,
}

/// Current state of the live menu bar view.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct MenuState {
    /// Most recent successful scan, absent until one succeeds.
    pub snapshot: Option<MenuSnapshot>,
    /// Whether the most recent attempt to gather a live snapshot failed.
    pub scan_failed: bool,
}

/// The change a daemon event describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ListenerEventKind {
    /// A listener appeared.
    Opened,
    /// A listener disappeared.
    Closed,
    /// An existing listener's metadata changed.
    StatusChanged,
}

/// The read-only view of a listener event.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ListenerEvent {
    /// Type of change.
    pub kind: ListenerEventKind,
    /// Last known row for a closed listener, or the current row otherwise.
    pub row: PortRow,
}

impl From<&SnapshotListener> for PortRow {
    fn from(entry: &SnapshotListener) -> Self {
        let listener = &entry.listener;
        let docker_forwarder = entry.process.as_ref().is_some_and(|process| {
            docker_runtime(&process.name, process.executable.as_deref()).is_some()
        });
        Self {
            id: format!(
                "{}:{}:{}",
                listener.port, listener.process.pid, listener.process.start
            ),
            port: listener.port,
            process_id: MenuProcessId {
                pid: listener.process.pid,
                start: listener.process.start,
            },
            owner_uid: entry.process.as_ref().and_then(|process| process.uid),
            process_name: entry.process.as_ref().map(|process| process.name.clone()),
            docker_forwarder,
            container: entry.container.as_deref().map(|container| MenuContainer {
                name: container.name.clone(),
                image: container.image.clone(),
                compose_project: container.compose_project.clone(),
            }),
            development: entry.category == Category::Development,
            loopback_url: loopback_url(&listener.addresses, listener.port),
            directory: entry
                .process
                .as_ref()
                .filter(|_| !docker_forwarder)
                .and_then(|process| process.cwd.as_ref()?.to_str())
                .map(str::to_owned),
            http_title: entry.http.as_ref().and_then(|http| http.title.clone()),
            http_status: entry.http.as_ref().map(|http| http.status),
            annotations: Vec::new(),
        }
    }
}

fn loopback_url(addresses: &[IpAddr], port: u16) -> Option<String> {
    let listen_v4 = addresses.iter().any(|address| {
        let ipv4 = match address {
            IpAddr::V4(ipv4) => Some(*ipv4),
            IpAddr::V6(ipv6) => ipv6.to_ipv4_mapped(),
        };
        ipv4.is_some_and(|addr| addr.octets() == [127, 0, 0, 1] || addr.is_unspecified())
    });
    if listen_v4 {
        return Some(format!("http://127.0.0.1:{port}/"));
    }
    addresses
        .iter()
        .any(|address| match address {
            IpAddr::V6(ipv6) => ipv6.is_loopback() || ipv6.is_unspecified(),
            IpAddr::V4(_) => false,
        })
        .then(|| format!("http://[::1]:{port}/"))
}

impl From<&Snapshot> for MenuSnapshot {
    fn from(snapshot: &Snapshot) -> Self {
        let projects = snapshot
            .projects
            .iter()
            .map(|group| MenuGroup {
                scope: project_scope(&group.project.root.to_string_lossy()),
                root: group.project.root.to_string_lossy().into_owned(),
                name: group.project.name.clone(),
                branch: group.project.branch.clone(),
                rows: group.listeners.iter().map(PortRow::from).collect(),
                manifest: None,
            })
            .collect();
        let development_count = snapshot
            .projects
            .iter()
            .flat_map(|group| &group.listeners)
            .chain(&snapshot.no_project)
            .filter(|listener| listener.category == Category::Development)
            .count() as u64;
        let mut docker_groups = BTreeMap::<_, Vec<_>>::new();
        let mut no_project = Vec::new();
        for entry in &snapshot.no_project {
            let row = PortRow::from(entry);
            if let Some(container) = entry.container.as_deref() {
                docker_groups
                    .entry((container.runtime, container.compose_project.as_deref()))
                    .or_default()
                    .push(row);
            } else {
                no_project.push(row);
            }
        }
        let docker_groups = docker_groups
            .into_iter()
            .map(|((runtime, project), rows)| {
                let (prefix, runtime) = match runtime {
                    DockerRuntime::Desktop => ("desktop", MenuDockerRuntime::Desktop),
                    DockerRuntime::OrbStack => ("orbstack", MenuDockerRuntime::OrbStack),
                };
                let id = format!("{prefix}:{}", project.unwrap_or_default());
                MenuDockerGroup {
                    scope: docker_scope(&id),
                    id,
                    runtime,
                    compose_project: project.map(str::to_owned),
                    rows,
                }
            })
            .collect();
        Self {
            projects,
            docker_groups,
            no_project,
            system: snapshot.system.iter().map(PortRow::from).collect(),
            development_count,
        }
    }
}

impl From<&DaemonState> for MenuState {
    fn from(state: &DaemonState) -> Self {
        Self {
            snapshot: state.snapshot.as_deref().map(MenuSnapshot::from),
            scan_failed: state.scan_error.is_some(),
        }
    }
}

impl From<&Event> for ListenerEvent {
    fn from(event: &Event) -> Self {
        let (kind, entry) = match event {
            Event::PortOpened(entry) => (ListenerEventKind::Opened, entry),
            Event::PortClosed(entry) => (ListenerEventKind::Closed, entry),
            Event::StatusChanged { current, .. } => (ListenerEventKind::StatusChanged, current),
        };
        Self {
            kind,
            row: PortRow::from(entry.as_ref()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portinel_core::{DockerContainer, Listener, ProcessId, Protocol};
    use std::sync::Arc;

    #[test]
    fn projects_container_groups_without_duplicating_port_rows() {
        let row = |port, engine: Option<DockerRuntime>, name: Option<&str>| SnapshotListener {
            listener: Listener {
                port,
                protocol: Protocol::Tcp,
                addresses: vec!["127.0.0.1".parse().unwrap()],
                process: ProcessId { pid: 42, start: 1 },
            },
            process: None,
            category: Category::Development,
            http: None,
            container: engine.map(|runtime| {
                Arc::new(DockerContainer {
                    runtime,
                    id: format!("fixture-{port}"),
                    name: "my-app-db-1".into(),
                    image: Some("example.test/db:dev".into()),
                    compose_project: name.map(str::to_owned),
                    compose_directory: None,
                })
            }),
        };
        let snapshot = Snapshot {
            no_project: vec![
                row(3000, Some(DockerRuntime::Desktop), Some("my-app")),
                row(3001, Some(DockerRuntime::OrbStack), Some("my-app")),
                row(3002, Some(DockerRuntime::Desktop), None),
                row(3003, None, None),
            ],
            ..Snapshot::default()
        };
        let menu = MenuSnapshot::from(&snapshot);
        assert_eq!(menu.development_count, 4);
        assert_eq!(menu.no_project.len(), 1);
        assert_eq!(menu.no_project[0].port, 3003);
        assert_eq!(menu.docker_groups.len(), 3);
        assert_eq!(menu.docker_groups[0].compose_project, None);
        assert_eq!(menu.docker_groups[0].rows[0].port, 3002);
        assert_eq!(menu.docker_groups[1].rows[0].port, 3000);
        assert_eq!(menu.docker_groups[2].rows[0].port, 3001);
        assert_ne!(menu.docker_groups[1].id, menu.docker_groups[2].id);
        let metadata = menu.docker_groups[1].rows[0].container.as_ref().unwrap();
        assert_eq!(metadata.compose_project.as_deref(), Some("my-app"));
        assert_eq!(metadata.name, "my-app-db-1");
        assert_eq!(metadata.image.as_deref(), Some("example.test/db:dev"));
    }

    #[test]
    fn a_listener_that_answers_404_is_alive_and_stays_listed() {
        // `GET /` returning 404 means the server is up and has no route for `/`. Only a socket
        // that stopped listening leaves the snapshot, so the row keeps its status.
        let entry = SnapshotListener {
            listener: Listener {
                port: 4000,
                protocol: Protocol::Tcp,
                addresses: vec!["127.0.0.1".parse().unwrap()],
                process: ProcessId { pid: 7, start: 1 },
            },
            process: None,
            category: Category::Development,
            http: Some(portinel_core::HttpProbeResult {
                status: 404,
                title: None,
                favicon_url: None,
            }),
            container: None,
        };
        let menu = MenuSnapshot::from(&Snapshot {
            no_project: vec![entry],
            ..Snapshot::default()
        });
        assert_eq!(menu.no_project.len(), 1);
        assert_eq!(menu.no_project[0].http_status, Some(404));
    }

    #[test]
    fn groups_carry_the_scope_favorites_use() {
        let root = std::path::PathBuf::from("/no/such/repo");
        let menu = MenuSnapshot::from(&Snapshot {
            projects: vec![portinel_core::ProjectGroup {
                project: portinel_core::Project {
                    root: root.clone(),
                    name: "repo".into(),
                    branch: None,
                },
                listeners: Vec::new(),
            }],
            ..Snapshot::default()
        });
        assert_eq!(menu.projects[0].scope, project_scope("/no/such/repo"));
        assert_eq!(menu.projects[0].scope, "project:/no/such/repo");
    }

    #[test]
    fn builds_urls_only_for_loopback_endpoints() {
        for (address, expected) in [
            ("127.0.0.1", Some("http://127.0.0.1:3000/")),
            ("0.0.0.0", Some("http://127.0.0.1:3000/")),
            ("::ffff:127.0.0.1", Some("http://127.0.0.1:3000/")),
            ("::1", Some("http://[::1]:3000/")),
            ("::", Some("http://[::1]:3000/")),
            ("192.0.2.1", None),
        ] {
            assert_eq!(
                loopback_url(&[address.parse().unwrap()], 3000).as_deref(),
                expected
            );
        }
    }
}
