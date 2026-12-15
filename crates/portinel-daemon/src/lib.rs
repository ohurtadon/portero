//! Live state: the polling loop, events, annotations, trust, launched services and the Unix socket.

mod annotations;
#[cfg(unix)]
mod docker;
mod events;
mod polling;
#[cfg(unix)]
pub mod socket;
mod stop;
#[cfg(test)]
mod tests;

pub use annotations::{
    AnnotateError, Annotation, AnnotationBlock, AnnotationRequest, AnnotationStore,
    MAX_ANNOTATION_BYTES, MAX_ORIGIN_CHARS, MAX_PER_PROCESS, MAX_TTL_SECONDS, Tone,
};
pub use events::{Event, SnapshotUpdate, diff_snapshots};
pub use polling::{Daemon, DaemonState, PollingPreferences};
pub use stop::{StopError, stop_listener};
