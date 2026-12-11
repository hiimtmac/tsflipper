//! Behaviour against the fake daemon, through the generated client and a real
//! Unix socket. Each test owns a fake in its own temporary directory.

use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use fake_tailscaled::{Action, FakeDaemon, PREFS, Rule, STATUS, Scenario};
use serde_json::{Value, json};
use tsflipper_core::{BackendState, Config, Controller, FailureKind, Phase, Setting, ViewState, localapi, transport};

const WAIT: Duration = Duration::from_secs(5);

fn config(fake: &FakeDaemon) -> Config {
    Config {
        socket: fake.socket().to_path_buf(),
        poll_every: Duration::from_millis(200),
        read_timeout: Duration::from_millis(500),
        write_timeout: Duration::from_millis(500),
    }
}

fn wait(ctl: &Controller, what: &str, pred: impl FnMut(&ViewState) -> bool) -> ViewState {
    ctl.wait_for(WAIT, pred).unwrap_or_else(|last| panic!("timed out waiting for {what}; last state {last:#?}"))
}

fn loaded(ctl: &Controller) -> ViewState {
    wait(ctl, "initial load", |s| s.switch_enabled() && s.backend.is_some())
}

fn idle_with(ctl: &Controller, want: bool) -> ViewState {
    wait(ctl, "write confirmed", |s| s.phase == Phase::Idle && s.want_running() == Some(want) && s.writes_done > 0)
}

fn fake(scenario: Scenario) -> FakeDaemon {
    FakeDaemon::start(scenario)
}

fn quick() -> Scenario {
    Scenario { start_delay: Some(Duration::from_millis(300)), ..Scenario::default() }
}

/// Prefs other than the ones a WantRunning change may move.
fn unrelated(prefs: &Value) -> Value {
    let mut p = prefs.clone();
    let m = p.as_object_mut().unwrap();
    m.remove("WantRunning");
    p
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

#[test]
fn initial_status_and_prefs_load() {
    let fake = fake(Scenario::default());
    let ctl = Controller::spawn(config(&fake), || {});
    let s = loaded(&ctl);
    assert_eq!(s.want_running(), Some(true));
    assert_eq!(s.backend, Some(BackendState::Running));
    assert_eq!(s.daemon_version.as_deref(), Some("1.104.7-fake"));
    assert!(s.read_error.is_none());

    let reqs = fake.requests();
    assert!(reqs.iter().any(|r| r.method == "GET" && r.path == STATUS && r.query == "peers=false"));
    assert!(reqs.iter().any(|r| r.method == "GET" && r.path == PREFS));
    assert!(reqs.iter().all(|r| r.host == "local-tailscaled.sock"), "Host header must be the LocalAPI host");
    assert!(fake.patches().is_empty(), "loading must not write");
}

#[test]
fn switch_disabled_until_prefs_known() {
    let fake = fake(Scenario {
        rules: vec![Rule::new("GET", PREFS, Action::Delay(Duration::from_millis(400))).times(1)],
        ..Scenario::default()
    });
    let ctl = Controller::spawn(Config { poll_every: Duration::from_secs(10), ..config(&fake) }, || {});
    // The startup read is still waiting on prefs.
    std::thread::sleep(Duration::from_millis(150));
    let early = ctl.state();
    assert!(early.want_running().is_none() && !early.switch_enabled(), "{early:#?}");
    ctl.toggle();
    loaded(&ctl);
    std::thread::sleep(Duration::from_millis(100));
    assert!(fake.patches().is_empty(), "a toggle before prefs are known is ignored");
}

#[test]
fn toggle_off_and_on_with_readback() {
    let fake = fake(quick());
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);

    ctl.toggle();
    let s = idle_with(&ctl, false);
    assert_eq!(s.backend, Some(BackendState::Stopped));
    assert!(s.switch_enabled());

    // The PATCH is followed by a read-back of both prefs and status.
    let reqs = fake.requests();
    let patch = reqs.iter().position(|r| r.method == "PATCH").unwrap();
    let after: Vec<_> = reqs[patch + 1..].iter().map(|r| r.path.as_str()).collect();
    assert!(after.contains(&PREFS) && after.contains(&STATUS), "read-back after write: {after:?}");

    ctl.toggle();
    wait(&ctl, "on and Starting", |s| s.want_running() == Some(true) && s.writes_done == 2 && s.phase == Phase::Idle);
    wait(&ctl, "Running after start delay", |s| s.backend == Some(BackendState::Running));

    assert_eq!(
        fake.patches(),
        vec![json!({"WantRunning": false, "WantRunningSet": true}), json!({"WantRunning": true, "WantRunningSet": true})]
    );
    assert!(fake.state().mask_violations.is_empty());
}

