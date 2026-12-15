//! The local socket shared by the app, the CLI and `portinel mcp` (design, section 3).

mod client;
pub mod protocol;
mod server;
#[cfg(test)]
mod tests;

pub use client::{
    Client, ClientError, READ_TIMEOUT, SOCKET_ENV, app_socket_path, client_socket_path,
};
pub use server::{
    BindError, MAX_REQUEST_BYTES, ServiceVerb, Services, SocketServer, SocketSources, port_free,
};
