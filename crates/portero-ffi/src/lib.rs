//! UniFFI interface for the local daemon, listener actions and preferences.

mod model;
mod session;

pub use model::{
    ListenerEvent, ListenerEventKind, MenuContainer, MenuDockerGroup, MenuDockerRuntime, MenuGroup,
    MenuProcessId, MenuSnapshot, MenuState, PortRow,
};
pub use session::{
    ActionError, MenuPreferences, PorteroObserver, PorteroSession, StartError, start_daemon,
};

uniffi::setup_scaffolding!();
