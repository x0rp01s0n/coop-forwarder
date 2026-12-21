use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config::ServerConfig;
use crate::protocol::{
    canonicalize_socket_addr, decode, encode, encode_relay_into, has_valid_header, is_relay_packet,
    parse_relay_borrowed, DecodeError, ErrorCode, Message, WireAddr, MAX_PACKET_SIZE,
    SESSION_TOKEN_LEN,
};
use crate::ratelimit::{RateLimiter, TokenBucket};
use crate::room::RoomManager;

const REPLY_CACHE_TTL: Duration = Duration::from_secs(10);
const REPLY_CACHE_MAX_ENTRIES: usize = 4096;
const PEER_JOINED_RETRY_INTERVAL: Duration = Duration::from_millis(350);
const PEER_JOINED_MAX_RETRIES: u8 = 4;
const MONTHLY_WINDOW: Duration = Duration::from_secs(30 * 24 * 3600);
const ERROR_LOG_INTERVAL: Duration = Duration::from_secs(30);

struct PendingPeerJoined {
    host_token: [u8; SESSION_TOKEN_LEN],
    host_addr: SocketAddr,
    peer_id: u16,
    encoded_packet: Vec<u8>,
    next_retry: Instant,
    retries_left: u8,
}

pub struct ForwarderServer {
    socket: UdpSocket,
    is_ipv6_socket: bool,
    rooms: RoomManager,
    ratelimit: RateLimiter,
    global_relay_bucket: TokenBucket,
    monthly_relay_bytes: u64,
    max_monthly_relay_bytes: u64,
    monthly_window_start: Instant,
    last_err_log: Option<Instant>,
    recent_replies: HashMap<(SocketAddr, u32), (Vec<u8>, Instant)>,
    pending_peer_joined: Vec<PendingPeerJoined>,
    recv_buf: [u8; MAX_PACKET_SIZE + 64],
    send_buf: [u8; MAX_PACKET_SIZE],
    last_sweep: Instant,
    last_rl_cleanup: Instant,
    running: Arc<AtomicBool>,
}

