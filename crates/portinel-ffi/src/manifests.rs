use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use cap_std::{ambient_authority, fs::Dir};
use portinel_core::{
    CommandLine, Project, ProjectGroup, SnapshotListener, docker_runtime, resolve_project,
};
use portinel_daemon::DaemonState;
use portinel_manifest::{
    BadgeTone, Block, ServiceKind, ValidatedManifest, parse_manifest, parse_panel_blocks,
};

use crate::favorites::project_scope;
use crate::manifest_model::{
    ExecutionSummary, ManifestEndpoint, ManifestLocation, ManifestPanel, ManifestReview,
    ManifestService, ManifestView, PanelBlock, PanelCell, PanelTone, ReviewEntry,
    ReviewedExecution, ReviewedVariable, TrustStatus,
};
use crate::model::{MenuGroup, MenuState};
use crate::service_control::{ServiceError, ServiceState};
use crate::service_runner::ApprovedService;
use crate::trust_store::{TrustKey, TrustRecord, TrustRecords, TrustStore};

const FILE_LIMIT: u64 = 1024 * 1024;

/// Failure to review or approve the manifest from the app.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum ManifestActionError {
    /// The displayed manifest stopped matching the current file.
    #[error("manifest changed")]
    Stale,
    /// Approval storage could not be opened safely.
    #[error("trust store unavailable")]
    StoreUnavailable,
}

#[derive(Default)]
pub(crate) struct AppManifests {
    store: Option<TrustStore>,
    projects: BTreeMap<String, Project>,
    secrets: BTreeMap<String, SecretEntries>,
    next_secret_id: u64,
}

type SecretEntries = BTreeMap<String, (u64, String)>;

struct SecretProjection<'a> {
    previous: SecretEntries,
    current: SecretEntries,
    next: &'a mut u64,
}

impl SecretProjection<'_> {
    fn hide(&mut self, location: String, value: &str) -> String {
        let id = if let Some((id, previous)) = self.previous.remove(&location)
            && previous == value
        {
            id
        } else {
            *self.next += 1;
            *self.next
        };
        self.current.insert(location, (id, value.into()));
        id.to_string()
    }
}

impl AppManifests {
    /// Without a directory or a key there is no store, and nothing is trusted.
    pub(crate) fn new(directory: Option<PathBuf>, key: Option<TrustKey>) -> Self {
        Self {
            store: directory
                .zip(key)
                .map(|(directory, key)| TrustStore::new(directory, key)),
            ..Self::default()
        }
    }

    pub(crate) fn local(key: Option<TrustKey>) -> Self {
        let directory = if cfg!(target_os = "macos") {
            std::env::home_dir().map(|home| home.join("Library/Application Support/Portinel"))
        } else {
            None
        };
        Self::new(directory, key)
    }

    pub(crate) fn refresh(&mut self, state: &DaemonState) -> MenuState {
        let mut menu = MenuState::from(state);
        let Some(snapshot) = menu.snapshot.as_mut() else {
            return menu;
        };
        let records = self.records();
        if let Ok(records) = &records {
            for root in records.keys() {
                if let Some(project) = project_at(Path::new(root)) {
                    self.projects.entry(root.clone()).or_insert(project);
                }
            }
        }
        let live: BTreeMap<_, _> = state
            .snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.projects)
            .filter_map(|group| canonical_key(&group.project.root).map(|root| (root, group)))
            .collect();
        for (root, group) in &live {
            self.projects.insert(root.clone(), group.project.clone());
        }

        let mut manifests = BTreeMap::new();
        let mut prior_secrets = std::mem::take(&mut self.secrets);
        self.projects.retain(|root, project| {
            let Some(located) = project_at(Path::new(root)) else {
                return false;
            };
            *project = located;
            let Some(result) = load(Path::new(root)) else {
                return true;
            };
            let projected = match result {
                Ok(loaded) => {
                    let mut secrets = SecretProjection {
                        previous: prior_secrets.remove(root).unwrap_or_default(),
                        current: BTreeMap::new(),
                        next: &mut self.next_secret_id,
                    };
                    let projected = loaded.project(&records, live.get(root).copied(), &mut secrets);
                    self.secrets.insert(root.clone(), secrets.current);
                    projected
                }
                Err(invalid_location) => (
                    None,
                    ManifestView {
                        status: TrustStatus::Invalid,
                        external_control: false,
                        invalid_location,
                        revision: None,
                        services: Vec::new(),
                        panels: Vec::new(),
                    },
                ),
            };
            manifests.insert(root.clone(), projected);
            true
        });

