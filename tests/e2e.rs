use axum::{
    Router,
    body::{Body, Bytes},
    extract::State,
    http::{Request, StatusCode, Uri},
    routing::post,
};
use flate2::{Compression, write::GzEncoder};
use old_relic::{config::Config, server};
use serde_json::{Value, json};
use std::{
    io::Write,
    sync::{Arc, Mutex},
};
use tower::ServiceExt;

type Captured = Arc<Mutex<Vec<(String, String)>>>;

async fn mock_sink() -> (String, Captured) {
    let cap: Captured = Default::default();
    async fn h(State(c): State<Captured>, uri: Uri, b: Bytes) {
        c.lock().unwrap().push((uri.to_string(), String::from_utf8_lossy(&b).into()));
    }
    let app = Router::new().fallback(post(h)).with_state(cap.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, cap)
}

async fn call(app: &Router, method: &str, run_id: Option<&str>, body: Value, gzip: bool) -> (StatusCode, Value) {
    let mut uri = format!("/agent_listener/invoke_raw_method?method={method}&license_key=k&marshal_format=json&protocol_version=17");
    if let Some(r) = run_id {
        uri += &format!("&run_id={r}");
    }
    let raw = body.to_string().into_bytes();
    let mut req = Request::post(uri).header("host", "relic.local:8080");
    let payload = if gzip {
        let mut e = GzEncoder::new(Vec::new(), Compression::default());
        e.write_all(&raw).unwrap();
        req = req.header("content-encoding", "gzip");
        e.finish().unwrap()
    } else {
        raw
    };
    let resp = app.clone().oneshot(req.body(Body::from(payload)).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn full_agent_flow() {
    let (vm, vm_cap) = mock_sink().await;
    let (vl, vl_cap) = mock_sink().await;
    let app = server::router(Config::for_tests(vm, vl)).unwrap();

    let (s, v) = call(&app, "preconnect", None, json!([{"high_security": false}]), false).await;
    assert_eq!(s, 200);
    assert_eq!(v["return_value"]["redirect_host"], "relic.local");

    let (s, v) = call(&app, "connect", None, json!([{"app_name": ["Shop", "Prod"], "host": "web-1", "language": "java", "agent_version": "8.0"}]), false).await;
    assert_eq!(s, 200);
    let run = v["return_value"]["agent_run_id"].as_str().unwrap().to_string();

    let metrics = json!([run.parse::<u64>().unwrap(), 1700000000.0, 1700000060.5, [
        [{"name": "WebTransaction/Uri/a\"b", "scope": ""}, [3.0, 1.5, 1.0, 0.1, 0.9, 1.2]],
        [{"name": "Datastore/all", "scope": "WebTransaction/x"}, [1, 2, 2, 2, 2, 4]],
    ]]);
    let (s, _) = call(&app, "metric_data", Some(&run), metrics, true).await;
    assert_eq!(s, 200);
    let got = vm_cap.lock().unwrap();
    assert_eq!(got[0].0, "/api/v1/import/prometheus");
    assert!(got[0].1.contains(r#"newrelic_metric_count{name="WebTransaction/Uri/a\"b",app="Shop;Prod",host="web-1"} 3 1700000060500"#), "{}", got[0].1);
    assert!(got[0].1.contains(r#"newrelic_metric_sum_of_squares{name="Datastore/all",scope="WebTransaction/x",app="Shop;Prod",host="web-1"} 4 1700000060500"#));
    assert_eq!(got[0].1.lines().count(), 12);
    drop(got);

    let logs = json!([{"common": {"attributes": {"entity.name": "Shop", "hostname": "web-1"}},
        "logs": [{"timestamp": 1700000000123i64, "message": "boom", "level": "ERROR", "thread.name": "main", "attributes": {"a": {"b": 1}}},
                 {"timestamp": 1700000000124i64, "message": ""}]}]);
    let (s, _) = call(&app, "log_event_data", Some(&run), logs, true).await;
    assert_eq!(s, 200);
    let got = vl_cap.lock().unwrap();
    assert!(got[0].0.starts_with("/insert/jsonline?_stream_fields=app,host"));
    let line: Value = serde_json::from_str(got[0].1.trim()).unwrap();
    assert_eq!(got[0].1.lines().count(), 1);
    assert_eq!(line["_msg"], "boom");
    assert_eq!(line["_time"], 1700000000123i64);
    assert_eq!(line["level"], "ERROR");
    assert_eq!(line["a.b"], "1");
    assert_eq!(line["entity.name"], "Shop");
    assert_eq!(line["app"], "Shop;Prod");
    drop(got);

    // Other calls are acknowledged.
    let (s, v) = call(&app, "get_agent_commands", Some(&run), json!([]), false).await;
    assert_eq!(s, 200);
    assert_eq!(v["return_value"], json!([]));
    let (s, _) = call(&app, "analytic_event_data", Some(&run), json!([]), false).await;
    assert_eq!(s, 200);

    // Shutdown ends the run; further calls ask the agent to reconnect.
    let (s, _) = call(&app, "shutdown", Some(&run), Value::Null, false).await;
    assert_eq!(s, 200);
    let (s, _) = call(&app, "metric_data", Some(&run), json!([1, 1, 2, []]), false).await;
    assert_eq!(s, 410);
}

#[tokio::test]
async fn sink_failure_is_503_and_license_enforced() {
    let mut cfg = Config::for_tests("http://127.0.0.1:1".into(), "http://127.0.0.1:1".into());
    cfg.license_keys = vec!["k".into()];
    let app = server::router(cfg).unwrap();
    let (_, v) = call(&app, "connect", None, json!([{"app_name": ["A"]}]), false).await;
    let run = v["return_value"]["agent_run_id"].as_str().unwrap().to_string();
    let m = json!([1, 1.0, 2.0, [[{"name": "x"}, [1, 1, 1, 1, 1, 1]]]]);
    let (s, _) = call(&app, "metric_data", Some(&run), m, false).await;
    assert_eq!(s, 503);

    let req = Request::post("/agent_listener/invoke_raw_method?method=connect&license_key=bad").body(Body::from("[{}]")).unwrap();
    assert_eq!(app.oneshot(req).await.unwrap().status(), 401);
}
