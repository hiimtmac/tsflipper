//! Why a LocalAPI call failed, in the terms the screen and the write logic need.

use std::fmt;
use std::io;

use tailscale_localapi::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// No socket, or nothing listening on it: tailscaled is not running here.
    SocketUnavailable,
    /// The socket refused us (EACCES), or tailscaled answered 403 because this
    /// user is not root, the daemon's own user, or the configured operator.
    PermissionDenied,
    /// No answer within the deadline.
    Timeout,
    /// The daemon closed the connection before a complete response.
    Disconnected,
    /// A response arrived but its body was not the expected JSON.
    Malformed,
    /// The daemon answered with an error status.
    Api,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    pub detail: String,
}

impl Failure {
    pub fn new(kind: FailureKind, detail: impl Into<String>) -> Self {
        Self { kind, detail: detail.into() }
    }

    pub fn timeout() -> Self {
        Self::new(FailureKind::Timeout, "no response from tailscaled")
    }

    /// Whether a write that failed this way might still have been applied: the
    /// request may have reached the daemon, but we never saw its answer.
    pub fn write_outcome_unknown(&self) -> bool {
        matches!(self.kind, FailureKind::Timeout | FailureKind::Disconnected | FailureKind::Malformed)
    }

    /// A few words for the panel.
    pub fn short(&self) -> &'static str {
        match self.kind {
            FailureKind::SocketUnavailable => "Daemon not running",
            FailureKind::PermissionDenied => "Permission denied",
            FailureKind::Timeout => "Daemon timed out",
            FailureKind::Disconnected => "Daemon disconnected",
            FailureKind::Malformed => "Bad daemon reply",
            FailureKind::Api => "Daemon error",
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.short(), self.detail)
    }
}

impl std::error::Error for Failure {}

/// Classify an error from the generated client. Response bodies are read for
/// detail only and truncated, since they are printed and logged.
pub async fn classify<E: fmt::Debug>(err: Error<E>) -> Failure {
    match err {
        Error::CommunicationError(e) | Error::InvalidUpgrade(e) => transport(&e),
        Error::ResponseBodyError(e) => {
            if e.is_timeout() {
                Failure::timeout()
            } else {
                Failure::new(FailureKind::Disconnected, format!("reading response: {}", chain(&e)))
            }
        }
        Error::InvalidResponsePayload(_, e) => Failure::new(FailureKind::Malformed, e.to_string()),
        Error::ErrorResponse(rv) => {
            let status = rv.status();
            Failure::new(by_status(status), format!("HTTP {status}: {:?}", rv.into_inner()))
        }
        Error::UnexpectedResponse(resp) => {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            let body: String = body.trim().chars().take(120).collect();
            Failure::new(by_status(status), format!("HTTP {status}: {body}"))
        }
        Error::InvalidRequest(s) | Error::Custom(s) => Failure::new(FailureKind::Api, s),
    }
}

fn by_status(status: reqwest::StatusCode) -> FailureKind {
    if status == reqwest::StatusCode::FORBIDDEN {
        FailureKind::PermissionDenied
    } else {
        FailureKind::Api
    }
}

fn transport(e: &reqwest::Error) -> Failure {
    if e.is_timeout() {
        return Failure::timeout();
    }
    let detail = chain(e);
    if let Some(io) = io_error(e) {
        match io.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused | io::ErrorKind::NotADirectory => {
                return Failure::new(FailureKind::SocketUnavailable, detail);
            }
            io::ErrorKind::PermissionDenied => return Failure::new(FailureKind::PermissionDenied, detail),
            _ => {}
        }
    }
    if e.is_connect() {
        Failure::new(FailureKind::SocketUnavailable, detail)
    } else {
        Failure::new(FailureKind::Disconnected, detail)
    }
}

fn io_error(e: &reqwest::Error) -> Option<&io::Error> {
    let mut source: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(e);
    while let Some(s) = source {
        if let Some(io) = s.downcast_ref::<io::Error>() {
            return Some(io);
        }
        source = s.source();
    }
    None
}

fn chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut source = e.source();
    while let Some(s) = source {
        out.push_str(": ");
        out.push_str(&s.to_string());
        source = s.source();
    }
    out
}
