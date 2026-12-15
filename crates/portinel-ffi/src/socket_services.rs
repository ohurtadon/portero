//! Manifest services exposed on the app's socket. Trust is checked exactly as for the app's own
//! buttons, and nothing here can grant it.

use std::sync::Arc;

use portinel_daemon::socket::protocol::{
    DeclaredPort, EndpointRow, ErrorReason, ManifestTrust, PROTOCOL_VERSION, ServiceList,
    ServiceRow, ServiceStatus,
};
use portinel_daemon::socket::{ServiceVerb, Services};

use crate::manifest_model::{ManifestView, TrustStatus};
use crate::service_control::{ServiceAction, ServiceError, ServiceState};
use crate::session::{AppState, PortinelObserver, lock};

pub(crate) struct SocketServices {
    pub(crate) app: Arc<AppState>,
    pub(crate) observer: Arc<dyn PortinelObserver>,
}

impl SocketServices {
    fn manifest<T>(
        &self,
        root: &str,
        read: impl FnOnce(&str, &ManifestView) -> Result<T, ErrorReason>,
    ) -> Result<T, ErrorReason> {
        let menu = lock(&self.app.menu);
        let snapshot = menu
            .snapshot
            .as_ref()
            .filter(|_| !menu.scan_failed)
            .ok_or(ErrorReason::Unavailable)?;
        let group = snapshot
            .projects
            .iter()
            .find(|group| group.root == root)
            .ok_or(ErrorReason::NotFound)?;
        read(
            &group.name,
            group.manifest.as_ref().ok_or(ErrorReason::NotFound)?,
        )
    }
}

impl Services for SocketServices {
    fn list(&self, root: &str) -> Result<ServiceList, ErrorReason> {
        self.manifest(root, |name, manifest| {
            Ok(ServiceList {
                version: PROTOCOL_VERSION,
                root: root.into(),
                name: name.into(),
                trust: match manifest.status {
                    TrustStatus::Untrusted => ManifestTrust::Untrusted,
                    TrustStatus::Trusted => ManifestTrust::Trusted,
                    TrustStatus::Changed => ManifestTrust::Changed,
                    TrustStatus::Invalid => ManifestTrust::Invalid,
                    TrustStatus::StoreUnavailable => ManifestTrust::StoreUnavailable,
                },
                external_control: manifest.external_control,
                untrusted: true,
                services: manifest
                    .services
                    .iter()
                    .map(|service| ServiceRow {
                        id: service.id.clone(),
                        name: service.name.clone(),
                        status: match service.state {
                            ServiceState::Stopped => ServiceStatus::Stopped,
                            ServiceState::Running => ServiceStatus::Running,
                            ServiceState::Partial => ServiceStatus::Partial,
                            ServiceState::Busy => ServiceStatus::Busy,
                        },
                        endpoints: service
                            .endpoints
                            .iter()
                            .map(|endpoint| EndpointRow {
                                id: endpoint.id.clone(),
                                port: endpoint.port,
                                listening: endpoint.listening,
                            })
                            .collect(),
                        can_stop: service.can_stop,
                        has_logs: service.has_logs,
                    })
                    .collect(),
            })
        })
    }

    fn act(&self, root: &str, id: &str, verb: ServiceVerb) -> Result<(), ErrorReason> {
        let revision = self.manifest(root, |_, manifest| {
            match manifest.status {
                TrustStatus::Trusted => {}
                TrustStatus::Invalid => return Err(ErrorReason::Unavailable),
                _ => return Err(ErrorReason::Untrusted),
            }
            if !manifest.services.iter().any(|service| service.id == id) {
                return Err(ErrorReason::NotFound);
            }
            if !manifest.external_control {
                return Err(ErrorReason::NotAllowed);
            }
            manifest.revision.clone().ok_or(ErrorReason::Untrusted)
        })?;
        let action = match verb {
            ServiceVerb::Start => ServiceAction::Start,
            ServiceVerb::Stop => ServiceAction::Stop,
            ServiceVerb::Restart => ServiceAction::Restart,
        };
        let running_apps = self.observer.running_apps();
        self.app
            .act(root, id, &revision, action, &running_apps, true)
            .map_err(reason)
    }

    fn declared_ports(&self) -> Vec<DeclaredPort> {
        let menu = lock(&self.app.menu);
        menu.snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.projects)
            .flat_map(|group| {
                group
                    .manifest
                    .iter()
                    .flat_map(|manifest| &manifest.services)
                    .flat_map(move |service| {
                        service.endpoints.iter().map(move |endpoint| DeclaredPort {
                            root: group.root.clone(),
                            service: service.id.clone(),
                            port: endpoint.port,
                        })
                    })
            })
            .collect()
    }

    fn logs(&self, root: &str, id: &str, lines: usize) -> Result<Vec<String>, ErrorReason> {
        let text = self.app.service_log(root, id).map_err(reason)?;
        let all: Vec<_> = text.lines().collect();
        Ok(all[all.len().saturating_sub(lines)..]
            .iter()
            .map(|line| (*line).to_owned())
            .collect())
    }
}

#[allow(clippy::needless_pass_by_value)]
fn reason(error: ServiceError) -> ErrorReason {
    match error {
        ServiceError::Untrusted => ErrorReason::Untrusted,
        ServiceError::NotAllowed => ErrorReason::NotAllowed,
        ServiceError::DependencyUnavailable => ErrorReason::DependencyUnavailable,
        ServiceError::AppUnavailable => ErrorReason::AppUnavailable,
        ServiceError::Busy => ErrorReason::Busy,
        ServiceError::CannotStop => ErrorReason::CannotStop,
        ServiceError::Unavailable => ErrorReason::Unavailable,
        ServiceError::Failed => ErrorReason::Failed,
        ServiceError::LogsUnavailable => ErrorReason::LogsUnavailable,
    }
}
