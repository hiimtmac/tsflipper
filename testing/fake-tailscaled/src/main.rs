//! fake-tailscaled: the test fake as a standalone server, for the preview.
//!
//!     fake-tailscaled [--socket PATH] [--scenario NAME] [--mode OCTAL] [--list]
//!
//! Defaults come from FAKE_SOCKET, FAKE_SCENARIO and FAKE_SOCKET_MODE, then
//! /run/tailscale/tailscaled.sock, `running` and 0660.

use std::path::PathBuf;

use fake_tailscaled::{SCENARIOS, Scenario, serve};

fn main() {
    let mut socket = std::env::var("FAKE_SOCKET").unwrap_or_else(|_| "/run/tailscale/tailscaled.sock".into());
    let mut scenario = std::env::var("FAKE_SCENARIO").unwrap_or_else(|_| "running".into());
    let mut mode = std::env::var("FAKE_SOCKET_MODE").unwrap_or_else(|_| "660".into());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => socket = args.next().unwrap_or_else(|| usage()),
            "--scenario" => scenario = args.next().unwrap_or_else(|| usage()),
            "--mode" => mode = args.next().unwrap_or_else(|| usage()),
            "--list" => {
                for (name, what) in SCENARIOS {
                    println!("{name:18} {what}");
                }
                return;
            }
            _ => usage(),
        }
    }
    let Some(chosen) = Scenario::named(&scenario) else {
        eprintln!("fake-tailscaled: unknown scenario {scenario:?}; --list shows them");
        std::process::exit(2);
    };
    let mode = u32::from_str_radix(&mode, 8).unwrap_or_else(|_| usage());
    let socket = PathBuf::from(socket);
    eprintln!("fake-tailscaled: scenario {scenario} on {} (mode {mode:o})", socket.display());
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    if let Err(e) = rt.block_on(serve(&socket, chosen, mode)) {
        eprintln!("fake-tailscaled: {e}");
        std::process::exit(1);
    }
}

fn usage() -> ! {
    eprintln!("usage: fake-tailscaled [--socket PATH] [--scenario NAME] [--mode OCTAL] [--list]");
    std::process::exit(2);
}
