//! Provider TTFT latency percentiles and streaming log-tail filtering helpers.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatencyPercentiles {
    pub p50_ms: u64,
    pub p95_ms: u64,
    pub count: usize,
}

/// Computes nearest-rank P50 and P95 latency percentiles in milliseconds.
pub fn compute_latency_percentiles(samples_ms: &[u64]) -> LatencyPercentiles {
    if samples_ms.is_empty() {
        return LatencyPercentiles::default();
    }
    let mut sorted = samples_ms.to_vec();
    sorted.sort_unstable();
    let n = sorted.len();
    let p50_idx = (n.saturating_sub(1)) * 50 / 100;
    let p95_idx = (n.saturating_sub(1)) * 95 / 100;
    LatencyPercentiles {
        p50_ms: sorted[p50_idx],
        p95_ms: sorted[p95_idx],
        count: n,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogTailFilter {
    pub query: String,
    pub case_sensitive: bool,
    pub invert_match: bool,
}

/// Filters streaming log lines by substring query with case and invert-match controls.
pub fn filter_log_lines<'a>(lines: &'a [&'a str], filter: &LogTailFilter) -> Vec<&'a str> {
    let q = filter.query.trim();
    if q.is_empty() {
        return lines.to_vec();
    }
    let q_lower = q.to_ascii_lowercase();
    lines
        .iter()
        .copied()
        .filter(|line| {
            let matched = if filter.case_sensitive {
                line.contains(q)
            } else {
                line.to_ascii_lowercase().contains(&q_lower)
            };
            if filter.invert_match {
                !matched
            } else {
                matched
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_p50_and_p95_percentiles() {
        let stats = compute_latency_percentiles(&[500, 100, 300, 200, 400]);
        assert_eq!(stats.count, 5);
        assert_eq!(stats.p50_ms, 300);
        assert_eq!(stats.p95_ms, 400);
        assert_eq!(compute_latency_percentiles(&[]).count, 0);
    }

    #[test]
    fn filters_log_lines_with_case_and_invert() {
        let lines = ["INFO start", "ERROR timeout", "warn retry", "error fatal"];
        let ci = filter_log_lines(
            &lines,
            &LogTailFilter {
                query: "error".into(),
                case_sensitive: false,
                invert_match: false,
            },
        );
        assert_eq!(ci, vec!["ERROR timeout", "error fatal"]);

        let inv = filter_log_lines(
            &lines,
            &LogTailFilter {
                query: "ERROR".into(),
                case_sensitive: true,
                invert_match: true,
            },
        );
        assert_eq!(inv, vec!["INFO start", "warn retry", "error fatal"]);
    }
}
