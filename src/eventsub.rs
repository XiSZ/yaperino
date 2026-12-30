//! Twitch EventSub over WebSocket, for the channels the signed-in account moderates:
//! AutoMod's held messages (automod.message.hold / .update v2), unban requests
//! (channel.unban_request.create / .resolve v1) and every moderation action
//! (channel.moderate v2, for the mod log). All official Twitch API.
//!
//! One background connection; it only opens while there's a channel to watch (Twitch
//! closes a connection that has no subscription after 10 seconds). Each kind is only
//! subscribed when the sign-in has its permissions, so older sign-ins keep working and
//! are asked to sign in again. After any drop it connects fresh and subscribes again.

use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use tungstenite::Message;

const URL: &str = "wss://eventsub.wss.twitch.tv/ws?keepalive_timeout_seconds=30";

/// What is subscribed per channel: (type, version, the permissions it needs).
const KINDS: &[(&str, &str, &[&str])] = &[
    ("automod.message.hold", "2", &["moderator:manage:automod"]),
    ("automod.message.update", "2", &["moderator:manage:automod"]),
    (
        "channel.unban_request.create",
        "1",
        &["moderator:manage:unban_requests"],
    ),
    (
        "channel.unban_request.resolve",
        "1",
        &["moderator:manage:unban_requests"],
    ),
    (
        "channel.moderate",
        "2",
        &[
            "moderator:manage:blocked_terms",
            "moderator:manage:chat_settings",
            "moderator:manage:unban_requests",
            "moderator:manage:banned_users",
            "moderator:manage:chat_messages",
            "moderator:manage:warnings",
            "moderator:read:moderators",
            "moderator:read:vips",
        ],
    ),
];

/// The sign-in the connection subscribes with.
#[derive(Clone, PartialEq)]
pub struct EsAuth {
    pub client_id: String,
    pub token: String,
    pub user_id: String,
    /// The sign-in's permissions (empty: unknown, everything is tried).
    pub scopes: Vec<String>,
}

pub enum EsCmd {
    Auth(Option<EsAuth>),
    /// Watch a channel: (login, Twitch id).
    Watch(String, String),
    Unwatch(String),
}

/// Between two tries for the channels in `State::retry`.
const RETRY_EVERY: Duration = Duration::from_secs(30);

/// What happened, per channel login.
#[derive(Debug, Clone, PartialEq)]
pub enum EsEvent {
    /// AutoMod held a message.
    Held(String, crate::chat::HeldMessage),
    /// A held message was handled: (channel, message id, status, moderator).
    HeldDone(String, String, String, String),
    UnbanRequest(String, crate::moderation::UnbanRequest),
    /// An unban request was handled: (channel, request id, status, moderator).
    UnbanResolved(String, String, String, String),
    /// A moderation action, for the mod log.
    Mod(String, crate::modlog::Entry),
    /// Something to tell in that channel's chat.
    Notice(String, String),
}

/// The running connection; dropping it ends the thread.
pub struct EventSub {
    tx: Sender<EsCmd>,
}

impl EventSub {
    pub fn start(emit: impl Fn(EsEvent) + Send + 'static) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || run(rx, emit));
        Self { tx }
    }

    pub fn send(&self, c: EsCmd) {
        let _ = self.tx.send(c);
    }
}

#[derive(Default)]
struct State {
    auth: Option<EsAuth>,
    /// login -> Twitch id
    watched: BTreeMap<String, String>,
    /// Channels where nothing could be subscribed (not a mod, or no permissions): not
    /// tried again until the sign-in changes.
    failed: HashSet<String>,
    /// Subscription ids per channel (to remove them when a chat closes).
    subs: HashMap<String, Vec<String>>,
    /// Channels Twitch couldn't be asked about properly: tried again while connected.
    retry: VecDeque<String>,
    /// The latest notification message ids (Twitch may send one twice).
    recent: VecDeque<String>,
    /// Twitch said the token is no longer valid (401): nothing is tried until a new sign-in.
    expired: bool,
}

impl State {
    /// False for a message id seen among the last few hundred.
    fn first_time(&mut self, id: &str) -> bool {
        if id.is_empty() {
            return true;
        }
        if self.recent.iter().any(|r| r == id) {
            return false;
        }
        if self.recent.len() >= 300 {
            self.recent.pop_front();
        }
        self.recent.push_back(id.to_string());
        true
    }

    fn wanted(&self) -> bool {
        self.auth.is_some()
            && !self.expired
            && self.watched.keys().any(|l| !self.failed.contains(l))
    }