        for group in &mut snapshot.projects {
            if let Some(root) = canonical_key(Path::new(&group.root))
                && let Some((name, manifest)) = manifests.remove(&root)
            {
                if let Some(name) = name {
                    group.name = name;
                }
                group.root = root;
                group.manifest = Some(manifest);
            }
        }
        snapshot.projects.extend(
            manifests
                .into_iter()
                .filter_map(|(root, (name, manifest))| {
                    let project = self.projects.get(&root)?;
                    Some(MenuGroup {
                        scope: project_scope(&root),
                        root,
                        name: name.unwrap_or_else(|| project.name.clone()),
                        branch: project.branch.clone(),
                        rows: Vec::new(),
                        manifest: Some(manifest),
                    })
                }),
        );
        snapshot.projects.sort_by(|a, b| a.root.cmp(&b.root));
        menu
    }

    pub(crate) fn review(
        &self,
        root: &str,
        expected: &str,
    ) -> Result<ManifestReview, ManifestActionError> {
        let current = self.current(root, expected)?;
        let records = self.records()?;
        let record = records.get(root);
        let previous = record.map_or(&[][..], |record| record.reviewed.as_slice());
        let masked = executions(&current.manifest);
        let exact = reviewed_executions(&current.manifest);
        let ids: BTreeSet<&str> = previous
            .iter()
            .map(|entry| entry.id.as_str())
            .chain(exact.keys().copied())
            .collect();
        let mut entries: Vec<_> = ids
            .into_iter()
            .map(|id| {
                let before = previous.iter().find(|entry| entry.id == id);
                let after = masked.iter().find(|entry| entry.id == id);
                ReviewEntry {
                    id: escape(id),
                    changed: record.is_none() || before != after,
                    previous: before.cloned(),
                    current: exact.get(id).cloned(),
                }
            })
            .collect();
        // Stable sort keeps ID order within each group.
        entries.sort_by_key(|entry| !entry.changed);
        Ok(ManifestReview {
            root: root.into(),
            location: escape(root),
            revision: expected.into(),
            previously_approved: record.is_some(),
            hidden_change: record.is_some_and(|record| record.hash != expected)
                && entries.iter().all(|entry| !entry.changed),
            entries,
        })
    }

    pub(crate) fn approve(&self, root: &str, expected: &str) -> Result<(), ManifestActionError> {
        let current = self.current(root, expected)?;
        // The user's choice about the CLI and agents outlives a new revision of the commands.
        let external = self
            .records()?
            .get(root)
            .is_some_and(|record| record.external);
        self.save(
            root,
            TrustRecord {
                hash: expected.into(),
                reviewed: executions(&current.manifest),
                external,
            },
        )
    }

    /// Allows or forbids the CLI and agents to act on the services of an approved revision.
    pub(crate) fn set_external_control(
        &self,
        root: &str,
        expected: &str,
        allowed: bool,
    ) -> Result<(), ManifestActionError> {
        self.current(root, expected)?;
        let mut record = self
            .records()?
            .remove(root)
            .filter(|record| record.hash == expected)
            .ok_or(ManifestActionError::Stale)?;
        record.external = allowed;
        self.save(root, record)
    }

    fn save(&self, root: &str, record: TrustRecord) -> Result<(), ManifestActionError> {
        self.store
            .as_ref()
            .ok_or(ManifestActionError::StoreUnavailable)?
            .save(root.into(), record)
            .map_err(|_| ManifestActionError::StoreUnavailable)
    }

    pub(crate) fn reveal(&self, root: &str, id: &str) -> Option<String> {
        let id: u64 = id.parse().ok()?;
        self.secrets
            .get(root)?
            .values()
            .find(|(key, _)| *key == id)
            .map(|(_, value)| value.clone())
    }

    pub(crate) fn approved_service(
        &self,
        root: &str,
        id: &str,
        revision: &str,
        external: bool,
    ) -> Result<ApprovedService, ServiceError> {
        let loaded = self
            .current(root, revision)
            .map_err(|_| ServiceError::Untrusted)?;
        let record = self.records().map_err(|_| ServiceError::Untrusted)?;
        let approval = record
            .get(root)
            .filter(|record| record.hash == revision)
            .ok_or(ServiceError::Untrusted)?;
        if external && !approval.external {
            return Err(ServiceError::NotAllowed);
        }
        let (index, service) = loaded
            .manifest
            .manifest()
            .services
            .iter()
            .enumerate()
            .find(|(_, service)| service.id == id)
            .ok_or(ServiceError::Unavailable)?;
        let mut next = 0;
        let mut secrets = SecretProjection {
            previous: BTreeMap::new(),
            current: BTreeMap::new(),
            next: &mut next,
        };
        loaded.project(&Ok(record), None, &mut secrets);
        let mut redactions: BTreeSet<_> = secrets
            .current
            .into_values()
            .map(|(_, value)| value)
            .collect();
        for declaration in &loaded.manifest.manifest().services {
            redactions.extend(declaration.env.values().values().cloned());
            for command in std::iter::once(&declaration.start).chain(&declaration.stop) {
                let command = CommandLine::from(command.clone());
                redactions.extend(command.sensitive_argument_literals().map(str::to_owned));
            }
        }
        redactions.remove("");
        Ok(ApprovedService {
            repository: loaded.manifest.repository().into(),
            id: id.into(),
            directory: loaded
                .manifest
                .service_directory(index)
                .ok_or(ServiceError::Unavailable)?
                .into(),
            start: service.start.clone(),
            stop: service.stop.clone(),
            env: service.env.values().clone(),
            redactions,
            panel_sources: loaded.panel_sources().cloned().collect(),
            stack: matches!(service.kind, ServiceKind::Stack),
            requires: service.requires.clone(),
            requires_app: service.requires_app.clone(),
            has_ports: service.port.is_some() || !service.components.is_empty(),
        })
    }

    fn current(&self, root: &str, expected: &str) -> Result<Loaded, ManifestActionError> {
        let path = Path::new(root);
        if !self.projects.contains_key(root) || project_at(path).is_none() {
            return Err(ManifestActionError::Stale);
        }
        load(path)
            .and_then(Result::ok)
            .filter(|loaded| loaded.manifest.trust_hash().to_string() == expected)
            .ok_or(ManifestActionError::Stale)
    }

    fn records(&self) -> Result<TrustRecords, ManifestActionError> {
        self.store
            .as_ref()
            .ok_or(ManifestActionError::StoreUnavailable)?
            .read()
            .map_err(|_| ManifestActionError::StoreUnavailable)
    }
}

