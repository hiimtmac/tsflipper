//! A real, never-logged-in tailscaled with disposable state, reached over the
//! shared socket as the configured operator. Run with --test-threads=1: the
//! tests share one daemon.

use std::time::Duration;

use tsflipper_core::{BackendState, Config, Controller, Phase, Setting, localapi};
use tsflipper_itests::*;

#[test]
fn reads_status_and_prefs_before_login() {
    let Some(socket) = real_socket("reads_status_and_prefs_before_login") else { return };
    let client = client(&socket);
    rt().block_on(async {
        let status = localapi::read_status(&client).await.expect("status");
        let want = localapi::read_want_running(&client).await.expect("prefs");
        eprintln!(
            "observed: tailscaled {} BackendState={} WantRunning={want}",
            status.version.as_deref().unwrap_or("?"),
            status.backend.as_str()
        );
        assert_ne!(status.backend, BackendState::Running, "a daemon that never logged in cannot be Running");
        if let Ok(pinned) = std::env::var("TSFLIPPER_TS_VERSION") {
            let v = status.version.as_deref().unwrap_or("");
            assert!(v.starts_with(pinned.trim_start_matches('v')), "daemon {v} is not the pinned {pinned}");
        }
    });
}

#[test]
fn want_running_write_readback_and_backend_before_login() {
    let Some(socket) = real_socket("want_running_write_readback_and_backend_before_login") else { return };
    let client = client(&socket);
    rt().block_on(async {
        let original = localapi::read_want_running(&client).await.unwrap();
        let before = raw_prefs(&client).await;

        for want in [!original, original] {
            let answered = localapi::write_want_running(&client, want).await.expect("PATCH prefs as operator");
            assert_eq!(answered, want, "PATCH response carries the new WantRunning");
            assert_eq!(localapi::read_want_running(&client).await.unwrap(), want, "read-back");
            let states = observe_backend(&client, Duration::from_secs(3)).await;
            eprintln!("observed: after WantRunning={want}: BackendState {states:?}");
            let last = states.last().unwrap();
            assert!(
                !states.iter().any(|s| s == "Running" || s.starts_with("<error")),
                "before login: never Running, never an error: {states:?}"
            );
            // Observed with tailscaled v1.104.7: before login BackendState stays
            // NeedsLogin whichever way WantRunning is set (never Stopped/Starting).
            assert_eq!(last, "NeedsLogin", "after WantRunning={want}: {states:?}");
        }

        let after = raw_prefs(&client).await;
        let changed = changed_fields(&before, &after, &[]);
        assert!(changed.is_empty(), "prefs changed by a WantRunning round trip: {changed:?}");
    });
}

#[test]
fn controller_toggles_real_daemon() {
    let Some(socket) = real_socket("controller_toggles_real_daemon") else { return };
    let ctl = Controller::spawn(Config::new(socket), || {});
    let start = wait(&ctl, Duration::from_secs(10), "initial load", |s| s.switch_enabled() && s.backend.is_some());
    let original = start.want_running().unwrap();
    eprintln!("observed: controller loaded WantRunning={original} backend={:?}", start.backend);

    for (i, want) in [!original, original].into_iter().enumerate() {
        ctl.set_want_running(want);
        let s = wait(&ctl, Duration::from_secs(10), "write confirmed", |s| {
            s.writes_done == i as u64 + 1 && s.phase == Phase::Idle
        });
        assert_eq!(s.want_running(), Some(want), "{s:#?}");
        assert!(s.write_error.is_none() && s.read_error.is_none(), "{s:#?}");
        eprintln!("observed: controller WantRunning={want} backend={:?}", s.backend);
    }
}

#[test]
fn each_setting_round_trips_and_changes_only_itself() {
    let Some(socket) = real_socket("each_setting_round_trips_and_changes_only_itself") else { return };
    let client = client(&socket);
    rt().block_on(async {
        for setting in [Setting::CorpDns, Setting::RouteAll, Setting::ExitNodeAllowLanAccess, Setting::AdvertiseExitNode] {
            let field = setting.field();
            let before = raw_prefs(&client).await;
            let original = localapi::read_settings(&client).await.unwrap().get(setting);

            let answered = localapi::write_setting(&client, setting, !original).await.expect("PATCH as operator");
            assert_eq!(answered.get(setting), !original, "{field}: PATCH response");
            assert_eq!(localapi::read_settings(&client).await.unwrap().get(setting), !original, "{field}: read-back");
            let changed = changed_fields(&before, &raw_prefs(&client).await, &[]);
            assert_eq!(changed, vec![field.to_string()], "{field}: only it may change");
            eprintln!("observed: {field} {original} -> {} (only {field} changed)", !original);

            localapi::write_setting(&client, setting, original).await.unwrap();
            assert!(changed_fields(&before, &raw_prefs(&client).await, &[]).is_empty(), "{field}: restored");
        }
    });
}
