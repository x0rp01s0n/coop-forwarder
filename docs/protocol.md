# `coop-forwarder` Wire Protocol Specification (v1)

## Overview
All traffic (signaling, lobby browser, endpoint discovery, hole punching, direct P2P data, and authenticated relay fallback) runs over a **single UDP port** (default: `27800`) using a compact, Little-Endian binary protocol.

- **Topology:** Star topology (host-authoritative). Host always has `peer_id = 0`. Clients (`peer_id >= 1`) communicate only with the host.
- **Dual-Stack:** Both IPv4 and IPv6 endpoints are supported. Same-family peers (`IPv4 <-> IPv4` or `IPv6 <-> IPv6`) perform UDP hole punching (`DirectP2P`). Mixed-family peers (`IPv4 <-> IPv6`) skip waiting and use `Relayed` immediately.
- **MTU / Hard Limits:**
  - `MAX_PACKET_SIZE`: `1400` bytes (anything larger is dropped immediately to prevent IP fragmentation and amplification).
  - `MAX_PAYLOAD_SIZE`: `1360` bytes (gameplay UDP payload inside `P2P_DATA` or `RELAY_DATA`).
- **Room Codes:** 6 ASCII characters from unambiguous alphabet `ABCDEFGHJKLMNPQRSTUVWXYZ23456789`.
- **Session Token:** 16 random bytes (128-bit) uniquely identifying a peer's membership in a room.
- **Punch Token:** 8 random bytes (64-bit) shared between host and a specific client for P2P authentication.

## Common Header (6 Bytes)

| Offset | Size | Type | Description |
|--------|------|------|-------------|
| 0 | 4 | `[u8; 4]` | Magic bytes `"CNET"` (`0x43, 0x4E, 0x45, 0x54`) |
| 4 | 1 | `u8` | Protocol version (`0x01`) |
| 5 | 1 | `u8` | Message type (`MsgType`) |

Packets shorter than 6 bytes, longer than 1400 bytes, or with an invalid magic/version are silently dropped.

## Common Encodings

### `WireAddr`
| Field | Size | Description |
|-------|------|-------------|
| `family` | `u8` | `0` = None, `4` = IPv4, `6` = IPv6 |
| `port` | `u16 LE` | Present if `family != 0` |
| `ip` | `4B` / `16B` | Network byte order (raw IPv4/IPv6 octets) |

IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) are always canonicalized to `family = 4`.

### Length-Prefixed ASCII Strings (`str`)
| Field | Size | Description |
|-------|------|-------------|
| `len` | `u8` | Byte length |
| `bytes` | `len` | ASCII characters only |

#### Strict Character Whitelists
- **`game_id`** (`1..=32` bytes): `A-Z`, `a-z`, `0-9`, `_`, `-`
- **`room_name`** (`1..=48` bytes): `A-Z`, `a-z`, `0-9`, `' '` (space), `_`, `-`, `#`, `?`, `=`
- **`description`** (`0..=100` bytes): `A-Z`, `a-z`, `0-9`, `' '` (space), `_`, `-`, `#`, `?`, `=`

Strings violating length or character rules are rejected with `ERROR(InvalidChars)`.

## Message Types

### Control (Client ↔ Server)

| Type | Name | Direction | Fields (after 6B header) |
|------|------|-----------|--------------------------|
| `0x01` | `CREATE_ROOM` | C → S | `req_id:u32, game_id:str, max_players:u8(2..=32), flags:u8(bit0=IS_PUBLIC), room_name:str, description:str, local_addr:WireAddr` |
| `0x02` | `ROOM_CREATED` | S → C | `req_id:u32, room_code:[u8;6], session_token:[u8;16], peer_id:u16(0), public_addr:WireAddr` |
| `0x03` | `JOIN_ROOM` | C → S | `req_id:u32, game_id:str, room_code:[u8;6], local_addr:WireAddr` |
| `0x04` | `ROOM_JOINED` | S → C | `req_id:u32, room_code:[u8;6], session_token:[u8;16], peer_id:u16, host_peer_id:u16(0), host_public_addr:WireAddr, host_local_addr:WireAddr, punch_token:[u8;8], public_addr:WireAddr` |
| `0x05` | `PEER_JOINED` | S → C | `peer_id:u16, peer_public_addr:WireAddr, peer_local_addr:WireAddr, punch_token:[u8;8]` |
| `0x06` | `PEER_LEFT` | S → C | `peer_id:u16, reason:u8` (`0`=Left, `1`=Timeout, `2`=HostClosed) |
| `0x07` | `LIST_ROOMS` | C → S | `req_id:u32, game_id:str, page:u16` |
| `0x08` | `ROOM_LIST` | S → C | `req_id:u32, total_rooms:u16, page:u16, count:u8(max 6), entries[count]` |
| `0x09` | `LEAVE_ROOM` | C → S | `session_token:[u8;16]` |
| `0x0A` | `KEEPALIVE` | C → S | `session_token:[u8;16]` |
| `0x0B` | `KEEPALIVE_ACK` | S → C | `peer_id:u16` |
| `0x0C` | `PEER_JOINED_ACK` | C → S | `session_token:[u8;16], peer_id:u16` |
| `0x0D` | `UPDATE_ROOM` | C → S | `req_id:u32, session_token:[u8;16], update_mask:u8, [max_players:u8], [flags:u8], [room_name:str], [description:str]` (host only; fields present iff bit set: `0x01`=max_players, `0x02`=flags, `0x04`=room_name, `0x08`=description) |
| `0x0E` | `ROOM_UPDATED` | S → C | `req_id:u32` |
| `0x0F` | `ERROR` | S → C | `req_id:u32, error_code:u8` |

