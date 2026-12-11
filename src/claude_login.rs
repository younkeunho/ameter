//! Claude Code's sign-in (`.credentials.json`), shared with Claude Code. A valid access token is
//! used as it is. An expired one is renewed the way Claude Code renews it, so the two never spend
//! the same refresh token: under Claude Code's refresh lock the file is read again (another
//! process may have renewed it already), the refresh token is posted, and the new tokens are
//! saved under Claude Code's write lock only while the file still holds the token that was posted.
//! A refused refresh token never clears the file; signing in again is left to Claude Code.

use crate::claude_api::ApiError;
use crate::http;
use crate::paths;
use crate::util::{self, JsonExt};
use serde_json::{Map, Value, json};
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

const TOKEN_HOST: &str = "platform.claude.com";
const TOKEN_PATH: &str = "/v1/oauth/token";
/// Claude Code's OAuth client, used when the stored sign-in names none.
const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
/// A token this close to its expiry is renewed first, so a request never races it.
const EXPIRY_MARGIN_MS: i64 = 60_000;
/// Per phase; the refresh lock is held well inside its stale time even when every phase times out.
const REFRESH_TIMEOUT: Duration = Duration::from_secs(10);

/// Claude Code's locks are proper-lockfile directories: present while held, taken over once
/// older than their stale time (the holder died).
const REFRESH_LOCK: &str = ".oauth_refresh.lock";
const REFRESH_LOCK_STALE: Duration = Duration::from_secs(60);
/// Claude Code renews in about a second; a lock still held after this is left for the next poll.
const REFRESH_LOCK_WAIT: Duration = Duration::from_secs(15);
const WRITE_LOCK: &str = ".storage-write.lock";
const WRITE_LOCK_STALE: Duration = Duration::from_secs(15);
/// Past the stale time, so a writer that died cannot keep new tokens from being saved.
const WRITE_LOCK_WAIT: Duration = Duration::from_secs(20);

/// The parts of `claudeAiOauth` ameter uses.
#[derive(Debug, PartialEq)]
struct Login {
    access: String,
    refresh: String,
    /// Unix milliseconds; None for a token that does not expire.
    expires_at: Option<i64>,
    scopes: Vec<String>,
    client_id: Option<String>,
}

/// New tokens from the token endpoint.
#[derive(Debug, PartialEq)]
struct Renewal {
    access: String,
    refresh: String,
    expires_at: i64,
    refresh_expires_at: Option<i64>,
    scopes: Option<Vec<String>>,
}

fn login_of(credentials: &Map<String, Value>) -> Option<Login> {
    let oauth = credentials.obj("claudeAiOauth")?;
    let scopes = oauth.get("scopes").and_then(Value::as_array).map(|s| s.iter().filter_map(Value::as_str).map(String::from).collect());
    Some(Login {
        access: oauth.str_of("accessToken").unwrap_or_default().to_string(),
        refresh: oauth.str_of("refreshToken").unwrap_or_default().to_string(),
        expires_at: oauth.i64_of("expiresAt"),
        scopes: scopes.unwrap_or_default(),
        client_id: oauth.str_of("clientId").map(String::from),
    })
}

fn read_login(path: &Path) -> Result<Login, ApiError> {
    let credentials = util::read_json_object(path).ok_or(ApiError::NoSignIn)?;
    let login = login_of(&credentials).ok_or(ApiError::NoSignIn)?;
    if login.access.is_empty() && login.refresh.is_empty() {
        // Signed out, or a refresh token Claude Code found dead and cleared.
        return Err(ApiError::NoSignIn);
    }
    Ok(login)
}

/// Whether the access token can be sent: present, not the one the server just refused, and not
/// about to expire.
fn usable(login: &Login, refused: Option<&str>, now_ms: i64) -> bool {
    !login.access.is_empty()
        && refused != Some(login.access.as_str())
        && login.expires_at.is_none_or(|expires| expires - EXPIRY_MARGIN_MS > now_ms)
}

fn sign_in_ended() -> ApiError {
    ApiError::Failed("로그인해주세요", "Claude Code 로그인이 끝났습니다. 터미널에서 claude를 실행해 /login 하세요".into())
}

