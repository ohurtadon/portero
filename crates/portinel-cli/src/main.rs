//! The `portinel` command-line interface for local listening ports.

mod arguments;
mod mcp;
mod output;
#[cfg(test)]
mod tests;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use portinel_core::{
    HttpProbe, HttpProbeResult, LoopbackHttpProbe, PortSource, SnapshotOptions, SourceError,
    SystemPortSource, resolve_project, snapshot,
};
use portinel_daemon::socket::protocol::{
    Cleared, ErrorReason, Listing, PortAnnotateParams, PortClearParams, PortInfo, PortInfoParams,
    PortsListParams, ServiceLogs, ServiceLogsParams, ServiceParams, method,
};
use portinel_daemon::socket::{Client, ClientError, client_socket_path};
use serde_json::Value;

use arguments::{AppCommand, Command, Request, ServiceAction};

#[derive(Debug, thiserror::Error)]
enum RunError {
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error(transparent)]
    Output(#[from] io::Error),
    #[error("no listener found on port {0}")]
    PortNotFound(u16),
    #[error("the Portinel app is not running; `logs`, `start`, `stop` and `restart` need it")]
    AppNotRunning,
    #[error("{} is not inside a Git repository", .0.display())]
    NotInProject(PathBuf),
    #[error("--blocks must contain a JSON array of typed blocks")]
    InvalidBlocks,
    #[error("no service `{id}` in a project Portinel knows at {root}")]
    UnknownService { id: String, root: String },
    #[error(transparent)]
    Client(ClientError),
}

impl From<ClientError> for RunError {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::NotRunning => Self::AppNotRunning,
            error => Self::Client(error),
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let request = match arguments::parse(&args) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("portinel: {error}\nRun `portinel --help` for usage.");
            return ExitCode::from(2);
        }
    };

    if request == Request::Mcp {
        // The MCP server writes to stdout from its own threads, so it must not hold the lock.
        return match mcp::serve() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("portinel: {error}");
                ExitCode::FAILURE
            }
        };
    }
    let mut stdout = io::stdout().lock();
    match dispatch(request, &mut stdout) {
        Ok(()) => ExitCode::SUCCESS,
        Err(RunError::Output(error)) if error.kind() == io::ErrorKind::BrokenPipe => {
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("portinel: {error}");
            ExitCode::FAILURE
        }
    }
}

fn dispatch(request: Request, writer: &mut impl Write) -> Result<(), RunError> {
    match request {
        Request::Help(help) => writer.write_all(help.as_bytes())?,
        Request::Mcp => mcp::serve()?,
        Request::Run(command) => {
            let served = match connect()? {
                Some(mut client) => match ask_app(command, &mut client, writer) {
                    Err(RunError::Client(ClientError::Rpc(error)))
                        if error.portinel_reason() == Some(ErrorReason::Unavailable) =>
                    {
                        false
                    }
                    result => result.map(|()| true)?,
                },
                None => false,
            };
            if !served {
                run(
                    command,
                    &mut SystemPortSource::new()?,
                    &LoopbackHttpProbe::default(),
                    writer,
                )?;
            }
        }
        Request::App(command) => {
            let mut client = connect()?.ok_or(RunError::AppNotRunning)?;
            run_app(command, &mut client, &std::env::current_dir()?, writer)?;
        }
    }
    Ok(writer.flush()?)
}

