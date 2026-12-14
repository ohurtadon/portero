//! Live state: the polling loop, events, annotations, trust, launched services and the Unix socket.

#[cfg(unix)]
mod docker;
mod events;
mod polling;
#[cfg(unix)]
pub mod socket;
mod stop;
#[cfg(test)]
mod tests;

pub use events::{Event, SnapshotUpdate, diff_snapshots};
pub use polling::{Daemon, DaemonState, PollingPreferences};
pub use stop::{StopError, stop_listener};
