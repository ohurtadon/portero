//! The `portinel.json` manifest: types, JSON Schema, validation and the trust hash.

mod model;
mod trust;
mod validation;

pub use model::{
    BadgeTone, Block, Environment, Manifest, Panel, Project, Service, ServiceComponent, ServiceKind,
};
pub use trust::TrustHash;
pub use validation::{ManifestError, ValidatedManifest, parse_manifest, parse_panel_blocks};

/// Generates the JSON Schema that describes the version 1 manifest format.
#[must_use]
pub fn manifest_schema() -> schemars::Schema {
    schemars::schema_for!(Manifest)
}
