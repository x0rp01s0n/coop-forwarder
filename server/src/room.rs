use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use crate::crypto::{generate_punch_token, generate_room_code, generate_session_token};
use crate::protocol::{
    ErrorCode, LeaveReason, RoomListEntry, WireAddr, FLAG_IS_PUBLIC, MAX_ROOMS_PER_PAGE,
    PUNCH_TOKEN_LEN, ROOM_CODE_LEN, SESSION_TOKEN_LEN,
};
use crate::ratelimit::TokenBucket;

pub const HOST_PEER_ID: u16 = 0;

#[derive(Debug, Clone)]
pub struct Peer {
    pub peer_id: u16,
    pub session_token: [u8; SESSION_TOKEN_LEN],
    pub punch_token: [u8; PUNCH_TOKEN_LEN],
    pub public_addr: SocketAddr,
    pub local_addr: WireAddr,
    pub last_seen: Instant,
}

#[derive(Debug)]
pub struct Room {
    pub code: [u8; ROOM_CODE_LEN],
    pub game_id: String,
    pub room_name: String,
    pub description: String,
    pub is_public: bool,
    pub max_players: u8,
    pub host_ip: IpAddr,
    pub next_peer_id: u16,
    pub peers: HashMap<u16, Peer>,
    relay_byte_bucket: TokenBucket,
    relay_pkt_bucket: TokenBucket,
}

#[derive(Debug, Clone)]
pub struct SessionRef {
    pub room_code: [u8; ROOM_CODE_LEN],
    pub peer_id: u16,
}

pub struct CreateRoomResult {
    pub room_code: [u8; ROOM_CODE_LEN],
    pub session_token: [u8; SESSION_TOKEN_LEN],
    pub peer_id: u16,
}

pub struct JoinRoomResult {
    pub room_code: [u8; ROOM_CODE_LEN],
    pub session_token: [u8; SESSION_TOKEN_LEN],
    pub peer_id: u16,
    pub host_session_token: [u8; SESSION_TOKEN_LEN],
    pub host_public_addr: SocketAddr,
    pub host_local_addr: WireAddr,
    pub punch_token: [u8; PUNCH_TOKEN_LEN],
}

pub struct RelayTarget {
    pub dest_addr: SocketAddr,
    pub dest_session_token: [u8; SESSION_TOKEN_LEN],
    pub sender_peer_id: u16,
}

pub struct RoomNotification {
    pub dest_addr: SocketAddr,
    pub peer_id: u16,
    pub reason: LeaveReason,
}

pub struct RoomManager {
    rooms: HashMap<[u8; ROOM_CODE_LEN], Room>,
    sessions: HashMap<[u8; SESSION_TOKEN_LEN], SessionRef>,
    rooms_per_ip: HashMap<IpAddr, usize>,
    max_rooms: usize,
    max_rooms_per_ip: usize,
    idle_timeout: Duration,
    max_relay_bps: f64,
    relay_byte_burst: f64,
    max_relay_pps: f64,
    relay_pkt_burst: f64,
}