fn canonical_key(path: &Path) -> Option<String> {
    path.canonicalize()
        .ok()?
        .into_os_string()
        .into_string()
        .ok()
}

fn project_at(root: &Path) -> Option<Project> {
    if root.canonicalize().ok()? != root {
        return None;
    }
    let mut project = resolve_project(root)?;
    if project.root.canonicalize().ok()? != root {
        return None;
    }
    root.clone_into(&mut project.root);
    Some(project)
}

struct Loaded {
    files: Dir,
    manifest: ValidatedManifest,
}

fn load(root: &Path) -> Option<Result<Loaded, Option<ManifestLocation>>> {
    let files = Dir::open_ambient_dir(root, ambient_authority()).ok()?;
    match files.symlink_metadata("portinel.json") {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Ok(_) => {}
        Err(_) => return Some(Err(None)),
    }
    let mut budget = FILE_LIMIT;
    let result = read_file(&files, Path::new("portinel.json"), &mut budget)
        .map_err(|_| None)
        .and_then(|source| {
            parse_manifest(&source, root).map_err(|error| {
                Some(ManifestLocation {
                    field: error.field().into(),
                    line: error.position().map(|(line, _)| line as u64),
                    column: error.position().map(|(_, column)| column as u64),
                })
            })
        })
        .map(|manifest| Loaded { files, manifest });
    Some(result)
}

