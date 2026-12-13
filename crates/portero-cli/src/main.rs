//! The `portero` command-line interface for local listening ports.

mod arguments;
mod output;
#[cfg(test)]
mod tests;

use std::io::{self, Write};
use std::process::ExitCode;

use portero_core::{
    HttpProbe, HttpProbeResult, LoopbackHttpProbe, PortSource, SnapshotOptions, SourceError,
    SystemPortSource, snapshot,
};

use arguments::{Command, Request};

#[derive(Debug, thiserror::Error)]
enum RunError {
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error(transparent)]
    Output(#[from] io::Error),
    #[error("no listener found on port {0}")]
    PortNotFound(u16),
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let request = match arguments::parse(&args) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("portero: {error}\nRun `portero --help` for usage.");
            return ExitCode::from(2);
        }
    };

    let mut stdout = io::stdout().lock();
    match dispatch(request, &mut stdout) {
        Ok(()) => ExitCode::SUCCESS,
        Err(RunError::Output(error)) if error.kind() == io::ErrorKind::BrokenPipe => {
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("portero: {error}");
            ExitCode::FAILURE
        }
    }
}

fn dispatch(request: Request, writer: &mut impl Write) -> Result<(), RunError> {
    match request {
        Request::Help(help) => writer.write_all(help.as_bytes())?,
        Request::Run(command) => run(
            command,
            &mut SystemPortSource::new()?,
            &LoopbackHttpProbe::default(),
            writer,
        )?,
    }
    Ok(writer.flush()?)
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
            if json {
                output::write_json(writer, &snapshot, all)?;
            } else {
                output::write_table(writer, &snapshot, all)?;
            }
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
            if !output::write_info(writer, &snapshot, port)? {
                return Err(RunError::PortNotFound(port));
            }
        }
    }
    Ok(())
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