impl RoomManager {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        max_rooms: usize,
        max_rooms_per_ip: usize,
        idle_timeout: Duration,
        max_relay_bps: f64,
        relay_byte_burst: f64,
        max_relay_pps: f64,
        relay_pkt_burst: f64,
    ) -> Self {
        Self {
            rooms: HashMap::new(),
            sessions: HashMap::new(),
            rooms_per_ip: HashMap::new(),
            max_rooms,
            max_rooms_per_ip,
            idle_timeout,
            max_relay_bps,
            relay_byte_burst,
            max_relay_pps,
            relay_pkt_burst,
        }
    }

    pub fn room_count(&self) -> usize {
        self.rooms.len()
    }

    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    pub fn create_room(
        &mut self,
        game_id: String,
        max_players: u8,
        flags: u8,
        room_name: String,
        description: String,
        host_public_addr: SocketAddr,
        host_local_addr: WireAddr,
        now: Instant,
    ) -> Result<CreateRoomResult, ErrorCode> {
        if self.rooms.len() >= self.max_rooms {
            return Err(ErrorCode::ServerFull);
        }
        let host_ip = host_public_addr.ip();
        let hosted = self.rooms_per_ip.get(&host_ip).copied().unwrap_or(0);
        if hosted >= self.max_rooms_per_ip {
            return Err(ErrorCode::ServerFull);
        }

        let mut code = generate_room_code();
        for _ in 0..16 {
            if !self.rooms.contains_key(&code) {
                break;
            }
            code = generate_room_code();
        }
        if self.rooms.contains_key(&code) {
            return Err(ErrorCode::ServerFull);
        }

        let session_token = self.unique_session_token();
        let host_peer = Peer {
            peer_id: HOST_PEER_ID,
            session_token,
            punch_token: [0u8; PUNCH_TOKEN_LEN],
            public_addr: host_public_addr,
            local_addr: host_local_addr,
            last_seen: now,
        };

        let mut peers = HashMap::new();
        peers.insert(HOST_PEER_ID, host_peer);

        let room = Room {
            code,
            game_id,
            room_name,
            description,
            is_public: (flags & FLAG_IS_PUBLIC) != 0,
            max_players,
            host_ip,
            next_peer_id: 1,
            peers,
            relay_byte_bucket: TokenBucket::new(self.max_relay_bps, self.relay_byte_burst, now),
            relay_pkt_bucket: TokenBucket::new(self.max_relay_pps, self.relay_pkt_burst, now),
        };

        self.rooms.insert(code, room);
        self.sessions.insert(
            session_token,
            SessionRef {
                room_code: code,
                peer_id: HOST_PEER_ID,
            },
        );
        *self.rooms_per_ip.entry(host_ip).or_insert(0) += 1;

        Ok(CreateRoomResult {
            room_code: code,
            session_token,
            peer_id: HOST_PEER_ID,
        })
    }

    pub fn join_room(
        &mut self,
        game_id: &str,
        room_code: [u8; ROOM_CODE_LEN],
        client_public_addr: SocketAddr,
        client_local_addr: WireAddr,
        now: Instant,
    ) -> Result<JoinRoomResult, ErrorCode> {
        // Check existence & game isolation first.
        {
            let room = self.rooms.get(&room_code).ok_or(ErrorCode::RoomNotFound)?;
            if room.game_id != game_id {
                return Err(ErrorCode::RoomNotFound);
            }
            if room.peers.len() >= room.max_players as usize {
                return Err(ErrorCode::RoomFull);
            }
        }

        let session_token = self.unique_session_token();
        let punch_token = generate_punch_token();

        let room = self.rooms.get_mut(&room_code).expect("room checked");
        let host = room.peers.get(&HOST_PEER_ID).ok_or(ErrorCode::RoomNotFound)?;
        let host_session_token = host.session_token;
        let host_public_addr = host.public_addr;
        let host_local_addr = host.local_addr;

        // Allocate an unused non-zero peer_id.
        let mut peer_id = room.next_peer_id;
        while peer_id == HOST_PEER_ID || room.peers.contains_key(&peer_id) {
            peer_id = peer_id.wrapping_add(1);
        }
        room.next_peer_id = peer_id.wrapping_add(1);
        if room.next_peer_id == HOST_PEER_ID {
            room.next_peer_id = 1;
        }

        room.peers.insert(
            peer_id,
            Peer {
                peer_id,
                session_token,
                punch_token,
                public_addr: client_public_addr,
                local_addr: client_local_addr,
                last_seen: now,
            },
        );

        self.sessions.insert(
            session_token,
            SessionRef {
                room_code,
                peer_id,
            },
        );

        Ok(JoinRoomResult {
            room_code,
            session_token,
            peer_id,
            host_session_token,
            host_public_addr,
            host_local_addr,
            punch_token,
        })
    }

    pub fn list_rooms(&self, game_id: &str, page: u16) -> (u16, Vec<RoomListEntry>) {
        let mut matching: Vec<&Room> = self
            .rooms
            .values()
            .filter(|r| r.is_public && r.game_id == game_id)
            .collect();
        // Deterministic ordering so pagination is stable.
        matching.sort_by_key(|r| r.code);

        let total = matching.len().min(u16::MAX as usize) as u16;
        let start = (page as usize).saturating_mul(MAX_ROOMS_PER_PAGE);
        let entries = matching
            .into_iter()
            .skip(start)
            .take(MAX_ROOMS_PER_PAGE)
            .map(|r| RoomListEntry {
                room_code: r.code,
                current_players: r.peers.len().min(u8::MAX as usize) as u8,
                max_players: r.max_players,
                room_name: r.room_name.clone(),
                description: r.description.clone(),
            })
            .collect();

        (total, entries)
    }

    pub fn keepalive(
        &mut self,
        session_token: &[u8; SESSION_TOKEN_LEN],
        src_addr: SocketAddr,
        now: Instant,
    ) -> Option<u16> {
        let sref = self.sessions.get(session_token)?.clone();
        let room = self.rooms.get_mut(&sref.room_code)?;
        let peer = room.peers.get_mut(&sref.peer_id)?;
        peer.last_seen = now;
        peer.public_addr = src_addr;
        Some(peer.peer_id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_room(
        &mut self,
        session_token: &[u8; SESSION_TOKEN_LEN],
        src_addr: SocketAddr,
        max_players: Option<u8>,
        flags: Option<u8>,
        room_name: Option<String>,
        description: Option<String>,
        now: Instant,
    ) -> Result<(), ErrorCode> {
        let sref = self
            .sessions
            .get(session_token)
            .ok_or(ErrorCode::Unauthorized)?
            .clone();
        if sref.peer_id != HOST_PEER_ID {
            return Err(ErrorCode::Unauthorized);
        }
        let room = self
            .rooms
            .get_mut(&sref.room_code)
            .ok_or(ErrorCode::RoomNotFound)?;
        if let Some(host) = room.peers.get_mut(&HOST_PEER_ID) {
            host.last_seen = now;
            host.public_addr = src_addr;
        }
        if let Some(mp) = max_players {
            room.max_players = mp;
        }
        if let Some(fl) = flags {
            room.is_public = (fl & FLAG_IS_PUBLIC) != 0;
        }
        if let Some(name) = room_name {
            room.room_name = name;
        }
        if let Some(desc) = description {
            room.description = desc;
        }
        Ok(())
    }

    pub fn leave_room(
        &mut self,
        session_token: &[u8; SESSION_TOKEN_LEN],
    ) -> Vec<RoomNotification> {
        let Some(sref) = self.sessions.remove(session_token) else {
            return Vec::new();
        };
        let Some(room) = self.rooms.get_mut(&sref.room_code) else {
            return Vec::new();
        };

        if sref.peer_id == HOST_PEER_ID {
            let removed = self.rooms.remove(&sref.room_code).expect("room exists");
            self.decrement_host_ip(removed.host_ip);
            let mut notifications = Vec::new();
            for (pid, peer) in removed.peers {
                self.sessions.remove(&peer.session_token);
                if pid != HOST_PEER_ID {
                    notifications.push(RoomNotification {
                        dest_addr: peer.public_addr,
                        peer_id: HOST_PEER_ID,
                        reason: LeaveReason::HostClosed,
                    });
                }
            }
            notifications
        } else {
            room.peers.remove(&sref.peer_id);
            if let Some(host) = room.peers.get(&HOST_PEER_ID) {
                vec![RoomNotification {
                    dest_addr: host.public_addr,
                    peer_id: sref.peer_id,
                    reason: LeaveReason::Left,
                }]
            } else {
                Vec::new()
            }
        }
    }

    /// Validate a `RELAY_DATA` packet and return the target peer endpoint + target session token.
    /// Enforces star topology: clients may only relay to `HOST_PEER_ID` (`0`).
    pub fn resolve_relay(
        &mut self,
        session_token: &[u8; SESSION_TOKEN_LEN],
        target_peer_id: u16,
        sender_addr: SocketAddr,
        packet_len: usize,
        now: Instant,
    ) -> Option<RelayTarget> {
        let sref = self.sessions.get(session_token)?.clone();

        // Enforce star topology: non-host can only talk to host.
        if sref.peer_id != HOST_PEER_ID && target_peer_id != HOST_PEER_ID {
            return None;
        }
        if target_peer_id == sref.peer_id {
            return None;
        }

        let room = self.rooms.get_mut(&sref.room_code)?;
        // Refresh sender liveness and handle NAT rebinding.
        if let Some(sender) = room.peers.get_mut(&sref.peer_id) {
            sender.last_seen = now;
            sender.public_addr = sender_addr;
        } else {
            return None;
        }

        // Per-room rate limiting (packets/sec and bytes/sec).
        if !room.relay_pkt_bucket.allow(1.0, now)
            || !room.relay_byte_bucket.allow(packet_len as f64, now)
        {
            return None;
        }

        let target = room.peers.get(&target_peer_id)?;
        Some(RelayTarget {
            dest_addr: target.public_addr,
            dest_session_token: target.session_token,
            sender_peer_id: sref.peer_id,
        })
    }

    /// Sweep expired rooms and peers based on `idle_timeout`.
    pub fn sweep_timeouts(&mut self, now: Instant) -> Vec<RoomNotification> {
        let mut notifications = Vec::new();
        let mut dead_rooms = Vec::new();
        let mut dead_clients: Vec<([u8; ROOM_CODE_LEN], u16)> = Vec::new();

        for (code, room) in &self.rooms {
            let host_expired = room
                .peers
                .get(&HOST_PEER_ID)
                .map(|h| now.saturating_duration_since(h.last_seen) > self.idle_timeout)
                .unwrap_or(true);
            if host_expired {
                dead_rooms.push(*code);
                continue;
            }
            for (pid, peer) in &room.peers {
                if *pid != HOST_PEER_ID
                    && now.saturating_duration_since(peer.last_seen) > self.idle_timeout
                {
                    dead_clients.push((*code, *pid));
                }
            }
        }

        for code in dead_rooms {
            if let Some(room) = self.rooms.remove(&code) {
                self.decrement_host_ip(room.host_ip);
                for (pid, peer) in room.peers {
                    self.sessions.remove(&peer.session_token);
                    if pid != HOST_PEER_ID {
                        notifications.push(RoomNotification {
                            dest_addr: peer.public_addr,
                            peer_id: HOST_PEER_ID,
                            reason: LeaveReason::HostClosed,
                        });
                    }
                }
            }
        }

        for (code, pid) in dead_clients {
            if let Some(room) = self.rooms.get_mut(&code) {
                if let Some(peer) = room.peers.remove(&pid) {
                    self.sessions.remove(&peer.session_token);
                    if let Some(host) = room.peers.get(&HOST_PEER_ID) {
                        notifications.push(RoomNotification {
                            dest_addr: host.public_addr,
                            peer_id: pid,
                            reason: LeaveReason::Timeout,
                        });
                    }
                }
            }
        }

        notifications
    }

    fn decrement_host_ip(&mut self, ip: IpAddr) {
        if let Some(count) = self.rooms_per_ip.get_mut(&ip) {
            if *count <= 1 {
                self.rooms_per_ip.remove(&ip);
            } else {
                *count -= 1;
            }
        }
    }

    fn unique_session_token(&self) -> [u8; SESSION_TOKEN_LEN] {
        loop {
            let token = generate_session_token();
            if !self.sessions.contains_key(&token) {
                return token;
            }
        }
    }
}
