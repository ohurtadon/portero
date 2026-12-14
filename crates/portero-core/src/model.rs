//! The model shared by every layer: listeners, processes, projects and categories.

use std::fmt;
use std::net::IpAddr;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Identity of a process: its PID plus its start time.
///
/// A PID can be reused once its process exits; the start time tells the two apart (design, section 4).
/// The start time is in whole seconds since the Unix epoch: macOS hands out PIDs sequentially, so in
/// practice a PID is not reused within the same second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProcessId {
    /// Process ID.
    pub pid: u32,
    /// Start time, in seconds since the Unix epoch.
    pub start: u64,
}

/// Transport protocol of a listening socket. v1 only detects TCP (decision D6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Protocol {
    /// TCP socket in the `LISTEN` state.
    Tcp,
}

/// A port some process listens on.
///
/// A process that binds the same port on several addresses (for example `0.0.0.0` and `::`) is one
/// listener with several addresses.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Listener {
    /// Port number.
    pub port: u16,
    /// Transport protocol.
    pub protocol: Protocol,
    /// Local addresses the port is bound on, sorted and without duplicates.
    pub addresses: Vec<IpAddr>,
    /// The process holding the socket.
    pub process: ProcessId,
}

/// What is known about a process that holds a listener.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessInfo {
    /// Identity of the process.
    pub id: ProcessId,
    /// Process name as the system reports it.
    pub name: String,
    /// Path of the executable, when it can be read.
    pub executable: Option<PathBuf>,
    /// Raw command line. It may carry secrets, so it is never serialized nor printed by `Debug`
    /// (see [`CommandLine`]).
    #[serde(skip)]
    pub command_line: CommandLine,
    /// Working directory, when it can be read.
    pub cwd: Option<PathBuf>,
    /// Real user ID of the owner, when it can be read.
    pub uid: Option<u32>,
}

/// A raw command line, argument by argument.
///
/// It may carry secrets (`--token=…`), so it never leaves the core as is: it is not serialized, and its
/// `Debug` output only says how many arguments it has. Anything shown to the user or an agent must use the
/// masked form (design, section 8).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CommandLine(Vec<String>);

impl CommandLine {
    /// The raw arguments. Use [`Self::masked_arguments`] for display or export.
    #[must_use]
    pub fn as_slice(&self) -> &[String] {
        &self.0
    }

    /// Returns an argument list with values for common sensitive option names redacted.
    ///
    /// Recognizes `token`, `key`, `secret`, and `password` as name components regardless of case.
    /// Handles inline assignments and flags that take a separate value. Other arguments retain
    /// their original spelling and order.
    #[must_use]
    pub fn masked_arguments(&self) -> Vec<String> {
        crate::masking::mask_arguments(&self.0)
    }

    /// Returns raw sensitive argument literals for redacting captured process output.
    /// The values are private and must stay out of display, exports and logs.
    pub fn sensitive_argument_literals(&self) -> impl Iterator<Item = &str> {
        crate::masking::sensitive_literals(&self.0)
    }

    /// Number of arguments.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are no arguments (the command line could not be read).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<Vec<String>> for CommandLine {
    fn from(arguments: Vec<String>) -> Self {
        Self(arguments)
    }
}

impl fmt::Debug for CommandLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CommandLine(<redacted, {} args>)", self.0.len())
    }
}

/// A git repository that groups listeners.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Project {
    /// Root of the repository (the folder that holds `.git`).
    pub root: PathBuf,
    /// Display name: the manifest's name or, without one, the root folder's name.
    pub name: String,
    /// Current branch; `None` when `HEAD` is detached, unreadable or malformed.
    pub branch: Option<String>,
}

/// How a listener is classified (design, section 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// macOS's own listeners.
    System,
    /// Development servers: in a project, a known runtime, or Docker.
    Development,
    /// Everything else.
    NoProject,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn process() -> ProcessInfo {
        ProcessInfo {
            id: ProcessId {
                pid: 4242,
                start: 1_700_000_000,
            },
            name: "node".into(),
            executable: Some("/usr/local/bin/node".into()),
            command_line: vec!["node".into(), "server.js".into(), "--token=s3cr3t".into()].into(),
            cwd: Some("/work/my-app".into()),
            uid: Some(501),
        }
    }

    #[test]
    fn command_line_is_never_serialized() {
        let value = serde_json::to_value(process()).unwrap();
        assert!(value.get("command_line").is_none());
        assert!(!value.to_string().contains("s3cr3t"));
    }

    #[test]
    fn command_line_is_never_printed_by_debug() {
        let process = process();
        let printed = format!("{process:?} {:?}", process.command_line);
        assert!(!printed.contains("s3cr3t"), "{printed}");
        assert!(printed.contains("<redacted, 3 args>"));
        assert_eq!(process.command_line.as_slice()[2], "--token=s3cr3t");
    }

    #[test]
    fn process_info_round_trips_without_the_command_line() {
        let original = process();
        let back: ProcessInfo =
            serde_json::from_value(serde_json::to_value(&original).unwrap()).unwrap();
        assert_eq!(
            back,
            ProcessInfo {
                command_line: CommandLine::default(),
                ..original
            }
        );
    }

    #[test]
    fn listener_json_shape() {
        let listener = Listener {
            port: 3000,
            protocol: Protocol::Tcp,
            addresses: vec!["127.0.0.1".parse().unwrap(), "::1".parse().unwrap()],
            process: ProcessId {
                pid: 4242,
                start: 1_700_000_000,
            },
        };
        assert_eq!(
            serde_json::to_value(&listener).unwrap(),
            json!({
                "port": 3000,
                "protocol": "tcp",
                "addresses": ["127.0.0.1", "::1"],
                "process": { "pid": 4242, "start": 1_700_000_000u64 }
            })
        );
    }

    #[test]
    fn category_and_project_json_shape() {
        assert_eq!(
            serde_json::to_value(Category::NoProject).unwrap(),
            json!("no_project")
        );
        assert_eq!(
            serde_json::to_value(Category::System).unwrap(),
            json!("system")
        );
        let project = Project {
            root: "/work/my-app".into(),
            name: "my-app".into(),
            branch: None,
        };
        assert_eq!(
            serde_json::to_value(project).unwrap(),
            json!({ "root": "/work/my-app", "name": "my-app", "branch": null })
        );
    }

    #[test]
    fn same_pid_with_another_start_is_another_process() {
        let first = ProcessId { pid: 100, start: 1 };
        let reused = ProcessId { pid: 100, start: 2 };
        assert_ne!(first, reused);
    }
}
