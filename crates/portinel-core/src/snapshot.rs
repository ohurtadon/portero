//! Enriches one port scan and groups its listeners for consumers.

use std::collections::BTreeMap;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;

use crate::docker::match_container;
use crate::{
    Category, DockerBinding, DockerContainer, HttpProbe, HttpProbeResult, Listener, PortSource,
    ProcessId, ProcessInfo, Project, Protocol, Scan, SourceError, classify_process, docker_runtime,
    resolve_project,
};

/// All listeners in one scan, organized by project and category.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Development listeners in a Git project, with groups sorted by repository root.
    pub projects: Vec<ProjectGroup>,
    /// Listeners outside a project, including development runtimes and unknown owners.
    pub no_project: Vec<SnapshotListener>,
    /// Listeners classified as system, even if their owner has a project.
    pub system: Vec<SnapshotListener>,
}

/// Listeners that belong to the same Git repository root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectGroup {
    /// Project shared by the listeners.
    pub project: Project,
    /// Listeners in scan order (port, then process identity).
    pub listeners: Vec<SnapshotListener>,
}

/// A listening socket and the metadata available for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotListener {
    /// Socket and its process identity from the scan.
    pub listener: Listener,
    /// Metadata about that exact process, when available.
    pub process: Option<SnapshotProcess>,
    /// Classification of the listener.
    pub category: Category,
    /// HTTP metadata, when an eligible probe received a response. The page metadata is untrusted.
    pub http: Option<HttpProbeResult>,
    /// The unambiguous container that published this host listener, if known.
    pub container: Option<Arc<DockerContainer>>,
}

/// Process metadata for display and export. Command arguments are masked.
#[derive(Clone, PartialEq, Eq)]
pub struct SnapshotProcess {
    /// Name reported by the system.
    pub name: String,
    /// Executable path, when known.
    pub executable: Option<PathBuf>,
    /// Working directory, when known.
    pub cwd: Option<PathBuf>,
    /// Owner's real user ID, when known.
    pub uid: Option<u32>,
    /// Git project found from the working directory, when available.
    pub project: Option<Project>,
    /// Argument list with common sensitive values masked.
    pub masked_arguments: Vec<String>,
}

impl fmt::Debug for SnapshotProcess {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SnapshotProcess")
            .field("name", &self.name)
            .field("executable", &self.executable)
            .field("cwd", &self.cwd)
            .field("uid", &self.uid)
            .field("project", &self.project)
            .field("argument_count", &self.masked_arguments.len())
            .finish_non_exhaustive()
    }
}

/// Optional enrichment inputs for a snapshot. By default, HTTP probing is disabled.
#[derive(Clone, Copy, Default)]
pub struct SnapshotOptions<'a> {
    /// An HTTP probe to use for eligible development listeners. `None` disables probing.
    pub http_probe: Option<&'a dyn HttpProbe>,
    /// Ports that should not be probed even when a probe is configured.
    pub skip_http_ports: &'a [u16],
    /// Ports to omit from the snapshot without probing them.
    pub ignored_ports: &'a [u16],
    /// Process names to omit, matched exactly and without ASCII case sensitivity.
    pub ignored_processes: &'a [String],
    /// Full identities of processes the caller has verified as signed by Apple.
    pub apple_signed_processes: &'a [ProcessId],
}

/// Scans once and enriches every listener with available project, process and HTTP metadata.
///
/// Keeps scan order inside each group. An HTTP probe is attempted only for a development
/// listener whose address can receive requests at `127.0.0.1` and whose owner is unambiguous in
/// the scan. Probe results belong only to eligible listeners at that endpoint in this snapshot.
///
/// # Errors
/// Returns the source error if the listener scan fails.
pub fn snapshot(
    source: &mut dyn PortSource,
    options: SnapshotOptions<'_>,
) -> Result<Snapshot, SourceError> {
    let scan = source.scan()?;
    Ok(snapshot_from_scan(&scan, options, &[]))
}

