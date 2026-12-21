use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use coop_forwarder::config::ServerConfig;
use coop_forwarder::protocol::{
    decode, encode, ErrorCode, LeaveReason, Message, WireAddr, FLAG_IS_PUBLIC, MAGIC,
    MAX_PACKET_SIZE, MSG_RELAY_DATA, PROTOCOL_VERSION,
};
use coop_forwarder::server::ForwarderServer;

struct TestServer {
    addr: SocketAddr,
    running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl TestServer {
    fn start(mut cfg: ServerConfig) -> Self {
        cfg.bind_addr = "127.0.0.1:0".parse().unwrap();
        cfg.allow_ipv4_fallback = false;
        let mut srv = ForwarderServer::bind(&cfg).expect("bind test server");
        let addr = srv.local_addr().unwrap();
        let running = srv.running_flag();
        let handle = thread::spawn(move || srv.run());
        Self {
            addr,
            running,
            handle: Some(handle),
        }
    }

    fn start_dual_stack(mut cfg: ServerConfig) -> Option<Self> {
        cfg.bind_addr = "[::]:0".parse().unwrap();
        cfg.allow_ipv4_fallback = false;
        let mut srv = ForwarderServer::bind(&cfg).ok()?;
        let port = srv.local_addr().ok()?.port();
        let addr = SocketAddr::new(Ipv6Addr::LOCALHOST.into(), port);
        let running = srv.running_flag();
        let handle = thread::spawn(move || srv.run());
        Some(Self {
            addr,
            running,
            handle: Some(handle),
        })
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn new_udp(addr: &str) -> UdpSocket {
    let s = UdpSocket::bind(addr).expect("bind udp client");
    s.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    s
}

fn send_msg(sock: &UdpSocket, dst: SocketAddr, msg: &Message) {
    sock.send_to(&encode(msg), dst).unwrap();
}

fn recv_msg(sock: &UdpSocket) -> Message {
    let mut buf = [0u8; MAX_PACKET_SIZE];
    let (len, _) = sock.recv_from(&mut buf).expect("recv_msg timed out");
    decode(&buf[..len]).expect("decode failed")
}

fn try_recv_msg(sock: &UdpSocket, timeout: Duration) -> Option<Message> {
    sock.set_read_timeout(Some(timeout)).unwrap();
    let mut buf = [0u8; MAX_PACKET_SIZE];
    match sock.recv_from(&mut buf) {
        Ok((len, _)) => decode(&buf[..len]).ok(),
        Err(_) => None,
    }
}

#[test]
fn room_lifecycle_and_endpoint_discovery() {
    let srv = TestServer::start(ServerConfig::default());
    let host = new_udp("127.0.0.1:0");
    let client = new_udp("127.0.0.1:0");

    send_msg(
        &host,
        srv.addr,
        &Message::CreateRoom {
            req_id: 1,
            game_id: "prey-coop".into(),
            max_players: 4,
            flags: FLAG_IS_PUBLIC,
            room_name: "Prey Lobby #1".into(),
            description: "mode=coop?diff=normal".into(),
            local_addr: WireAddr::from(host.local_addr().unwrap()),
        },
    );

    let (code, host_token) = match recv_msg(&host) {
        Message::RoomCreated {
            req_id: 1,
            room_code,
            session_token,
            peer_id: 0,
            public_addr,
        } => {
            assert_eq!(public_addr, WireAddr::from(host.local_addr().unwrap()));
            (room_code, session_token)
        }
        other => panic!("unexpected: {other:?}"),
    };

    send_msg(
        &client,
        srv.addr,
        &Message::JoinRoom {
            req_id: 2,
            game_id: "prey-coop".into(),
            room_code: code,
            local_addr: WireAddr::from(client.local_addr().unwrap()),
        },
    );

    let (client_peer_id, client_punch) = match recv_msg(&client) {
        Message::RoomJoined {
            req_id: 2,
            room_code,
            peer_id,
            host_peer_id: 0,
            host_public_addr,
            punch_token,
            ..
        } => {
            assert_eq!(room_code, code);
            assert_eq!(host_public_addr, WireAddr::from(host.local_addr().unwrap()));
            (peer_id, punch_token)
        }
        other => panic!("unexpected: {other:?}"),
    };

    match recv_msg(&host) {
        Message::PeerJoined {
            peer_id,
            peer_public_addr,
            punch_token,
            ..
        } => {
            assert_eq!(peer_id, client_peer_id);
            assert_eq!(
                peer_public_addr,
                WireAddr::from(client.local_addr().unwrap())
            );
            assert_eq!(punch_token, client_punch);
        }
        other => panic!("unexpected: {other:?}"),
    }

    // Host closes room -> client notified with HostClosed.
    send_msg(
        &host,
        srv.addr,
        &Message::LeaveRoom {
            session_token: host_token,
        },
    );

    match recv_msg(&client) {
        Message::PeerLeft {
            peer_id: 0,
            reason: LeaveReason::HostClosed,
        } => {}
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn multi_game_isolation_and_ascii_whitelist() {
    let srv = TestServer::start(ServerConfig::default());
    let host_prey = new_udp("127.0.0.1:0");
    let host_rayman = new_udp("127.0.0.1:0");
    let browser = new_udp("127.0.0.1:0");

    // Create public prey-coop room.
    send_msg(
        &host_prey,
        srv.addr,
        &Message::CreateRoom {
            req_id: 10,
            game_id: "prey-coop".into(),
            max_players: 4,
            flags: FLAG_IS_PUBLIC,
            room_name: "Prey Room".into(),
            description: "Desc 1".into(),
            local_addr: WireAddr::None,
        },
    );
    let prey_code = match recv_msg(&host_prey) {
        Message::RoomCreated { room_code, .. } => room_code,
        other => panic!("unexpected: {other:?}"),
    };

    // Create public rayman-coop room.
    send_msg(
        &host_rayman,
        srv.addr,
        &Message::CreateRoom {
            req_id: 11,
            game_id: "rayman-coop".into(),
            max_players: 2,
            flags: FLAG_IS_PUBLIC,
            room_name: "Rayman Room".into(),
            description: "Desc 2".into(),
            local_addr: WireAddr::None,
        },
    );
    let _ = recv_msg(&host_rayman);

    // Listing prey-coop must only return prey-coop rooms.
    send_msg(
        &browser,
        srv.addr,
        &Message::ListRooms {
            req_id: 12,
            game_id: "prey-coop".into(),
            page: 0,
        },
    );
    match recv_msg(&browser) {
        Message::RoomList {
            req_id: 12,
            total_rooms: 1,
            entries,
            ..
        } => {
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].room_name, "Prey Room");
        }
        other => panic!("unexpected: {other:?}"),
    }

    // Joining prey room using wrong game_id must fail with RoomNotFound.
    send_msg(
        &browser,
        srv.addr,
        &Message::JoinRoom {
            req_id: 13,
            game_id: "cat-in-the-hat".into(),
            room_code: prey_code,
            local_addr: WireAddr::None,
        },
    );
    assert_eq!(
        recv_msg(&browser),
        Message::Error {
            req_id: 13,
            code: ErrorCode::RoomNotFound
        }
    );

    // Invalid ASCII characters in room_name must fail with InvalidChars.
    send_msg(
        &browser,
        srv.addr,
        &Message::CreateRoom {
            req_id: 14,
            game_id: "prey-coop".into(),
            max_players: 4,
            flags: FLAG_IS_PUBLIC,
            room_name: "Bad!Name".into(),
            description: "ok".into(),
            local_addr: WireAddr::None,
        },
    );
    assert_eq!(
        recv_msg(&browser),
        Message::Error {
            req_id: 14,
            code: ErrorCode::InvalidChars
        }
    );
}

#[test]
fn relay_security_star_topology_and_oversize_drop() {
    let srv = TestServer::start(ServerConfig::default());
    let host = new_udp("127.0.0.1:0");
    let c1 = new_udp("127.0.0.1:0");
    let c2 = new_udp("127.0.0.1:0");

    send_msg(
        &host,
        srv.addr,
        &Message::CreateRoom {
            req_id: 1,
            game_id: "prey-coop".into(),
            max_players: 4,
            flags: 0,
            room_name: "Private".into(),
            description: "".into(),
            local_addr: WireAddr::None,
        },
    );
    let (code, host_token) = match recv_msg(&host) {
        Message::RoomCreated {
            room_code,
            session_token,
            ..
        } => (room_code, session_token),
        other => panic!("unexpected: {other:?}"),
    };

    send_msg(
        &c1,
        srv.addr,
        &Message::JoinRoom {
            req_id: 2,
            game_id: "prey-coop".into(),
            room_code: code,
            local_addr: WireAddr::None,
        },
    );
    let (c1_id, c1_token) = match recv_msg(&c1) {
        Message::RoomJoined {
            peer_id,
            session_token,
            ..
        } => (peer_id, session_token),
        other => panic!("unexpected: {other:?}"),
    };
    let _ = recv_msg(&host); // PEER_JOINED c1

    send_msg(
        &c2,
        srv.addr,
        &Message::JoinRoom {
            req_id: 3,
            game_id: "prey-coop".into(),
            room_code: code,
            local_addr: WireAddr::None,
        },
    );
    let (c2_id, _c2_token) = match recv_msg(&c2) {
        Message::RoomJoined {
            peer_id,
            session_token,
            ..
        } => (peer_id, session_token),
        other => panic!("unexpected: {other:?}"),
    };
    let _ = recv_msg(&host); // PEER_JOINED c2

    // 1. Valid client -> host relay succeeds, token rewritten to host's token.
    send_msg(
        &c1,
        srv.addr,
        &Message::RelayData {
            session_token: c1_token,
            peer_id: 0,
            payload: b"hello-host".to_vec(),
        },
    );
    match recv_msg(&host) {
        Message::RelayData {
            session_token,
            peer_id,
            payload,
        } => {
            assert_eq!(session_token, host_token);
            assert_eq!(peer_id, c1_id);
            assert_eq!(payload, b"hello-host");
        }
        other => panic!("unexpected: {other:?}"),
    }

    // 2. Client -> client relay MUST be blocked (star topology).
    send_msg(
        &c1,
        srv.addr,
        &Message::RelayData {
            session_token: c1_token,
            peer_id: c2_id,
            payload: b"blocked".to_vec(),
        },
    );
    assert!(try_recv_msg(&c2, Duration::from_millis(120)).is_none());

    // 3. Invalid session token MUST be dropped.
    send_msg(
        &c1,
        srv.addr,
        &Message::RelayData {
            session_token: [0xAB; 16],
            peer_id: 0,
            payload: b"spoofed".to_vec(),
        },
    );
    assert!(try_recv_msg(&host, Duration::from_millis(120)).is_none());

    // 4. Oversized packet (> 1400 bytes) MUST be dropped.
    let mut big = vec![0u8; MAX_PACKET_SIZE + 50];
    big[0..4].copy_from_slice(&MAGIC);
    big[4] = PROTOCOL_VERSION;
    big[5] = MSG_RELAY_DATA;
    big[6..22].copy_from_slice(&c1_token);
    c1.send_to(&big, srv.addr).unwrap();
    assert!(try_recv_msg(&host, Duration::from_millis(120)).is_none());
}

#[test]
fn rate_limiting_and_idle_timeout() {
    let mut cfg = ServerConfig::default();
    cfg.max_control_pps = 2.0;
    cfg.control_burst = 3.0;
    cfg.idle_timeout = Duration::from_millis(300);

    let srv = TestServer::start(cfg);
    let sock = new_udp("127.0.0.1:0");

    let mut saw_rate_limited = false;
    for i in 0..10u32 {
        send_msg(
            &sock,
            srv.addr,
            &Message::ListRooms {
                req_id: i,
                game_id: "prey-coop".into(),
                page: 0,
            },
        );
        if let Some(Message::Error {
            code: ErrorCode::RateLimited,
            ..
        }) = try_recv_msg(&sock, Duration::from_millis(100))
        {
            saw_rate_limited = true;
            break;
        }
    }
    assert!(saw_rate_limited, "expected RateLimited under control flood");

    // Idle timeout test with fresh IP/port and separate server.
    let mut cfg2 = ServerConfig::default();
    cfg2.idle_timeout = Duration::from_millis(250);
    let srv2 = TestServer::start(cfg2);
    let host = new_udp("127.0.0.1:0");
    let client = new_udp("127.0.0.1:0");

    send_msg(
        &host,
        srv2.addr,
        &Message::CreateRoom {
            req_id: 1,
            game_id: "prey-coop".into(),
            max_players: 4,
            flags: 0,
            room_name: "TimeoutTest".into(),
            description: "".into(),
            local_addr: WireAddr::None,
        },
    );
    let code = match recv_msg(&host) {
        Message::RoomCreated { room_code, .. } => room_code,
        other => panic!("unexpected: {other:?}"),
    };
    send_msg(
        &client,
        srv2.addr,
        &Message::JoinRoom {
            req_id: 2,
            game_id: "prey-coop".into(),
            room_code: code,
            local_addr: WireAddr::None,
        },
    );
    let _ = recv_msg(&client);
    let _ = recv_msg(&host); // PEER_JOINED

    // Wait for idle timeout sweep (sweep runs every 1s).
    let start = Instant::now();
    let mut closed = false;
    while start.elapsed() < Duration::from_secs(3) {
        if let Some(Message::PeerLeft {
            peer_id: 0,
            reason: LeaveReason::HostClosed,
        }) = try_recv_msg(&client, Duration::from_millis(200))
        {
            closed = true;
            break;
        }
    }
    assert!(closed, "expected client to receive HostClosed after idle timeout");
}

#[test]
fn dual_stack_ipv4_ipv6_relay_if_available() {
    let Some(srv) = TestServer::start_dual_stack(ServerConfig::default()) else {
        eprintln!("skipping dual-stack test: IPv6 loopback unavailable");
        return;
    };
    let port = srv.addr.port();
    let v4_srv = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port);
    let v6_srv = SocketAddr::new(Ipv6Addr::LOCALHOST.into(), port);

    let host_v4 = new_udp("127.0.0.1:0");
    let client_v6 = match UdpSocket::bind("[::1]:0") {
        Ok(s) => {
            s.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
            s
        }
        Err(_) => {
            eprintln!("skipping dual-stack test: cannot bind [::1]:0");
            return;
        }
    };

    send_msg(
        &host_v4,
        v4_srv,
        &Message::CreateRoom {
            req_id: 1,
            game_id: "prey-coop".into(),
            max_players: 4,
            flags: 0,
            room_name: "DualStack".into(),
            description: "".into(),
            local_addr: WireAddr::None,
        },
    );
    let (code, host_token) = match try_recv_msg(&host_v4, Duration::from_millis(500)) {
        Some(Message::RoomCreated {
            room_code,
            session_token,
            ..
        }) => (room_code, session_token),
        other => {
            eprintln!("skipping dual-stack test: v4-to-v6 socket reply failed ({other:?})");
            return;
        }
    };

    send_msg(
        &client_v6,
        v6_srv,
        &Message::JoinRoom {
            req_id: 2,
            game_id: "prey-coop".into(),
            room_code: code,
            local_addr: WireAddr::None,
        },
    );
    let (client_id, client_token) = match recv_msg(&client_v6) {
        Message::RoomJoined {
            peer_id,
            session_token,
            host_public_addr,
            ..
        } => {
            assert!(matches!(host_public_addr, WireAddr::V4(_, _)));
            (peer_id, session_token)
        }
        other => panic!("unexpected: {other:?}"),
    };
    match recv_msg(&host_v4) {
        Message::PeerJoined {
            peer_public_addr, ..
        } => {
            assert!(matches!(peer_public_addr, WireAddr::V6(_, _)));
        }
        other => panic!("unexpected: {other:?}"),
    }

    // Relay from IPv6 client to IPv4 host.
    send_msg(
        &client_v6,
        v6_srv,
        &Message::RelayData {
            session_token: client_token,
            peer_id: 0,
            payload: b"v6-to-v4".to_vec(),
        },
    );
    match recv_msg(&host_v4) {
        Message::RelayData {
            session_token,
            peer_id,
            payload,
        } => {
            assert_eq!(session_token, host_token);
            assert_eq!(peer_id, client_id);
            assert_eq!(payload, b"v6-to-v4");
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn reliable_control_idempotency_and_peer_joined_ack() {
    let srv = TestServer::start(ServerConfig::default());
    let host = new_udp("127.0.0.1:0");
    let client = new_udp("127.0.0.1:0");

    // 1. Retried CREATE_ROOM with same req_id returns identical room_code and token (no duplicate room).
    let create = Message::CreateRoom {
        req_id: 77,
        game_id: "prey-coop".into(),
        max_players: 4,
        flags: FLAG_IS_PUBLIC,
        room_name: "IdempotentRoom".into(),
        description: "retry=test".into(),
        local_addr: WireAddr::None,
    };
    send_msg(&host, srv.addr, &create);
    let (code1, tok1) = match recv_msg(&host) {
        Message::RoomCreated {
            req_id: 77,
            room_code,
            session_token,
            ..
        } => (room_code, session_token),
        other => panic!("unexpected: {other:?}"),
    };
    send_msg(&host, srv.addr, &create);
    let (code2, tok2) = match recv_msg(&host) {
        Message::RoomCreated {
            req_id: 77,
            room_code,
            session_token,
            ..
        } => (room_code, session_token),
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(code1, code2);
    assert_eq!(tok1, tok2);

    // 2. Join triggers PEER_JOINED; ignoring the first causes retransmission; ACK stops further retries.
    send_msg(
        &client,
        srv.addr,
        &Message::JoinRoom {
            req_id: 88,
            game_id: "prey-coop".into(),
            room_code: code1,
            local_addr: WireAddr::None,
        },
    );
    let _ = recv_msg(&client); // ROOM_JOINED
    let first_peer_id = match recv_msg(&host) {
        Message::PeerJoined { peer_id, .. } => peer_id,
        other => panic!("unexpected: {other:?}"),
    };
    // Intentionally do NOT ack yet; wait for retransmit (~350ms).
    let retransmitted_peer_id = match try_recv_msg(&host, Duration::from_millis(600)) {
        Some(Message::PeerJoined { peer_id, .. }) => peer_id,
        other => panic!("expected retransmitted PEER_JOINED, got {other:?}"),
    };
    assert_eq!(retransmitted_peer_id, first_peer_id);

    // Now send PEER_JOINED_ACK -> server must stop retransmitting.
    send_msg(
        &host,
        srv.addr,
        &Message::PeerJoinedAck {
            session_token: tok1,
            peer_id: first_peer_id,
        },
    );
    assert!(try_recv_msg(&host, Duration::from_millis(550)).is_none());
}

#[test]
fn global_relay_monthly_cap_enforced() {
    let mut cfg = ServerConfig::default();
    cfg.max_monthly_relay_bytes = 64;
    let srv = TestServer::start(cfg);
    let host = new_udp("127.0.0.1:0");
    let client = new_udp("127.0.0.1:0");

    send_msg(
        &host,
        srv.addr,
        &Message::CreateRoom {
            req_id: 1,
            game_id: "prey-coop".into(),
            max_players: 4,
            flags: 0,
            room_name: "CapTest".into(),
            description: "".into(),
            local_addr: WireAddr::None,
        },
    );
    let (code, host_token) = match recv_msg(&host) {
        Message::RoomCreated {
            room_code,
            session_token,
            ..
        } => (room_code, session_token),
        other => panic!("unexpected: {other:?}"),
    };

    send_msg(
        &client,
        srv.addr,
        &Message::JoinRoom {
            req_id: 2,
            game_id: "prey-coop".into(),
            room_code: code,
            local_addr: WireAddr::None,
        },
    );
    let (client_id, client_token) = match recv_msg(&client) {
        Message::RoomJoined {
            peer_id,
            session_token,
            ..
        } => (peer_id, session_token),
        other => panic!("unexpected: {other:?}"),
    };
    let _ = recv_msg(&host); // PEER_JOINED
    send_msg(
        &host,
        srv.addr,
        &Message::PeerJoinedAck {
            session_token: host_token,
            peer_id: client_id,
        },
    );

    // First relay packet fits within 64-byte cap (24B header + 20B payload = 44B).
    let p1 = vec![0x11; 20];
    send_msg(
        &client,
        srv.addr,
        &Message::RelayData {
            session_token: client_token,
            peer_id: 0,
            payload: p1.clone(),
        },
    );
    match recv_msg(&host) {
        Message::RelayData { payload, .. } => assert_eq!(payload, p1),
        other => panic!("expected first relay packet, got {other:?}"),
    }

    // Second relay packet exceeds 64-byte cap (44 + 44 = 88 > 64) -> MUST be dropped.
    send_msg(
        &client,
        srv.addr,
        &Message::RelayData {
            session_token: client_token,
            peer_id: 0,
            payload: p1,
        },
    );
    assert!(try_recv_msg(&host, Duration::from_millis(150)).is_none());

    // Signaling (KEEPALIVE) must still work even after relay cap is reached.
    send_msg(
        &client,
        srv.addr,
        &Message::Keepalive {
            session_token: client_token,
        },
    );
    assert_eq!(
        recv_msg(&client),
        Message::KeepaliveAck { peer_id: client_id }
    );
}

#[test]
fn update_room_partial_fields_and_host_only_auth() {
    let srv = TestServer::start(ServerConfig::default());
    let host = new_udp("127.0.0.1:0");
    let client = new_udp("127.0.0.1:0");
    let browser = new_udp("127.0.0.1:0");

    send_msg(
        &host,
        srv.addr,
        &Message::CreateRoom {
            req_id: 1,
            game_id: "prey-coop".into(),
            max_players: 4,
            flags: FLAG_IS_PUBLIC,
            room_name: "My Server".into(),
            description: "Main Menu".into(),
            local_addr: WireAddr::None,
        },
    );
    let (code, host_token) = match recv_msg(&host) {
        Message::RoomCreated {
            room_code,
            session_token,
            ..
        } => (room_code, session_token),
        other => panic!("unexpected: {other:?}"),
    };

    send_msg(
        &client,
        srv.addr,
        &Message::JoinRoom {
            req_id: 2,
            game_id: "prey-coop".into(),
            room_code: code,
            local_addr: WireAddr::None,
        },
    );
    let (client_id, client_token) = match recv_msg(&client) {
        Message::RoomJoined {
            peer_id,
            session_token,
            ..
        } => (peer_id, session_token),
        other => panic!("unexpected: {other:?}"),
    };
    let _ = recv_msg(&host);
    send_msg(
        &host,
        srv.addr,
        &Message::PeerJoinedAck {
            session_token: host_token,
            peer_id: client_id,
        },
    );

    // 1. Non-host cannot update room.
    send_msg(
        &client,
        srv.addr,
        &Message::UpdateRoom {
            req_id: 10,
            session_token: client_token,
            max_players: None,
            flags: None,
            room_name: None,
            description: Some("Hacked".into()),
        },
    );
    assert_eq!(
        recv_msg(&client),
        Message::Error {
            req_id: 10,
            code: ErrorCode::Unauthorized
        }
    );

    // 2. Host updates only description -> room_name, max_players, is_public unchanged.
    send_msg(
        &host,
        srv.addr,
        &Message::UpdateRoom {
            req_id: 11,
            session_token: host_token,
            max_players: None,
            flags: None,
            room_name: None,
            description: Some("In-Game - Psychotronics".into()),
        },
    );
    assert_eq!(recv_msg(&host), Message::RoomUpdated { req_id: 11 });

    // 3. Invalid ASCII fails without mutating description.
    send_msg(
        &host,
        srv.addr,
        &Message::UpdateRoom {
            req_id: 12,
            session_token: host_token,
            max_players: None,
            flags: None,
            room_name: None,
            description: Some("Bad!Status".into()),
        },
    );
    assert_eq!(
        recv_msg(&host),
        Message::Error {
            req_id: 12,
            code: ErrorCode::InvalidChars
        }
    );

    send_msg(
        &browser,
        srv.addr,
        &Message::ListRooms {
            req_id: 13,
            game_id: "prey-coop".into(),
            page: 0,
        },
    );
    match recv_msg(&browser) {
        Message::RoomList {
            total_rooms: 1,
            entries,
            ..
        } => {
            assert_eq!(entries[0].room_name, "My Server");
            assert_eq!(entries[0].max_players, 4);
            assert_eq!(entries[0].description, "In-Game - Psychotronics");
        }
        other => panic!("unexpected: {other:?}"),
    }

    // 4. Host updates max_players, room_name, and sets private (flags=0).
    send_msg(
        &host,
        srv.addr,
        &Message::UpdateRoom {
            req_id: 14,
            session_token: host_token,
            max_players: Some(8),
            flags: Some(0),
            room_name: Some("Renamed Lobby".into()),
            description: None,
        },
    );
    assert_eq!(recv_msg(&host), Message::RoomUpdated { req_id: 14 });

    send_msg(
        &browser,
        srv.addr,
        &Message::ListRooms {
            req_id: 15,
            game_id: "prey-coop".into(),
            page: 0,
        },
    );
    match recv_msg(&browser) {
        Message::RoomList {
            total_rooms: 0,
            entries,
            ..
        } => assert!(entries.is_empty()),
        other => panic!("unexpected: {other:?}"),
    }
}
