use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use portinel_core::{ProcessId, SourceError};
use portinel_daemon::socket::{SocketServer, SocketSources, app_socket_path};
use portinel_daemon::{
    AnnotationStore, Daemon, DaemonState, PollingPreferences, StopError, stop_listener,
};
use tokio::runtime::{Builder, Handle};
use tokio::sync::{Notify, broadcast, oneshot, watch};

use crate::annotations::{self, AnnotationSecrets};
use crate::manifest_model::ManifestReview;
use crate::manifests::{AppManifests, ManifestActionError};
use crate::model::{ListenerEvent, MenuState, PortRow};
use crate::service_control::{ServiceAction, ServiceControl, ServiceError};
use crate::service_logs::LogPath;
use crate::socket_services::SocketServices;
use crate::trust_store::TrustKey;

/// Receives live updates on the daemon thread. Return promptly and dispatch UI work to the UI thread.
#[uniffi::export(with_foreign)]
pub trait PortinelObserver: Send + Sync {
    /// Delivers the latest read-only menu state, including changes to scan availability.
    fn state_changed(&self, state: MenuState);

    /// Delivers listener events in daemon order. Read the current state to recover from a missed batch.
    fn events_received(&self, events: Vec<ListenerEvent>);

    /// Names and bundle identifiers of running apps, for `requires_app` checks on service
    /// actions requested over the local socket. Called off the main thread.
    fn running_apps(&self) -> Vec<String>;
}

/// Failure to create the daemon thread.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum StartError {
    /// The operating system could not start a background worker.
    #[error("could not start the Portinel worker")]
    WorkerUnavailable,
}

/// Persisted scan settings passed by the app at startup and after edits.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuPreferences {
    /// Enables eligible HTTP probes on loopback.
    pub probe_http: bool,
    /// Omits these ports from snapshots and probing.
    pub ignored_ports: Vec<u16>,
    /// Omits processes by their case-insensitive names.
    pub ignored_processes: Vec<String>,
    /// Fixed interval in seconds. A missing or zero interval uses the adaptive cadence.
    pub interval_seconds: Option<u32>,
}

impl From<MenuPreferences> for PollingPreferences {
    fn from(preferences: MenuPreferences) -> Self {
        let mut ignored_ports = preferences.ignored_ports;
        ignored_ports.sort_unstable();
        ignored_ports.dedup();
        let mut ignored_processes: Vec<_> = preferences
            .ignored_processes
            .iter()
            .map(|name| name.trim().to_ascii_lowercase())
            .filter(|name| !name.is_empty())
            .collect();
        ignored_processes.sort_unstable();
        ignored_processes.dedup();
        Self {
            probe_http: preferences.probe_http,
            ignored_ports,
            ignored_processes,
            interval_seconds: preferences.interval_seconds.and_then(NonZeroU32::new),
        }
    }
}

/// Failure to perform a menu action for a live listener.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum ActionError {
    /// The listener is absent from the current scan.
    #[error("the listener changed or is no longer available")]
    Stale,
    /// The action is unavailable or the operating system could not perform it.
    #[error("the action is unavailable")]
    Unavailable,
    /// The app cannot stop the selected process.
    #[error("the process cannot be stopped by this app")]
    Denied,
}

/// One local daemon session, owned by the app.
#[derive(uniffi::Object)]
pub struct PortinelSession {
    app: Arc<AppState>,
    visible: watch::Sender<bool>,
    preferences: watch::Sender<PollingPreferences>,
    stop: Mutex<Option<oneshot::Sender<()>>>,
    stopping: Mutex<BTreeSet<ProcessId>>,
}

pub(crate) struct AppState {
    pub(crate) menu: Mutex<MenuState>,
    manifests: Mutex<AppManifests>,
    services: ServiceControl,
    refresh: Notify,
    annotations: Arc<AnnotationStore>,
    annotation_secrets: Mutex<AnnotationSecrets>,
}