/// Enriches a captured scan with project, HTTP and optional local Docker metadata.
///
/// Docker bindings annotate matching host listeners. They cannot create a new listener.
#[must_use]
pub fn snapshot_from_scan(
    scan: &Scan,
    options: SnapshotOptions<'_>,
    docker_bindings: &[DockerBinding],
) -> Snapshot {
    let owners = if options.http_probe.is_some() {
        loopback_owners(&scan.listeners)
    } else {
        BTreeMap::new()
    };
    let mut enrichment = BTreeMap::new();
    let mut probes = BTreeMap::new();
    let mut projects = BTreeMap::new();
    let mut compose_projects = BTreeMap::new();
    let mut snapshot = Snapshot::default();

    for listener in &scan.listeners {
        if options.ignored_ports.contains(&listener.port)
            || scan.process(listener.process).is_some_and(|process| {
                options
                    .ignored_processes
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&process.name))
            })
        {
            continue;
        }
        let process = enrichment.entry(listener.process).or_insert_with(|| {
            scan.process(listener.process).map(|process| {
                enrich_process(
                    process,
                    options.apple_signed_processes.contains(&process.id),
                )
            })
        });
        let (process, category) = process
            .as_ref()
            .map_or((None, Category::NoProject), |(process, category)| {
                (Some(process.clone()), *category)
            });
        let container = process
            .as_ref()
            .filter(|_| category == Category::Development)
            .and_then(|process| docker_runtime(&process.name, process.executable.as_deref()))
            .and_then(|runtime| match_container(listener, runtime, docker_bindings));
        let project = match container.as_deref() {
            Some(container) => container.compose_directory.as_ref().and_then(|directory| {
                compose_projects
                    .entry(directory.clone())
                    .or_insert_with(|| compose_repository(directory))
                    .clone()
            }),
            None => process.as_ref().and_then(|process| process.project.clone()),
        };
        let http = options.http_probe.and_then(|probe| {
            let port = listener.port;
            if category != Category::Development
                || listener.protocol != Protocol::Tcp
                || options.skip_http_ports.contains(&port)
                || owners.get(&port) != Some(&Some(listener.process))
                || !listener
                    .addresses
                    .iter()
                    .copied()
                    .any(accepts_ipv4_loopback)
            {
                return None;
            }
            probes
                .entry(port)
                .or_insert_with(|| probe.probe(port))
                .clone()
        });
        let entry = SnapshotListener {
            listener: listener.clone(),
            process,
            category,
            http,
            container,
        };
        if category == Category::System {
            snapshot.system.push(entry);
        } else if let Some(project) = project {
            projects
                .entry(project.root.clone())
                .or_insert_with(|| ProjectGroup {
                    project,
                    listeners: Vec::new(),
                })
                .listeners
                .push(entry);
        } else {
            snapshot.no_project.push(entry);
        }
    }
    snapshot.projects = projects.into_values().collect();
    snapshot
}

fn compose_repository(directory: &std::path::Path) -> Option<Project> {
    if !directory.is_absolute() {
        return None;
    }
    let directory = directory.canonicalize().ok()?;
    directory
        .is_dir()
        .then(|| resolve_project(&directory))
        .flatten()
}

fn enrich_process(process: &ProcessInfo, signed_by_apple: bool) -> (SnapshotProcess, Category) {
    let project = process.cwd.as_deref().and_then(resolve_project);
    let category = classify_process(process, project.as_ref(), signed_by_apple);
    let metadata = SnapshotProcess {
        name: process.name.clone(),
        executable: process.executable.clone(),
        cwd: process.cwd.clone(),
        uid: process.uid,
        project,
        masked_arguments: process.command_line.masked_arguments(),
    };
    (metadata, category)
}

fn accepts_ipv4_loopback(address: IpAddr) -> bool {
    let ipv4 = match address {
        IpAddr::V4(address) => Some(address),
        IpAddr::V6(address) => address.to_ipv4_mapped(),
    };
    ipv4.is_some_and(|address| address == Ipv4Addr::LOCALHOST || address.is_unspecified())
}

