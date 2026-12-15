use std::collections::BTreeSet;
use std::fmt::{self, Write};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde::de::DeserializeOwned;
use serde_json::error::Category;
use serde_path_to_error::Segment;

use crate::trust::hash_services;
use crate::{Block, Manifest, ServiceKind, TrustHash};

/// A manifest error with a field path and source position when available.
#[derive(Debug, PartialEq, Eq)]
pub struct ManifestError {
    field: String,
    position: Option<(usize, usize)>,
    detail: &'static str,
}

impl ManifestError {
    /// Returns the field path within `portinel.json`.
    #[must_use]
    pub fn field(&self) -> &str {
        &self.field
    }

    /// Returns the line and column of a JSON decoding error, when available.
    #[must_use]
    pub fn position(&self) -> Option<(usize, usize)> {
        self.position
    }

    fn field_error(field: impl Into<String>, detail: &'static str) -> Self {
        Self {
            field: field.into(),
            position: None,
            detail,
        }
    }

    fn decode(error: &serde_json::Error, path: Option<&serde_path_to_error::Path>) -> Self {
        // Serde can include complete input values in its diagnostic. Keep only a static reason.
        let detail = match error.classify() {
            Category::Eof => "unexpected end of JSON",
            Category::Syntax | Category::Io => "invalid JSON syntax",
            Category::Data => {
                let message = error.to_string();
                if message.starts_with("unknown field") {
                    "unknown field"
                } else if message.starts_with("duplicate") {
                    "duplicate JSON key"
                } else if message.starts_with("missing field") {
                    "required field is missing"
                } else {
                    "invalid value or type"
                }
            }
        };
        Self {
            field: path.map_or_else(|| "$".into(), safe_field_path),
            position: (error.line() > 0).then(|| (error.line(), error.column())),
            detail,
        }
    }
}

impl fmt::Display for ManifestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("portinel.json")?;
        if let Some((line, column)) = self.position {
            write!(formatter, ":{line}:{column}")?;
        }
        write!(formatter, " ({}): {}", self.field, self.detail)
    }
}

impl std::error::Error for ManifestError {}

fn safe_field_path(path: &serde_path_to_error::Path) -> String {
    const FIELDS: &[&str] = &[
        "$schema",
        "version",
        "project",
        "services",
        "panels",
        "id",
        "name",
        "kind",
        "port",
        "url",
        "cwd",
        "start",
        "stop",
        "env",
        "requires",
        "requires_app",
        "components",
        "title",
        "source",
        "blocks",
        "type",
        "text",
        "items",
        "columns",
        "rows",
        "secret_columns",
        "label",
        "tone",
        "value",
    ];
    let mut field = "$".to_owned();
    for segment in path {
        match segment {
            Segment::Seq { index } => {
                let _ = write!(field, "[{index}]");
            }
            Segment::Map { key } if FIELDS.contains(&key.as_str()) => {
                field.push('.');
                field.push_str(key);
                if key == "env" {
                    break;
                }
            }
            _ => break,
        }
    }
    field
}

/// Parsed manifest paired with the repository and execution hash captured during validation.
pub struct ValidatedManifest {
    repository: PathBuf,
    manifest: Manifest,
    directories: Vec<PathBuf>,
    trust_hash: TrustHash,
}

impl ValidatedManifest {
    /// Returns the canonical repository root used in validation.
    #[must_use]
    pub fn repository(&self) -> &Path {
        &self.repository
    }

    /// Returns the parsed manifest in display order.
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Returns the canonical working directory observed when validating a service.
    ///
    /// Revalidate the manifest and compare its trust hash before execution.
    #[must_use]
    pub fn service_directory(&self, index: usize) -> Option<&Path> {
        self.directories.get(index).map(PathBuf::as_path)
    }

    /// Returns the digest of the validated executable fields.
    #[must_use]
    pub fn trust_hash(&self) -> TrustHash {
        self.trust_hash
    }
}

