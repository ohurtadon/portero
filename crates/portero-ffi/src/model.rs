use portero_core::{Category, Snapshot, SnapshotListener};
use portero_daemon::{DaemonState, Event};

/// A read-only listener row. Service-supplied text is plain and untrusted.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PortRow {
    /// Stable identity for this listener within and across snapshots.
    pub id: String,
    /// Local TCP port.
    pub port: u16,
    /// Process name when the scan can identify the owner.
    pub process_name: Option<String>,
    /// HTTP page title when a probe supplied one.
    pub http_title: Option<String>,
    /// HTTP response status when a probe received a response.
    pub http_status: Option<u16>,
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
            process_name: entry.process.as_ref().map(|process| process.name.clone()),
            http_title: entry.http.as_ref().and_then(|http| http.title.clone()),
            http_status: entry.http.as_ref().map(|http| http.status),
        }
    }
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
