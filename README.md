# coop-forwarder

Small, game-agnostic UDP hole-punching, lobby, and relay service I wrote for my coop mods so players don't need Radmin/Hamachi/Tailscale or port forwarding.

Both the server (Rust) and the client library (C11 with an optional header-only C++17 wrapper) have zero external dependencies.

## How it works

Everything runs on a single UDP port (default `27800`) using a star topology (host is always `peer_id = 0`; clients only talk to the host):

1. Host creates a room (optional public listing per `game_id`, 6-char join code).
2. Server observes each peer's public `IP:port`, swaps endpoints, and hands out a per-peer punch token.
3. Same-family peers (IPv4/IPv4 or IPv6/IPv6) try direct UDP hole punching first. Once connected, gameplay traffic goes straight peer-to-peer and the server is out of the loop.
4. If punching fails after ~2.5s (or for mixed IPv4/IPv6 pairs), traffic transparently falls back to the authenticated UDP relay on the same server. If families match, it keeps probing in the background for 20s and upgrades to direct P2P if a path opens up.
5. Control packets (`CREATE_ROOM`, `JOIN_ROOM`, `LIST_ROOMS`, `PEER_JOINED`) use simple retry/idempotency/ACK over UDP so there's no second TCP port to open.

The relay is not an open forwarder: packets need a valid 128-bit session token, clients can only relay to their room's host, datagrams are capped at 1400 bytes, and there are per-IP, per-room, global BPS, and 30-day egress limits.

## Layout

- `server/` - Rust server (`std` only, builds with Rust 1.75+)
- `client/` - C11 static library (`coopnet.h` + 3-6 tiny `.c` files) and header-only C++17 wrapper (`coopnet.hpp`), built with CMake (tested on Linux, macOS ARM64, Windows x86/x64 via MinGW-w64; WinSock2 + WinHTTP)
- `deploy/` - `Dockerfile`, `systemd` unit, and optional endpoint sync scripts
- `docs/` - wire protocol (`protocol.md`) and VM deployment notes (`deployment.md`)

## Building the server

```sh
cd server
cargo test
cargo build --release
```

Run it:

```sh
./target/release/coop-forwarder --bind [::]:27800
```

It binds dual-stack `[::]:27800` by default (falls back to `0.0.0.0:27800` if IPv6 isn't enabled). Pass `--help` to see room caps, idle timeouts, rate limits, and egress caps.

### Optional signed DHT announcements (BEP 44)

If you want clients to still find your server even if a DNS name or discovery URL disappears later, generate an Ed25519 seed once and pass it on startup:

```sh
coop-forwarder --dht-keygen /etc/coop-forwarder/dht.key
# prints the 64-hex public key to embed in your client

coop-forwarder --bind [::]:27800 \
  --dht-key /etc/coop-forwarder/dht.key \
  --dht-advertise <YOUR_PUBLIC_IP>:27800
```

The server publishes a signed mutable item (`{"host":"...","port":...}`) to the Mainline BitTorrent DHT every 45 minutes using the Unix timestamp as `seq`. Even if it stays offline for months, starting it again with the same seed makes it discoverable again under the same public key.

## Building & using the client

```sh
cmake -S client -B client/build
cmake --build client/build
ctest --test-dir client/build --output-on-failure
```

Pass `-DCOOPNET_BUILD_TESTS=OFF` if you don't have the server binary built locally.

In a C mod (Windows needs `ws2_32` and `winhttp`):

```c
coopnet_config_t cfg;
coopnet_config_init(&cfg);
cfg.server_host = "your-server.example";
cfg.server_port = 27800;
cfg.game_id = "my-coop-mod";

coopnet_client_t *net = coopnet_create(&cfg);
coopnet_create_room(net, 4, true, "My Room", "map=intro");

// inside your game loop:
coopnet_tick(net);
```

In C++17, `#include "coopnet.hpp"` gives you `CoopNetTransport` as a small RAII wrapper.

### Endpoint discovery cascade

If you don't want to hardcode a single IP forever, `coopnet_resolve_endpoint()` checks three sources in order:

1. Local override file (e.g. `coopnet_endpoint.txt` with `host:port` or `[ipv6]:port`) so players can always point mods at a self-hosted server.
2. An HTTPS JSON file (like a static `endpoints.json` on GitHub or a CDN).
3. Signed Mainline DHT lookup (`BEP 44`) using your Ed25519 public key.

## Self-hosting

See `docs/deployment.md` for `systemd`, Docker, firewall (`UDP 27800`), `journald` limits, and optional `endpoints.json` syncing via a repo-scoped deploy key.

## License

GPL-3.0
