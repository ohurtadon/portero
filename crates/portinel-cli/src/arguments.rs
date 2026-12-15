use std::ffi::OsString;
use std::path::PathBuf;

use portinel_daemon::MAX_TTL_SECONDS;
use portinel_daemon::socket::protocol::{DEFAULT_LOG_LINES, MAX_LOG_LINES};

/// Origin of annotations written with `portinel annotate`.
pub(super) const CLI_ORIGIN: &str = "portinel CLI";

const HELP: &str = "\
Portinel lists local listening ports and their owning processes.

Usage:
  portinel ls [--json] [--all]
  portinel info <port>
  portinel logs <service> [--lines <n>] [--project <dir>]
  portinel start|stop|restart <service> [--project <dir>]
  portinel annotate <port> --title <text> [--blocks <file>] [--ttl <seconds>]
  portinel annotate <port> --clear
  portinel mcp
  portinel --help

`ls` and `info` ask the Portinel app when it is running and scan directly otherwise.
`logs`, `start`, `stop`, `restart` and `annotate` need the app; services run only
when you trusted their `portinel.json` in the app. `mcp` serves the Model Context
Protocol on stdin and stdout for coding agents.
";
const LIST_HELP: &str = "\
Usage: portinel ls [--json] [--all]

  --json  Write a versioned JSON document.
  --all   Include system listeners.
";
const INFO_HELP: &str = "\
Usage: portinel info <port>

Show all listeners on the given TCP port, including their process and project.
";
const LOGS_HELP: &str = "\
Usage: portinel logs <service> [--lines <n>] [--project <dir>]

Print the end of the log Portinel keeps for a service it launched.

  --lines <n>      Number of lines, 1 to 2000 (default 200).
  --project <dir>  Any folder inside the project (default: the current folder).
";
const SERVICE_HELP: &str = "\
Usage: portinel start|stop|restart <service> [--project <dir>]

Start, stop or restart a service declared in the project's portinel.json. The Portinel
app must be running and the manifest must be trusted in the app.

  --project <dir>  Any folder inside the project (default: the current folder).
";

const ANNOTATE_HELP: &str = "\
Usage: portinel annotate <port> --title <text> [--blocks <file>] [--ttl <seconds>] [--origin <name>]
       portinel annotate <port> --clear [--origin <name>]

Show a note on a listening port in the Portinel menu bar. It is bound to the process
listening now and disappears when that process exits or the TTL ends.

  --title <text>     Title (up to 200 characters).
  --blocks <file>    JSON array of typed blocks (`-` reads standard input).
  --ttl <seconds>    Lifetime, 1 to 86400 seconds.
  --origin <name>    Name shown as the author (default: portinel CLI).
  --clear            Remove the annotation written with this origin.
";
const MCP_HELP: &str = "\
Usage: portinel mcp