#[test]
fn want_running_on_while_starting() {
    let fake = fake(Scenario { backend: "Starting".into(), start_delay: None, ..Scenario::default() });
    let ctl = Controller::spawn(config(&fake), || {});
    let s = loaded(&ctl);
    assert_eq!((s.want_running(), s.backend), (Some(true), Some(BackendState::Starting)));
}

#[test]
fn want_running_on_with_needs_login() {
    let fake = fake(Scenario { backend: "Stopped".into(), want_running: false, logged_in: false, ..Scenario::default() });
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);
    ctl.set_want_running(true);
    let s = idle_with(&ctl, true);
    assert_eq!(s.backend, Some(BackendState::NeedsLogin), "switch on, daemon needs login: {s:#?}");
    assert_eq!(tsflipper_core::view::screen(&s).status(), "Sign-in required");
    assert!(s.switch_enabled(), "the switch still works while signed out");
}

#[test]
fn permission_denied_write_changes_nothing() {
    let fake = fake(Scenario {
        rules: vec![Rule::new("PATCH", PREFS, Action::Status(403, "prefs write access denied".into()))],
        ..Scenario::default()
    });
    let before = fake.state().prefs_json();
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);
    ctl.toggle();
    let s = wait(&ctl, "write rejected", |s| s.writes_done == 1 && s.phase == Phase::Idle);
    let err = s.write_error.as_ref().expect("write error");
    assert_eq!(err.kind, FailureKind::PermissionDenied, "{err}");
    assert!(err.detail.contains("403"), "{err}");
    assert_eq!(s.want_running(), Some(true), "keeps the confirmed value");
    assert!(!s.unconfirmed && s.switch_enabled(), "a definite refusal needs no reconciliation");
    assert_eq!(fake.state().prefs_json(), before);
    assert_eq!(fake.state().writes_applied, 0);
}

#[test]
fn socket_permission_denied_is_distinguished() {
    if running_as_root() {
        eprintln!("SKIPPED socket_permission_denied_is_distinguished: root ignores socket permissions");
        return;
    }
    let fake = fake(Scenario::default());
    std::fs::set_permissions(fake.socket(), std::fs::Permissions::from_mode(0o000)).unwrap();
    let client = transport::connect(fake.socket());
    let err = rt().block_on(localapi::read_status(&client)).unwrap_err();
    assert_eq!(err.kind, FailureKind::PermissionDenied, "{err}");
}

#[test]
fn missing_socket_is_socket_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let ctl = Controller::spawn(Config::new(dir.path().join("absent.sock")), || {});
    let s = wait(&ctl, "read error", |s| s.read_error.is_some());
    assert_eq!(s.read_error.as_ref().unwrap().kind, FailureKind::SocketUnavailable);
    assert!(!s.switch_enabled() && s.want_running().is_none());
    ctl.toggle(); // ignored: nothing known yet
}

#[test]
fn daemon_disconnect_then_recovery() {
    let mut fake = fake(Scenario::default());
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);

    fake.stop();
    let s = wait(&ctl, "stale after daemon exit", |s| s.read_error.is_some());
    assert_eq!(s.read_error.as_ref().unwrap().kind, FailureKind::SocketUnavailable);
    assert!(s.stale());
    assert_eq!(s.want_running(), Some(true), "keeps the last known value");
    assert_eq!(tsflipper_core::view::screen(&s).notice().unwrap().0, "Stale");

    fake.restart();
    let s = wait(&ctl, "recovered", |s| s.read_error.is_none());
    assert!(s.switch_enabled());
}

#[test]
fn dropped_read_connection_is_disconnected() {
    let fake = fake(Scenario { rules: vec![Rule::new("GET", STATUS, Action::Drop)], ..Scenario::default() });
    let client = transport::connect(fake.socket());
    let err = rt().block_on(localapi::read_status(&client)).unwrap_err();
    assert_eq!(err.kind, FailureKind::Disconnected, "{err}");
}

