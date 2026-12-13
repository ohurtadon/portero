use std::sync::Arc;
use std::time::Duration;

use portero_core::{
    HttpProbe, LoopbackHttpProbe, Snapshot, SnapshotOptions, SourceError, SystemPortSource,
    snapshot,
};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, watch};
use tokio::task::{self, JoinError, JoinHandle};
use tokio::time::{Instant, sleep_until};

use crate::events::{SnapshotUpdate, diff_snapshots};

const POPOVER_OPEN: Duration = Duration::from_secs(2);
const POPOVER_CLOSED: Duration = Duration::from_secs(5);
const UPDATE_CAPACITY: usize = 32;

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
    popover: watch::Sender<bool>,
    state: watch::Receiver<DaemonState>,
    updates: broadcast::Receiver<Arc<SnapshotUpdate>>,
    polling: JoinHandle<Result<(), JoinError>>,
}

impl Daemon {
    /// Starts polling the local system. Enable HTTP probing to enrich eligible development ports.
    ///
    /// The runtime must have a time driver enabled.
    ///
    /// # Errors
    /// Returns an error if the system port source cannot be initialized.
    pub fn start_system(runtime: &Handle, probe_http: bool) -> Result<Self, SourceError> {
        let mut source = SystemPortSource::new()?;
        let probe = probe_http.then(LoopbackHttpProbe::default);
        Ok(Self::start(runtime, move || {
            snapshot(
                &mut source,
                SnapshotOptions {
                    http_probe: probe.as_ref().map(|probe| probe as &dyn HttpProbe),
                    ..SnapshotOptions::default()
                },
            )
        }))
    }

    /// Starts polling with a snapshot function. The first scan starts immediately.
    ///
    /// The runtime must have a time driver enabled. The snapshot function runs on a blocking
    /// worker, and the daemon waits for each scan before scheduling another one.
    pub fn start<F>(runtime: &Handle, scan: F) -> Self
    where
        F: FnMut() -> Result<Snapshot, SourceError> + Send + 'static,
    {
        let (popover, visibility) = watch::channel(false);
        let (publish_state, state) = watch::channel(DaemonState::default());
        let (publish_updates, updates) = broadcast::channel(UPDATE_CAPACITY);
        let polling = runtime.spawn(poll(scan, visibility, publish_state, publish_updates));
        Self {
            popover,
            state,
            updates,
            polling,
        }
    }

    /// Chooses the two-second open or five-second closed polling interval.
    pub fn set_popover_open(&self, open: bool) {
        self.popover.send_if_modified(|visible| {
            let changed = *visible != open;
            *visible = open;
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
        drop(self.popover);
        self.polling.await?
    }
}

async fn poll<F>(
    mut scan: F,
    mut visibility: watch::Receiver<bool>,
    state: watch::Sender<DaemonState>,
    updates: broadcast::Sender<Arc<SnapshotUpdate>>,
) -> Result<(), JoinError>
where
    F: FnMut() -> Result<Snapshot, SourceError> + Send + 'static,
{
    while visibility.has_changed().is_ok() {
        let (next_scan, result) = task::spawn_blocking(move || {
            let result = scan();
            (scan, result)
        })
        .await?;
        scan = next_scan;
        if visibility.has_changed().is_err() {
            break;
        }
        let finished = Instant::now();
        publish(result, &state, &updates);
        if !wait_for_next_scan(finished, &mut visibility).await {
            break;
        }
    }
    Ok(())
}

async fn wait_for_next_scan(finished: Instant, visibility: &mut watch::Receiver<bool>) -> bool {
    loop {
        let interval = if *visibility.borrow_and_update() {
            POPOVER_OPEN
        } else {
            POPOVER_CLOSED
        };
        tokio::select! {
            biased;
            changed = visibility.changed() => {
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
    state: &watch::Sender<DaemonState>,
    updates: &broadcast::Sender<Arc<SnapshotUpdate>>,
) {
    let previous = state.borrow().clone();
    match result {
        Ok(current) if previous.snapshot.as_deref() != Some(&current) => {
            let events = previous
                .snapshot
                .as_ref()
                .map_or_else(Vec::new, |before| diff_snapshots(before, &current));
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
