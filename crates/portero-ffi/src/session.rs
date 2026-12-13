use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use portero_core::SourceError;
use portero_daemon::Daemon;
use tokio::runtime::{Builder, Handle};
use tokio::sync::{broadcast, oneshot, watch};

use crate::model::{ListenerEvent, MenuState};

/// Receives live updates on the daemon thread. Return promptly and dispatch UI work to the UI thread.
#[uniffi::export(with_foreign)]
pub trait PorteroObserver: Send + Sync {
    /// Delivers the latest read-only menu state, including changes to scan availability.
    fn state_changed(&self, state: MenuState);

    /// Delivers listener events in daemon order. Read the current state to recover from a missed batch.
    fn events_received(&self, events: Vec<ListenerEvent>);
}

/// Failure to create the daemon thread.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum StartError {
    /// The operating system could not start a background worker.
    #[error("could not start the Portero worker")]
    WorkerUnavailable,
}

/// One local daemon session, owned by the app.
#[derive(uniffi::Object)]
pub struct PorteroSession {
    state: Arc<Mutex<MenuState>>,
    visible: watch::Sender<bool>,
    stop: Mutex<Option<oneshot::Sender<()>>>,
}

/// Starts the read-only daemon with HTTP probes on the local loopback address.
///
/// # Errors
/// Returns an error if the background thread cannot be started. Runtime and scan failures
/// are reported through the observer's state callback.
#[uniffi::export]
pub fn start_daemon(observer: Arc<dyn PorteroObserver>) -> Result<Arc<PorteroSession>, StartError> {
    start(observer, |handle| Daemon::start_system(handle, true))
}

fn start(
    observer: Arc<dyn PorteroObserver>,
    init: impl FnOnce(&Handle) -> Result<Daemon, SourceError> + Send + 'static,
) -> Result<Arc<PorteroSession>, StartError> {
    let state = Arc::new(Mutex::new(MenuState::default()));
    let (visible, visibility) = watch::channel(false);
    let (stop, shutdown) = oneshot::channel();
    let worker_state = Arc::clone(&state);
    thread::Builder::new()
        .name("portero-daemon".into())
        .spawn(move || worker(observer.as_ref(), &worker_state, visibility, shutdown, init))
        .map_err(|_| StartError::WorkerUnavailable)?;
    Ok(Arc::new(PorteroSession {
        state,
        visible,
        stop: Mutex::new(Some(stop)),
    }))
}

#[uniffi::export]
impl PorteroSession {
    /// Returns the newest read-only state published by this session.
    pub fn current_state(&self) -> MenuState {
        lock(&self.state).clone()
    }

    /// Tells the daemon whether the popover is visible so it can choose its polling rate.
    pub fn set_popover_open(&self, open: bool) {
        self.visible.send_if_modified(|previous| {
            let changed = *previous != open;
            *previous = open;
            changed
        });
    }

    /// Requests shutdown. An in-progress scan finishes in the background.
    pub fn stop(&self) {
        if let Some(stop) = lock(&self.stop).take() {
            let _ = stop.send(());
        }
    }
}

impl Drop for PorteroSession {
    fn drop(&mut self) {
        self.stop();
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

fn worker(
    observer: &dyn PorteroObserver,
    state: &Mutex<MenuState>,
    visibility: watch::Receiver<bool>,
    shutdown: oneshot::Receiver<()>,
    init: impl FnOnce(&Handle) -> Result<Daemon, SourceError>,
) {
    let Ok(runtime) = Builder::new_current_thread().enable_time().build() else {
        publish_failure(observer, state);
        return;
    };
    let Ok(daemon) = init(runtime.handle()) else {
        publish_failure(observer, state);
        return;
    };
    runtime.block_on(forward(daemon, observer, state, visibility, shutdown));
}

async fn forward(
    daemon: Daemon,
    observer: &dyn PorteroObserver,
    state: &Mutex<MenuState>,
    mut visibility: watch::Receiver<bool>,
    mut shutdown: oneshot::Receiver<()>,
) {
    let mut snapshots = daemon.subscribe_state();
    let mut events = daemon.subscribe_events();
    daemon.set_popover_open(*visibility.borrow_and_update());
    let stopped = loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => break true,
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
                let next = MenuState::from(&*snapshots.borrow_and_update());
                publish(observer, state, next);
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
        publish_failure(observer, state);
    }
}

fn publish_failure(observer: &dyn PorteroObserver, state: &Mutex<MenuState>) {
    let mut next = lock(state).clone();
    next.scan_failed = true;
    publish(observer, state, next);
}

fn publish(observer: &dyn PorteroObserver, state: &Mutex<MenuState>, next: MenuState) {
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
    use crate::model::ListenerEventKind;
    use portero_core::{Category, Listener, ProcessId, Protocol, Snapshot, SnapshotListener};
    use std::sync::mpsc;
    use std::time::Duration;

    const DEADLINE: Duration = Duration::from_secs(6);

    struct RecordingObserver {
        states: mpsc::Sender<MenuState>,
        events: mpsc::Sender<Vec<ListenerEvent>>,
    }

    impl PorteroObserver for RecordingObserver {
        fn state_changed(&self, state: MenuState) {
            let _ = self.states.send(state);
        }

        fn events_received(&self, events: Vec<ListenerEvent>) {
            let _ = self.events.send(events);
        }
    }

    #[test]
    fn forwards_states_and_events_and_keeps_the_latest_state_available() {
        let (states, received_states) = mpsc::channel();
        let (events, received_events) = mpsc::channel();
        let observer = Arc::new(RecordingObserver { states, events });
        let session = start(observer, |handle| {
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
                }],
                ..Snapshot::default()
            });
            Ok(Daemon::start(handle, move || {
                Ok(first.take().unwrap_or_default())
            }))
        })
        .unwrap();
        session.set_popover_open(true);

        let initial = received_states.recv_timeout(DEADLINE).unwrap();
        assert_eq!(initial.snapshot.unwrap().development_count, 1);
        let events = received_events.recv_timeout(DEADLINE).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, ListenerEventKind::Closed);
        assert_eq!(events[0].row.port, 3000);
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
        let session = start(observer, |_| {
            Err(SourceError::Sockets("fixture error".into()))
        })
        .unwrap();

        let failure = received_states.recv_timeout(DEADLINE).unwrap();
        assert!(failure.scan_failed);
        assert_eq!(failure.snapshot, None);
        assert_eq!(session.current_state(), failure);
    }
}
