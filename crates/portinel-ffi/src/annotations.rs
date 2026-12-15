//! Projects live agent annotations onto menu rows. Secret values stay in Rust: rows carry opaque
//! handles that only an explicit Reveal in the app resolves.

use std::collections::BTreeMap;

use portinel_core::Snapshot;
use portinel_daemon::{Annotation, AnnotationBlock, AnnotationStore, Tone};

use crate::manifest_model::{PanelBlock, PanelCell, PanelTone};
use crate::model::{MenuAnnotation, MenuState, PortRow};

/// Handles for annotation secrets. A handle stays the same while its value does not change.
#[derive(Default)]
pub(crate) struct AnnotationSecrets {
    entries: BTreeMap<String, (u64, String)>,
    next: u64,
}

impl AnnotationSecrets {
    pub(crate) fn reveal(&self, id: &str) -> Option<String> {
        let id: u64 = id.strip_prefix('a')?.parse().ok()?;
        self.entries
            .values()
            .find(|(key, _)| *key == id)
            .map(|(_, value)| value.clone())
    }
}

struct Projection<'a> {
    previous: BTreeMap<String, (u64, String)>,
    current: BTreeMap<String, (u64, String)>,
    next: &'a mut u64,
}

impl Projection<'_> {
    fn hide(&mut self, location: String, value: &str) -> String {
        let id = match self.previous.remove(&location) {
            Some((id, previous)) if previous == value => id,
            _ => {
                *self.next += 1;
                *self.next
            }
        };
        self.current.insert(location, (id, value.into()));
        format!("a{id}")
    }
}

/// Replaces every row's annotations with the store's live ones for this snapshot.
pub(crate) fn decorate(
    menu: &mut MenuState,
    store: &AnnotationStore,
    snapshot: Option<&Snapshot>,
    secrets: &mut AnnotationSecrets,
) {
    let live = match snapshot {
        Some(snapshot) => store.live(snapshot),
        None => Vec::new(),
    };
    let mut projection = Projection {
        previous: std::mem::take(&mut secrets.entries),
        current: BTreeMap::new(),
        next: &mut secrets.next,
    };
    if let Some(menu) = menu.snapshot.as_mut() {
        let rows = menu
            .projects
            .iter_mut()
            .flat_map(|group| &mut group.rows)
            .chain(
                menu.docker_groups
                    .iter_mut()
                    .flat_map(|group| &mut group.rows),
            )
            .chain(&mut menu.no_project)
            .chain(&mut menu.system);
        for row in rows {
            row.annotations = live
                .iter()
                .filter(|annotation| bound(annotation, row))
                .map(|annotation| project(annotation, &mut projection))
                .collect();
        }
    }
    secrets.entries = projection.current;
}

fn bound(annotation: &Annotation, row: &PortRow) -> bool {
    annotation.port == row.port
        && annotation.process.pid == row.process_id.pid
        && annotation.process.start == row.process_id.start
}

fn project(annotation: &Annotation, secrets: &mut Projection<'_>) -> MenuAnnotation {
    let prefix = format!(
        "{}:{}:{}:{}",
        annotation.process.pid, annotation.process.start, annotation.port, annotation.origin
    );
    MenuAnnotation {
        origin: annotation.origin.clone(),
        title: annotation.title.clone(),
        blocks: annotation
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| project_block(block, &format!("{prefix}:{index}"), secrets))
            .collect(),
        expires_at: annotation.expires_at,
    }
}

fn project_block(block: &AnnotationBlock, id: &str, secrets: &mut Projection<'_>) -> PanelBlock {
    match block {
        AnnotationBlock::Text(text) => PanelBlock::Text {
            value: text.clone(),
        },
        AnnotationBlock::Kv(items) => PanelBlock::Kv {
            rows: items.iter().map(|entry| entry.to_vec()).collect(),
        },
        AnnotationBlock::Table {
            columns,
            rows,
            secret_columns,
        } => PanelBlock::Table {
            columns: columns.clone(),
            rows: rows
                .iter()
                .enumerate()
                .map(|(row, cells)| {
                    cells
                        .iter()
                        .zip(columns)
                        .enumerate()
                        .map(|(column, (value, heading))| {
                            if secret_columns.contains(heading) {
                                PanelCell::Hidden {
                                    id: secrets.hide(format!("{id}:{row}:{column}"), value),
                                }
                            } else {
                                PanelCell::Text {
                                    value: value.clone(),
                                }
                            }
                        })
                        .collect()
                })
                .collect(),
        },
        AnnotationBlock::Link { label, url } => PanelBlock::Link {
            label: label.clone(),
            url: url.clone(),
        },
        AnnotationBlock::Badge { text, tone } => PanelBlock::Badge {
            text: text.clone(),
            tone: match tone {
                Tone::Info => PanelTone::Info,
                Tone::Ok => PanelTone::Ok,
                Tone::Warn => PanelTone::Warn,
                Tone::Error => PanelTone::Error,
            },
        },
        AnnotationBlock::Secret { label, value } => PanelBlock::Secret {
            label: label.clone(),
            id: secrets.hide(id.into(), value),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portinel_core::{Category, Listener, ProcessId, Protocol, SnapshotListener};
    use portinel_daemon::AnnotationRequest;
    use serde_json::json;

    #[test]
    fn rows_get_their_annotations_with_secret_handles() {
        let snapshot = Snapshot {
            no_project: vec![SnapshotListener {
                listener: Listener {
                    port: 3000,
                    protocol: Protocol::Tcp,
                    addresses: vec![],
                    process: ProcessId { pid: 10, start: 1 },
                },
                process: None,
                category: Category::Development,
                http: None,
                container: None,
            }],
            ..Snapshot::default()
        };
        let store = AnnotationStore::default();
        let blocks = json!([{"type": "secret", "label": "Token", "value": "fixture-hidden"}]);
        store
            .annotate(
                &AnnotationRequest {
                    origin: "Claude Code",
                    port: 3000,
                    title: "Search",
                    blocks: &blocks,
                    ttl_seconds: None,
                },
                &snapshot,
            )
            .unwrap();
        let mut menu = MenuState {
            snapshot: Some((&snapshot).into()),
            scan_failed: false,
        };
        let mut secrets = AnnotationSecrets::default();
        decorate(&mut menu, &store, Some(&snapshot), &mut secrets);
        let annotation = &menu.snapshot.as_ref().unwrap().no_project[0].annotations[0];
        assert_eq!(annotation.origin, "Claude Code");
        assert!(!format!("{annotation:?}").contains("fixture-hidden"));
        let PanelBlock::Secret { id, .. } = &annotation.blocks[0] else {
            panic!("expected a secret block");
        };
        assert_eq!(secrets.reveal(id).as_deref(), Some("fixture-hidden"));

        let first = id.clone();
        decorate(&mut menu, &store, Some(&snapshot), &mut secrets);
        let annotation = &menu.snapshot.as_ref().unwrap().no_project[0].annotations[0];
        assert!(matches!(&annotation.blocks[0], PanelBlock::Secret { id, .. } if *id == first));

        store.clear("Claude Code", 3000);
        decorate(&mut menu, &store, Some(&snapshot), &mut secrets);
        assert_eq!(menu.snapshot.unwrap().no_project[0].annotations.len(), 0);
        assert_eq!(secrets.reveal(&first), None);
    }
}
