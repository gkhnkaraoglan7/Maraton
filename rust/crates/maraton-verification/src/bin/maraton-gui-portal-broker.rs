//! Session-UID GNOME/Wayland Portal Broker daemon.
//!
//! Runs inside the user's graphical session UID, accesses AT-SPI and
//! `xdg-desktop-portal` Screenshot via an anonymous `memfd` helper/capture buffer
//! (no observation files created on disk), and serves read-only observations over
//! a private Unix domain socket authenticated via `SO_PEERCRED`.

use maraton_verification::{
    default_portal_broker_socket, run_portal_broker_server, PortalBrokerConfig,
};
use std::collections::HashSet;
use std::path::PathBuf;

fn main() {
    let mut socket_path = default_portal_broker_socket().unwrap_or_else(|| {
        eprintln!("XDG_RUNTIME_DIR yok; portal broker fail-closed");
        std::process::exit(1);
    });
    if std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none() {
        eprintln!("GUI oturumu yok; portal broker fail-closed");
        std::process::exit(1);
    }
    let mut allowed_client_uids = HashSet::new();
    let mut socket_mode: u32 = 0o600;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => {
                socket_path = PathBuf::from(args.next().unwrap_or_else(|| {
                    eprintln!("--socket için yol gerekli");
                    std::process::exit(64);
                }));
            }
            "--allow-uid" => {
                let raw = args.next().unwrap_or_else(|| {
                    eprintln!("--allow-uid için UID gerekli");
                    std::process::exit(64);
                });
                let uid: u32 = raw.parse().unwrap_or_else(|_| {
                    eprintln!("geçersiz UID: {raw}");
                    std::process::exit(64);
                });
                allowed_client_uids.insert(uid);
            }
            "--socket-mode" => {
                let raw = args.next().unwrap_or_else(|| {
                    eprintln!("--socket-mode için octal izin gerekli");
                    std::process::exit(64);
                });
                socket_mode =
                    u32::from_str_radix(raw.trim_start_matches("0o"), 8).unwrap_or_else(|_| {
                        eprintln!("geçersiz izin: {raw}");
                        std::process::exit(64);
                    });
            }
            "--help" | "-h" => {
                println!(
                    "maraton-gui-portal-broker [--socket PATH] [--allow-uid UID]... [--socket-mode OCTAL]"
                );
                return;
            }
            other => {
                eprintln!("bilinmeyen argüman: {other}");
                std::process::exit(64);
            }
        }
    }

    if allowed_client_uids.is_empty() {
        allowed_client_uids.insert(unsafe { libc::geteuid() });
    }

    let config = PortalBrokerConfig {
        socket_path,
        allowed_client_uids,
        socket_mode,
    };
    if let Err(err) = run_portal_broker_server(config) {
        eprintln!("maraton-gui-portal-broker hatası: {err}");
        std::process::exit(1);
    }
}