Serve the Model Context Protocol on stdin and stdout. Register it in an agent, for
example: claude mcp add portinel -- portinel mcp
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Request {
    Help(&'static str),
    /// The MCP server.
    Mcp,
    /// Read-only commands, served by the app or by a direct scan.
    Run(Command),
    /// Commands that need the running app.
    App(AppCommand),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Command {
    List { json: bool, all: bool },
    Info(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AppCommand {
    Logs {
        service: String,
        lines: usize,
        project: Option<PathBuf>,
    },
    Service {
        action: ServiceAction,
        service: String,
        project: Option<PathBuf>,
    },
    Annotate {
        port: u16,
        title: String,
        blocks: Option<PathBuf>,
        ttl_seconds: Option<u64>,
        origin: String,
    },
    ClearAnnotation {
        port: u16,
        origin: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ServiceAction {
    Start,
    Stop,
    Restart,
}

pub(super) fn parse(args: &[OsString]) -> Result<Request, &'static str> {
    let Some((command, tail)) = args.split_first() else {
        return Ok(Request::Help(HELP));
    };
    match command.to_str() {
        Some("-h" | "--help") if tail.is_empty() => Ok(Request::Help(HELP)),
        Some("ls") => parse_list(tail),
        Some("info") => parse_info(tail),
        Some("logs") => parse_logs(tail),
        Some("start") => parse_service(ServiceAction::Start, tail),
        Some("stop") => parse_service(ServiceAction::Stop, tail),
        Some("restart") => parse_service(ServiceAction::Restart, tail),
        Some("annotate") => parse_annotate(tail),
        Some("mcp") if is_help(tail) => Ok(Request::Help(MCP_HELP)),
        Some("mcp") if tail.is_empty() => Ok(Request::Mcp),
        Some("mcp") => Err("usage: `portinel mcp`"),
        _ => Err("expected `ls`, `info`, `logs`, `start`, `stop`, `restart`, `annotate` or `mcp`"),
    }
}

fn is_help(args: &[OsString]) -> bool {
    matches!(args, [flag] if matches!(flag.to_str(), Some("-h" | "--help")))
}

fn parse_list(args: &[OsString]) -> Result<Request, &'static str> {
    if is_help(args) {
        return Ok(Request::Help(LIST_HELP));
    }
    let (mut json, mut all) = (false, false);
    for flag in args {
        match flag.to_str() {
            Some("--json") if !json => json = true,
            Some("--all") if !all => all = true,
            _ => return Err("usage: `portinel ls [--json] [--all]`"),
        }
    }
    Ok(Request::Run(Command::List { json, all }))
}

fn parse_port(value: Option<&OsString>) -> Option<u16> {
    value?
        .to_str()
        .filter(|port| port.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|port| port.parse().ok())
        .filter(|&port| port != 0)
}

fn parse_annotate(args: &[OsString]) -> Result<Request, &'static str> {
    const USAGE: &str = "usage: `portinel annotate <port> --title <text> [--blocks <file>] [--ttl <seconds>]` or `portinel annotate <port> --clear`";
    if is_help(args) {
        return Ok(Request::Help(ANNOTATE_HELP));
    }
    let Some((port, rest)) = args.split_first() else {
        return Err(USAGE);
    };
    let port = parse_port(Some(port)).ok_or("port must be a number between 1 and 65535")?;
    let (mut title, mut blocks, mut ttl, mut origin, mut clear) = (None, None, None, None, false);
    let mut rest = rest.iter();
    while let Some(arg) = rest.next() {
        match arg.to_str() {
            Some("--title") if title.is_none() => {
                title = Some(
                    rest.next()
                        .and_then(|value| value.to_str())
                        .ok_or(USAGE)?
                        .to_owned(),
                );
            }
            Some("--blocks") if blocks.is_none() => blocks = Some(rest.next().ok_or(USAGE)?.into()),
            Some("--ttl") if ttl.is_none() => {
                ttl = Some(
                    rest.next()
                        .and_then(|value| value.to_str())
                        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
                        .and_then(|value| value.parse().ok())
                        .filter(|ttl| (1..=MAX_TTL_SECONDS).contains(ttl))
                        .ok_or("--ttl must be a number of seconds between 1 and 86400")?,
                );
            }
            Some("--origin") if origin.is_none() => {
                origin = Some(
                    rest.next()
                        .and_then(|value| value.to_str())
                        .ok_or(USAGE)?
                        .to_owned(),
                );
            }
            Some("--clear") if !clear => clear = true,
            _ => return Err(USAGE),
        }
    }
    let origin = origin.unwrap_or_else(|| CLI_ORIGIN.into());
    if clear {
        if title.is_some() || blocks.is_some() || ttl.is_some() {
            return Err(USAGE);
        }
        return Ok(Request::App(AppCommand::ClearAnnotation { port, origin }));
    }
    Ok(Request::App(AppCommand::Annotate {
        port,
        title: title.ok_or(USAGE)?,
        blocks,
        ttl_seconds: ttl,
        origin,
    }))
}

fn parse_info(args: &[OsString]) -> Result<Request, &'static str> {
    let [port] = args else {
        return Err("usage: `portinel info <port>`");
    };
    if matches!(port.to_str(), Some("-h" | "--help")) {
        return Ok(Request::Help(INFO_HELP));
    }
    port.to_str()
        .filter(|port| port.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|port| port.parse().ok())
        .filter(|&port| port != 0)
        .map(|port| Request::Run(Command::Info(port)))
        .ok_or("port must be a number between 1 and 65535")
}

fn parse_logs(args: &[OsString]) -> Result<Request, &'static str> {
    const USAGE: &str = "usage: `portinel logs <service> [--lines <n>] [--project <dir>]`";
    if is_help(args) {
        return Ok(Request::Help(LOGS_HELP));
    }
    let (mut service, mut lines, mut project) = (None, None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--lines" | "-n") if lines.is_none() => {
                lines = Some(
                    args.next()
                        .and_then(|value| value.to_str())
                        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
                        .and_then(|value| value.parse().ok())
                        .filter(|lines| (1..=MAX_LOG_LINES).contains(lines))
                        .ok_or("--lines must be a number between 1 and 2000")?,
                );
            }
            Some("--project") if project.is_none() => {
                project = Some(args.next().ok_or(USAGE)?.into());
            }
            Some(id) if service.is_none() && !id.starts_with('-') => service = Some(id.to_owned()),
            _ => return Err(USAGE),
        }
    }
    Ok(Request::App(AppCommand::Logs {
        service: service.ok_or(USAGE)?,
        lines: lines.unwrap_or(DEFAULT_LOG_LINES),
        project,
    }))
}

