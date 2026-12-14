//! Port, process and project detection: the model, detection, enrichment and classification.

mod classification;
mod docker;
mod http_probe;
mod masking;
mod model;
mod project;
mod snapshot;
mod source;
#[cfg(test)]
mod test_support;

pub use classification::classify_process;
pub use docker::{DockerBinding, DockerContainer, DockerRuntime, docker_runtime};
pub use http_probe::{HttpProbe, HttpProbeResult, LoopbackHttpProbe};
pub use model::{Category, CommandLine, Listener, ProcessId, ProcessInfo, Project, Protocol};
pub use project::resolve_project;
pub use snapshot::{
    ProjectGroup, Snapshot, SnapshotListener, SnapshotOptions, SnapshotProcess, snapshot,
    snapshot_from_scan,
};
pub use source::{FixturePortSource, PortSource, Scan, SourceError, SystemPortSource};
