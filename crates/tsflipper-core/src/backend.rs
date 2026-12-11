//! ipn.State as the screen shows it.

/// BackendState from GET /status. Independent of Prefs.WantRunning: the switch can
/// be on while the daemon is Starting or needs a login.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendState {
    Running,
    Starting,
    Stopped,
    NeedsLogin,
    /// Anything else (NoState, NeedsMachineAuth, InUseOtherUser, or a state a newer
    /// daemon adds), kept verbatim.
    Other(String),
}

impl BackendState {
    pub fn parse(s: &str) -> Self {
        match s {
            "Running" => Self::Running,
            "Starting" => Self::Starting,
            "Stopped" => Self::Stopped,
            "NeedsLogin" => Self::NeedsLogin,
            other => Self::Other(other.to_string()),
        }
    }

    /// The daemon's own name for the state.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Running => "Running",
            Self::Starting => "Starting",
            Self::Stopped => "Stopped",
            Self::NeedsLogin => "NeedsLogin",
            Self::Other(s) => s,
        }
    }

    /// What the panel says.
    pub fn label(&self) -> String {
        match self {
            Self::Running => "Running".into(),
            Self::Starting => "Starting".into(),
            Self::Stopped => "Stopped".into(),
            Self::NeedsLogin => "Sign-in required".into(),
            Self::Other(s) if s.is_empty() => "Unknown".into(),
            Self::Other(s) => readable(s),
        }
    }
}

/// "NeedsMachineAuth" -> "Needs machine auth": a state we have no wording for,
/// still readable and still recognisably the daemon's.
fn readable(state: &str) -> String {
    let mut out = String::new();
    for (i, c) in state.chars().enumerate() {
        if i > 0 && c.is_uppercase() {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out.chars().take(24).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_states_have_their_wording() {
        assert_eq!(BackendState::parse("Running").label(), "Running");
        assert_eq!(BackendState::parse("Starting").label(), "Starting");
        assert_eq!(BackendState::parse("Stopped").label(), "Stopped");
        assert_eq!(BackendState::parse("NeedsLogin").label(), "Sign-in required");
    }

    #[test]
    fn unfamiliar_states_are_kept_and_readable() {
        let s = BackendState::parse("NeedsMachineAuth");
        assert_eq!(s, BackendState::Other("NeedsMachineAuth".into()));
        assert_eq!(s.as_str(), "NeedsMachineAuth");
        assert_eq!(s.label(), "Needs machine auth");
        assert_eq!(BackendState::parse("SomeFutureState").label(), "Some future state");
        assert_eq!(BackendState::parse("").label(), "Unknown");
    }
}
