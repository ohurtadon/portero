//! Where listeners come from: the [`PortSource`] trait, the real system source and a fixture for tests.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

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

impl Scan {
    /// The process with this identity, if it is part of the scan.
    #[must_use]
    pub fn process(&self, id: ProcessId) -> Option<&ProcessInfo> {
        self.processes
            .binary_search_by_key(&id, |p| p.id)
            .ok()
            .map(|index| &self.processes[index])
    }
}

/// Errors from a [`PortSource`].
///
/// The underlying errors are kept as messages, for display only: the `listeners` crate's error type cannot
/// be sent between threads.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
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
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let sockets = listeners::get_all().map_err(|e| SourceError::Sockets(e.to_string()))?;
        let grouped = group_sockets(tcp_listen_sockets(sockets));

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

        let processes = pids
            .into_iter()
            .filter_map(|pid| {
                let process = self.system.process(pid)?;
                Some((pid.as_u32(), process_info(pid.as_u32(), process)))
            })
            .collect();
        Ok(build_scan(grouped, processes, started))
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
            .collect::<Vec<_>>()
            .into(),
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

/// Keeps the TCP sockets in the `LISTEN` state, as `(pid, port, address)`. `listeners` returns every
/// socket: UDP ones and TCP ones in any state.
fn tcp_listen_sockets(
    sockets: impl IntoIterator<Item = listeners::Listener>,
) -> impl Iterator<Item = (u32, u16, IpAddr)> {
    sockets
        .into_iter()
        .filter(|l| {
            l.protocol == listeners::Protocol::TCP && l.state == listeners::SocketState::Listen
        })
        .map(|l| (l.process.pid, l.socket.port(), l.socket.ip()))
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

/// Joins grouped sockets with the processes read for their PIDs.
///
/// A listener is left out when its PID has no process (it exited during the scan) or when that process
/// started after the scan began (`started`, in seconds since the Unix epoch): then the PID was reused
/// between listing the sockets and reading the processes, and the socket belonged to another process.
/// The start time comes from `sysinfo` and can disagree with the wall clock by a second, so a process
/// that started just before the scan may be missed once; the next scan picks it up.
fn build_scan(
    grouped: BTreeMap<(u32, u16), Vec<IpAddr>>,
    mut processes: BTreeMap<u32, ProcessInfo>,
    started: u64,
) -> Scan {
    processes.retain(|_, process| process.id.start <= started);
    let mut listeners: Vec<Listener> = grouped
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
        .collect();
    listeners.sort_by_key(|l| (l.port, l.process));

    let used: BTreeSet<ProcessId> = listeners.iter().map(|l| l.process).collect();
    let mut processes: Vec<ProcessInfo> = processes
        .into_values()
        .filter(|p| used.contains(&p.id))
        .collect();
    processes.sort_by_key(|p| p.id);
    Scan {
        listeners,
        processes,
    }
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
    use crate::model::CommandLine;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn socket(
        pid: u32,
        address: &str,
        protocol: listeners::Protocol,
        state: listeners::SocketState,
    ) -> listeners::Listener {
        listeners::Listener {
            process: listeners::Process {
                pid,
                name: "test".into(),
                path: String::new(),
            },
            socket: address.parse().unwrap(),
            protocol,
            state,
        }
    }

    fn process(pid: u32, start: u64) -> ProcessInfo {
        ProcessInfo {
            id: ProcessId { pid, start },
            name: format!("process-{pid}"),
            executable: None,
            command_line: CommandLine::default(),
            cwd: None,
            uid: Some(501),
        }
    }

    #[test]
    fn keeps_only_tcp_sockets_in_listen() {
        use listeners::{Protocol::TCP, Protocol::UDP, SocketState};
        let kept: Vec<_> = tcp_listen_sockets([
            socket(1, "127.0.0.1:3000", TCP, SocketState::Listen),
            socket(1, "127.0.0.1:50000", TCP, SocketState::Established),
            socket(2, "0.0.0.0:5353", UDP, SocketState::Listen),
            socket(2, "[::]:8080", TCP, SocketState::Listen),
            socket(3, "127.0.0.1:4000", TCP, SocketState::TimeWait),
        ])
        .collect();
        assert_eq!(kept, vec![(1, 3000, ip("127.0.0.1")), (2, 8080, ip("::"))]);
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
    fn builds_a_sorted_scan_and_drops_listeners_without_a_process() {
        let grouped = group_sockets([
            (20, 8080, ip("127.0.0.1")),
            (10, 3000, ip("::1")),
            (30, 5000, ip("::")), // its process exited before it was read
            (10, 9000, ip("::1")),
        ]);
        let processes = BTreeMap::from([(10, process(10, 100)), (20, process(20, 100))]);
        let scan = build_scan(grouped, processes, 200);

        let ports: Vec<u16> = scan.listeners.iter().map(|l| l.port).collect();
        assert_eq!(ports, vec![3000, 8080, 9000]);
        let pids: Vec<u32> = scan.processes.iter().map(|p| p.id.pid).collect();
        assert_eq!(pids, vec![10, 20]);
        assert_eq!(
            scan.process(ProcessId {
                pid: 20,
                start: 100
            })
            .map(|p| p.name.as_str()),
            Some("process-20")
        );
        assert!(
            scan.process(ProcessId {
                pid: 30,
                start: 100
            })
            .is_none()
        );
    }

    #[test]
    fn drops_a_pid_reused_after_the_scan_began() {
        let grouped = group_sockets([(10, 3000, ip("::1")), (20, 4000, ip("::1"))]);
        // Process 20 started after the sockets were listed: its PID now belongs to someone else.
        let processes = BTreeMap::from([(10, process(10, 100)), (20, process(20, 201))]);
        let scan = build_scan(grouped, processes, 200);

        assert_eq!(scan.listeners.len(), 1);
        assert_eq!(scan.listeners[0].port, 3000);
        assert_eq!(scan.processes.len(), 1);
    }

    #[test]
    fn a_process_started_in_the_scan_second_is_kept() {
        let grouped = group_sockets([(10, 3000, ip("::1"))]);
        let scan = build_scan(grouped, BTreeMap::from([(10, process(10, 200))]), 200);
        assert_eq!(scan.listeners.len(), 1);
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
                cwd: Some("/work/my-app".into()),
                ..process(7, 1)
            }],
        };
        let mut source = FixturePortSource::new(scan.clone());
        assert_eq!(source.scan().unwrap(), scan);
        assert_eq!(source.scan().unwrap(), scan);
    }
}
