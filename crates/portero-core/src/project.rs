//! Project root and branch detection from local Git metadata.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::model::Project;

/// Finds the nearest Git project containing `cwd` and names it after its root directory.
///
/// A `.git` directory or a worktree or submodule's `.git` file supplies the location of `HEAD`.
/// A detached, unreadable or malformed `HEAD` leaves the branch unknown. Returns `None` if
/// the working directory cannot be resolved or no ancestor has a `.git` entry.
#[must_use]
pub fn resolve_project(cwd: &Path) -> Option<Project> {
    let cwd = cwd.canonicalize().ok()?;
    for root in cwd.ancestors() {
        let git = root.join(".git");
        if fs::symlink_metadata(&git).is_ok() {
            let name = root.file_name().unwrap_or(root.as_os_str());
            return Some(Project {
                root: root.to_path_buf(),
                name: name.to_string_lossy().into_owned(),
                branch: git_dir(root, git).and_then(|dir| read_branch(&dir.join("HEAD"))),
            });
        }
    }
    None
}

fn git_dir(root: &Path, git: PathBuf) -> Option<PathBuf> {
    if git.is_dir() {
        return Some(git);
    }
    let contents = read_metadata_file(&git)?;
    let path = contents
        .trim_end_matches(['\r', '\n'])
        .strip_prefix("gitdir: ")?;
    (!path.is_empty()).then(|| root.join(path))
}

fn read_branch(head: &Path) -> Option<String> {
    let contents = read_metadata_file(head)?;
    let branch = contents
        .trim_end_matches(['\r', '\n'])
        .strip_prefix("ref: refs/heads/")?;
    // Ref names cannot contain spaces or control characters.
    (!branch.is_empty() && !branch.bytes().any(|b| b == b' ' || b.is_ascii_control()))
        .then(|| branch.to_owned())
}

fn read_metadata_file(path: &Path) -> Option<String> {
    // These files hold one path or ref. Bound reads from untrusted repositories.
    const MAX_METADATA_BYTES: u64 = 64 * 1024;
    if !path.is_file() {
        return None;
    }
    let mut contents = String::new();
    let size = File::open(path)
        .ok()?
        .take(MAX_METADATA_BYTES + 1)
        .read_to_string(&mut contents)
        .ok()?;
    (size as u64 <= MAX_METADATA_BYTES).then_some(contents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            loop {
                let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir()
                    .join(format!("portero-project-{}-{sequence}", std::process::id()));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                    Err(error) => panic!("cannot create temporary directory: {error}"),
                }
            }
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fixture() -> (TempDir, PathBuf) {
        let temp = TempDir::new();
        let root = temp.path().canonicalize().unwrap().join("my-app");
        fs::create_dir(&root).unwrap();
        (temp, root)
    }

    fn write_head(git_dir: &Path, head: &str) {
        fs::create_dir_all(git_dir).unwrap();
        fs::write(git_dir.join("HEAD"), head).unwrap();
    }

    #[test]
    fn resolves_root_name_and_branch() {
        let (_temp, root) = fixture();
        write_head(&root.join(".git"), "ref: refs/heads/main\n");

        assert_eq!(
            resolve_project(&root),
            Some(Project {
                root: root.clone(),
                name: "my-app".into(),
                branch: Some("main".into()),
            })
        );
    }

    #[test]
    fn preserves_slashes_in_branch_names() {
        let (_temp, root) = fixture();
        write_head(&root.join(".git"), "ref: refs/heads/feature/search\r\n");

        assert_eq!(
            resolve_project(&root).unwrap().branch.as_deref(),
            Some("feature/search")
        );
    }

    #[test]
    fn detached_head_keeps_the_project_without_a_branch() {
        let (_temp, root) = fixture();
        write_head(
            &root.join(".git"),
            "0123456789abcdef0123456789abcdef01234567\n",
        );

        assert_eq!(resolve_project(&root).unwrap().branch, None);
    }

    #[test]
    fn finds_a_project_from_a_deep_subdirectory() {
        let (_temp, root) = fixture();
        write_head(&root.join(".git"), "ref: refs/heads/main\n");
        let cwd = root.join("packages/web/src");
        fs::create_dir_all(&cwd).unwrap();

        assert_eq!(resolve_project(&cwd).unwrap().root, root);
    }

    #[test]
    fn resolves_an_absolute_worktree_gitdir() {
        let (temp, root) = fixture();
        let git_dir = temp.path().join("main-checkout/.git/worktrees/my-app");
        write_head(&git_dir, "ref: refs/heads/feature/search\n");
        fs::write(
            root.join(".git"),
            format!("gitdir: {}\n", git_dir.display()),
        )
        .unwrap();

        let project = resolve_project(&root).unwrap();
        assert_eq!(project.root, root);
        assert_eq!(project.name, "my-app");
        assert_eq!(project.branch.as_deref(), Some("feature/search"));
    }

    #[test]
    fn resolves_a_worktree_gitdir_relative_to_the_git_file() {
        let (temp, root) = fixture();
        let git_dir = temp.path().join("main checkout/.git/worktrees/my-app");
        write_head(&git_dir, "ref: refs/heads/feature/search\n");
        fs::write(
            root.join(".git"),
            "gitdir: ../main checkout/.git/worktrees/my-app\r\n",
        )
        .unwrap();
        let cwd = root.join("src");
        fs::create_dir(&cwd).unwrap();

        let project = resolve_project(&cwd).unwrap();
        assert_eq!(project.root, root);
        assert_eq!(project.branch.as_deref(), Some("feature/search"));
    }

    #[test]
    fn prefers_the_nearest_repository_for_a_submodule() {
        let (_temp, root) = fixture();
        write_head(&root.join(".git"), "ref: refs/heads/main\n");
        write_head(&root.join(".git/modules/lib"), "ref: refs/heads/stable\n");
        let submodule = root.join("vendor/lib");
        let cwd = submodule.join("src");
        fs::create_dir_all(&cwd).unwrap();
        fs::write(submodule.join(".git"), "gitdir: ../../.git/modules/lib\n").unwrap();

        let project = resolve_project(&cwd).unwrap();
        assert_eq!(project.root, submodule);
        assert_eq!(project.name, "lib");
        assert_eq!(project.branch.as_deref(), Some("stable"));
    }

    #[test]
    fn returns_none_outside_a_repository() {
        let (_temp, root) = fixture();

        assert_eq!(resolve_project(&root), None);
    }

    #[test]
    fn malformed_head_keeps_the_project_without_a_branch() {
        let (_temp, root) = fixture();
        for head in [
            "ref: refs/tags/v1\n",
            "ref: refs/heads/\n",
            "ref: refs/heads/main\nref: refs/heads/other\n",
            "ref: refs/heads/main extra\n",
        ] {
            write_head(&root.join(".git"), head);
            assert_eq!(resolve_project(&root).unwrap().branch, None, "{head:?}");
        }
    }

    #[test]
    fn unreadable_head_keeps_the_project_without_a_branch() {
        let (_temp, root) = fixture();
        fs::create_dir_all(root.join(".git/HEAD")).unwrap();

        assert_eq!(resolve_project(&root).unwrap().branch, None);
    }

    #[test]
    fn missing_gitdir_keeps_the_nearest_project_without_a_branch() {
        let (_temp, root) = fixture();
        write_head(&root.join(".git"), "ref: refs/heads/main\n");
        let nested = root.join("nested");
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join(".git"), "gitdir: ../missing.git\n").unwrap();

        let project = resolve_project(&nested).unwrap();
        assert_eq!(project.root, nested);
        assert_eq!(project.branch, None);
    }
}
