# `cnx-relayd` — Zero-Knowledge E2EE Blind Relay & Billing Daemon

`cnx-relayd` is a single-binary, embedded-SQLite-WAL WebSocket blind relay and license metering service for **Codex Native Mobile Remote Control**. A single 2 vCPU / 2 GB cloud node behind Nginx or Caddy TLS can sustain thousands of active E2EE subscriptions.

## Core Architecture

1. **Zero-Trust Fragment-Only Master Key (`K`)**:
   - Codex Native Desktop persists a 256-bit random master key locally at `~/.codex-native/relay_e2ee.key` (`0600`).
   - Pairing QR codes encode `#room={fixed_room}&k={K_base64url}&pair={pin}` in the URL fragment, which per RFC 3986 is never sent to `cnx-relayd`.
   - Mobile browsers extract `K` into `localStorage`, scrub the URL bar via `history.replaceState`, and communicate using WebCrypto `crypto.subtle` (`AES-GCM`, `12B Nonce || Ciphertext || 16B Tag`).
2. **Hashed `cnxp_{key_id}_{secret}` Ledger & 10-Second Batch WAL Flush**:
   - SQLite `licenses` table stores only `SHA-256(secret)`, plan `tier` (`trial` / `pro` / `team`), fixed `room_slug`, `monthly_quota_bytes`, `used_bytes`, `max_frame_bytes`, `expires_at`, and concurrency limits.
   - Relayed frame bytes are accumulated in lock-free `AtomicU64` counters and batch-flushed to SQLite WAL every 10 seconds.
   - Over-quota or oversized frames close immediately with RFC 6455 code **`4002`** (`Quota Exceeded`); expired subscriptions close with **`4003`** (`License Expired`).
3. **Payment Webhook Auto-Issuance & Renewal REST Endpoints**:
   - `POST /admin/v1/licenses/issue` (protected by `RELAY_ADMIN_TOKEN`): issues a new `cnxp_{key_id}_{secret}` key and returns `IssueLicenseResponse`.
   - `POST /admin/v1/licenses/renew` (protected by `RELAY_ADMIN_TOKEN`): renews or upgrades a license by `key_id`, `room_slug`, or payment `external_ref` in real time.
   - `GET /v1/quota` (authenticated by `cnxp_` license key): returns live `RelayQuotaSnapshot`.