impl AppState {
    pub(crate) fn act(
        &self,
        root: &str,
        id: &str,
        revision: &str,
        action: ServiceAction,
        running_apps: &[String],
        external: bool,
    ) -> Result<(), ServiceError> {
        let menu = lock(&self.menu).clone();
        if menu.scan_failed {
            return Err(ServiceError::Unavailable);
        }
        let manifest = menu
            .snapshot
            .as_ref()
            .and_then(|snapshot| {
                snapshot
                    .projects
                    .iter()
                    .find(|project| project.root == root)
            })
            .and_then(|project| project.manifest.as_ref())
            .ok_or(ServiceError::Unavailable)?;
        let result =
            self.services
                .act((root, id), action, running_apps, &manifest.services, || {
                    lock(&self.manifests).approved_service(root, id, revision, external)
                });
        self.refresh.notify_one();
        result
    }

    pub(crate) fn service_log(&self, root: &str, id: &str) -> Result<String, ServiceError> {
        let known = lock(&self.menu).snapshot.as_ref().is_some_and(|snapshot| {
            snapshot
                .projects
                .iter()
                .find(|group| group.root == root)
                .and_then(|group| group.manifest.as_ref())
                .is_some_and(|manifest| manifest.services.iter().any(|service| service.id == id))
        });
        if !known {
            return Err(ServiceError::LogsUnavailable);
        }
        LogPath::local(std::path::Path::new(root), id)
            .and_then(|logs| logs.tail())
            .map_err(|_| ServiceError::LogsUnavailable)
    }
}

/// Starts the daemon with the app's current scan preferences.
///
/// # Errors
/// Returns an error if the background thread cannot be started. Runtime and scan failures
/// are reported through the observer's state callback.
///
/// `trust_key` is the app's 32-byte secret from the Keychain. Approvals are authenticated with
/// it; any other length leaves the trust store unavailable, so nothing is trusted.
#[uniffi::export]
pub fn start_daemon(
    observer: Arc<dyn PortinelObserver>,
    preferences: MenuPreferences,
    #[allow(clippy::needless_pass_by_value)] trust_key: Vec<u8>,
) -> Result<Arc<PortinelSession>, StartError> {
    start(
        observer,
        preferences.into(),
        AppManifests::local(TrustKey::new(&trust_key)),
        app_socket_path(),
        Daemon::start_system,
    )
}

fn start(
    observer: Arc<dyn PortinelObserver>,
    preferences: PollingPreferences,
    manifests: AppManifests,
    socket: Option<PathBuf>,
    init: impl FnOnce(&Handle, PollingPreferences) -> Result<Daemon, SourceError> + Send + 'static,
) -> Result<Arc<PortinelSession>, StartError> {
    let app = Arc::new(AppState {
        menu: Mutex::default(),
        manifests: Mutex::new(manifests),
        services: ServiceControl::default(),
        refresh: Notify::new(),
        annotations: Arc::default(),
        annotation_secrets: Mutex::default(),
    });
    let (visible, visibility) = watch::channel(false);
    let (preferences, updates) = watch::channel(preferences);
    let (stop, shutdown) = oneshot::channel();
    let worker_state = Arc::clone(&app);
    thread::Builder::new()
        .name("portinel-daemon".into())
        .spawn(move || {
            worker(
                &observer,
                &worker_state,
                socket,
                updates,
                visibility,
                shutdown,
                init,
            );
        })
        .map_err(|_| StartError::WorkerUnavailable)?;
    Ok(Arc::new(PortinelSession {
        app,
        visible,
        preferences,
        stop: Mutex::new(Some(stop)),
        stopping: Mutex::default(),
    }))
}

#[uniffi::export]
impl PortinelSession {
    /// Returns the newest read-only state published by this session.
    pub fn current_state(&self) -> MenuState {
        lock(&self.app.menu).clone()
    }