fn read_file(files: &Dir, path: &Path, budget: &mut u64) -> io::Result<String> {
    let mut options = cap_std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = files.open_with(path, &options)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    let size = metadata.len();
    // Files that grow during the read cannot exceed the declared byte budget.
    let charge = size.saturating_add(1);
    if charge > *budget {
        return Err(io::Error::other("manifest or panels exceed size limit"));
    }
    *budget -= charge;
    let mut text = String::new();
    file.take(charge).read_to_string(&mut text)?;
    if text.len() as u64 > size {
        return Err(io::Error::other("file changed while reading"));
    }
    Ok(text)
}

fn read_panel(files: &Dir, path: &Path, budget: &mut u64) -> io::Result<Vec<Block>> {
    let text = read_file(files, path, budget)?;
    parse_panel_blocks(&text).map_err(|_| io::Error::other("invalid panel source"))
}

pub(crate) fn refreshed_panel_secrets(
    root: &Path,
    sources: &mut BTreeSet<PathBuf>,
) -> io::Result<BTreeSet<String>> {
    if root.canonicalize()? != root {
        return Err(io::Error::other("manifest repository changed"));
    }
    let loaded = load(root)
        .and_then(Result::ok)
        .ok_or_else(|| io::Error::other("manifest unavailable"))?;
    let mut source_bytes = sources
        .iter()
        .map(|source| source.as_os_str().len() as u64 + 1)
        .sum::<u64>();
    for source in loaded.panel_sources() {
        if !sources.contains(source) {
            source_bytes += source.as_os_str().len() as u64 + 1;
            if source_bytes > FILE_LIMIT {
                return Err(io::Error::other("panel source history exceeds size limit"));
            }
            sources.insert(source.clone());
        }
    }
    let mut budget = FILE_LIMIT;
    let mut secrets = BTreeSet::new();
    for blocks in loaded
        .manifest
        .manifest()
        .panels
        .iter()
        .filter_map(|panel| panel.blocks.as_deref())
    {
        collect_panel_secrets(blocks, &mut secrets);
    }
    for source in sources.iter() {
        let blocks = read_panel(&loaded.files, source, &mut budget)?;
        collect_panel_secrets(&blocks, &mut secrets);
    }
    Ok(secrets)
}

fn collect_panel_secrets(blocks: &[Block], secrets: &mut BTreeSet<String>) {
    for block in blocks {
        match block {
            Block::Secret { value, .. } => {
                secrets.insert(value.clone());
            }
            Block::Table {
                columns,
                rows,
                secret_columns,
            } => {
                for (index, name) in columns.iter().enumerate() {
                    if secret_columns.contains(name) {
                        secrets.extend(rows.iter().map(|row| row[index].clone()));
                    }
                }
            }
            _ => {}
        }
    }
}

impl Loaded {
    fn panel_sources(&self) -> impl Iterator<Item = &PathBuf> {
        self.manifest
            .manifest()
            .panels
            .iter()
            .filter_map(|panel| panel.source.as_ref())
    }

