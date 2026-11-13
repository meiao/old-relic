use crate::session::Session;
use serde_json::Value;
use std::fmt::Write;

/// Names of the six values in each New Relic timeslice metric, in wire order:
/// `[call_count, total_time, total_exclusive_time, min, max, sum_of_squares]`.
/// (Apdex metrics reuse the slots: satisfying, tolerating, frustrating, apdex_t, apdex_t, 0.)
pub const FIELDS: [&str; 6] = [
    "newrelic_metric_count",
    "newrelic_metric_total",
    "newrelic_metric_total_exclusive",
    "newrelic_metric_min",
    "newrelic_metric_max",
    "newrelic_metric_sum_of_squares",
];

pub struct Converted {
    pub body: String,
    pub metrics: usize,
    pub samples: usize,
}

/// Convert a `metric_data` payload `[run_id, start, end, [[{name,scope},[6 values]],...]]`
/// into Prometheus text exposition format with explicit millisecond timestamps.
pub fn to_prometheus(payload: &Value, s: &Session, now_ms: i64) -> Result<Converted, String> {
    let arr = payload.as_array().ok_or("metric_data payload is not an array")?;
    let list = arr
        .iter()
        .rev()
        .find_map(|v| v.as_array().filter(|a| a.iter().all(|e| e.is_array())))
        .ok_or("metric_data payload has no metric list")?;
    let ts = arr.get(2).and_then(Value::as_f64).map(to_ms).unwrap_or(now_ms);

    let mut body = String::new();
    let (mut metrics, mut samples) = (0, 0);
    for entry in list {
        let Some((spec, data)) = entry.get(0).zip(entry.get(1)) else { continue };
        let (name, scope) = match spec {
            Value::String(n) => (n.as_str(), ""),
            Value::Object(o) => (
                o.get("name").and_then(Value::as_str).unwrap_or(""),
                o.get("scope").and_then(Value::as_str).unwrap_or(""),
            ),
            _ => continue,
        };
        if name.is_empty() {
            continue;
        }
        let Some(values) = data.as_array() else { continue };
        metrics += 1;
        for (field, v) in FIELDS.iter().zip(values) {
            let Some(v) = v.as_f64().filter(|v| v.is_finite()) else { continue };
            write!(body, "{field}{{name=\"").unwrap();
            escape(&mut body, name);
            if !scope.is_empty() {
                body.push_str("\",scope=\"");
                escape(&mut body, scope);
            }
            body.push_str("\",app=\"");
            escape(&mut body, &s.app);
            body.push_str("\",host=\"");
            escape(&mut body, &s.host);
            writeln!(body, "\"}} {v} {ts}").unwrap();
            samples += 1;
        }
    }
    Ok(Converted { body, metrics, samples })
}

/// Agents send epoch seconds (possibly fractional); tolerate milliseconds too.
pub fn to_ms(t: f64) -> i64 {
    if t > 1e11 { t as i64 } else { (t * 1000.0) as i64 }
}

fn escape(out: &mut String, v: &str) {
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
}