    /// Applies a command; true when the sign-in changed.
    fn apply(&mut self, c: EsCmd) -> bool {
        match c {
            EsCmd::Auth(a) => {
                if a != self.auth {
                    self.auth = a;
                    self.failed.clear();
                    self.subs.clear();
                    self.expired = false;
                    return true;
                }
            }
            EsCmd::Watch(login, id) => {
                self.watched.insert(login, id);
            }
            EsCmd::Unwatch(login) => {
                self.watched.remove(&login);
                self.failed.remove(&login);
                self.retry.retain(|l| *l != login);
                self.subs.remove(&login);
            }
        }
        false
    }
}

fn run(rx: Receiver<EsCmd>, emit: impl Fn(EsEvent)) {
    let mut st = State::default();
    let mut backoff = 0u64;
    loop {
        while !st.wanted() {
            match rx.recv() {
                Ok(c) => {
                    st.apply(c);
                }
                Err(_) => return,
            }
        }
        if backoff > 0 {
            std::thread::sleep(Duration::from_secs(backoff));
        }
        let started = Instant::now();
        match session(&mut st, &rx, &emit) {
            Ok(true) => return,
            Ok(false) => backoff = 0,
            // an expired sign-in waits for a new one, then connects right away
            Err(_) if st.expired => backoff = 0,
            Err(_) => backoff = crate::chat::next_backoff(backoff, started.elapsed()),
        }
    }
}

