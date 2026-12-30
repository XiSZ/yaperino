//! Kick sign-in with the person's own Kick app, as Moltorino's KickLoginPage
//! "manual" method does: OAuth 2.1 with PKCE (S256) and a `state` check.
//! - authorize: `https://id.kick.com/oauth/authorize` (response_type=code)
//! - the browser comes back to `http://localhost:38275` (add this redirect URL to the
//!   app in kick.com/settings/developer)
//! - token: `POST https://id.kick.com/oauth/token` (authorization_code, then
//!   refresh_token), with the app's client secret
//! - user: `GET https://api.kick.com/public/v1/users`
//!
//! Moltorino's other method (chatterino7's login service) belongs to chatterino7 and
//! is not used. Moltorino's Kick sign-in is not read.

use serde_json::Value;
use std::net::TcpListener;

pub const AUTHORIZE: &str = "https://id.kick.com/oauth/authorize";
pub const TOKEN: &str = "https://id.kick.com/oauth/token";
pub const USERS: &str = "https://api.kick.com/public/v1/users";
pub const REDIRECT_PORT: u16 = 38275;
pub const REDIRECT: &str = "http://localhost:38275";
/// Moltorino's Kick scopes (KickLoginPage.cpp).
pub const SCOPES: &str =
    "user:read channel:read channel:write chat:write moderation:ban moderation:chat_message:manage";

#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct KickSaved {
    pub client_id: String,
    pub client_secret: String,
    pub token: String,
    pub refresh: String,
    /// Unix seconds the token ends.
    pub expires_at: i64,
    pub username: String,
    pub user_id: u64,
    /// Signed in on kick.com itself in the sign-in window (no developer app needed).
    pub session: crate::weblogin::WebSession,
}

impl KickSaved {
    pub fn signed_in(&self) -> bool {
        (!self.token.is_empty() && crate::secret::is_usable(&self.token))
            || self.session.get("session_token").is_some()
    }
}

// ---------------------------------------------------------------- kick.com sign-in (no app)
//
// The way KickTalk and kick.com's own page talk to Kick: the `session_token` cookie as a
// Bearer token, with the site's cookies and its XSRF token.

pub const WEB_USER: &str = "https://kick.com/api/v1/user";
pub const WEB_SEND: &str = "https://kick.com/api/v2/messages/send/";
pub const WEB_FOLLOWED_LIVE: &str = "https://kick.com/api/v1/user/livestreams";

fn web_headers(s: &crate::weblogin::WebSession) -> Vec<(&'static str, String)> {
    let mut h = vec![
        ("Accept", "application/json".to_string()),
        ("Cookie", s.header()),
    ];
    if let Some(t) = s.get("session_token") {
        h.push((
            "Authorization",
            format!("Bearer {}", crate::weblogin::url_decode(t)),
        ));
    }
    if let Some(x) = s.get("XSRF-TOKEN") {
        h.push(("X-XSRF-TOKEN", crate::weblogin::url_decode(x)));
    }
    h
}

