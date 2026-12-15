use std::collections::BTreeMap;
use std::path::Path;
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::manifest_model::ManifestService;
use crate::model::MenuState;
use crate::service_logs::{LogAction, LogPath};
use crate::service_runner::{ApprovedService, run, stop_group};
use crate::session::lock;

/// Current lifecycle state for a declared service.
#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum ServiceState {
    /// No owned process or matching port is active.
    Stopped,
    /// The owned process or all declared endpoints are active.
    Running,
    /// Only some of the stack's endpoints are active.
    Partial,
    /// A lifecycle action or its first scan is pending.
    Busy,
}

/// An explicit service action from the menu.
#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum ServiceAction {
    /// Launch the service's start command.
    Start,
    /// Stop the owned process or run the stack's stop command.
    Stop,
    /// Stop and then revalidate before starting again.
    Restart,
}

/// A service action failure. Errors omit command arguments and process output.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum ServiceError {
    /// The executable fields changed or no private approval matches.
    #[error("manifest requires approval")]
    Untrusted,
    /// The request came from the socket and the user has not allowed the CLI and agents to
    /// control this project's services.
    #[error("external control is not allowed")]
    NotAllowed,
    /// A required service is absent or has yet to start.
    #[error("a required service is unavailable")]
    DependencyUnavailable,
    /// A required app is absent from the running apps.
    #[error("a required app is unavailable")]
    AppUnavailable,
    /// Another action owns this service or it is already active.
    #[error("service is already active or busy")]
    Busy,
    /// The app does not own a process group or a stack lacks a stop command.
    #[error("the app cannot stop this service")]
    CannotStop,
    /// The approved service or its current state is unavailable.
    #[error("service is unavailable")]
    Unavailable,
    /// A command could not be launched or exited unsuccessfully.
    #[error("service command failed")]
    Failed,
    /// Local logs are missing or unavailable for this service.
    #[error("logs are unavailable")]
    LogsUnavailable,
}

#[derive(Default)]
struct Running {
    child: Option<Child>,
    stack_pending: Option<Instant>,
    stack_without_ports: bool,
}

impl Running {
    fn reap(&mut self) -> Result<(), ServiceError> {
        if let Some(child) = &mut self.child
            && child
                .try_wait()
                .map_err(|_| ServiceError::Unavailable)?
                .is_some()
        {
            self.child = None;
        }
        if self
            .stack_pending
            .is_some_and(|started| started.elapsed() >= Duration::from_secs(10))
        {
            self.stack_pending = None;
        }
        Ok(())
    }

    fn pending_or_running(&self) -> bool {
        self.child.is_some() || self.stack_pending.is_some() || self.stack_without_ports
    }
}

type ServiceKey = (String, String);
type Slots = BTreeMap<ServiceKey, Arc<Mutex<Running>>>;

#[derive(Default)]
pub(crate) struct ServiceControl {
    slots: Mutex<Slots>,
    loggers: Mutex<Vec<Child>>,
}

impl ServiceControl {
    pub(crate) fn decorate(&self, menu: &mut MenuState) {
        lock(&self.loggers).retain_mut(|child| !matches!(child.try_wait(), Ok(Some(_))));
        let Some(snapshot) = menu.snapshot.as_mut() else {
            return;
        };
        let slots = lock(&self.slots).clone();
        for group in &mut snapshot.projects {
            let Some(manifest) = &mut group.manifest else {
                continue;
            };
            for service in &mut manifest.services {
                service.has_logs = LogPath::local(Path::new(&group.root), &service.id)
                    .is_ok_and(|logs| logs.exists());
                let Some(slot) = slots.get(&(group.root.clone(), service.id.clone())) else {
                    continue;
                };
                let Ok(mut live) = slot.try_lock() else {
                    service.state = ServiceState::Busy;
                    continue;
                };
                let _ = live.reap();
                if service.state == ServiceState::Stopped {
                    if live.child.is_some() || live.stack_without_ports {
                        service.state = ServiceState::Running;
                    } else if live.stack_pending.is_some() {
                        service.state = ServiceState::Busy;
                    }
                }
                service.can_stop |=
                    live.child.is_some() || (live.stack_without_ports && service.has_stack_stop);
            }
        }
    }