#[test]
fn malformed_status_and_unfamiliar_state() {
    let fake = fake(Scenario { rules: vec![Rule::new("GET", STATUS, Action::Malformed)], ..Scenario::default() });
    let client = transport::connect(fake.socket());
    let err = rt().block_on(localapi::read_status(&client)).unwrap_err();
    assert_eq!(err.kind, FailureKind::Malformed, "{err}");

    let fake = self::fake(Scenario { backend: "NeedsMachineAuth".into(), ..Scenario::default() });
    let ctl = Controller::spawn(config(&fake), || {});
    let s = loaded(&ctl);
    assert_eq!(s.backend, Some(BackendState::Other("NeedsMachineAuth".into())));
    assert_eq!(tsflipper_core::view::screen(&s).status(), "Needs machine auth");
}

#[test]
fn write_applied_before_response_lost() {
    let fake = fake(Scenario { rules: vec![Rule::new("PATCH", PREFS, Action::ApplyThenDrop).times(1)], ..quick() });
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);
    ctl.toggle();
    let s = wait(&ctl, "reconciled", |s| s.writes_done == 1 && s.phase == Phase::Idle);
    assert_eq!(s.write_error.as_ref().unwrap().kind, FailureKind::Disconnected);
    assert_eq!(s.want_running(), Some(false), "read-back shows the write did apply");
    assert!(!s.unconfirmed && s.switch_enabled());
    assert!(!fake.state().want_running);
}

#[test]
fn write_timeout_reconciles_before_next_toggle() {
    let fake = fake(Scenario { rules: vec![Rule::new("PATCH", PREFS, Action::Hang).times(1)], ..quick() });
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);
    ctl.toggle();
    let s = wait(&ctl, "reconciled", |s| s.writes_done == 1 && s.phase == Phase::Idle);
    assert_eq!(s.write_error.as_ref().unwrap().kind, FailureKind::Timeout);
    assert_eq!(s.want_running(), Some(true), "the hung write was not applied");
    assert!(s.switch_enabled());
    assert_eq!(fake.patches().len(), 1);
}

#[test]
fn reconciliation_failure_then_recovery() {
    // The write is applied and its answer lost; then its read-back fails too.
    let fake = fake(Scenario { rules: vec![Rule::new("PATCH", PREFS, Action::ApplyThenDrop).times(1)], ..quick() });
    // A slow poll leaves time to look at the unreconciled state.
    let ctl = Controller::spawn(Config { poll_every: Duration::from_millis(1500), ..config(&fake) }, || {});
    loaded(&ctl);
    // Armed after the startup read, so they hit the read-back.
    fake.state().push_rule(Rule::new("GET", PREFS, Action::Drop).times(1));
    fake.state().push_rule(Rule::new("GET", STATUS, Action::Drop).times(1));

    ctl.toggle();
    let s = wait(&ctl, "failed reconciliation", |s| s.writes_done == 1 && s.phase == Phase::Idle);
    assert!(s.unconfirmed, "{s:#?}");
    assert_eq!(s.want_running(), Some(true), "last known value kept");
    assert!(s.read_error.is_some() && s.stale());
    assert!(!s.switch_enabled(), "no new toggle until a read settles the write");
    assert_eq!(tsflipper_core::view::screen(&s).notice().unwrap().0, "Unconfirmed");

    ctl.toggle();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(fake.patches().len(), 1, "toggle ignored while unconfirmed");

    let s = wait(&ctl, "recovery on next poll", |s| !s.unconfirmed && s.read_error.is_none());
    assert_eq!(s.want_running(), Some(false), "the write had been applied");
    assert!(s.switch_enabled());
}

#[test]
fn only_one_write_at_a_time() {
    let fake = fake(Scenario {
        rules: vec![Rule::new("PATCH", PREFS, Action::Delay(Duration::from_millis(300)))],
        ..quick()
    });
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);
    ctl.set_want_running(false);
    wait(&ctl, "writing", |s| s.phase == Phase::Writing(Setting::WantRunning, false));
    ctl.set_want_running(true);
    ctl.toggle();
    idle_with(&ctl, false);
    assert_eq!(fake.patches(), vec![json!({"WantRunning": false, "WantRunningSet": true})]);
}

