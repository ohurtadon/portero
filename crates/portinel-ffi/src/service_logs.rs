use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::manifests::refreshed_panel_secrets;

const ROTATE_BYTES: u64 = 5 * 1024 * 1024;
const TAIL_BYTES: u64 = 256 * 1024;
const CONFIG_LIMIT: u32 = 4 * 1024 * 1024;
const LOG_WORKER_ARG: &str = "--portinel-internal-log-worker";

#[derive(Clone, Copy, Deserialize, Serialize)]
pub(crate) enum LogAction {
    Start,
    Stop,
}

#[derive(Deserialize, Serialize)]
struct LogInit {
    repository: PathBuf,
    service: String,
    action: LogAction,
    redactions: BTreeSet<String>,
    panel_sources: BTreeSet<PathBuf>,
}

/// Handles the app's internal redacting pipe before initializing its SwiftUI scenes.
/// Returns `None` during a regular app launch.
#[uniffi::export]
#[must_use]
pub fn run_service_log_worker() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(LOG_WORKER_ARG)) || args.next().is_some()
    {
        return None;
    }
    let result = (|| -> io::Result<()> {
        let mut input = io::stdin().lock();
        let mut length = [0; 4];
        input.read_exact(&mut length)?;
        let length = u32::from_be_bytes(length);
        if length > CONFIG_LIMIT {
            return Err(io::Error::other("invalid log setup"));
        }
        let mut config = vec![0; length as usize];
        input.read_exact(&mut config)?;
        let mut config: LogInit =
            serde_json::from_slice(&config).map_err(|_| io::Error::other("invalid log setup"))?;
        let path = LogPath::local(&config.repository, &config.service)?;
        let mut log = path.writer()?;
        log.header(config.action)?;
        let mut ack = io::stdout().lock();
        ack.write_all(b"1")?;
        ack.flush()?;
        drop(ack);
        redact(
            input,
            config.redactions,
            || refreshed_panel_secrets(&config.repository, &mut config.panel_sources),
            |bytes| log.append(bytes),
        )
    })();
    Some(i32::from(result.is_err()))
}

pub(crate) fn capture(
    repository: &Path,
    service: &str,
    action: LogAction,
    redactions: BTreeSet<String>,
    panel_sources: BTreeSet<PathBuf>,
) -> io::Result<(Child, io::PipeWriter)> {
    let config = serde_json::to_vec(&LogInit {
        repository: repository.into(),
        service: service.into(),
        action,
        redactions,
        panel_sources,
    })
    .map_err(|_| io::Error::other("could not set up log worker"))?;
    let length = u32::try_from(config.len())
        .ok()
        .filter(|&length| length <= CONFIG_LIMIT)
        .ok_or_else(|| io::Error::other("log setup exceeds size limit"))?;
    let (reader, mut writer) = io::pipe()?;
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg(LOG_WORKER_ARG)
        .stdin(reader)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    let started = (|| -> io::Result<()> {
        writer.write_all(&length.to_be_bytes())?;
        writer.write_all(&config)?;
        let mut ack = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("missing log worker acknowledgement"))?;
        #[cfg(unix)]
        {
            use rustix::event::{PollFd, PollFlags, Timespec, poll};
            let mut ready = [PollFd::new(&ack, PollFlags::IN)];
            if poll(
                &mut ready,
                Some(&Timespec {
                    tv_sec: 5,
                    tv_nsec: 0,
                }),
            )? == 0
            {
                return Err(io::Error::other("log worker setup timed out"));
            }
        }
        let mut byte = [0];
        ack.read_exact(&mut byte)?;
        if byte != *b"1" {
            return Err(io::Error::other("log worker could not start"));
        }
        Ok(())
    })();
    if let Err(error) = started {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok((child, writer))
}

pub(crate) struct LogPath {
    directory: PathBuf,
    base: String,
}

impl LogPath {
    pub(crate) fn local(repository: &Path, id: &str) -> io::Result<Self> {
        let home =
            std::env::home_dir().ok_or_else(|| io::Error::other("home directory unavailable"))?;
        Self::new(&home.join("Library/Logs/Portinel"), repository, id)
    }

