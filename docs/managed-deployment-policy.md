# Managed Deployment Policy (`agent-policy/v1`)

Codex Native supports a personal **Standalone** mode and an enterprise
**ManagedGateway** mode backed by Elygate (or any compatible control plane).
The deployment policy is the single source of truth for model routing, network
egress, MCP trust, DLP enforcement, audit upload, and offline grace.

This document describes the implemented protocol/state machine and operator
configuration.

## Modes and profiles

- `Standalone` (default): no control-plane dependency. Direct provider config,
  local models, local/remote MCP, and user-controlled settings remain available.
- `ManagedGateway`: signed policy is required. Model requests are routed through
  the gateway base URL with short-lived gateway credentials; public provider,
  update, marketplace, and telemetry endpoints can be disabled; network, MCP,
  and security settings can be locked.
- `OfflineBundle`: reserved deployment profile for air-gapped distributions;
  `NetworkMode::AirGapped` already blocks all public egress in the same kernel.
- Profiles are policy presets, not separate binaries: `personal`,
  `enterprise` (Intranet), and air-gapped Intranet.

Build features are orthogonal and never weaken security semantics:
`codex-harness`, `cnx-native`, `nsh-ui`, plus the default-on `elygate`
marker used to compose managed builds (for example
`--no-default-features --features cnx-only,elygate`).

## Policy file, signing, and trust

- Explicit file: `CODEX_NATIVE_MANAGED_POLICY=/path/to/managed-policy.json`
- Platform defaults:
  - macOS: `/Library/Application Support/codex-native/managed-policy.json`
  - Windows: `%ProgramData%\codex-native\managed-policy.json`
  - Linux: `/etc/codex-native/managed-policy.json`
- If the configured/default file exists, the app enters managed mode. Any missing
  key, bad schema, invalid signature, or expired policy fails closed. If no file
  exists and no explicit path is set, the app stays in Standalone mode.
- Trusted keys: `CODEX_NATIVE_POLICY_PUBLIC_KEYS="k1:<base64-or-hex-ed25519-public-key>,k2:..."`.
- Canonical signature input: `agent-policy/v1\0` followed by the compact JSON
  serialization of the `policy` object. Signature format: Ed25519, base64 or hex,
  optionally prefixed with `ed25519:`.
- Policy version escalation is monotonic by `issued_at_ms`; a lower value is
  rejected as `PolicyRollback` and locks the client.
- Audit signing key: `CODEX_NATIVE_AUDIT_SIGNING_KEY` (32-byte Ed25519 seed, hex or
  base64) and optional `CODEX_NATIVE_AUDIT_KEY_ID`. Receipts use the same key.

Minimal signed envelope:

```json
{
  "schema_version": 1,
  "key_id": "k1",
  "issued_at_ms": 1760000000000,
  "signature": "<base64-ed25519-signature>",
  "policy": {
    "schema_version": 1,
    "mode": "managed_gateway",
    "managed": true,
    "profile_id": "enterprise",
    "tenant_id": "tenant-a",
    "device_id": "device-123",
    "policy_version": "v7",
    "issued_at_ms": 1760000000000,
    "expires_at_ms": 1762592000000,
    "offline_grace_seconds": 86400,
    "gateway": {
      "base_url": "https://gateway.corp.example.com/v1",
      "mcp_url": "https://gateway.corp.example.com/mcp/team",
      "policy_url": "https://gateway.corp.example.com/api/agent/policy",
      "audit_url": "https://gateway.corp.example.com/api/audit/events",
      "auth_mode": "bearer",
      "allow_public_providers": false,
      "allow_public_updates": false,
      "allow_public_marketplace": false,
      "allow_telemetry": false,
      "request_timeout_secs": 60
    },
    "network": {
      "mode": "intranet",
      "allow_loopback": true,
      "allow_public_endpoints": false,
      "restrict_to_allow_hosts": true,
      "allow_hosts": ["git.corp.example.com", "*.corp.example.com"],
      "allow_cidrs": ["10.0.0.0/8"]
    },
    "models": {
      "allow_direct_public": false,
      "allow_local_models": false,
      "allowlist": ["qwen3-coder", "deepseek-v4.1-flash"]
    },
    "mcp": {
      "allow_remote_mcp": true,
      "allow_local_mcp": false,
      "allowlist": ["team-tools"],
      "tool_allowlist": ["team-tools::search"],
      "denied_argument_substrings": ["password", "private key"],
      "require_schema_pin": true,
      "result_dlp": true,
      "max_approval_ttl_secs": 900
    },
    "security": {
      "force_dlp": true,
      "allow_user_disable_dlp": false,
      "require_approval_for_high_risk": true,
      "sandbox_profile": "strict"
    },
    "lifecycle": {
      "update_channel": "internal_server",
      "update_base_url": "",
      "offline_cache_allowed": true,
      "allow_high_risk_offline": false
    },
    "locked_fields": ["network", "models", "gateway", "security"]
  }
}
```

