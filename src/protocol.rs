use axum::{
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use serde_json::{Value, json};
use std::io::Read;

/// Decode a request body according to its `Content-Encoding`.
/// The agent uses gzip, or "deflate" (zlib-wrapped) for older versions.
pub fn decode_body(raw: &[u8], encoding: Option<&str>, limit: usize) -> Result<Vec<u8>, String> {
    let enc = encoding.map(|e| e.trim().to_ascii_lowercase());
    let read_all = |mut r: Box<dyn Read + '_>| -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        (&mut r).take(limit as u64 + 1).read_to_end(&mut out).map_err(|e| e.to_string())?;
        if out.len() > limit {
            return Err("decompressed body too large".into());
        }
        Ok(out)
    };
    match enc.as_deref() {
        None | Some("") | Some("identity") => Ok(raw.to_vec()),
        Some("gzip") | Some("x-gzip") => read_all(Box::new(GzDecoder::new(raw))),
        Some("deflate") => read_all(Box::new(ZlibDecoder::new(raw)))
            .or_else(|_| read_all(Box::new(DeflateDecoder::new(raw)))),
        Some(other) => Err(format!("unsupported content-encoding {other}")),
    }
}

/// `{"return_value": ...}` — the success envelope the agent expects.
pub fn ok(value: Value) -> Response {
    json_response(StatusCode::OK, json!({ "return_value": value }))
}

/// `{"exception": {...}}` — the error envelope the agent expects.
pub fn error(status: StatusCode, error_type: &str, message: &str) -> Response {
    json_response(status, json!({ "exception": { "error_type": error_type, "message": message } }))
}

fn json_response(status: StatusCode, v: Value) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json")], v.to_string()).into_response()
}