    fn new(root: &Path, repository: &Path, id: &str) -> io::Result<Self> {
        if !repository.is_absolute() || id.is_empty() {
            return Err(io::Error::other("invalid log identity"));
        }
        let name = repository
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or("project");
        let slug: String = name
            .chars()
            .take(32)
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let directory = root.join(format!(
            "{slug}-{}",
            digest(repository.as_os_str().as_encoded_bytes())
        ));
        let base = if id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            id.into()
        } else {
            format!("~{}", digest(id.as_bytes()))
        };
        Ok(Self { directory, base })
    }

    pub(crate) fn tail(&self) -> io::Result<String> {
        self.check_directories()?;
        let lock = private_file(&self.path("lock"), false)?;
        lock.lock_shared()?;
        let mut bytes = Vec::new();
        read_tail(
            private_file(&self.path("log"), false)?,
            TAIL_BYTES,
            &mut bytes,
        )?;
        if (bytes.len() as u64) < TAIL_BYTES {
            let available = TAIL_BYTES - bytes.len() as u64;
            if let Ok(file) = private_file(&self.path("log.1"), false) {
                let mut older = Vec::new();
                read_tail(file, available, &mut older)?;
                older.extend(bytes);
                bytes = older;
            }
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub(crate) fn exists(&self) -> bool {
        self.check_directories().is_ok() && private_file(&self.path("log"), false).is_ok()
    }

    fn path(&self, suffix: &str) -> PathBuf {
        self.directory.join(format!("{}.{suffix}", self.base))
    }

    fn root(&self) -> io::Result<&Path> {
        self.directory
            .parent()
            .ok_or_else(|| io::Error::other("log root unavailable"))
    }

    fn check_directories(&self) -> io::Result<()> {
        ensure_private_dir(self.root()?)?;
        ensure_private_dir(&self.directory)
    }

    fn writer(&self) -> io::Result<RotatingLog<'_>> {
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        let root = self.root()?;
        builder.recursive(true).create(root)?;
        ensure_private_dir(root)?;
        if let Err(error) = builder.recursive(false).create(&self.directory)
            && error.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(error);
        }
        ensure_private_dir(&self.directory)?;
        Ok(RotatingLog {
            path: self,
            lock: private_file(&self.path("lock"), true)?,
            limit: ROTATE_BYTES,
        })
    }
}

struct RotatingLog<'a> {
    path: &'a LogPath,
    lock: File,
    limit: u64,
}

impl RotatingLog<'_> {
    fn header(&mut self, action: LogAction) -> io::Result<()> {
        let action = match action {
            LogAction::Start => "start",
            LogAction::Stop => "stop",
        };
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.append(format!("\n--- Portinel {action} at Unix time {timestamp} ---\n").as_bytes())
    }

    fn append(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        self.lock.lock()?;
        let result = (|| -> io::Result<()> {
            let path = self.path.path("log");
            while !bytes.is_empty() {
                let mut file = private_file(&path, true)?;
                let length = file.metadata()?.len();
                if length >= self.limit {
                    fs::rename(&path, self.path.path("log.1"))?;
                    file = private_file(&path, true)?;
                }
                let left = usize::try_from(self.limit - file.metadata()?.len())
                    .map_err(io::Error::other)?;
                let split = left.min(bytes.len());
                file.write_all(&bytes[..split])?;
                bytes = &bytes[split..];
            }
            Ok(())
        })();
        result.and(self.lock.unlock())
    }
}

fn read_tail(mut file: File, limit: u64, bytes: &mut Vec<u8>) -> io::Result<()> {
    file.seek(SeekFrom::Start(
        file.metadata()?.len().saturating_sub(limit),
    ))?;
    file.take(limit).read_to_end(bytes)?;
    Ok(())
}

fn ensure_private_dir(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || !has_mode(&metadata, 0o700) {
        return Err(io::Error::other("log directory is not private"));
    }
    Ok(())
}

fn private_file(path: &Path, append: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).append(append).create(append);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || !has_mode(&metadata, 0o600) {
        return Err(io::Error::other("log file is not private"));
    }
    Ok(file)
}

fn has_mode(metadata: &fs::Metadata, mode: u32) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o777 == mode
    }
    #[cfg(not(unix))]
    {
        let _ = (metadata, mode);
        false
    }
}

