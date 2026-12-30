//! Who is live on Twitch, asked in the background.
//!
//! Signed in, everything comes from Twitch's own API (Helix): the followed channels
//! that are live (`streams/followed`), and the other channels in the list (joined in a
//! tab or added by hand) through `streams?user_login=`, 100 at a time. Without a
//! sign-in, those other channels are asked from api.ivr.fi instead. Kick, YouTube and
//! TikTok are checked by `platforms::LinkChecker` alongside.

use crate::model::{parse_iso8601, Stream};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

pub const BATCH: usize = 50;
pub const TIMEOUT_MS: u64 = 10_000;
pub const IVR_URL: &str = "https://api.ivr.fi/v2/twitch/user?login=";
pub const HELIX_STREAMS: &str = "https://api.twitch.tv/helix/streams";

pub fn valid_login(name: &str) -> Option<String> {
    let n = name.trim().trim_start_matches('#').to_lowercase();
    if !n.is_empty() && n.len() <= 25 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Some(n)
    } else {
        None
    }
}

pub fn merge_lists(primary: Vec<String>, extra: &[String]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for n in extra.iter().cloned().chain(primary) {
        if seen.insert(n.clone()) {
            out.push(n);
        }
    }
    out
}

fn stream_from_user(user: &Value, index: usize) -> Option<Stream> {
    let login = user.get("login")?.as_str()?.to_string();
    let stream = user.get("stream")?;
    if !stream.is_object() {
        return None; // offline: IVR sends null
    }
    let display_name = user
        .get("displayName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&login)
        .to_string();
    let title = stream
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let game = stream
        .get("game")
        .and_then(|g| g.get("displayName").or_else(|| g.get("name")))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let viewers = stream
        .get("viewersCount")
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .unwrap_or(0);
    let started = stream
        .get("createdAt")
        .and_then(Value::as_str)
        .and_then(parse_iso8601)
        .unwrap_or_else(crate::model::now_unix);
    Some(Stream {
        group: login.clone(),
        login,
        display_name,
        title,
        game,
        viewers,
        started,
        status_changed: started,
        list_index: index,
        platform: crate::platforms::Platform::Twitch,
    })
}

/// The channels a check got no answer about: they may still be live. Named as `Stream::login`.
#[derive(Clone, Default)]
pub struct Unsure {
    pub channels: HashSet<String>,
    /// The follows weren't answered: every Twitch channel but these may still be live.
    pub twitch_except: Option<HashSet<String>>,
    /// Nothing is known about any Kick, YouTube or TikTok channel.
    pub other: bool,
}

impl Unsure {
    pub fn has(&self, login: &str) -> bool {
        self.channels.contains(login)
            || if login.contains(':') {
                self.other
            } else {
                self.twitch_except
                    .as_ref()
                    .is_some_and(|answered| !answered.contains(login))
            }
    }
}

pub struct FetchResult {
    pub streams: Vec<Stream>,
    pub unsure: Unsure,
    pub error: Option<String>,
    /// How many live streams came from the account's follows (None = not signed in).
    pub followed: Option<usize>,
    /// Twitch refused the account's token (401): load the sign-in again.
    pub auth_failed: bool,
    /// Kick / YouTube / TikTok results for linked channels.
    pub other: Option<crate::platforms::OtherLive>,
    /// Every channel the account follows (live or not), when signed in.
    pub follows: Option<Vec<String>>,
    /// Only Twitch, sent early on the first check so the list shows at once; the full
    /// result (with Kick, YouTube and TikTok) follows.
    pub partial: bool,
}

/// The signed-in account, for Helix calls.
#[derive(Clone)]
pub struct Auth {
    pub client_id: String,
    pub token: String,
    pub user_id: String,
}

pub const HELIX_FOLLOWED: &str = "https://api.twitch.tv/helix/streams/followed";
pub const HELIX_PAGE: usize = 100;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(TIMEOUT_MS)))
        .http_status_as_error(false)
        .user_agent("Yaperino/0.2")
        .build()
        .into()
}

fn stream_from_helix(v: &Value, index: usize) -> Option<Stream> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let login = s("user_login");
    if login.is_empty() {
        return None;
    }
    let name = s("user_name");
    Some(Stream {
        display_name: if name.is_empty() { login.clone() } else { name },
        login,
        title: s("title").trim().to_string(),
        game: s("game_name"),
        viewers: v.get("viewer_count").and_then(Value::as_u64).unwrap_or(0),
        started: parse_iso8601(&s("started_at")).unwrap_or_else(crate::model::now_unix),
        status_changed: 0,
        list_index: index,
        platform: crate::platforms::Platform::Twitch,
        group: String::new(),
    })
}

