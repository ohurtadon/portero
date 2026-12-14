use std::net::IpAddr;

use portero_core::{Category, Snapshot, SnapshotListener};
use portero_daemon::{DaemonState, Event};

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
    /// Repository root, which distinguishes projects with the same name.
    pub root: String,
    /// Display name for the project.
    pub name: String,
    /// Git branch when known.
    pub branch: Option<String>,
    /// Listeners in scan order.
    pub rows: Vec<PortRow>,
}

/// The read-only view of the most recent successful scan.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuSnapshot {
    /// Listeners organized under their project roots.
    pub projects: Vec<MenuGroup>,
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
            development: entry.category == Category::Development,
            loopback_url: loopback_url(&listener.addresses, listener.port),
            directory: entry
                .process
                .as_ref()
                .and_then(|process| process.cwd.as_ref()?.to_str())
                .map(str::to_owned),
            http_title: entry.http.as_ref().and_then(|http| http.title.clone()),
            http_status: entry.http.as_ref().map(|http| http.status),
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
                root: group.project.root.to_string_lossy().into_owned(),
                name: group.project.name.clone(),
                branch: group.project.branch.clone(),
                rows: group.listeners.iter().map(PortRow::from).collect(),
            })
            .collect();
        let development_count = snapshot
            .projects
            .iter()
            .flat_map(|group| &group.listeners)
            .chain(&snapshot.no_project)
            .filter(|listener| listener.category == Category::Development)
            .count() as u64;
        Self {
            projects,
            no_project: snapshot.no_project.iter().map(PortRow::from).collect(),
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
