//! The LocalAPI calls the app makes, through the generated client, with errors
//! classified. Shared by the controller and the integration tests.

use tailscale_localapi::{Client, types};

use crate::backend::BackendState;
use crate::failure::{Failure, FailureKind, classify};
use crate::settings::{Setting, Values};

/// What GET /status contributes to the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusReading {
    pub backend: BackendState,
    pub version: Option<String>,
    /// The sign-in URL while a login is pending. Never log it.
    pub auth_url: Option<String>,
    /// Self.ExitNodeOption: the tailnet approved this node as an exit node. None
    /// without a Self (signed out).
    pub exit_node_approved: Option<bool>,
}

/// What GET /prefs contributes: every setting, and who the operator is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefsReading {
    pub values: Values,
    /// Prefs.OperatorUser; empty when none is set.
    pub operator: String,
}

pub async fn read_status(client: &Client) -> Result<StatusReading, Failure> {
    // peers=false: the screen never shows peers, and on a big tailnet the full
    // status is large.
    let status = match client.get_status(Some(false)).await {
        Ok(rv) => rv.into_inner(),
        Err(e) => return Err(classify(e).await),
    };
    let Some(state) = status.backend_state else {
        return Err(Failure::new(FailureKind::Malformed, "status has no BackendState"));
    };
    let auth_url = status.auth_url.filter(|u| !u.is_empty());
    let exit_node_approved = status.self_.map(|s| s.exit_node_option.unwrap_or(false));
    Ok(StatusReading { backend: BackendState::parse(&state), version: status.version, auth_url, exit_node_approved })
}

/// GET /check-ip-forwarding: why this node could not route for others, if it
/// could not. A daemon without the endpoint counts as no warning.
pub async fn check_ip_forwarding(client: &Client) -> Result<Option<String>, Failure> {
    match client.check_ip_forwarding().await {
        Ok(rv) => Ok(rv.into_inner().warning.filter(|w| !w.is_empty())),
        Err(e) => match classify(e).await {
            f if f.kind == FailureKind::Api && f.detail.contains("404") => Ok(None),
            f => Err(f),
        },
    }
}

/// GET /prefs: every setting's value and the operator.
pub async fn read_prefs(client: &Client) -> Result<PrefsReading, Failure> {
    match client.get_prefs().await {
        Ok(rv) => {
            let prefs = rv.into_inner();
            let operator = prefs.operator_user.clone().unwrap_or_default();
            Ok(PrefsReading { values: values(prefs)?, operator })
        }
        Err(e) => Err(classify(e).await),
    }
}

/// GET /prefs: every setting's value.
pub async fn read_settings(client: &Client) -> Result<Values, Failure> {
    Ok(read_prefs(client).await?.values)
}

/// POST /login-interactive: ask tailscaled to start signing in. The URL to
/// approve arrives later as Status.AuthURL.
pub async fn start_login(client: &Client) -> Result<(), Failure> {
    match client.login_interactive().await {
        Ok(_) => Ok(()),
        Err(e) => Err(classify(e).await),
    }
}

/// POST /logout: sign this device out.
pub async fn logout(client: &Client) -> Result<(), Failure> {
    match client.logout().await {
        Ok(_) => Ok(()),
        Err(e) => Err(classify(e).await),
    }
}

/// PATCH /prefs with only this setting's pair. Returns every setting's value as
/// the daemon now has them.
///
/// An exit-node change rewrites the whole route list, so the list is read first,
/// right before the write, and only the two exit routes are added or removed.
pub async fn write_setting(client: &Client, setting: Setting, value: bool) -> Result<Values, Failure> {
    let current = match setting {
        Setting::AdvertiseExitNode => read_settings(client).await?,
        _ => Values::default(),
    };
    match client.edit_prefs(&setting.mask(value, &current)).await {
        Ok(rv) => values(rv.into_inner()),
        Err(e) => Err(classify(e).await),
    }
}

/// Prefs.WantRunning alone.
pub async fn read_want_running(client: &Client) -> Result<bool, Failure> {
    Ok(read_settings(client).await?.get(Setting::WantRunning))
}

/// Change WantRunning alone; returns the WantRunning the daemon now has.
pub async fn write_want_running(client: &Client, want: bool) -> Result<bool, Failure> {
    Ok(write_setting(client, Setting::WantRunning, want).await?.get(Setting::WantRunning))
}

/// The MaskedPrefs for a WantRunning change.
pub fn want_running_mask(want: bool) -> types::MaskedPrefs {
    Setting::WantRunning.mask(want, &Values::default())
}

fn values(prefs: types::Prefs) -> Result<Values, Failure> {
    Values::from_prefs(&prefs).map_err(|field| Failure::new(FailureKind::Malformed, format!("prefs has no {field}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_serializes_only_want_running_and_its_flag() {
        for want in [true, false] {
            let json = serde_json::to_value(want_running_mask(want)).unwrap();
            assert_eq!(json, serde_json::json!({ "WantRunning": want, "WantRunningSet": true }));
        }
    }
}
