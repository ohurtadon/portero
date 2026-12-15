//! Favorite ports: local app state, never reachable from the CLI, the socket or MCP.
//!
//! A favorite is the pair of a **scope** (the project it belongs to) and a **port**. The scope is
//! the canonical Git repository root for a project, the group id for containers outside a
//! repository, or one fixed value for listeners with no project. The process is not part of the
//! key, so a favorite survives restarting the server. Favorites grant no trust and run nothing.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

/// Largest favorites file the app reads.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Most favorites kept, so a damaged file cannot grow the list without bound.
const MAX_FAVORITES: usize = 500;
const FILE_VERSION: u32 = 1;
const NO_PROJECT_SCOPE: &str = "no-project";

/// Scope of listeners that do not belong to any project.
#[uniffi::export]
#[must_use]
pub fn favorite_scope_no_project() -> String {
    NO_PROJECT_SCOPE.into()
}

/// Scope of a Git project. The root is canonicalized so a manifest or a symlinked path does not
/// split one project in two; an unreadable path keeps its given spelling.
#[must_use]
pub fn project_scope(root: &str) -> String {
    let root = Path::new(root)
        .canonicalize()
        .ok()
        .and_then(|path| path.into_os_string().into_string().ok())
        .unwrap_or_else(|| root.to_owned());
    format!("project:{root}")
}

/// Scope of a container group outside any repository.
#[must_use]
pub fn docker_scope(group_id: &str) -> String {
    format!("docker:{group_id}")
}

/// One favorite, or one live listener when it is passed to [`FavoriteStore::sync`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct FavoritePort {
    /// Project scope. Together with `port` it is the identity of the favorite.
    pub scope: String,
    /// Local TCP port.
    pub port: u16,
    /// Project name as last seen, to show a closed favorite under its project.
    pub project: String,
    /// Process or container name as last seen, for display.
    pub label: Option<String>,
    /// Name of the process that held the port as last seen. It differs from `label` for a
    /// container, and is what the ignored-processes setting matches.
    #[serde(default)]
    pub process: Option<String>,
}

