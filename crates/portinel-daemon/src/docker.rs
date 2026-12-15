use std::os::unix::fs::FileTypeExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bollard::models::{ContainerSummary, PortSummaryTypeEnum};
use bollard::{API_DEFAULT_VERSION, Docker};
use portinel_core::{DockerBinding, DockerContainer, DockerRuntime, Scan, docker_runtime};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(1);
const COMPOSE_PROJECT: &str = "com.docker.compose.project";
const COMPOSE_DIRECTORY: &str = "com.docker.compose.project.working_dir";

pub(crate) async fn bindings_for_scan(scan: &Scan) -> Vec<DockerBinding> {
    let Some(home) = std::env::home_dir() else {
        return Vec::new();
    };
    let desktop = home.join(".docker/run/docker.sock");
    let orbstack = home.join(".orbstack/run/docker.sock");
    let (mut desktop, orbstack) = tokio::join!(
        bindings_for_runtime(scan, DockerRuntime::Desktop, &desktop),
        bindings_for_runtime(scan, DockerRuntime::OrbStack, &orbstack),
    );
    desktop.extend(orbstack);
    desktop
}

async fn bindings_for_runtime(
    scan: &Scan,
    runtime: DockerRuntime,
    socket: &Path,
) -> Vec<DockerBinding> {
    if !scan.processes.iter().any(|process| {
        docker_runtime(&process.name, process.executable.as_deref()) == Some(runtime)
    }) {
        return Vec::new();
    }
    list_bindings(runtime, socket).await
}

async fn list_bindings(runtime: DockerRuntime, socket: &Path) -> Vec<DockerBinding> {
    let Some(path) = socket.to_str().filter(|_| {
        socket
            .metadata()
            .is_ok_and(|metadata| metadata.file_type().is_socket())
    }) else {
        return Vec::new();
    };
    let Ok(client) =
        Docker::connect_with_unix(path, REQUEST_TIMEOUT.as_secs(), API_DEFAULT_VERSION)
    else {
        return Vec::new();
    };
    let Ok(Ok(containers)) =
        tokio::time::timeout(REQUEST_TIMEOUT, client.list_containers(None)).await
    else {
        return Vec::new();
    };
    containers
        .into_iter()
        .flat_map(|container| published_bindings(runtime, container))
        .collect()
}

fn published_bindings(runtime: DockerRuntime, container: ContainerSummary) -> Vec<DockerBinding> {
    let Some(id) = container.id.filter(|id| !id.is_empty()) else {
        return Vec::new();
    };
    let Some(name) = container
        .names
        .unwrap_or_default()
        .into_iter()
        .map(|name| name.trim_start_matches('/').to_owned())
        .find(|name| !name.is_empty())
    else {
        return Vec::new();
    };
    let mut labels = container.labels.unwrap_or_default();
    let compose_project = labels
        .remove(COMPOSE_PROJECT)
        .filter(|name| !name.is_empty());
    let compose_directory = compose_project
        .as_ref()
        .and_then(|_| labels.remove(COMPOSE_DIRECTORY))
        .map(Into::into);
    let metadata = Arc::new(DockerContainer {
        runtime,
        id,
        name,
        image: container.image,
        compose_project,
        compose_directory,
    });
    container
        .ports
        .unwrap_or_default()
        .into_iter()
        .filter_map(|binding| {
            if binding.typ != Some(PortSummaryTypeEnum::TCP) {
                return None;
            }
            Some(DockerBinding {
                host: binding.ip?.parse().ok()?,
                port: binding.public_port.filter(|&port| port != 0)?,
                container: Arc::clone(&metadata),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bollard::models::PortSummary;
    use std::path::PathBuf;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    use tokio::sync::oneshot;

    struct TestSocket(PathBuf);

    impl Drop for TestSocket {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn keeps_only_published_tcp_ports_and_selected_container_metadata() {
        let published = |typ, public_port, ip: &str| PortSummary {
            typ: Some(typ),
            public_port,
            private_port: 80,
            ip: Some(ip.into()),
        };
        let container = ContainerSummary {
            id: Some("example-id".into()),
            names: Some(vec!["/my-app-web-1".into()]),
            image: Some("example.test/web:dev".into()),
            labels: Some(
                [
                    (COMPOSE_PROJECT.into(), "my-app".into()),
                    (COMPOSE_DIRECTORY.into(), "/work/my-app".into()),
                ]
                .into(),
            ),
            ports: Some(vec![
                published(PortSummaryTypeEnum::TCP, Some(3000), "127.0.0.1"),
                published(PortSummaryTypeEnum::UDP, Some(3000), "127.0.0.1"),
                published(PortSummaryTypeEnum::TCP, None, "0.0.0.0"),
                published(PortSummaryTypeEnum::TCP, Some(3001), "not-an-address"),
            ]),
            ..ContainerSummary::default()
        };
        let bindings = published_bindings(DockerRuntime::Desktop, container);
        let [binding] = bindings.as_slice() else {
            panic!("expected one published port")
        };
        assert_eq!(binding.port, 3000);
        assert_eq!(binding.container.name, "my-app-web-1");
        assert_eq!(
            binding.container.image.as_deref(),
            Some("example.test/web:dev")
        );
        assert_eq!(binding.container.compose_project.as_deref(), Some("my-app"));
        assert_eq!(
            binding.container.compose_directory,
            Some(PathBuf::from("/work/my-app"))
        );
    }

    #[tokio::test]
    async fn an_unavailable_socket_provides_no_enrichment() {
        let non_socket = std::env::current_exe().unwrap();
        assert_eq!(list_bindings(DockerRuntime::Desktop, &non_socket).await, []);
    }

    #[tokio::test]
    async fn the_socket_deadline_includes_the_response_body() {
        let path = Path::new("/tmp").join(format!("portinel-docker-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let socket = TestSocket(path);
        let (request, mut received) = oneshot::channel();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 5\r\n\r\n[").await.unwrap();
            request.send(line).unwrap();
            std::future::pending::<()>().await;
        });
        let result = list_bindings(DockerRuntime::Desktop, &socket.0).await;
        assert_eq!(result, []);
        assert_eq!(
            received.try_recv().unwrap(),
            "GET /containers/json HTTP/1.1\r\n"
        );
        server.abort();
    }
}
