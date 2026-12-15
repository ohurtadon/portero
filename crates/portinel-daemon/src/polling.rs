use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use portinel_core::{
    HttpProbe, LoopbackHttpProbe, PortSource, Snapshot, SnapshotOptions, SourceError,
    SystemPortSource, snapshot_from_scan,
};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, watch};
use tokio::task::{self, JoinError, JoinHandle};
use tokio::time::{Instant, sleep_until};

use crate::events::{SnapshotUpdate, diff_snapshots};

const POPOVER_OPEN: Duration = Duration::from_secs(2);
const POPOVER_CLOSED: Duration = Duration::from_secs(5);
const UPDATE_CAPACITY: usize = 32;

/// Live preferences for system scans and their cadence.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PollingPreferences {
    /// Whether to probe eligible development ports on loopback.
    pub probe_http: bool,
    /// Ports to omit from snapshots and probing.
    pub ignored_ports: Vec<u16>,
    /// Process names to omit from snapshots and probing.
    pub ignored_processes: Vec<String>,
    /// Fixed seconds between scans. `None` uses the adaptive popover cadence.
    pub interval_seconds: Option<NonZeroU32>,
}

impl PollingPreferences {
    fn same_filters(&self, other: &Self) -> bool {
        self.ignored_ports == other.ignored_ports
            && self.ignored_processes == other.ignored_processes
    }

    fn same_scan(&self, other: &Self) -> bool {
        self.probe_http == other.probe_http && self.same_filters(other)
    }
}

#[derive(Default)]
struct PollingSettings {
    open: bool,
    preferences: PollingPreferences,
}

/// Latest successful snapshot and the last scan error, if polling is currently failing.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DaemonState {
    /// Most recent successful scan, absent until the daemon has one.
    pub snapshot: Option<Arc<Snapshot>>,
    /// Latest scan error. A successful scan clears this value.
    pub scan_error: Option<Arc<SourceError>>,
}

/// Handle to live port polling on a caller-provided Tokio runtime.
///
/// Dropping the handle stops future scans. Use [`Self::shutdown`] to also wait for a scan
/// that is already running.
#[must_use]
pub struct Daemon {
    settings: watch::Sender<PollingSettings>,
    state: watch::Receiver<DaemonState>,
    updates: broadcast::Receiver<Arc<SnapshotUpdate>>,
    polling: JoinHandle<Result<(), JoinError>>,
}

impl Daemon {
    /// Starts polling the local system. Enable HTTP probing to enrich eligible development ports.
    ///
    /// The runtime must have time and I/O drivers enabled.
    ///
    /// # Errors
    /// Returns an error if the system port source cannot be initialized.
    pub fn start_system(
        runtime: &Handle,
        preferences: PollingPreferences,
    ) -> Result<Self, SourceError> {
        let mut source = SystemPortSource::new()?;
        let probe = LoopbackHttpProbe::default();
        Ok(Self::start_with_preferences(
            runtime,
            preferences,
            move |preferences| {
                let scan = source.scan()?;
                #[cfg(unix)]
                let bindings = Handle::current().block_on(crate::docker::bindings_for_scan(&scan));
                #[cfg(not(unix))]
                let bindings = [];
                Ok(snapshot_from_scan(
                    &scan,
                    SnapshotOptions {
                        http_probe: preferences.probe_http.then_some(&probe as &dyn HttpProbe),
                        ignored_ports: &preferences.ignored_ports,
                        ignored_processes: &preferences.ignored_processes,
                        ..SnapshotOptions::default()
                    },
                    &bindings,
                ))
            },
        ))
    }

    /// Starts polling with a snapshot function. The first scan starts immediately.
    ///
    /// The runtime must have a time driver enabled. The snapshot function runs on a blocking
    /// worker, and the daemon waits for each scan before scheduling another one.
    pub fn start<F>(runtime: &Handle, mut scan: F) -> Self
    where
        F: FnMut() -> Result<Snapshot, SourceError> + Send + 'static,
    {
        Self::start_with_preferences(runtime, PollingPreferences::default(), move |_| scan())
    }

    pub(crate) fn start_with_preferences<F>(
        runtime: &Handle,
        preferences: PollingPreferences,
        scan: F,
    ) -> Self
    where
        F: FnMut(&PollingPreferences) -> Result<Snapshot, SourceError> + Send + 'static,
    {
        let (settings, configuration) = watch::channel(PollingSettings {
            open: false,
            preferences,
        });
        let (publish_state, state) = watch::channel(DaemonState::default());
        let (publish_updates, updates) = broadcast::channel(UPDATE_CAPACITY);
        let polling = runtime.spawn(poll(scan, configuration, publish_state, publish_updates));
        Self {
            settings,
            state,
            updates,
            polling,
        }
    }

