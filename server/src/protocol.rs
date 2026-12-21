use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

pub const MAGIC: [u8; 4] = *b"CNET";
pub const PROTOCOL_VERSION: u8 = 1;
pub const HEADER_SIZE: usize = 6;
pub const MAX_PACKET_SIZE: usize = 1400;
pub const MAX_PAYLOAD_SIZE: usize = 1360;
pub const ROOM_CODE_LEN: usize = 6;
pub const SESSION_TOKEN_LEN: usize = 16;
pub const PUNCH_TOKEN_LEN: usize = 8;

pub const MAX_GAME_ID_LEN: usize = 32;
pub const MAX_ROOM_NAME_LEN: usize = 48;
pub const MAX_DESCRIPTION_LEN: usize = 100;
pub const MAX_ROOMS_PER_PAGE: usize = 6;

pub const FLAG_IS_PUBLIC: u8 = 0x01;

pub const UPDATE_MAX_PLAYERS: u8 = 0x01;
pub const UPDATE_FLAGS: u8 = 0x02;
pub const UPDATE_ROOM_NAME: u8 = 0x04;
pub const UPDATE_DESCRIPTION: u8 = 0x08;
pub const UPDATE_ALL_MASK: u8 =
    UPDATE_MAX_PLAYERS | UPDATE_FLAGS | UPDATE_ROOM_NAME | UPDATE_DESCRIPTION;

pub const MSG_CREATE_ROOM: u8 = 0x01;
pub const MSG_ROOM_CREATED: u8 = 0x02;
pub const MSG_JOIN_ROOM: u8 = 0x03;
pub const MSG_ROOM_JOINED: u8 = 0x04;
pub const MSG_PEER_JOINED: u8 = 0x05;
pub const MSG_PEER_LEFT: u8 = 0x06;
pub const MSG_LIST_ROOMS: u8 = 0x07;
pub const MSG_ROOM_LIST: u8 = 0x08;
pub const MSG_LEAVE_ROOM: u8 = 0x09;
pub const MSG_KEEPALIVE: u8 = 0x0A;
pub const MSG_KEEPALIVE_ACK: u8 = 0x0B;
pub const MSG_PEER_JOINED_ACK: u8 = 0x0C;
pub const MSG_UPDATE_ROOM: u8 = 0x0D;
pub const MSG_ROOM_UPDATED: u8 = 0x0E;
pub const MSG_ERROR: u8 = 0x0F;

pub const MSG_PUNCH_PING: u8 = 0x10;
pub const MSG_PUNCH_PONG: u8 = 0x11;
pub const MSG_P2P_DATA: u8 = 0x12;

