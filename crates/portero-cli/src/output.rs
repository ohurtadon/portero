use std::borrow::Cow;
use std::io::{self, Write};
use std::net::IpAddr;

use portero_core::{Category, HttpProbeResult, ProcessId, Protocol, Snapshot, SnapshotListener};
use serde::Serialize;

pub(super) fn write_table(
    writer: &mut impl Write,
    snapshot: &Snapshot,
    all: bool,
) -> io::Result<()> {
    if snapshot.projects.is_empty()
        && snapshot.no_project.is_empty()
        && (!all || snapshot.system.is_empty())
    {
        return writeln!(writer, "No listeners found.");
    }
    for group in &snapshot.projects {
        let name = terminal_text(&group.project.name);
        let root = group.project.root.to_string_lossy();
        let root = terminal_text(&root);
        if let Some(branch) = &group.project.branch {
            writeln!(writer, "{name} [{}] ({root})", terminal_text(branch))?;
        } else {
            writeln!(writer, "{name} ({root})")?;
        }
        write_rows(writer, &group.listeners)?;
    }
    if !snapshot.no_project.is_empty() {
        writeln!(writer, "No project")?;
        write_rows(writer, &snapshot.no_project)?;
    }
    if all && !snapshot.system.is_empty() {
        writeln!(writer, "System")?;
        write_rows(writer, &snapshot.system)?;
    }
    Ok(())
}

fn write_rows(writer: &mut impl Write, listeners: &[SnapshotListener]) -> io::Result<()> {
    writeln!(
        writer,
        "  {:<6} {:<8} {:<20} {:<5} TITLE",
        "PORT", "PID", "PROCESS", "HTTP"
    )?;
    for entry in listeners {
        let name = entry
            .process
            .as_ref()
            .map_or("-", |process| process.name.as_str());
        let status = entry
            .http
            .as_ref()
            .map_or_else(|| "-".into(), |http| http.status.to_string());
        let title = entry
            .http
            .as_ref()
            .and_then(|http| http.title.as_deref())
            .unwrap_or("-");
        writeln!(
            writer,
            "  {:<6} {:<8} {:<20} {:<5} {}",
            entry.listener.port,
            entry.listener.process.pid,
            terminal_text(name),
            status,
            terminal_text(title)
        )?;
    }
    Ok(())
}

pub(super) fn write_info(
    writer: &mut impl Write,
    snapshot: &Snapshot,
    port: u16,
) -> io::Result<bool> {
    let listeners = snapshot
        .projects
        .iter()
        .flat_map(|group| &group.listeners)
        .chain(&snapshot.no_project)
        .chain(&snapshot.system)
        .filter(|entry| entry.listener.port == port);
    let mut found = false;
    for entry in listeners {
        if found {
            writeln!(writer)?;
        }
        found = true;
        write_listener_info(writer, entry)?;
    }
    Ok(found)
}

fn write_listener_info(writer: &mut impl Write, entry: &SnapshotListener) -> io::Result<()> {
    let listener = &entry.listener;
    let protocol = match listener.protocol {
        Protocol::Tcp => "TCP",
        _ => "Unknown",
    };
    let category = match entry.category {
        Category::System => "System",
        Category::Development => "Development",
        Category::NoProject => "No project",
    };
    let addresses = listener
        .addresses
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(writer, "Port {} ({protocol}) · {category}", listener.port)?;
    writeln!(writer, "  Addresses: {addresses}")?;
    writeln!(writer, "  PID: {}", listener.process.pid)?;
    if let Some(process) = &entry.process {
        writeln!(writer, "  Process: {}", terminal_text(&process.name))?;
        if let Some(executable) = &process.executable {
            writeln!(
                writer,
                "  Executable: {}",
                terminal_text(&executable.to_string_lossy())
            )?;
        }
        if let Some(directory) = &process.cwd {
            writeln!(
                writer,
                "  Folder: {}",
                terminal_text(&directory.to_string_lossy())
            )?;
        }
        if let Some(project) = &process.project {
            writeln!(
                writer,
                "  Project: {} ({})",
                terminal_text(&project.name),
                terminal_text(&project.root.to_string_lossy())
            )?;
            if let Some(branch) = &project.branch {
                writeln!(writer, "  Branch: {}", terminal_text(branch))?;
            }
        }
        if !process.masked_arguments.is_empty() {
            writeln!(writer, "  Command line: {:?}", process.masked_arguments)?;
        }
    } else {
        writeln!(writer, "  Process: unavailable")?;
    }
    if let Some(http) = &entry.http {
        writeln!(writer, "  HTTP status: {}", http.status)?;
        if let Some(title) = &http.title {
            writeln!(writer, "  Title: {}", terminal_text(title))?;
        }
        if let Some(favicon) = &http.favicon_url {
            writeln!(writer, "  Favicon: {}", terminal_text(favicon))?;
        }
    } else {
        writeln!(writer, "  HTTP: unavailable")?;
    }
    Ok(())
}