/// Who is signed in: (username, user id). Only reads.
pub fn web_whoami(s: &crate::weblogin::WebSession) -> Result<(String, u64), String> {
    let h = web_headers(s);
    let hr: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let (status, body) = crate::platforms::curl_as("GET", WEB_USER, &hr, None, &s.user_agent)?;
    if status != 200 {
        return Err(format!("Kick answered {status}"));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let name = v
        .get("username")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let id = v.get("id").and_then(Value::as_u64).unwrap_or(0);
    if name.is_empty() {
        return Err("Kick didn't say who is signed in".into());
    }
    Ok((name, id))
}

/// The channels this kick.com sign-in follows that are live now (their slugs): what
/// kick.com's own "Following" list asks. Only reads.
pub fn web_followed_live(s: &crate::weblogin::WebSession) -> Result<Vec<String>, String> {
    let h = web_headers(s);
    let hr: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let (status, body) =
        crate::platforms::curl_as("GET", WEB_FOLLOWED_LIVE, &hr, None, &s.user_agent)?;
    if status != 200 {
        return Err(format!("Kick answered {status}"));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    Ok(followed_slugs(&v))
}

fn followed_slugs(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.pointer("/channel/slug").and_then(Value::as_str))
        .map(str::to_lowercase)
        .collect()
}

/// Sends to a chatroom with the kick.com sign-in.
pub fn web_send(
    s: &crate::weblogin::WebSession,
    chatroom_id: u64,
    text: &str,
) -> Result<(), String> {
    let mut h = web_headers(s);
    h.push(("Content-Type", "application/json".into()));
    let hr: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let body = serde_json::json!({ "content": text, "type": "message" }).to_string();
    let (status, answer) = crate::platforms::curl_as(
        "POST",
        &format!("{WEB_SEND}{chatroom_id}"),
        &hr,
        Some(&body),
        &s.user_agent,
    )?;
    match status {
        200 | 201 => Ok(()),
        401 | 419 => Err("Kick ended the sign-in: sign in again (Settings > Accounts)".into()),
        _ => {
            let v: Value = serde_json::from_str(&answer).unwrap_or(Value::Null);
            Err(v
                .pointer("/status/message")
                .or_else(|| v.get("message"))
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(|| format!("Kick answered {status}")))
        }
    }
}

impl std::fmt::Debug for KickSaved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KickSaved")
            .field("username", &self.username)
            .finish()
    }
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn authorize_url(client_id: &str, state: &str, challenge: &str) -> String {
    format!(
        "{AUTHORIZE}?{}",
        form(&[
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", REDIRECT),
            ("scope", SCOPES),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
            ("state", state),
        ])
    )
}

/// Posts a form whose body holds secrets: through curl.exe with the body on stdin
/// (never on the command line), as Kick's edge refuses Rust's TLS.
fn post_form(url: &str, body: &str) -> Result<Value, String> {
    let (status, answer) =
        crate::platforms::curl_secret_body(url, "application/x-www-form-urlencoded", body)?;
    let v: Value = serde_json::from_str(&answer).unwrap_or(Value::Null);
    if status == 200 && v.get("access_token").is_some() {
        Ok(v)
    } else {
        Err(v
            .get("error_description")
            .or_else(|| v.get("message"))
            .or_else(|| v.get("error"))
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| format!("Kick answered {status}")))
    }
}

const REVOKE: &str = "https://id.kick.com/oauth/revoke";

/// "Basic base64(id:secret)", the header Kick's revoke wants.
fn basic(id: &str, secret: &str) -> String {
    let mut b = crate::youtube_auth::b64url(format!("{id}:{secret}").as_bytes())
        .replace('-', "+")
        .replace('_', "/");
    while !b.len().is_multiple_of(4) {
        b.push('=');
    }
    format!("Basic {b}")
}

/// Tells Kick to end the developer app's tokens after signing out here, in the background: a
/// failure never holds up signing out. The kick.com web session is a browser cookie and is only
/// forgotten here.
pub fn revoke(saved: KickSaved) {
    if saved.token.is_empty() && saved.refresh.is_empty() {
        return;
    }
    // a secret that could not be decrypted stays here (secret.rs)
    if !crate::secret::is_usable(&saved.client_secret) {
        return;
    }
    std::thread::spawn(move || {
        let auth = basic(&saved.client_id, &saved.client_secret);
        let tokens = [
            (&saved.refresh, "refresh_token"),
            (&saved.token, "access_token"),
        ];
        for (token, hint) in tokens {
            if !token.is_empty() && crate::secret::is_usable(token) {
                let body = form(&[("token", token), ("token_type_hint", hint)]);
                let _ = crate::platforms::curl_secret_post(REVOKE, &auth, &body);
            }
        }
    });
}

