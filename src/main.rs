use anyhow::{Context, Result};
use axum_server::{Handle, tls_rustls::RustlsConfig};
use clap::Parser;
use old_relic::{config::Config, server};
use std::time::Duration;
use tracing::info;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    // reqwest (aws-lc) and our direct rustls dependency (ring) are both linked; pick one.
    let _ = rustls::crypto::ring::default_provider().install_default();

    let config = Config::parse();
    let addr = config.listen;
    let tls = tls_config(&config).await?;
    let app = server::router(config.clone())?;

    let handle = Handle::new();
    let h = handle.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        info!("shutting down");
        h.graceful_shutdown(Some(Duration::from_secs(10)));
    });

    info!(%addr, tls = tls.is_some(), vm = %config.vm_url, vl = %config.vl_url, "old-relic listening");
    let svc = app.into_make_service();
    match tls {
        Some(t) => axum_server::bind_rustls(addr, t).handle(handle).serve(svc).await?,
        None => axum_server::bind(addr).handle(handle).serve(svc).await?,
    }
    Ok(())
}

async fn tls_config(c: &Config) -> Result<Option<RustlsConfig>> {
    if !c.tls_self_signed.is_empty() {
        let cert_path = c.tls_cert.clone().unwrap_or_else(|| "relic-cert.pem".into());
        let key_path = c.tls_key.clone().unwrap_or_else(|| "relic-key.pem".into());
        if !cert_path.exists() || !key_path.exists() {
            let ck = rcgen::generate_simple_self_signed(c.tls_self_signed.clone())
                .context("generating self-signed certificate")?;
            std::fs::write(&cert_path, ck.cert.pem())?;
            std::fs::write(&key_path, ck.signing_key.serialize_pem())?;
            info!(cert = %cert_path.display(), "generated self-signed certificate; import it into the JVM trust store");
        }
        return Ok(Some(RustlsConfig::from_pem_file(cert_path, key_path).await?));
    }
    match (&c.tls_cert, &c.tls_key) {
        (Some(cert), Some(key)) => Ok(Some(RustlsConfig::from_pem_file(cert, key).await?)),
        _ => Ok(None),
    }
}