fn digest(bytes: &[u8]) -> String {
    let mut result = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

fn redact(
    mut input: impl Read,
    mut values: BTreeSet<String>,
    mut refresh: impl FnMut() -> io::Result<BTreeSet<String>>,
    mut emit: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    values.remove("");
    let mut matcher = build_matcher(&values)?;
    let mut buffer = Vec::new();
    let mut sanitized = Vec::new();
    let mut chunk = [0; 8192];
    let mut withheld = false;
    loop {
        let length = input.read(&mut chunk)?;
        // Read panel sources after receiving bytes so a credential published by the service
        // before it printed the value is included. Keep older literals for buffered output.
        let Ok(mut current) = refresh() else {
            buffer.clear();
            if !withheld {
                emit(b"[redacted]\n")?;
                withheld = true;
            }
            if length == 0 {
                return Ok(());
            }
            continue;
        };
        withheld = false;
        current.remove("");
        let count = values.len();
        values.extend(current);
        if values.len() != count {
            if values.iter().map(String::len).sum::<usize>() > CONFIG_LIMIT as usize {
                emit(b"[redacted]\n")?;
                io::copy(&mut input, &mut io::sink())?;
                return Ok(());
            }
            matcher = build_matcher(&values)?;
        }
        buffer.extend_from_slice(&chunk[..length]);
        let safe_end = if length == 0 {
            buffer.len()
        } else {
            buffer
                .len()
                .saturating_sub(matcher.max_pattern_len().saturating_sub(1))
        };
        let mut written = 0;
        for found in matcher.find_iter(&buffer) {
            if found.start() >= safe_end {
                break;
            }
            sanitized.extend_from_slice(&buffer[written..found.start()]);
            sanitized.extend_from_slice(b"[redacted]");
            written = found.end();
        }
        if written < safe_end {
            sanitized.extend_from_slice(&buffer[written..safe_end]);
        }
        if !sanitized.is_empty() {
            emit(&sanitized)?;
            sanitized.clear();
        }
        buffer.drain(..written.max(safe_end));
        if length == 0 {
            return Ok(());
        }
    }
}

fn build_matcher(values: &BTreeSet<String>) -> io::Result<AhoCorasick> {
    AhoCorasickBuilder::new()
        .match_kind(MatchKind::LeftmostLongest)
        .build(values)
        .map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    struct Chunked<'a>(&'a [u8]);

    impl Read for Chunked<'_> {
        fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
            let limit = target.len().min(3);
            self.0.read(&mut target[..limit])
        }
    }

    struct PanelOutput {
        panel: PathBuf,
        reads: VecDeque<(Option<&'static str>, &'static [u8])>,
    }

    impl Read for PanelOutput {
        fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
            let Some((update, mut output)) = self.reads.pop_front() else {
                return Ok(0);
            };
            if let Some(update) = update {
                fs::write(&self.panel, update)?;
            }
            output.read(target)
        }
    }

    #[test]
    fn reads_generated_and_rotated_panel_secrets_before_persisting_output() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::write(
            root.join("portinel.json"),
            r#"{"version":1,"services":[],"panels":[{"id":"example","title":"Example","source":"panel.json"}]}"#,
        )
        .unwrap();
        let input = PanelOutput {
            panel: root.join("panel.json"),
            reads: VecDeque::from([
                (None, b"unverified output\n".as_slice()),
                (
                    Some(r#"[{"type":"secret","label":"Key","value":"fixture-first"}]"#),
                    b"listening fixture-first\n",
                ),
                (
                    Some(
                        r#"[{"type":"table","columns":["Key"],"rows":[["fixture-second"]],"secret_columns":["Key"]}]"#,
                    ),
                    b"rotated fixture-first fixture-second\n",
                ),
                (Some("["), b"discard while the source is invalid\n"),
                (Some("[]"), b"ready fixture-second\n"),
            ]),
        };
        let mut output = Vec::new();
        let mut sources = BTreeSet::new();
        redact(
            input,
            BTreeSet::new(),
            || refreshed_panel_secrets(&root, &mut sources),
            |chunk| output.write_all(chunk),
        )
        .unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(!output.contains("fixture-"));
        assert!(!output.contains("unverified"));
        assert!(!output.contains("discard"));
        assert!(output.contains("listening [redacted]"));
        assert!(output.contains("rotated [redacted] [redacted]"));
        assert!(output.contains("ready [redacted]"));
    }

    #[test]
    fn redacts_overlapping_literals_even_across_reads() {
        let values = BTreeSet::from(["abc".into(), "abcdef".into(), "second value".into()]);
        let mut output = Vec::new();
        redact(
            Chunked(b"before abcdef abc second value after"),
            values,
            || Ok(BTreeSet::new()),
            |chunk| output.write_all(chunk),
        )
        .unwrap();
        assert_eq!(output, b"before [redacted] [redacted] [redacted] after");
    }

    #[test]
    fn empty_redaction_list_preserves_output() {
        let mut output = Vec::new();
        redact(
            Chunked(b"example"),
            BTreeSet::new(),
            || Ok(BTreeSet::new()),
            |chunk| output.write_all(chunk),
        )
        .unwrap();
        assert_eq!(output, b"example");
    }

    #[test]
    #[cfg(unix)]
    fn private_logs_keep_one_rotated_segment_in_order() {
        let temp = tempfile::tempdir().unwrap();
        let repository = temp.path().join("source/example");
        let root = temp.path().join("logs");
        let path = LogPath::new(&root, &repository, "../example").unwrap();
        let different =
            LogPath::new(&root, &temp.path().join("other/example"), "../example").unwrap();
        assert_ne!(path.directory, different.directory);
        assert_eq!(path.path("log").parent(), Some(path.directory.as_path()));
        let mut writer = path.writer().unwrap();
        writer.limit = 4;
        writer.append(b"zeroone!two!ok").unwrap();
        assert_eq!(fs::read(path.path("log.1")).unwrap(), b"two!");
        assert_eq!(path.tail().unwrap(), "two!ok");
        assert!(has_mode(&fs::metadata(root).unwrap(), 0o700));
        assert!(has_mode(&fs::metadata(path.path("log")).unwrap(), 0o600));
    }
}
