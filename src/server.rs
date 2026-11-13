use crate::{
    config::Config,
    logs, metrics, protocol,
    session::{Session, Sessions},
    sink::Sink,
};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::Response,
    routing::{any, get},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tracing::{debug, info, warn};

pub struct AppState {
    pub config: Config,
    pub sessions: Sessions,
    pub sink: Sink,
}

pub fn router(config: Config) -> anyhow::Result<Router> {
    let limit = config.max_body_bytes;
    let state = Arc::new(AppState { sink: Sink::new(&config)?, sessions: Sessions::default(), config });
    Ok(Router::new()
        .route("/agent_listener/invoke_raw_method", any(invoke))
        .route("/healthz", get(|| async { "ok" }))
        .layer(DefaultBodyLimit::max(limit))
        .with_state(state))
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Single entry point of the New Relic collector protocol; the RPC name is the
/// `method` query parameter.
async fn invoke(
    State(st): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let method = q.get("method").map(String::as_str).unwrap_or("");

    let keys = &st.config.license_keys;
    if !keys.is_empty() && !q.get("license_key").is_some_and(|k| keys.contains(k)) {
        warn!(method, "rejected request with invalid license key");
        return protocol::error(StatusCode::UNAUTHORIZED, "NewRelic::Agent::LicenseException", "Invalid license key");
    }

    // Parse the body (gzip/deflate aware). Methods that don't need it tolerate empty bodies.
    let encoding = headers.get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok());
    let payload: Value = match protocol::decode_body(&body, encoding, st.config.max_body_bytes) {
        Ok(raw) if raw.is_empty() => Value::Null,
        Ok(raw) => match serde_json::from_slice(&raw) {
            Ok(v) => v,
            Err(e) => return protocol::error(StatusCode::BAD_REQUEST, "ParseError", &e.to_string()),
        },
        Err(e) => return protocol::error(StatusCode::BAD_REQUEST, "DecodeError", &e),
    };

    match method {
        "preconnect" => preconnect(&st, &headers),
        "connect" => connect(&st, &payload),
        _ => {
            // Every other call is tied to a run created by `connect`. Unknown run
            // => 410 Gone makes the agent drop its state and reconnect (e.g. after
            // this process restarted).
            let Some(run_id) = q.get("run_id").and_then(|r| r.parse::<u64>().ok()) else {
                return protocol::error(StatusCode::BAD_REQUEST, "MissingRunId", "run_id is required");
            };
            let Some(session) = st.sessions.get(run_id) else {
                debug!(method, run_id, "unknown run id, asking agent to reconnect");
                return protocol::error(StatusCode::GONE, "NewRelic::Agent::ForceRestartException", "Unknown run id");
            };
            match method {
                "metric_data" => metric_data(&st, &session, &payload).await,
                "log_event_data" => log_event_data(&st, &session, &payload).await,
                "get_agent_commands" => protocol::ok(json!([])),
                "shutdown" => {
                    st.sessions.remove(run_id);
                    info!(app = %session.app, host = %session.host, "agent shut down");
                    protocol::ok(Value::Null)
                }
                // Events, traces, errors, spans, settings ...: acknowledged and dropped.
                other => {
                    debug!(method = other, "acknowledging and dropping");
                    protocol::ok(Value::Null)
                }
            }
        }
    }
}

fn preconnect(st: &AppState, headers: &HeaderMap) -> Response {
    let host = st.config.public_host.clone().unwrap_or_else(|| {
        let h = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("localhost");
        strip_port(h).to_string()
    });
    protocol::ok(json!({ "redirect_host": host, "security_policies": {} }))
}

fn strip_port(h: &str) -> &str {
    if let Some(rest) = h.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest); // [::1]:8080
    }
    h.rsplit_once(':').map_or(h, |(host, _)| host)
}

fn connect(st: &AppState, payload: &Value) -> Response {
    let info = payload.get(0).unwrap_or(payload);
    let str_of = |k: &str| info.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let app = match info.get("app_name") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(";"),
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    let mut host = str_of("host");
    if host.is_empty() {
        host = info.pointer("/utilization/hostname").and_then(Value::as_str).unwrap_or("unknown").into();
    }
    let session = Session {
        app: if app.is_empty() { "unknown".into() } else { app },
        host,
        language: str_of("language"),
        agent_version: str_of("agent_version"),
    };
    info!(app = %session.app, host = %session.host, version = %session.agent_version, "agent connected");
    let run_id = st.sessions.create(session).to_string();

    // Only metrics and logs are forwarded, so tell the agent not to bother
    // collecting the rest.
    protocol::ok(json!({
        "agent_run_id": run_id,
        "entity_guid": format!("old-relic-{run_id}"),
        "data_report_period": 60,
        "apdex_t": 0.5,
        "product_level": 40,
        "collect_errors": false,
        "collect_error_events": false,
        "collect_analytics_events": false,
        "collect_custom_events": false,
        "collect_traces": false,
        "collect_span_events": false,
        "messages": [{ "level": "INFO", "message": "Connected to old-relic" }],
    }))
}

async fn metric_data(st: &AppState, s: &Session, payload: &Value) -> Response {
    let conv = match metrics::to_prometheus(payload, s, now_ms()) {
        Ok(c) => c,
        Err(e) => return protocol::error(StatusCode::BAD_REQUEST, "BadPayload", &e),
    };
    if conv.samples > 0 {
        if let Err(e) = st.sink.send_metrics(conv.body).await {
            warn!(error = %format!("{e:#}"), "forwarding metrics failed");
            return protocol::error(StatusCode::SERVICE_UNAVAILABLE, "SinkError", "VictoriaMetrics unavailable");
        }
    }
    debug!(app = %s.app, metrics = conv.metrics, samples = conv.samples, "forwarded metrics");
    protocol::ok(json!([]))
}

async fn log_event_data(st: &AppState, s: &Session, payload: &Value) -> Response {
    let conv = match logs::to_jsonline(payload, s, now_ms()) {
        Ok(c) => c,
        Err(e) => return protocol::error(StatusCode::BAD_REQUEST, "BadPayload", &e),
    };
    if conv.lines > 0 {
        if let Err(e) = st.sink.send_logs(conv.body).await {
            warn!(error = %format!("{e:#}"), "forwarding logs failed");
            return protocol::error(StatusCode::SERVICE_UNAVAILABLE, "SinkError", "VictoriaLogs unavailable");
        }
    }
    debug!(app = %s.app, lines = conv.lines, "forwarded logs");
    protocol::ok(Value::Null)
}