    pub(crate) fn act(
        &self,
        key: (&str, &str),
        action: ServiceAction,
        running_apps: &[String],
        manifest: &[ManifestService],
        prepare: impl Fn() -> Result<ApprovedService, ServiceError>,
    ) -> Result<(), ServiceError> {
        let slot = Arc::clone(
            lock(&self.slots)
                .entry((key.0.into(), key.1.into()))
                .or_default(),
        );
        let mut live = slot.try_lock().map_err(|_| ServiceError::Busy)?;
        live.reap()?;
        let service = prepare()?;
        let revalidate = || prepare().map(|_| ());
        let observed = manifest
            .iter()
            .find(|row| row.id == key.1)
            .is_some_and(|row| row.endpoints.iter().any(|endpoint| endpoint.listening));
        let app_available = |service: &ApprovedService| -> Result<(), ServiceError> {
            if let Some(required) = &service.requires_app
                && !running_apps
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(required))
            {
                return Err(ServiceError::AppUnavailable);
            }
            Ok(())
        };
        match action {
            ServiceAction::Start => {
                if live.pending_or_running() || observed {
                    return Err(ServiceError::Busy);
                }
                app_available(&service)?;
                check_dependencies(&service, manifest)?;
                self.start(&mut live, &service, &revalidate)
            }
            ServiceAction::Stop => {
                if service.stack || service.stop.is_some() {
                    app_available(&service)?;
                }
                self.stop(&mut live, &service, observed, &revalidate)
            }
            ServiceAction::Restart => {
                app_available(&service)?;
                check_dependencies(&service, manifest)?;
                self.stop(&mut live, &service, observed, &revalidate)?;
                let current = prepare()?;
                app_available(&current)?;
                check_dependencies(&current, manifest)?;
                self.start(&mut live, &current, &revalidate)
            }
        }
    }

    fn start(
        &self,
        live: &mut Running,
        service: &ApprovedService,
        revalidate: &impl Fn() -> Result<(), ServiceError>,
    ) -> Result<(), ServiceError> {
        let mut child = self.launch(service, &service.start, LogAction::Start, revalidate)?;
        if service.stack {
            wait_success(&mut child)?;
            live.stack_without_ports = !service.has_ports;
            live.stack_pending = service.has_ports.then(Instant::now);
        } else {
            live.child = Some(child);
        }
        Ok(())
    }

    fn stop(
        &self,
        live: &mut Running,
        service: &ApprovedService,
        observed: bool,
        revalidate: &impl Fn() -> Result<(), ServiceError>,
    ) -> Result<(), ServiceError> {
        if service.stack {
            if !observed && !live.pending_or_running() {
                return Err(ServiceError::CannotStop);
            }
            let argv = service.stop.as_deref().ok_or(ServiceError::CannotStop)?;
            wait_success(&mut self.launch(service, argv, LogAction::Stop, revalidate)?)?;
            live.stack_pending = None;
            live.stack_without_ports = false;
        } else {
            let child = live.child.as_mut().ok_or(ServiceError::CannotStop)?;
            if let Some(argv) = &service.stop {
                wait_success(&mut self.launch(service, argv, LogAction::Stop, revalidate)?)?;
            }
            stop_group(child).map_err(|_| ServiceError::Failed)?;
            live.child = None;
        }
        Ok(())
    }

    fn launch(
        &self,
        service: &ApprovedService,
        args: &[String],
        action: LogAction,
        revalidate: &impl Fn() -> Result<(), ServiceError>,
    ) -> Result<Child, ServiceError> {
        let (child, logger) = run(service, args, action, revalidate)?;
        lock(&self.loggers).push(logger);
        Ok(child)
    }
}

fn check_dependencies(
    service: &ApprovedService,
    manifest: &[ManifestService],
) -> Result<(), ServiceError> {
    if service.requires.iter().all(|id| {
        id != &service.id
            && manifest
                .iter()
                .any(|row| &row.id == id && row.state == ServiceState::Running)
    }) {
        Ok(())
    } else {
        Err(ServiceError::DependencyUnavailable)
    }
}

fn wait_success(child: &mut Child) -> Result<(), ServiceError> {
    if child.wait().is_ok_and(|status| status.success()) {
        Ok(())
    } else {
        Err(ServiceError::Failed)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn start_checks_app_and_requires_fully_running_dependencies() {
        let control = ServiceControl::default();
        let prepare = || {
            Ok(ApprovedService {
                repository: "/example".into(),
                id: "web".into(),
                directory: "/example".into(),
                start: vec!["example-server".into()],
                stop: None,
                env: BTreeMap::new(),
                redactions: BTreeSet::new(),
                panel_sources: BTreeSet::new(),
                stack: false,
                requires: vec!["db".into()],
                requires_app: Some("example.app".into()),
                has_ports: false,
            })
        };
        let db = ManifestService {
            id: "db".into(),
            name: "Database".into(),
            url: None,
            endpoints: vec![],
            state: ServiceState::Partial,
            can_stop: true,
            has_stack_stop: true,
            has_logs: false,
        };
        let start = |apps: &[String]| {
            control.act(
                ("/example", "web"),
                ServiceAction::Start,
                apps,
                std::slice::from_ref(&db),
                prepare,
            )
        };
        assert!(matches!(start(&[]), Err(ServiceError::AppUnavailable)));
        assert!(matches!(
            start(&["Example.App".into()]),
            Err(ServiceError::DependencyUnavailable)
        ));
        assert!(
            check_dependencies(
                &prepare().unwrap(),
                &[ManifestService {
                    state: ServiceState::Running,
                    ..db
                }]
            )
            .is_ok()
        );
    }
}
