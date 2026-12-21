use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::bencode::{self, BValue};
use crate::crypto::random_bytes;
use crate::ed25519;
use crate::sha1::sha1;

const BOOTSTRAP_NODES: &[&str] = &[
    "router.bittorrent.com:6881",
    "dht.transmissionbt.com:6881",
    "router.utorrent.com:6881",
];

const ANNOUNCE_INTERVAL: Duration = Duration::from_secs(45 * 60);
const ANNOUNCE_ROUND_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_CLOSEST_NODES: usize = 16;

pub fn keygen_to_file(path: &Path) -> Result<[u8; 32], String> {
    let mut seed = [0u8; 32];
    random_bytes(&mut seed);
    let pk = ed25519::pubkey_from_seed(&seed);
    let hex = ed25519::to_hex(&seed);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("create dir failed: {e}"))?;
        }
    }
    fs::write(path, format!("{hex}\n")).map_err(|e| format!("write key failed: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(pk)
}

pub fn load_seed_file(path: &Path) -> Result<[u8; 32], String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("read dht key failed: {e}"))?;
    ed25519::parse_hex_32(&raw).ok_or_else(|| "dht key file must contain 64 hex chars".into())
}

/// Build the exact BEP 44 signable byte buffer: `3:seqi<seq>e1:v<len>:<value>`.
pub fn bep44_signable(seq: i64, value: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(32 + value.len());
    buf.extend_from_slice(b"3:seqi");
    buf.extend_from_slice(seq.to_string().as_bytes());
    buf.extend_from_slice(b"e1:v");
    buf.extend_from_slice(value.len().to_string().as_bytes());
    buf.push(b':');
    buf.extend_from_slice(value);
    buf
}

pub fn build_endpoint_value(host: &str, port: u16) -> Vec<u8> {
    format!("{{\"host\":\"{host}\",\"port\":{port}}}").into_bytes()
}

pub fn spawn_announcer(
    seed: [u8; 32],
    advertise_host: String,
    advertise_port: u16,
    running: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    let pubkey = ed25519::pubkey_from_seed(&seed);
    let target = sha1(&pubkey);
    let mut node_id = [0u8; 20];
    random_bytes(&mut node_id);
    // Keep last 4 bytes close to nothing special; standard random 20-byte node ID.

    println!(
        "dht: BEP 44 announcer started (pubkey={}, target={}, advertise={}:{})",
        ed25519::to_hex(&pubkey),
        ed25519::to_hex(&target),
        advertise_host,
        advertise_port
    );

    thread::spawn(move || {
        while running.load(Ordering::Relaxed) {
            announce_once(&seed, &pubkey, &target, &node_id, &advertise_host, advertise_port);

            let deadline = Instant::now() + ANNOUNCE_INTERVAL;
            while running.load(Ordering::Relaxed) && Instant::now() < deadline {
                thread::sleep(Duration::from_secs(1));
            }
        }
    })
}

fn xor_dist(a: &[u8; 20], b: &[u8; 20]) -> [u8; 20] {
    let mut d = [0u8; 20];
    for i in 0..20 {
        d[i] = a[i] ^ b[i];
    }
    d
}

fn build_get_msg(tx: &[u8], node_id: &[u8; 20], target: &[u8; 20]) -> Vec<u8> {
    let mut a = BTreeMap::new();
    a.insert(b"id".to_vec(), BValue::Bytes(node_id.to_vec()));
    a.insert(b"target".to_vec(), BValue::Bytes(target.to_vec()));
    let mut m = BTreeMap::new();
    m.insert(b"t".to_vec(), BValue::Bytes(tx.to_vec()));
    m.insert(b"y".to_vec(), BValue::Bytes(b"q".to_vec()));
    m.insert(b"q".to_vec(), BValue::Bytes(b"get".to_vec()));
    m.insert(b"a".to_vec(), BValue::Dict(a));
    BValue::Dict(m).to_bytes()
}

fn build_put_msg(
    tx: &[u8],
    node_id: &[u8; 20],
    pubkey: &[u8; 32],
    seq: i64,
    sig: &[u8; 64],
    token: &[u8],
    value: &[u8],
) -> Vec<u8> {
    let mut a = BTreeMap::new();
    a.insert(b"id".to_vec(), BValue::Bytes(node_id.to_vec()));
    a.insert(b"k".to_vec(), BValue::Bytes(pubkey.to_vec()));
    a.insert(b"seq".to_vec(), BValue::Int(seq));
    a.insert(b"sig".to_vec(), BValue::Bytes(sig.to_vec()));
    a.insert(b"token".to_vec(), BValue::Bytes(token.to_vec()));
    a.insert(b"v".to_vec(), BValue::Bytes(value.to_vec()));
    let mut m = BTreeMap::new();
    m.insert(b"t".to_vec(), BValue::Bytes(tx.to_vec()));
    m.insert(b"y".to_vec(), BValue::Bytes(b"q".to_vec()));
    m.insert(b"q".to_vec(), BValue::Bytes(b"put".to_vec()));
    m.insert(b"a".to_vec(), BValue::Dict(a));
    BValue::Dict(m).to_bytes()
}