/// Connects to the app's socket, or returns `None` when the app is not running.
fn connect() -> Result<Option<Client>, RunError> {
    let Some(path) = client_socket_path() else {
        return Ok(None);
    };
    match Client::connect(&path) {
        Ok(client) => Ok(Some(client)),
        Err(ClientError::NotRunning) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn ask_app(command: Command, client: &mut Client, writer: &mut impl Write) -> Result<(), RunError> {
    match command {
        Command::List { json, all } => {
            let listing: Listing = client.call(
                method::PORTS_LIST,
                Some(to_params(&PortsListParams {
                    include_system: all,
                    project: None,
                })),
            )?;
            write_listing(writer, &listing, json)?;
        }
        Command::Info(port) => {
            let info: PortInfo =
                client.call(method::PORT_INFO, Some(to_params(&PortInfoParams { port })))?;
            if !output::write_info(writer, &info)? {
                return Err(RunError::PortNotFound(port));
            }
        }
    }
    Ok(())
}

fn run(
    command: Command,
    source: &mut dyn PortSource,
    probe: &dyn HttpProbe,
    writer: &mut impl Write,
) -> Result<(), RunError> {
    match command {
        Command::List { json, all } => {
            let snapshot = snapshot(
                source,
                SnapshotOptions {
                    http_probe: Some(probe),
                    ..SnapshotOptions::default()
                },
            )?;
            write_listing(writer, &Listing::new(&snapshot, all), json)?;
        }
        Command::Info(port) => {
            let probe = SinglePortProbe { port, inner: probe };
            let snapshot = snapshot(
                source,
                SnapshotOptions {
                    http_probe: Some(&probe),
                    ..SnapshotOptions::default()
                },
            )?;
            if !output::write_info(writer, &PortInfo::new(&snapshot, port))? {
                return Err(RunError::PortNotFound(port));
            }
        }
    }
    Ok(())
}

fn write_listing(writer: &mut impl Write, listing: &Listing, json: bool) -> io::Result<()> {
    if json {
        output::write_json(writer, listing)
    } else {
        output::write_table(writer, listing)
    }
}

fn run_app(
    command: AppCommand,
    client: &mut Client,
    current: &Path,
    writer: &mut impl Write,
) -> Result<(), RunError> {
    match command {
        AppCommand::Logs {
            service,
            lines,
            project,
        } => {
            let root = project_root(current, project.as_deref())?;
            let params = ServiceLogsParams {
                root: root.clone(),
                id: service.clone(),
                lines: Some(lines),
            };
            let logs: ServiceLogs = client
                .call(method::SERVICE_LOGS, Some(to_params(&params)))
                .map_err(|error| service_error(error, &service, &root))?;
            output::write_lines(writer, &logs.lines)?;
        }
        AppCommand::Service {
            action,
            service,
            project,
        } => {
            let root = project_root(current, project.as_deref())?;
            let (name, done) = match action {
                ServiceAction::Start => (method::SERVICE_START, "Started"),
                ServiceAction::Stop => (method::SERVICE_STOP, "Stopped"),
                ServiceAction::Restart => (method::SERVICE_RESTART, "Restarted"),
            };
            // Start and stop wait for the service's own commands, which may take a while.
            client.set_timeout(None)?;
            let params = ServiceParams {
                root: root.clone(),
                id: service.clone(),
            };
            client
                .call::<Value>(name, Some(to_params(&params)))
                .map_err(|error| service_error(error, &service, &root))?;
            writeln!(writer, "{done} `{service}`.")?;
        }
        AppCommand::Annotate {
            port,
            title,
            blocks,
            ttl_seconds,
            origin,
        } => {
            let blocks = match blocks {
                None => Value::Array(Vec::new()),
                Some(path) => read_blocks(current, &path)?,
            };
            let params = PortAnnotateParams {
                origin,
                port,
                title,
                blocks,
                ttl_seconds,
            };
            client
                .call::<Value>(method::PORT_ANNOTATE, Some(to_params(&params)))
                .map_err(|error| match error {
                    ClientError::Rpc(error)
                        if error.portinel_reason() == Some(ErrorReason::NotFound) =>
                    {
                        RunError::PortNotFound(port)
                    }
                    error => error.into(),
                })?;
            writeln!(writer, "Annotated port {port}.")?;
        }
        AppCommand::ClearAnnotation { port, origin } => {
            let Cleared { cleared } = client.call(
                method::PORT_CLEAR_ANNOTATION,
                Some(to_params(&PortClearParams { origin, port })),
            )?;
            if cleared {
                writeln!(writer, "Cleared the annotation on port {port}.")?;
            } else {
                writeln!(writer, "No annotation from this origin on port {port}.")?;
            }
        }
    }
    Ok(())
}

/// Reads a JSON array of blocks from a file, or from standard input for `-`.
fn read_blocks(current: &Path, path: &Path) -> Result<Value, RunError> {
    use std::io::Read;

    const LIMIT: u64 = portinel_daemon::MAX_ANNOTATION_BYTES as u64 + 1;
    let mut input = String::new();
    if path == Path::new("-") {
        io::stdin().take(LIMIT).read_to_string(&mut input)?;
    } else {
        std::fs::File::open(current.join(path))?
            .take(LIMIT)
            .read_to_string(&mut input)?;
    }
    serde_json::from_str(&input).map_err(|_| RunError::InvalidBlocks)
}

fn service_error(error: ClientError, id: &str, root: &str) -> RunError {
    match error {
        ClientError::Rpc(error) if error.portinel_reason() == Some(ErrorReason::NotFound) => {
            RunError::UnknownService {
                id: id.into(),
                root: root.into(),
            }
        }
        error => error.into(),
    }
}

/// The canonical root of the Git repository that contains `project` (or `current`).
pub(crate) fn project_root(current: &Path, project: Option<&Path>) -> Result<String, RunError> {
    let folder = current.join(project.unwrap_or(Path::new(".")));
    let folder = folder
        .canonicalize()
        .map_err(|_| RunError::NotInProject(folder.clone()))?;
    resolve_project(&folder)
        .and_then(|project| project.root.canonicalize().ok())
        .and_then(|root| root.into_os_string().into_string().ok())
        .ok_or(RunError::NotInProject(folder))
}

fn to_params(params: &impl serde::Serialize) -> Value {
    serde_json::to_value(params).unwrap_or(Value::Null)
}

struct SinglePortProbe<'a> {
    port: u16,
    inner: &'a dyn HttpProbe,
}

impl HttpProbe for SinglePortProbe<'_> {
    fn probe(&self, port: u16) -> Option<HttpProbeResult> {
        if port == self.port {
            self.inner.probe(port)
        } else {
            None
        }
    }
}