/// Every live stream the account follows (all pages). Err(true) = token refused.
fn fetch_followed(agent: &ureq::Agent, auth: &Auth) -> Result<Vec<Stream>, (bool, String)> {
    let mut out = Vec::new();
    let mut cursor = String::new();
    for _ in 0..50 {
        let mut url = format!(
            "{HELIX_FOLLOWED}?user_id={}&first={HELIX_PAGE}",
            auth.user_id
        );
        if !cursor.is_empty() {
            url.push_str("&after=");
            url.push_str(&cursor);
        }
        let mut r = agent
            .get(&url)
            .header("Authorization", &format!("Bearer {}", auth.token))
            .header("Client-Id", &auth.client_id)
            .call()
            .map_err(|e| (false, e.to_string()))?;
        if r.status() == 401 {
            return Err((true, "Twitch refused the sign-in".into()));
        }
        if r.status() != 200 {
            return Err((false, format!("Twitch answered {}", r.status())));
        }
        let v: Value = r
            .body_mut()
            .read_json()
            .map_err(|e| (false, e.to_string()))?;
        if let Some(items) = v.get("data").and_then(Value::as_array) {
            for item in items {
                if let Some(s) = stream_from_helix(item, out.len()) {
                    out.push(s);
                }
            }
        }
        cursor = v
            .get("pagination")
            .and_then(|p| p.get("cursor"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if cursor.is_empty() {
            break;
        }
    }
    Ok(out)
}

/// Live state for joined and added channels, plus (signed in) every
/// followed live stream. Duplicates are merged; the Twitch (Helix) data wins.
pub fn fetch_live(list: &[String], auth: Option<&Auth>) -> FetchResult {
    let agent = agent();
    let mut streams: Vec<Stream> = Vec::new();
    let mut error = None;
    let mut followed = None;
    let mut auth_failed = false;
    let mut unsure = Unsure::default();
    if let Some(a) = auth {
        match fetch_followed(&agent, a) {
            Ok(f) => {
                followed = Some(f.len());
                streams = f;
            }
            Err((refused, e)) => {
                auth_failed = refused;
                error = Some(e);
                unsure.twitch_except = Some(HashSet::new());
            }
        }
    }
    let have: HashSet<String> = streams.iter().map(|s| s.login.clone()).collect();
    let rest: Vec<String> = list
        .iter()
        .filter(|l| !have.contains(*l))
        .cloned()
        .collect();
    let position: std::collections::HashMap<&str, usize> = list
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i))
        .collect();
    if let Some(a) = auth {
        // channels not followed (joined in a tab, added by hand): Twitch's own API too
        for batch in rest.chunks(HELIX_PAGE) {
            let logins: Vec<String> = batch.iter().map(|l| format!("user_login={l}")).collect();
            let url = format!("{HELIX_STREAMS}?first={HELIX_PAGE}&{}", logins.join("&"));
            let answer = agent
                .get(&url)
                .header("Authorization", &format!("Bearer {}", a.token))
                .header("Client-Id", &a.client_id)
                .call()
                .map_err(|e| e.to_string())
                .and_then(|mut r| {
                    if r.status() == 200 {
                        r.body_mut().read_json::<Value>().map_err(|e| e.to_string())
                    } else {
                        Err(format!("Twitch answered {}", r.status()))
                    }
                });
            match answer {
                Ok(v) => {
                    if let Some(answered) = &mut unsure.twitch_except {
                        answered.extend(batch.iter().cloned());
                    }
                    for item in v
                        .get("data")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        let idx = item
                            .get("user_login")
                            .and_then(Value::as_str)
                            .and_then(|l| position.get(l).copied())
                            .unwrap_or(usize::MAX);
                        if let Some(s) = stream_from_helix(item, idx) {
                            if !have.contains(&s.login) {
                                streams.push(s);
                            }
                        }
                    }
                }
                Err(e) => {
                    error = Some(e);
                    unsure.channels.extend(batch.iter().cloned());
                }
            }
        }
        return FetchResult {
            streams,
            unsure,
            error,
            followed,
            auth_failed,
            other: None,
            follows: None,
            partial: false,
        };
    }
    // not signed in: api.ivr.fi, which needs no account
    for batch in rest.chunks(BATCH) {
        let url = format!("{IVR_URL}{}", batch.join(","));
        let answer = agent
            .get(&url)
            .call()
            .map_err(|e| e.to_string())
            .and_then(|mut r| r.body_mut().read_json::<Value>().map_err(|e| e.to_string()));
        match answer {
            Ok(Value::Array(users)) => {
                for u in &users {
                    let idx = u
                        .get("login")
                        .and_then(Value::as_str)
                        .and_then(|l| position.get(l).copied())
                        .unwrap_or(usize::MAX);
                    if let Some(s) = stream_from_user(u, idx) {
                        if !have.contains(&s.login) {
                            streams.push(s);
                        }
                    }
                }
            }
            bad => {
                error = Some(
                    bad.err()
                        .unwrap_or_else(|| "unexpected answer from api.ivr.fi".into()),
                );
                unsure.channels.extend(batch.iter().cloned());
            }
        }
    }
    FetchResult {
        streams,
        unsure,
        error,
        followed,
        auth_failed,
        other: None,
        follows: None,
        partial: false,
    }
}