fn parse_compact_nodes(raw: &[u8]) -> Vec<([u8; 20], SocketAddr)> {
    let mut out = Vec::new();
    for chunk in raw.chunks_exact(26) {
        let mut id = [0u8; 20];
        id.copy_from_slice(&chunk[0..20]);
        let ip = Ipv4Addr::new(chunk[20], chunk[21], chunk[22], chunk[23]);
        let port = u16::from_be_bytes([chunk[24], chunk[25]]);
        if port > 0 && !ip.is_unspecified() {
            out.push((id, SocketAddr::V4(SocketAddrV4::new(ip, port))));
        }
    }
    out
}

fn announce_once(
    seed: &[u8; 32],
    pubkey: &[u8; 32],
    target: &[u8; 20],
    node_id: &[u8; 20],
    host: &str,
    port: u16,
) {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
        eprintln!("dht: failed to bind UDP socket");
        return;
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(150)));

    let mut queried: HashSet<SocketAddr> = HashSet::new();
    let mut frontier: Vec<([u8; 20], SocketAddr)> = Vec::new();
    let mut token_nodes: HashMap<SocketAddr, ([u8; 20], Vec<u8>)> = HashMap::new();

    for name in BOOTSTRAP_NODES {
        if let Ok(addrs) = name.to_socket_addrs() {
            for addr in addrs.filter(|a| a.is_ipv4()) {
                if queried.insert(addr) {
                    let msg = build_get_msg(b"g0", node_id, target);
                    let _ = sock.send_to(&msg, addr);
                }
            }
        }
    }

    let deadline = Instant::now() + ANNOUNCE_ROUND_TIMEOUT;
    let mut buf = [0u8; 2048];
    let mut last_send = Instant::now();
    let mut tx_counter: u16 = 1;

    while Instant::now() < deadline {
        if let Ok((len, src)) = sock.recv_from(&mut buf) {
            if let Some(val) = bencode::decode(&buf[..len]) {
                if let Some(r) = val.get(b"r") {
                    if let (Some(id_bytes), Some(tok)) = (
                        r.get(b"id").and_then(|v| v.as_bytes()),
                        r.get(b"token").and_then(|v| v.as_bytes()),
                    ) {
                        if id_bytes.len() == 20 && !tok.is_empty() {
                            let mut nid = [0u8; 20];
                            nid.copy_from_slice(id_bytes);
                            token_nodes.insert(src, (nid, tok.to_vec()));
                        }
                    }
                    if let Some(nodes_bytes) = r.get(b"nodes").and_then(|v| v.as_bytes()) {
                        for (nid, addr) in parse_compact_nodes(nodes_bytes) {
                            if !queried.contains(&addr) {
                                frontier.push((nid, addr));
                            }
                        }
                    }
                }
            }
        }

        if last_send.elapsed() >= Duration::from_millis(200) && !frontier.is_empty() {
            last_send = Instant::now();
            frontier.sort_by_key(|(nid, _)| xor_dist(nid, target));
            let mut sent = 0;
            while sent < 8 && !frontier.is_empty() {
                let (_, addr) = frontier.remove(0);
                if queried.insert(addr) {
                    let tx = tx_counter.to_be_bytes();
                    tx_counter = tx_counter.wrapping_add(1);
                    let msg = build_get_msg(&tx, node_id, target);
                    let _ = sock.send_to(&msg, addr);
                    sent += 1;
                }
            }
        }
    }

    // Pick closest nodes that returned write tokens and send signed BEP 44 `put`.
    let mut candidates: Vec<(SocketAddr, [u8; 20], Vec<u8>)> = token_nodes
        .into_iter()
        .map(|(addr, (nid, tok))| (addr, nid, tok))
        .collect();
    candidates.sort_by_key(|(_, nid, _)| xor_dist(nid, target));
    candidates.truncate(MAX_CLOSEST_NODES);

    if candidates.is_empty() {
        eprintln!("dht: announce round got 0 token nodes");
        return;
    }

    let seq = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(1);
    let value = build_endpoint_value(host, port);
    let signable = bep44_signable(seq, &value);
    let (_, sig) = ed25519::sign(seed, &signable);

    let mut sent_puts = 0usize;
    for (idx, (addr, _, tok)) in candidates.iter().enumerate() {
        let tx = format!("p{idx:02x}");
        let msg = build_put_msg(tx.as_bytes(), node_id, pubkey, seq, &sig, tok, &value);
        if sock.send_to(&msg, addr).is_ok() {
            sent_puts += 1;
        }
    }

    let ack_deadline = Instant::now() + Duration::from_secs(2);
    let mut acks = 0usize;
    while Instant::now() < ack_deadline {
        if let Ok((len, _)) = sock.recv_from(&mut buf) {
            if let Some(val) = bencode::decode(&buf[..len]) {
                if val.get(b"y").and_then(|v| v.as_bytes()) == Some(b"r") {
                    acks += 1;
                }
            }
        }
    }

    println!("dht: BEP 44 put seq={seq} sent={sent_puts} acks={acks}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bep44_signable_format() {
        let val = build_endpoint_value("198.51.100.10", 27800);
        let sig_buf = bep44_signable(100, &val);
        assert_eq!(
            sig_buf,
            b"3:seqi100e1:v37:{\"host\":\"198.51.100.10\",\"port\":27800}"
        );
    }
}