#[test]
fn delayed_poll_cannot_overwrite_confirmed_write() {
    let fake = fake(quick());
    // Long poll interval: a wrongly applied stale reply would stay visible.
    let ctl = Controller::spawn(Config { poll_every: Duration::from_secs(30), ..config(&fake) }, || {});
    loaded(&ctl);

    // The next read is slow and answers with the state as of its arrival: on/Running.
    fake.state().push_rule(Rule::new("GET", PREFS, Action::Delay(Duration::from_millis(800))).times(1));
    fake.state().push_rule(Rule::new("GET", STATUS, Action::Delay(Duration::from_millis(800))).times(1));
    let reads_before = fake.requests().len();
    ctl.refresh();
    while fake.requests().len() < reads_before + 2 {
        std::thread::sleep(Duration::from_millis(10));
    }

    // While it is in flight, turn Tailscale off; the write and read-back are fast.
    ctl.set_want_running(false);
    let s = idle_with(&ctl, false);
    assert_eq!(s.backend, Some(BackendState::Stopped));

    // Let the stale reply (WantRunning true, Running) arrive.
    std::thread::sleep(Duration::from_millis(1200));
    let s = ctl.state();
    assert_eq!(s.want_running(), Some(false), "stale poll overwrote the confirmed write: {s:#?}");
    assert_eq!(s.backend, Some(BackendState::Stopped));
}

#[test]
fn unrelated_preferences_are_preserved() {
    let fake = fake(quick());
    let before = unrelated(&fake.state().prefs_json());
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);
    ctl.toggle();
    idle_with(&ctl, false);
    ctl.toggle();
    wait(&ctl, "second write", |s| s.writes_done == 2 && s.phase == Phase::Idle);
    assert_eq!(unrelated(&fake.state().prefs_json()), before);
    for body in fake.patches() {
        let keys: Vec<_> = body.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["WantRunning", "WantRunningSet"], "mask carries nothing else");
    }
    assert!(fake.state().mask_violations.is_empty());
}

#[test]
fn shared_helpers_read_and_write() {
    let fake = fake(quick());
    let client = transport::connect(fake.socket());
    rt().block_on(async {
        assert!(localapi::read_want_running(&client).await.unwrap());
        assert!(!localapi::write_want_running(&client, false).await.unwrap());
        assert!(!localapi::read_want_running(&client).await.unwrap());
        let st = localapi::read_status(&client).await.unwrap();
        assert_eq!(st.backend, BackendState::Stopped);
    });
}

fn running_as_root() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("Uid:")).map(|l| l.split_whitespace().nth(2) == Some("0")))
        .unwrap_or(false)
}

/// The fake's value of a setting.
fn fake_value(fake: &FakeDaemon, s: Setting) -> bool {
    let st = fake.state();
    match s {
        Setting::WantRunning => st.want_running,
        Setting::CorpDns => st.corp_dns,
        Setting::RouteAll => st.route_all,
        Setting::ExitNodeAllowLanAccess => st.lan_access,
        Setting::AdvertiseExitNode => fake_tailscaled::EXIT_ROUTES.iter().all(|e| st.routes.iter().any(|r| r == e)),
    }
}

#[test]
fn each_setting_toggles_alone_with_readback() {
    let fake = fake(quick());
    let ctl = Controller::spawn(config(&fake), || {});
    let start = loaded(&ctl);
    assert_eq!((start.value(Setting::CorpDns), start.value(Setting::RouteAll)), (Some(true), Some(false)));

    let mut writes = 0;
    for setting in [Setting::CorpDns, Setting::RouteAll, Setting::ExitNodeAllowLanAccess] {
        for _ in 0..2 {
            let before = ctl.state().value(setting).unwrap();
            let prefs_before = fake.state().prefs_json();
            let reads_before = fake.requests().len();
            ctl.toggle_setting(setting);
            writes += 1;
            let s = wait(&ctl, "setting confirmed", |s| s.writes_done == writes && s.phase == Phase::Idle);
            assert_eq!(s.value(setting), Some(!before), "{setting:?}: {s:#?}");
            assert_eq!(fake_value(&fake, setting), !before);

            // Exactly this setting's pair went out, then a read-back.
            let field = setting.field();
            assert_eq!(fake.patches().last(), Some(&json!({ field: !before, format!("{field}Set"): true })));
            let after: Vec<_> = fake.requests()[reads_before..].iter().map(|r| (r.method.clone(), r.path.clone())).collect();
            assert!(after.contains(&("GET".into(), PREFS.into())), "read-back: {after:?}");

            // Nothing else moved: other prefs, WantRunning, the backend.
            let mut expect = prefs_before.clone();
            expect[field] = json!(!before);
            assert_eq!(fake.state().prefs_json(), expect, "{setting:?} touched other prefs");
            assert_eq!(s.want_running(), Some(true));
            assert_eq!(s.backend, Some(BackendState::Running));
        }
    }
    assert!(fake.state().mask_violations.is_empty());
}