/// An access token for the usage request, renewed when needed. `refused` is a token the server
/// just answered 401 to: it is renewed even if the clock still calls it valid.
pub fn access_token(refused: Option<&str>) -> Result<String, ApiError> {
    let dir = paths::claude_config_dir();
    let path = paths::claude_credentials();
    let login = read_login(&path)?;
    if usable(&login, refused, util::now_ms()) {
        return Ok(login.access);
    }

    let lock = RefreshLock::acquire(&dir).map_err(|e| ApiError::Failed("연결 실패", format!("로그인 갱신 잠금 실패: {e}")))?;
    // Read again under the lock: another process may have renewed it while ameter waited.
    let login = read_login(&path)?;
    if usable(&login, refused, util::now_ms()) {
        return Ok(login.access);
    }
    if lock.is_none() {
        return Err(ApiError::Failed("갱신 중", "Claude Code가 로그인을 갱신하는 중입니다. 다음 조회에서 다시 읽습니다".into()));
    }
    if login.refresh.is_empty() {
        return Err(sign_in_ended());
    }

    let body = json!({
        "grant_type": "refresh_token",
        "refresh_token": login.refresh,
        "client_id": login.client_id.as_deref().unwrap_or(CLIENT_ID),
    });
    let mut body = body.as_object().cloned().unwrap_or_default();
    if !login.scopes.is_empty() {
        body.insert("scope".into(), login.scopes.join(" ").into());
    }
    let body = Value::Object(body).to_string();
    let response = http::post(TOKEN_HOST, TOKEN_PATH, &[("Content-Type", "application/json")], body.as_bytes(), REFRESH_TIMEOUT)
        .map_err(|e| ApiError::Failed("연결 실패", format!("로그인 갱신 실패: {e}")))?;
    let renewal = parse_renewal(response.status, &response.body, &login.refresh, util::now_ms())?;
    match save(&dir, &path, &login.refresh, &renewal) {
        Ok(true) => util::log("claude login renewed"),
        Ok(false) => util::log("claude login renewed, but the file changed meanwhile; left as it is"),
        // Claude Code is left with a refresh token the server may no longer take; it signs in again.
        Err(e) => util::log(&format!("claude login renewed but not saved: {e}")),
    }
    Ok(renewal.access)
}

/// The token endpoint's reply. A reply without a new refresh token keeps the posted one.
fn parse_renewal(status: u16, body: &[u8], posted: &str, now_ms: i64) -> Result<Renewal, ApiError> {
    let reply = serde_json::from_slice::<Value>(body).ok();
    let reply = reply.as_ref().and_then(Value::as_object);
    if status != 200 {
        let error = reply.and_then(|r| r.str_of("error")).unwrap_or_default();
        if error == "invalid_grant" {
            return Err(sign_in_ended());
        }
        return Err(ApiError::Failed("연결 실패", format!("로그인 갱신 응답 {status} {error}").trim_end().to_string()));
    }
    let malformed = || ApiError::Failed("연결 실패", "로그인 갱신 응답의 형식을 확인할 수 없습니다".into());
    let reply = reply.ok_or_else(malformed)?;
    let access = reply.str_of("access_token").filter(|t| !t.is_empty()).ok_or_else(malformed)?;
    let expires_in = reply.i64_of("expires_in").filter(|s| *s > 0).ok_or_else(malformed)?;
    Ok(Renewal {
        access: access.to_string(),
        refresh: reply.str_of("refresh_token").filter(|t| !t.is_empty()).unwrap_or(posted).to_string(),
        expires_at: now_ms + expires_in * 1000,
        refresh_expires_at: reply.i64_of("refresh_token_expires_in").map(|s| now_ms + s * 1000),
        scopes: reply.str_of("scope").map(|s| s.split_whitespace().map(String::from).collect()),
    })
}

/// Puts the renewal into the credentials, keeping every other field, when they still hold the
/// posted refresh token. Returns whether it did.
fn apply_renewal(credentials: &mut Map<String, Value>, posted: &str, renewal: &Renewal) -> bool {
    let Some(Value::Object(oauth)) = credentials.get_mut("claudeAiOauth") else { return false };
    if oauth.str_of("refreshToken") != Some(posted) {
        return false;
    }
    oauth.insert("accessToken".into(), renewal.access.clone().into());
    oauth.insert("refreshToken".into(), renewal.refresh.clone().into());
    oauth.insert("expiresAt".into(), renewal.expires_at.into());
    if let Some(at) = renewal.refresh_expires_at {
        oauth.insert("refreshTokenExpiresAt".into(), at.into());
    }
    if let Some(scopes) = &renewal.scopes {
        oauth.insert("scopes".into(), scopes.iter().map(|s| Value::from(s.as_str())).collect::<Vec<_>>().into());
    }
    true
}

