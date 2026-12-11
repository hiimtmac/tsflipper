//! Helpers shared by the real-daemon tests. Every LocalAPI call goes through the
//! generated client and `tsflipper_core::transport`, as in the app.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::Value;
use tsflipper_core::api::{Client, ClientInfo};
use tsflipper_core::{BackendState, Controller, ViewState, localapi, transport};

/// `$TSFLIPPER_REAL_SOCKET`, or None with a SKIPPED line explaining why.
pub fn real_socket(test: &str) -> Option<PathBuf> {
    match std::env::var_os("TSFLIPPER_REAL_SOCKET") {
        Some(p) => Some(PathBuf::from(p)),
        None => {
            skipped(test, "TSFLIPPER_REAL_SOCKET is not set (run through docker compose)");
            None
        }
    }
}

pub fn skipped(test: &str, why: &str) {
    eprintln!("SKIPPED {test}: {why}");
}

pub fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

pub fn client(socket: &PathBuf) -> Client {
    transport::connect(socket)
}

/// The complete prefs JSON, read over the same transport as the typed client,
/// to check that a WantRunning change leaves every other preference alone.
pub async fn raw_prefs(client: &Client) -> Value {
    let url = format!("{}/localapi/v0/prefs", client.baseurl());
    let resp = client.client().get(url).send().await.expect("GET prefs");
    assert!(resp.status().is_success(), "GET prefs: {}", resp.status());
    serde_json::from_slice(&resp.bytes().await.unwrap()).expect("prefs JSON")
}

/// Prefs fields that differ between two snapshots, ignoring `ignore`.
pub fn changed_fields(before: &Value, after: &Value, ignore: &[&str]) -> Vec<String> {
    let (Some(a), Some(b)) = (before.as_object(), after.as_object()) else {
        return vec!["<not objects>".into()];
    };
    let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter().filter(|k| !ignore.contains(&k.as_str()) && a.get(*k) != b.get(*k)).cloned().collect()
}

/// BackendState readings over `window`, deduplicated, for reporting what the
/// daemon actually does after a change.
pub async fn observe_backend(client: &Client, window: Duration) -> Vec<String> {
    let start = Instant::now();
    let mut seen: Vec<String> = Vec::new();
    while start.elapsed() < window {
        let state = match localapi::read_status(client).await {
            Ok(s) => s.backend.as_str().to_string(),
            Err(e) => format!("<error {e}>"),
        };
        if seen.last() != Some(&state) {
            seen.push(state);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    seen
}

/// Poll status until `want` or `within` passes.
pub async fn wait_backend(client: &Client, want: &BackendState, within: Duration) -> Result<Duration, String> {
    let start = Instant::now();
    let mut last = String::new();
    while start.elapsed() < within {
        match localapi::read_status(client).await {
            Ok(s) if &s.backend == want => return Ok(start.elapsed()),
            Ok(s) => last = s.backend.as_str().into(),
            Err(e) => last = e.to_string(),
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err(format!("not {} within {within:?}; last {last}", want.as_str()))
}

pub fn wait(ctl: &Controller, within: Duration, what: &str, pred: impl FnMut(&ViewState) -> bool) -> ViewState {
    ctl.wait_for(within, pred).unwrap_or_else(|last| panic!("timed out waiting for {what}; last {last:#?}"))
}
