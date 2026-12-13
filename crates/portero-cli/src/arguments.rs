use std::ffi::OsString;

const HELP: &str = "\
Portero lists local listening ports and their owning processes.

Usage:
  portero ls [--json] [--all]
  portero info <port>
  portero --help
";
const LIST_HELP: &str = "\
Usage: portero ls [--json] [--all]

  --json  Write a versioned JSON document.
  --all   Include system listeners.
";
const INFO_HELP: &str = "\
Usage: portero info <port>

Show all listeners on the given TCP port, including their process and project.
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Request {
    Help(&'static str),
    Run(Command),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Command {
    List { json: bool, all: bool },
    Info(u16),
}

pub(super) fn parse(args: &[OsString]) -> Result<Request, &'static str> {
    let Some((command, tail)) = args.split_first() else {
        return Ok(Request::Help(HELP));
    };
    match command.to_str() {
        Some("-h" | "--help") if tail.is_empty() => Ok(Request::Help(HELP)),
        Some("ls") => parse_list(tail),
        Some("info") => parse_info(tail),
        _ => Err("expected `ls` or `info`"),
    }
}

fn parse_list(args: &[OsString]) -> Result<Request, &'static str> {
    if let [flag] = args
        && matches!(flag.to_str(), Some("-h" | "--help"))
    {
        return Ok(Request::Help(LIST_HELP));
    }
    let (mut json, mut all) = (false, false);
    for flag in args {
        match flag.to_str() {
            Some("--json") if !json => json = true,
            Some("--all") if !all => all = true,
            _ => return Err("usage: `portero ls [--json] [--all]`"),
        }
    }
    Ok(Request::Run(Command::List { json, all }))
}

fn parse_info(args: &[OsString]) -> Result<Request, &'static str> {
    let [port] = args else {
        return Err("usage: `portero info <port>`");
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
    }
}
