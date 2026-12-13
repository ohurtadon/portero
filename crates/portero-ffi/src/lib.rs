//! UniFFI interface for the local daemon and its read-only menu bar state.

mod model;
mod session;

pub use model::{ListenerEvent, ListenerEventKind, MenuGroup, MenuSnapshot, MenuState, PortRow};
pub use session::{PorteroObserver, PorteroSession, StartError, start_daemon};

uniffi::setup_scaffolding!();