    fn project(
        &self,
        records: &Result<TrustRecords, ManifestActionError>,
        live: Option<&ProjectGroup>,
        secrets: &mut SecretProjection<'_>,
    ) -> (Option<String>, ManifestView) {
        let manifest = self.manifest.manifest();
        let revision = self.manifest.trust_hash().to_string();
        let (status, external_control) = match records {
            Ok(records) => match self
                .manifest
                .repository()
                .to_str()
                .and_then(|key| records.get(key))
            {
                Some(record) if record.hash == revision => (TrustStatus::Trusted, record.external),
                Some(_) => (TrustStatus::Changed, false),
                None => (TrustStatus::Untrusted, false),
            },
            Err(_) => (TrustStatus::StoreUnavailable, false),
        };
        let services = services(&self.manifest, live);
        let mut budget = FILE_LIMIT;
        let panels = manifest
            .panels
            .iter()
            .map(|panel| {
                let source = panel
                    .source
                    .as_ref()
                    .and_then(|path| read_panel(&self.files, path, &mut budget).ok());
                let blocks = panel.blocks.as_deref().or(source.as_deref());
                ManifestPanel {
                    id: panel.id.clone(),
                    title: panel.title.clone(),
                    unavailable: blocks.is_none(),
                    blocks: blocks
                        .unwrap_or_default()
                        .iter()
                        .enumerate()
                        .map(|(index, block)| {
                            project_block(
                                block,
                                &format!("{}:{}:{index}", panel.id.len(), panel.id),
                                secrets,
                            )
                        })
                        .collect(),
                }
            })
            .collect();
        (
            manifest
                .project
                .as_ref()
                .map(|project| project.name.clone()),
            ManifestView {
                status,
                external_control,
                invalid_location: None,
                revision: Some(revision),
                services,
                panels,
            },
        )
    }
}

fn executions(manifest: &ValidatedManifest) -> Vec<ExecutionSummary> {
    let mut summaries: Vec<_> = manifest
        .manifest()
        .services
        .iter()
        .enumerate()
        .map(|(index, service)| {
            let mask = |args: &[String]| CommandLine::from(args.to_vec()).masked_arguments();
            ExecutionSummary {
                id: service.id.clone(),
                stack: matches!(service.kind, ServiceKind::Stack),
                directory: relative_directory(manifest, index),
                start: mask(&service.start),
                stop: service.stop.as_deref().map(mask),
                environment_keys: service.env.values().keys().cloned().collect(),
            }
        })
        .collect();
    summaries.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    summaries
}

/// The exact execution fields of each service by ID, escaped for the approval review.
fn reviewed_executions(manifest: &ValidatedManifest) -> BTreeMap<&str, ReviewedExecution> {
    manifest
        .manifest()
        .services
        .iter()
        .enumerate()
        .map(|(index, service)| {
            let execution = ReviewedExecution {
                stack: matches!(service.kind, ServiceKind::Stack),
                directory: escape(&relative_directory(manifest, index)),
                start: escape_arguments(&service.start),
                stop: service.stop.as_deref().map(escape_arguments),
                environment: service
                    .env
                    .values()
                    .iter()
                    .map(|(name, value)| ReviewedVariable {
                        name: escape(name),
                        value: format!("\"{}\"", escape(value)),
                    })
                    .collect(),
            };
            (service.id.as_str(), execution)
        })
        .collect()
}

fn relative_directory(manifest: &ValidatedManifest, index: usize) -> String {
    manifest
        .service_directory(index)
        .and_then(|path| path.strip_prefix(manifest.repository()).ok())
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_string_lossy()
        .into_owned()
}

/// Formats an argument array as a list of double-quoted, escaped strings.
fn escape_arguments(arguments: &[String]) -> String {
    let quoted: Vec<_> = arguments
        .iter()
        .map(|argument| format!("\"{}\"", escape(argument)))
        .collect();
    format!("[{}]", quoted.join(", "))
}

/// Escapes text so that every character that runs is visible: quotes and backslashes, control
/// characters, whitespace other than the space, and invisible or bidirectional formatting.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            character if hidden(character) => {
                let _ = write!(escaped, "\\u{{{:04x}}}", u32::from(character));
            }
            character => escaped.push(character),
        }
    }
    escaped
}

fn hidden(character: char) -> bool {
    character.is_control()
        || (character.is_whitespace() && character != ' ')
        || matches!(
            character,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{061C}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{17B4}'
                | '\u{17B5}'
                | '\u{180B}'..='\u{180F}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF0}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E0FFF}'
        )
}

