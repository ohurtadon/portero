//! UniFFI interface for the local daemon, listener actions and preferences.

mod manifest_model;
mod manifests;
mod model;
mod session;
mod trust_store;

pub use manifest_model::{
    ExecutionSummary, ManifestEndpoint, ManifestLocation, ManifestPanel, ManifestReview,
    ManifestService, ManifestView, PanelBlock, PanelCell, PanelTone, TrustStatus,
};
pub use manifests::ManifestActionError;

pub use model::{
    ListenerEvent, ListenerEventKind, MenuContainer, MenuDockerGroup, MenuDockerRuntime, MenuGroup,
    MenuProcessId, MenuSnapshot, MenuState, PortRow,
};
pub use session::{
    ActionError, MenuPreferences, PorteroObserver, PorteroSession, StartError, start_daemon,
};

uniffi::setup_scaffolding!();
