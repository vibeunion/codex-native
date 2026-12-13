FROM rust:1.86-slim-bookworm AS builder
WORKDIR /app
COPY . .
RUN cargo build --release -p cnx-relayd

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
    && useradd -m -u 10001 relayd \
    && mkdir -p /data && chown relayd:relayd /data
COPY --from=builder /app/target/release/cnx-relayd /usr/local/bin/cnx-relayd
USER relayd
WORKDIR /data
ENV RELAY_BIND_ADDR=0.0.0.0:8790
ENV RELAY_DB_PATH=/data/cnx-relayd.db
ENV RELAY_WAL_FLUSH_SECS=10
ENV RUST_LOG=info
EXPOSE 8790
ENTRYPOINT ["/usr/local/bin/cnx-relayd"]
