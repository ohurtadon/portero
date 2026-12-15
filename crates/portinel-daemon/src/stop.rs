use portinel_core::ProcessId;

/// Failure to stop a listener's owning process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopError {
    /// The exact process no longer holds the selected port.
    Stale,
    /// The process must not be signaled by this app.
    Denied,
    /// The platform could not inspect or signal the process.
    Unavailable,
}

/// Stops the current owner of a TCP listener after the user confirms in the app.
///
/// Sends `SIGTERM` to the process, waits five seconds, then sends `SIGKILL` only if the
/// same process is still running under the same user. This operation blocks the caller.
///
/// # Errors
/// Returns an error if the listener is stale, the process is ineligible, or the platform
/// cannot inspect or signal it.
pub fn stop_listener(port: u16, target: ProcessId) -> Result<(), StopError> {
    #[cfg(unix)]
    {
        unix::stop_listener(port, target)
    }
    #[cfg(not(unix))]
    {
        let _ = (port, target);
        Err(StopError::Unavailable)
    }
}

#[cfg(unix)]
mod unix {
    use std::time::Duration;

    use portinel_core::{PortSource, ProcessId, Scan, SystemPortSource, docker_runtime};
    use sysinfo::{
        Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, Signal, System, UpdateKind,
        get_current_pid,
    };

    use super::StopError;

    const GRACE: Duration = Duration::from_secs(5);

    pub(super) fn stop_listener(port: u16, target: ProcessId) -> Result<(), StopError> {
        let caller = get_current_pid().map_err(|_| StopError::Unavailable)?;
        if target.pid <= 1 || target.pid == caller.as_u32() || target.start == 0 {
            return Err(StopError::Denied);
        }
        let scan = SystemPortSource::new()
            .and_then(|mut source| source.scan())
            .map_err(|_| StopError::Unavailable)?;
        check_listener(&scan, port, target)?;
        terminate(
            |signal| send_checked(caller, target, signal),
            std::thread::sleep,
        )
    }

    fn check_listener(scan: &Scan, port: u16, target: ProcessId) -> Result<(), StopError> {
        if !scan
            .listeners
            .iter()
            .any(|listener| listener.port == port && listener.process == target)
        {
            return Err(StopError::Stale);
        }
        let process = scan.process(target).ok_or(StopError::Stale)?;
        if docker_runtime(&process.name, process.executable.as_deref()).is_some() {
            return Err(StopError::Denied);
        }
        Ok(())
    }

    fn terminate(
        mut signal: impl FnMut(Signal) -> Result<bool, StopError>,
        wait: impl FnOnce(Duration),
    ) -> Result<(), StopError> {
        if !signal(Signal::Term)? {
            return Err(StopError::Stale);
        }
        wait(GRACE);
        signal(Signal::Kill)?;
        Ok(())
    }

    fn send_checked(caller: Pid, target: ProcessId, signal: Signal) -> Result<bool, StopError> {
        let mut system = System::new().map_err(|_| StopError::Unavailable)?;
        let pid = Pid::from_u32(target.pid);
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[caller, pid]),
            true,
            ProcessRefreshKind::nothing()
                .with_user(UpdateKind::Always)
                .with_exe(UpdateKind::Always),
        );
        let Some(process) = system.process(pid) else {
            return Ok(false);
        };
        if process.start_time() != target.start
            || matches!(
                process.status(),
                ProcessStatus::Zombie | ProcessStatus::Dead
            )
        {
            return Ok(false);
        }
        let owner = system
            .process(caller)
            .and_then(sysinfo::Process::user_id)
            .ok_or(StopError::Unavailable)?;
        if **owner == 0
            || process.user_id() != Some(owner)
            || process.effective_user_id() != Some(owner)
            || docker_runtime(process.name().to_str().unwrap_or_default(), process.exe()).is_some()
        {
            return Err(StopError::Denied);
        }
        process
            .kill_with(signal)
            .filter(|sent| *sent)
            .ok_or(StopError::Unavailable)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use portinel_core::{CommandLine, Listener, ProcessInfo, Protocol};
        use std::cell::RefCell;

        #[test]
        fn waits_five_seconds_before_checking_and_escalating() {
            let signals = RefCell::new(Vec::new());
            terminate(
                |signal| {
                    signals.borrow_mut().push(signal);
                    Ok(true)
                },
                |delay| {
                    assert_eq!(delay, Duration::from_secs(5));
                    assert_eq!(*signals.borrow(), [Signal::Term]);
                },
            )
            .unwrap();
            assert_eq!(*signals.borrow(), [Signal::Term, Signal::Kill]);
        }

        #[test]
        fn ends_cleanly_if_the_process_is_gone_at_escalation() {
            assert_eq!(
                terminate(|signal| Ok(signal == Signal::Term), |_| {}),
                Ok(())
            );
        }

        #[test]
        fn stale_or_denied_targets_are_not_escalated() {
            for result in [Ok(false), Err(StopError::Denied)] {
                let expected = if result.is_ok() {
                    StopError::Stale
                } else {
                    StopError::Denied
                };
                assert_eq!(
                    terminate(
                        |signal| {
                            assert_eq!(signal, Signal::Term);
                            result
                        },
                        |_| panic!("must not wait")
                    ),
                    Err(expected)
                );
            }
        }

        #[test]
        fn rejects_unsafe_process_ids_before_inspection() {
            let own_pid = get_current_pid().unwrap().as_u32();
            for pid in [0, 1, own_pid] {
                assert_eq!(
                    stop_listener(3000, ProcessId { pid, start: 1 }),
                    Err(StopError::Denied)
                );
            }
        }

        #[test]
        fn denies_stopping_a_shared_docker_forwarder() {
            let target = ProcessId { pid: 42, start: 1 };
            let scan = Scan {
                listeners: vec![Listener {
                    port: 3000,
                    protocol: Protocol::Tcp,
                    addresses: vec![],
                    process: target,
                }],
                processes: vec![ProcessInfo {
                    id: target,
                    name: "com.docker.backend".into(),
                    executable: None,
                    command_line: CommandLine::default(),
                    cwd: None,
                    uid: Some(501),
                }],
            };
            assert_eq!(check_listener(&scan, 3000, target), Err(StopError::Denied));
        }
    }
}