/// Connects and waits for the welcome: (socket, session id, keepalive seconds).
fn connect(url: &str) -> Result<(crate::ws::Ws, String, u64), String> {
    let mut ws = crate::ws::connect(url, Duration::from_millis(200))?;
    // the welcome carries the session id the subscriptions are made for
    let start = Instant::now();
    loop {
        if start.elapsed() > Duration::from_secs(15) {
            return Err("no welcome from Twitch".into());
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                if let Some((id, keepalive)) = parse_welcome(&t) {
                    return Ok((ws, id, keepalive));
                }
            }
            Ok(Message::Close(_)) => return Err("closed".into()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// One connection. Ok(true): the app is gone; Ok(false): connect again; Err: connect
/// again after the backoff (network trouble, Twitch busy).
fn session(st: &mut State, rx: &Receiver<EsCmd>, emit: &impl Fn(EsEvent)) -> Result<bool, String> {
    let (mut ws, mut session_id, mut keepalive) = connect(URL)?;
    st.subs.clear();
    st.retry.clear();
    let channels: Vec<(String, String)> = st
        .watched
        .iter()
        .filter(|(l, _)| !st.failed.contains(*l))
        .map(|(l, id)| (l.clone(), id.clone()))
        .collect();
    for (login, id) in channels {
        subscribe(st, &session_id, &login, &id, emit, &helix)?;
    }
    let mut last = Instant::now();
    let mut last_retry = Instant::now();
    loop {
        let asking = Instant::now();
        loop {
            match rx.try_recv() {
                Ok(EsCmd::Watch(login, id)) => {
                    let new = st.watched.get(&login) != Some(&id);
                    st.watched.insert(login.clone(), id.clone());
                    if new && !st.subs.contains_key(&login) {
                        subscribe(st, &session_id, &login, &id, emit, &helix)?;
                    }
                }
                Ok(EsCmd::Unwatch(login)) => {
                    st.watched.remove(&login);
                    st.failed.remove(&login);
                    st.retry.retain(|l| *l != login);
                    if let (Some(ids), Some(a)) = (st.subs.remove(&login), st.auth.as_ref()) {
                        // an empty id is a 409 "already there": nothing to remove by id
                        for id in ids.into_iter().filter(|id| !id.is_empty()) {
                            let _ = helix(
                                a,
                                "DELETE",
                                &format!("eventsub/subscriptions?id={id}"),
                                None,
                            );
                        }
                    }
                }
                Ok(c) => {
                    if st.apply(c) {
                        let _ = ws.close(None);
                        return Ok(false);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return Ok(true),
            }
        }
        // one channel at a time: a request can take 15 s
        if last_retry.elapsed() > RETRY_EVERY {
            if let Some(login) = st.retry.pop_front() {
                if let Some(id) = st.watched.get(&login).cloned() {
                    subscribe(st, &session_id, &login, &id, emit, &helix)?;
                }
            }
            last_retry = Instant::now();
        }
        // nothing was read while Twitch was asked: that isn't its silence
        last += asking.elapsed();
        if st.subs.is_empty() {
            // Twitch closes a connection without subscriptions anyway
            let _ = ws.close(None);
            return without_subs(st);
        }
        // Twitch sends something at least every keepalive period
        if last.elapsed() > Duration::from_secs(keepalive + 10) {
            return Err("Twitch stopped answering".into());
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                last = Instant::now();
                let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                match v["metadata"]["message_type"].as_str().unwrap_or_default() {
                    "notification" => {
                        // Twitch may send a message more than once (e.g. around a reconnect)
                        if st.first_time(v["metadata"]["message_id"].as_str().unwrap_or_default()) {
                            if let Some(e) = parse_notification(&v) {
                                emit(e);
                            }
                        }
                    }
                    // Twitch moves the subscriptions to reconnect_url (no events lost);
                    // without one, a fresh connection subscribes again
                    "session_reconnect" => {
                        let Some(url) = v["payload"]["session"]["reconnect_url"].as_str() else {
                            let _ = ws.close(None);
                            return Ok(false);
                        };
                        let (new, id, k) = connect(url)?;
                        let _ = ws.close(None);
                        ws = new;
                        session_id = id;
                        keepalive = k;
                        last = Instant::now();
                    }
                    _ => {}
                }
            }
            Ok(Message::Close(_)) => return Err("closed by Twitch".into()),
            Ok(_) => last = Instant::now(),
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// How a session without any subscription ends: with channels left to ask again it's an
/// error, so the next connect waits.
fn without_subs(st: &State) -> Result<bool, String> {
    if st.retry.is_empty() {
        Ok(false)
    } else {
        Err("couldn't subscribe any channel".into())
    }
}

/// Twitch's welcome: (session id, keepalive seconds).
fn parse_welcome(text: &str) -> Option<(String, u64)> {
    let v: Value = serde_json::from_str(text).ok()?;
    if v["metadata"]["message_type"] != "session_welcome" {
        return None;
    }
    let s = &v["payload"]["session"];
    let id = s["id"].as_str().filter(|id| !id.is_empty())?;
    Some((
        id.to_string(),
        s["keepalive_timeout_seconds"].as_u64().unwrap_or(30),
    ))
}

/// What a subscribe answer means.
#[derive(Debug, PartialEq)]
enum SubResult {
    /// Subscribed (the id; empty for a 409 "already there", counted as subscribed).
    Made(String),
    /// Twitch won't do it (not a moderator there, permissions): asking again won't help.
    Refused,
    /// 401: the sign-in expired; wait for a new one instead of asking again.
    Expired,
    /// Network error, 400 (e.g. the session already closed), 429, 5xx ...: try again later.
    Retry,
}

fn sub_result(r: &Result<(u16, String), String>) -> SubResult {
    match r {
        Ok((202, body)) => {
            let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            SubResult::Made(s(&v["data"][0]["id"]))
        }
        Ok((409, _)) => SubResult::Made(String::new()),
        Ok((401, _)) => SubResult::Expired,
        Ok((403 | 404, _)) => SubResult::Refused,
        _ => SubResult::Retry,
    }
}

/// Subscribes a channel's kinds; tells the chat once when permissions are missing. When
/// Twitch couldn't be asked properly the channel goes to `retry` and the others stay
/// connected; only a refusal puts it in `failed`. Err: the sign-in expired.
fn subscribe(
    st: &mut State,
    session_id: &str,
    login: &str,
    id: &str,
    emit: &impl Fn(EsEvent),
    ask: &impl Fn(&EsAuth, &str, &str, Option<Value>) -> Result<(u16, String), String>,
) -> Result<(), String> {
    let Some(auth) = st.auth.clone() else {
        return Ok(());
    };
    let mut ids = Vec::new();
    let mut missing = false;
    for (kind, version, needs) in KINDS {
        if !auth.scopes.is_empty() && !needs.iter().all(|s| auth.scopes.iter().any(|h| h == s)) {
            missing = true;
            continue;
        }
        let body = serde_json::json!({
            "type": kind,
            "version": version,
            "condition": {"broadcaster_user_id": id, "moderator_user_id": auth.user_id},
            "transport": {"method": "websocket", "session_id": session_id},
        });
        match sub_result(&ask(&auth, "POST", "eventsub/subscriptions", Some(body))) {
            SubResult::Made(sub) => ids.push(sub),
            SubResult::Refused => {}
            SubResult::Expired => {
                st.expired = true;
                emit(EsEvent::Notice(
                    login.to_string(),
                    "Twitch says the sign-in has expired: sign in to Twitch again (Settings > Accounts) for AutoMod, unban requests and the mod log.".into(),
                ));
                return Err("sign-in expired".into());
            }
            SubResult::Retry => {
                // what was made stays, to be removed when the chat closes
                if !ids.is_empty() {
                    st.subs.entry(login.to_string()).or_default().extend(ids);
                }
                st.retry.push_back(login.to_string());
                return Ok(());
            }
        }
    }
    if missing {
        emit(EsEvent::Notice(
            login.to_string(),
            "AutoMod, unban requests and the mod log need new Twitch permissions: sign in to Twitch again (Settings > Accounts).".into(),
        ));
    }
    if ids.is_empty() {
        // refused or no permissions: not tried again until the sign-in changes
        st.failed.insert(login.to_string());
    } else {
        st.subs.entry(login.to_string()).or_default().extend(ids);
    }
    Ok(())
}

fn helix(
    a: &EsAuth,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Result<(u16, String), String> {
    let auth = crate::moderation::ModAuth {
        client_id: a.client_id.clone(),
        token: a.token.clone(),
        user_id: a.user_id.clone(),
    };
    crate::moderation::helix(&auth, method, path, body)
}

/// The clock time of a Twitch timestamp, in local time like chat lines ("HH:MM").
fn clock_of(ts: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(ts)
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_else(|_| chrono::Local::now().format("%H:%M").to_string())
}

fn unix_of(ts: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(ts)
        .map(|t| t.timestamp())
        .unwrap_or_else(|_| chrono::Utc::now().timestamp())
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// A notification message -> what happened.
pub fn parse_notification(v: &Value) -> Option<EsEvent> {
    let kind = v["payload"]["subscription"]["type"]
        .as_str()
        .or_else(|| v["metadata"]["subscription_type"].as_str())?;
    let ev = &v["payload"]["event"];
    let channel = ev["broadcaster_user_login"].as_str()?.to_lowercase();
    let when = v["metadata"]["message_timestamp"]
        .as_str()
        .unwrap_or_default();
    Some(match kind {
        "automod.message.hold" => {
            let reason = match ev["reason"].as_str() {
                Some("blocked_term") => {
                    let terms: Vec<String> = ev["blocked_term"]["terms_found"]
                        .as_array()
                        .map(|t| {
                            t.iter()
                                .filter_map(|x| x["term"].as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default();
                    if terms.is_empty() {
                        "blocked term".to_string()
                    } else {
                        format!("blocked term: {}", terms.join(", "))
                    }
                }
                Some("blocked_link") => "blocked link".into(),
                _ => {
                    let cat = s(&ev["automod"]["category"]);
                    let level = ev["automod"]["level"].as_u64().unwrap_or(0);
                    if cat.is_empty() {
                        "AutoMod".into()
                    } else {
                        format!("{cat}, level {level}")
                    }
                }
            };
            EsEvent::Held(
                channel,
                crate::chat::HeldMessage {
                    time: clock_of(ev["held_at"].as_str().unwrap_or(when)),
                    msg_id: s(&ev["message_id"]),
                    user_id: s(&ev["user_id"]),
                    user: s(&ev["user_name"]),
                    text: s(&ev["message"]["text"]),
                    reason,
                    status: String::new(),
                },
            )
        }
        "automod.message.update" => EsEvent::HeldDone(
            channel,
            s(&ev["message_id"]),
            s(&ev["status"]).to_lowercase(),
            s(&ev["moderator_user_name"]),
        ),
        "channel.unban_request.create" => EsEvent::UnbanRequest(
            channel,
            crate::moderation::UnbanRequest {
                id: s(&ev["id"]),
                user_id: s(&ev["user_id"]),
                user_login: s(&ev["user_login"]),
                user_name: s(&ev["user_name"]),
                text: s(&ev["text"]),
                created_at: s(&ev["created_at"]),
                status: "pending".into(),
                ..Default::default()
            },
        ),
        "channel.unban_request.resolve" => EsEvent::UnbanResolved(
            channel,
            s(&ev["id"]),
            s(&ev["status"]),
            s(&ev["moderator_user_name"]),
        ),
        "channel.moderate" => {
            EsEvent::Mod(channel, crate::modlog::from_moderate(ev, unix_of(when))?)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(kind: &str, event: Value) -> Value {
        serde_json::json!({
            "metadata": {"message_type": "notification", "message_timestamp": "2026-11-17T20:00:00Z", "subscription_type": kind},
            "payload": {"subscription": {"type": kind, "version": "2"}, "event": event}
        })
    }

    #[test]
    fn the_welcome_gives_the_session() {
        let w = r#"{"metadata":{"message_id":"96a3f3b5-5dec-4eed-908e-e11ee657416c","message_type":"session_welcome","message_timestamp":"2023-07-19T14:56:51.634234626Z"},"payload":{"session":{"id":"AQoQILE98gtqShGmLD7AM6yJThAB","status":"connected","connected_at":"2023-07-19T14:56:51.616329898Z","keepalive_timeout_seconds":10,"reconnect_url":null}}}"#;
        assert_eq!(
            parse_welcome(w),
            Some(("AQoQILE98gtqShGmLD7AM6yJThAB".into(), 10))
        );
        assert_eq!(
            parse_welcome(r#"{"metadata":{"message_type":"session_keepalive"}}"#),
            None
        );
    }

    #[test]
    fn only_refusals_block_a_channel() {
        let made = Ok((202, r#"{"data":[{"id":"abc"}]}"#.to_string()));
        assert_eq!(sub_result(&made), SubResult::Made("abc".into()));
        assert_eq!(
            sub_result(&Ok((409, String::new()))),
            SubResult::Made(String::new())
        );
        assert_eq!(sub_result(&Ok((403, String::new()))), SubResult::Refused);
        assert_eq!(sub_result(&Ok((401, String::new()))), SubResult::Expired);
        for code in [400, 429, 500, 503] {
            assert_eq!(sub_result(&Ok((code, String::new()))), SubResult::Retry);
        }
        assert_eq!(sub_result(&Err("timeout".into())), SubResult::Retry);
    }

    #[test]
    fn repeated_notifications_are_dropped() {
        let mut st = State::default();
        assert!(st.first_time("a"));
        assert!(!st.first_time("a"));
        assert!(st.first_time(""));
        assert!(st.first_time(""));
        for i in 0..300 {
            st.first_time(&i.to_string());
        }
        assert!(st.recent.len() <= 300);
        assert!(st.first_time("a"));
    }

    #[test]
    fn one_failing_channel_keeps_the_others() {
        let mut st = State::default();
        st.apply(EsCmd::Auth(Some(EsAuth {
            client_id: String::new(),
            token: String::new(),
            user_id: "1".into(),
            scopes: Vec::new(),
        })));
        for (login, id) in [("busy", "10"), ("fine", "20")] {
            st.apply(EsCmd::Watch(login.into(), id.into()));
        }
        let made = |id: &str| Ok((202, format!(r#"{{"data":[{{"id":"{id}"}}]}}"#)));
        // "busy": the first kind works, the next one gets a server error
        let ask = |_: &EsAuth, _: &str, _: &str, body: Option<Value>| {
            let body = body.unwrap();
            if body["condition"]["broadcaster_user_id"] == "20" {
                made("f")
            } else if body["type"] == KINDS[0].0 {
                made("b")
            } else {
                Ok((503, String::new()))
            }
        };
        subscribe(&mut st, "s", "busy", "10", &|_| {}, &ask).unwrap();
        subscribe(&mut st, "s", "fine", "20", &|_| {}, &ask).unwrap();
        assert_eq!(st.retry, ["busy"]);
        assert_eq!(st.subs["busy"], ["b"]);
        assert_eq!(st.subs["fine"].len(), KINDS.len());
        assert!(st.failed.is_empty());

        // asked again: "already there" (409) doesn't lose the id made before
        let login = st.retry.pop_front().unwrap();
        subscribe(&mut st, "s", &login, "10", &|_| {}, &|_, _, _, _| {
            Ok((409, String::new()))
        })
        .unwrap();
        assert!(st.retry.is_empty());
        assert_eq!(st.subs["busy"][0], "b");

        // nothing subscribed: wait before the next connect, unless all were refused
        st.subs.clear();
        assert_eq!(without_subs(&st), Ok(false));
        subscribe(&mut st, "s", "busy", "10", &|_| {}, &|_, _, _, _| {
            Err("no network".into())
        })
        .unwrap();
        assert!(st.subs.is_empty() && without_subs(&st).is_err());
        st.apply(EsCmd::Unwatch("busy".into()));
        assert!(st.retry.is_empty());
    }

    /// Network: Twitch's EventSub server answers with a welcome (no sign-in needed for that;
    /// nothing is subscribed). `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn twitch_eventsub_says_welcome() {
        let mut ws = crate::ws::connect(URL, Duration::from_secs(10)).expect("connect");
        // Twitch may ping first; the welcome is the first text message
        let text = (0..10)
            .find_map(|_| match ws.read().expect("read") {
                Message::Text(t) => Some(t.to_string()),
                _ => None,
            })
            .expect("a text message");
        let (id, keepalive) = parse_welcome(&text).expect("a welcome");
        assert!(!id.is_empty());
        assert_eq!(keepalive, 30);
        let _ = ws.close(None);
    }

    #[test]
    fn held_messages_and_their_outcome() {
        let hold = note(
            "automod.message.hold",
            serde_json::json!({
                "broadcaster_user_id": "1337", "broadcaster_user_login": "blah", "broadcaster_user_name": "blah",
                "user_id": "4242", "user_login": "baduser", "user_name": "baduser",
                "message_id": "bad-message-id",
                "message": {"text": "This is a bad message… pogchamp", "fragments": []},
                "reason": "automod",
                "automod": {"category": "aggressive", "level": 1, "boundaries": []},
                "blocked_term": null,
                "held_at": "2022-12-02T15:00:00.00Z"
            }),
        );
        match parse_notification(&hold) {
            Some(EsEvent::Held(ch, m)) => {
                assert_eq!(ch, "blah");
                assert_eq!(m.msg_id, "bad-message-id");
                assert_eq!(m.user_id, "4242");
                assert_eq!(m.user, "baduser");
                assert_eq!(m.reason, "aggressive, level 1");
                assert!(m.status.is_empty());
            }
            e => panic!("{e:?}"),
        }
        let update = note(
            "automod.message.update",
            serde_json::json!({
                "broadcaster_user_login": "blah", "message_id": "bad-message-id",
                "moderator_user_name": "the_mod", "status": "Approved"
            }),
        );
        assert_eq!(
            parse_notification(&update),
            Some(EsEvent::HeldDone(
                "blah".into(),
                "bad-message-id".into(),
                "approved".into(),
                "the_mod".into()
            ))
        );
    }

    #[test]
    fn unban_requests_arrive_and_get_resolved() {
        let create = note(
            "channel.unban_request.create",
            serde_json::json!({
                "id": "60", "broadcaster_user_id": "1337", "broadcaster_user_login": "cool_user",
                "broadcaster_user_name": "Cool_User", "user_id": "1339", "user_login": "not_cool_user",
                "user_name": "Not_Cool_User", "text": "unban me",
                "created_at": "2023-11-16T10:11:12.634234626Z"
            }),
        );
        match parse_notification(&create) {
            Some(EsEvent::UnbanRequest(ch, r)) => {
                assert_eq!(ch, "cool_user");
                assert_eq!(
                    (r.id.as_str(), r.user_login.as_str()),
                    ("60", "not_cool_user")
                );
                assert_eq!(r.text, "unban me");
                assert_eq!(r.status, "pending");
            }
            e => panic!("{e:?}"),
        }
        let resolve = note(
            "channel.unban_request.resolve",
            serde_json::json!({
                "id": "60", "broadcaster_user_login": "cool_user", "moderator_user_name": "Cool_User",
                "user_login": "not_cool_user", "resolution_text": "no", "status": "denied"
            }),
        );
        assert_eq!(
            parse_notification(&resolve),
            Some(EsEvent::UnbanResolved(
                "cool_user".into(),
                "60".into(),
                "denied".into(),
                "Cool_User".into()
            ))
        );
    }

    #[test]
    fn mod_actions_go_to_the_mod_log() {
        let warn = note(
            "channel.moderate",
            serde_json::json!({
                "broadcaster_user_id": "423374343", "broadcaster_user_login": "glowillig",
                "moderator_user_login": "lezzy", "moderator_user_name": "Lezzy",
                "action": "warn",
                "warn": {"user_id": "141981764", "user_login": "twitchdev", "user_name": "TwitchDev", "reason": "cut it out", "chat_rules_cited": null}
            }),
        );
        match parse_notification(&warn) {
            Some(EsEvent::Mod(ch, e)) => {
                assert_eq!(ch, "glowillig");
                assert_eq!(e.describe(), "Lezzy warned twitchdev: cut it out");
            }
            e => panic!("{e:?}"),
        }
        // anything else Twitch might send is ignored
        assert_eq!(
            parse_notification(&note(
                "channel.follow",
                serde_json::json!({"broadcaster_user_login": "x"})
            )),
            None
        );
    }
}