fn loopback_owners(listeners: &[Listener]) -> BTreeMap<u16, Option<ProcessId>> {
    let mut owners = BTreeMap::new();
    for listener in listeners {
        if listener.protocol != Protocol::Tcp
            || !listener.addresses.iter().copied().any(|address| {
                // An IPv6 wildcard could also accept IPv4, depending on the socket's IPV6_V6ONLY setting.
                accepts_ipv4_loopback(address)
                    || matches!(address, IpAddr::V6(address) if address.is_unspecified())
            })
        {
            continue;
        }
        owners
            .entry(listener.port)
            .and_modify(|owner| {
                if *owner != Some(listener.process) {
                    *owner = None;
                }
            })
            .or_insert(Some(listener.process));
    }
    owners
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FixturePortSource;
    use crate::test_support::TempDir;
    use std::cell::RefCell;
    use std::fs;
    use std::path::Path;

    #[derive(Default)]
    struct RecordingProbe {
        calls: RefCell<Vec<u16>>,
        unavailable: Option<u16>,
    }

    impl HttpProbe for RecordingProbe {
        fn probe(&self, port: u16) -> Option<HttpProbeResult> {
            self.calls.borrow_mut().push(port);
            (self.unavailable != Some(port)).then(|| HttpProbeResult {
                status: 200,
                title: Some(format!("Port {port}")),
                favicon_url: None,
            })
        }
    }

    fn id(pid: u32) -> ProcessId {
        ProcessId { pid, start: 1 }
    }

    fn listener(port: u16, pid: u32, addresses: &[&str]) -> Listener {
        Listener {
            port,
            protocol: Protocol::Tcp,
            addresses: addresses
                .iter()
                .map(|address| address.parse().unwrap())
                .collect(),
            process: id(pid),
        }
    }

    fn process(pid: u32, name: &str) -> ProcessInfo {
        ProcessInfo {
            id: id(pid),
            name: name.into(),
            executable: None,
            command_line: crate::CommandLine::default(),
            cwd: None,
            uid: Some(501),
        }
    }

    #[test]
    fn excludes_ignored_entries_without_probing_them_or_creating_a_false_unique_owner() {
        let mut source = source(
            vec![
                listener(3000, 10, &["127.0.0.1"]),
                listener(3001, 11, &["127.0.0.1"]),
                listener(3002, 10, &["127.0.0.1"]),
                listener(3002, 11, &["0.0.0.0"]),
                listener(3003, 10, &["127.0.0.1"]),
            ],
            vec![process(10, "node"), process(11, "python")],
        );
        let probe = RecordingProbe::default();
        let current = snapshot(
            &mut source,
            SnapshotOptions {
                http_probe: Some(&probe),
                ignored_ports: &[3000],
                ignored_processes: &["PYTHON".into()],
                ..SnapshotOptions::default()
            },
        )
        .unwrap();
        assert_eq!(
            current
                .no_project
                .iter()
                .map(|entry| entry.listener.port)
                .collect::<Vec<_>>(),
            [3002, 3003]
        );
        assert!(current.no_project[0].http.is_none());
        assert_eq!(*probe.calls.borrow(), [3003]);
    }

    fn in_project(mut process: ProcessInfo, cwd: &Path) -> ProcessInfo {
        process.cwd = Some(cwd.to_path_buf());
        process
    }

    fn repository(dir: &Path, branch: &str) -> PathBuf {
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join(".git/HEAD"), format!("ref: refs/heads/{branch}\n")).unwrap();
        dir.canonicalize().unwrap()
    }

    fn source(mut listeners: Vec<Listener>, mut processes: Vec<ProcessInfo>) -> FixturePortSource {
        listeners.sort_by_key(|listener| (listener.port, listener.process));
        processes.sort_by_key(|process| process.id);
        FixturePortSource::new(Scan {
            listeners,
            processes,
        })
    }

    fn ports(listeners: &[SnapshotListener]) -> Vec<u16> {
        listeners.iter().map(|entry| entry.listener.port).collect()
    }

    #[test]
    fn groups_compose_ports_with_their_repository_and_preserves_unmatched_listeners() {
        use crate::DockerRuntime;

        let temp = TempDir::new();
        let project = repository(&temp.path().join("my-app"), "feature/search");
        let compose = project.join("infra");
        fs::create_dir(&compose).unwrap();
        let scan = source(
            (3000..3005)
                .map(|port| listener(port, if port == 3002 { 11 } else { 10 }, &["127.0.0.1"]))
                .collect(),
            vec![
                process(10, "com.docker.backend"),
                in_project(process(11, "node"), &project),
            ],
        )
        .scan()
        .unwrap();
        let binding = |port, directory| DockerBinding {
            host: "127.0.0.1".parse().unwrap(),
            port,
            container: Arc::new(DockerContainer {
                runtime: DockerRuntime::Desktop,
                id: format!("fixture-{port}"),
                name: "my-app-db-1".into(),
                image: None,
                compose_project: Some("my-app".into()),
                compose_directory: Some(directory),
            }),
        };
        let bindings = [
            binding(3000, compose.clone()),
            binding(3001, project.join("does-not-exist")),
            binding(3002, compose.clone()), // Native listener: the Docker metadata does not apply.
            binding(3004, "my-app/infra".into()),
            binding(3005, compose), // Published binding has no observed host listener.
        ];
        let snapshot = snapshot_from_scan(&scan, SnapshotOptions::default(), &bindings);
        let [group] = snapshot.projects.as_slice() else {
            panic!("expected one repository")
        };
        assert_eq!(group.project.root, project);
        assert_eq!(group.project.branch.as_deref(), Some("feature/search"));
        assert_eq!(ports(&group.listeners), [3000, 3002]);
        assert!(group.listeners[0].container.is_some());
        assert!(group.listeners[1].container.is_none());
        assert_eq!(ports(&snapshot.no_project), [3001, 3003, 3004]);
        assert!(snapshot.no_project[1].container.is_none());
        assert!(
            snapshot.no_project[0].container.is_some()
                && snapshot.no_project[2].container.is_some()
        );
    }

    #[test]
    fn groups_by_repository_root_and_preserves_listener_order() {
        let temp = TempDir::new();
        let first = repository(&temp.path().join("first/my-app"), "main");
        let nested = first.join("packages/web");
        fs::create_dir_all(&nested).unwrap();
        let second = repository(&temp.path().join("second/my-app"), "feature/search");
        let mut scan = source(
            vec![
                listener(8080, 1, &["127.0.0.1"]),
                listener(3030, 2, &["0.0.0.0"]),
                listener(3000, 3, &["127.0.0.1"]),
            ],
            vec![
                in_project(process(1, "api"), &first),
                in_project(process(2, "web"), &nested),
                in_project(process(3, "docs"), &second),
            ],
        );

        let result = snapshot(&mut scan, SnapshotOptions::default()).unwrap();
        assert_eq!(result.projects.len(), 2);
        let first_group = &result.projects[0];
        let second_group = &result.projects[1];
        assert_eq!(first_group.project.name, second_group.project.name);
        assert_eq!(first_group.project.root, first);
        assert_eq!(first_group.project.branch.as_deref(), Some("main"));
        assert_eq!(ports(&first_group.listeners), [3030, 8080]);
        assert_eq!(
            first_group.listeners[0]
                .process
                .as_ref()
                .unwrap()
                .cwd
                .as_ref(),
            Some(&nested)
        );
        assert_eq!(second_group.project.root, second);
        assert_eq!(
            second_group.project.branch.as_deref(),
            Some("feature/search")
        );
        assert_eq!(ports(&second_group.listeners), [3000]);
    }

    #[test]
    fn preserves_unprojected_and_system_listeners_with_masked_arguments() {
        let temp = TempDir::new();
        let root = repository(&temp.path().join("my-app"), "main");
        let mut system = in_project(process(1, "system-service"), &root);
        system.executable = Some("/usr/libexec/system-service".into());
        let mut dev = process(2, "node");
        dev.command_line = vec![
            "node".into(),
            "--token=example-value".into(),
            "positional-example".into(),
        ]
        .into();
        let restarted = ProcessInfo {
            id: ProcessId { pid: 4, start: 2 },
            ..process(4, "node")
        };
        let mut scan = source(
            (1_u16..=4)
                .map(|number| listener(3000 + number, u32::from(number), &["127.0.0.1"]))
                .collect(),
            vec![system, dev, process(3, "standalone"), restarted],
        );

        let result = snapshot(&mut scan, SnapshotOptions::default()).unwrap();
        assert_eq!(ports(&result.system), [3001]);
        assert_eq!(result.system[0].category, Category::System);
        assert!(result.system[0].process.as_ref().unwrap().project.is_some());
        assert_eq!(ports(&result.no_project), [3002, 3003, 3004]);
        let dev = &result.no_project[0];
        assert_eq!(dev.category, Category::Development);
        assert_eq!(
            dev.process.as_ref().unwrap().masked_arguments,
            ["node", "--token=[redacted]", "positional-example"]
        );
        assert!(!format!("{result:?}").contains("positional-example"));
        assert_eq!(result.no_project[1].category, Category::NoProject);
        assert_eq!(result.no_project[2].category, Category::NoProject);
        assert_eq!(result.no_project[2].process, None);
        assert_eq!(result.projects, Vec::<ProjectGroup>::new());
    }

    #[test]
    fn probes_reachable_development_listeners_and_preserves_failed_probes() {
        let probe = RecordingProbe {
            unavailable: Some(3001),
            ..RecordingProbe::default()
        };
        let mut scan = source(
            vec![
                listener(3000, 1, &["127.0.0.1", "::1"]),
                listener(3001, 1, &["0.0.0.0"]),
                listener(3002, 2, &["127.0.0.1"]),
                listener(3003, 3, &["::ffff:127.0.0.1"]),
                listener(3004, 4, &["127.0.0.1"]),
            ],
            vec![
                process(1, "node"),
                process(2, "server"),
                process(3, "bun"),
                ProcessInfo {
                    uid: Some(0),
                    ..process(4, "node")
                },
            ],
        );

        let result = snapshot(
            &mut scan,
            SnapshotOptions {
                http_probe: Some(&probe),
                ..SnapshotOptions::default()
            },
        )
        .unwrap();
        assert_eq!(*probe.calls.borrow(), [3000, 3001, 3003]);
        assert_eq!(ports(&result.no_project), [3000, 3001, 3002, 3003]);
        assert_eq!(
            result.no_project[0].http.as_ref().unwrap().title.as_deref(),
            Some("Port 3000")
        );
        assert_eq!(result.no_project[1].http, None);
        assert_eq!(result.no_project[2].http, None);
        assert_eq!(result.no_project[3].http.as_ref().unwrap().status, 200);
        assert_eq!(result.system[0].http, None);
    }

    #[test]
    fn skips_ambiguous_endpoints_and_addresses_other_than_ipv4_loopback() {
        let probe = RecordingProbe::default();
        let mut scan = source(
            vec![
                listener(3000, 1, &["127.0.0.1"]),
                listener(3000, 2, &["0.0.0.0"]),
                listener(3001, 1, &["127.0.0.1"]),
                listener(3001, 3, &["::"]),
                listener(3002, 1, &["::", "::1"]),
                listener(3003, 1, &["127.0.0.2", "192.0.2.1"]),
                listener(3004, 1, &["127.0.0.1"]),
                listener(3004, 2, &["192.0.2.1"]),
            ],
            vec![process(1, "node"), process(2, "other"), process(3, "bun")],
        );

        let result = snapshot(
            &mut scan,
            SnapshotOptions {
                http_probe: Some(&probe),
                ..SnapshotOptions::default()
            },
        )
        .unwrap();
        assert_eq!(*probe.calls.borrow(), [3004]);
        assert_eq!(result.no_project.len(), 8);
        let probe_results: Vec<_> = result
            .no_project
            .iter()
            .filter(|entry| entry.http.is_some())
            .map(|entry| entry.listener.process)
            .collect();
        assert_eq!(probe_results, [id(1)]);
    }

    #[test]
    fn respects_disabled_probes_and_per_port_exclusions() {
        let probe = RecordingProbe::default();
        let mut scan = source(
            vec![
                listener(3000, 1, &["127.0.0.1"]),
                listener(3001, 1, &["127.0.0.1"]),
            ],
            vec![process(1, "node")],
        );

        let disabled = snapshot(&mut scan, SnapshotOptions::default()).unwrap();
        assert_eq!(ports(&disabled.no_project), [3000, 3001]);
        assert!(disabled.no_project.iter().all(|entry| entry.http.is_none()));
        let enabled = snapshot(
            &mut scan,
            SnapshotOptions {
                http_probe: Some(&probe),
                skip_http_ports: &[3001],
                ..SnapshotOptions::default()
            },
        )
        .unwrap();
        assert_eq!(*probe.calls.borrow(), [3000]);
        assert!(enabled.no_project[0].http.is_some());
        assert_eq!(enabled.no_project[1].http, None);
    }

    #[test]
    fn applies_verified_signatures_only_to_the_matching_process_identity() {
        let mut scan = source(
            vec![
                listener(3000, 1, &["127.0.0.1"]),
                listener(3001, 2, &["127.0.0.1"]),
            ],
            vec![process(1, "node"), process(2, "bun")],
        );

        let result = snapshot(
            &mut scan,
            SnapshotOptions {
                apple_signed_processes: &[id(1), ProcessId { pid: 2, start: 0 }],
                ..SnapshotOptions::default()
            },
        )
        .unwrap();
        assert_eq!(ports(&result.system), [3000]);
        assert_eq!(ports(&result.no_project), [3001]);
        assert_eq!(result.no_project[0].category, Category::Development);
    }

    #[test]
    fn propagates_a_scan_failure() {
        struct FailingSource;

        impl PortSource for FailingSource {
            fn scan(&mut self) -> Result<Scan, SourceError> {
                Err(SourceError::Sockets("unavailable".into()))
            }
        }

        assert!(
            matches!(snapshot(&mut FailingSource, SnapshotOptions::default()), Err(SourceError::Sockets(message)) if message == "unavailable")
        );
    }
}
