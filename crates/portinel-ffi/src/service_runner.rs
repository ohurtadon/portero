use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Child;

use crate::service_control::ServiceError;
use crate::service_logs::{LogAction, capture};

pub(crate) struct ApprovedService {
    pub repository: PathBuf,
    pub id: String,
    pub directory: PathBuf,
    pub start: Vec<String>,
    pub stop: Option<Vec<String>>,
    pub env: BTreeMap<String, String>,
    pub redactions: BTreeSet<String>,
    pub panel_sources: BTreeSet<PathBuf>,
    pub stack: bool,
    pub requires: Vec<String>,
    pub requires_app: Option<String>,
    pub has_ports: bool,
}

pub(crate) fn run(
    service: &ApprovedService,
    argv: &[String],
    action: LogAction,
    revalidate: &impl Fn() -> Result<(), ServiceError>,
) -> Result<(Child, Child), ServiceError> {
    #[cfg(unix)]
    {
        use std::process::Stdio;

        let (mut logger, output) = capture(
            &service.repository,
            &service.id,
            action,
            service.redactions.clone(),
            service.panel_sources.clone(),
        )
        .map_err(|_| ServiceError::Failed)?;
        let spawned = (|| {
            revalidate()?;
            let command = unix::Exec::prepare(service, argv).map_err(|_| ServiceError::Failed)?;
            let error = output.try_clone().map_err(|_| ServiceError::Failed)?;
            command
                .spawn(Stdio::from(output), Stdio::from(error))
                .map_err(|_| ServiceError::Failed)
        })();
        match spawned {
            Ok(child) => Ok((child, logger)),
            Err(error) => {
                let _ = logger.wait();
                Err(error)
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (service, argv, action, revalidate, capture);
        Err(ServiceError::Unavailable)
    }
}

pub(crate) fn stop_group(child: &mut Child) -> io::Result<()> {
    #[cfg(unix)]
    {
        unix::stop_group(child, std::time::Duration::from_secs(5))
    }
    #[cfg(not(unix))]
    {
        let _ = child;
        Err(io::Error::other("process groups are unavailable"))
    }
}

#[cfg(unix)]
mod unix {
    use std::ffi::{CString, OsString, c_char};
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    use std::path::Component;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    use rustix::fs::{Mode, OFlags, open, openat};
    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, kill_process_group};

    use super::{ApprovedService, BTreeMap, Child, Path, PathBuf, io};

    pub(super) struct Exec {
        executable: PathBuf,
        path: CString,
        directory: OwnedFd,
        arguments: NullTerminated,
        environment: NullTerminated,
    }

    struct NullTerminated {
        _storage: Vec<CString>,
        pointers: Vec<*const c_char>,
    }

    // SAFETY: every non-null pointer points into immutable CString storage owned by this value.
    // Moving the value moves the Vec handles only. Neither vector is mutated after construction.
    #[allow(unsafe_code)]
    unsafe impl Send for NullTerminated {}
    // SAFETY: shared access can only read the immutable, owned C strings and their pointers.
    #[allow(unsafe_code)]
    unsafe impl Sync for NullTerminated {}

    impl NullTerminated {
        fn new(storage: Vec<CString>) -> Self {
            let mut pointers: Vec<_> = storage.iter().map(|item| item.as_ptr()).collect();
            pointers.push(std::ptr::null());
            Self {
                _storage: storage,
                pointers,
            }
        }

        fn as_ptr(&self) -> *const *const c_char {
            self.pointers.as_ptr()
        }
    }

    impl Exec {
        pub(super) fn prepare(service: &ApprovedService, argv: &[String]) -> io::Result<Self> {
            let requested = argv
                .first()
                .ok_or_else(|| io::Error::other("missing executable"))?;
            let executable = resolve_program(
                Path::new(requested),
                &service.directory,
                std::env::var_os("PATH"),
            )?;
            let path = CString::new(executable.as_os_str().as_bytes())?;
            let arguments = NullTerminated::new(
                argv.iter()
                    .map(|value| CString::new(value.as_bytes()))
                    .collect::<Result<_, _>>()?,
            );
            let mut env: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
            env.extend(
                service
                    .env
                    .iter()
                    .map(|(key, value)| (key.into(), value.into())),
            );
            let environment = NullTerminated::new(
                env.into_iter()
                    .map(|(key, value)| {
                        let mut pair = key.into_vec();
                        pair.push(b'=');
                        pair.extend_from_slice(value.as_bytes());
                        CString::new(pair)
                    })
                    .collect::<Result<_, _>>()?,
            );
            let directory = pin_directory(&service.repository, &service.directory)?;
            Ok(Self {
                executable,
                path,
                directory,
                arguments,
                environment,
            })
        }

        #[allow(unsafe_code)]
        pub(super) fn spawn(self, stdout: Stdio, stderr: Stdio) -> io::Result<Child> {
            let mut command = Command::new(&self.executable);
            command
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(stdout)
                .stderr(stderr);
            // SAFETY: the child hook only uses the prebuilt C data and async-signal-safe POSIX calls.
            // The directory descriptor is owned and still open. Both arrays are NUL-terminated
            // and point to owned C strings. On success execve does not return. A failed exec is
            // returned to Command, preventing its PATH lookup or an ENOEXEC shell fallback.
            unsafe {
                command.pre_exec(move || {
                    if libc::fchdir(self.directory.as_raw_fd()) == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    libc::execve(
                        self.path.as_ptr(),
                        self.arguments.as_ptr(),
                        self.environment.as_ptr(),
                    );
                    Err(io::Error::last_os_error())
                });
            }
            command.spawn()
        }
    }

    fn pin_directory(root: &Path, directory: &Path) -> io::Result<OwnedFd> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let relative = directory.strip_prefix(root).map_err(io::Error::other)?;
        let mut handle = open(root, flags, Mode::empty())?;
        for component in relative.components() {
            let Component::Normal(part) = component else {
                return Err(io::Error::other("invalid working directory"));
            };
            handle = openat(&handle, part, flags, Mode::empty())?;
        }
        Ok(handle)
    }

    fn resolve_program(program: &Path, cwd: &Path, path: Option<OsString>) -> io::Result<PathBuf> {
        let valid = |candidate: &Path| {
            candidate.metadata().is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            })
        };
        if program.as_os_str().as_bytes().contains(&b'/') {
            let candidate = cwd.join(program);
            if valid(&candidate) {
                return Ok(candidate);
            }
        } else if let Some(path) = path {
            // A relative or empty entry would resolve inside the repository, letting a file
            // there shadow the approved program name.
            for entry in std::env::split_paths(&path).filter(|entry| entry.is_absolute()) {
                let candidate = entry.join(program);
                if valid(&candidate) {
                    return Ok(candidate);
                }
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "approved executable unavailable",
        ))
    }

    pub(super) fn stop_group(child: &mut Child, grace: Duration) -> io::Result<()> {
        let pid = i32::try_from(child.id())
            .ok()
            .and_then(Pid::from_raw)
            .ok_or_else(|| io::Error::other("invalid child group"))?;
        // Retain the unreaped child through escalation to prevent PID/group ID reuse.
        // A stop hook can exit the leader while other members of its group are still running.
        let stopped = kill_process_group(pid, Signal::TERM).and_then(|()| {
            std::thread::sleep(grace);
            kill_process_group(pid, Signal::KILL)
        });
        if let Err(error) = stopped {
            // Darwin reports EPERM for a group whose last process is an unreaped zombie.
            if error != Errno::SRCH
                && !(cfg!(target_os = "macos")
                    && error == Errno::PERM
                    && child.try_wait()?.is_some())
            {
                return Err(error.into());
            }
        }
        child.wait()?;
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use std::collections::BTreeSet;
        use std::fs;
        use std::os::unix::fs::symlink;
        use std::os::unix::process::ExitStatusExt;

        use super::*;

        fn fixture(root: &Path, start: &[&str]) -> ApprovedService {
            ApprovedService {
                repository: root.into(),
                id: "example".into(),
                directory: root.into(),
                start: start.iter().map(|arg| (*arg).into()).collect(),
                stop: None,
                env: BTreeMap::new(),
                redactions: BTreeSet::new(),
                panel_sources: BTreeSet::new(),
                stack: false,
                requires: vec![],
                requires_app: None,
                has_ports: false,
            }
        }

        #[test]
        fn passes_literal_arguments_and_refuses_implicit_shell_execution() {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let service = fixture(&root, &["/bin/echo", "$PORTINEL_FIXTURE; *"]);
            let output = Exec::prepare(&service, &service.start)
                .unwrap()
                .spawn(Stdio::piped(), Stdio::null())
                .unwrap()
                .wait_with_output()
                .unwrap();
            assert!(output.status.success());
            assert_eq!(output.stdout, b"$PORTINEL_FIXTURE; *\n");

            let program = root.join("plain-text");
            fs::write(&program, "exit 0\n").unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
            let service = fixture(&root, &["./plain-text"]);
            let error = Exec::prepare(&service, &service.start)
                .unwrap()
                .spawn(Stdio::null(), Stdio::null())
                .unwrap_err();
            assert_eq!(error.raw_os_error(), Some(libc::ENOEXEC));
        }

        #[test]
        fn ignores_relative_path_entries_that_point_into_the_repository() {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let shadow = root.join("true");
            fs::write(&shadow, "#!/bin/sh\nexit 1\n").unwrap();
            fs::set_permissions(&shadow, fs::Permissions::from_mode(0o700)).unwrap();
            let path = OsString::from(":.:bin:/usr/bin");
            let resolved = resolve_program(Path::new("true"), &root, Some(path)).unwrap();
            assert_eq!(resolved, Path::new("/usr/bin/true"));
            let only_relative = OsString::from(".:");
            assert!(resolve_program(Path::new("true"), &root, Some(only_relative)).is_err());
        }

        #[test]
        fn rejects_a_canonical_working_directory_replaced_by_a_symlink() {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let mut service = fixture(&root, &["/usr/bin/true"]);
            service.directory = root.join("service");
            symlink("/", &service.directory).unwrap();
            assert!(Exec::prepare(&service, &service.start).is_err());
        }

        #[test]
        fn stops_the_owned_process_group_and_reaps_the_child() {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let service = fixture(&root, &["/bin/sleep", "30"]);
            let mut child = Exec::prepare(&service, &service.start)
                .unwrap()
                .spawn(Stdio::null(), Stdio::null())
                .unwrap();
            let pid = Pid::from_raw(i32::try_from(child.id()).unwrap()).unwrap();
            assert_eq!(rustix::process::getpgid(Some(pid)).unwrap(), pid);
            stop_group(&mut child, Duration::from_millis(10)).unwrap();
            let signal = child.try_wait().unwrap().unwrap().signal();
            assert!(matches!(signal, Some(libc::SIGTERM | libc::SIGKILL)));
        }

        #[test]
        #[ignore = "runs only as the process group test fixture"]
        #[allow(clippy::zombie_processes)]
        fn group_leader_fixture() {
            // The descendant stays in the inherited group after this test process exits.
            Command::new("/bin/sleep").arg("4").spawn().unwrap();
        }

        #[test]
        fn stops_descendants_after_the_group_leader_has_exited() {
            use rustix::event::{PollFd, PollFlags, Timespec, poll};
            use rustix::process::{WaitId, WaitIdOptions, waitid};

            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let test = std::env::current_exe().unwrap();
            let service = fixture(
                &root,
                &[
                    test.to_str().unwrap(),
                    "--exact",
                    "service_runner::unix::tests::group_leader_fixture",
                    "--ignored",
                ],
            );
            let mut leader = Exec::prepare(&service, &service.start)
                .unwrap()
                .spawn(Stdio::piped(), Stdio::null())
                .unwrap();
            let output = leader.stdout.take().unwrap();
            let pid = Pid::from_raw(i32::try_from(leader.id()).unwrap()).unwrap();
            assert!(
                waitid(
                    WaitId::Pid(pid),
                    WaitIdOptions::EXITED | WaitIdOptions::NOWAIT
                )
                .unwrap()
                .is_some()
            );
            let mut readable = [PollFd::new(&output, PollFlags::HUP)];
            let immediate = Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            assert_eq!(poll(&mut readable, Some(&immediate)).unwrap(), 0);
            stop_group(&mut leader, Duration::from_millis(10)).unwrap();
            assert!(leader.wait().unwrap().success());
            // Only closing the descendant's inherited pipe can produce hangup.
            let timeout = Timespec {
                tv_sec: 1,
                tv_nsec: 0,
            };
            assert_eq!(poll(&mut readable, Some(&timeout)).unwrap(), 1);
            assert!(readable[0].revents().contains(PollFlags::HUP));
        }
    }
}
