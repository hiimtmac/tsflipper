//! The sign-in flow end to end, against a real tailscaled that starts signed out
//! and a real control server (Headscale in Compose). The app's controller starts
//! the login and gets the URL it would show as a QR code; the `login-phone`
//! service plays the phone that scans it and approves the login.
//!
//! Needs TSFLIPPER_REAL_SOCKET (the signed-out node) and TSFLIPPER_HANDOFF (a
//! directory shared with the phone).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use tsflipper_core::view::{Menu, menu};
use tsflipper_core::{BackendState, Config, Controller, Phase, localapi};
use tsflipper_itests::*;

const TEST: &str = "sign_in_with_qr_flow";

#[test]
fn sign_in_with_qr_flow() {
    let Some(socket) = real_socket(TEST) else { return };
    let Some(handoff) = std::env::var_os("TSFLIPPER_HANDOFF").map(PathBuf::from) else {
        skipped(TEST, "TSFLIPPER_HANDOFF is not set: no phone to approve the login");
        return;
    };
    let ctl = Controller::spawn(Config::new(&socket), || {});
    let s = wait(&ctl, Duration::from_secs(15), "load", |s| s.switch_enabled() && s.backend.is_some());
    eprintln!("observed: before sign-in BackendState={:?} WantRunning={:?}", s.backend, s.want_running());
    assert!(s.signed_out(), "the node must start signed out: {s:#?}");
    assert!(menu(&s, Menu::Main).links().contains(&Menu::SignIn), "{:?} for {s:#?}", menu(&s, Menu::Main).links());

    // What opening the Sign in page does.
    ctl.sign_in();
    let s = wait(&ctl, Duration::from_secs(30), "sign-in URL", |s| s.auth_url.is_some());
    let url = s.auth_url.clone().unwrap();
    assert_eq!(menu(&s, Menu::SignIn).qr.as_deref(), Some(url.as_str()), "shown as the QR code");
    assert!(url.starts_with("http://headscale:8080/"), "URL from the control server");
    eprintln!("observed: sign-in URL from the control server ({} chars; not printed)", url.len());

    // The phone scans it and approves.
    std::fs::write(handoff.join("url"), &url).expect("hand the URL to the phone");
    let start = Instant::now();
    let s = wait(&ctl, Duration::from_secs(60), "signed in", |s| s.backend == Some(BackendState::Running));
    eprintln!("observed: Running {:?} after the phone approved", start.elapsed());
    assert!(handoff.join("approved").exists(), "the phone approved it");
    assert!(!s.signing_in && s.auth_url.is_none(), "{s:#?}");
    assert_eq!(s.want_running(), Some(true));

    // And out again.
    ctl.log_out();
    let s = wait(&ctl, Duration::from_secs(30), "signed out", |s| s.signed_out() && s.phase == Phase::Idle);
    eprintln!("observed: after log out BackendState={:?} WantRunning={:?}", s.backend, s.want_running());
    let client = client(&socket);
    let status = rt().block_on(localapi::read_status(&client)).unwrap();
    assert_eq!(status.backend, BackendState::NeedsLogin);
}