## Elygate control-plane contract

`cnx-providers::ControlPlaneAdapter` supports:

- `StandaloneAdapter`: no server; returns the Standalone policy and treats audit
  upload as a local no-op.
- `PolicyFileAdapter`: loads signed policy from disk (used by default managed mode).
- `ElygateAdapter`: gateway HTTP adapter with endpoints:
  - `GET {base}/v1/models` (or `{base}/models` when base already ends in `/v1`)
  - `GET {policy_url}` or `GET {base}/api/agent/policy`
  - `POST {audit_url}` or `POST {base}/api/audit/events`

Elygate requests carry:

- `Authorization: Bearer <short-lived gateway token>`
- `x-cnx-policy-version`, `x-cnx-protocol: agent-policy/v1`
- `x-cnx-tenant-id`, `x-cnx-device-id` when set by policy
- `x-cnx-mcp-url` on model calls when the policy declares a gateway MCP URL
- `Idempotency-Key: <audit envelope id>` on audit upload

Remote MCP servers with an empty URL are routed to `gateway.mcp_url`; the
gateway bearer token is injected into their `Authorization` header.

## Fail-closed matrix

All new paths consult `DeploymentPolicyStore::effective_state(now_ms)` or the
shared provider gate. Verification failures lock the client until a valid policy
is loaded.

| Path | Guard |
| --- | --- |
| Policy file / gateway policy | Schema check, Ed25519 verify with trusted key, expiry + offline grace, rollback check |
| Model request (`LlmClient`) | Locked/expired check, model allowlist, gateway endpoint rewrite, short-lived token, trace headers |
| Model catalog fetch (`/v1/models`) | Same gateway endpoint/token/lock checks |
| Tool execution (`evaluate_tool_policy*`) | Locked -> deny all; offline grace -> read-only tools only unless `allow_high_risk_offline` |
| Shell/sandbox egress (`DomainFilterProxy`) | Managed `NetworkPolicy`, host allowlist, resolved-IP evaluation, IP pinning; locked -> deny all |
| Web/KB fetch (`validate_public_http_url`, `fetch_public_url_guarded`) | `UntrustedModel` trust: SSRF guard, DNS resolution policy + `resolve_to_addrs` pinning on every redirect hop |
| MCP connect/call | Local vs remote split, server/tool allowlist, blocked argument substrings, schema pin, gateway route, result DLP |
| DLP | `force_dlp` forces outbound DLP and redacts managed tool results before history/audit |
| Update checks | Public GitHub update checks blocked when `allow_public_updates=false` or channel is not `public_github` |
| Audit | Signed hash-chained local outbox, DLP redaction, bounded capacity (`AuditOutboxFull` fails closed), idempotent upload |
| Settings UI | Managed status card; locked network/DLP controls reject edits and show an inline error |

## Network model

`NetworkPolicy` distinguishes `TrustedConfig` endpoints (explicitly configured by
the administrator/user) from `UntrustedModel` URLs (model output, fetched docs,
KB ingestion).

- Self-resolved intranet domains are never classified by suffix alone.
  Evaluation order: explicit `allow_hosts` -> runtime system DNS -> IP zone/CIDR
  classification -> connection uses only the returned allowed IPs (pinning).
- Standard mode preserves public web access while blocking private/loopback
  targets for untrusted URLs.
- Intranet mode requires declared hosts; private/CIDR addresses are allowed only
  when policy permits them, and public endpoints require
  `allow_public_endpoints=true` plus an allowlisted host.