impl FavoritePort {
    fn same_key(&self, other: &Self) -> bool {
        self.scope == other.scope && self.port == other.port
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FavoritesFile {
    version: u32,
    favorites: Vec<FavoritePort>,
}

/// The persisted favorites of this app. Not connected to the daemon, the socket or MCP.
#[derive(uniffi::Object)]
pub struct FavoriteStore {
    path: Option<PathBuf>,
    favorites: Mutex<Vec<FavoritePort>>,
}

impl FavoriteStore {
    /// Opens the store at `path`. A missing, oversized or damaged file starts empty.
    pub(crate) fn open(path: Option<PathBuf>) -> Self {
        let favorites = path
            .as_deref()
            .and_then(|path| read_file(path).ok())
            .unwrap_or_default();
        Self {
            path,
            favorites: Mutex::new(favorites),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<FavoritePort>> {
        self.favorites
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn persist(&self, favorites: &[FavoritePort]) -> bool {
        match &self.path {
            Some(path) => write_file(path, favorites).is_ok(),
            None => false,
        }
    }
}

#[uniffi::export]
impl FavoriteStore {
    /// Opens the favorites in the app's own folder.
    #[uniffi::constructor]
    #[must_use]
    pub fn local() -> Self {
        let path = if cfg!(target_os = "macos") {
            std::env::home_dir()
                .map(|home| home.join("Library/Application Support/Portinel/favorites.json"))
        } else {
            None
        };
        Self::open(path)
    }

    /// Every favorite, in the order they were added.
    pub fn favorites(&self) -> Vec<FavoritePort> {
        self.lock().clone()
    }

    /// Marks or unmarks a favorite. Returns whether the change was saved to disk.
    pub fn set_favorite(&self, favorite: FavoritePort, on: bool) -> bool {
        let mut favorites = self.lock();
        let position = favorites.iter().position(|known| known.same_key(&favorite));
        match (position, on) {
            (None, true) if favorites.len() < MAX_FAVORITES => favorites.push(favorite),
            (Some(index), true) => favorites[index] = favorite,
            (Some(index), false) => {
                favorites.remove(index);
            }
            _ => return true,
        }
        self.persist(&favorites)
    }

    /// Refreshes the last seen names of favorites that are listening now and returns the favorites
    /// that are **closed**: the ones with no listener in `live`. Ports that are not favorites and
    /// are closed are not remembered, so they leave the list.
    ///
    /// A listener hidden by the user's ignore settings is missing from `live` without being closed,
    /// so a favorite on an ignored port, or last seen under an ignored process name (compared
    /// without ASCII case sensitivity, like the scan does), is not reported as closed.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes records by value"
    )]
    pub fn sync(
        &self,
        live: Vec<FavoritePort>,
        ignored_ports: Vec<u16>,
        ignored_processes: Vec<String>,
    ) -> Vec<FavoritePort> {
        let mut favorites = self.lock();
        let mut changed = false;
        let mut closed = Vec::new();
        for favorite in favorites.iter_mut() {
            match live.iter().find(|seen| seen.same_key(favorite)) {
                Some(seen) => {
                    if seen != favorite {
                        *favorite = seen.clone();
                        changed = true;
                    }
                }
                None if hidden_by_settings(favorite, &ignored_ports, &ignored_processes) => {}
                None => closed.push(favorite.clone()),
            }
        }
        if changed {
            self.persist(&favorites);
        }
        closed
    }
}

fn hidden_by_settings(favorite: &FavoritePort, ports: &[u16], processes: &[String]) -> bool {
    ports.contains(&favorite.port)
        || favorite.process.as_deref().is_some_and(|name| {
            processes
                .iter()
                .any(|process| process.eq_ignore_ascii_case(name))
        })
}

fn read_file(path: &Path) -> io::Result<Vec<FavoritePort>> {
    let mut input = Vec::new();
    fs::File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut input)?;
    if input.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::other("favorites file exceeds size limit"));
    }
    let file: FavoritesFile =
        serde_json::from_slice(&input).map_err(|_| io::Error::other("invalid favorites file"))?;
    if file.version != FILE_VERSION {
        return Err(io::Error::other("unsupported favorites version"));
    }
    let mut favorites: Vec<FavoritePort> = Vec::new();
    for favorite in file.favorites {
        if favorites.len() < MAX_FAVORITES
            && !favorites.iter().any(|known| known.same_key(&favorite))
        {
            favorites.push(favorite);
        }
    }
    Ok(favorites)
}

