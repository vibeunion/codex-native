//! Opt-in OpenTelemetry OTLP/JSON export envelope (disabled by default).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtelExportConfig {
    pub enabled: bool,
    pub endpoint_url: String,
    pub service_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtelSpanRecord {
    pub trace_id: String,
    pub span_id: String,
    pub name: String,
    pub start_time_unix_nano: u64,
    pub end_time_unix_nano: u64,
    pub status_ok: bool,
}

/// Serializes span records into an OTLP/JSON envelope when export is explicitly enabled.
pub fn build_otlp_payload_json(
    config: &OtelExportConfig,
    spans: &[OtelSpanRecord],
) -> Option<Value> {
    if !config.enabled || config.endpoint_url.trim().is_empty() || spans.is_empty() {
        return None;
    }
    let service = if config.service_name.trim().is_empty() {
        "cnx-desktop"
    } else {
        config.service_name.trim()
    };
    let encoded_spans: Vec<Value> = spans
        .iter()
        .map(|s| {
            json!({
                "traceId": s.trace_id,
                "spanId": s.span_id,
                "name": s.name,
                "startTimeUnixNano": s.start_time_unix_nano.to_string(),
                "endTimeUnixNano": s.end_time_unix_nano.to_string(),
                "status": { "code": if s.status_ok { 1 } else { 2 } }
            })
        })
        .collect();

    Some(json!({
        "resourceSpans": [{
            "resource": {
                "attributes": [{
                    "key": "service.name",
                    "value": { "stringValue": service }
                }]
            },
            "scopeSpans": [{
                "scope": { "name": "cnx.telemetry" },
                "spans": encoded_spans
            }]
        }]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_none_when_disabled_and_valid_otlp_when_enabled() {
        let span = OtelSpanRecord {
            trace_id: "0123456789abcdef0123456789abcdef".into(),
            span_id: "0123456789abcdef".into(),
            name: "turn.execute".into(),
            start_time_unix_nano: 100,
            end_time_unix_nano: 200,
            status_ok: true,
        };
        assert!(
            build_otlp_payload_json(&OtelExportConfig::default(), std::slice::from_ref(&span),)
                .is_none()
        );

        let cfg = OtelExportConfig {
            enabled: true,
            endpoint_url: "https://telemetry.example.internal/v1/traces".into(),
            service_name: "desktop-runner".into(),
        };
        let payload = build_otlp_payload_json(&cfg, &[span]).expect("expected payload");
        assert_eq!(
            payload["resourceSpans"][0]["resource"]["attributes"][0]["value"]["stringValue"],
            "desktop-runner"
        );
    }
}
