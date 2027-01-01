//! Separate-UID GUI Evidence Collector daemon.
//!
//! Intended to run as a dedicated system account (e.g. `maraton-collector`)
//! owning a private `0700` storage directory. Accepts requests over a Unix
//! domain socket and authenticates callers with `SO_PEERCRED`.

use maraton_verification::{
    run_collector_server, CollectorServerConfig, DEFAULT_GUI_COLLECTOR_SOCKET,
};
use std::collections::HashSet;
use std::path::PathBuf;

fn main() {
    let mut socket_path = PathBuf::from(DEFAULT_GUI_COLLECTOR_SOCKET);
    let mut storage_dir = PathBuf::from("/var/lib/maraton-gui-collector");
    let mut allowed_client_uids = HashSet::new();
    let mut socket_mode: u32 = 0o660;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => {
                socket_path = PathBuf::from(args.next().unwrap_or_else(|| {
                    eprintln!("--socket için yol gerekli");
                    std::process::exit(64);
                }));
            }
            "--storage-dir" => {
                storage_dir = PathBuf::from(args.next().unwrap_or_else(|| {
                    eprintln!("--storage-dir için yol gerekli");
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
                    "maraton-gui-collector [--socket PATH] [--storage-dir PATH] --allow-uid UID [--allow-uid UID]... [--socket-mode OCTAL]"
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
        eprintln!("en az bir --allow-uid gerekli");
        std::process::exit(64);
    }

    let config = CollectorServerConfig {
        socket_path,
        storage_dir,
        allowed_client_uids,
        socket_mode,
    };
    if let Err(err) = run_collector_server(config) {
        eprintln!("maraton-gui-collector hatası: {err}");
        std::process::exit(1);
    }
}