impl ForwarderServer {
    pub fn bind(cfg: &ServerConfig) -> io::Result<Self> {
        let socket = match UdpSocket::bind(cfg.bind_addr) {
            Ok(sock) => sock,
            Err(err) if cfg.allow_ipv4_fallback && cfg.bind_addr.is_ipv6() => {
                let fallback = SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), cfg.bind_addr.port());
                eprintln!(
                    "warn: failed to bind {} ({err}), falling back to {fallback}",
                    cfg.bind_addr
                );
                UdpSocket::bind(fallback)?
            }
            Err(err) => return Err(err),
        };

        socket.set_read_timeout(Some(Duration::from_millis(50)))?;
        let local_addr = socket.local_addr()?;
        let is_ipv6_socket = local_addr.is_ipv6();
        let now = Instant::now();

        Ok(Self {
            socket,
            is_ipv6_socket,
            rooms: RoomManager::new(
                cfg.max_rooms,
                cfg.max_rooms_per_ip,
                cfg.idle_timeout,
                cfg.max_relay_bps,
                cfg.relay_byte_burst,
                cfg.max_relay_pps,
                cfg.relay_pkt_burst,
            ),
            ratelimit: RateLimiter::new(
                cfg.max_control_pps,
                cfg.control_burst,
                cfg.max_list_pps,
                cfg.list_burst,
            ),
            global_relay_bucket: TokenBucket::new(
                cfg.max_global_relay_bps,
                cfg.global_relay_byte_burst,
                now,
            ),
            monthly_relay_bytes: 0,
            max_monthly_relay_bytes: cfg.max_monthly_relay_bytes,
            monthly_window_start: now,
            last_err_log: None,
            recent_replies: HashMap::new(),
            pending_peer_joined: Vec::new(),
            recv_buf: [0u8; MAX_PACKET_SIZE + 64],
            send_buf: [0u8; MAX_PACKET_SIZE],
            last_sweep: now,
            last_rl_cleanup: now,
            running: Arc::new(AtomicBool::new(true)),
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    pub fn running_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.running)
    }

    pub fn room_count(&self) -> usize {
        self.rooms.room_count()
    }

    pub fn run(&mut self) {
        while self.running.load(Ordering::Relaxed) {
            self.poll_once();
        }
    }

    pub fn poll_once(&mut self) {
        let now = Instant::now();
        match self.socket.recv_from(&mut self.recv_buf) {
            Ok((len, raw_src)) => {
                let src = canonicalize_socket_addr(raw_src);
                self.handle_datagram(len, src, now);
            }
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
                ) => {}
            Err(err) => {
                let should_log = self
                    .last_err_log
                    .map(|t| now.saturating_duration_since(t) >= ERROR_LOG_INTERVAL)
                    .unwrap_or(true);
                if should_log {
                    self.last_err_log = Some(now);
                    eprintln!("warn: recv_from error: {err}");
                }
            }
        }

        self.maintenance(now);
    }

    fn maintenance(&mut self, now: Instant) {
        // Retransmit unacknowledged PEER_JOINED notifications to hosts.
        let mut i = 0;
        while i < self.pending_peer_joined.len() {
            if now >= self.pending_peer_joined[i].next_retry {
                let host_addr = self.pending_peer_joined[i].host_addr;
                let mapped = self.map_dest(host_addr);
                let entry = &mut self.pending_peer_joined[i];
                let _ = self.socket.send_to(&entry.encoded_packet, mapped);
                if entry.retries_left == 0 {
                    self.pending_peer_joined.swap_remove(i);
                    continue;
                }
                entry.retries_left -= 1;
                entry.next_retry = now + PEER_JOINED_RETRY_INTERVAL;
            }
            i += 1;
        }

        if now.saturating_duration_since(self.last_sweep) >= Duration::from_secs(1) {
            self.last_sweep = now;
            if now.saturating_duration_since(self.monthly_window_start) >= MONTHLY_WINDOW {
                self.monthly_relay_bytes = 0;
                self.monthly_window_start = now;
            }
            self.recent_replies
                .retain(|_, (_, ts)| now.saturating_duration_since(*ts) <= REPLY_CACHE_TTL);
            let notes = self.rooms.sweep_timeouts(now);
            for note in notes {
                self.send_msg(
                    note.dest_addr,
                    &Message::PeerLeft {
                        peer_id: note.peer_id,
                        reason: note.reason,
                    },
                );
            }
        }
        if now.saturating_duration_since(self.last_rl_cleanup) >= Duration::from_secs(30) {
            self.last_rl_cleanup = now;
            self.ratelimit.cleanup(now, Duration::from_secs(60));
        }
    }

    fn handle_datagram(&mut self, len: usize, src: SocketAddr, now: Instant) {
        // Hard anti-amplification & fragmentation guard.
        if len > MAX_PACKET_SIZE || !has_valid_header(&self.recv_buf[..len]) {
            return;
        }

        // Fast zero-allocation path for RELAY_DATA.
        if is_relay_packet(&self.recv_buf[..len]) {
            // Hard global monthly byte cap + global relay bandwidth spike guard.
            // Signaling and DirectP2P continue unaffected when relay is throttled.
            if self.monthly_relay_bytes.saturating_add(len as u64) > self.max_monthly_relay_bytes
                || !self.global_relay_bucket.allow(len as f64, now)
            {
                return;
            }
            let Ok((token, target_peer_id, payload)) = parse_relay_borrowed(&self.recv_buf[..len])
            else {
                return;
            };
            if let Some(target) = self
                .rooms
                .resolve_relay(&token, target_peer_id, src, len, now)
            {
                if let Ok(out_len) = encode_relay_into(
                    &mut self.send_buf,
                    &target.dest_session_token,
                    target.sender_peer_id,
                    payload,
                ) {
                    self.send_raw(target.dest_addr, out_len);
                    self.monthly_relay_bytes = self.monthly_relay_bytes.saturating_add(out_len as u64);
                }
            }
            return;
        }

        // Control packet rate limiting per IP.
        if !self.ratelimit.allow_control(src.ip(), now) {
            if let Ok(req_id) = peek_req_id(&self.recv_buf[..len]) {
                self.send_error(src, req_id, ErrorCode::RateLimited);
            }
            return;
        }

        let msg = match decode(&self.recv_buf[..len]) {
            Ok(m) => m,
            Err(DecodeError::InvalidChars { req_id }) => {
                self.send_error(src, req_id, ErrorCode::InvalidChars);
                return;
            }
            Err(_) => {
                if let Ok(req_id) = peek_req_id(&self.recv_buf[..len]) {
                    self.send_error(src, req_id, ErrorCode::InvalidPacket);
                }
                return;
            }
        };

        match msg {
            Message::CreateRoom {
                req_id,
                game_id,
                max_players,
                flags,
                room_name,
                description,
                local_addr,
            } => {
                if let Some((cached, _)) = self.recent_replies.get(&(src, req_id)) {
                    let mapped = self.map_dest(src);
                    let _ = self.socket.send_to(cached, mapped);
                    return;
                }
                match self.rooms.create_room(
                    game_id,
                    max_players,
                    flags,
                    room_name,
                    description,
                    src,
                    local_addr,
                    now,
                ) {
                    Ok(created) => {
                        let reply = encode(&Message::RoomCreated {
                            req_id,
                            room_code: created.room_code,
                            session_token: created.session_token,
                            peer_id: created.peer_id,
                            public_addr: WireAddr::from(src),
                        });
                        let mapped = self.map_dest(src);
                        let _ = self.socket.send_to(&reply, mapped);
                        self.cache_reply(src, req_id, reply, now);
                    }
                    Err(code) => self.send_error(src, req_id, code),
                }
            }

            Message::JoinRoom {
                req_id,
                game_id,
                room_code,
                local_addr,
            } => {
                if let Some((cached, _)) = self.recent_replies.get(&(src, req_id)) {
                    let mapped = self.map_dest(src);
                    let _ = self.socket.send_to(cached, mapped);
                    return;
                }
                match self
                    .rooms
                    .join_room(&game_id, room_code, src, local_addr, now)
                {
                    Ok(joined) => {
                        // Notify the joining client with host endpoints (and cache for idempotent retries).
                        let reply = encode(&Message::RoomJoined {
                            req_id,
                            room_code: joined.room_code,
                            session_token: joined.session_token,
                            peer_id: joined.peer_id,
                            host_peer_id: crate::room::HOST_PEER_ID,
                            host_public_addr: WireAddr::from(joined.host_public_addr),
                            host_local_addr: joined.host_local_addr,
                            punch_token: joined.punch_token,
                            public_addr: WireAddr::from(src),
                        });
                        let mapped = self.map_dest(src);
                        let _ = self.socket.send_to(&reply, mapped);
                        self.cache_reply(src, req_id, reply, now);

                        // Notify the host with client endpoints and retransmit until PEER_JOINED_ACK.
                        let host_pkt = encode(&Message::PeerJoined {
                            peer_id: joined.peer_id,
                            peer_public_addr: WireAddr::from(src),
                            peer_local_addr: local_addr,
                            punch_token: joined.punch_token,
                        });
                        let host_mapped = self.map_dest(joined.host_public_addr);
                        let _ = self.socket.send_to(&host_pkt, host_mapped);
                        if self.pending_peer_joined.len() < 4096 {
                            self.pending_peer_joined.push(PendingPeerJoined {
                                host_token: joined.host_session_token,
                                host_addr: joined.host_public_addr,
                                peer_id: joined.peer_id,
                                encoded_packet: host_pkt,
                                next_retry: now + PEER_JOINED_RETRY_INTERVAL,
                                retries_left: PEER_JOINED_MAX_RETRIES,
                            });
                        }
                    }
                    Err(code) => self.send_error(src, req_id, code),
                }
            }

            Message::ListRooms {
                req_id,
                game_id,
                page,
            } => {
                if !self.ratelimit.allow_list_rooms(src.ip(), now) {
                    self.send_error(src, req_id, ErrorCode::RateLimited);
                    return;
                }
                let (total_rooms, entries) = self.rooms.list_rooms(&game_id, page);
                self.send_msg(
                    src,
                    &Message::RoomList {
                        req_id,
                        total_rooms,
                        page,
                        entries,
                    },
                );
            }

            Message::LeaveRoom { session_token } => {
                let notes = self.rooms.leave_room(&session_token);
                for note in notes {
                    self.send_msg(
                        note.dest_addr,
                        &Message::PeerLeft {
                            peer_id: note.peer_id,
                            reason: note.reason,
                        },
                    );
                }
            }

            Message::Keepalive { session_token } => {
                if let Some(peer_id) = self.rooms.keepalive(&session_token, src, now) {
                    self.send_msg(src, &Message::KeepaliveAck { peer_id });
                }
            }

            Message::PeerJoinedAck {
                session_token,
                peer_id,
            } => {
                self.pending_peer_joined
                    .retain(|e| !(e.host_token == session_token && e.peer_id == peer_id));
            }

            Message::UpdateRoom {
                req_id,
                session_token,
                max_players,
                flags,
                room_name,
                description,
            } => {
                if let Some((cached, _)) = self.recent_replies.get(&(src, req_id)) {
                    let mapped = self.map_dest(src);
                    let _ = self.socket.send_to(cached, mapped);
                    return;
                }
                match self.rooms.update_room(
                    &session_token,
                    src,
                    max_players,
                    flags,
                    room_name,
                    description,
                    now,
                ) {
                    Ok(()) => {
                        let reply = encode(&Message::RoomUpdated { req_id });
                        let mapped = self.map_dest(src);
                        let _ = self.socket.send_to(&reply, mapped);
                        self.cache_reply(src, req_id, reply, now);
                    }
                    Err(code) => self.send_error(src, req_id, code),
                }
            }

            // Server never accepts server->client message types from clients.
            _ => {}
        }
    }

    fn cache_reply(&mut self, src: SocketAddr, req_id: u32, reply: Vec<u8>, now: Instant) {
        if self.recent_replies.len() >= REPLY_CACHE_MAX_ENTRIES {
            self.recent_replies
                .retain(|_, (_, ts)| now.saturating_duration_since(*ts) <= REPLY_CACHE_TTL);
        }
        if self.recent_replies.len() < REPLY_CACHE_MAX_ENTRIES {
            self.recent_replies.insert((src, req_id), (reply, now));
        }
    }

    fn send_error(&self, dst: SocketAddr, req_id: u32, code: ErrorCode) {
        self.send_msg(dst, &Message::Error { req_id, code });
    }

    fn send_msg(&self, dst: SocketAddr, msg: &Message) {
        let bytes = encode(msg);
        let mapped = self.map_dest(dst);
        let _ = self.socket.send_to(&bytes, mapped);
    }

    fn send_raw(&self, dst: SocketAddr, len: usize) {
        let mapped = self.map_dest(dst);
        let _ = self.socket.send_to(&self.send_buf[..len], mapped);
    }

    /// On dual-stack IPv6 sockets, convert IPv4 targets to IPv4-mapped IPv6 (`::ffff:a.b.c.d`).
    fn map_dest(&self, dst: SocketAddr) -> SocketAddr {
        if self.is_ipv6_socket {
            match dst {
                SocketAddr::V4(v4) => SocketAddr::new(IpAddr::V6(v4.ip().to_ipv6_mapped()), v4.port()),
                other => other,
            }
        } else {
            dst
        }
    }
}

fn peek_req_id(buf: &[u8]) -> Result<u32, ()> {
    if buf.len() >= 10 {
        let msg_type = buf[5];
        if matches!(
            msg_type,
            crate::protocol::MSG_CREATE_ROOM
                | crate::protocol::MSG_JOIN_ROOM
                | crate::protocol::MSG_LIST_ROOMS
                | crate::protocol::MSG_UPDATE_ROOM
        ) {
            return Ok(u32::from_le_bytes([buf[6], buf[7], buf[8], buf[9]]));
        }
    }
    Err(())
}
