//! Embedded SQLite WAL license ledger & non-blocking atomic traffic meter for `cnx-relayd`.
//!
//! - Stores only SHA-256 hashes of `cnxp_{key_id}_{secret}` secrets in SQLite WAL (`licenses` table).
//! - Accumulates relayed encrypted frame bytes in lock-free `AtomicU64` counters in memory and
//!   batch-flushes deltas to SQLite WAL every 10 seconds (zero per-frame disk I/O blocking).

use anyhow::{bail, Context, Result};
use cnx_protocol::relay_api::{
    parse_cnxp_license_key, IssueLicenseRequest, IssueLicenseResponse, RelayQuotaSnapshot,
    RelayTier, RenewLicenseRequest, RenewLicenseResponse,
};
use rand::RngExt as _;
use rusqlite::{params, Connection, OptionalExtension as _};
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn utc_day_key(now_secs: u64) -> String {
    // Civil day index (epoch_day) + YYYY-MM-DD via Howard Hinnant's algorithm
    let z = (now_secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

pub fn sha256_hex(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut diff = ab.len() ^ bb.len();
    for i in 0..ab.len().max(bb.len()) {
        let x = *ab.get(i).unwrap_or(&0);
        let y = *bb.get(i).unwrap_or(&0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

fn random_token(len: usize, lowercase_only: bool) -> String {
    const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    const MIXED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let alphabet = if lowercase_only { LOWER } else { MIXED };
    let mut rng = rand::rng();
    (0..len)
        .map(|_| {
            let idx = rng.random_range(0..alphabet.len());
            alphabet[idx] as char
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeterChargeVerdict {
    Allowed {
        total_used_bytes: u64,
    },
    FrameTooLarge {
        frame_bytes: usize,
        max_frame_bytes: usize,
    },
    QuotaExceeded {
        used_bytes: u64,
        monthly_quota_bytes: u64,
    },
    LicenseExpired,
}

/// Lock-free in-memory runtime meter for an active license.
pub struct LiveLicenseMeter {
    pub key_id: String,
    pub room_slug: String,
    secret_sha256: RwLock<String>,
    tier: RwLock<RelayTier>,
    pub monthly_quota_bytes: AtomicU64,
    pub flushed_used_bytes: AtomicU64,
    pub unflushed_delta_bytes: AtomicU64,
    pub max_frame_bytes: AtomicUsize,
    pub expires_at: AtomicU64,
    pub max_hosts: AtomicU32,
    pub max_clients: AtomicU32,
    pub disabled: AtomicBool,
    pub active_hosts: AtomicU32,
    pub active_clients: AtomicU32,
}

impl LiveLicenseMeter {
    pub fn total_used_bytes(&self) -> u64 {
        self.flushed_used_bytes
            .load(Ordering::Acquire)
            .saturating_add(self.unflushed_delta_bytes.load(Ordering::Acquire))
    }

    pub fn verify_secret(&self, raw_secret: &str) -> bool {
        let candidate = sha256_hex(raw_secret);
        let guard = self.secret_sha256.read().unwrap_or_else(|e| e.into_inner());
        constant_time_eq(&guard, &candidate)
    }

    pub fn is_expired_or_disabled(&self, now_secs: u64) -> bool {
        if self.disabled.load(Ordering::Acquire) {
            return true;
        }
        let exp = self.expires_at.load(Ordering::Acquire);
        exp > 0 && now_secs >= exp
    }

    pub fn snapshot(&self) -> RelayQuotaSnapshot {
        let tier = *self.tier.read().unwrap_or_else(|e| e.into_inner());
        RelayQuotaSnapshot {
            key_id: self.key_id.clone(),
            tier,
            room_slug: self.room_slug.clone(),
            monthly_quota_bytes: self.monthly_quota_bytes.load(Ordering::Acquire),
            used_bytes: self.total_used_bytes(),
            max_frame_bytes: self.max_frame_bytes.load(Ordering::Acquire),
            expires_at: self.expires_at.load(Ordering::Acquire),
            max_hosts: self.max_hosts.load(Ordering::Acquire),
            max_clients: self.max_clients.load(Ordering::Acquire),
        }
    }

    /// Atomically checks expiration, per-frame size ceiling, and monthly byte quota, deducting
    /// `frame_bytes` in memory with zero disk I/O.
    pub fn try_charge_frame(&self, frame_bytes: usize, now_secs: u64) -> MeterChargeVerdict {
        if self.is_expired_or_disabled(now_secs) {
            return MeterChargeVerdict::LicenseExpired;
        }
        let max_frame = self.max_frame_bytes.load(Ordering::Acquire);
        if frame_bytes > max_frame {
            return MeterChargeVerdict::FrameTooLarge {
                frame_bytes,
                max_frame_bytes: max_frame,
            };
        }
        let quota = self.monthly_quota_bytes.load(Ordering::Acquire);
        let flushed = self.flushed_used_bytes.load(Ordering::Acquire);
        let charge = frame_bytes as u64;

        loop {
            let cur_delta = self.unflushed_delta_bytes.load(Ordering::Acquire);
            let projected = flushed.saturating_add(cur_delta).saturating_add(charge);
            if projected > quota {
                return MeterChargeVerdict::QuotaExceeded {
                    used_bytes: flushed.saturating_add(cur_delta),
                    monthly_quota_bytes: quota,
                };
            }
            if self
                .unflushed_delta_bytes
                .compare_exchange_weak(
                    cur_delta,
                    cur_delta.saturating_add(charge),
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
            {
                return MeterChargeVerdict::Allowed {
                    total_used_bytes: projected,
                };
            }
        }
    }

    pub fn try_acquire_host_slot(self: &Arc<Self>) -> Option<HostSlotGuard> {
        let cap = self.max_hosts.load(Ordering::Acquire).max(1);
        loop {
            let cur = self.active_hosts.load(Ordering::Acquire);
            if cur >= cap {
                return None;
            }
            if self
                .active_hosts
                .compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Some(HostSlotGuard {
                    meter: Arc::clone(self),
                });
            }
        }
    }

    pub fn try_acquire_client_slot(self: &Arc<Self>) -> Option<ClientSlotGuard> {
        let cap = self.max_clients.load(Ordering::Acquire).max(1);
        loop {
            let cur = self.active_clients.load(Ordering::Acquire);
            if cur >= cap {
                return None;
            }
            if self
                .active_clients
                .compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Some(ClientSlotGuard {
                    meter: Arc::clone(self),
                });
            }
        }
    }
}

pub struct HostSlotGuard {
    meter: Arc<LiveLicenseMeter>,
}

impl Drop for HostSlotGuard {
    fn drop(&mut self) {
        self.meter.active_hosts.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct ClientSlotGuard {
    meter: Arc<LiveLicenseMeter>,
}

impl Drop for ClientSlotGuard {
    fn drop(&mut self) {
        self.meter.active_clients.fetch_sub(1, Ordering::AcqRel);
    }
}

struct DbLicenseRow {
    key_id: String,
    secret_sha256: String,
    tier: RelayTier,
    room_slug: String,
    monthly_quota_bytes: u64,
    used_bytes: u64,
    max_frame_bytes: usize,
    expires_at: u64,
    max_hosts: u32,
    max_clients: u32,
    disabled: bool,
}

pub struct LicenseLedger {
    conn: Mutex<Connection>,
    by_key_id: RwLock<HashMap<String, Arc<LiveLicenseMeter>>>,
    by_room_slug: RwLock<HashMap<String, Arc<LiveLicenseMeter>>>,
}

impl LicenseLedger {
    pub fn open(db_path: &Path) -> Result<Arc<Self>> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open SQLite ledger at {}", db_path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS licenses (
                 key_id TEXT PRIMARY KEY,
                 secret_sha256 TEXT NOT NULL,
                 tier TEXT NOT NULL,
                 room_slug TEXT NOT NULL UNIQUE,
                 monthly_quota_bytes INTEGER NOT NULL,
                 used_bytes INTEGER NOT NULL DEFAULT 0,
                 max_frame_bytes INTEGER NOT NULL,
                 expires_at INTEGER NOT NULL,
                 max_hosts INTEGER NOT NULL DEFAULT 2,
                 max_clients INTEGER NOT NULL DEFAULT 4,
                 external_ref TEXT,
                 disabled INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_licenses_room_slug ON licenses(room_slug);
             CREATE INDEX IF NOT EXISTS idx_licenses_external_ref ON licenses(external_ref);
             CREATE TABLE IF NOT EXISTS usage_daily (
                 key_id TEXT NOT NULL,
                 day_utc TEXT NOT NULL,
                 relayed_bytes INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (key_id, day_utc)
             );",
        )?;

        let ledger = Arc::new(Self {
            conn: Mutex::new(conn),
            by_key_id: RwLock::new(HashMap::new()),
            by_room_slug: RwLock::new(HashMap::new()),
        });
        ledger.preload_all_licenses()?;
        Ok(ledger)
    }

    fn preload_all_licenses(&self) -> Result<()> {
        let rows: Vec<DbLicenseRow> = {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = conn.prepare(
                "SELECT key_id, secret_sha256, tier, room_slug, monthly_quota_bytes, used_bytes,
                        max_frame_bytes, expires_at, max_hosts, max_clients, disabled
                 FROM licenses",
            )?;
            let mapped = stmt.query_map([], |row| {
                let tier_str: String = row.get(2)?;
                let quota_i64: i64 = row.get(4)?;
                let used_i64: i64 = row.get(5)?;
                let frame_i64: i64 = row.get(6)?;
                let exp_i64: i64 = row.get(7)?;
                let hosts_i64: i64 = row.get(8)?;
                let clients_i64: i64 = row.get(9)?;
                let disabled_i64: i64 = row.get(10)?;
                Ok(DbLicenseRow {
                    key_id: row.get(0)?,
                    secret_sha256: row.get(1)?,
                    tier: RelayTier::from_str_lossy(&tier_str),
                    room_slug: row.get(3)?,
                    monthly_quota_bytes: quota_i64.max(0) as u64,
                    used_bytes: used_i64.max(0) as u64,
                    max_frame_bytes: frame_i64.max(1024) as usize,
                    expires_at: exp_i64.max(0) as u64,
                    max_hosts: hosts_i64.max(1) as u32,
                    max_clients: clients_i64.max(1) as u32,
                    disabled: disabled_i64 != 0,
                })
            })?;
            let mut out = Vec::new();
            for r in mapped {
                out.push(r?);
            }
            out
        };

        let mut by_key = self.by_key_id.write().unwrap_or_else(|e| e.into_inner());
        let mut by_room = self.by_room_slug.write().unwrap_or_else(|e| e.into_inner());
        for row in rows {
            let meter = Arc::new(LiveLicenseMeter {
                key_id: row.key_id.clone(),
                room_slug: row.room_slug.clone(),
                secret_sha256: RwLock::new(row.secret_sha256),
                tier: RwLock::new(row.tier),
                monthly_quota_bytes: AtomicU64::new(row.monthly_quota_bytes),
                flushed_used_bytes: AtomicU64::new(row.used_bytes),
                unflushed_delta_bytes: AtomicU64::new(0),
                max_frame_bytes: AtomicUsize::new(row.max_frame_bytes),
                expires_at: AtomicU64::new(row.expires_at),
                max_hosts: AtomicU32::new(row.max_hosts),
                max_clients: AtomicU32::new(row.max_clients),
                disabled: AtomicBool::new(row.disabled),
                active_hosts: AtomicU32::new(0),
                active_clients: AtomicU32::new(0),
            });
            by_key.insert(row.key_id, Arc::clone(&meter));
            by_room.insert(row.room_slug, meter);
        }
        Ok(())
    }

    /// Issues a brand-new `cnxp_{key_id}_{secret}` license key and persists its SHA-256 hash.
    pub fn issue_license(&self, req: IssueLicenseRequest) -> Result<IssueLicenseResponse> {
        let now = unix_now_secs();
        let tier = req.tier;
        let key_id = random_token(10, true);
        let secret = random_token(32, false);
        let license_key = format!("cnxp_{key_id}_{secret}");
        let secret_sha256 = sha256_hex(&secret);

        let room_slug = match req
            .room_slug
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(custom) => {
                anyhow::ensure!(
                    custom.len() >= 3
                        && custom.len() <= 48
                        && custom
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                    "Invalid room_slug '{custom}' (expected 3..=48 alphanumeric/-/_ chars)"
                );
                custom.to_string()
            }
            None => format!("rm-{}", random_token(12, true)),
        };

        let duration_days = req.duration_days.unwrap_or(30).max(1);
        let expires_at = req
            .expires_at
            .unwrap_or_else(|| now.saturating_add(u64::from(duration_days) * 86_400));
        let monthly_quota_bytes = req
            .monthly_quota_bytes
            .unwrap_or_else(|| tier.default_monthly_quota_bytes());
        let max_frame_bytes = req
            .max_frame_bytes
            .unwrap_or_else(|| tier.default_max_frame_bytes());
        let max_hosts = req
            .max_hosts
            .unwrap_or_else(|| tier.default_max_hosts())
            .max(1);
        let max_clients = req
            .max_clients
            .unwrap_or_else(|| tier.default_max_clients())
            .max(1);

        {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            conn.execute(
                "INSERT INTO licenses (
                    key_id, secret_sha256, tier, room_slug, monthly_quota_bytes, used_bytes,
                    max_frame_bytes, expires_at, max_hosts, max_clients, external_ref, disabled,
                    created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?8, ?9, ?10, 0, ?11, ?11)",
                params![
                    &key_id,
                    &secret_sha256,
                    tier.as_str(),
                    &room_slug,
                    monthly_quota_bytes as i64,
                    max_frame_bytes as i64,
                    expires_at as i64,
                    i64::from(max_hosts),
                    i64::from(max_clients),
                    req.external_ref.as_deref(),
                    now as i64,
                ],
            )
            .context("Failed to insert issued license into SQLite")?;
        }

        let meter = Arc::new(LiveLicenseMeter {
            key_id: key_id.clone(),
            room_slug: room_slug.clone(),
            secret_sha256: RwLock::new(secret_sha256),
            tier: RwLock::new(tier),
            monthly_quota_bytes: AtomicU64::new(monthly_quota_bytes),
            flushed_used_bytes: AtomicU64::new(0),
            unflushed_delta_bytes: AtomicU64::new(0),
            max_frame_bytes: AtomicUsize::new(max_frame_bytes),
            expires_at: AtomicU64::new(expires_at),
            max_hosts: AtomicU32::new(max_hosts),
            max_clients: AtomicU32::new(max_clients),
            disabled: AtomicBool::new(false),
            active_hosts: AtomicU32::new(0),
            active_clients: AtomicU32::new(0),
        });
        let quota = meter.snapshot();
        self.by_key_id
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key_id, Arc::clone(&meter));
        self.by_room_slug
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(room_slug, meter);

        Ok(IssueLicenseResponse {
            license_key,
            quota,
            external_ref: req.external_ref,
        })
    }

    /// Renews or upgrades an existing license (lookup by `key_id`, `room_slug`, or `external_ref`),
    /// updating both SQLite WAL and the live in-memory `LiveLicenseMeter` within milliseconds.
    pub fn renew_license(&self, req: RenewLicenseRequest) -> Result<RenewLicenseResponse> {
        // Flush pending deltas first so DB and memory stay consistent across renewal/reset.
        let _ = self.flush_dirty_deltas_to_sqlite();

        let now = unix_now_secs();
        let target_key_id: String = {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(kid) = req
                .key_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                kid.to_string()
            } else if let Some(room) = req
                .room_slug
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                conn.query_row(
                    "SELECT key_id FROM licenses WHERE room_slug = ?1",
                    params![room],
                    |r| r.get(0),
                )
                .optional()?
                .with_context(|| format!("No license found for room_slug '{room}'"))?
            } else if let Some(ext) = req
                .external_ref
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                conn.query_row(
                    "SELECT key_id FROM licenses WHERE external_ref = ?1 ORDER BY created_at DESC LIMIT 1",
                    params![ext],
                    |r| r.get(0),
                )
                .optional()?
                .with_context(|| format!("No license found for external_ref '{ext}'"))?
            } else {
                bail!("renew requires at least one of key_id, room_slug, or external_ref");
            }
        };

        let meter = self
            .by_key_id
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&target_key_id)
            .cloned()
            .with_context(|| format!("License '{target_key_id}' not found"))?;

        let current_exp = meter.expires_at.load(Ordering::Acquire);
        let new_expires_at = match req.expires_at {
            Some(explicit) => explicit,
            None => {
                let add_days = req.add_days.unwrap_or(30).max(1);
                current_exp
                    .max(now)
                    .saturating_add(u64::from(add_days) * 86_400)
            }
        };

        let new_tier = match req.tier {
            Some(t) => {
                *meter.tier.write().unwrap_or_else(|e| e.into_inner()) = t;
                t
            }
            None => *meter.tier.read().unwrap_or_else(|e| e.into_inner()),
        };

        let new_quota = req.monthly_quota_bytes.unwrap_or_else(|| {
            if req.tier.is_some() {
                new_tier.default_monthly_quota_bytes()
            } else {
                meter.monthly_quota_bytes.load(Ordering::Acquire)
            }
        });
        let new_max_frame = req.max_frame_bytes.unwrap_or_else(|| {
            if req.tier.is_some() {
                new_tier.default_max_frame_bytes()
            } else {
                meter.max_frame_bytes.load(Ordering::Acquire)
            }
        });
        let new_max_hosts = if req.tier.is_some() {
            new_tier.default_max_hosts()
        } else {
            meter.max_hosts.load(Ordering::Acquire)
        };
        let new_max_clients = if req.tier.is_some() {
            new_tier.default_max_clients()
        } else {
            meter.max_clients.load(Ordering::Acquire)
        };

        if req.reset_used_bytes {
            meter.unflushed_delta_bytes.store(0, Ordering::Release);
            meter.flushed_used_bytes.store(0, Ordering::Release);
        }
        meter.expires_at.store(new_expires_at, Ordering::Release);
        meter
            .monthly_quota_bytes
            .store(new_quota, Ordering::Release);
        meter
            .max_frame_bytes
            .store(new_max_frame, Ordering::Release);
        meter.max_hosts.store(new_max_hosts, Ordering::Release);
        meter.max_clients.store(new_max_clients, Ordering::Release);
        meter.disabled.store(false, Ordering::Release);

        let used_after = meter.total_used_bytes();
        {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            conn.execute(
                "UPDATE licenses
                 SET tier = ?1,
                     monthly_quota_bytes = ?2,
                     used_bytes = ?3,
                     max_frame_bytes = ?4,
                     expires_at = ?5,
                     max_hosts = ?6,
                     max_clients = ?7,
                     disabled = 0,
                     updated_at = ?8
                 WHERE key_id = ?9",
                params![
                    new_tier.as_str(),
                    new_quota as i64,
                    used_after as i64,
                    new_max_frame as i64,
                    new_expires_at as i64,
                    i64::from(new_max_hosts),
                    i64::from(new_max_clients),
                    now as i64,
                    &target_key_id,
                ],
            )?;
        }

        Ok(RenewLicenseResponse {
            quota: meter.snapshot(),
        })
    }

    /// Authenticates `cnxp_{key_id}_{secret}` against the SHA-256 hash without returning errors
    /// on expired/exhausted keys (callers check `is_expired_or_disabled` / `remaining_bytes` to emit
    /// exact `4002` / `4003` close codes).
    pub fn authenticate_license_key(&self, raw_key: &str) -> Option<Arc<LiveLicenseMeter>> {
        let (key_id, secret) = parse_cnxp_license_key(raw_key)?;
        let meter = self
            .by_key_id
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(key_id)
            .cloned()?;
        if meter.verify_secret(secret) {
            Some(meter)
        } else {
            None
        }
    }

    pub fn lookup_by_room(&self, room_slug: &str) -> Option<Arc<LiveLicenseMeter>> {
        self.by_room_slug
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(room_slug.trim())
            .cloned()
    }

    /// Batch-flushes all non-zero in-memory `unflushed_delta_bytes` across active licenses into
    /// SQLite WAL inside a single `BEGIN IMMEDIATE ... COMMIT` transaction.
    /// Returns the number of licenses flushed in this batch.
    pub fn flush_dirty_deltas_to_sqlite(&self) -> Result<usize> {
        let meters: Vec<Arc<LiveLicenseMeter>> = self
            .by_key_id
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();

        let mut dirty: Vec<(Arc<LiveLicenseMeter>, u64)> = Vec::new();
        for m in meters {
            let delta = m.unflushed_delta_bytes.swap(0, Ordering::AcqRel);
            if delta > 0 {
                m.flushed_used_bytes.fetch_add(delta, Ordering::AcqRel);
                dirty.push((m, delta));
            }
        }
        if dirty.is_empty() {
            return Ok(0);
        }

        let now = unix_now_secs();
        let day = utc_day_key(now);
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        {
            let mut upd_lic = tx.prepare_cached(
                "UPDATE licenses
                 SET used_bytes = used_bytes + ?1, updated_at = ?2
                 WHERE key_id = ?3",
            )?;
            let mut upd_daily = tx.prepare_cached(
                "INSERT INTO usage_daily (key_id, day_utc, relayed_bytes)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key_id, day_utc) DO UPDATE SET
                 relayed_bytes = relayed_bytes + excluded.relayed_bytes",
            )?;
            for (m, delta) in &dirty {
                upd_lic.execute(params![*delta as i64, now as i64, &m.key_id])?;
                upd_daily.execute(params![&m.key_id, &day, *delta as i64])?;
            }
        }
        tx.commit()?;
        Ok(dirty.len())
    }

    /// Reads the persisted `used_bytes` directly from SQLite (for tests verifying WAL batch persistence).
    pub fn persisted_used_bytes_in_db(&self, key_id: &str) -> Result<u64> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let val: i64 = conn.query_row(
            "SELECT used_bytes FROM licenses WHERE key_id = ?1",
            params![key_id],
            |r| r.get(0),
        )?;
        Ok(val.max(0) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues_hashed_license_meters_atomically_flushes_to_wal_and_renews() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("relay_ledger.db");
        let ledger = LicenseLedger::open(&db_path).unwrap();

        let issued = ledger
            .issue_license(IssueLicenseRequest {
                tier: RelayTier::Trial,
                duration_days: Some(7),
                expires_at: None,
                room_slug: Some("rm-trial-demo".into()),
                monthly_quota_bytes: Some(2048),
                max_frame_bytes: Some(1024),
                max_hosts: Some(1),
                max_clients: Some(1),
                external_ref: Some("ord_wechat_001".into()),
            })
            .unwrap();
        assert!(issued.license_key.starts_with("cnxp_"));
        assert_eq!(issued.quota.room_slug, "rm-trial-demo");

        // Verify plaintext secret is NOT stored anywhere in SQLite file
        let (_, secret) = parse_cnxp_license_key(&issued.license_key).unwrap();
        let raw_db_bytes = std::fs::read(&db_path).unwrap();
        assert!(!raw_db_bytes
            .windows(secret.len())
            .any(|w| w == secret.as_bytes()));

        let meter = ledger
            .authenticate_license_key(&issued.license_key)
            .expect("valid cnxp_ key");
        let now = unix_now_secs();

        // Single frame > 1024B rejected as FrameTooLarge
        assert!(matches!(
            meter.try_charge_frame(1500, now),
            MeterChargeVerdict::FrameTooLarge { .. }
        ));

        // Two 900B frames succeed in memory (DB still 0 before 10s batch flush!)
        assert_eq!(
            meter.try_charge_frame(900, now),
            MeterChargeVerdict::Allowed {
                total_used_bytes: 900
            }
        );
        assert_eq!(
            meter.try_charge_frame(900, now),
            MeterChargeVerdict::Allowed {
                total_used_bytes: 1800
            }
        );
        assert_eq!(ledger.persisted_used_bytes_in_db(&meter.key_id).unwrap(), 0);

        // Third 900B frame exceeds 2048B monthly quota -> QuotaExceeded
        assert!(matches!(
            meter.try_charge_frame(900, now),
            MeterChargeVerdict::QuotaExceeded { .. }
        ));

        // Batch flush writes 1800 bytes to SQLite WAL
        assert_eq!(ledger.flush_dirty_deltas_to_sqlite().unwrap(), 1);
        assert_eq!(
            ledger.persisted_used_bytes_in_db(&meter.key_id).unwrap(),
            1800
        );

        // Webhook renewal by external_ref upgrades Trial -> Pro and resets used_bytes
        let renewed = ledger
            .renew_license(RenewLicenseRequest {
                external_ref: Some("ord_wechat_001".into()),
                add_days: Some(30),
                reset_used_bytes: true,
                tier: Some(RelayTier::Pro),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(renewed.quota.tier, RelayTier::Pro);
        assert_eq!(renewed.quota.used_bytes, 0);
        assert_eq!(
            meter.try_charge_frame(1500, now),
            MeterChargeVerdict::Allowed {
                total_used_bytes: 1500
            }
        );
    }
}
