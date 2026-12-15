use std::collections::BTreeMap;
use std::sync::Arc;

use portinel_core::{ProcessId, Protocol, Snapshot, SnapshotListener};

/// A change between consecutive successful listener scans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// `port_opened`: a new process and port identity appeared.
    PortOpened(Box<SnapshotListener>),
    /// `port_closed`: the previous process no longer holds this listener.
    PortClosed(Box<SnapshotListener>),
    /// `status_changed`: the same listener is present with different metadata.
    StatusChanged {
        /// Listener at the previous scan.
        previous: Box<SnapshotListener>,
        /// Listener at the latest scan.
        current: Box<SnapshotListener>,
    },
}

/// An event batch and the snapshot that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotUpdate {
    /// Snapshot associated with this batch.
    pub snapshot: Arc<Snapshot>,
    /// Events in close, open, and status change order.
    pub events: Vec<Event>,
}

/// Compares listeners by protocol, port, and full process identity.
///
/// Repository moves, address changes, and changes to process or HTTP metadata keep the
/// same listener identity. A new process on the same port yields a close followed by an open.
#[must_use]
pub fn diff_snapshots(previous: &Snapshot, current: &Snapshot) -> Vec<Event> {
    let previous = index(previous);
    let current = index(current);
    let mut events = Vec::new();
    for (id, listener) in &previous {
        if !current.contains_key(id) {
            events.push(Event::PortClosed(Box::new((*listener).clone())));
        }
    }
    for (id, listener) in &current {
        if !previous.contains_key(id) {
            events.push(Event::PortOpened(Box::new((*listener).clone())));
        }
    }
    for (id, listener) in &current {
        if let Some(before) = previous.get(id)
            && before != listener
        {
            events.push(Event::StatusChanged {
                previous: Box::new((*before).clone()),
                current: Box::new((*listener).clone()),
            });
        }
    }
    events
}

fn index(snapshot: &Snapshot) -> BTreeMap<(Protocol, u16, ProcessId), &SnapshotListener> {
    snapshot
        .projects
        .iter()
        .flat_map(|group| &group.listeners)
        .chain(&snapshot.no_project)
        .chain(&snapshot.system)
        .map(|entry| {
            let listener = &entry.listener;
            ((listener.protocol, listener.port, listener.process), entry)
        })
        .collect()
}
