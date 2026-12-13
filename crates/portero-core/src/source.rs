//! Where listeners come from: the [`PortSource`] trait, the real system source and a fixture for tests.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::model::{Listener, ProcessId, ProcessInfo, Protocol};

/// The result of one scan: the listeners visible to this user and the processes that hold them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    /// Listening sockets, sorted by port and then by process.
    pub listeners: Vec<Listener>,
    /// One entry per process referenced by `listeners`, sorted by process identity.
    pub processes: Vec<ProcessInfo>,
}

/// Errors from a [`PortSource`].
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    /// The system's process information could not be initialized.
    #[error("cannot read process information: {0}")]
    Processes(String),
    /// The listening sockets could not be listed.
    #[error("cannot list listening sockets: {0}")]
    Sockets(String),
}

/// A source of listening ports. Detection sits behind this trait so the rest of the core can be tested
/// with fixtures (design, section 11).
pub trait PortSource {
    /// Lists the listening TCP sockets visible to this user and the processes that hold them.
    ///
    /// # Errors
    ///
    /// Returns an error when the sockets cannot be listed at all. A process that exits during the scan
    /// is not an error: its listeners are left out.
    fn scan(&mut self) -> Result<Scan, SourceError>;
}

/// The real source: the `listeners` crate for sockets and `sysinfo` for process details (design,
/// section 4). Sockets of other users' processes (root) are not visible without privileges.
pub struct SystemPortSource {
    system: System,
}

impl SystemPortSource {
    /// Creates a source. Keep it between scans: it caches process information.
    ///
    /// # Errors
    ///
    /// Returns an error when the system's process information cannot be initialized.
    pub fn new() -> Result<Self, SourceError> {
        let system = System::new().map_err(|e| SourceError::Processes(e.to_string()))?;
        Ok(Self { system })
    }
}

impl PortSource for SystemPortSource {
    fn scan(&mut self) -> Result<Scan, SourceError> {
        let sockets = listeners::get_all().map_err(|e| SourceError::Sockets(e.to_string()))?;
        let grouped = group_sockets(
            sockets
                .into_iter()
                .filter(|l| {
                    l.protocol == listeners::Protocol::TCP
                        && l.state == listeners::SocketState::Listen
                })
                .map(|l| (l.process.pid, l.socket.port(), l.socket.ip())),
        );

        let pids: Vec<Pid> = grouped
            .keys()
            .map(|(pid, _)| *pid)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(Pid::from_u32)
            .collect();
        let kind = ProcessRefreshKind::nothing()
            .with_cwd(UpdateKind::Always)
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always)
            .with_user(UpdateKind::Always);
        self.system
            .refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, kind);

        let mut processes = BTreeMap::new();
        for pid in pids {
            if let Some(process) = self.system.process(pid) {
                let info = process_info(pid.as_u32(), process);
                processes.insert(info.id.pid, info);
            }
        }

        let listeners = grouped
            .into_iter()
            .filter_map(|((pid, port), addresses)| {
                let process = processes.get(&pid)?;
                Some(Listener {
                    port,
                    protocol: Protocol::Tcp,
                    addresses,
                    process: process.id,
                })
            })
            .collect::<Vec<_>>();
        let mut listeners = listeners;
        listeners.sort_by_key(|l| (l.port, l.process));

        let mut processes: Vec<ProcessInfo> = processes.into_values().collect();
        processes.sort_by_key(|p| p.id);
        Ok(Scan {
            listeners,
            processes,
        })
    }
}

fn process_info(pid: u32, process: &sysinfo::Process) -> ProcessInfo {
    ProcessInfo {
        id: ProcessId {
            pid,
            start: process.start_time(),
        },
        name: process.name().to_string_lossy().into_owned(),
        executable: process.exe().map(std::path::Path::to_path_buf),
        command_line: process
            .cmd()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect(),
        cwd: process.cwd().map(std::path::Path::to_path_buf),
        uid: uid_of(process),
    }
}

#[cfg(unix)]
fn uid_of(process: &sysinfo::Process) -> Option<u32> {
    process.user_id().map(|uid| **uid)
}

#[cfg(not(unix))]
fn uid_of(_process: &sysinfo::Process) -> Option<u32> {
    None
}

/// Groups raw `(pid, port, address)` sockets into one entry per `(pid, port)` with its sorted, unique
/// addresses (a port bound on IPv4 and IPv6 is one listener).
fn group_sockets(
    sockets: impl IntoIterator<Item = (u32, u16, IpAddr)>,
) -> BTreeMap<(u32, u16), Vec<IpAddr>> {
    let mut grouped: BTreeMap<(u32, u16), BTreeSet<IpAddr>> = BTreeMap::new();
    for (pid, port, address) in sockets {
        grouped.entry((pid, port)).or_default().insert(address);
    }
    grouped
        .into_iter()
        .map(|(key, addresses)| (key, addresses.into_iter().collect()))
        .collect()
}

/// A source that returns a fixed scan, for tests in this crate and in the crates built on it.
#[derive(Debug, Clone, Default)]
pub struct FixturePortSource {
    scan: Scan,
}

impl FixturePortSource {
    /// Creates a source that always returns `scan`.
    #[must_use]
    pub fn new(scan: Scan) -> Self {
        Self { scan }
    }
}

impl PortSource for FixturePortSource {
    fn scan(&mut self) -> Result<Scan, SourceError> {
        Ok(self.scan.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn groups_ipv4_and_ipv6_of_the_same_port() {
        let grouped = group_sockets([
            (10, 3000, ip("::")),
            (10, 3000, ip("0.0.0.0")),
            (10, 3000, ip("::")),
            (10, 8080, ip("127.0.0.1")),
            (11, 3000, ip("127.0.0.1")),
        ]);
        assert_eq!(grouped.len(), 3);
        assert_eq!(grouped[&(10, 3000)], vec![ip("0.0.0.0"), ip("::")]);
        assert_eq!(grouped[&(10, 8080)], vec![ip("127.0.0.1")]);
        assert_eq!(grouped[&(11, 3000)], vec![ip("127.0.0.1")]);
    }

    #[test]
    fn fixture_returns_its_scan_every_time() {
        let id = ProcessId { pid: 7, start: 1 };
        let scan = Scan {
            listeners: vec![Listener {
                port: 5173,
                protocol: Protocol::Tcp,
                addresses: vec![ip("::1")],
                process: id,
            }],
            processes: vec![ProcessInfo {
                id,
                name: "vite".into(),
                executable: None,
                command_line: Vec::new(),
                cwd: Some("/work/my-app".into()),
                uid: Some(501),
            }],
        };
        let mut source = FixturePortSource::new(scan.clone());
        assert_eq!(source.scan().unwrap(), scan);
        assert_eq!(source.scan().unwrap(), scan);
    }
}
