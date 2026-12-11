//! Claude usage from Anthropic's server with Claude Code's own sign-in (`claude_login`): the
//! `limits` the claude.ai usage page shows, read with one GET and no browser.

use crate::claude_login;
use crate::http;
use crate::model;
use crate::util;
use serde_json::{Map, Value};
use std::time::Duration;

const HOST: &str = "api.anthropic.com";
const PATH: &str = "/api/oauth/usage";
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, PartialEq)]
pub enum ApiError {
    /// Claude Code is not signed in to a Claude subscription on this PC.
    NoSignIn,
    /// Bar status and log message.
    Failed(&'static str, String),
}

/// Turns the server's reply into cache entries.
pub fn parse_response(status: u16, body: &[u8]) -> Result<Map<String, Value>, ApiError> {
    match status {
        200 => {}
        401 | 403 => {
            return Err(ApiError::Failed(
                "로그인해주세요",
                format!("Claude Code 로그인이 거부됐습니다 ({status}). Claude Code에서 다시 로그인하세요"),
            ));
        }
        other => return Err(ApiError::Failed("연결 실패", format!("사용량 응답 {other}"))),
    }
    // An empty limits array is authoritative absence, not a reason to retain an old quota.
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|reply| reply.get("limits").and_then(model::parse_claude_limits))
        .ok_or_else(|| ApiError::Failed("데이터 없음", "사용량 응답의 형식을 확인할 수 없습니다".into()))
}

fn request(token: &str) -> Result<http::Response, ApiError> {
    let authorization = format!("Bearer {token}");
    let headers = [("Authorization", authorization.as_str()), ("anthropic-beta", "oauth-2025-04-20")];
    http::get(HOST, PATH, &headers, TIMEOUT).map_err(|e| ApiError::Failed("연결 실패", e))
}

/// Reads the usage into the Claude cache.
pub fn read() -> Result<(), ApiError> {
    let token = claude_login::access_token(None)?;
    let mut response = request(&token)?;
    if response.status == 401 {
        // Refused although the clock calls it valid: renew it once.
        response = request(&claude_login::access_token(Some(&token))?)?;
    }
    let observed = parse_response(response.status, &response.body)?;
    model::merge_claude(&observed, true, model::SOURCE_API, util::now_ms());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_reply_becomes_cache_entries() {
        let body = json!({
            "five_hour": null,
            "seven_day": { "utilization": 12.0, "resets_at": "2026-12-16T10:59:59.866774+00:00" },
            "limits": [
                { "kind": "weekly_all", "group": "weekly", "percent": 12, "resets_at": "2026-12-16T10:59:59.866774+00:00",
                  "scope": null, "is_active": true, "percent_precise": 11.3 },
                { "kind": "weekly_scoped", "group": "weekly", "percent": 1, "resets_at": "2026-12-16T10:59:59.866936+00:00",
                  "scope": { "model": { "id": null, "display_name": "Fable" }, "surface": null }, "is_active": false, "percent_precise": 0.1 }
            ]
        });
        let observed = parse_response(200, body.to_string().as_bytes()).unwrap();
        assert_eq!(observed["seven_day"]["usedPercent"].as_f64(), Some(12.0));
        assert_eq!(observed["seven_day"]["resetsAt"].as_i64(), Some(1_797_418_800));
        assert_eq!(observed["fable"]["usedPercent"].as_f64(), Some(1.0));

        let empty = parse_response(200, br#"{"limits":[]}"#).unwrap();
        assert!(empty.values().all(Value::is_null));
    }

    #[test]
    fn problems_map_to_bar_statuses() {
        let status = |code: u16, body: &[u8]| match parse_response(code, body) {
            Err(ApiError::Failed(status, _)) => status,
            other => panic!("{other:?}"),
        };
        assert_eq!(status(401, b""), "로그인해주세요");
        assert_eq!(status(403, b""), "로그인해주세요");
        assert_eq!(status(500, b""), "연결 실패");
        assert_eq!(status(200, b"<html>"), "데이터 없음");
        assert_eq!(status(200, br#"{"seven_day":null}"#), "데이터 없음");
    }
}
