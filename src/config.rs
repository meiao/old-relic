use clap::Parser;
use std::{net::SocketAddr, path::PathBuf};

/// Receives New Relic Java agent (collector protocol) traffic and forwards
/// metrics to VictoriaMetrics and logs to VictoriaLogs.
#[derive(Parser, Debug, Clone)]
#[command(version, about)]
pub struct Config {
    /// Address the fake New Relic collector listens on.
    #[arg(long, env = "RELIC_LISTEN", default_value = "0.0.0.0:8080")]
    pub listen: SocketAddr,

    /// VictoriaMetrics base URL (single node or vminsert, e.g. http://vm:8428).
    #[arg(long, env = "RELIC_VM_URL", default_value = "http://127.0.0.1:8428")]
    pub vm_url: String,

    /// Path appended to --vm-url for Prometheus text-format import.
    #[arg(long, env = "RELIC_VM_IMPORT_PATH", default_value = "/api/v1/import/prometheus")]
    pub vm_import_path: String,

    /// VictoriaLogs base URL (e.g. http://vl:9428).
    #[arg(long, env = "RELIC_VL_URL", default_value = "http://127.0.0.1:9428")]
    pub vl_url: String,

    /// Bearer token sent to VictoriaMetrics/VictoriaLogs, if they require one.
    #[arg(long, env = "RELIC_SINK_TOKEN")]
    pub sink_token: Option<String>,

    /// Host name returned to agents in the `preconnect` redirect. Defaults to the
    /// Host header of the request (without port).
    #[arg(long, env = "RELIC_PUBLIC_HOST")]
    pub public_host: Option<String>,

    /// Accept only these license keys (comma separated). Empty = accept any.
    #[arg(long, env = "RELIC_LICENSE_KEYS", value_delimiter = ',')]
    pub license_keys: Vec<String>,

    /// PEM certificate (chain) to serve HTTPS with.
    #[arg(long, env = "RELIC_TLS_CERT")]
    pub tls_cert: Option<PathBuf>,

    /// PEM private key to serve HTTPS with.
    #[arg(long, env = "RELIC_TLS_KEY", requires = "tls_cert")]
    pub tls_key: Option<PathBuf>,

    /// Generate a self-signed certificate valid for these names (comma separated),
    /// write it to --tls-cert/--tls-key (default ./relic-cert.pem, ./relic-key.pem)
    /// and serve HTTPS. Import the cert into the JVM trust store.
    #[arg(long, env = "RELIC_TLS_SELF_SIGNED", value_delimiter = ',')]
    pub tls_self_signed: Vec<String>,

    /// Maximum request body size in bytes (also applied after decompression).
    #[arg(long, env = "RELIC_MAX_BODY", default_value_t = 32 * 1024 * 1024)]
    pub max_body_bytes: usize,
}

impl Config {
    pub fn for_tests(vm_url: String, vl_url: String) -> Self {
        Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            vm_url,
            vm_import_path: "/api/v1/import/prometheus".into(),
            vl_url,
            sink_token: None,
            public_host: None,
            license_keys: vec![],
            tls_cert: None,
            tls_key: None,
            tls_self_signed: vec![],
            max_body_bytes: 1 << 20,
        }
    }
}
