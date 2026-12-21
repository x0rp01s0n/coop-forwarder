# syntax=docker/dockerfile:1
FROM rust:1.82-slim AS builder
WORKDIR /app/server
COPY server/Cargo.toml ./
COPY server/src ./src
RUN cargo build --release

FROM debian:bookworm-slim
RUN useradd -r -s /usr/sbin/nologin coopnet
COPY --from=builder /app/server/target/release/coop-forwarder /usr/local/bin/coop-forwarder
USER coopnet
EXPOSE 27800/udp
ENTRYPOINT ["/usr/local/bin/coop-forwarder"]
CMD ["--bind", "[::]:27800"]