/// Writes the renewal under Claude Code's write lock. Ok(false): the file no longer holds the
/// posted refresh token (signed in again meanwhile) and is left alone.
fn save(dir: &Path, path: &Path, posted: &str, renewal: &Renewal) -> Result<bool, String> {
    let lock = DirLock::acquire(dir.join(WRITE_LOCK), WRITE_LOCK_STALE, WRITE_LOCK_WAIT).map_err(|e| e.to_string())?;
    if lock.is_none() {
        return Err("Claude Code 설정 쓰기 잠금이 풀리지 않습니다".into());
    }
    let mut credentials = util::read_json_object(path).ok_or("로그인 파일을 다시 읽지 못했습니다")?;
    if !apply_renewal(&mut credentials, posted, renewal) {
        return Ok(false);
    }
    let text = serde_json::to_string(&Value::Object(credentials)).map_err(|e| e.to_string())?;
    util::write_atomic(path, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(true)
}

/// A proper-lockfile lock: a directory that exists while it is held. One left behind by a holder
/// that died is taken over once it is older than `stale`.
struct DirLock(PathBuf);

impl DirLock {
    /// Waits up to `wait`; Ok(None) when the lock is still held by someone else.
    fn acquire(path: PathBuf, stale: Duration, wait: Duration) -> std::io::Result<Option<DirLock>> {
        let started = Instant::now();
        loop {
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Some(DirLock(path))),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    let age = fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
                    if age.is_some_and(|age| age > stale) {
                        let _ = fs::remove_dir(&path);
                    }
                }
                Err(e) => return Err(e),
            }
            if started.elapsed() >= wait {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(200));
        }
    }
}