pub const HELIX_FOLLOWS: &str = "https://api.twitch.tv/helix/channels/followed";
/// The follow list (live or not) is asked again after this long.
pub const FOLLOWS_EVERY: Duration = Duration::from_secs(15 * 60);

/// Every channel the account follows (live or not), for finding them on other platforms by name.
pub fn fetch_follow_list(agent: &ureq::Agent, auth: &Auth) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cursor = String::new();
    for _ in 0..100 {
        let mut url = format!(
            "{HELIX_FOLLOWS}?user_id={}&first={HELIX_PAGE}",
            auth.user_id
        );
        if !cursor.is_empty() {
            url.push_str("&after=");
            url.push_str(&cursor);
        }
        let mut r = agent
            .get(&url)
            .header("Authorization", &format!("Bearer {}", auth.token))
            .header("Client-Id", &auth.client_id)
            .call()
            .map_err(|e| e.to_string())?;
        if r.status() != 200 {
            return Err(format!("Twitch answered {}", r.status()));
        }
        let v: Value = r.body_mut().read_json().map_err(|e| e.to_string())?;
        if let Some(items) = v.get("data").and_then(Value::as_array) {
            out.extend(
                items
                    .iter()
                    .filter_map(|i| i.get("broadcaster_login").and_then(Value::as_str))
                    .filter_map(valid_login),
            );
        }
        cursor = v
            .pointer("/pagination/cursor")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if cursor.is_empty() {
            break;
        }
    }
    Ok(out)
}

pub enum Job {
    /// Channel list, Twitch account, channels on other platforms (group -> links), the
    /// groups with an open tab, and the kick.com / youtube.com sign-ins (their follows).
    Check(
        Vec<String>,
        Option<Auth>,
        Vec<(String, crate::platforms::Links)>,
        HashSet<String>,
        Follows,
    ),
}

/// The kick.com and youtube.com sign-ins, to list who they follow when live.
#[derive(Default)]
pub struct Follows {
    pub kick: Option<crate::weblogin::WebSession>,
    pub youtube: Option<crate::weblogin::WebSession>,
}

/// How often the YouTube Subscriptions feed is asked (a big page; Kick's list is small
/// and asked every round).
const YOUTUBE_FOLLOWS_EVERY: Duration = Duration::from_secs(300);

/// Adds the live followed Kick / YouTube channels to `links`, each as its own group (the
/// tab key a chat opened from the list gets), keeping the last answer when asking fails.
fn add_follows(
    links: &mut Vec<(String, crate::platforms::Links)>,
    f: &Follows,
    kick: &mut Vec<String>,
    youtube: &mut Option<(std::time::Instant, Vec<String>)>,
) {
    match &f.kick {
        Some(s) => {
            if let Ok(l) = crate::kick_auth::web_followed_live(s) {
                *kick = l;
            }
        }
        None => kick.clear(),
    }
    match &f.youtube {
        Some(s) => {
            if youtube
                .as_ref()
                .is_none_or(|(at, _)| at.elapsed() >= YOUTUBE_FOLLOWS_EVERY)
            {
                if let Ok(l) = crate::youtube_auth::web_followed_live(s) {
                    *youtube = Some((std::time::Instant::now(), l));
                }
            }
        }
        None => *youtube = None,
    }
    // channels already linked to a Twitch channel stay there; the others go first, so
    // they are checked first (they're known to be live) in a round that has to be split up
    use crate::platforms::Platform;
    let known = |p: Platform, n: &str| {
        links
            .iter()
            .any(|(_, l)| l.get(p).trim().eq_ignore_ascii_case(n))
    };
    let mut first: Vec<(String, crate::platforms::Links)> = Vec::new();
    for slug in kick.iter().filter(|s| !known(Platform::Kick, s)) {
        first.push((
            format!("kick:{slug}"),
            crate::platforms::Links {
                kick: slug.clone(),
                ..Default::default()
            },
        ));
    }
    let ids = youtube.iter().flat_map(|(_, l)| l);
    for id in ids.filter(|id| !known(Platform::YouTube, id)) {
        first.push((
            format!("youtube:{id}"),
            crate::platforms::Links {
                youtube: id.clone(),
                ..Default::default()
            },
        ));
    }
    links.splice(0..0, first);
}

