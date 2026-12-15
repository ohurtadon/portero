use std::borrow::Cow;
use std::io::{self, Write};

use portinel_core::{Category, Protocol};
use portinel_daemon::socket::protocol::{ListenerDetail, ListenerRow, Listing, PortInfo};

pub(super) fn write_table(writer: &mut impl Write, listing: &Listing) -> io::Result<()> {
    if listing.projects.is_empty() && listing.no_project.is_empty() && listing.system.is_empty() {
        return writeln!(writer, "No listeners found.");
    }
    for group in &listing.projects {
        let name = terminal_text(&group.name);
        let root = terminal_text(&group.root);
        if let Some(branch) = &group.branch {
            writeln!(writer, "{name} [{}] ({root})", terminal_text(branch))?;
        } else {
            writeln!(writer, "{name} ({root})")?;
        }
        write_rows(writer, &group.listeners)?;
    }
    if !listing.no_project.is_empty() {
        writeln!(writer, "No project")?;
        write_rows(writer, &listing.no_project)?;
    }
    if !listing.system.is_empty() {
        writeln!(writer, "System")?;
        write_rows(writer, &listing.system)?;
    }
    Ok(())
}

fn write_rows(writer: &mut impl Write, listeners: &[ListenerRow]) -> io::Result<()> {
    writeln!(
        writer,
        "  {:<6} {:<8} {:<20} {:<5} TITLE",
        "PORT", "PID", "PROCESS", "HTTP"
    )?;
    for entry in listeners {
        let name = entry.process_name.as_deref().unwrap_or("-");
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
            entry.port,
            entry.process_id.pid,
            terminal_text(name),
            status,
            terminal_text(title)
        )?;
    }
    Ok(())
}

pub(super) fn write_info(writer: &mut impl Write, info: &PortInfo) -> io::Result<bool> {
    for (index, entry) in info.listeners.iter().enumerate() {
        if index > 0 {
            writeln!(writer)?;
        }
        write_listener_info(writer, entry)?;
    }
    Ok(!info.listeners.is_empty())
}

fn write_listener_info(writer: &mut impl Write, entry: &ListenerDetail) -> io::Result<()> {
    let listener = &entry.row;
    let protocol = match listener.protocol {
        Protocol::Tcp => "TCP",
        _ => "Unknown",
    };
    let category = match listener.category {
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
    writeln!(writer, "  PID: {}", listener.process_id.pid)?;
    if let Some(process) = &entry.process {
        writeln!(writer, "  Process: {}", terminal_text(&process.name))?;
        if let Some(executable) = &process.executable {
            writeln!(writer, "  Executable: {}", terminal_text(executable))?;
        }
        if let Some(directory) = &process.cwd {
            writeln!(writer, "  Folder: {}", terminal_text(directory))?;
        }
        if let Some(project) = &process.project {
            writeln!(
                writer,
                "  Project: {} ({})",
                terminal_text(&project.name),
                terminal_text(&project.root)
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
    if let Some(container) = &entry.container {
        writeln!(writer, "  Container: {}", terminal_text(&container.name))?;
        if let Some(image) = &container.image {
            writeln!(writer, "  Image: {}", terminal_text(image))?;
        }
    }
    if let Some(http) = &listener.http {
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
    for annotation in &listener.annotations {
        writeln!(
            writer,
            "  Annotation: {} (from {})",
            terminal_text(&annotation.title),
            terminal_text(&annotation.origin)
        )?;
    }
    Ok(())
}

/// Writes untrusted log output with control characters escaped.
pub(super) fn write_lines(writer: &mut impl Write, lines: &[String]) -> io::Result<()> {
    for line in lines {
        writeln!(writer, "{}", terminal_text(line))?;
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

pub(super) fn write_json(writer: &mut impl Write, listing: &Listing) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *writer, listing)?;
    writeln!(writer)
}