impl Drop for DirLock {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

/// Claude Code's refresh lock: `.oauth_refresh.lock` in the config folder, then the older
/// `<config folder>.lock` that earlier versions take. Claude Code takes them in this order.
struct RefreshLock {
    _legacy: DirLock,
    _current: DirLock,
}

impl RefreshLock {
    fn acquire(dir: &Path) -> std::io::Result<Option<RefreshLock>> {
        fs::create_dir_all(dir)?;
        let Some(current) = DirLock::acquire(dir.join(REFRESH_LOCK), REFRESH_LOCK_STALE, REFRESH_LOCK_WAIT)? else { return Ok(None) };
        let Some(legacy) = DirLock::acquire(legacy_lock(dir), REFRESH_LOCK_STALE, Duration::ZERO)? else { return Ok(None) };
        // Fields drop in declaration order: the legacy lock goes first, the reverse of taking them.
        Ok(Some(RefreshLock { _legacy: legacy, _current: current }))
    }
}

/// `<real path of the config folder>.lock`, beside the folder.
fn legacy_lock(dir: &Path) -> PathBuf {
    let real = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut name: OsString = real.into_os_string();
    name.push(".lock");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn login(access: &str, expires_at: Option<i64>) -> Login {
        Login { access: access.into(), refresh: "refresh".into(), expires_at, scopes: Vec::new(), client_id: None }
    }

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    fn renewal() -> Renewal {
        Renewal {
            access: "new-access".into(),
            refresh: "new-refresh".into(),
            expires_at: NOW + 28_800_000,
            refresh_expires_at: Some(NOW + 2_592_000_000),
            scopes: Some(vec!["user:inference".into(), "user:profile".into()]),
        }
    }

    #[test]
    fn a_token_is_sent_until_shortly_before_it_expires() {
        assert!(usable(&login("a", Some(NOW + 3_600_000)), None, NOW));
        assert!(usable(&login("a", None), None, NOW));
        assert!(!usable(&login("a", Some(NOW + EXPIRY_MARGIN_MS)), None, NOW));
        assert!(!usable(&login("a", Some(NOW - 1)), None, NOW));
        assert!(!usable(&login("", Some(NOW + 3_600_000)), None, NOW));
    }

    #[test]
    fn a_refused_token_is_renewed_but_a_newer_one_is_used() {
        assert!(!usable(&login("a", Some(NOW + 3_600_000)), Some("a"), NOW));
        assert!(usable(&login("b", Some(NOW + 3_600_000)), Some("a"), NOW));
    }

    #[test]
    fn the_stored_login_is_read_from_claude_code_credentials() {
        let credentials = object(json!({
            "mcpOAuth": {},
            "claudeAiOauth": {
                "accessToken": "a", "refreshToken": "r", "expiresAt": NOW, "scopes": ["user:inference", "user:profile"],
                "subscriptionType": "max"
            }
        }));
        let read = login_of(&credentials).unwrap();
        assert_eq!(read.access, "a");
        assert_eq!(read.refresh, "r");
        assert_eq!(read.expires_at, Some(NOW));
        assert_eq!(read.scopes, ["user:inference", "user:profile"]);
        assert_eq!(read.client_id, None);
        assert!(login_of(&object(json!({ "mcpOAuth": {} }))).is_none());
    }

    #[test]
    fn a_renewal_reply_becomes_new_tokens() {
        let body = json!({
            "token_type": "Bearer", "access_token": "new-access", "refresh_token": "new-refresh", "expires_in": 28_800,
            "refresh_token_expires_in": 2_592_000, "scope": "user:inference user:profile"
        });
        assert_eq!(parse_renewal(200, body.to_string().as_bytes(), "old", NOW), Ok(renewal()));

        let without_refresh = json!({ "access_token": "new-access", "expires_in": 3600 });
        let kept = parse_renewal(200, without_refresh.to_string().as_bytes(), "old", NOW).unwrap();
        assert_eq!(kept.refresh, "old");
        assert_eq!(kept.expires_at, NOW + 3_600_000);
        assert_eq!(kept.refresh_expires_at, None);
        assert_eq!(kept.scopes, None);
    }

    #[test]
    fn renewal_problems_map_to_bar_statuses() {
        let status = |code: u16, body: &str| match parse_renewal(code, body.as_bytes(), "old", NOW) {
            Err(ApiError::Failed(status, _)) => status,
            other => panic!("{other:?}"),
        };
        assert_eq!(status(400, r#"{"error":"invalid_grant","error_description":"Refresh token not found or invalid"}"#), "로그인해주세요");
        assert_eq!(status(400, r#"{"error":"invalid_scope"}"#), "연결 실패");
        assert_eq!(status(500, "<html>"), "연결 실패");
        assert_eq!(status(200, r#"{"access_token":"","expires_in":3600}"#), "연결 실패");
        assert_eq!(status(200, r#"{"access_token":"a"}"#), "연결 실패");
    }

    #[test]
    fn a_renewal_keeps_every_other_field() {
        let mut credentials = object(json!({
            "mcpOAuth": { "server|1": { "accessToken": "mcp" } },
            "claudeAiOauth": {
                "accessToken": "old-access", "refreshToken": "old-refresh", "expiresAt": NOW - 1, "scopes": ["user:inference"],
                "subscriptionType": "max", "rateLimitTier": "default_claude_max_20x"
            }
        }));
        assert!(apply_renewal(&mut credentials, "old-refresh", &renewal()));
        let oauth = credentials.obj("claudeAiOauth").unwrap();
        assert_eq!(oauth.str_of("accessToken"), Some("new-access"));
        assert_eq!(oauth.str_of("refreshToken"), Some("new-refresh"));
        assert_eq!(oauth.i64_of("expiresAt"), Some(NOW + 28_800_000));
        assert_eq!(oauth.i64_of("refreshTokenExpiresAt"), Some(NOW + 2_592_000_000));
        assert_eq!(oauth["scopes"], json!(["user:inference", "user:profile"]));
        assert_eq!(oauth.str_of("subscriptionType"), Some("max"));
        assert_eq!(oauth.str_of("rateLimitTier"), Some("default_claude_max_20x"));
        assert_eq!(credentials["mcpOAuth"], json!({ "server|1": { "accessToken": "mcp" } }));
    }

    #[test]
    fn a_file_that_moved_on_is_left_alone() {
        let original = object(json!({ "claudeAiOauth": { "accessToken": "other", "refreshToken": "signed-in-again" } }));
        let mut credentials = original.clone();
        assert!(!apply_renewal(&mut credentials, "old-refresh", &renewal()));
        assert_eq!(credentials, original);
        let mut signed_out = object(json!({ "mcpOAuth": {} }));
        assert!(!apply_renewal(&mut signed_out, "old-refresh", &renewal()));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ameter-login-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_held_lock_waits_and_a_released_one_is_taken() {
        let dir = scratch("held");
        let path = dir.join(REFRESH_LOCK);
        let first = DirLock::acquire(path.clone(), REFRESH_LOCK_STALE, Duration::ZERO).unwrap();
        assert!(first.is_some());
        assert!(DirLock::acquire(path.clone(), REFRESH_LOCK_STALE, Duration::ZERO).unwrap().is_none());
        drop(first);
        assert!(!path.exists());
        assert!(DirLock::acquire(path.clone(), REFRESH_LOCK_STALE, Duration::ZERO).unwrap().is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lock_left_by_a_dead_holder_is_taken_over_once_stale() {
        let dir = scratch("stale");
        let path = dir.join(WRITE_LOCK);
        fs::create_dir(&path).unwrap();
        thread::sleep(Duration::from_millis(50));
        let taken = DirLock::acquire(path.clone(), Duration::from_millis(10), Duration::from_secs(1)).unwrap();
        assert!(taken.is_some());
        drop(taken);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_refresh_lock_takes_both_names_and_releases_them() {
        let root = scratch("refresh");
        let dir = root.join(".claude");
        let lock = RefreshLock::acquire(&dir).unwrap();
        assert!(lock.is_some());
        assert!(dir.join(REFRESH_LOCK).is_dir());
        assert!(legacy_lock(&dir).is_dir());
        drop(lock);
        assert!(!dir.join(REFRESH_LOCK).exists());
        assert!(!legacy_lock(&dir).exists());
        let _ = fs::remove_dir_all(&root);
    }
}
