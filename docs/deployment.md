# Deployment Guide (Oracle Cloud Always Free ARM / Linux VM)

`coop-forwarder` is a single static Rust binary with **zero external dependencies**. Typical memory usage is **< 10 MB RAM**, making it ideal for an Always Free VM (e.g. Oracle Cloud `VM.Standard.A1.Flex` ARM64 or `e2-micro`).

## 1. Build the Server Binary

On the target VM (or cross-compiled for `aarch64-unknown-linux-gnu`):

```bash
cd server
cargo build --release
sudo cp target/release/coop-forwarder /usr/local/bin/coop-forwarder
sudo chmod 755 /usr/local/bin/coop-forwarder
```

## 2. Firewall Setup (Single UDP Port: `27800`)

Only **one UDP port** needs to be opened for both signaling/lobby and relay fallback.

### Oracle Cloud VCN Security List
Add an **Ingress Rule**:
- Source CIDR: `0.0.0.0/0` (and `::/0` if IPv6 is enabled on your VCN)
- IP Protocol: `UDP`
- Destination Port Range: `27800`

### Linux Host Firewall (`ufw` or `iptables`)
Using `ufw`:
```bash
sudo ufw allow 27800/udp
```

Or using `iptables` (Oracle Cloud Ubuntu images default to `iptables`):
```bash
sudo iptables -I INPUT 6 -m state --state NEW -p udp --dport 27800 -j ACCEPT
sudo ip6tables -I INPUT 6 -m state --state NEW -p udp --dport 27800 -j ACCEPT
sudo netfilter-persistent save
```

## 3. Run via `systemd` (Recommended)

```bash
sudo useradd -r -s /usr/sbin/nologin coopnet
sudo cp deploy/coop-forwarder.service /etc/systemd/system/coop-forwarder.service
sudo systemctl daemon-reload
sudo systemctl enable --now coop-forwarder
sudo systemctl status coop-forwarder
```

Logs:
```bash
journalctl -u coop-forwarder -f
```

## 4. Run via Docker (Alternative)

```bash
docker build -f deploy/Dockerfile -t coop-forwarder .
docker run -d --name coop-forwarder --restart unless-stopped \
  -p 27800:27800/udp \
  coop-forwarder
```

## 5. Configuration Options

Pass CLI flags or environment variables:
| Flag | Env Var | Default | Description |
|------|---------|---------|-------------|
| `--bind` | `COOP_BIND` | `[::]:27800` | Dual-stack bind address (falls back to `0.0.0.0:27800` if IPv6 is disabled) |
| `--max-rooms` | `COOP_MAX_ROOMS` | `1024` | Max concurrent rooms |
| `--max-rooms-per-ip` | `COOP_MAX_ROOMS_PER_IP` | `8` | Max rooms hosted from one IP |
| `--idle-timeout` | `COOP_IDLE_TIMEOUT` | `45` | Peer idle timeout in seconds |
| `--max-control-pps` | `COOP_MAX_CONTROL_PPS` | `30` | Control packets/sec limit per IP |
| `--max-relay-bps` | `COOP_MAX_RELAY_BPS` | `524288` | Relay bytes/sec limit per room (512 KB/s) |
| `--max-global-relay-bps` | `COOP_MAX_GLOBAL_RELAY_BPS` | `2500000` | Global relay bytes/sec cap (~20 Mbps) |
| `--max-monthly-relay-bytes` | `COOP_MAX_MONTHLY_RELAY_BYTES` | `8796093022208` | Hard 30-day relay byte cap (8 TiB, leaves buffer under OCI's 10 TB/month free egress) |

## 6. Traffic-Spike & Disk-Flood Protection

- **Zero disk writes:** `coop-forwarder` keeps all room/session state in RAM and never writes log files or packet dumps to disk.
- **Global relay caps:** `--max-global-relay-bps` caps burst/sustained relay throughput and `--max-monthly-relay-bytes` enforces a hard 30-day egress ceiling (default `8 TiB`, below OCI Always Free's `10 TB/month`). When hit, only `RELAY_DATA` is dropped; signaling and `DirectP2P` stay online.
- **Throttled error logs:** Socket errors are rate-limited to at most once every 30 s inside the binary, and `deploy/coop-forwarder.service` additionally sets `LogRateLimitIntervalSec=30s` / `LogRateLimitBurst=20`.
- **Hard `journald` cap on the VM:** To guarantee system logs can never fill the boot volume, add to `/etc/systemd/journald.conf`:
  ```ini
  SystemMaxUse=100M
  MaxRetentionSec=14day
  ```
  Then run `sudo systemctl restart systemd-journald`.

## 7. Integrating the Client Library in Your Mods

- **C mods (*Rayman*, *The Cat in the Hat*):** Add `client/include/coopnet.h` and the 3 files in `client/src/` (`coopnet_socket.c`, `coopnet_proto.c`, `coopnet_client.c`) directly to your project (or link the `coopnet` CMake target). Link `ws2_32` on Windows.
- **C++17 mods (`prey-coop`):** Same as above, plus `#include "coopnet.hpp"` for the RAII `CoopNetTransport` wrapper.
- **32-bit & 64-bit:** The C11 core avoids STL/CRT ABI issues and compiles cleanly with MSVC x86/x64, MinGW, GCC, and Clang.