    /// Updates popover visibility for adaptive polling.
    pub fn set_popover_open(&self, open: bool) {
        self.settings.send_if_modified(|settings| {
            let changed = settings.open != open;
            settings.open = open;
            changed
        });
    }

    /// Applies new preferences without restarting the daemon.
    pub fn set_preferences(&self, preferences: PollingPreferences) {
        self.settings.send_if_modified(|settings| {
            let changed = settings.preferences != preferences;
            settings.preferences = preferences;
            changed
        });
    }

    /// Subscribes to the latest snapshot and scan error. Read the current value before waiting.
    #[must_use]
    pub fn subscribe_state(&self) -> watch::Receiver<DaemonState> {
        self.state.clone()
    }

    /// Subscribes to future event batches. The initial successful scan establishes the baseline.
    ///
    /// A receiver that falls behind can recover the current snapshot via [`Self::subscribe_state`].
    #[must_use]
    pub fn subscribe_events(&self) -> broadcast::Receiver<Arc<SnapshotUpdate>> {
        self.updates.resubscribe()
    }

    /// Stops polling and waits for any scan already running to finish.
    ///
    /// # Errors
    /// Returns a join error if the runtime cancels a task or the snapshot function panics.
    pub async fn shutdown(self) -> Result<(), JoinError> {
        drop(self.settings);
        self.polling.await?
    }
}

async fn poll<F>(
    mut scan: F,
    mut settings: watch::Receiver<PollingSettings>,
    state: watch::Sender<DaemonState>,
    updates: broadcast::Sender<Arc<SnapshotUpdate>>,
) -> Result<(), JoinError>
where
    F: FnMut(&PollingPreferences) -> Result<Snapshot, SourceError> + Send + 'static,
{
    let mut last_success = None::<PollingPreferences>;
    while settings.has_changed().is_ok() {
        let preferences = settings.borrow_and_update().preferences.clone();
        let (next_scan, result, preferences) = task::spawn_blocking(move || {
            let result = scan(&preferences);
            (scan, result, preferences)
        })
        .await?;
        scan = next_scan;
        if settings.has_changed().is_err() {
            break;
        }
        if !preferences.same_scan(&settings.borrow().preferences) {
            continue;
        }
        let finished = Instant::now();
        let comparable = last_success
            .as_ref()
            .is_some_and(|previous| previous.same_filters(&preferences));
        let succeeded = result.is_ok();
        publish(result, comparable, &state, &updates);
        if !wait_for_next_scan(finished, &mut settings, &preferences).await {
            break;
        }
        if succeeded {
            last_success = Some(preferences);
        }
    }
    Ok(())
}

async fn wait_for_next_scan(
    finished: Instant,
    settings: &mut watch::Receiver<PollingSettings>,
    last_scan: &PollingPreferences,
) -> bool {
    loop {
        let interval = {
            let config = settings.borrow_and_update();
            if !last_scan.same_scan(&config.preferences) {
                return true;
            }
            config.preferences.interval_seconds.map_or_else(
                || {
                    if config.open {
                        POPOVER_OPEN
                    } else {
                        POPOVER_CLOSED
                    }
                },
                |seconds| Duration::from_secs(u64::from(seconds.get())),
            )
        };
        tokio::select! {
            biased;
            changed = settings.changed() => {
                if changed.is_err() {
                    return false;
                }
            }
            () = sleep_until(finished + interval) => return true,
        }
    }
}

fn publish(
    result: Result<Snapshot, SourceError>,
    comparable: bool,
    state: &watch::Sender<DaemonState>,
    updates: &broadcast::Sender<Arc<SnapshotUpdate>>,
) {
    let previous = state.borrow().clone();
    match result {
        Ok(current) if previous.snapshot.as_deref() != Some(&current) => {
            let events = if comparable {
                previous
                    .snapshot
                    .as_ref()
                    .map_or_else(Vec::new, |before| diff_snapshots(before, &current))
            } else {
                Vec::new()
            };
            let current = Arc::new(current);
            state.send_replace(DaemonState {
                snapshot: Some(Arc::clone(&current)),
                scan_error: None,
            });
            if !events.is_empty() {
                let _ = updates.send(Arc::new(SnapshotUpdate {
                    snapshot: current,
                    events,
                }));
            }
        }
        Ok(_) if previous.scan_error.is_some() => {
            state.send_replace(DaemonState {
                scan_error: None,
                ..previous
            });
        }
        Err(error) if previous.scan_error.as_deref() != Some(&error) => {
            state.send_replace(DaemonState {
                scan_error: Some(Arc::new(error)),
                ..previous
            });
        }
        _ => {}
    }
}
