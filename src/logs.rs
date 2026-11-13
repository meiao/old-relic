use crate::{metrics::to_ms, session::Session};
use serde_json::{Map, Value};

pub struct Converted {
    pub body: String,
    pub lines: usize,
}

/// Convert a `log_event_data` payload into VictoriaLogs JSON-lines.
///
/// Accepts `[{"common":{"attributes":{..}},"logs":[..]}]` (or a bare object, or a
/// leading run id before it). Each log becomes one line with `_msg`, `_time`,
/// `level`, `app`, `host` and every other attribute flattened with dots.
pub fn to_jsonline(payload: &Value, s: &Session, now_ms: i64) -> Result<Converted, String> {
    let batches: Vec<&Value> = match payload {
        Value::Array(a) => a.iter().filter(|v| v.is_object()).collect(),
        Value::Object(_) => vec![payload],
        _ => return Err("log_event_data payload is neither array nor object".into()),
    };
    let mut body = String::new();
    let mut lines = 0;
    for batch in batches {
        let mut common = Map::new();
        if let Some(attrs) = batch.pointer("/common/attributes").and_then(Value::as_object) {
            flatten("", attrs, &mut common);
        }
        let Some(logs) = batch.get("logs").and_then(Value::as_array) else { continue };
        for log in logs {
            let Some(log) = log.as_object() else { continue };
            let mut rec = common.clone();
            let mut msg = String::new();
            let mut time = now_ms;
            let mut other = Map::new();
            for (k, v) in log {
                match k.as_str() {
                    "message" => msg = scalar(v),
                    "timestamp" => time = v.as_f64().map(to_ms).unwrap_or(now_ms),
                    "attributes" => {
                        if let Some(o) = v.as_object() {
                            flatten("", o, &mut other)
                        }
                    }
                    _ => flatten_value(k, v, &mut other),
                }
            }
            if msg.is_empty() {
                continue;
            }
            rec.extend(other);
            rec.insert("_msg".into(), Value::String(msg));
            rec.insert("_time".into(), Value::from(time));
            rec.insert("app".into(), Value::String(s.app.clone()));
            rec.insert("host".into(), Value::String(s.host.clone()));
            body.push_str(&Value::Object(rec).to_string());
            body.push('\n');
            lines += 1;
        }
    }
    Ok(Converted { body, lines })
}

fn flatten(prefix: &str, obj: &Map<String, Value>, out: &mut Map<String, Value>) {
    for (k, v) in obj {
        let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
        flatten_value(&key, v, out);
    }
}

fn flatten_value(key: &str, v: &Value, out: &mut Map<String, Value>) {
    match v {
        Value::Null => {}
        Value::Object(o) => flatten(key, o, out),
        other => {
            out.insert(key.to_string(), Value::String(scalar(other)));
        }
    }
}

fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}