fn services(manifest: &ValidatedManifest, live: Option<&ProjectGroup>) -> Vec<ManifestService> {
    let mut observed = BTreeMap::<_, usize>::new();
    let mut declared = BTreeMap::<_, usize>::new();
    for row in live.iter().flat_map(|group| &group.listeners) {
        if belongs_to(row, manifest.repository()) {
            *observed.entry(row.listener.port).or_default() += 1;
        }
    }
    for service in &manifest.manifest().services {
        for port in service
            .port
            .into_iter()
            .chain(service.components.iter().map(|component| component.port))
        {
            *declared.entry(port.get()).or_default() += 1;
        }
    }
    let listening = |port| observed.get(&port) == Some(&1) && declared.get(&port) == Some(&1);
    manifest
        .manifest()
        .services
        .iter()
        .map(|service| {
            let own_port = service.port.map(|port| ManifestEndpoint {
                id: String::new(),
                name: service.name.clone(),
                port: port.get(),
                url: None,
                listening: listening(port.get()),
            });
            let components = service.components.iter().map(|component| ManifestEndpoint {
                id: component.id.clone(),
                name: component.name.clone(),
                port: component.port.get(),
                url: component.url.clone(),
                listening: listening(component.port.get()),
            });
            let endpoints: Vec<_> = own_port.into_iter().chain(components).collect();
            let stack = matches!(service.kind, ServiceKind::Stack);
            let active = endpoints
                .iter()
                .filter(|endpoint| endpoint.listening)
                .count();
            let state = if active == 0 {
                ServiceState::Stopped
            } else if stack && active < endpoints.len() {
                ServiceState::Partial
            } else {
                ServiceState::Running
            };
            let has_stack_stop = stack && service.stop.is_some();
            ManifestService {
                id: service.id.clone(),
                name: service.name.clone(),
                url: service.url.clone(),
                endpoints,
                state,
                can_stop: has_stack_stop && active > 0,
                has_stack_stop,
                has_logs: false,
            }
        })
        .collect()
}

fn belongs_to(row: &SnapshotListener, repository: &Path) -> bool {
    let directory = if let Some(container) = &row.container {
        container
            .compose_project
            .as_ref()
            .and(container.compose_directory.as_deref())
            .filter(|path| path.is_absolute())
    } else {
        row.process
            .as_ref()
            .filter(|process| {
                docker_runtime(&process.name, process.executable.as_deref()).is_none()
            })
            .and_then(|process| process.cwd.as_deref())
    };
    directory
        .and_then(|path| path.canonicalize().ok())
        .filter(|path| path.is_dir())
        .and_then(|path| resolve_project(&path))
        .is_some_and(|project| project.root == repository)
}

fn project_block(block: &Block, id: &str, secrets: &mut SecretProjection<'_>) -> PanelBlock {
    match block {
        Block::Text { text } => PanelBlock::Text {
            value: text.clone(),
        },
        Block::Kv { items } => PanelBlock::Kv {
            rows: items.iter().map(|entry| entry.to_vec()).collect(),
        },
        Block::Table {
            columns,
            rows,
            secret_columns,
        } => {
            let hidden: BTreeSet<_> = secret_columns.iter().collect();
            let rows = rows
                .iter()
                .enumerate()
                .map(|(row, cells)| {
                    cells
                        .iter()
                        .enumerate()
                        .map(|(column, value)| {
                            if hidden.contains(&columns[column]) {
                                let id = secrets.hide(format!("{id}:{row}:{column}"), value);
                                PanelCell::Hidden { id }
                            } else {
                                PanelCell::Text {
                                    value: value.clone(),
                                }
                            }
                        })
                        .collect()
                })
                .collect();
            PanelBlock::Table {
                columns: columns.clone(),
                rows,
            }
        }
        Block::Link { label, url } => PanelBlock::Link {
            label: label.clone(),
            url: url.clone(),
        },
        Block::Badge { text, tone } => PanelBlock::Badge {
            text: text.clone(),
            tone: match tone {
                BadgeTone::Info => PanelTone::Info,
                BadgeTone::Ok => PanelTone::Ok,
                BadgeTone::Warn => PanelTone::Warn,
                BadgeTone::Error => PanelTone::Error,
            },
        },
        Block::Secret { label, value } => PanelBlock::Secret {
            label: label.clone(),
            id: secrets.hide(id.into(), value),
        },
    }
}

#[cfg(test)]
mod tests;
