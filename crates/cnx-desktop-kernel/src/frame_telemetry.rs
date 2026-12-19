//! Pure-leaf zero-allocation ring telemetry for GPUI sub-view render latencies,
//! frame pacing intervals, 60Hz/120Hz jank budgets, domain-epoch sub-view wake
//! isolation counters, and incremental Markdown prefix-cache hit metrics.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const FRAME_RING_CAPACITY: usize = 256;
const CONTINUOUS_BURST_MAX_GAP_US: u64 = 250_000;
const BUDGET_120HZ_US: u32 = 8_333;
const BUDGET_60HZ_US: u32 = 16_667;
const BUDGET_30HZ_US: u32 = 33_333;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubViewKind {
    Transcript,
    Composer,
    Sidebar,
    ReviewPane,
    TerminalDrawer,
    SettingsPane,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SingleSubViewStats {
    pub wakes: u64,
    pub skipped_by_epoch_gate: u64,
    pub renders: u64,
    pub last_render_us: u32,
    pub max_render_us: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubViewWakeCounters {
    pub transcript: SingleSubViewStats,
    pub composer: SingleSubViewStats,
    pub sidebar: SingleSubViewStats,
    pub review_pane: SingleSubViewStats,
    pub terminal_drawer: SingleSubViewStats,
    #[serde(default)]
    pub settings_pane: SingleSubViewStats,
}

impl SubViewWakeCounters {
    fn slot_mut(&mut self, kind: SubViewKind) -> &mut SingleSubViewStats {
        match kind {
            SubViewKind::Transcript => &mut self.transcript,
            SubViewKind::Composer => &mut self.composer,
            SubViewKind::Sidebar => &mut self.sidebar,
            SubViewKind::ReviewPane => &mut self.review_pane,
            SubViewKind::TerminalDrawer => &mut self.terminal_drawer,
            SubViewKind::SettingsPane => &mut self.settings_pane,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrefixCacheTelemetry {
    pub full_segment_hits: u64,
    pub incremental_prefix_hits: u64,
    pub cold_parses: u64,
    pub last_frozen_prefix_bytes: usize,
}

impl PrefixCacheTelemetry {
    pub fn hit_rate_pct(&self) -> f32 {
        let total = self
            .full_segment_hits
            .saturating_add(self.incremental_prefix_hits)
            .saturating_add(self.cold_parses);
        if total == 0 {
            return 0.0;
        }
        let hits = self
            .full_segment_hits
            .saturating_add(self.incremental_prefix_hits);
        ((hits as f64 / total as f64) * 100.0) as f32
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FrameTelemetrySnapshot {
    pub render_samples: usize,
    pub dt_samples: usize,
    pub total_frames_recorded: u64,
    pub p50_render_us: u32,
    pub p95_render_us: u32,
    pub p99_render_us: u32,
    pub max_render_us: u32,
    pub p50_frame_dt_us: u32,
    pub p95_frame_dt_us: u32,
    pub estimated_fps: f32,
    pub over_120hz_budget_frames: u64,
    pub over_60hz_budget_frames: u64,
    pub over_30hz_budget_frames: u64,
    pub jank_60hz_pct: f32,
    pub jank_120hz_pct: f32,
    pub sub_views: SubViewWakeCounters,
    pub prefix_cache: PrefixCacheTelemetry,
}

impl FrameTelemetrySnapshot {
    pub fn to_json_value(self) -> Value {
        json!({
            "render_samples": self.render_samples,
            "dt_samples": self.dt_samples,
            "total_frames_recorded": self.total_frames_recorded,
            "p50_render_us": self.p50_render_us,
            "p95_render_us": self.p95_render_us,
            "p99_render_us": self.p99_render_us,
            "max_render_us": self.max_render_us,
            "p50_frame_dt_us": self.p50_frame_dt_us,
            "p95_frame_dt_us": self.p95_frame_dt_us,
            "estimated_fps": self.estimated_fps,
            "over_120hz_budget_frames": self.over_120hz_budget_frames,
            "over_60hz_budget_frames": self.over_60hz_budget_frames,
            "over_30hz_budget_frames": self.over_30hz_budget_frames,
            "jank_60hz_pct": self.jank_60hz_pct,
            "jank_120hz_pct": self.jank_120hz_pct,
            "sub_views": {
                "transcript": self.sub_views.transcript,
                "composer": self.sub_views.composer,
                "sidebar": self.sub_views.sidebar,
                "review_pane": self.sub_views.review_pane,
                "terminal_drawer": self.sub_views.terminal_drawer,
                "settings_pane": self.sub_views.settings_pane,
            },
            "prefix_cache": {
                "full_segment_hits": self.prefix_cache.full_segment_hits,
                "incremental_prefix_hits": self.prefix_cache.incremental_prefix_hits,
                "cold_parses": self.prefix_cache.cold_parses,
                "last_frozen_prefix_bytes": self.prefix_cache.last_frozen_prefix_bytes,
                "hit_rate_pct": self.prefix_cache.hit_rate_pct(),
            }
        })
    }

    pub fn format_markdown_summary(&self) -> String {
        format!(
            "### GPUI Frame & Sub-View Telemetry ({} frames, ring={}/{})\n\
             - Render Build Latency (P50 / P95 / P99 / Max): {} us / {} us / {} us / {} us\n\
             - Active Burst Frame Interval (P50 / P95 / Est. FPS): {} us / {} us / {:.1} FPS\n\
             - Jank Budget Exceeded (60Hz 16.7ms / 120Hz 8.3ms): {} ({:.2}%) / {} ({:.2}%)\n\
             - Sub-View Renders [Skipped by Epoch Gate]: Transcript={} [{}], Composer={} [{}], Sidebar={} [{}], Review={} [{}], Terminal={} [{}], Settings={} [{}]\n\
             - Markdown Cache: full_hits={}, prefix_hits={}, cold_parses={}, hit_rate={:.1}%, frozen_prefix={} B\n",
            self.total_frames_recorded,
            self.render_samples,
            FRAME_RING_CAPACITY,
            self.p50_render_us,
            self.p95_render_us,
            self.p99_render_us,
            self.max_render_us,
            self.p50_frame_dt_us,
            self.p95_frame_dt_us,
            self.estimated_fps,
            self.over_60hz_budget_frames,
            self.jank_60hz_pct,
            self.over_120hz_budget_frames,
            self.jank_120hz_pct,
            self.sub_views.transcript.renders,
            self.sub_views.transcript.skipped_by_epoch_gate,
            self.sub_views.composer.renders,
            self.sub_views.composer.skipped_by_epoch_gate,
            self.sub_views.sidebar.renders,
            self.sub_views.sidebar.skipped_by_epoch_gate,
            self.sub_views.review_pane.renders,
            self.sub_views.review_pane.skipped_by_epoch_gate,
            self.sub_views.terminal_drawer.renders,
            self.sub_views.terminal_drawer.skipped_by_epoch_gate,
            self.sub_views.settings_pane.renders,
            self.sub_views.settings_pane.skipped_by_epoch_gate,
            self.prefix_cache.full_segment_hits,
            self.prefix_cache.incremental_prefix_hits,
            self.prefix_cache.cold_parses,
            self.prefix_cache.hit_rate_pct(),
            self.prefix_cache.last_frozen_prefix_bytes,
        )
    }
}

pub struct FrameTelemetryStore {
    render_us_ring: [u32; FRAME_RING_CAPACITY],
    render_head: usize,
    render_len: usize,
    frame_dt_us_ring: [u32; FRAME_RING_CAPACITY],
    dt_head: usize,
    dt_len: usize,
    last_frame_at: Option<Instant>,
    total_frames_recorded: u64,
    max_render_us: u32,
    over_120hz_budget_frames: u64,
    over_60hz_budget_frames: u64,
    over_30hz_budget_frames: u64,
    sub_views: SubViewWakeCounters,
    prefix_cache: PrefixCacheTelemetry,
}

impl Default for FrameTelemetryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameTelemetryStore {
    pub const fn new() -> Self {
        Self {
            render_us_ring: [0; FRAME_RING_CAPACITY],
            render_head: 0,
            render_len: 0,
            frame_dt_us_ring: [0; FRAME_RING_CAPACITY],
            dt_head: 0,
            dt_len: 0,
            last_frame_at: None,
            total_frames_recorded: 0,
            max_render_us: 0,
            over_120hz_budget_frames: 0,
            over_60hz_budget_frames: 0,
            over_30hz_budget_frames: 0,
            sub_views: SubViewWakeCounters {
                transcript: SingleSubViewStats {
                    wakes: 0,
                    skipped_by_epoch_gate: 0,
                    renders: 0,
                    last_render_us: 0,
                    max_render_us: 0,
                },
                composer: SingleSubViewStats {
                    wakes: 0,
                    skipped_by_epoch_gate: 0,
                    renders: 0,
                    last_render_us: 0,
                    max_render_us: 0,
                },
                sidebar: SingleSubViewStats {
                    wakes: 0,
                    skipped_by_epoch_gate: 0,
                    renders: 0,
                    last_render_us: 0,
                    max_render_us: 0,
                },
                review_pane: SingleSubViewStats {
                    wakes: 0,
                    skipped_by_epoch_gate: 0,
                    renders: 0,
                    last_render_us: 0,
                    max_render_us: 0,
                },
                terminal_drawer: SingleSubViewStats {
                    wakes: 0,
                    skipped_by_epoch_gate: 0,
                    renders: 0,
                    last_render_us: 0,
                    max_render_us: 0,
                },
                settings_pane: SingleSubViewStats {
                    wakes: 0,
                    skipped_by_epoch_gate: 0,
                    renders: 0,
                    last_render_us: 0,
                    max_render_us: 0,
                },
            },
            prefix_cache: PrefixCacheTelemetry {
                full_segment_hits: 0,
                incremental_prefix_hits: 0,
                cold_parses: 0,
                last_frozen_prefix_bytes: 0,
            },
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn record_wake_decision(&mut self, kind: SubViewKind, woke: bool) {
        let slot = self.sub_views.slot_mut(kind);
        if woke {
            slot.wakes = slot.wakes.saturating_add(1);
        } else {
            slot.skipped_by_epoch_gate = slot.skipped_by_epoch_gate.saturating_add(1);
        }
    }

    pub fn record_sub_view_render(&mut self, kind: SubViewKind, elapsed: Duration, now: Instant) {
        let us = elapsed.as_micros().min(u32::MAX as u128) as u32;
        let slot = self.sub_views.slot_mut(kind);
        slot.renders = slot.renders.saturating_add(1);
        slot.last_render_us = us;
        if us > slot.max_render_us {
            slot.max_render_us = us;
        }
        self.record_frame_sample_us(us, now);
    }

    pub fn record_frame_sample_us(&mut self, render_us: u32, now: Instant) {
        self.render_us_ring[self.render_head] = render_us;
        self.render_head = (self.render_head + 1) % FRAME_RING_CAPACITY;
        if self.render_len < FRAME_RING_CAPACITY {
            self.render_len += 1;
        }
        self.total_frames_recorded = self.total_frames_recorded.saturating_add(1);
        if render_us > self.max_render_us {
            self.max_render_us = render_us;
        }
        if render_us > BUDGET_120HZ_US {
            self.over_120hz_budget_frames = self.over_120hz_budget_frames.saturating_add(1);
        }
        if render_us > BUDGET_60HZ_US {
            self.over_60hz_budget_frames = self.over_60hz_budget_frames.saturating_add(1);
        }
        if render_us > BUDGET_30HZ_US {
            self.over_30hz_budget_frames = self.over_30hz_budget_frames.saturating_add(1);
        }

        if let Some(prev) = self.last_frame_at {
            let dt_us = now.saturating_duration_since(prev).as_micros() as u64;
            if dt_us > 0 && dt_us <= CONTINUOUS_BURST_MAX_GAP_US {
                self.frame_dt_us_ring[self.dt_head] = dt_us as u32;
                self.dt_head = (self.dt_head + 1) % FRAME_RING_CAPACITY;
                if self.dt_len < FRAME_RING_CAPACITY {
                    self.dt_len += 1;
                }
            }
        }
        self.last_frame_at = Some(now);
    }

    pub fn record_full_segment_cache_hit(&mut self) {
        self.prefix_cache.full_segment_hits = self.prefix_cache.full_segment_hits.saturating_add(1);
    }

    pub fn record_incremental_prefix_hit(&mut self, frozen_bytes: usize) {
        self.prefix_cache.incremental_prefix_hits =
            self.prefix_cache.incremental_prefix_hits.saturating_add(1);
        self.prefix_cache.last_frozen_prefix_bytes = frozen_bytes;
    }

    pub fn record_cold_markdown_parse(&mut self, frozen_bytes: usize) {
        self.prefix_cache.cold_parses = self.prefix_cache.cold_parses.saturating_add(1);
        if frozen_bytes > 0 {
            self.prefix_cache.last_frozen_prefix_bytes = frozen_bytes;
        }
    }

    pub fn snapshot(&self) -> FrameTelemetrySnapshot {
        let mut render_scratch = [0u32; FRAME_RING_CAPACITY];
        render_scratch[..self.render_len].copy_from_slice(&self.render_us_ring[..self.render_len]);
        let render_sorted = &mut render_scratch[..self.render_len];
        render_sorted.sort_unstable();

        let mut dt_scratch = [0u32; FRAME_RING_CAPACITY];
        dt_scratch[..self.dt_len].copy_from_slice(&self.frame_dt_us_ring[..self.dt_len]);
        let dt_sorted = &mut dt_scratch[..self.dt_len];
        dt_sorted.sort_unstable();

        let p50_dt = percentile_u32(dt_sorted, 50);
        let estimated_fps = if p50_dt > 0 {
            (1_000_000.0 / (p50_dt as f32)).min(240.0)
        } else {
            0.0
        };

        let jank_60 = if self.total_frames_recorded > 0 {
            ((self.over_60hz_budget_frames as f64 / self.total_frames_recorded as f64) * 100.0)
                as f32
        } else {
            0.0
        };
        let jank_120 = if self.total_frames_recorded > 0 {
            ((self.over_120hz_budget_frames as f64 / self.total_frames_recorded as f64) * 100.0)
                as f32
        } else {
            0.0
        };

        FrameTelemetrySnapshot {
            render_samples: self.render_len,
            dt_samples: self.dt_len,
            total_frames_recorded: self.total_frames_recorded,
            p50_render_us: percentile_u32(render_sorted, 50),
            p95_render_us: percentile_u32(render_sorted, 95),
            p99_render_us: percentile_u32(render_sorted, 99),
            max_render_us: self.max_render_us,
            p50_frame_dt_us: p50_dt,
            p95_frame_dt_us: percentile_u32(dt_sorted, 95),
            estimated_fps,
            over_120hz_budget_frames: self.over_120hz_budget_frames,
            over_60hz_budget_frames: self.over_60hz_budget_frames,
            over_30hz_budget_frames: self.over_30hz_budget_frames,
            jank_60hz_pct: jank_60,
            jank_120hz_pct: jank_120,
            sub_views: self.sub_views,
            prefix_cache: self.prefix_cache,
        }
    }
}

fn percentile_u32(sorted: &[u32], pct: usize) -> u32 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) * pct.min(100) + 50) / 100;
    sorted[idx.min(sorted.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_wraps_cleanly_and_excludes_idle_pauses_from_frame_dt() {
        let mut store = FrameTelemetryStore::new();
        let mut t = Instant::now();
        for i in 1..=300u32 {
            t += Duration::from_millis(8);
            store.record_sub_view_render(
                SubViewKind::Transcript,
                Duration::from_micros((i * 50) as u64),
                t,
            );
        }
        // Simulate a 2-second user idle gap; must NOT pollute continuous frame_dt_us_ring.
        t += Duration::from_secs(2);
        store.record_sub_view_render(SubViewKind::Composer, Duration::from_micros(900), t);

        store.record_wake_decision(SubViewKind::Transcript, true);
        store.record_wake_decision(SubViewKind::ReviewPane, false);
        store.record_wake_decision(SubViewKind::TerminalDrawer, false);
        store.record_wake_decision(SubViewKind::SettingsPane, false);
        store.record_full_segment_cache_hit();
        store.record_incremental_prefix_hit(4096);
        store.record_cold_markdown_parse(1024);

        let snap = store.snapshot();
        assert_eq!(snap.render_samples, FRAME_RING_CAPACITY);
        assert_eq!(snap.total_frames_recorded, 301);
        assert_eq!(snap.p50_frame_dt_us, 8_000);
        assert!(snap.p95_render_us >= snap.p50_render_us);
        assert!(snap.p99_render_us >= snap.p95_render_us);
        assert_eq!(snap.sub_views.review_pane.renders, 0);
        assert_eq!(snap.sub_views.review_pane.skipped_by_epoch_gate, 1);
        assert_eq!(snap.sub_views.terminal_drawer.skipped_by_epoch_gate, 1);
        assert_eq!(snap.sub_views.settings_pane.skipped_by_epoch_gate, 1);
        assert!((snap.prefix_cache.hit_rate_pct() - 66.666).abs() < 0.5);

        let json = snap.to_json_value();
        assert_eq!(json["total_frames_recorded"], 301);
        assert_eq!(json["sub_views"]["review_pane"]["renders"], 0);
        assert_eq!(
            json["sub_views"]["settings_pane"]["skipped_by_epoch_gate"],
            1
        );
    }
}