fn terminal_text(text: &str) -> Cow<'_, str> {
    fn needs_escape(character: char) -> bool {
        character.is_control()
            || matches!(character, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }
    if !text.chars().any(needs_escape) {
        return Cow::Borrowed(text);
    }
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if needs_escape(character) {
            escaped.extend(character.escape_default());
        } else {
            escaped.push(character);
        }
    }
    Cow::Owned(escaped)
}

pub(super) fn write_json(
    writer: &mut impl Write,
    snapshot: &Snapshot,
    all: bool,
) -> io::Result<()> {
    let listing = Listing {
        version: 1,
        projects: snapshot
            .projects
            .iter()
            .map(|group| ProjectRow {
                root: group.project.root.to_string_lossy(),
                name: &group.project.name,
                branch: group.project.branch.as_deref(),
                listeners: group.listeners.iter().map(ListenerRow::from).collect(),
            })
            .collect(),
        no_project: snapshot.no_project.iter().map(ListenerRow::from).collect(),
        system: if all {
            snapshot.system.iter().map(ListenerRow::from).collect()
        } else {
            Vec::new()
        },
    };
    serde_json::to_writer_pretty(&mut *writer, &listing)?;
    writeln!(writer)
}

#[derive(Serialize)]
struct Listing<'a> {
    version: u8,
    projects: Vec<ProjectRow<'a>>,
    no_project: Vec<ListenerRow<'a>>,
    system: Vec<ListenerRow<'a>>,
}

#[derive(Serialize)]
struct ProjectRow<'a> {
    root: Cow<'a, str>,
    name: &'a str,
    branch: Option<&'a str>,
    listeners: Vec<ListenerRow<'a>>,
}

#[derive(Serialize)]
struct ListenerRow<'a> {
    port: u16,
    protocol: Protocol,
    addresses: &'a [IpAddr],
    process_id: ProcessId,
    process_name: Option<&'a str>,
    category: Category,
    http: Option<HttpRow<'a>>,
}

impl<'a> From<&'a SnapshotListener> for ListenerRow<'a> {
    fn from(entry: &'a SnapshotListener) -> Self {
        Self {
            port: entry.listener.port,
            protocol: entry.listener.protocol,
            addresses: &entry.listener.addresses,
            process_id: entry.listener.process,
            process_name: entry.process.as_ref().map(|process| process.name.as_str()),
            category: entry.category,
            http: entry.http.as_ref().map(HttpRow::from),
        }
    }
}

#[derive(Serialize)]
struct HttpRow<'a> {
    status: u16,
    title: Option<&'a str>,
    favicon_url: Option<&'a str>,
}

impl<'a> From<&'a HttpProbeResult> for HttpRow<'a> {
    fn from(http: &'a HttpProbeResult) -> Self {
        Self {
            status: http.status,
            title: http.title.as_deref(),
            favicon_url: http.favicon_url.as_deref(),
        }
    }
}
