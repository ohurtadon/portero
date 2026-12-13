//! Port, process and project detection: the model, detection, enrichment and classification.

mod model;
mod source;

pub use model::{Category, CommandLine, Listener, ProcessId, ProcessInfo, Project, Protocol};
pub use source::{FixturePortSource, PortSource, Scan, SourceError, SystemPortSource};
