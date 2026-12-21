use std::path::Path;
use std::process::ExitCode;

use coop_forwarder::config::ServerConfig;
use coop_forwarder::dht;
use coop_forwarder::ed25519;
use coop_forwarder::server::ForwarderServer;

fn main() -> ExitCode {
    let cfg = match ServerConfig::from_env_and_args() {
        Ok(Some(c)) => c,
        Ok(None) => return ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };

    if let Some(keygen_path) = &cfg.dht_keygen_path {
        match dht::keygen_to_file(Path::new(keygen_path)) {
            Ok(pk) => {
                println!("Generated Ed25519 DHT seed at {keygen_path}");
                println!("Public key (embed in clients): {}", ed25519::to_hex(&pk));
                return ExitCode::SUCCESS;
            }
            Err(err) => {
                eprintln!("error: {err}");
                return ExitCode::FAILURE;
            }
        }
    }

    let mut server = match ForwarderServer::bind(&cfg) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: failed to bind server socket: {err}");
            return ExitCode::FAILURE;
        }
    };

    match server.local_addr() {
        Ok(addr) => println!(
            "coop-forwarder listening on {addr} (max_rooms={}, idle_timeout={}s, max_relay_bps={:.0})",
            cfg.max_rooms,
            cfg.idle_timeout.as_secs(),
            cfg.max_relay_bps
        ),
        Err(err) => eprintln!("warn: could not read local_addr: {err}"),
    }

    let _dht_thread = match (&cfg.dht_key_path, &cfg.dht_advertise) {
        (Some(key_path), Some((adv_host, adv_port))) => match dht::load_seed_file(Path::new(key_path))
        {
            Ok(seed) => Some(dht::spawn_announcer(
                seed,
                adv_host.clone(),
                *adv_port,
                server.running_flag(),
            )),
            Err(err) => {
                eprintln!("error: {err}");
                return ExitCode::FAILURE;
            }
        },
        _ => None,
    };

    server.run();
    ExitCode::SUCCESS
}