pub const MSG_RELAY_DATA: u8 = 0x20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ErrorCode {
    InvalidPacket = 1,
    InvalidChars = 2,
    RoomNotFound = 3,
    RoomFull = 4,
    RateLimited = 5,
    ServerFull = 6,
    Unauthorized = 7,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum LeaveReason {
    Left = 0,
    Timeout = 1,
    HostClosed = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireAddr {
    None,
    V4(Ipv4Addr, u16),
    V6(Ipv6Addr, u16),
}

/// Canonicalize IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) to plain IPv4.
pub fn canonicalize_socket_addr(addr: SocketAddr) -> SocketAddr {
    match addr {
        SocketAddr::V6(v6) => {
            if let Some(v4) = v6.ip().to_ipv4_mapped() {
                SocketAddr::new(IpAddr::V4(v4), v6.port())
            } else {
                SocketAddr::V6(v6)
            }
        }
        other => other,
    }
}

impl From<SocketAddr> for WireAddr {
    fn from(addr: SocketAddr) -> Self {
        match canonicalize_socket_addr(addr) {
            SocketAddr::V4(v4) => WireAddr::V4(*v4.ip(), v4.port()),
            SocketAddr::V6(v6) => WireAddr::V6(*v6.ip(), v6.port()),
        }
    }
}

impl WireAddr {
    pub fn to_socket_addr(self) -> Option<SocketAddr> {
        match self {
            WireAddr::None => None,
            WireAddr::V4(ip, port) => Some(SocketAddr::new(IpAddr::V4(ip), port)),
            WireAddr::V6(ip, port) => Some(SocketAddr::new(IpAddr::V6(ip), port)),
        }
    }

    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            WireAddr::None => out.push(0),
            WireAddr::V4(ip, port) => {
                out.push(4);
                out.extend_from_slice(&port.to_le_bytes());
                out.extend_from_slice(&ip.octets());
            }
            WireAddr::V6(ip, port) => {
                out.push(6);
                out.extend_from_slice(&port.to_le_bytes());
                out.extend_from_slice(&ip.octets());
            }
        }
    }

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let family = r.read_u8()?;
        match family {
            0 => Ok(WireAddr::None),
            4 => {
                let port = r.read_u16()?;
                let ip: [u8; 4] = r.read_array()?;
                Ok(WireAddr::V4(Ipv4Addr::from(ip), port))
            }
            6 => {
                let port = r.read_u16()?;
                let ip: [u8; 16] = r.read_array()?;
                let v6 = Ipv6Addr::from(ip);
                if let Some(v4) = v6.to_ipv4_mapped() {
                    Ok(WireAddr::V4(v4, port))
                } else {
                    Ok(WireAddr::V6(v6, port))
                }
            }
            _ => Err(DecodeError::Malformed),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomListEntry {
    pub room_code: [u8; ROOM_CODE_LEN],
    pub current_players: u8,
    pub max_players: u8,
    pub room_name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    CreateRoom {
        req_id: u32,
        game_id: String,
        max_players: u8,
        flags: u8,
        room_name: String,
        description: String,
        local_addr: WireAddr,
    },
    RoomCreated {
        req_id: u32,
        room_code: [u8; ROOM_CODE_LEN],
        session_token: [u8; SESSION_TOKEN_LEN],
        peer_id: u16,
        public_addr: WireAddr,
    },
    JoinRoom {
        req_id: u32,
        game_id: String,
        room_code: [u8; ROOM_CODE_LEN],
        local_addr: WireAddr,
    },
    RoomJoined {
        req_id: u32,
        room_code: [u8; ROOM_CODE_LEN],
        session_token: [u8; SESSION_TOKEN_LEN],
        peer_id: u16,
        host_peer_id: u16,
        host_public_addr: WireAddr,
        host_local_addr: WireAddr,
        punch_token: [u8; PUNCH_TOKEN_LEN],
        public_addr: WireAddr,
    },
    PeerJoined {
        peer_id: u16,
        peer_public_addr: WireAddr,
        peer_local_addr: WireAddr,
        punch_token: [u8; PUNCH_TOKEN_LEN],
    },
    PeerLeft {
        peer_id: u16,
        reason: LeaveReason,
    },
    ListRooms {
        req_id: u32,
        game_id: String,
        page: u16,
    },
    RoomList {
        req_id: u32,
        total_rooms: u16,
        page: u16,
        entries: Vec<RoomListEntry>,
    },
    LeaveRoom {
        session_token: [u8; SESSION_TOKEN_LEN],
    },
    Keepalive {
        session_token: [u8; SESSION_TOKEN_LEN],
    },
    KeepaliveAck {
        peer_id: u16,
    },
    PeerJoinedAck {
        session_token: [u8; SESSION_TOKEN_LEN],
        peer_id: u16,
    },
    UpdateRoom {
        req_id: u32,
        session_token: [u8; SESSION_TOKEN_LEN],
        max_players: Option<u8>,
        flags: Option<u8>,
        room_name: Option<String>,
        description: Option<String>,
    },
    RoomUpdated {
        req_id: u32,
    },
    Error {
        req_id: u32,
        code: ErrorCode,
    },
    RelayData {
        session_token: [u8; SESSION_TOKEN_LEN],
        peer_id: u16,
        payload: Vec<u8>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    TooLarge,
    TooShort,
    BadMagic,
    BadVersion,
    UnknownType,
    Malformed,
    InvalidChars { req_id: u32 },
}

pub fn is_valid_game_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_GAME_ID_LEN
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn is_valid_room_text(s: &str, min_len: usize, max_len: usize) -> bool {
    s.len() >= min_len
        && s.len() <= max_len
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b' ' | b'_' | b'-' | b'#' | b'?' | b'=')
        })
}

