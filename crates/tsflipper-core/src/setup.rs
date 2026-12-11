//! One-time system setup: get a system tailscaled installed, running, and
//! controllable by this app's user. The app never needs root afterwards; it is the
//! daemon's operator over the LocalAPI socket.
//!
//! Steps, each planned only when needed:
//! 1. Add Tailscale's apt repository (their documented install method; Debian
//!    does not package Tailscale). The signing key is vendored in `assets/` and
//!    pinned (see `KEYRING_SHA256`), so nothing is fetched from outside apt.
//! 2. `apt-get install tailscale`. The package installs and starts
//!    `tailscaled.service`, so the daemon is a real system service: root, starts at
//!    boot, updated by apt, independent of this app.
//! 3. `systemctl enable --now tailscaled`, when systemd runs and the daemon is not up.
//! 4. `tailscale set --operator=<user>`, so the app can change prefs and sign in.
//! 5. Only for running as an exit node, when tailscaled reports forwarding is
//!    off: turn on IP forwarding, as Tailscale's docs say
//!    (`/etc/sysctl.d/99-tailscale.conf`, then `sysctl -p`).
//!
//! Everything privileged runs through `sudo -n`, as flipctl installs an app's apt
//! dependencies. If sudo would ask for a password, or is missing, setup stops with
//! [`SetupError::NeedsTerminal`] and [`manual_commands`] says what to run by hand.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Tailscale's apt signing key, from https://pkgs.tailscale.com/stable/debian/trixie.noarmor.gpg
/// (the same file is published for bookworm).
pub const KEYRING: &[u8] = include_bytes!("../assets/tailscale-archive-keyring.gpg");
/// sha256 of [`KEYRING`] as fetched; `make check-keyring` in testing/ compares it
/// with what Tailscale publishes now.
pub const KEYRING_SHA256: &str = "3e03dacf222698c60b8e2f990b809ca1b3e104de127767864284e6c228f1fb39";
pub const KEYRING_PATH: &str = "/usr/share/keyrings/tailscale-archive-keyring.gpg";
pub const LIST_PATH: &str = "/etc/apt/sources.list.d/tailscale.list";
pub const SYSCTL_PATH: &str = "/etc/sysctl.d/99-tailscale.conf";
pub const SYSCTL: &str = "net.ipv4.ip_forward = 1\nnet.ipv6.conf.all.forwarding = 1\n";

/// What the device has, as far as setup is concerned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct System {
    /// The user this app runs as, who becomes the operator.
    pub user: String,
    pub tailscale_installed: bool,
    /// apt already knows a `tailscale` package (the repository is configured).
    pub repository: bool,
    /// Debian codename for the repository line, e.g. "trixie".
    pub codename: String,
    /// systemd is the running init (`/run/systemd/system` exists).
    pub systemd: bool,
    pub socket_exists: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    AddRepository { codename: String },
    Install,
    StartService,
    SetOperator { user: String },
    EnableForwarding,
}

