//! UniFFI interface for the local daemon, listener actions and preferences.

mod annotations;
mod favorites;
mod manifest_model;
mod manifests;
mod model;
mod service_control;
mod service_logs;
mod service_runner;
mod session;
mod socket_services;
mod trust_store;

pub use favorites::{FavoritePort, FavoriteStore, favorite_scope_no_project};
pub use manifest_model::{
    ExecutionSummary, ManifestEndpoint, ManifestLocation, ManifestPanel, ManifestReview,
    ManifestService, ManifestView, PanelBlock, PanelCell, PanelTone, TrustStatus,
};
pub use manifests::ManifestActionError;
pub use service_control::{ServiceAction, ServiceError, ServiceState};
pub use service_logs::run_service_log_worker;

pub use model::{
    ListenerEvent, ListenerEventKind, MenuAnnotation, MenuContainer, MenuDockerGroup,
    MenuDockerRuntime, MenuGroup, MenuProcessId, MenuSnapshot, MenuState, PortRow,
};
pub use session::{
    ActionError, MenuPreferences, PortinelObserver, PortinelSession, StartError, start_daemon,
};

uniffi::setup_scaffolding!();
