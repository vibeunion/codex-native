# codex-sandbox-daemon (Self-Hosted Remote Sandbox Server)

Standalone server binary and Docker Compose deployment that pairs with the optional **Remote Sandbox Client Plugin** in Codex Native.

## Quick Start (Self-Hosted Server)

```bash
export SANDBOX_BEARER_TOKEN="$(openssl rand -hex 24)"
docker compose up -d
```

Or run directly on a Linux/macOS host:

```bash
SANDBOX_BEARER_TOKEN="my-secret" SANDBOX_RUNTIME=local cargo run -p codex-sandbox-daemon
```

## Client Connection

In Codex Native:
1. Go to **Settings → Agent Capabilities → Optional Plugins & Remote Sandbox**.
2. Click **Install Plugin** on *Remote Sandbox Client Plugin*.
3. Enter your server URL (e.g. `https://sandbox.yourdomain.com` or `http://127.0.0.1:7433`) and `SANDBOX_BEARER_TOKEN`.
4. Create a **Remote Sandbox** thread from the sidebar `+` menu.