- Air-gapped mode blocks public endpoints even if `allow_public_endpoints` is
  set. Loopback and internal access can be restricted independently.
- CIDR/zone parsing covers IPv4/IPv6, IPv4-mapped IPv6, CGNAT, link-local,
  ULA, documentation/benchmark/reserved ranges (treated as forbidden).

## Offline cache, grace, and replay protection

- `PolicyCacheStore` stores the last verified signed policy atomically
  (`~/.codex-native/deployment-policy-cache.json`). Loads re-verify signature and
  expiry; saves reject a lower `issued_at_ms` with `PolicyRollback`.
- `DeploymentPolicyStore::effective_state` returns `Active`, `OfflineGrace`, or
  `Locked(kind)`. During offline grace, outbound model/MCP calls are denied
  unless `lifecycle.allow_high_risk_offline=true`; tool policy permits only
  read-only tools otherwise.
- Gateway network failures keep a previously verified signed policy in offline
  grace rather than bypassing the policy.
- Audit envelopes carry a monotonically increasing `sequence`, previous hash,
  entry hash, optional Ed25519 signature, and stable idempotency key. The local
  outbox is hash-chained and rejects tampering when verified.
- Approval receipts are signed records with bounded TTL
  (`<= mcp.max_approval_ttl_secs`, capped at 900 seconds), args digest, optional
  schema digest, and expiry verification.

## MCP governance

- Tool schema digests are canonical JSON SHA-256 digests. With
  `require_schema_pin=true`, a changed tool schema for the same exposed tool name
  is rejected.
- `denied_argument_substrings` blocks calls whose serialized arguments contain a
  configured pattern.
- Managed tool results are DLP-redacted before being persisted into session
  history or audit summaries.
- Approval receipts are issued when a user approves a tool call
  (`allow_once`, `allow_for_session`, `allow_all_for_session`, `allow_with_rule`).

## Desktop behavior

- Startup initializes the host policy store before preferences are applied.
- Managed policy forces DLP on, forces sandbox network off in air-gapped mode,
  and applies the policy host allowlist to sandbox/domain settings.
- Settings -> Sync & Advanced shows the **Managed Deployment Policy** card with
  mode, policy version, tenant, gateway URL, pending audit count, lock reason,
  and a **Reload policy** action.
- Background jobs flush the signed audit outbox every 30 seconds when managed.

## Configuration summary

| Variable | Purpose |
| --- | --- |
| `CODEX_NATIVE_MANAGED_POLICY` | Path to signed managed policy JSON |
| `CODEX_NATIVE_POLICY_PUBLIC_KEYS` | Comma-separated `key_id:<base64-or-hex-key>` trust store |
| `CODEX_NATIVE_AUDIT_SIGNING_KEY` | Ed25519 seed for audit receipts/outbox signatures |
| `CODEX_NATIVE_AUDIT_KEY_ID` | Optional key id for audit signatures |
| `CODEX_NATIVE_CNX_ONLY` / `CODEX_NATIVE_PACKAGE_VARIANT=cnx-only` | CNX-only packaging (orthogonal to managed mode) |

## Code map

- `crates/cnx-protocol/src/deployment.rs`: policy DTOs, network/IP classification,
  host/CIDR evaluation, fail-closed actions, audit envelope schema.
- `crates/cnx-providers/src/control_plane.rs`: `ControlPlaneAdapter`,
  `StandaloneAdapter`, `ElygateAdapter`, active gateway gate and request rewrite.
- `crates/cnx-providers/src/proxy.rs`: guarded public URL fetch with policy IP
  pinning.
- `crates/cnx-policy/src/deployment.rs`: policy verification, trust store, file
  adapter, runtime policy store, signed audit outbox, offline policy cache.
- `crates/cnx-policy/src/receipts.rs`: signed tool approval receipts.
- `crates/cnx-policy/src/runtime.rs`: tool policy fail-closed gate.
- `crates/cnx-mcp/src/policy.rs`: MCP policy split, gateway routing, call filters,
  schema pinning, result DLP.
- `crates/cnx-sandbox/src/network_guard.rs`: policy-aware sandbox proxy with IP
  pinning.
- `crates/cnx-app/src/deployment.rs`: host initialization re-exports.
- `crates/cnx-desktop/src/settings/deployment.rs`: managed status UI and reload.