pub fn is_valid_room_code(code: &[u8; ROOM_CODE_LEN]) -> bool {
    code.iter().all(|b| b.is_ascii_alphanumeric())
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn remaining(&self) -> &'a [u8] {
        &self.buf[self.pos..]
    }

    fn read_u8(&mut self) -> Result<u8, DecodeError> {
        if self.pos >= self.buf.len() {
            return Err(DecodeError::Malformed);
        }
        let v = self.buf[self.pos];
        self.pos += 1;
        Ok(v)
    }

    fn read_u16(&mut self) -> Result<u16, DecodeError> {
        let bytes: [u8; 2] = self.read_array()?;
        Ok(u16::from_le_bytes(bytes))
    }

    fn read_u32(&mut self) -> Result<u32, DecodeError> {
        let bytes: [u8; 4] = self.read_array()?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn read_array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        if self.buf.len() - self.pos < N {
            return Err(DecodeError::Malformed);
        }
        let mut out = [0u8; N];
        out.copy_from_slice(&self.buf[self.pos..self.pos + N]);
        self.pos += N;
        Ok(out)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], DecodeError> {
        if self.buf.len() - self.pos < len {
            return Err(DecodeError::Malformed);
        }
        let slice = &self.buf[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    fn read_ascii_string(&mut self, req_id: u32) -> Result<String, DecodeError> {
        let len = self.read_u8()? as usize;
        let bytes = self.read_bytes(len)?;
        let s = std::str::from_utf8(bytes).map_err(|_| DecodeError::InvalidChars { req_id })?;
        if !s.is_ascii() {
            return Err(DecodeError::InvalidChars { req_id });
        }
        Ok(s.to_owned())
    }
}

pub fn has_valid_header(buf: &[u8]) -> bool {
    buf.len() >= HEADER_SIZE && buf[0..4] == MAGIC && buf[4] == PROTOCOL_VERSION
}

/// Fast-path peek for `RELAY_DATA` header to avoid allocating a `Vec` during validation.
pub fn is_relay_packet(buf: &[u8]) -> bool {
    has_valid_header(buf) && buf[5] == MSG_RELAY_DATA
}

/// Parse a `RELAY_DATA` packet without copying its payload.
/// Returns `(session_token, target_peer_id, payload_slice)`.
pub fn parse_relay_borrowed(buf: &[u8]) -> Result<([u8; SESSION_TOKEN_LEN], u16, &[u8]), DecodeError> {
    if buf.len() > MAX_PACKET_SIZE {
        return Err(DecodeError::TooLarge);
    }
    if buf.len() < HEADER_SIZE + SESSION_TOKEN_LEN + 2 {
        return Err(DecodeError::TooShort);
    }
    if buf[0..4] != MAGIC {
        return Err(DecodeError::BadMagic);
    }
    if buf[4] != PROTOCOL_VERSION {
        return Err(DecodeError::BadVersion);
    }
    if buf[5] != MSG_RELAY_DATA {
        return Err(DecodeError::UnknownType);
    }
    let mut token = [0u8; SESSION_TOKEN_LEN];
    token.copy_from_slice(&buf[HEADER_SIZE..HEADER_SIZE + SESSION_TOKEN_LEN]);
    let peer_id_offset = HEADER_SIZE + SESSION_TOKEN_LEN;
    let peer_id = u16::from_le_bytes([buf[peer_id_offset], buf[peer_id_offset + 1]]);
    let payload = &buf[peer_id_offset + 2..];
    if payload.len() > MAX_PAYLOAD_SIZE {
        return Err(DecodeError::TooLarge);
    }
    Ok((token, peer_id, payload))
}

/// Encode a `RELAY_DATA` packet directly into `out`, returning the slice length.
pub fn encode_relay_into(
    out: &mut [u8],
    session_token: &[u8; SESSION_TOKEN_LEN],
    peer_id: u16,
    payload: &[u8],
) -> Result<usize, DecodeError> {
    let total = HEADER_SIZE + SESSION_TOKEN_LEN + 2 + payload.len();
    if total > MAX_PACKET_SIZE || payload.len() > MAX_PAYLOAD_SIZE || total > out.len() {
        return Err(DecodeError::TooLarge);
    }
    out[0..4].copy_from_slice(&MAGIC);
    out[4] = PROTOCOL_VERSION;
    out[5] = MSG_RELAY_DATA;
    out[HEADER_SIZE..HEADER_SIZE + SESSION_TOKEN_LEN].copy_from_slice(session_token);
    let peer_id_offset = HEADER_SIZE + SESSION_TOKEN_LEN;
    out[peer_id_offset..peer_id_offset + 2].copy_from_slice(&peer_id.to_le_bytes());
    out[peer_id_offset + 2..total].copy_from_slice(payload);
    Ok(total)
}

pub fn decode(buf: &[u8]) -> Result<Message, DecodeError> {
    if buf.len() > MAX_PACKET_SIZE {
        return Err(DecodeError::TooLarge);
    }
    if buf.len() < HEADER_SIZE {
        return Err(DecodeError::TooShort);
    }
    if buf[0..4] != MAGIC {
        return Err(DecodeError::BadMagic);
    }
    if buf[4] != PROTOCOL_VERSION {
        return Err(DecodeError::BadVersion);
    }
    let msg_type = buf[5];
    let mut r = Reader::new(&buf[HEADER_SIZE..]);

    match msg_type {
        MSG_CREATE_ROOM => {
            let req_id = r.read_u32()?;
            let game_id = r.read_ascii_string(req_id)?;
            if !is_valid_game_id(&game_id) {
                return Err(DecodeError::InvalidChars { req_id });
            }
            let max_players = r.read_u8()?;
            if !(2..=32).contains(&max_players) {
                return Err(DecodeError::Malformed);
            }
            let flags = r.read_u8()?;
            let room_name = r.read_ascii_string(req_id)?;
            if !is_valid_room_text(&room_name, 1, MAX_ROOM_NAME_LEN) {
                return Err(DecodeError::InvalidChars { req_id });
            }
            let description = r.read_ascii_string(req_id)?;
            if !is_valid_room_text(&description, 0, MAX_DESCRIPTION_LEN) {
                return Err(DecodeError::InvalidChars { req_id });
            }
            let local_addr = WireAddr::decode(&mut r)?;
            if !r.remaining().is_empty() {
                return Err(DecodeError::Malformed);
            }
            Ok(Message::CreateRoom {
                req_id,
                game_id,
                max_players,
                flags,
                room_name,
                description,
                local_addr,
            })
        }
        MSG_JOIN_ROOM => {
            let req_id = r.read_u32()?;
            let game_id = r.read_ascii_string(req_id)?;
            if !is_valid_game_id(&game_id) {
                return Err(DecodeError::InvalidChars { req_id });
            }
            let mut room_code = r.read_array::<ROOM_CODE_LEN>()?;
            for b in &mut room_code {
                *b = b.to_ascii_uppercase();
            }
            if !is_valid_room_code(&room_code) {
                return Err(DecodeError::InvalidChars { req_id });
            }
            let local_addr = WireAddr::decode(&mut r)?;
            if !r.remaining().is_empty() {
                return Err(DecodeError::Malformed);
            }
            Ok(Message::JoinRoom {
                req_id,
                game_id,
                room_code,
                local_addr,
            })
        }
        MSG_LIST_ROOMS => {
            let req_id = r.read_u32()?;
            let game_id = r.read_ascii_string(req_id)?;
            if !is_valid_game_id(&game_id) {
                return Err(DecodeError::InvalidChars { req_id });
            }
            let page = r.read_u16()?;
            if !r.remaining().is_empty() {
                return Err(DecodeError::Malformed);
            }
            Ok(Message::ListRooms {
                req_id,
                game_id,
                page,
            })
        }
        MSG_LEAVE_ROOM => {
            let session_token = r.read_array::<SESSION_TOKEN_LEN>()?;
            if !r.remaining().is_empty() {
                return Err(DecodeError::Malformed);
            }
            Ok(Message::LeaveRoom { session_token })
        }
        MSG_KEEPALIVE => {
            let session_token = r.read_array::<SESSION_TOKEN_LEN>()?;
            if !r.remaining().is_empty() {
                return Err(DecodeError::Malformed);
            }
            Ok(Message::Keepalive { session_token })
        }
        MSG_PEER_JOINED_ACK => {
            let session_token = r.read_array::<SESSION_TOKEN_LEN>()?;
            let peer_id = r.read_u16()?;
            if !r.remaining().is_empty() {
                return Err(DecodeError::Malformed);
            }
            Ok(Message::PeerJoinedAck {
                session_token,
                peer_id,
            })
        }
        MSG_UPDATE_ROOM => {
            let req_id = r.read_u32()?;
            let session_token = r.read_array::<SESSION_TOKEN_LEN>()?;
            let mask = r.read_u8()?;
            if mask == 0 || (mask & !UPDATE_ALL_MASK) != 0 {
                return Err(DecodeError::Malformed);
            }
            let max_players = if (mask & UPDATE_MAX_PLAYERS) != 0 {
                let mp = r.read_u8()?;
                if !(2..=32).contains(&mp) {
                    return Err(DecodeError::Malformed);
                }
                Some(mp)
            } else {
                None
            };
            let flags = if (mask & UPDATE_FLAGS) != 0 {
                Some(r.read_u8()?)
            } else {
                None
            };
            let room_name = if (mask & UPDATE_ROOM_NAME) != 0 {
                let name = r.read_ascii_string(req_id)?;
                if !is_valid_room_text(&name, 1, MAX_ROOM_NAME_LEN) {
                    return Err(DecodeError::InvalidChars { req_id });
                }
                Some(name)
            } else {
                None
            };
            let description = if (mask & UPDATE_DESCRIPTION) != 0 {
                let desc = r.read_ascii_string(req_id)?;
                if !is_valid_room_text(&desc, 0, MAX_DESCRIPTION_LEN) {
                    return Err(DecodeError::InvalidChars { req_id });
                }
                Some(desc)
            } else {
                None
            };
            if !r.remaining().is_empty() {
                return Err(DecodeError::Malformed);
            }
            Ok(Message::UpdateRoom {
                req_id,
                session_token,
                max_players,
                flags,
                room_name,
                description,
            })
        }
        MSG_ROOM_UPDATED => {
            let req_id = r.read_u32()?;
            Ok(Message::RoomUpdated { req_id })
        }
        MSG_RELAY_DATA => {
            let (session_token, peer_id, payload) = parse_relay_borrowed(buf)?;
            Ok(Message::RelayData {
                session_token,
                peer_id,
                payload: payload.to_vec(),
            })
        }
        MSG_ROOM_CREATED => {
            let req_id = r.read_u32()?;
            let room_code = r.read_array::<ROOM_CODE_LEN>()?;
            let session_token = r.read_array::<SESSION_TOKEN_LEN>()?;
            let peer_id = r.read_u16()?;
            let public_addr = WireAddr::decode(&mut r)?;
            Ok(Message::RoomCreated {
                req_id,
                room_code,
                session_token,
                peer_id,
                public_addr,
            })
        }
        MSG_ROOM_JOINED => {
            let req_id = r.read_u32()?;
            let room_code = r.read_array::<ROOM_CODE_LEN>()?;
            let session_token = r.read_array::<SESSION_TOKEN_LEN>()?;
            let peer_id = r.read_u16()?;
            let host_peer_id = r.read_u16()?;
            let host_public_addr = WireAddr::decode(&mut r)?;
            let host_local_addr = WireAddr::decode(&mut r)?;
            let punch_token = r.read_array::<PUNCH_TOKEN_LEN>()?;
            let public_addr = WireAddr::decode(&mut r)?;
            Ok(Message::RoomJoined {
                req_id,
                room_code,
                session_token,
                peer_id,
                host_peer_id,
                host_public_addr,
                host_local_addr,
                punch_token,
                public_addr,
            })
        }
        MSG_PEER_JOINED => {
            let peer_id = r.read_u16()?;
            let peer_public_addr = WireAddr::decode(&mut r)?;
            let peer_local_addr = WireAddr::decode(&mut r)?;
            let punch_token = r.read_array::<PUNCH_TOKEN_LEN>()?;
            Ok(Message::PeerJoined {
                peer_id,
                peer_public_addr,
                peer_local_addr,
                punch_token,
            })
        }
        MSG_PEER_LEFT => {
            let peer_id = r.read_u16()?;
            let reason = match r.read_u8()? {
                0 => LeaveReason::Left,
                1 => LeaveReason::Timeout,
                2 => LeaveReason::HostClosed,
                _ => return Err(DecodeError::Malformed),
            };
            Ok(Message::PeerLeft { peer_id, reason })
        }
        MSG_ROOM_LIST => {
            let req_id = r.read_u32()?;
            let total_rooms = r.read_u16()?;
            let page = r.read_u16()?;
            let count = r.read_u8()? as usize;
            if count > MAX_ROOMS_PER_PAGE {
                return Err(DecodeError::Malformed);
            }
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                let room_code = r.read_array::<ROOM_CODE_LEN>()?;
                let current_players = r.read_u8()?;
                let max_players = r.read_u8()?;
                let room_name = r.read_ascii_string(req_id)?;
                let description = r.read_ascii_string(req_id)?;
                entries.push(RoomListEntry {
                    room_code,
                    current_players,
                    max_players,
                    room_name,
                    description,
                });
            }
            Ok(Message::RoomList {
                req_id,
                total_rooms,
                page,
                entries,
            })
        }
        MSG_KEEPALIVE_ACK => {
            let peer_id = r.read_u16()?;
            Ok(Message::KeepaliveAck { peer_id })
        }
        MSG_ERROR => {
            let req_id = r.read_u32()?;
            let code = match r.read_u8()? {
                1 => ErrorCode::InvalidPacket,
                2 => ErrorCode::InvalidChars,
                3 => ErrorCode::RoomNotFound,
                4 => ErrorCode::RoomFull,
                5 => ErrorCode::RateLimited,
                6 => ErrorCode::ServerFull,
                7 => ErrorCode::Unauthorized,
                _ => return Err(DecodeError::Malformed),
            };
            Ok(Message::Error { req_id, code })
        }
        _ => Err(DecodeError::UnknownType),
    }
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    debug_assert!(s.len() <= u8::MAX as usize);
    out.push(s.len() as u8);
    out.extend_from_slice(s.as_bytes());
}

