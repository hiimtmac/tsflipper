//! The app's one-time setup against a real Debian with passwordless sudo and
//! Tailscale's real apt repository: what happens on a fresh device. Destructive
//! (it installs packages), so it only runs where TSFLIPPER_SETUP_TEST=1, in the
//! disposable `setup-test` container.
//!
//! No systemd in a container, so the test starts tailscaled itself between the
//! install and the operator step, as the package's service would on a device.

use std::path::Path;
use std::process::{Child, Command};
use std::time::Duration;

use tsflipper_core::setup::{self, Step};
use tsflipper_core::{Setting, localapi};
use tsflipper_itests::*;

const TEST: &str = "fresh_device_setup";
const SOCKET: &str = "/run/tailscale/tailscaled.sock";

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = Command::new("sudo").args(["-n", "pkill", "-x", "tailscaled"]).status();
        let _ = self.0.wait();
    }
}

#[test]
fn fresh_device_setup() {
    if std::env::var_os("TSFLIPPER_SETUP_TEST").is_none() {
        skipped(TEST, "TSFLIPPER_SETUP_TEST is not set (it installs packages; run make setup-test)");
        return;
    }
    let socket = Path::new(SOCKET);
    let mut log = |line: String| eprintln!("  | {line}");

    // 1. A fresh device: nothing installed, no repository.
    let sys = setup::probe(socket);
    eprintln!("observed: {sys:?}");
    assert!(!sys.tailscale_installed && !sys.repository, "{sys:?}");
    let steps = setup::plan(&sys, None, false);
    assert_eq!(
        steps,
        vec![
            Step::AddRepository { codename: "trixie".into() },
            Step::Install,
            Step::SetOperator { user: sys.user.clone() },
        ],
        "no StartService without systemd"
    );

    // 2. Repository and install, exactly as the app runs them.
    setup::run(&steps[..2], socket, &mut log).expect("repository + install");
    let key = std::fs::read(setup::KEYRING_PATH).unwrap();
    assert_eq!(key, setup::KEYRING, "the vendored key is what apt trusts");
    let list = std::fs::read_to_string(setup::LIST_PATH).unwrap();
    assert!(list.contains("https://pkgs.tailscale.com/stable/debian trixie main"), "{list}");
    let installed = setup::probe(socket);
    assert!(installed.tailscale_installed, "tailscale installed from Tailscale's repository");
    let version = Command::new("tailscale").arg("version").output().unwrap();
    eprintln!("observed: installed tailscale {}", String::from_utf8_lossy(&version.stdout).lines().next().unwrap_or("?"));

    // 3. What the package's systemd unit would do on a device.
    let _daemon = Daemon(
        Command::new("sudo")
            .args(["-n", "tailscaled", "--tun=userspace-networking", "--state=mem:", &format!("--socket={SOCKET}")])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("start tailscaled"),
    );

    // 4. Before the operator step the app can read but not write.
    let client = client(&socket.to_path_buf());
    let rt = rt();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while rt.block_on(localapi::read_prefs(&client)).is_err() {
        assert!(std::time::Instant::now() < deadline, "tailscaled did not come up");
        std::thread::sleep(Duration::from_millis(250));
    }
    let before = rt.block_on(localapi::read_prefs(&client)).unwrap();
    assert_eq!(before.operator, "");
    let denied = rt.block_on(localapi::write_setting(&client, Setting::CorpDns, false)).expect_err("not operator yet");
    eprintln!("observed: before setup, a write -> {denied}");

    // 5. The operator step, then the app is in control.
    assert_eq!(setup::plan(&installed, Some(&before.operator), false), vec![Step::SetOperator { user: sys.user.clone() }]);
    setup::run(&steps[2..], socket, &mut log).expect("operator");
    let after = rt.block_on(localapi::read_prefs(&client)).unwrap();
    assert_eq!(after.operator, sys.user);
    rt.block_on(localapi::write_setting(&client, Setting::CorpDns, false)).expect("operator can write");
    assert!(setup::plan(&setup::probe(socket), Some(&after.operator), false).is_empty(), "nothing left to do");
    eprintln!("observed: setup complete; {} can change prefs", sys.user);
}
