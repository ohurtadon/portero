use std::future::{Future, poll_fn};
use std::num::NonZeroU32;
use std::sync::{Arc, mpsc};
use std::task::Poll;
use std::time::Duration;

use portinel_core::{
    Category, HttpProbeResult, Listener, ProcessId, Protocol, Snapshot, SnapshotListener,
    SourceError,
};
use tokio::runtime::Handle;
use tokio::sync::{broadcast::error::TryRecvError, oneshot, watch};
use tokio::time::{Instant, advance, timeout};

use crate::{Daemon, DaemonState, Event, PollingPreferences, diff_snapshots};

fn listener(port: u16, pid: u32, start: u64) -> SnapshotListener {
    SnapshotListener {
        listener: Listener {
            port,
            protocol: Protocol::Tcp,
            addresses: vec!["127.0.0.1".parse().unwrap()],
            process: ProcessId { pid, start },
        },
        process: None,
        category: Category::Development,
        http: None,
        container: None,
    }
}

fn snapshot(entries: Vec<SnapshotListener>) -> Snapshot {
    Snapshot {
        no_project: entries,
        ..Snapshot::default()
    }
}

#[test]
fn pid_reuse_closes_the_old_listener_then_opens_the_replacement() {
    let old = listener(3000, 10, 1);
    let replacement = listener(3000, 10, 2);
    assert_eq!(
        diff_snapshots(
            &snapshot(vec![old.clone()]),
            &snapshot(vec![replacement.clone()])
        ),
        [
            Event::PortClosed(Box::new(old)),
            Event::PortOpened(Box::new(replacement))
        ]
    );
}

#[test]
fn reports_closures_openings_and_metadata_changes_in_order() {
    let closed = listener(2000, 20, 1);
    let prior = listener(3000, 30, 1);
    let opened = listener(4000, 40, 1);
    let mut changed = prior.clone();
    changed.http = Some(HttpProbeResult {
        status: 200,
        title: Some("my-app".into()),
        favicon_url: None,
    });
    assert_eq!(
        diff_snapshots(
            &snapshot(vec![closed.clone(), prior.clone()]),
            &snapshot(vec![changed.clone(), opened.clone()]),
        ),
        [
            Event::PortClosed(Box::new(closed)),
            Event::PortOpened(Box::new(opened)),
            Event::StatusChanged {
                previous: Box::new(prior),
                current: Box::new(changed)
            },
        ]
    );
}

#[test]
fn changing_groups_and_addresses_keeps_the_listener_identity() {
    let old = listener(3000, 20, 1);
    let mut new = old.clone();
    new.category = Category::System;
    new.listener.addresses.push("::1".parse().unwrap());
    let current = Snapshot {
        system: vec![new.clone()],
        ..Snapshot::default()
    };
    assert_eq!(
        diff_snapshots(&snapshot(vec![old.clone()]), &current),
        [Event::StatusChanged {
            previous: Box::new(old),
            current: Box::new(new)
        }]
    );
}

#[test]
fn list_order_does_not_change_listener_identity() {
    let a = listener(3000, 1, 1);
    let b = listener(3001, 2, 1);
    assert_eq!(
        diff_snapshots(&snapshot(vec![a.clone(), b.clone()]), &snapshot(vec![b, a])),
        Vec::<Event>::new()
    );
}

async fn wait_for_state(
    state: &mut watch::Receiver<DaemonState>,
    predicate: impl FnMut(&DaemonState) -> bool,
) -> DaemonState {
    timeout(Duration::from_secs(12), state.wait_for(predicate))
        .await
        .expect("state update deadline")
        .unwrap()
        .clone()
}

async fn wait_for_port(state: &mut watch::Receiver<DaemonState>, port: u16) {
    wait_for_state(state, |state| {
        state.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot
                .no_project
                .first()
                .is_some_and(|entry| entry.listener.port == port)
        })
    })
    .await;
}

fn counting_daemon() -> Daemon {
    let mut port = 2999;
    Daemon::start(&Handle::current(), move || {
        port += 1;
        Ok(snapshot(vec![listener(port, 1, 1)]))
    })
}