fn parse_service(action: ServiceAction, args: &[OsString]) -> Result<Request, &'static str> {
    const USAGE: &str = "usage: `portinel start|stop|restart <service> [--project <dir>]`";
    if is_help(args) {
        return Ok(Request::Help(SERVICE_HELP));
    }
    let (mut service, mut project) = (None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--project") if project.is_none() => {
                project = Some(args.next().ok_or(USAGE)?.into());
            }
            Some(id) if service.is_none() && !id.starts_with('-') => service = Some(id.to_owned()),
            _ => return Err(USAGE),
        }
    }
    Ok(Request::App(AppCommand::Service {
        action,
        service: service.ok_or(USAGE)?,
        project,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_args(args: &[&str]) -> Result<Request, &'static str> {
        parse(&args.iter().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn accepts_list_options_in_either_order() {
        let expected = Ok(Request::Run(Command::List {
            json: true,
            all: true,
        }));
        assert_eq!(parse_args(&["ls", "--json", "--all"]), expected);
        assert_eq!(parse_args(&["ls", "--all", "--json"]), expected);
        assert_eq!(
            parse_args(&["ls"]),
            Ok(Request::Run(Command::List {
                json: false,
                all: false
            }))
        );
    }

    #[test]
    fn validates_ports_and_rejects_extra_arguments() {
        assert_eq!(
            parse_args(&["info", "65535"]),
            Ok(Request::Run(Command::Info(65535)))
        );
        for port in ["0", "65536", "-1", "+2", "web"] {
            assert!(parse_args(&["info", port]).is_err(), "{port}");
        }
        assert!(parse_args(&["info"]).is_err());
        assert!(parse_args(&["info", "3000", "--all"]).is_err());
        assert!(parse_args(&["ls", "--token=example-value"]).is_err());
    }

    #[test]
    fn handles_help_without_a_scan() {
        assert_eq!(parse_args(&[]), Ok(Request::Help(HELP)));
        assert_eq!(parse_args(&["--help"]), Ok(Request::Help(HELP)));
        assert_eq!(parse_args(&["ls", "--help"]), Ok(Request::Help(LIST_HELP)));
        assert_eq!(
            parse_args(&["info", "--help"]),
            Ok(Request::Help(INFO_HELP))
        );
        assert_eq!(parse_args(&["logs", "-h"]), Ok(Request::Help(LOGS_HELP)));
        assert_eq!(
            parse_args(&["restart", "--help"]),
            Ok(Request::Help(SERVICE_HELP))
        );
    }

    #[test]
    fn parses_logs_with_bounded_line_counts() {
        assert_eq!(
            parse_args(&["logs", "web"]),
            Ok(Request::App(AppCommand::Logs {
                service: "web".into(),
                lines: 200,
                project: None,
            }))
        );
        assert_eq!(
            parse_args(&["logs", "--project", "/work/app", "-n", "2000", "web"]),
            Ok(Request::App(AppCommand::Logs {
                service: "web".into(),
                lines: 2000,
                project: Some("/work/app".into()),
            }))
        );
        for lines in ["0", "2001", "-5", "ten"] {
            assert!(parse_args(&["logs", "web", "--lines", lines]).is_err());
        }
        assert!(parse_args(&["logs"]).is_err());
        assert!(parse_args(&["logs", "web", "db"]).is_err());
        assert!(parse_args(&["logs", "web", "--lines"]).is_err());
    }

    #[test]
    fn parses_service_actions_and_rejects_unknown_flags() {
        for (word, action) in [
            ("start", ServiceAction::Start),
            ("stop", ServiceAction::Stop),
            ("restart", ServiceAction::Restart),
        ] {
            assert_eq!(
                parse_args(&[word, "web", "--project", "../app"]),
                Ok(Request::App(AppCommand::Service {
                    action,
                    service: "web".into(),
                    project: Some("../app".into()),
                }))
            );
        }
        assert!(parse_args(&["start"]).is_err());
        assert!(parse_args(&["start", "--trust", "web"]).is_err());
        assert!(parse_args(&["stop", "web", "--project"]).is_err());
    }

    #[test]
    fn parses_annotations_and_mcp() {
        assert_eq!(
            parse_args(&[
                "annotate", "3000", "--title", "API", "--blocks", "-", "--ttl", "60"
            ]),
            Ok(Request::App(AppCommand::Annotate {
                port: 3000,
                title: "API".into(),
                blocks: Some("-".into()),
                ttl_seconds: Some(60),
                origin: CLI_ORIGIN.into(),
            }))
        );
        assert_eq!(
            parse_args(&["annotate", "3000", "--clear", "--origin", "Codex"]),
            Ok(Request::App(AppCommand::ClearAnnotation {
                port: 3000,
                origin: "Codex".into(),
            }))
        );
        assert!(parse_args(&["annotate", "3000"]).is_err());
        assert!(parse_args(&["annotate", "0", "--title", "API"]).is_err());
        assert!(parse_args(&["annotate", "3000", "--title", "API", "--ttl", "86401"]).is_err());
        assert!(parse_args(&["annotate", "3000", "--clear", "--title", "API"]).is_err());
        assert_eq!(parse_args(&["mcp"]), Ok(Request::Mcp));
        assert_eq!(parse_args(&["mcp", "--help"]), Ok(Request::Help(MCP_HELP)));
        assert!(parse_args(&["mcp", "--stdio"]).is_err());
    }
}
