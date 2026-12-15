use std::collections::{BTreeMap, btree_map::Entry};
use std::fmt;
use std::num::NonZeroU16;
use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::{Error, MapAccess, Visitor};

/// Version 1 of the repository's `portinel.json` file.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Optional editor schema reference.
    #[serde(rename = "$schema")]
    pub schema: Option<String>,
    /// Manifest format version.
    #[schemars(range(min = 1, max = 1))]
    pub version: u64,
    /// Optional project display metadata.
    pub project: Option<Project>,
    /// Services in display order.
    pub services: Vec<Service>,
    /// Optional fixed panels in display order.
    #[serde(default)]
    pub panels: Vec<Panel>,
}

/// Project display metadata.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Project {
    /// Display name for the repository.
    pub name: String,
}

/// Execution model declared by the service.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServiceKind {
    /// A process that keeps running.
    Process,
    /// A command that brings up a group of components and exits.
    Stack,
}

/// One declared service, which may contain sensitive execution data.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Service {
    /// ID unique among this manifest's services.
    #[schemars(regex(pattern = r"\S"))]
    pub id: String,
    /// Display name.
    pub name: String,
    /// Lifecycle model.
    pub kind: ServiceKind,
    /// Expected listening port, when specified.
    pub port: Option<NonZeroU16>,
    /// Optional HTTP or HTTPS link.
    #[schemars(regex(pattern = "^[Hh][Tt][Tt][Pp][Ss]?://"))]
    pub url: Option<String>,
    /// Repository-relative working directory. Defaults to the repository root.
    #[serde(default = "repository_directory")]
    #[schemars(length(min = 1))]
    pub cwd: PathBuf,
    /// Executable followed by its arguments.
    #[schemars(length(min = 1))]
    pub start: Vec<String>,
    /// Optional stop executable followed by its arguments.
    #[schemars(length(min = 1))]
    pub stop: Option<Vec<String>>,
    /// Optional environment overrides.
    #[serde(default)]
    pub env: Environment,
    /// IDs of required services.
    #[serde(default)]
    pub requires: Vec<String>,
    /// Name of a required application.
    pub requires_app: Option<String>,
    /// Listeners declared by a stack.
    #[serde(default)]
    pub components: Vec<ServiceComponent>,
}

fn repository_directory() -> PathBuf {
    ".".into()
}

/// Environment overrides with keys in a deterministic order.
#[derive(Default, JsonSchema)]
#[schemars(transparent)]
pub struct Environment(BTreeMap<String, String>);

impl Environment {
    /// Returns the parsed environment overrides for local execution and hashing.
    #[must_use]
    pub fn values(&self) -> &BTreeMap<String, String> {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Environment {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EnvironmentVisitor;

        impl<'de> Visitor<'de> for EnvironmentVisitor {
            type Value = Environment;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object of environment names and string values")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> Result<Self::Value, M::Error> {
                let mut values = BTreeMap::new();
                while let Some((key, value)) = fields.next_entry()? {
                    match values.entry(key) {
                        Entry::Vacant(entry) => {
                            entry.insert(value);
                        }
                        Entry::Occupied(_) => {
                            return Err(M::Error::custom("duplicate environment key"));
                        }
                    }
                }
                Ok(Environment(values))
            }
        }

        deserializer.deserialize_map(EnvironmentVisitor)
    }
}

/// One expected listener in a stack.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceComponent {
    /// ID unique within the stack.
    #[schemars(regex(pattern = r"\S"))]
    pub id: String,
    /// Display name.
    pub name: String,
    /// Expected listening port.
    pub port: NonZeroU16,
    /// Optional HTTP or HTTPS link.
    #[schemars(regex(pattern = "^[Hh][Tt][Tt][Pp][Ss]?://"))]
    pub url: Option<String>,
}

/// A fixed panel whose blocks are inline or stored in a separate file.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(extend("oneOf" = [
    {"required": ["blocks"], "properties": {"blocks": {"type": "array"}}},
    {"required": ["source"], "properties": {"source": {"type": "string"}}}
]))]
pub struct Panel {
    /// ID unique among this manifest's panels.
    #[schemars(regex(pattern = r"\S"))]
    pub id: String,
    /// Section title.
    pub title: String,
    /// Repository-relative file containing blocks.
    #[schemars(length(min = 1))]
    pub source: Option<PathBuf>,
    /// Inline blocks, in display order.
    pub blocks: Option<Vec<Block>>,
}

/// Typed display content. Secret blocks and table cells may contain sensitive data.
#[derive(Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Block {
    /// A plain-text paragraph.
    Text {
        /// Text to display.
        #[schemars(length(max = 2000))]
        text: String,
    },
    /// Ordered key-value pairs.
    Kv {
        /// A key and a value per item.
        items: Vec<[String; 2]>,
    },
    /// Text rows with named columns.
    Table {
        /// Column headings in order.
        columns: Vec<String>,
        /// Cells in column order, one array per row.
        #[schemars(length(max = 200))]
        rows: Vec<Vec<String>>,
        /// Column headings whose cells are secret.
        #[serde(default)]
        secret_columns: Vec<String>,
    },
    /// A labeled HTTP or HTTPS link.
    Link {
        /// Display label.
        label: String,
        /// Link target.
        #[schemars(regex(pattern = "^[Hh][Tt][Tt][Pp][Ss]?://"))]
        url: String,
    },
    /// A status badge.
    Badge {
        /// Short text.
        text: String,
        /// Semantic status.
        tone: BadgeTone,
    },
    /// A value hidden until the user reveals it.
    Secret {
        /// Display label.
        label: String,
        /// Sensitive value.
        value: String,
    },
}

/// Presentation tone of a status badge.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BadgeTone {
    /// Informational.
    Info,
    /// Successful.
    Ok,
    /// Warning.
    Warn,
    /// Error.
    Error,
}