fn take_tokens(saved: &mut KickSaved, v: &Value) {
    saved.token = v
        .get("access_token")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if let Some(r) = v.get("refresh_token").and_then(Value::as_str) {
        saved.refresh = r.to_string();
    }
    let ttl = v.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
    saved.expires_at = crate::model::now_unix() + ttl - 60;
}

fn fetch_user(saved: &mut KickSaved) -> Result<(), String> {
    let auth = format!("Bearer {}", saved.token);
    let (status, body) = crate::platforms::curl_full(
        "GET",
        USERS,
        &[("Authorization", auth.as_str())],
        None,
        false,
    )
    .unwrap_or_else(|| Err("curl.exe not found".into()))
    .map(|(s, _, b)| (s, b))?;
    if status != 200 {
        return Err(format!("Kick user lookup: {status}"));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let u = v.pointer("/data/0").cloned().unwrap_or(Value::Null);
    saved.username = u
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    saved.user_id = u.get("user_id").and_then(Value::as_u64).unwrap_or(0);
    Ok(())
}

/// The whole sign-in: browser, wait for the return to localhost:38275, exchange, user.
pub fn sign_in(
    client_id: &str,
    client_secret: &str,
    open_browser: impl Fn(&str),
) -> Result<KickSaved, String> {
    let listener = TcpListener::bind(("127.0.0.1", REDIRECT_PORT)).map_err(|e| {
        format!("Port {REDIRECT_PORT} is busy (is Moltorino's Kick sign-in open?): {e}")
    })?;
    let (verifier, challenge) = crate::youtube_auth::pkce();
    let state = crate::youtube_auth::random_state();
    open_browser(&authorize_url(client_id, &state, &challenge));
    let code = crate::youtube_auth::wait_for_code(listener, &state)?;
    let v = post_form(
        TOKEN,
        &form(&[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("redirect_uri", REDIRECT),
            ("code_verifier", &verifier),
            ("code", &code),
        ]),
    )?;
    let mut saved = KickSaved {
        client_id: client_id.into(),
        client_secret: client_secret.into(),
        ..Default::default()
    };
    take_tokens(&mut saved, &v);
    fetch_user(&mut saved)?;
    Ok(saved)
}

/// The renewals so far: every refresh token they used up, and the newest sign-in.
type Renewed = Option<(Vec<String>, KickSaved)>;

/// A usable token: renewed with the refresh token when it has ended. One renewal at a time: a
/// refresh token works once, so a second message sent meanwhile must wait for the new one.
/// With it come the refresh tokens used up on the way there (none: nothing was renewed).
pub fn fresh(saved: &KickSaved) -> Result<(KickSaved, Vec<String>), String> {
    static LAST: std::sync::Mutex<Renewed> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    fresh_from(&mut last, saved, |s| {
        post_form(
            TOKEN,
            &form(&[
                ("grant_type", "refresh_token"),
                ("client_id", &s.client_id),
                ("client_secret", &s.client_secret),
                ("refresh_token", &s.refresh),
            ]),
        )
    })
}

fn fresh_from(
    last: &mut Renewed,
    saved: &KickSaved,
    renew: impl FnOnce(&KickSaved) -> Result<Value, String>,
) -> Result<(KickSaved, Vec<String>), String> {
    let mut s = saved.clone();
    if s.token.is_empty() {
        return Err("Not signed in to Kick".into());
    }
    if ![&s.token, &s.refresh, &s.client_secret]
        .iter()
        .all(|v| crate::secret::is_usable(v))
    {
        return Err(
            "This Kick sign-in was saved by another Windows user or PC; sign in again".into(),
        );
    }
    if crate::model::now_unix() < s.expires_at {
        return Ok((s, Vec::new()));
    }
    if s.refresh.is_empty() {
        return Err("The Kick sign-in has ended; sign in again".into());
    }
    let mut spent = Vec::new();
    // the same sign-in, however many renewals old; another account's starts over
    if let Some((used, new)) = last
        .as_ref()
        .filter(|(used, new)| new.refresh == s.refresh || used.contains(&s.refresh))
    {
        s = new.clone();
        spent = used.clone();
        if crate::model::now_unix() < s.expires_at {
            return Ok((s, spent));
        }
    }
    let v = renew(&s)?;
    spent.push(s.refresh.clone());
    take_tokens(&mut s, &v);
    *last = Some((spent.clone(), s.clone()));
    Ok((s, spent))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn followed_slugs_reads_live_follows() {
        let v: serde_json::Value = serde_json::from_str(
            r#"[{"is_live":true,"channel":{"slug":"Limonify","id":1}},{"channel":{"slug":"other"}},{"no":1}]"#,
        )
        .unwrap();
        assert_eq!(super::followed_slugs(&v), vec!["limonify", "other"]);
    }

    #[test]
    fn a_used_refresh_token_is_never_sent_twice() {
        let old = KickSaved {
            token: "t1".into(),
            refresh: "r1".into(),
            ..Default::default()
        };
        let mut last = None;
        let (first, spent) = fresh_from(&mut last, &old, |_| {
            Ok(serde_json::json!({"access_token": "t2", "refresh_token": "r2", "expires_in": 0}))
        })
        .unwrap();
        assert_eq!((&*first.token, &*first.refresh), ("t2", "r2"));
        assert_eq!(spent, ["r1"]);
        // it has ended too: renewed with the newest token
        let (second, spent) = fresh_from(&mut last, &first, |s| {
            assert_eq!(s.refresh, "r2");
            Ok(serde_json::json!({"access_token": "t3", "refresh_token": "r3"}))
        })
        .unwrap();
        // the app may still hold r2: the result must be accepted
        assert_eq!(spent, ["r1", "r2"]);
        // messages still carrying a sign-in one or two renewals old get the newest
        for stale in [&old, &first] {
            let (s, spent) = fresh_from(&mut last, stale, |_| panic!("asked Kick again")).unwrap();
            assert!(s == second);
            assert_eq!(spent, ["r1", "r2"]);
        }
        // another account is not answered with this one's sign-in
        let other = KickSaved {
            token: "o1".into(),
            refresh: "x1".into(),
            ..Default::default()
        };
        let (s, spent) = fresh_from(&mut last, &other, |_| {
            Ok(serde_json::json!({"access_token": "o2", "refresh_token": "x2"}))
        })
        .unwrap();
        assert_eq!((&*s.token, spent), ("o2", vec!["x1".to_string()]));
    }

    #[test]
    fn revoke_header_and_body_reach_the_server() {
        use std::io::{Read, Write};
        assert_eq!(basic("ab", "b"), "Basic YWI6Yg==");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = String::new();
            let mut buf = [0; 1024];
            while !request.ends_with("token=abc%3D") {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0, "request cut off");
                request.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
            request
        });
        let body = form(&[("token", "abc=")]);
        let status = crate::platforms::curl_secret_post(&url, &basic("ab", "b"), &body);
        assert_eq!(status, Ok(200));
        let request = server.join().unwrap();
        assert!(request.starts_with("POST / "), "{request}");
        assert!(request.contains("Authorization: Basic YWI6Yg==\r\n"));
        assert!(request.contains("application/x-www-form-urlencoded"));
    }

    #[test]
    fn authorize_url_has_pkce_and_redirect() {
        let u = authorize_url("cid", "st", "chal");
        assert!(
            u.starts_with("https://id.kick.com/oauth/authorize?response_type=code&client_id=cid")
        );
        assert!(u.contains("redirect_uri=http%3A%2F%2Flocalhost%3A38275"));
        assert!(u.contains("code_challenge_method=S256"));
        assert!(u.contains("scope=user%3Aread%20channel%3Aread"));
    }
}