fn write_file(path: &Path, favorites: &[FavoritePort]) -> io::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("favorites path has no folder"))?;
    let mut builder = fs::DirBuilder::new();
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(directory)?;
    let temp = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(
        temp.as_file(),
        &FavoritesFile {
            version: FILE_VERSION,
            favorites: favorites.to_vec(),
        },
    )
    .map_err(|_| io::Error::other("could not encode favorites"))?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn favorite(scope: &str, port: u16) -> FavoritePort {
        FavoritePort {
            scope: scope.into(),
            port,
            project: "my-app".into(),
            label: Some("node".into()),
            process: Some("node".into()),
        }
    }

    fn none() -> Vec<FavoritePort> {
        Vec::new()
    }

    fn store(directory: &Path) -> FavoriteStore {
        FavoriteStore::open(Some(directory.join("favorites.json")))
    }

    #[test]
    fn the_key_is_project_and_port_together() {
        let directory = tempfile::tempdir().unwrap();
        let store = store(directory.path());
        assert!(store.set_favorite(favorite("project:/work/a", 3000), true));

        // The same port in another project is another entry, and so is another port.
        assert!(store.set_favorite(favorite("project:/work/b", 3000), true));
        assert!(store.set_favorite(favorite("project:/work/a", 3001), true));
        assert_eq!(store.favorites().len(), 3);

        // Unmarking one leaves the others.
        assert!(store.set_favorite(favorite("project:/work/a", 3000), false));
        let left: Vec<_> = store
            .favorites()
            .into_iter()
            .map(|f| (f.scope, f.port))
            .collect();
        assert_eq!(
            left,
            [
                ("project:/work/b".to_owned(), 3000),
                ("project:/work/a".to_owned(), 3001)
            ]
        );
    }

    #[test]
    fn marking_twice_keeps_one_entry_and_the_newest_names() {
        let directory = tempfile::tempdir().unwrap();
        let store = store(directory.path());
        store.set_favorite(favorite("no-project", 8080), true);
        let mut renamed = favorite("no-project", 8080);
        renamed.label = Some("python3".into());
        store.set_favorite(renamed.clone(), true);
        assert_eq!(store.favorites(), [renamed]);
        // Unmarking something that is not a favorite changes nothing.
        assert!(store.set_favorite(favorite("no-project", 9), false));
        assert_eq!(store.favorites().len(), 1);
    }

    #[test]
    fn favorites_survive_a_restart() {
        let directory = tempfile::tempdir().unwrap();
        {
            let store = store(directory.path());
            store.set_favorite(favorite("project:/work/a", 3000), true);
            store.set_favorite(favorite("docker:desktop:shop", 5432), true);
        }
        let reopened = self::store(directory.path());
        let keys: Vec<_> = reopened
            .favorites()
            .into_iter()
            .map(|f| (f.scope, f.port))
            .collect();
        assert_eq!(
            keys,
            [
                ("project:/work/a".to_owned(), 3000),
                ("docker:desktop:shop".to_owned(), 5432)
            ]
        );

        reopened.set_favorite(favorite("project:/work/a", 3000), false);
        assert_eq!(self::store(directory.path()).favorites().len(), 1);
    }

    #[test]
    fn the_file_and_its_new_folder_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("Portinel");
        let store = FavoriteStore::open(Some(folder.join("favorites.json")));
        assert!(store.set_favorite(favorite("no-project", 3000), true));
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(mode(&folder.join("favorites.json")), 0o600);
    }

    #[test]
    fn a_missing_damaged_or_oversized_file_starts_empty() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("favorites.json");
        assert_eq!(FavoriteStore::open(Some(path.clone())).favorites(), none());

        fs::write(&path, b"not json").unwrap();
        assert_eq!(FavoriteStore::open(Some(path.clone())).favorites(), none());

        fs::write(&path, br#"{"version":2,"favorites":[]}"#).unwrap();
        assert_eq!(FavoriteStore::open(Some(path.clone())).favorites(), none());

        fs::write(
            &path,
            vec![b' '; usize::try_from(MAX_FILE_BYTES + 1).unwrap()],
        )
        .unwrap();
        assert_eq!(FavoriteStore::open(Some(path)).favorites(), none());
    }

    #[test]
    fn a_file_with_duplicates_loads_each_key_once() {
        let directory = tempfile::tempdir().unwrap();
        let one = favorite("project:/work/a", 3000);
        let file = FavoritesFile {
            version: FILE_VERSION,
            favorites: vec![one.clone(), one.clone()],
        };
        let path = directory.path().join("favorites.json");
        fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        assert_eq!(FavoriteStore::open(Some(path)).favorites(), [one]);
    }

    #[test]
    fn a_store_without_a_folder_works_in_memory_and_reports_it_cannot_save() {
        let store = FavoriteStore::open(None);
        assert!(!store.set_favorite(favorite("no-project", 3000), true));
        assert_eq!(store.favorites().len(), 1);
    }

    #[test]
    fn the_list_has_a_ceiling() {
        let store = FavoriteStore::open(None);
        for port in 0..=u16::try_from(MAX_FAVORITES).unwrap() {
            store.set_favorite(favorite("no-project", port), true);
        }
        assert_eq!(store.favorites().len(), MAX_FAVORITES);
    }

    #[test]
    fn closed_ports_leave_the_list_unless_they_are_favorites() {
        let directory = tempfile::tempdir().unwrap();
        let store = store(directory.path());
        store.set_favorite(favorite("project:/work/a", 3000), true);

        // Port 3000 (favorite) and 4000 (not) are both closed. Only the favorite is reported
        // as closed; the other has no place to appear.
        let closed = store.sync(Vec::new(), Vec::new(), Vec::new());
        assert_eq!(closed, [favorite("project:/work/a", 3000)]);

        // The favorite listens again: nothing is closed any more.
        assert_eq!(
            store.sync(
                vec![favorite("project:/work/a", 3000)],
                Vec::new(),
                Vec::new()
            ),
            none()
        );

        // The same port number in another project does not keep the favorite open.
        let closed = store.sync(
            vec![favorite("project:/work/b", 3000)],
            Vec::new(),
            Vec::new(),
        );
        assert_eq!(closed, [favorite("project:/work/a", 3000)]);
    }

    #[test]
    fn a_favorite_hidden_by_ignore_settings_is_not_reported_closed() {
        let store = FavoriteStore::open(None);
        store.set_favorite(favorite("project:/work/a", 3000), true);
        store.set_favorite(favorite("project:/work/a", 4000), true);

        // Port 3000 is ignored, and the process of 4000 is `node`, which is ignored in any case.
        let closed = store.sync(Vec::new(), vec![3000], vec!["NODE".into()]);
        assert_eq!(closed, none());

        // Without the settings both are closed again.
        assert_eq!(store.sync(Vec::new(), Vec::new(), Vec::new()).len(), 2);
        // A container favorite is matched by the host process, not by the container name.
        let mut container = favorite("docker:desktop:shop", 5432);
        container.label = Some("shop-db-1".into());
        container.process = Some("com.docker.backend".into());
        store.set_favorite(container, true);
        let closed = store.sync(Vec::new(), Vec::new(), vec!["Com.Docker.Backend".into()]);
        assert_eq!(closed.len(), 2);
        assert!(closed.iter().all(|f| f.scope != "docker:desktop:shop"));
        // A container whose name equals an ignored process name is not hidden by it.
        assert_eq!(
            store
                .sync(Vec::new(), Vec::new(), vec!["shop-db-1".into()])
                .len(),
            3
        );
        // A different process name does not hide it.
        assert_eq!(
            store
                .sync(Vec::new(), Vec::new(), vec!["vite".into()])
                .len(),
            3
        );
    }

    #[test]
    fn a_live_favorite_refreshes_its_last_seen_names_on_disk() {
        let directory = tempfile::tempdir().unwrap();
        let store = store(directory.path());
        store.set_favorite(favorite("project:/work/a", 3000), true);

        let mut seen = favorite("project:/work/a", 3000);
        seen.project = "renamed".into();
        seen.label = Some("vite".into());
        assert_eq!(
            store.sync(vec![seen.clone()], Vec::new(), Vec::new()),
            none()
        );
        assert_eq!(self::store(directory.path()).favorites(), [seen]);

        // When it closes, the closed row uses the last seen names.
        let closed = store.sync(Vec::new(), Vec::new(), Vec::new());
        assert_eq!(closed[0].label.as_deref(), Some("vite"));
        assert_eq!(closed[0].project, "renamed");
    }

    #[test]
    fn scopes_separate_projects_containers_and_no_project() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().to_str().unwrap();
        assert!(project_scope(root).starts_with("project:"));
        assert_ne!(project_scope(root), docker_scope("desktop:shop"));
        assert_ne!(project_scope(root), favorite_scope_no_project());
        // A path that cannot be resolved keeps its spelling.
        assert_eq!(project_scope("/no/such/folder"), "project:/no/such/folder");
    }

    #[test]
    fn a_symlinked_path_is_the_same_project() {
        let directory = tempfile::tempdir().unwrap();
        let real = directory.path().join("repo");
        fs::create_dir(&real).unwrap();
        let link = directory.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(
            project_scope(real.to_str().unwrap()),
            project_scope(link.to_str().unwrap())
        );
    }
}
