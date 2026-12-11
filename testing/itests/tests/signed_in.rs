//! Opt-in smoke test against a logged-in node (Headscale in Compose, or a real
//! tailnet). Needs TSFLIPPER_SIGNED_IN=1 and TSFLIPPER_REAL_SOCKET; the peer check
//! also needs TSFLIPPER_PEER (a peer's name or Tailscale IP) and the tailscale CLI.

use std::process::Command;
use std::time::Duration;

use tsflipper_core::{BackendState, Config, Controller, Phase, Setting, localapi};
use tsflipper_itests::*;

const TEST: &str = "signed_in_smoke";

#[test]
fn signed_in_smoke() {
    let Some(socket) = real_socket(TEST) else { return };
    if std::env::var_os("TSFLIPPER_SIGNED_IN").is_none() {
        skipped(TEST, "TSFLIPPER_SIGNED_IN is not set: no enrolled node");
        return;
    }
    let client = client(&socket);
    let rt = rt();

    // 1. The node reaches Running.
    rt.block_on(async {
        if !localapi::read_want_running(&client).await.unwrap() {
            localapi::write_want_running(&client, true).await.unwrap();
        }
        let took = wait_backend(&client, &BackendState::Running, Duration::from_secs(60)).await.expect("Running");
        eprintln!("observed: node Running after {took:?}");
    });

    // 2. The app's controller reads the actual state.
    let ctl = Controller::spawn(Config::new(&socket), || {});
    let s = wait(&ctl, Duration::from_secs(10), "controller load", |s| s.switch_enabled() && s.backend.is_some());
    assert_eq!((s.want_running(), s.backend.clone()), (Some(true), Some(BackendState::Running)), "{s:#?}");

    // 3. Toggling off: WantRunning false and Stopped.
    ctl.toggle();
    let s = wait(&ctl, Duration::from_secs(10), "off confirmed", |s| s.writes_done == 1 && s.phase == Phase::Idle);
    assert_eq!(s.want_running(), Some(false), "{s:#?}");
    let took = rt.block_on(wait_backend(&client, &BackendState::Stopped, Duration::from_secs(15))).expect("Stopped");
    eprintln!("observed: Stopped {took:?} after the confirmed off write");
    wait(&ctl, Duration::from_secs(10), "controller shows Stopped", |s| s.backend == Some(BackendState::Stopped));

    // 4. Toggling on restores Running within a bounded time.
    ctl.toggle();
    let s = wait(&ctl, Duration::from_secs(10), "on confirmed", |s| s.writes_done == 2 && s.phase == Phase::Idle);
    assert_eq!(s.want_running(), Some(true), "{s:#?}");
    let took = rt.block_on(wait_backend(&client, &BackendState::Running, Duration::from_secs(60))).expect("Running");
    eprintln!("observed: Running {took:?} after the confirmed on write");
    wait(&ctl, Duration::from_secs(10), "controller shows Running", |s| s.backend == Some(BackendState::Running));

    // 5. Run as exit node: Pending until the tailnet admin approves, then On.
    ctl.set(Setting::AdvertiseExitNode, true);
    let s = wait(&ctl, Duration::from_secs(10), "advertised", |s| s.writes_done == 3 && s.phase == Phase::Idle);
    eprintln!(
        "observed: advertising exit node: approved={:?} forwarding warning={:?}",
        s.exit_node_approved, s.forwarding_warning
    );
    assert!(s.exit_node_pending(), "advertised but not approved yet: {s:#?}");
    match std::env::var_os("TSFLIPPER_HANDOFF").map(std::path::PathBuf::from) {
        Some(handoff) => {
            std::fs::write(handoff.join("approve-routes"), "tsflipper-node").unwrap();
            let start = std::time::Instant::now();
            wait(&ctl, Duration::from_secs(30), "approved", |s| s.exit_node_approved == Some(true));
            eprintln!("observed: exit node approved {:?} after the admin's approval", start.elapsed());
        }
        None => skipped("signed_in_smoke exit-node approval", "TSFLIPPER_HANDOFF is not set: no admin to approve"),
    }
    ctl.set(Setting::AdvertiseExitNode, false);
    let s = wait(&ctl, Duration::from_secs(10), "no longer advertised", |s| s.writes_done == 4 && s.phase == Phase::Idle);
    assert_eq!(s.value(Setting::AdvertiseExitNode), Some(false));
    wait(&ctl, Duration::from_secs(30), "no longer an exit node", |s| s.exit_node_approved == Some(false));
    drop(ctl);

    // 5. Peer connectivity, when a peer is supplied.
    let Some(peer) = std::env::var("TSFLIPPER_PEER").ok().filter(|p| !p.is_empty()) else {
        skipped("signed_in_smoke peer check", "TSFLIPPER_PEER is not set");
        return;
    };
    let cli = std::env::var("TSFLIPPER_TAILSCALE_CLI").unwrap_or_else(|_| "tailscale".into());
    // Disco ping over the tailnet: works with userspace networking, where ordinary
    // sockets in this container are not routed through Tailscale.
    let out = Command::new(&cli)
        .arg(format!("--socket={}", socket.display()))
        .args(["ping", "--c=10", "--timeout=5s", &peer])
        .output()
        .expect("run tailscale ping");
    let text = String::from_utf8_lossy(&out.stdout);
    eprintln!("observed: tailscale ping {peer}:\n{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("pong from"), "peer {peer} did not answer");
}
