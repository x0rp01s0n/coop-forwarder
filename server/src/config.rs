use std::env;
use std::net::SocketAddr;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind_addr: SocketAddr,
    pub allow_ipv4_fallback: bool,
    pub max_rooms: usize,
    pub max_rooms_per_ip: usize,
    pub idle_timeout: Duration,
    pub max_control_pps: f64,
    pub control_burst: f64,
    pub max_list_pps: f64,
    pub list_burst: f64,
    pub max_relay_bps: f64,
    pub relay_byte_burst: f64,
    pub max_relay_pps: f64,
    pub relay_pkt_burst: f64,
    pub max_global_relay_bps: f64,
    pub global_relay_byte_burst: f64,
    pub max_monthly_relay_bytes: u64,
    pub dht_key_path: Option<String>,
    pub dht_advertise: Option<(String, u16)>,
    pub dht_keygen_path: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: "[::]:27800".parse().expect("valid default bind addr"),
            allow_ipv4_fallback: true,
            max_rooms: 1024,
            max_rooms_per_ip: 8,
            idle_timeout: Duration::from_secs(45),
            max_control_pps: 30.0,
            control_burst: 60.0,
            max_list_pps: 5.0,
            list_burst: 10.0,
            max_relay_bps: 512.0 * 1024.0,
            relay_byte_burst: 128.0 * 1024.0,
            max_relay_pps: 1000.0,
            relay_pkt_burst: 250.0,
            max_global_relay_bps: 2_500_000.0,
            global_relay_byte_burst: 512_000.0,
            max_monthly_relay_bytes: 8 * 1024 * 1024 * 1024 * 1024,
            dht_key_path: None,
            dht_advertise: None,
            dht_keygen_path: None,
        }
    }
}

fn parse_host_port(s: &str) -> Result<(String, u16), String> {
    let (host, port_s) = s
        .rsplit_once(':')
        .ok_or_else(|| format!("Expected HOST:PORT, got: {s}"))?;
    let clean_host = host.trim_start_matches('[').trim_end_matches(']');
    if clean_host.is_empty() {
        return Err(format!("Empty host in: {s}"));
    }
    let port: u16 = port_s
        .parse()
        .map_err(|_| format!("Invalid port in: {s}"))?;
    if port == 0 {
        return Err(format!("Port must be 1..=65535 in: {s}"));
    }
    Ok((clean_host.to_owned(), port))
}