    /// Reads the redacted command comparison for this discovered manifest revision.
    ///
    /// # Errors
    /// Returns an error if the revision changed or the private store is unavailable.
    pub fn review_manifest(
        &self,
        root: &str,
        revision: &str,
    ) -> Result<ManifestReview, ManifestActionError> {
        lock(&self.app.manifests).review(root, revision)
    }

    /// Records the user's in-app confirmation for an exact manifest revision.
    ///
    /// # Errors
    /// Returns an error if re-reading the manifest changes its hash or the store rejects the write.
    pub fn approve_manifest(&self, root: &str, revision: &str) -> Result<(), ManifestActionError> {
        lock(&self.app.manifests).approve(root, revision)?;
        self.app.refresh.notify_one();
        Ok(())
    }

    /// Records the user's in-app choice to allow or forbid the CLI and agents to start, stop and
    /// restart the services of an approved manifest revision.
    ///
    /// # Errors
    /// Returns an error if the revision is no longer the approved one or the store rejects the
    /// write.
    pub fn set_external_control(
        &self,
        root: &str,
        revision: &str,
        allowed: bool,
    ) -> Result<(), ManifestActionError> {
        lock(&self.app.manifests).set_external_control(root, revision, allowed)?;
        self.app.refresh.notify_one();
        Ok(())
    }

    /// Resolves an opaque panel value after an explicit Reveal action in the app.
    pub fn reveal_panel_value(&self, root: &str, id: &str) -> Option<String> {
        lock(&self.app.manifests).reveal(root, id)
    }

    /// Resolves an opaque annotation value after an explicit Reveal action in the app.
    pub fn reveal_annotation_value(&self, id: &str) -> Option<String> {
        lock(&self.app.annotation_secrets).reveal(id)
    }

    /// Performs a user-selected action for the reviewed manifest revision. Call off the UI thread.
    ///
    /// # Errors
    /// Returns an error if trust, dependencies, ownership or execution cannot be verified.
    pub fn act_on_service(
        &self,
        root: &str,
        id: &str,
        revision: &str,
        action: ServiceAction,
        #[allow(clippy::needless_pass_by_value)] running_apps: Vec<String>,
    ) -> Result<(), ServiceError> {
        self.app
            .act(root, id, revision, action, &running_apps, false)
    }

    /// Returns the latest private log output for a discovered service.
    ///
    /// # Errors
    /// Returns an error if the service or its logs are unavailable.
    pub fn service_log(&self, root: &str, id: &str) -> Result<String, ServiceError> {
        self.app.service_log(root, id)
    }

    /// Tells the daemon whether the popover is visible so it can choose its polling rate.
    pub fn set_popover_open(&self, open: bool) {
        self.visible.send_if_modified(|previous| {
            let changed = *previous != open;
            *previous = open;
            changed
        });
    }

    /// Applies scan preferences for this session.
    pub fn set_preferences(&self, preferences: MenuPreferences) {
        self.preferences.send_replace(preferences.into());
    }

    /// Resolves the local HTTP URL for opening or copying in the app.
    ///
    /// # Errors
    /// Returns an error if the listener is stale or does not accept loopback connections.
    pub fn open(&self, id: &str) -> Result<String, ActionError> {
        self.row(id)?.loopback_url.ok_or(ActionError::Unavailable)
    }

    /// Resolves the working directory for Finder or Terminal.
    ///
    /// # Errors
    /// Returns an error if the listener or its working directory is unavailable.
    pub fn reveal(&self, id: &str) -> Result<String, ActionError> {
        self.row(id)?.directory.ok_or(ActionError::Unavailable)
    }