#[test]
fn one_write_at_a_time_across_settings() {
    let fake = fake(Scenario {
        rules: vec![Rule::new("PATCH", PREFS, Action::Delay(Duration::from_millis(300)))],
        ..quick()
    });
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);
    ctl.set(Setting::RouteAll, true);
    wait(&ctl, "writing", |s| s.phase == Phase::Writing(Setting::RouteAll, true));
    ctl.toggle_setting(Setting::CorpDns);
    ctl.toggle();
    let s = wait(&ctl, "write confirmed", |s| s.writes_done == 1 && s.phase == Phase::Idle);
    assert_eq!((s.value(Setting::RouteAll), s.value(Setting::CorpDns), s.want_running()), (Some(true), Some(true), Some(true)));
    assert_eq!(fake.patches(), vec![json!({"RouteAll": true, "RouteAllSet": true})]);
}

#[test]
fn unconfirmed_setting_write_locks_every_switch_until_reconciled() {
    let fake = fake(Scenario { rules: vec![Rule::new("PATCH", PREFS, Action::ApplyThenDrop).times(1)], ..quick() });
    let ctl = Controller::spawn(Config { poll_every: Duration::from_millis(1500), ..config(&fake) }, || {});
    loaded(&ctl);
    fake.state().push_rule(Rule::new("GET", PREFS, Action::Drop).times(1));
    fake.state().push_rule(Rule::new("GET", STATUS, Action::Drop).times(1));

    ctl.toggle_setting(Setting::CorpDns);
    let s = wait(&ctl, "failed reconciliation", |s| s.writes_done == 1 && s.phase == Phase::Idle);
    assert!(s.unconfirmed && !s.switch_enabled(), "{s:#?}");
    assert_eq!(s.value(Setting::CorpDns), Some(true), "last known value kept");

    ctl.toggle(); // a different switch: still locked
    ctl.toggle_setting(Setting::RouteAll);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(fake.patches().len(), 1, "every switch waits for reconciliation");

    let s = wait(&ctl, "recovery", |s| !s.unconfirmed && s.read_error.is_none());
    assert_eq!(s.value(Setting::CorpDns), Some(false), "the write had been applied");
    assert!(s.switch_enabled());
}

#[test]
fn delayed_poll_cannot_overwrite_a_confirmed_setting() {
    let fake = fake(quick());
    let ctl = Controller::spawn(Config { poll_every: Duration::from_secs(30), ..config(&fake) }, || {});
    loaded(&ctl);
    fake.state().push_rule(Rule::new("GET", PREFS, Action::Delay(Duration::from_millis(800))).times(1));
    let reads_before = fake.requests().len();
    ctl.refresh();
    while fake.requests().len() < reads_before + 2 {
        std::thread::sleep(Duration::from_millis(10));
    }
    ctl.set(Setting::RouteAll, true);
    wait(&ctl, "write confirmed", |s| s.writes_done == 1 && s.phase == Phase::Idle);
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(ctl.state().value(Setting::RouteAll), Some(true), "stale poll overwrote RouteAll");
}

#[test]
fn exit_node_state_is_read_from_advertised_routes() {
    let fake = fake(Scenario::named("exit-node").unwrap());
    let ctl = Controller::spawn(config(&fake), || {});
    let s = loaded(&ctl);
    assert_eq!(s.value(Setting::AdvertiseExitNode), Some(true), "{s:#?}");
    assert_eq!(s.exit_node_approved, Some(true));

    let fake = self::fake(Scenario::default());
    let ctl = Controller::spawn(config(&fake), || {});
    assert_eq!(loaded(&ctl).value(Setting::AdvertiseExitNode), Some(false), "AdvertiseRoutes is null");
}

