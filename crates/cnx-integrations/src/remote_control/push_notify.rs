//! Outbound push alert sender for user-configured Remote Control notification endpoints.

use super::build_webhook_payload;
use anyhow::{Context, Result};
use cnx_providers::proxy::ProxyConfig;
use std::time::Duration;
use url::Url;

pub async fn send_remote_webhook_notification(
    endpoint_url: &str,
    proxy: &ProxyConfig,
    event_kind: &str,
    title: &str,
    body: &str,
    console_url: Option<&str>,
) -> Result<()> {
    let trimmed = endpoint_url.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let parsed = Url::parse(trimmed).context("Invalid notification URL")?;
    anyhow::ensure!(
        matches!(parsed.scheme(), "https" | "http"),
        "Notification URL must use https:// or http://"
    );
    let client = proxy.build_reqwest_client_with_connect_timeout(12, 5)?;
    let payload = build_webhook_payload(trimmed, event_kind, title, body, console_url);
    let resp = client
        .post(trimmed)
        .header("Title", title)
        .json(&payload)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .context("Failed delivering remote alert")?;
    anyhow::ensure!(
        resp.status().is_success(),
        "Alert endpoint returned HTTP {}",
        resp.status()
    );
    Ok(())
}
