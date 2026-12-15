//! A blocking client for the app's socket, used by the CLI.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::protocol::{Request, Response, RpcError};
use super::server::private_directory;

/// Overrides the socket the CLI connects to. The app always serves [`app_socket_path`].
pub const SOCKET_ENV: &str = "PORTINEL_SOCKET";
/// Read timeout for calls that only read state.
pub const READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;

/// The socket served by the app: `~/Library/Application Support/Portinel/portinel.sock` on macOS.
#[must_use]
pub fn app_socket_path() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        std::env::home_dir()
            .map(|home| home.join("Library/Application Support/Portinel/portinel.sock"))
    } else {
        None
    }
}

/// The socket the CLI uses: `PORTINEL_SOCKET` when set, otherwise [`app_socket_path`].
#[must_use]
pub fn client_socket_path() -> Option<PathBuf> {
    match std::env::var_os(SOCKET_ENV) {
        Some(path) if !path.is_empty() => Some(PathBuf::from(path)),
        _ => app_socket_path(),
    }
}

/// Why a socket call failed.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Nothing is serving the socket.
    #[error("the Portinel app is not running")]
    NotRunning,
    /// The socket's directory is not private to this user, so it is not used.
    #[error("refusing to use a socket in a directory other users can access")]
    InsecureDirectory,
    /// The server answered with an error.
    #[error(transparent)]
    Rpc(#[from] RpcError),
    /// The server's answer could not be read.
    #[error("invalid response from the Portinel app")]
    Protocol,
    /// Reading or writing the socket failed.
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// A connection to the app's socket.
pub struct Client {
    stream: BufReader<UnixStream>,
    next_id: u64,
}

impl Client {
    /// Connects to `path` after checking that its directory is private to this user.
    ///
    /// # Errors
    /// Returns [`ClientError::NotRunning`] when nothing serves the socket.
    pub fn connect(path: &Path) -> Result<Self, ClientError> {
        let directory = path.parent().ok_or(ClientError::NotRunning)?;
        match std::fs::symlink_metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(ClientError::NotRunning);
            }
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
        if !private_directory(directory)? {
            return Err(ClientError::InsecureDirectory);
        }
        let stream = UnixStream::connect(path).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => ClientError::NotRunning,
            _ => ClientError::Io(error),
        })?;
        stream.set_read_timeout(Some(READ_TIMEOUT))?;
        Ok(Self {
            stream: BufReader::new(stream),
            next_id: 1,
        })
    }

    /// Sets how long a call waits for its answer. `None` waits indefinitely.
    ///
    /// # Errors
    /// Returns an error if the socket rejects the option.
    pub fn set_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.stream.get_ref().set_read_timeout(timeout)
    }

    /// Calls `method` and decodes its result. Notifications received meanwhile are skipped.
    ///
    /// # Errors
    /// Returns the server's error, or an I/O or decoding failure.
    pub fn call<T: DeserializeOwned>(
        &mut self,
        method: &str,
        params: Option<Value>,
    ) -> Result<T, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let request = Request {
            jsonrpc: "2.0".into(),
            id: Some(id.into()),
            method: method.into(),
            params,
        };
        let mut line = serde_json::to_vec(&request).map_err(|_| ClientError::Protocol)?;
        line.push(b'\n');
        self.stream.get_mut().write_all(&line)?;
        loop {
            let mut line = Vec::new();
            let read = (&mut self.stream)
                .take(MAX_RESPONSE_BYTES)
                .read_until(b'\n', &mut line)?;
            if read == 0 || line.last() != Some(&b'\n') {
                return Err(ClientError::Protocol);
            }
            let response: Response =
                serde_json::from_slice(&line).map_err(|_| ClientError::Protocol)?;
            if response.method.is_some() {
                continue;
            }
            if response.id != Some(id.into()) {
                return Err(response
                    .error
                    .map_or(ClientError::Protocol, ClientError::Rpc));
            }
            return match (response.result, response.error) {
                (_, Some(error)) => Err(ClientError::Rpc(error)),
                (Some(result), None) => {
                    serde_json::from_value(result).map_err(|_| ClientError::Protocol)
                }
                (None, None) => Err(ClientError::Protocol),
            };
        }
    }
}
