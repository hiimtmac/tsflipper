//! The one way this project talks to tailscaled: the generated client over a Unix
//! socket. The app, the fake-server tests and the real-daemon tests all build
//! their client here, so they share the transport as well as the API types.

use std::path::{Path, PathBuf};

use tailscale_localapi::Client;

/// The socket tailscaled listens on in an ordinary Linux install.
pub const DEFAULT_SOCKET: &str = "/var/run/tailscale/tailscaled.sock";

/// Environment variable that overrides [`DEFAULT_SOCKET`].
pub const SOCKET_ENV: &str = "TAILSCALE_SOCKET";

/// Base URL for every request. tailscaled rejects any other Host header
/// (`ipn/localapi.validHost`), and with a Unix-socket transport reqwest never
/// resolves or dials it.
pub const BASE_URL: &str = "http://local-tailscaled.sock";

/// The socket path to use: `$TAILSCALE_SOCKET`, or the system default.
pub fn socket_from_env() -> PathBuf {
    std::env::var_os(SOCKET_ENV).map(PathBuf::from).unwrap_or_else(|| DEFAULT_SOCKET.into())
}

/// A generated LocalAPI client whose every connection goes to `socket`.
///
/// There is no TCP fallback: if the socket cannot be opened the request fails.
/// Timeouts are applied per call by the caller, so the transport sets none.
pub fn connect(socket: impl AsRef<Path>) -> Client {
    let http = reqwest::Client::builder()
        .unix_socket(socket.as_ref().to_path_buf())
        .build()
        // Building only fails when a TLS backend cannot initialise; this
        // transport is built without one.
        .expect("plain HTTP reqwest client");
    Client::new_with_client(BASE_URL, http)
}