fn write_header(out: &mut Vec<u8>, msg_type: u8) {
    out.extend_from_slice(&MAGIC);
    out.push(PROTOCOL_VERSION);
    out.push(msg_type);
}

pub fn encode(msg: &Message) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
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
            write_header(&mut out, MSG_CREATE_ROOM);
            out.extend_from_slice(&req_id.to_le_bytes());
            write_string(&mut out, game_id);
            out.push(*max_players);
            out.push(*flags);
            write_string(&mut out, room_name);
            write_string(&mut out, description);
            local_addr.encode(&mut out);
        }
        Message::RoomCreated {
            req_id,
            room_code,
            session_token,
            peer_id,
            public_addr,
        } => {
            write_header(&mut out, MSG_ROOM_CREATED);
            out.extend_from_slice(&req_id.to_le_bytes());
            out.extend_from_slice(room_code);
            out.extend_from_slice(session_token);
            out.extend_from_slice(&peer_id.to_le_bytes());
            public_addr.encode(&mut out);
        }
        Message::JoinRoom {
            req_id,
            game_id,
            room_code,
            local_addr,
        } => {
            write_header(&mut out, MSG_JOIN_ROOM);
            out.extend_from_slice(&req_id.to_le_bytes());
            write_string(&mut out, game_id);
            out.extend_from_slice(room_code);
            local_addr.encode(&mut out);
        }
        Message::RoomJoined {
            req_id,
            room_code,
            session_token,
            peer_id,
            host_peer_id,
            host_public_addr,
            host_local_addr,
            punch_token,
            public_addr,
        } => {
            write_header(&mut out, MSG_ROOM_JOINED);
            out.extend_from_slice(&req_id.to_le_bytes());
            out.extend_from_slice(room_code);
            out.extend_from_slice(session_token);
            out.extend_from_slice(&peer_id.to_le_bytes());
            out.extend_from_slice(&host_peer_id.to_le_bytes());
            host_public_addr.encode(&mut out);
            host_local_addr.encode(&mut out);
            out.extend_from_slice(punch_token);
            public_addr.encode(&mut out);
        }
        Message::PeerJoined {
            peer_id,
            peer_public_addr,
            peer_local_addr,
            punch_token,
        } => {
            write_header(&mut out, MSG_PEER_JOINED);
            out.extend_from_slice(&peer_id.to_le_bytes());
            peer_public_addr.encode(&mut out);
            peer_local_addr.encode(&mut out);
            out.extend_from_slice(punch_token);
        }
        Message::PeerLeft { peer_id, reason } => {
            write_header(&mut out, MSG_PEER_LEFT);
            out.extend_from_slice(&peer_id.to_le_bytes());
            out.push(*reason as u8);
        }
        Message::ListRooms {
            req_id,
            game_id,
            page,
        } => {
            write_header(&mut out, MSG_LIST_ROOMS);
            out.extend_from_slice(&req_id.to_le_bytes());
            write_string(&mut out, game_id);
            out.extend_from_slice(&page.to_le_bytes());
        }
        Message::RoomList {
            req_id,
            total_rooms,
            page,
            entries,
        } => {
            write_header(&mut out, MSG_ROOM_LIST);
            out.extend_from_slice(&req_id.to_le_bytes());
            out.extend_from_slice(&total_rooms.to_le_bytes());
            out.extend_from_slice(&page.to_le_bytes());
            let capped = entries.len().min(MAX_ROOMS_PER_PAGE);
            out.push(capped as u8);
            for entry in entries.iter().take(capped) {
                out.extend_from_slice(&entry.room_code);
                out.push(entry.current_players);
                out.push(entry.max_players);
                write_string(&mut out, &entry.room_name);
                write_string(&mut out, &entry.description);
            }
        }
        Message::LeaveRoom { session_token } => {
            write_header(&mut out, MSG_LEAVE_ROOM);
            out.extend_from_slice(session_token);
        }
        Message::Keepalive { session_token } => {
            write_header(&mut out, MSG_KEEPALIVE);
            out.extend_from_slice(session_token);
        }
        Message::KeepaliveAck { peer_id } => {
            write_header(&mut out, MSG_KEEPALIVE_ACK);
            out.extend_from_slice(&peer_id.to_le_bytes());
        }
        Message::PeerJoinedAck {
            session_token,
            peer_id,
        } => {
            write_header(&mut out, MSG_PEER_JOINED_ACK);
            out.extend_from_slice(session_token);
            out.extend_from_slice(&peer_id.to_le_bytes());
        }
        Message::UpdateRoom {
            req_id,
            session_token,
            max_players,
            flags,
            room_name,
            description,
        } => {
            write_header(&mut out, MSG_UPDATE_ROOM);
            out.extend_from_slice(&req_id.to_le_bytes());
            out.extend_from_slice(session_token);
            let mut mask = 0u8;
            if max_players.is_some() {
                mask |= UPDATE_MAX_PLAYERS;
            }
            if flags.is_some() {
                mask |= UPDATE_FLAGS;
            }
            if room_name.is_some() {
                mask |= UPDATE_ROOM_NAME;
            }
            if description.is_some() {
                mask |= UPDATE_DESCRIPTION;
            }
            out.push(mask);
            if let Some(mp) = max_players {
                out.push(*mp);
            }
            if let Some(fl) = flags {
                out.push(*fl);
            }
            if let Some(name) = room_name {
                write_string(&mut out, name);
            }
            if let Some(desc) = description {
                write_string(&mut out, desc);
            }
        }
        Message::RoomUpdated { req_id } => {
            write_header(&mut out, MSG_ROOM_UPDATED);
            out.extend_from_slice(&req_id.to_le_bytes());
        }
        Message::Error { req_id, code } => {
            write_header(&mut out, MSG_ERROR);
            out.extend_from_slice(&req_id.to_le_bytes());
            out.push(*code as u8);
        }
        Message::RelayData {
            session_token,
            peer_id,
            payload,
        } => {
            write_header(&mut out, MSG_RELAY_DATA);
            out.extend_from_slice(session_token);
            out.extend_from_slice(&peer_id.to_le_bytes());
            out.extend_from_slice(payload);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_create_room() {
        let msg = Message::CreateRoom {
            req_id: 42,
            game_id: "prey-coop".into(),
            max_players: 4,
            flags: FLAG_IS_PUBLIC,
            room_name: "Coop #1 - Hard".into(),
            description: "map=roadhouse?diff=2".into(),
            local_addr: WireAddr::V4(Ipv4Addr::new(192, 168, 1, 10), 27015),
        };
        let bytes = encode(&msg);
        assert_eq!(decode(&bytes).unwrap(), msg);
    }

    #[test]
    fn rejects_invalid_chars() {
        assert!(is_valid_game_id("prey-coop_01"));
        assert!(!is_valid_game_id("prey coop"));
        assert!(!is_valid_game_id("prey;drop"));
        assert!(!is_valid_game_id(""));

        assert!(is_valid_room_text("Room #1 - Test? mode=coop", 1, 48));
        assert!(!is_valid_room_text("Bad!Room", 1, 48));
        assert!(!is_valid_room_text("Ümlaut", 1, 48));
        assert!(!is_valid_room_text("a\nb", 1, 48));
    }

    #[test]
    fn rejects_oversized_packet() {
        let mut buf = vec![0u8; MAX_PACKET_SIZE + 1];
        buf[0..4].copy_from_slice(&MAGIC);
        buf[4] = PROTOCOL_VERSION;
        buf[5] = MSG_RELAY_DATA;
        assert_eq!(decode(&buf), Err(DecodeError::TooLarge));
    }
}