impl ServerConfig {
    pub fn from_env_and_args() -> Result<Option<Self>, String> {
        let mut cfg = Self::default();

        if let Ok(val) = env::var("COOP_BIND") {
            cfg.bind_addr = val
                .parse()
                .map_err(|_| format!("Invalid COOP_BIND address: {val}"))?;
            cfg.allow_ipv4_fallback = false;
        }
        if let Ok(val) = env::var("COOP_MAX_ROOMS") {
            cfg.max_rooms = val
                .parse()
                .map_err(|_| format!("Invalid COOP_MAX_ROOMS: {val}"))?;
        }
        if let Ok(val) = env::var("COOP_MAX_ROOMS_PER_IP") {
            cfg.max_rooms_per_ip = val
                .parse()
                .map_err(|_| format!("Invalid COOP_MAX_ROOMS_PER_IP: {val}"))?;
        }
        if let Ok(val) = env::var("COOP_IDLE_TIMEOUT") {
            let secs: u64 = val
                .parse()
                .map_err(|_| format!("Invalid COOP_IDLE_TIMEOUT: {val}"))?;
            cfg.idle_timeout = Duration::from_secs(secs.max(5));
        }
        if let Ok(val) = env::var("COOP_MAX_CONTROL_PPS") {
            let pps: f64 = val
                .parse()
                .map_err(|_| format!("Invalid COOP_MAX_CONTROL_PPS: {val}"))?;
            cfg.max_control_pps = pps.max(1.0);
            cfg.control_burst = (pps * 2.0).max(4.0);
        }
        if let Ok(val) = env::var("COOP_MAX_RELAY_BPS") {
            let bps: f64 = val
                .parse()
                .map_err(|_| format!("Invalid COOP_MAX_RELAY_BPS: {val}"))?;
            cfg.max_relay_bps = bps.max(1400.0);
            cfg.relay_byte_burst = (bps * 0.25).max(1400.0 * 4.0);
        }
        if let Ok(val) = env::var("COOP_MAX_GLOBAL_RELAY_BPS") {
            let bps: f64 = val
                .parse()
                .map_err(|_| format!("Invalid COOP_MAX_GLOBAL_RELAY_BPS: {val}"))?;
            cfg.max_global_relay_bps = bps.max(1400.0);
            cfg.global_relay_byte_burst = (bps * 0.2).max(1400.0 * 8.0);
        }
        if let Ok(val) = env::var("COOP_MAX_MONTHLY_RELAY_BYTES") {
            cfg.max_monthly_relay_bytes = val
                .parse()
                .map_err(|_| format!("Invalid COOP_MAX_MONTHLY_RELAY_BYTES: {val}"))?;
        }
        if let Ok(val) = env::var("COOP_DHT_KEY") {
            if !val.trim().is_empty() {
                cfg.dht_key_path = Some(val);
            }
        }
        if let Ok(val) = env::var("COOP_DHT_ADVERTISE") {
            if !val.trim().is_empty() {
                cfg.dht_advertise = Some(parse_host_port(&val)?);
            }
        }

        let mut args = env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "-h" | "--help" => {
                    print_help();
                    return Ok(None);
                }
                "--bind" => {
                    let val = args.next().ok_or("Missing value for --bind")?;
                    cfg.bind_addr = val
                        .parse()
                        .map_err(|_| format!("Invalid --bind address: {val}"))?;
                    cfg.allow_ipv4_fallback = false;
                }
                "--max-rooms" => {
                    let val = args.next().ok_or("Missing value for --max-rooms")?;
                    cfg.max_rooms = val
                        .parse()
                        .map_err(|_| format!("Invalid --max-rooms: {val}"))?;
                }
                "--max-rooms-per-ip" => {
                    let val = args.next().ok_or("Missing value for --max-rooms-per-ip")?;
                    cfg.max_rooms_per_ip = val
                        .parse()
                        .map_err(|_| format!("Invalid --max-rooms-per-ip: {val}"))?;
                }
                "--idle-timeout" => {
                    let val = args.next().ok_or("Missing value for --idle-timeout")?;
                    let secs: u64 = val
                        .parse()
                        .map_err(|_| format!("Invalid --idle-timeout: {val}"))?;
                    cfg.idle_timeout = Duration::from_secs(secs.max(5));
                }
                "--max-control-pps" => {
                    let val = args.next().ok_or("Missing value for --max-control-pps")?;
                    let pps: f64 = val
                        .parse()
                        .map_err(|_| format!("Invalid --max-control-pps: {val}"))?;
                    cfg.max_control_pps = pps.max(1.0);
                    cfg.control_burst = (pps * 2.0).max(4.0);
                }
                "--max-relay-bps" => {
                    let val = args.next().ok_or("Missing value for --max-relay-bps")?;
                    let bps: f64 = val
                        .parse()
                        .map_err(|_| format!("Invalid --max-relay-bps: {val}"))?;
                    cfg.max_relay_bps = bps.max(1400.0);
                    cfg.relay_byte_burst = (bps * 0.25).max(1400.0 * 4.0);
                }
                "--max-global-relay-bps" => {
                    let val = args.next().ok_or("Missing value for --max-global-relay-bps")?;
                    let bps: f64 = val
                        .parse()
                        .map_err(|_| format!("Invalid --max-global-relay-bps: {val}"))?;
                    cfg.max_global_relay_bps = bps.max(1400.0);
                    cfg.global_relay_byte_burst = (bps * 0.2).max(1400.0 * 8.0);
                }
                "--max-monthly-relay-bytes" => {
                    let val = args
                        .next()
                        .ok_or("Missing value for --max-monthly-relay-bytes")?;
                    cfg.max_monthly_relay_bytes = val
                        .parse()
                        .map_err(|_| format!("Invalid --max-monthly-relay-bytes: {val}"))?;
                }
                "--dht-key" => {
                    let val = args.next().ok_or("Missing value for --dht-key")?;
                    cfg.dht_key_path = Some(val);
                }
                "--dht-advertise" => {
                    let val = args.next().ok_or("Missing value for --dht-advertise")?;
                    cfg.dht_advertise = Some(parse_host_port(&val)?);
                }
                "--dht-keygen" => {
                    let val = args.next().ok_or("Missing value for --dht-keygen")?;
                    cfg.dht_keygen_path = Some(val);
                }
                other => return Err(format!("Unknown argument: {other} (try --help)")),
            }
        }

        Ok(Some(cfg))
    }
}

fn print_help() {
    println!(
        "coop-forwarder - Hybrid UDP Hole-Punching & Relay Service\n\
         \n\
         OPTIONS:\n\
           --bind <IP:PORT>         UDP bind address (default: [::]:27800, env: COOP_BIND)\n\
           --max-rooms <N>          Maximum concurrent rooms (default: 1024, env: COOP_MAX_ROOMS)\n\
           --max-rooms-per-ip <N>   Max rooms hosted per IP (default: 8, env: COOP_MAX_ROOMS_PER_IP)\n\
           --idle-timeout <SECS>    Peer idle timeout in seconds (default: 45, env: COOP_IDLE_TIMEOUT)\n\
           --max-control-pps <PPS>  Control packets/sec limit per IP (default: 30, env: COOP_MAX_CONTROL_PPS)\n\
           --max-relay-bps <BPS>          Relay bytes/sec limit per room (default: 524288, env: COOP_MAX_RELAY_BPS)\n\
           --max-global-relay-bps <BPS>   Global relay bytes/sec cap (default: 2500000, env: COOP_MAX_GLOBAL_RELAY_BPS)\n\
           --max-monthly-relay-bytes <B>  Hard 30-day relay byte cap (default: 8796093022208 / 8 TiB, env: COOP_MAX_MONTHLY_RELAY_BYTES)\n\
           --dht-key <PATH>               Ed25519 seed file (64 hex chars) for BEP 44 DHT announce (env: COOP_DHT_KEY)\n\
           --dht-advertise <HOST:PORT>    Public endpoint to publish via BEP 44 DHT (env: COOP_DHT_ADVERTISE)\n\
           --dht-keygen <PATH>            Generate a new Ed25519 DHT seed file, print its pubkey hex, and exit\n\
           -h, --help                     Show this help message"
    );
}