impl Step {
    pub fn describe(&self) -> String {
        match self {
            Step::AddRepository { .. } => "Add Tailscale's apt repository".into(),
            Step::Install => "Install tailscale".into(),
            Step::StartService => "Start tailscaled".into(),
            Step::SetOperator { user } => format!("Let {user} control it"),
            Step::EnableForwarding => "Turn on IP forwarding".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupError {
    /// sudo would ask for a password, or is not installed: run [`manual_commands`].
    NeedsTerminal(String),
    Failed(String),
}

/// The repository line Tailscale publishes for a codename.
pub fn list_line(codename: &str) -> String {
    format!(
        "# Tailscale packages for debian {codename}\n\
         deb [signed-by={KEYRING_PATH}] https://pkgs.tailscale.com/stable/debian {codename} main\n"
    )
}

/// What to do, given the system, the daemon's current operator (None when the
/// daemon could not be asked), and whether forwarding is needed for an exit node.
pub fn plan(sys: &System, operator: Option<&str>, forwarding: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    if !sys.tailscale_installed {
        if !sys.repository {
            steps.push(Step::AddRepository { codename: sys.codename.clone() });
        }
        steps.push(Step::Install);
    }
    // The package starts the service itself; this covers a daemon that is
    // installed but stopped, and is harmless after an install.
    if sys.systemd && (!sys.tailscale_installed || !sys.socket_exists) {
        steps.push(Step::StartService);
    }
    if operator != Some(sys.user.as_str()) {
        steps.push(Step::SetOperator { user: sys.user.clone() });
    }
    if forwarding {
        steps.push(Step::EnableForwarding);
    }
    steps
}

/// The same steps as shell commands, for a terminal when sudo needs a password.
pub fn manual_commands(steps: &[Step]) -> Vec<String> {
    let mut out = Vec::new();
    for step in steps {
        match step {
            Step::AddRepository { codename } => {
                out.push(format!(
                    "curl -fsSL https://pkgs.tailscale.com/stable/debian/{codename}.noarmor.gpg | sudo tee {KEYRING_PATH} >/dev/null"
                ));
                out.push(format!(
                    "curl -fsSL https://pkgs.tailscale.com/stable/debian/{codename}.tailscale-keyring.list | sudo tee {LIST_PATH}"
                ));
            }
            Step::Install => out.push("sudo apt-get update && sudo apt-get install -y tailscale".into()),
            Step::StartService => out.push("sudo systemctl enable --now tailscaled".into()),
            Step::SetOperator { user } => out.push(format!("sudo tailscale set --operator={user}")),
            Step::EnableForwarding => {
                out.push(format!("echo 'net.ipv4.ip_forward = 1' | sudo tee -a {SYSCTL_PATH}"));
                out.push(format!("echo 'net.ipv6.conf.all.forwarding = 1' | sudo tee -a {SYSCTL_PATH}"));
                out.push(format!("sudo sysctl -p {SYSCTL_PATH}"));
            }
        }
    }
    out
}

/// Look at the device. Blocking: it may run `apt-cache`.
pub fn probe(socket: &Path) -> System {
    let tailscale_installed = which("tailscale") && which("tailscaled");
    let repository = tailscale_installed || apt_has_candidate("tailscale");
    System {
        user: current_user(),
        tailscale_installed,
        repository,
        codename: codename().unwrap_or_else(|| "trixie".into()),
        systemd: Path::new("/run/systemd/system").is_dir(),
        socket_exists: socket.exists(),
    }
}

/// Run the steps, reporting each command and its output through `log`. Blocking.
pub fn run(steps: &[Step], socket: &Path, log: &mut dyn FnMut(String)) -> Result<(), SetupError> {
    if !steps.is_empty() {
        sudo_check(log)?;
    }
    for step in steps {
        log(format!("== {}", step.describe()));
        match step {
            Step::AddRepository { codename } => {
                let dir = tempfile_dir()?;
                let key = dir.join("tailscale-archive-keyring.gpg");
                let list = dir.join("tailscale.list");
                std::fs::write(&key, KEYRING).map_err(|e| SetupError::Failed(e.to_string()))?;
                std::fs::write(&list, list_line(codename)).map_err(|e| SetupError::Failed(e.to_string()))?;
                sudo(&["install", "-D", "-m", "0644", path(&key), KEYRING_PATH], log)?;
                sudo(&["install", "-D", "-m", "0644", path(&list), LIST_PATH], log)?;
                let _ = std::fs::remove_dir_all(&dir);
            }
            Step::Install => {
                sudo(&["apt-get", "update"], log)?;
                sudo(&["apt-get", "install", "-y", "--no-install-recommends", "tailscale"], log)?;
            }
            Step::StartService => sudo(&["systemctl", "enable", "--now", "tailscaled"], log)?,
            Step::SetOperator { user } => {
                wait_for(socket, Duration::from_secs(30), log)?;
                sudo(&["tailscale", &format!("--socket={}", socket.display()), "set", &format!("--operator={user}")], log)?;
            }
            Step::EnableForwarding => {
                let dir = tempfile_dir()?;
                let conf = dir.join("99-tailscale.conf");
                std::fs::write(&conf, SYSCTL).map_err(|e| SetupError::Failed(e.to_string()))?;
                sudo(&["install", "-D", "-m", "0644", path(&conf), SYSCTL_PATH], log)?;
                sudo(&["sysctl", "-p", SYSCTL_PATH], log)?;
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }
    log("== done".into());
    Ok(())
}

fn path(p: &Path) -> &str {
    p.to_str().expect("utf-8 temp path")
}

fn tempfile_dir() -> Result<std::path::PathBuf, SetupError> {
    let dir = std::env::temp_dir().join(format!("tsflipper-setup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| SetupError::Failed(e.to_string()))?;
    Ok(dir)
}

/// Whether sudo can run without a password, before anything is changed.
fn sudo_check(log: &mut dyn FnMut(String)) -> Result<(), SetupError> {
    match Command::new("sudo").args(["-n", "true"]).stdin(Stdio::null()).output() {
        Err(_) => Err(SetupError::NeedsTerminal("sudo is not installed".into())),
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
            log(format!("sudo: {why}"));
            Err(SetupError::NeedsTerminal(if why.is_empty() { "sudo refused".into() } else { why }))
        }
    }
}

fn sudo(args: &[&str], log: &mut dyn FnMut(String)) -> Result<(), SetupError> {
    log(format!("$ sudo {}", args.join(" ")));
    let mut child = Command::new("sudo")
        .arg("-n")
        .args(args)
        // As flipctl's own installer: a package that stops to ask would hang here.
        .env("DEBIAN_FRONTEND", "noninteractive")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| SetupError::NeedsTerminal(format!("cannot run sudo: {e}")))?;
    // Merge both streams into the log, a line at a time.
    let (tx, rx) = std::sync::mpsc::channel();
    let pump = |pipe: Box<dyn std::io::Read + Send>, tx: std::sync::mpsc::Sender<String>| {
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        })
    };
    let a = pump(Box::new(child.stdout.take().unwrap()), tx.clone());
    let b = pump(Box::new(child.stderr.take().unwrap()), tx);
    for line in rx {
        log(line);
    }
    let _ = (a.join(), b.join());
    let status = child.wait().map_err(|e| SetupError::Failed(e.to_string()))?;
    if status.success() {
        Ok(())
    } else {
        Err(SetupError::Failed(format!("`sudo {}` failed ({status})", args.join(" "))))
    }
}

fn wait_for(socket: &Path, within: Duration, log: &mut dyn FnMut(String)) -> Result<(), SetupError> {
    let start = Instant::now();
    while !socket.exists() {
        if start.elapsed() > within {
            return Err(SetupError::Failed(format!("{} did not appear; is tailscaled running?", socket.display())));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    log(format!("{} is up", socket.display()));
    Ok(())
}

fn which(program: &str) -> bool {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .chain(["/usr/bin".into(), "/usr/sbin".into()])
        .any(|dir| dir.join(program).is_file())
}

fn apt_has_candidate(package: &str) -> bool {
    let Ok(out) = Command::new("apt-cache").args(["policy", package]).stdin(Stdio::null()).output() else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().any(|l| l.trim_start().starts_with("Candidate:") && !l.contains("(none)"))
}

fn codename() -> Option<String> {
    let release = std::fs::read_to_string("/etc/os-release").ok()?;
    release
        .lines()
        .find_map(|l| l.strip_prefix("VERSION_CODENAME="))
        .map(|v| v.trim_matches('"').to_string())
        .filter(|v| !v.is_empty())
}

/// The user this process runs as: `$USER`, else the passwd entry for our uid.
pub fn current_user() -> String {
    if let Ok(user) = std::env::var("USER")
        && !user.is_empty()
    {
        return user;
    }
    let uid = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("Uid:")).and_then(|l| l.split_whitespace().nth(1).map(String::from)));
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    uid.and_then(|uid| {
        passwd.lines().find_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.len() > 2 && f[2] == uid).then(|| f[0].to_string())
        })
    })
    .unwrap_or_else(|| "user".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sys() -> System {
        System {
            user: "user".into(),
            tailscale_installed: false,
            repository: false,
            codename: "trixie".into(),
            systemd: true,
            socket_exists: false,
        }
    }

    #[test]
    fn fresh_device_needs_everything() {
        assert_eq!(
            plan(&sys(), None, false),
            vec![
                Step::AddRepository { codename: "trixie".into() },
                Step::Install,
                Step::StartService,
                Step::SetOperator { user: "user".into() },
            ]
        );
    }

    #[test]
    fn only_the_missing_steps() {
        let repo = System { repository: true, ..sys() };
        assert_eq!(plan(&repo, None, false)[0], Step::Install, "repository already configured");

        let running = System { tailscale_installed: true, repository: true, socket_exists: true, ..sys() };
        assert_eq!(plan(&running, Some(""), false), vec![Step::SetOperator { user: "user".into() }]);
        assert!(plan(&running, Some("user"), false).is_empty(), "nothing to do");
        assert_eq!(plan(&running, Some("user"), true), vec![Step::EnableForwarding], "only for an exit node");

        let stopped = System { socket_exists: false, ..running.clone() };
        assert_eq!(plan(&stopped, Some("user"), false), vec![Step::StartService]);

        let no_systemd = System { systemd: false, ..sys() };
        assert!(!plan(&no_systemd, None, false).contains(&Step::StartService));
    }

    #[test]
    fn repository_line_matches_tailscales() {
        // https://pkgs.tailscale.com/stable/debian/trixie.tailscale-keyring.list
        assert_eq!(
            list_line("trixie"),
            "# Tailscale packages for debian trixie\n\
             deb [signed-by=/usr/share/keyrings/tailscale-archive-keyring.gpg] https://pkgs.tailscale.com/stable/debian trixie main\n"
        );
    }

    #[test]
    fn manual_commands_cover_every_step() {
        let cmds = manual_commands(&plan(&sys(), None, false));
        assert!(cmds.iter().any(|c| c.contains("trixie.noarmor.gpg")));
        assert!(cmds.iter().any(|c| c.contains("apt-get install -y tailscale")));
        assert_eq!(cmds.last().unwrap(), "sudo tailscale set --operator=user");
    }

    #[test]
    fn vendored_key_is_an_openpgp_key() {
        // A binary (unarmored) OpenPGP public-key packet: old format tag 6 (0x99)
        // or new format (0xc6).
        assert!(KEYRING.len() > 1000 && matches!(KEYRING[0], 0x99 | 0xc6), "first byte {:#x}", KEYRING[0]);
    }
}
