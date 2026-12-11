//! Permission checks from another container. tailscaled identifies a client by
//! SO_PEERCRED; the socket itself is root:flipper 0660 in a 0750 directory.
//!
//! * TSFLIPPER_EXPECT_READONLY: a uid in the socket group but not the operator
//!   can read, and writes get 403.
//! * TSFLIPPER_EXPECT_NO_ACCESS: a uid outside the group cannot open the socket.

use tsflipper_core::{FailureKind, Setting, localapi};
use tsflipper_itests::*;

#[test]
fn non_operator_can_read_but_not_write() {
    let Some(socket) = real_socket("non_operator_can_read_but_not_write") else { return };
    if std::env::var_os("TSFLIPPER_EXPECT_READONLY").is_none() {
        skipped("non_operator_can_read_but_not_write", "TSFLIPPER_EXPECT_READONLY is not set");
        return;
    }
    let client = client(&socket);
    rt().block_on(async {
        let status = localapi::read_status(&client).await.expect("non-operator can read status");
        let want = localapi::read_want_running(&client).await.expect("non-operator can read prefs");
        eprintln!("observed: non-operator read BackendState={} WantRunning={want}", status.backend.as_str());

        let err = localapi::write_want_running(&client, !want).await.expect_err("write must be refused");
        eprintln!("observed: non-operator write -> {err}");
        assert_eq!(err.kind, FailureKind::PermissionDenied, "{err}");
        assert!(err.detail.contains("403"), "{err}");
        assert_eq!(localapi::read_want_running(&client).await.unwrap(), want, "nothing changed");

        let dns = localapi::read_settings(&client).await.unwrap().get(Setting::CorpDns);
        let err = localapi::write_setting(&client, Setting::CorpDns, !dns).await.expect_err("settings too");
        assert_eq!(err.kind, FailureKind::PermissionDenied, "{err}");
    });
}

#[test]
fn outside_socket_group_is_refused_by_the_filesystem() {
    let Some(socket) = real_socket("outside_socket_group_is_refused_by_the_filesystem") else { return };
    if std::env::var_os("TSFLIPPER_EXPECT_NO_ACCESS").is_none() {
        skipped("outside_socket_group_is_refused_by_the_filesystem", "TSFLIPPER_EXPECT_NO_ACCESS is not set");
        return;
    }
    let client = client(&socket);
    let err = rt().block_on(localapi::read_status(&client)).expect_err("no access outside the socket group");
    eprintln!("observed: outside socket group -> {err}");
    assert_eq!(err.kind, FailureKind::PermissionDenied, "{err}");
}