#### `ROOM_LIST` Entry
`room_code:[u8;6], current_players:u8, max_players:u8, room_name:str, description:str`

#### Error Codes
| Value | Name | Meaning |
|-------|------|---------|
| `1` | `InvalidPacket` | Malformed fields or invalid `max_players` |
| `2` | `InvalidChars` | ASCII whitelist or length check failed |
| `3` | `RoomNotFound` | No room matches `(game_id, room_code)` |
| `4` | `RoomFull` | Room reached `max_players` |
| `5` | `RateLimited` | IP exceeded control or room-list rate limit |
| `6` | `ServerFull` | Server or per-IP room cap reached |
| `7` | `Unauthorized` | Invalid `session_token` or disallowed relay target |

### Direct P2P (Peer ↔ Peer)

| Type | Name | Overhead | Fields (after 6B header) |
|------|------|----------|--------------------------|
| `0x10` | `PUNCH_PING` | 20 B total | `punch_token:[u8;8], from_peer_id:u16, seq:u32` |
| `0x11` | `PUNCH_PONG` | 20 B total | `punch_token:[u8;8], from_peer_id:u16, seq:u32` |
| `0x12` | `P2P_DATA` | 16 B total | `punch_token:[u8;8], from_peer_id:u16, payload:[u8]` |

### Authenticated Relay Fallback (Client ↔ Server ↔ Client)

| Type | Name | Overhead | Fields (after 6B header) |
|------|------|----------|--------------------------|
| `0x20` | `RELAY_DATA` | 24 B total | `session_token:[u8;16], peer_id:u16, payload:[u8]` |

- **Client → Server:** `session_token` is the sender's token; `peer_id` is `target_peer_id`.
- **Server validation:**
  1. Looks up sender by `session_token`.
  2. Updates sender's observed `SocketAddr` if their NAT rebound.
  3. Enforces star topology: non-host (`sender_peer_id != 0`) may only target host (`target_peer_id == 0`). Host may target any peer in its room.
  4. Checks per-room bandwidth & PPS token bucket.
  5. Rewrites `session_token` to the **recipient's** `session_token` and `peer_id` to `sender_peer_id`, then forwards directly to recipient's observed `SocketAddr`.

## Reliable Control Delivery (Mini-TCP over UDP)

To avoid opening a second TCP socket (keeping single-port NAT discovery intact) while still surviving packet loss during lobby setup:
- **Client request retries:** `CREATE_ROOM`, `JOIN_ROOM`, `LIST_ROOMS`, and `UPDATE_ROOM` are retried every `350 ms` (up to `5` total attempts) until a matching response or `ERROR(req_id)` arrives, otherwise the client emits `COOPNET_ERR_TIMEOUT`.
- **Server idempotency:** The server caches encoded `ROOM_CREATED`, `ROOM_JOINED`, and `ROOM_UPDATED` responses by `(src_addr, req_id)` for `10 s`. Retried requests receive the original reply immediately without creating duplicate rooms or peers.
- **Host notification ACK:** The server retransmits `PEER_JOINED` to the host every `350 ms` (up to `5` total attempts) until the host responds with `PEER_JOINED_ACK(session_token, peer_id)`. Duplicate `PEER_JOINED` packets are acknowledged and deduplicated client-side.

## Hybrid Connection State Machine (per remote peer)

1. **Same address family (both IPv4 or both IPv6) and `!force_relay`:**
   - Start in `CONNECTING`. Send `PUNCH_PING` every `120 ms` to peer's `public_addr` (and `local_addr` when same family and non-unspecified/different).
   - Receiving `PUNCH_PONG` (or `PUNCH_PING` / `P2P_DATA` with matching `punch_token`) transitions immediately to `DIRECT_P2P`.
   - If no `PUNCH_PONG` arrives within `punch_timeout_ms` (default `2500 ms`), fall back to `RELAYED`.
2. **Mixed address family (IPv4 ↔ IPv6) or `force_relay`:**
   - Skip waiting and transition immediately to `RELAYED`.
3. **Background P2P Upgrade (while `RELAYED` and compatible family and `!force_relay`):**
   - Continue sending `PUNCH_PING` every `1500 ms` for `p2p_upgrade_window_ms` (default `20000 ms`).
   - On receiving `PUNCH_PONG` (or valid `P2P_DATA`), seamlessly upgrade to `DIRECT_P2P`.
4. **Direct P2P Liveness:**
   - Send periodic `PUNCH_PING` every `2000 ms` while `DIRECT_P2P` is idle.
   - If no direct packet arrives for `p2p_stale_ms` (default `6000 ms`), fall back to `RELAYED` and reopen the upgrade window.
