//! Listener classification from process and project metadata (design, section 4).

use std::path::Path;

use crate::model::{Category, ProcessInfo, Project};

/// Classifies a listener from its owning process and resolved project, if known.
///
/// Set `signed_by_apple` only when the process's Apple signature has been verified.
/// System rules take precedence over development rules. This function uses only
/// the supplied metadata.
#[must_use]
pub fn classify_process(
    process: &ProcessInfo,
    project: Option<&Project>,
    signed_by_apple: bool,
) -> Category {
    let executable = process.executable.as_deref();
    if signed_by_apple
        || executable.is_some_and(is_system_executable)
        || (process.uid == Some(0) && project.is_none())
    {
        return Category::System;
    }

    if project.is_some()
        || is_development_name(&process.name)
        || executable.is_some_and(is_development_executable)
    {
        return Category::Development;
    }

    Category::NoProject
}

fn is_system_executable(path: &Path) -> bool {
    ["/System", "/usr/libexec", "/usr/sbin"]
        .iter()
        .any(|directory| path.starts_with(directory))
}

fn is_development_executable(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_development_name)
        || path.parent().is_some_and(|parent| {
            parent
                .components()
                .any(|component| component.as_os_str() == "target")
        })
}

fn is_development_name(name: &str) -> bool {
    const KNOWN_NAMES: &[&str] = &[
        "node",
        "bun",
        "deno",
        "python",
        "ruby",
        "java",
        "dotnet",
        // Port holders for Docker Desktop and OrbStack.
        "com.docker.backend",
        "vpnkit",
        "orbstack",
    ];
    let lowercase = name.to_ascii_lowercase();
    let name = lowercase.strip_suffix(".exe").unwrap_or(&lowercase);
    KNOWN_NAMES.contains(&name)
        || name.strip_prefix("python").is_some_and(|version| {
            version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CommandLine, ProcessId};

    fn process() -> ProcessInfo {
        ProcessInfo {
            id: ProcessId { pid: 42, start: 1 },
            name: "server".into(),
            executable: None,
            command_line: CommandLine::default(),
            cwd: None,
            uid: Some(501),
        }
    }

    fn project() -> Project {
        Project {
            root: "/work/my-app".into(),
            name: "my-app".into(),
            branch: None,
        }
    }

    #[test]
    fn system_directories_take_precedence_over_a_project_and_runtime() {
        for executable in [
            "/System/Library/Services/Node",
            "/usr/libexec/Node",
            "/usr/sbin/Node",
        ] {
            let process = ProcessInfo {
                executable: Some(executable.into()),
                ..process()
            };
            assert_eq!(
                classify_process(&process, Some(&project()), false),
                Category::System,
                "{executable}"
            );
        }
    }

    #[test]
    fn an_apple_signature_takes_precedence_over_a_project() {
        assert_eq!(
            classify_process(&process(), Some(&project()), true),
            Category::System
        );
    }

    #[test]
    fn root_without_a_project_is_system_even_for_a_known_runtime() {
        let process = ProcessInfo {
            name: "node".into(),
            uid: Some(0),
            ..process()
        };
        assert_eq!(classify_process(&process, None, false), Category::System);
    }

    #[test]
    fn a_project_is_development_for_regular_root_and_unknown_owners() {
        for uid in [Some(501), Some(0), None] {
            let process = ProcessInfo { uid, ..process() };
            assert_eq!(
                classify_process(&process, Some(&project()), false),
                Category::Development,
                "owner UID {uid:?}"
            );
        }
    }

    #[test]
    fn matches_known_runtime_process_names_without_regard_to_case() {
        for name in ["Node", "BUN", "Deno", "Python", "RuBy", "Java", "DotNet"] {
            let process = ProcessInfo {
                name: name.into(),
                ..process()
            };
            assert_eq!(
                classify_process(&process, None, false),
                Category::Development,
                "{name}"
            );
        }
    }

    #[test]
    fn matches_runtime_executables_by_filename() {
        for executable in [
            "/tools/Python.app/Contents/MacOS/PYTHON",
            "/usr/bin/python3",
            "/usr/bin/Python3.12",
            "C:/Tools/Node.EXE",
        ] {
            let process = ProcessInfo {
                executable: Some(executable.into()),
                ..process()
            };
            assert_eq!(
                classify_process(&process, None, false),
                Category::Development,
                "{executable}"
            );
        }
    }

    #[test]
    fn a_binary_below_a_target_directory_is_development() {
        let process = ProcessInfo {
            executable: Some("/work/my-app/target/debug/server".into()),
            ..process()
        };
        assert_eq!(
            classify_process(&process, None, false),
            Category::Development
        );
    }

    #[test]
    fn docker_desktop_and_orbstack_port_holders_are_development() {
        for name in ["com.docker.backend", "vpnkit", "OrbStack"] {
            let process = ProcessInfo {
                name: name.into(),
                ..process()
            };
            assert_eq!(
                classify_process(&process, None, false),
                Category::Development,
                "{name}"
            );
        }
        let process = ProcessInfo {
            executable: Some("/Applications/Docker.app/Contents/MacOS/com.docker.backend".into()),
            ..process()
        };
        assert_eq!(
            classify_process(&process, None, false),
            Category::Development
        );
    }

    #[test]
    fn similar_paths_and_names_do_not_match() {
        for (name, executable) in [
            ("node-helper", "/SystemTools/node-helper"),
            ("python-config", "/usr/libexec-tools/python3.12-config"),
            ("com.docker.backend-helper", "/usr/sbin-tools/server"),
            ("server", "/work/my-app/target-tools/server"),
            ("server", "/work/my-app/target"),
            ("server", "/work/node/server"),
        ] {
            let process = ProcessInfo {
                name: name.into(),
                executable: Some(executable.into()),
                ..process()
            };
            assert_eq!(
                classify_process(&process, None, false),
                Category::NoProject,
                "{name} at {executable}"
            );
        }
    }

    #[test]
    fn unknown_process_metadata_without_a_project_is_no_project() {
        let process = ProcessInfo {
            name: String::new(),
            uid: None,
            ..process()
        };
        assert_eq!(classify_process(&process, None, false), Category::NoProject);
    }
}
