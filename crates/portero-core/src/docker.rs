//! Matches observed host sockets to published TCP ports from local Docker engines.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{Listener, Protocol};

/// Local Docker engine that owns a host port forwarder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DockerRuntime {
    /// Docker Desktop for Mac.
    Desktop,
    /// `OrbStack` on macOS.
    OrbStack,
}

/// Identifies a known Docker port holder from its name or executable file name.
#[must_use]
pub fn docker_runtime(name: &str, executable: Option<&Path>) -> Option<DockerRuntime> {
    executable
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .and_then(runtime_by_name)
        .or_else(|| runtime_by_name(name))
}

fn runtime_by_name(name: &str) -> Option<DockerRuntime> {
    let lowercase = name.to_ascii_lowercase();
    match lowercase.strip_suffix(".exe").unwrap_or(&lowercase) {
        "com.docker.backend" | "vpnkit" => Some(DockerRuntime::Desktop),
        "orbstack" => Some(DockerRuntime::OrbStack),
        _ => None,
    }
}

/// Display metadata from one running container. Labels are untrusted local hints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerContainer {
    /// Engine that reported the container.
    pub runtime: DockerRuntime,
    /// Engine-scoped identity, shared by every published binding of this container.
    pub id: String,
    /// Container's name without the Docker API's leading slash.
    pub name: String,
    /// Image reference as reported by the engine.
    pub image: Option<String>,
    /// Docker Compose project name, if reported.
    pub compose_project: Option<String>,
    /// Compose working directory label, if reported.
    pub compose_directory: Option<PathBuf>,
}

/// One published TCP port as reported by a local Docker engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerBinding {
    /// Published address on the Mac. A wildcard covers the corresponding address family.
    pub host: IpAddr,
    /// Published port on the Mac.
    pub port: u16,
    /// Container that owns the published endpoint.
    pub container: Arc<DockerContainer>,
}

pub(crate) fn match_container(
    listener: &Listener,
    runtime: DockerRuntime,
    bindings: &[DockerBinding],
) -> Option<Arc<DockerContainer>> {
    if listener.protocol != Protocol::Tcp {
        return None;
    }
    let mut candidates = bindings.iter().filter(|binding| {
        binding.port == listener.port
            && binding.container.runtime == runtime
            && listener
                .addresses
                .iter()
                .any(|&address| overlaps(address, binding.host))
    });
    let first = &candidates.next()?.container;
    // IPv4 and IPv6 mappings of the same container are one match. Different containers are ambiguous.
    candidates
        .all(|binding| binding.container.id == first.id)
        .then(|| Arc::clone(first))
}

fn overlaps(socket: IpAddr, published: IpAddr) -> bool {
    let socket = socket.to_canonical();
    let published = published.to_canonical();
    socket == published
        || (socket.is_ipv4() == published.is_ipv4()
            && (socket.is_unspecified() || published.is_unspecified()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProcessId;

    fn binding(runtime: DockerRuntime, id: &str, host: &str, port: u16) -> DockerBinding {
        DockerBinding {
            host: host.parse().unwrap(),
            port,
            container: Arc::new(DockerContainer {
                runtime,
                id: id.into(),
                name: id.into(),
                image: None,
                compose_project: None,
                compose_directory: None,
            }),
        }
    }

    fn listener(addresses: &[&str]) -> Listener {
        Listener {
            port: 3000,
            protocol: Protocol::Tcp,
            addresses: addresses.iter().map(|ip| ip.parse().unwrap()).collect(),
            process: ProcessId { pid: 42, start: 1 },
        }
    }

    #[test]
    fn matches_public_port_address_and_engine() {
        let bindings = [
            binding(DockerRuntime::Desktop, "other-address", "127.0.0.2", 3000),
            binding(DockerRuntime::Desktop, "other-port", "127.0.0.1", 3001),
            binding(DockerRuntime::OrbStack, "other-runtime", "127.0.0.1", 3000),
            binding(DockerRuntime::Desktop, "my-app", "127.0.0.1", 3000),
        ];
        let found = match_container(
            &listener(&["::ffff:127.0.0.1"]),
            DockerRuntime::Desktop,
            &bindings,
        )
        .unwrap();
        assert_eq!(found.name, "my-app");
        assert!(match_container(&listener(&["::1"]), DockerRuntime::Desktop, &bindings).is_none());
    }

    #[test]
    fn combines_two_addresses_for_one_container_and_rejects_a_shared_listener() {
        let mut bindings = vec![
            binding(DockerRuntime::Desktop, "my-app", "127.0.0.1", 3000),
            binding(DockerRuntime::Desktop, "my-app", "::1", 3000),
        ];
        let wildcard = listener(&["0.0.0.0", "::"]);
        assert!(match_container(&wildcard, DockerRuntime::Desktop, &bindings).is_some());
        bindings.push(binding(
            DockerRuntime::Desktop,
            "example",
            "127.0.0.2",
            3000,
        ));
        assert!(match_container(&wildcard, DockerRuntime::Desktop, &bindings).is_none());
    }
}