/// Parses version 1 of `portinel.json` and validates it against the repository root.
///
/// # Errors
/// Returns the first JSON, format or repository validation error.
pub fn parse_manifest(input: &str, repository: &Path) -> Result<ValidatedManifest, ManifestError> {
    let manifest: Manifest = decode_json(input)?;
    let repository = repository
        .canonicalize()
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| {
            ManifestError::field_error("$", "repository root must be an accessible directory")
        })?;
    if manifest.version != 1 {
        return Err(ManifestError::field_error(
            "$.version",
            "unsupported manifest version; expected 1",
        ));
    }
    let directories = validate_services(&manifest, &repository)?;
    validate_panels(&manifest, &repository)?;
    let normalized: Vec<_> = directories
        .iter()
        .enumerate()
        .map(|(index, path)| {
            normalize_directory(&repository, path).ok_or_else(|| {
                ManifestError::field_error(
                    format!("$.services[{index}].cwd"),
                    "working directory must have a UTF-8 path inside the repository",
                )
            })
        })
        .collect::<Result<_, _>>()?;
    let trust_hash = hash_services(&manifest.services, &normalized)
        .map_err(|_| ManifestError::field_error("$", "could not encode the executable fields"))?;
    Ok(ValidatedManifest {
        repository,
        manifest,
        directories,
        trust_hash,
    })
}

/// Parses a fixed panel's external JSON array using the same rules as inline blocks.
///
/// # Errors
/// Returns the first invalid block or JSON decoding error.
pub fn parse_panel_blocks(input: &str) -> Result<Vec<Block>, ManifestError> {
    let blocks: Vec<Block> = decode_json(input)?;
    for (index, block) in blocks.iter().enumerate() {
        validate_block(block, &format!("$[{index}]"))?;
    }
    Ok(blocks)
}

fn decode_json<T: DeserializeOwned>(input: &str) -> Result<T, ManifestError> {
    let mut decoder = serde_json::Deserializer::from_str(input);
    let value = serde_path_to_error::deserialize(&mut decoder)
        .map_err(|error| ManifestError::decode(error.inner(), Some(error.path())))?;
    decoder
        .end()
        .map_err(|error| ManifestError::decode(&error, None))?;
    Ok(value)
}

fn validate_services(manifest: &Manifest, root: &Path) -> Result<Vec<PathBuf>, ManifestError> {
    let mut service_ids = BTreeSet::new();
    let mut directories = Vec::with_capacity(manifest.services.len());
    for (index, service) in manifest.services.iter().enumerate() {
        let path = format!("$.services[{index}]");
        validate_id(&mut service_ids, &service.id, &path)?;
        let directory = resolve_directory(root, &service.cwd)
            .map_err(|detail| ManifestError::field_error(format!("{path}.cwd"), detail))?;
        directories.push(directory);
        validate_command(&service.start, &format!("{path}.start"))?;
        if let Some(command) = &service.stop {
            validate_command(command, &format!("{path}.stop"))?;
        }
        if service
            .env
            .values()
            .iter()
            .any(|(key, value)| key.is_empty() || key.contains(['\0', '=']) || value.contains('\0'))
        {
            return Err(ManifestError::field_error(
                format!("{path}.env"),
                "invalid environment name or value",
            ));
        }
        if let Some(url) = &service.url {
            validate_url(url, &path)?;
        }
        if matches!(service.kind, ServiceKind::Process) && !service.components.is_empty() {
            return Err(ManifestError::field_error(
                format!("{path}.components"),
                "components belong to stack services",
            ));
        }
        let mut component_ids = BTreeSet::new();
        for (index, component) in service.components.iter().enumerate() {
            let path = format!("{path}.components[{index}]");
            validate_id(&mut component_ids, &component.id, &path)?;
            if let Some(url) = &component.url {
                validate_url(url, &path)?;
            }
        }
    }
    Ok(directories)
}

fn validate_id<'a>(
    seen: &mut BTreeSet<&'a str>,
    id: &'a str,
    path: &str,
) -> Result<(), ManifestError> {
    if id.trim().is_empty() {
        return Err(ManifestError::field_error(
            format!("{path}.id"),
            "ID must contain a non-whitespace character",
        ));
    }
    if !seen.insert(id) {
        return Err(ManifestError::field_error(
            format!("{path}.id"),
            "duplicate ID in this collection",
        ));
    }
    Ok(())
}

fn validate_command(command: &[String], path: &str) -> Result<(), ManifestError> {
    if command
        .first()
        .is_none_or(|program| program.trim().is_empty())
    {
        return Err(ManifestError::field_error(
            path,
            "command must start with a non-empty executable",
        ));
    }
    if let Some(index) = command.iter().position(|argument| argument.contains('\0')) {
        return Err(ManifestError::field_error(
            format!("{path}[{index}]"),
            "command argument contains a NUL character",
        ));
    }
    Ok(())
}