    /// Stops the selected listener's current owner after app confirmation. Call off the UI thread.
    ///
    /// # Errors
    /// Returns an error if the listener changed, another stop is in progress, or the process
    /// cannot be signaled by this app.
    pub fn stop_listener(&self, id: &str) -> Result<(), ActionError> {
        let row = self.row(id)?;
        if row.docker_forwarder {
            return Err(ActionError::Denied);
        }
        let target = ProcessId {
            pid: row.process_id.pid,
            start: row.process_id.start,
        };
        if !lock(&self.stopping).insert(target) {
            return Err(ActionError::Unavailable);
        }
        let result = stop_listener(row.port, target);
        lock(&self.stopping).remove(&target);
        result.map_err(|error| match error {
            StopError::Stale => ActionError::Stale,
            StopError::Denied => ActionError::Denied,
            StopError::Unavailable => ActionError::Unavailable,
        })
    }

    /// Requests shutdown. An in-progress scan finishes in the background.
    pub fn stop(&self) {
        if let Some(stop) = lock(&self.stop).take() {
            let _ = stop.send(());
        }
    }
}

impl PortinelSession {
    fn row(&self, id: &str) -> Result<PortRow, ActionError> {
        let state = lock(&self.app.menu);
        let snapshot = state
            .snapshot
            .as_ref()
            .filter(|_| !state.scan_failed)
            .ok_or(ActionError::Stale)?;
        snapshot
            .projects
            .iter()
            .flat_map(|group| &group.rows)
            .chain(snapshot.docker_groups.iter().flat_map(|group| &group.rows))
            .chain(&snapshot.no_project)
            .chain(&snapshot.system)
            .find(|row| row.id == id)
            .cloned()
            .ok_or(ActionError::Stale)
    }
}

impl Drop for PortinelSession {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

fn worker(
    observer: &Arc<dyn PortinelObserver>,
    app: &Arc<AppState>,
    socket: Option<PathBuf>,
    mut preferences: watch::Receiver<PollingPreferences>,
    visibility: watch::Receiver<bool>,
    shutdown: oneshot::Receiver<()>,
    init: impl FnOnce(&Handle, PollingPreferences) -> Result<Daemon, SourceError>,
) {
    let Ok(runtime) = Builder::new_current_thread().enable_all().build() else {
        publish_failure(observer.as_ref(), &app.menu);
        return;
    };
    let initial = preferences.borrow_and_update().clone();
    let Ok(daemon) = init(runtime.handle(), initial) else {
        publish_failure(observer.as_ref(), &app.menu);
        return;
    };
    // A socket that cannot be served (another instance, an unsafe directory) leaves the app
    // working without it; the CLI then falls back to its direct read-only mode.
    let _server = socket.and_then(|path| {
        let _context = runtime.enter();
        SocketServer::bind(
            &path,
            SocketSources {
                state: daemon.subscribe_state(),
                events: daemon.subscribe_events(),
                services: Arc::new(SocketServices {
                    app: Arc::clone(app),
                    observer: Arc::clone(observer),
                }),
                annotations: Arc::clone(&app.annotations),
            },
        )
        .ok()
    });
    runtime.block_on(forward(
        daemon,
        observer.as_ref(),
        app,
        preferences,
        visibility,
        shutdown,
    ));
}

async fn forward(
    daemon: Daemon,
    observer: &dyn PortinelObserver,
    app: &Arc<AppState>,
    mut preferences: watch::Receiver<PollingPreferences>,
    mut visibility: watch::Receiver<bool>,
    mut shutdown: oneshot::Receiver<()>,
) {
    let mut snapshots = daemon.subscribe_state();
    let mut events = daemon.subscribe_events();
    let mut annotation_changes = app.annotations.subscribe();
    let mut manifest_poll = tokio::time::interval(Duration::from_secs(2));
    manifest_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    daemon.set_popover_open(*visibility.borrow_and_update());
    let stopped = loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => break true,
            changed = preferences.changed() => {
                if changed.is_err() {
                    break true;
                }
                daemon.set_preferences(preferences.borrow_and_update().clone());
            }
            changed = visibility.changed() => {
                if changed.is_err() {
                    break true;
                }
                daemon.set_popover_open(*visibility.borrow_and_update());
            }
            changed = snapshots.changed() => {
                if changed.is_err() {
                    break false;
                }
                let current = snapshots.borrow_and_update().clone();
                refresh_manifests(app, observer, current).await;
            }
            _ = manifest_poll.tick() => {
                let current = snapshots.borrow().clone();
                refresh_manifests(app, observer, current).await;
            }
            changed = annotation_changes.changed() => {
                if changed.is_err() {
                    break false;
                }
                let current = snapshots.borrow().clone();
                refresh_manifests(app, observer, current).await;
            }
            () = app.refresh.notified() => {
                let current = snapshots.borrow().clone();
                refresh_manifests(app, observer, current).await;
            }
            update = events.recv() => match update {
                Ok(update) => observer.events_received(update.events.iter().map(ListenerEvent::from).collect()),
                Err(broadcast::error::RecvError::Lagged(_)) => {},
                Err(broadcast::error::RecvError::Closed) => break false,
            },
        }
    };
    let _ = daemon.shutdown().await;
    if !stopped {
        publish_failure(observer, &app.menu);
    }
}