/// A background worker so the window never freezes while asking.
pub fn spawn_worker(ctx: egui::Context) -> (Sender<Job>, Receiver<FetchResult>) {
    let (job_tx, job_rx) = std::sync::mpsc::channel::<Job>();
    let (res_tx, res_rx) = std::sync::mpsc::channel::<FetchResult>();
    std::thread::spawn(move || {
        let mut checker = crate::platforms::LinkChecker::default();
        let mut follows: Option<(std::time::Instant, String, Vec<String>)> = None;
        let mut first = true;
        let (mut kick_follows, mut youtube_follows) = (Vec::new(), None);
        while let Ok(Job::Check(list, auth, mut links, open, f)) = job_rx.recv() {
            // a panic in one round must not end the worker: the app would wait for an answer
            // forever ("updating..." stays, no more checks); it gets an error result instead
            let round = std::panic::AssertUnwindSafe(|| {
                // after the links, so a followed channel already linked to a Twitch channel stays there
                add_follows(&mut links, &f, &mut kick_follows, &mut youtube_follows);
                // other platforms in parallel with Twitch
                let other = std::thread::scope(|s| {
                    let h = (!links.is_empty()).then(|| s.spawn(|| checker.check(&links, &open)));
                    let mut r = fetch_live(&list, auth.as_ref());
                    // first check after starting: show Twitch's answer at once instead of
                    // waiting for every Kick / YouTube / TikTok channel (that can take a while)
                    if first && h.as_ref().is_some_and(|h| !h.is_finished()) {
                        let _ = res_tx.send(FetchResult {
                            streams: r.streams.clone(),
                            unsure: r.unsure.clone(),
                            error: r.error.clone(),
                            followed: r.followed,
                            auth_failed: r.auth_failed,
                            other: None,
                            follows: None,
                            partial: true,
                        });
                        ctx.request_repaint();
                    }
                    first = false;
                    // the whole follow list, now and then (for name matching on other platforms)
                    if let Some(a) = &auth {
                        let stale = follows.as_ref().is_none_or(|(at, user, _)| {
                            *user != a.user_id || at.elapsed() >= FOLLOWS_EVERY
                        });
                        if stale {
                            if let Ok(f) = fetch_follow_list(&agent(), a) {
                                follows = Some((std::time::Instant::now(), a.user_id.clone(), f));
                            }
                        }
                        r.follows = follows
                            .as_ref()
                            .filter(|(_, u, _)| *u == a.user_id)
                            .map(|(_, _, f)| f.clone());
                    }
                    (h.and_then(|h| h.join().ok()), r)
                });
                let (other, mut r) = other;
                if let Some(o) = other {
                    r.streams.extend(o.streams.iter().cloned());
                    r.unsure.channels.extend(o.unsure.iter().cloned());
                    r.other = Some(o);
                } else {
                    // no links at all, or the check broke off
                    r.unsure.other = !links.is_empty();
                }
                r
            });
            let r = std::panic::catch_unwind(round).unwrap_or_else(|_| FetchResult {
                streams: Vec::new(),
                unsure: Unsure {
                    twitch_except: Some(HashSet::new()),
                    other: true,
                    ..Default::default()
                },
                error: Some("internal error, trying again next round".into()),
                followed: None,
                auth_failed: false,
                other: None,
                follows: None,
                partial: false,
            });
            if res_tx.send(r).is_err() {
                break;
            }
            ctx.request_repaint();
        }
    });
    (job_tx, res_rx)
}

#[cfg(test)]
mod tests {
    /// Network test with the Moltorino account: counts followed live streams.
    /// `cargo test -- --ignored followed_streams --nocapture`
    #[test]
    #[ignore]
    fn followed_streams() {
        let Some(acc) = crate::account::test_account() else {
            println!("set LIVE_STREAMS_TEST_LOGIN to run this test");
            return;
        };
        let auth = super::Auth {
            client_id: acc.client_id,
            token: acc.token,
            user_id: acc.user_id,
        };
        let r = super::fetch_live(&[], Some(&auth));
        println!(
            "followed live: {:?}, error: {:?}, refused: {}",
            r.followed, r.error, r.auth_failed
        );
        assert!(r.followed.is_some());
    }
}