#[tokio::test(start_paused = true)]
async fn polls_at_the_requested_cadence_when_open_and_closed() {
    let started = Instant::now();
    let daemon = counting_daemon();
    let mut state = daemon.subscribe_state();
    wait_for_port(&mut state, 3000).await;
    assert_eq!(started.elapsed(), Duration::ZERO);
    wait_for_port(&mut state, 3001).await;
    assert_eq!(started.elapsed(), Duration::from_secs(5));

    daemon.set_popover_open(true);
    wait_for_port(&mut state, 3002).await;
    assert_eq!(started.elapsed(), Duration::from_secs(7));

    advance(Duration::from_secs(1)).await;
    daemon.set_popover_open(false);
    wait_for_port(&mut state, 3003).await;
    assert_eq!(started.elapsed(), Duration::from_secs(12));
    daemon.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn opening_the_popover_refreshes_immediately_if_the_shorter_delay_elapsed() {
    let started = Instant::now();
    let daemon = counting_daemon();
    let mut state = daemon.subscribe_state();
    wait_for_port(&mut state, 3000).await;
    advance(Duration::from_secs(3)).await;
    daemon.set_popover_open(true);
    wait_for_port(&mut state, 3001).await;
    assert_eq!(started.elapsed(), Duration::from_secs(3));
    daemon.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_fixed_interval_applies_live_and_ignores_popover_visibility() {
    let started = Instant::now();
    let daemon = counting_daemon();
    let mut state = daemon.subscribe_state();
    wait_for_port(&mut state, 3000).await;
    daemon.set_preferences(PollingPreferences {
        interval_seconds: NonZeroU32::new(8),
        ..PollingPreferences::default()
    });
    daemon.set_popover_open(true);
    wait_for_port(&mut state, 3001).await;
    assert_eq!(started.elapsed(), Duration::from_secs(8));

    daemon.set_popover_open(false);
    wait_for_port(&mut state, 3002).await;
    assert_eq!(started.elapsed(), Duration::from_secs(16));
    daemon.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn changed_filters_refresh_immediately_without_reporting_listener_changes() {
    let started = Instant::now();
    let daemon = Daemon::start_with_preferences(
        &Handle::current(),
        PollingPreferences::default(),
        |preferences| {
            let listeners = if preferences.ignored_ports.contains(&3000) {
                vec![]
            } else {
                vec![listener(3000, 1, 1)]
            };
            Ok(snapshot(listeners))
        },
    );
    let mut state = daemon.subscribe_state();
    let mut events = daemon.subscribe_events();
    wait_for_port(&mut state, 3000).await;

    daemon.set_preferences(PollingPreferences {
        ignored_ports: vec![3000],
        ..PollingPreferences::default()
    });
    wait_for_state(&mut state, |state| {
        state
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.no_project.is_empty())
    })
    .await;
    assert_eq!(events.try_recv(), Err(TryRecvError::Empty));

    daemon.set_preferences(PollingPreferences::default());
    wait_for_port(&mut state, 3000).await;
    assert_eq!(events.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(started.elapsed(), Duration::ZERO);
    daemon.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn first_and_unchanged_scans_emit_no_events() {
    let baseline = snapshot(vec![listener(3000, 1, 1)]);
    let added = listener(3001, 2, 1);
    let with_added = snapshot(vec![listener(3000, 1, 1), added.clone()]);
    let mut scans = [baseline.clone(), baseline, with_added.clone()].into_iter();
    let started = Instant::now();
    let daemon = Daemon::start(&Handle::current(), move || Ok(scans.next().unwrap()));
    let mut state = daemon.subscribe_state();
    let mut events = daemon.subscribe_events();

    wait_for_port(&mut state, 3000).await;
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    let update = timeout(Duration::from_secs(12), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(started.elapsed(), Duration::from_secs(10));
    assert_eq!(*update.snapshot, with_added);
    assert_eq!(update.events, [Event::PortOpened(Box::new(added))]);
    daemon.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_scan_failure_retains_the_baseline_and_recovery_diffs_from_it() {
    let old = listener(3000, 1, 1);
    let baseline = snapshot(vec![old.clone()]);
    let mut scans = [
        Ok(baseline.clone()),
        Err(SourceError::Sockets("temporarily unavailable".into())),
        Err(SourceError::Sockets("temporarily unavailable".into())),
        Ok(baseline),
        Ok(Snapshot::default()),
    ]
    .into_iter();
    let started = Instant::now();
    let daemon = Daemon::start(&Handle::current(), move || scans.next().unwrap());
    let mut state = daemon.subscribe_state();
    let mut events = daemon.subscribe_events();

    let first = wait_for_state(&mut state, |state| state.snapshot.is_some())
        .await
        .snapshot
        .unwrap();
    let failed = wait_for_state(&mut state, |state| state.scan_error.is_some()).await;
    assert_eq!(started.elapsed(), Duration::from_secs(5));
    assert!(Arc::ptr_eq(&first, &failed.snapshot.unwrap()));
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    let recovered = wait_for_state(&mut state, |state| state.scan_error.is_none()).await;
    assert_eq!(started.elapsed(), Duration::from_secs(15));
    assert!(Arc::ptr_eq(&first, &recovered.snapshot.unwrap()));
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));

    let update = timeout(Duration::from_secs(7), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(started.elapsed(), Duration::from_secs(20));
    assert_eq!(*update.snapshot, Snapshot::default());
    assert_eq!(update.events, [Event::PortClosed(Box::new(old))]);
    daemon.shutdown().await.unwrap();
}

#[tokio::test]
async fn shutdown_waits_for_the_in_flight_blocking_scan() {
    let (entered, started) = oneshot::channel();
    let (release, wait) = mpsc::channel();
    let mut entered = Some(entered);
    let daemon = Daemon::start(&Handle::current(), move || {
        entered.take().expect("only one scan").send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(3))
            .expect("test releases the blocking worker");
        Ok(Snapshot::default())
    });
    let mut state = daemon.subscribe_state();
    timeout(Duration::from_secs(3), started)
        .await
        .unwrap()
        .unwrap();
    daemon.set_popover_open(true);
    let mut stopped = std::pin::pin!(daemon.shutdown());
    poll_fn(|context| {
        assert!(stopped.as_mut().poll(context).is_pending());
        Poll::Ready(())
    })
    .await;
    release.send(()).unwrap();
    stopped.await.unwrap();
    assert!(state.changed().await.is_err());
}
