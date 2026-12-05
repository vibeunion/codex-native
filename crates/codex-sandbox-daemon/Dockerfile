FROM rust:1.86-slim-bookworm AS builder
WORKDIR /app
COPY . .
RUN cargo build --release -p codex-sandbox-daemon

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends git docker.io ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/codex-sandbox-daemon /usr/local/bin/codex-sandbox-daemon
ENV SANDBOX_BIND_ADDR=0.0.0.0:7433
ENV SANDBOX_RUNTIME=docker
ENV SANDBOX_DATA_DIR=/var/lib/codex-sandbox
EXPOSE 7433
ENTRYPOINT ["/usr/local/bin/codex-sandbox-daemon"]