fn validate_url(value: &str, path: &str) -> Result<(), ManifestError> {
    let scheme_allowed = value.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    });
    if !scheme_allowed
        || value.chars().any(char::is_control)
        || !url::Url::parse(value).is_ok_and(|url| url.host_str().is_some())
    {
        return Err(ManifestError::field_error(
            format!("{path}.url"),
            "expected an absolute HTTP or HTTPS URL",
        ));
    }
    Ok(())
}

fn resolve_directory(root: &Path, path: &Path) -> Result<PathBuf, &'static str> {
    const ESCAPED: &str = "working directory must stay inside the repository";
    const UNAVAILABLE: &str = "working directory must exist and be accessible";
    if path.as_os_str().is_empty() {
        return Err("expected a non-empty repository-relative directory");
    }
    let mut resolved = root.to_owned();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                resolved = resolved
                    .join(part)
                    .canonicalize()
                    .map_err(|_| UNAVAILABLE)?;
                if !resolved.starts_with(root) {
                    return Err(ESCAPED);
                }
                if !resolved.is_dir() {
                    return Err(UNAVAILABLE);
                }
            }
            Component::ParentDir if resolved == root => return Err(ESCAPED),
            Component::ParentDir => {
                resolved.pop();
            }
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return Err(ESCAPED),
        }
    }
    Ok(resolved)
}

fn normalize_directory(root: &Path, directory: &Path) -> Option<String> {
    let parts: Vec<_> = directory
        .strip_prefix(root)
        .ok()?
        .iter()
        .map(|part| part.to_str())
        .collect::<Option<_>>()?;
    Some(if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    })
}

fn validate_panels(manifest: &Manifest, root: &Path) -> Result<(), ManifestError> {
    let mut ids = BTreeSet::new();
    for (index, panel) in manifest.panels.iter().enumerate() {
        let path = format!("$.panels[{index}]");
        validate_id(&mut ids, &panel.id, &path)?;
        match (&panel.source, &panel.blocks) {
            (Some(source), None) => validate_panel_source(root, source)
                .map_err(|detail| ManifestError::field_error(format!("{path}.source"), detail))?,
            (None, Some(blocks)) => {
                for (index, block) in blocks.iter().enumerate() {
                    validate_block(block, &format!("{path}.blocks[{index}]"))?;
                }
            }
            _ => {
                return Err(ManifestError::field_error(
                    path,
                    "panel requires either source or blocks",
                ));
            }
        }
    }
    Ok(())
}

fn validate_panel_source(root: &Path, source: &Path) -> Result<(), &'static str> {
    const UNAVAILABLE: &str = "panel source path could not be inspected";
    if !matches!(source.components().next_back(), Some(Component::Normal(_)))
        || source
            .components()
            .any(|part| !matches!(part, Component::CurDir | Component::Normal(_)))
    {
        return Err("expected a repository-relative file path without parent components");
    }
    let mut resolved = root.to_owned();
    for part in source {
        let candidate = resolved.join(part);
        match candidate.symlink_metadata() {
            Ok(_) => {
                resolved = candidate.canonicalize().map_err(|_| UNAVAILABLE)?;
                if !resolved.starts_with(root) {
                    return Err("panel source must stay inside the repository");
                }
            }
            // A tool can generate the file later. Its reader must check containment again.
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(UNAVAILABLE),
        }
    }
    if !resolved.is_file() {
        return Err("panel source must be a regular file");
    }
    Ok(())
}

fn validate_block(block: &Block, path: &str) -> Result<(), ManifestError> {
    match block {
        Block::Text { text } if text.chars().count() > 2000 => Err(ManifestError::field_error(
            format!("{path}.text"),
            "text exceeds 2,000 characters",
        )),
        Block::Link { url, .. } => validate_url(url, path),
        Block::Table {
            columns,
            rows,
            secret_columns,
        } => {
            if rows.len() > 200 {
                return Err(ManifestError::field_error(
                    format!("{path}.rows"),
                    "table exceeds 200 rows",
                ));
            }
            if let Some(index) = rows.iter().position(|row| row.len() != columns.len()) {
                return Err(ManifestError::field_error(
                    format!("{path}.rows[{index}]"),
                    "row must have one cell per column",
                ));
            }
            if let Some(index) = secret_columns
                .iter()
                .position(|column| !columns.contains(column))
            {
                return Err(ManifestError::field_error(
                    format!("{path}.secret_columns[{index}]"),
                    "secret column must name a table column",
                ));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