async fn refresh_manifests(
    app: &Arc<AppState>,
    observer: &dyn PortinelObserver,
    state: DaemonState,
) {
    let files = Arc::clone(app);
    if let Ok(next) = tokio::task::spawn_blocking(move || {
        let mut next = lock(&files.manifests).refresh(&state);
        files.services.decorate(&mut next);
        annotations::decorate(
            &mut next,
            &files.annotations,
            state.snapshot.as_deref(),
            &mut lock(&files.annotation_secrets),
        );
        next
    })
    .await
    {
        publish(observer, &app.menu, next);
    }
}

fn publish_failure(observer: &dyn PortinelObserver, state: &Mutex<MenuState>) {
    let mut next = lock(state).clone();
    next.scan_failed = true;
    publish(observer, state, next);
}

fn publish(observer: &dyn PortinelObserver, state: &Mutex<MenuState>, next: MenuState) {
    {
        let mut current = lock(state);
        if *current == next {
            return;
        }
        current.clone_from(&next);
    }
    observer.state_changed(next);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest_model::TrustStatus;
    use crate::model::ListenerEventKind;
    use crate::trust_store::test_key;
    use portinel_core::{Category, Listener, ProcessId, Protocol, Snapshot, SnapshotListener};
    use std::sync::mpsc;
    use std::time::Duration;

    const DEADLINE: Duration = Duration::from_secs(6);

    struct RecordingObserver {
        states: mpsc::Sender<MenuState>,
        events: mpsc::Sender<Vec<ListenerEvent>>,
    }

    impl PortinelObserver for RecordingObserver {
        fn state_changed(&self, state: MenuState) {
            let _ = self.states.send(state);
        }

        fn events_received(&self, events: Vec<ListenerEvent>) {
            let _ = self.events.send(events);
        }

        fn running_apps(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn forwards_states_and_events_and_keeps_the_latest_state_available() {
        let (states, received_states) = mpsc::channel();
        let (events, received_events) = mpsc::channel();
        let observer = Arc::new(RecordingObserver { states, events });
        let session = start(
            observer,
            PollingPreferences::default(),
            AppManifests::default(),
            None,
            |handle, _| {
                let mut first = Some(Snapshot {
                    no_project: vec![SnapshotListener {
                        listener: Listener {
                            port: 3000,
                            protocol: Protocol::Tcp,
                            addresses: vec!["127.0.0.1".parse().unwrap()],
                            process: ProcessId { pid: 100, start: 1 },
                        },
                        process: None,
                        category: Category::Development,
                        http: None,
                        container: None,
                    }],
                    ..Snapshot::default()
                });
                Ok(Daemon::start(handle, move || {
                    Ok(first.take().unwrap_or_default())
                }))
            },
        )
        .unwrap();
        session.set_popover_open(true);

        let initial = received_states.recv_timeout(DEADLINE).unwrap();
        let row = initial
            .snapshot
            .as_ref()
            .unwrap()
            .no_project
            .first()
            .unwrap();
        assert_eq!(session.open(&row.id).unwrap(), "http://127.0.0.1:3000/");
        assert!(matches!(
            session.reveal(&row.id),
            Err(ActionError::Unavailable)
        ));
        assert_eq!(initial.snapshot.unwrap().development_count, 1);
        let events = received_events.recv_timeout(DEADLINE).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, ListenerEventKind::Closed);
        assert_eq!(events[0].row.port, 3000);
        assert!(matches!(
            session.open(&events[0].row.id),
            Err(ActionError::Stale)
        ));
        assert_eq!(
            session.current_state().snapshot.unwrap().development_count,
            0
        );

        session.stop();
        session.stop();
        let _ = received_states.recv_timeout(DEADLINE).unwrap();
        assert_eq!(
            received_states.recv_timeout(DEADLINE),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn reports_initialization_failure_without_forwarding_internal_error_text() {
        let (states, received_states) = mpsc::channel();
        let (events, _received_events) = mpsc::channel();
        let observer = Arc::new(RecordingObserver { states, events });
        let session = start(
            observer,
            PollingPreferences::default(),
            AppManifests::default(),
            None,
            |_, _| Err(SourceError::Sockets("fixture error".into())),
        )
        .unwrap();

        let failure = received_states.recv_timeout(DEADLINE).unwrap();
        assert!(failure.scan_failed);
        assert_eq!(failure.snapshot, None);
        assert_eq!(session.current_state(), failure);
    }

    #[test]
    #[cfg(unix)]
    fn socket_lists_services_and_refuses_actions_without_app_trust() {
        use portinel_daemon::socket::protocol::{ErrorReason, ManifestTrust, ServiceList, method};
        use portinel_daemon::socket::{Client, ClientError};
        use serde_json::{Value, json};
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let root = directory.path().canonicalize().unwrap().join("repo");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(
            root.join("portinel.json"),
            json!({"version":1,"project":{"name":"Example"},"services":[
                {"id":"web","name":"Web","kind":"process","port":3000,"start":["example-server"]}
            ]})
            .to_string(),
        )
        .unwrap();
        let snapshot = Snapshot {
            projects: vec![portinel_core::ProjectGroup {
                project: portinel_core::resolve_project(&root).unwrap(),
                listeners: vec![],
            }],
            ..Snapshot::default()
        };
        let socket = directory.path().join("run/portinel.sock");
        let (states, received) = mpsc::channel();
        let (events, _received_events) = mpsc::channel();
        let session = start(
            Arc::new(RecordingObserver { states, events }),
            PollingPreferences::default(),
            AppManifests::new(Some(directory.path().join("Portinel")), test_key()),
            Some(socket.clone()),
            |handle, _| Ok(Daemon::start(handle, move || Ok(snapshot.clone()))),
        )
        .unwrap();
        received.recv_timeout(DEADLINE).unwrap();

        let root = root.to_str().unwrap();
        let mut client = Client::connect(&socket).unwrap();
        let list: ServiceList = client
            .call(method::SERVICE_LIST, Some(json!({ "root": root })))
            .unwrap();
        assert_eq!(list.name, "Example");
        assert_eq!(list.trust, ManifestTrust::Untrusted);
        assert_eq!(list.services[0].id, "web");
        let mut reason =
            |method: &str, params: Value| match client.call::<Value>(method, Some(params)) {
                Err(ClientError::Rpc(error)) => error.portinel_reason(),
                other => panic!("unexpected result {other:?}"),
            };
        for action in [
            method::SERVICE_START,
            method::SERVICE_STOP,
            method::SERVICE_RESTART,
        ] {
            assert_eq!(
                reason(action, json!({ "root": root, "id": "web" })),
                Some(ErrorReason::Untrusted)
            );
        }
        assert_eq!(
            reason(
                method::SERVICE_START,
                json!({ "root": "/not/a/project", "id": "web" })
            ),
            Some(ErrorReason::NotFound)
        );
        assert_eq!(
            reason(
                method::SERVICE_LOGS,
                json!({ "root": root, "id": "web", "lines": 10 })
            ),
            Some(ErrorReason::LogsUnavailable)
        );

        approval_alone_does_not_allow_external_control(&session, &mut client, root);

        session.stop();
        let deadline = std::time::Instant::now() + DEADLINE;
        while socket.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!socket.exists());
    }

    /// Approval alone does not let the CLI or agents act; the user's separate choice does.
    fn approval_alone_does_not_allow_external_control(
        session: &PortinelSession,
        client: &mut portinel_daemon::socket::Client,
        root: &str,
    ) {
        use portinel_daemon::socket::ClientError;
        use portinel_daemon::socket::protocol::{ErrorReason, ServiceList, method};
        use serde_json::{Value, json};

        let mut reason = |method: &str| match client
            .call::<Value>(method, Some(json!({ "root": root, "id": "web" })))
        {
            Err(ClientError::Rpc(error)) => error.portinel_reason(),
            other => panic!("unexpected result {other:?}"),
        };
        let state = || {
            session
                .current_state()
                .snapshot
                .and_then(|snapshot| snapshot.projects.into_iter().next())
                .and_then(|project| project.manifest)
        };
        let wait = |expected: (TrustStatus, bool)| {
            let deadline = std::time::Instant::now() + DEADLINE;
            while state().map(|manifest| (manifest.status, manifest.external_control))
                != Some(expected)
            {
                assert!(
                    std::time::Instant::now() < deadline,
                    "state never became {expected:?}"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let revision = state().unwrap().revision.unwrap();
        session.approve_manifest(root, &revision).unwrap();
        wait((TrustStatus::Trusted, false));
        assert_eq!(reason(method::SERVICE_START), Some(ErrorReason::NotAllowed));
        session.set_external_control(root, &revision, true).unwrap();
        wait((TrustStatus::Trusted, true));
        // Allowed now: the request reaches execution, where the fixture program is missing.
        assert_eq!(reason(method::SERVICE_START), Some(ErrorReason::Failed));
        let list: ServiceList = client
            .call(method::SERVICE_LIST, Some(json!({ "root": root })))
            .unwrap();
        assert!(list.external_control);
    }

    #[test]
    fn reloads_manifest_when_the_daemon_snapshot_is_unchanged() {
        use std::fs;

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let manifest = root.join("portinel.json");
        fs::write(
            &manifest,
            r#"{"version":1,"project":{"name":"Before"},"services":[]}"#,
        )
        .unwrap();
        let snapshot = Snapshot {
            projects: vec![portinel_core::ProjectGroup {
                project: portinel_core::resolve_project(&root).unwrap(),
                listeners: vec![],
            }],
            ..Snapshot::default()
        };
        let (states, received) = mpsc::channel();
        let (events, _received_events) = mpsc::channel();
        let observer = Arc::new(RecordingObserver { states, events });
        let session = start(
            observer,
            PollingPreferences::default(),
            AppManifests::default(),
            None,
            |handle, _| Ok(Daemon::start(handle, move || Ok(snapshot.clone()))),
        )
        .unwrap();
        let before = received.recv_timeout(DEADLINE).unwrap();
        assert_eq!(before.snapshot.unwrap().projects[0].name, "Before");
        let edited = root.join("portinel.json.next");
        fs::write(
            &edited,
            r#"{"version":1,"project":{"name":"After"},"services":[]}"#,
        )
        .unwrap();
        fs::rename(edited, manifest).unwrap();
        let after = received.recv_timeout(DEADLINE).unwrap();
        assert_eq!(after.snapshot.unwrap().projects[0].name, "After");
        session.stop();
    }
}