#[test]
fn run_as_exit_node_waits_for_approval() {
    use tsflipper_core::view::{Menu, menu};
    let fake = fake(quick());
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);

    ctl.toggle_setting(Setting::AdvertiseExitNode);
    let s = wait(&ctl, "advertised", |s| s.writes_done == 1 && s.phase == Phase::Idle);
    assert_eq!(fake.patches().last(), Some(&json!({"AdvertiseRoutes": ["0.0.0.0/0", "::/0"], "AdvertiseRoutesSet": true})));
    assert!(s.exit_node_pending(), "{s:#?}");
    assert_eq!(menu(&s, Menu::ExitNode).switch(Setting::AdvertiseExitNode), "Pending");

    fake.state().approve_routes(); // the tailnet admin
    let s = wait(&ctl, "approved", |s| s.exit_node_approved == Some(true));
    assert_eq!(menu(&s, Menu::ExitNode).switch(Setting::AdvertiseExitNode), "On");

    ctl.toggle_setting(Setting::AdvertiseExitNode);
    let s = wait(&ctl, "off", |s| s.writes_done == 2 && s.phase == Phase::Idle);
    assert_eq!(fake.patches().last(), Some(&json!({"AdvertiseRoutesSet": true})), "empty list: omitted");
    assert!(fake.state().routes.is_empty());
    assert_eq!((s.value(Setting::AdvertiseExitNode), s.exit_node_approved), (Some(false), Some(false)));
    assert!(fake.state().mask_violations.is_empty());
}

#[test]
fn exit_node_keeps_subnet_routes_even_ones_added_meanwhile() {
    let fake = fake(Scenario { routes: vec!["192.168.1.0/24".into()], ..quick() });
    let ctl = Controller::spawn(Config { poll_every: Duration::from_secs(30), ..config(&fake) }, || {});
    loaded(&ctl);
    // The CLI adds a subnet route after the app last read the list.
    fake.state().routes.push("10.9.0.0/16".into());

    ctl.set(Setting::AdvertiseExitNode, true);
    wait(&ctl, "on", |s| s.writes_done == 1 && s.phase == Phase::Idle);
    assert_eq!(fake.state().routes, ["192.168.1.0/24", "10.9.0.0/16", "0.0.0.0/0", "::/0"]);

    ctl.set(Setting::AdvertiseExitNode, false);
    wait(&ctl, "off", |s| s.writes_done == 2 && s.phase == Phase::Idle);
    assert_eq!(fake.state().routes, ["192.168.1.0/24", "10.9.0.0/16"], "only the exit routes removed");
}

#[test]
fn ip_forwarding_warning_offers_the_setup_step() {
    use tsflipper_core::SetupPhase;
    use tsflipper_core::setup::Step;
    use tsflipper_core::view::{Menu, menu};
    let fake = fake(Scenario { approve_routes_after: None, ..Scenario::named("no-forwarding").unwrap() });
    let ctl = Controller::spawn(config(&fake), || {});
    let s = loaded(&ctl);
    assert!(s.forwarding_warning.is_some() && !s.needs_forwarding(), "only matters once advertising");

    ctl.set(Setting::AdvertiseExitNode, true);
    let s = wait(&ctl, "advertising", |s| s.writes_done == 1 && s.phase == Phase::Idle && s.needs_forwarding());
    assert!(menu(&s, Menu::ExitNode).links().contains(&Menu::Setup));
    ctl.prepare_setup();
    let s = wait(&ctl, "planned", |s| s.setup.phase == SetupPhase::Ready);
    assert_eq!(s.setup.steps.last(), Some(&Step::EnableForwarding), "{:?}", s.setup.steps);
}

fn signed_out() -> Scenario {
    Scenario { backend: "NeedsLogin".into(), want_running: false, logged_in: false, ..quick() }
}

#[test]
fn sign_in_shows_a_qr_url_and_completes_when_approved() {
    use tsflipper_core::view::{Menu, menu};
    let fake = fake(signed_out());
    let ctl = Controller::spawn(config(&fake), || {});
    let s = loaded(&ctl);
    assert!(s.signed_out() && menu(&s, Menu::Main).links().contains(&Menu::SignIn));

    ctl.sign_in();
    let s = wait(&ctl, "sign-in URL", |s| s.auth_url.is_some());
    let url = s.auth_url.clone().unwrap();
    assert!(url.starts_with("https://login.tailscale.com/a/"), "{url}");
    assert_eq!(menu(&s, Menu::SignIn).qr.as_deref(), Some(url.as_str()), "the page shows it as a QR code");
    assert!(s.signing_in);
    // WantRunning was off, so it was turned on first, then the login started.
    assert_eq!(fake.patches(), vec![json!({"WantRunning": true, "WantRunningSet": true})]);
    assert_eq!(fake.state().logins_started, 1);
    let posts: Vec<_> = fake.requests().into_iter().filter(|r| r.method == "POST").map(|r| r.path).collect();
    assert_eq!(posts, vec![fake_tailscaled::LOGIN.to_string()]);

    // The phone approves it.
    fake.state().approve_login();
    let s = wait(&ctl, "signed in", |s| s.backend == Some(BackendState::Running));
    assert!(!s.signing_in && s.auth_url.is_none(), "{s:#?}");
    assert_eq!(menu(&s, Menu::SignIn).rows[0], tsflipper_core::view::Row::Text("Signed in".into()));
}

