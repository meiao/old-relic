use crate::config::Config;
use anyhow::{Context, Result, bail};
use std::time::Duration;

/// HTTP clients for VictoriaMetrics and VictoriaLogs.
pub struct Sink {
    http: reqwest::Client,
    metrics_url: String,
    logs_url: String,
    token: Option<String>,
}

impl Sink {
    pub fn new(c: &Config) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .context("building HTTP client")?;
        Ok(Sink {
            http,
            metrics_url: format!("{}{}", c.vm_url.trim_end_matches('/'), c.vm_import_path),
            logs_url: format!(
                "{}/insert/jsonline?_stream_fields=app,host&_msg_field=_msg&_time_field=_time",
                c.vl_url.trim_end_matches('/')
            ),
            token: c.sink_token.clone(),
        })
    }

    pub async fn send_metrics(&self, body: String) -> Result<()> {
        self.post(&self.metrics_url, body).await
    }

    pub async fn send_logs(&self, body: String) -> Result<()> {
        self.post(&self.logs_url, body).await
    }

    async fn post(&self, url: &str, body: String) -> Result<()> {
        let mut req = self.http.post(url).body(body);
        if let Some(t) = &self.token {
            req = req.bearer_auth(t);
        }
        let resp = req.send().await.with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("POST {url} -> {status}: {}", text.chars().take(300).collect::<String>());
        }
        Ok(())
    }
}