#[test]
fn sign_in_leaves_want_running_alone_when_already_on() {
    let fake = fake(Scenario { want_running: true, ..signed_out() });
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);
    ctl.sign_in();
    wait(&ctl, "sign-in URL", |s| s.auth_url.is_some());
    assert!(fake.patches().is_empty(), "no PATCH: WantRunning was already on");
}

#[test]
fn refused_sign_in_is_reported() {
    let fake = fake(Scenario {
        rules: vec![Rule::new("POST", fake_tailscaled::LOGIN, Action::Status(403, "login access denied".into()))],
        want_running: true,
        ..signed_out()
    });
    let ctl = Controller::spawn(config(&fake), || {});
    loaded(&ctl);
    ctl.sign_in();
    let s = wait(&ctl, "refusal", |s| s.writes_done == 1 && s.phase == Phase::Idle);
    assert_eq!(s.write_error.as_ref().unwrap().kind, FailureKind::PermissionDenied);
    assert!(!s.signing_in && s.auth_url.is_none());
}

#[test]
fn log_out_signs_the_device_out() {
    use tsflipper_core::view::{Menu, menu};
    let fake = fake(quick());
    let ctl = Controller::spawn(config(&fake), || {});
    let s = loaded(&ctl);
    assert!(menu(&s, Menu::Settings).links().contains(&Menu::LogOut));
    ctl.log_out();
    let s = wait(&ctl, "signed out", |s| s.backend == Some(BackendState::NeedsLogin) && s.phase == Phase::Idle);
    assert_eq!(s.want_running(), Some(false));
    assert!(menu(&s, Menu::Main).links().contains(&Menu::SignIn));
    assert!(fake.requests().iter().any(|r| r.method == "POST" && r.path == fake_tailscaled::LOGOUT));
}

#[test]
fn not_being_the_operator_offers_setup() {
    use tsflipper_core::view::{Menu, menu};
    let fake = fake(Scenario::named("not-operator").unwrap());
    let ctl = Controller::spawn(config(&fake), || {});
    let s = loaded(&ctl);
    assert_eq!(s.operator.as_deref(), Some(""));
    assert!(s.needs_setup(), "{s:#?}");
    assert!(menu(&s, Menu::Main).links().contains(&Menu::Setup));

    let fake = self::fake(quick());
    let ctl = Controller::spawn(config(&fake), || {});
    let s = loaded(&ctl);
    assert_eq!(s.operator.as_deref(), Some(s.user.as_str()), "the fake's operator is this test's user");
    assert!(!s.needs_setup());
}

#[test]
fn setup_without_usable_sudo_gives_terminal_commands() {
    use tsflipper_core::SetupPhase;
    use tsflipper_core::setup::Step;
    if std::process::Command::new("sudo").args(["-n", "true"]).output().is_ok_and(|o| o.status.success()) {
        eprintln!("SKIPPED setup_without_usable_sudo_gives_terminal_commands: passwordless sudo is available here");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let ctl = Controller::spawn(Config::new(dir.path().join("absent.sock")), || {});
    let s = wait(&ctl, "unreachable", |s| s.read_error.is_some());
    assert!(s.needs_setup());

    ctl.prepare_setup();
    let s = wait(&ctl, "planned", |s| s.setup.phase == SetupPhase::Ready);
    assert!(s.setup.steps.contains(&Step::Install), "{:?}", s.setup.steps);
    assert_eq!(s.setup.steps.last(), Some(&Step::SetOperator { user: s.user.clone() }));

    ctl.run_setup();
    let s = wait(&ctl, "stopped before changing anything", |s| s.setup.phase == SetupPhase::NeedsTerminal);
    assert!(s.setup.manual.iter().any(|c| c.contains("apt-get install -y tailscale")), "{:?}", s.setup.manual);
    assert_eq!(s.setup.manual.last().unwrap(), &format!("sudo tailscale set --operator={}", s.user));
}
