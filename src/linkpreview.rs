//! Link previews (Chatterino's link info): hovering a link in chat shows the page's title,
//! description and picture, or the picture itself for an image link. Yaperino asks the
//! link's own website (nothing goes to any other service), in the background, once per link
//! and session. Settings > General > Links turns it off.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

/// What a link shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    pub title: String,
    pub description: String,
    /// A picture to show (the page's preview image, or the link itself for images).
    pub image: Option<String>,
    /// That picture, downloaded and checked in `fetch` (egui never loads it from the web).
    pub picture: Option<Arc<[u8]>>,
    /// The website (host name) the preview came from, after redirects.
    pub site: String,
}

/// Biggest picture downloaded for a preview, and its biggest width/height: a small file can
/// still unpack into gigabytes of pixels.
const MAX_PICTURE_BYTES: u64 = 1024 * 1024;
const MAX_PICTURE_SIDE: u32 = 2048;
/// How much of a page is read for its title and picture.
const MAX_PAGE_BYTES: u64 = 512 * 1024;
/// Finished previews kept; older ones (and their decoded pictures) are dropped and load
/// again if hovered, so a long session doesn't pile up megabytes per link.
const MAX_CACHED: usize = 50;

#[derive(Clone)]
enum State {
    Loading,
    Done(Preview),
    Failed,
}

#[derive(Default)]
struct Cache {
    map: HashMap<String, State>,
    /// Finished links, oldest first.
    finished: std::collections::VecDeque<String>,
}

impl Cache {
    /// Stores a finished link; returns the picture uris of the previews it pushed out.
    fn finish(&mut self, url: String, s: State) -> Vec<String> {
        self.map.insert(url.clone(), s);
        self.finished.push_back(url);
        let mut gone = Vec::new();
        while self.finished.len() > MAX_CACHED {
            let Some(old) = self.finished.pop_front() else {
                break;
            };
            if let Some(State::Done(p)) = self.map.remove(&old) {
                gone.extend(p.image.as_deref().map(picture_uri));
            }
        }
        gone
    }
}

fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(Mutex::default)
}

/// The egui uri of a preview picture: stable (egui caches by it) and hashed, because a '#'
/// in the picture's address would read as an animation frame number.
fn picture_uri(img: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    img.hash(&mut h);
    format!("bytes://link-preview/{:x}", h.finish())
}

/// A link's preview: Some(None) while it loads, None when there's none; the first call
/// starts loading it.
fn get(url: &str, ctx: &egui::Context) -> Option<Option<Preview>> {
    let mut c = cache().lock().ok()?;
    match c.map.get(url) {
        Some(State::Done(p)) => return Some(Some(p.clone())),
        Some(State::Loading) => return Some(None),
        Some(State::Failed) => return None,
        None => {}
    }
    c.map.insert(url.to_string(), State::Loading);
    let (u, ctx) = (url.to_string(), ctx.clone());
    std::thread::spawn(move || {
        let s = match fetch(&u) {
            Some(p) => State::Done(p),
            None => State::Failed,
        };
        let gone = cache()
            .lock()
            .map(|mut c| c.finish(u, s))
            .unwrap_or_default();
        for uri in gone {
            ctx.forget_image(&uri);
        }
        ctx.request_repaint();
    });
    Some(None)
}

/// The tooltip for a hovered link.
pub fn ui(ui: &mut egui::Ui, url: &str) {
    ui.set_max_width(340.0);
    let host = host_of(url);
    match get(url, ui.ctx()) {
        Some(Some(p)) => {
            if let (Some(img), Some(bytes)) = (&p.image, &p.picture) {
                ui.add(
                    egui::Image::from_bytes(picture_uri(img), bytes.clone())
                        .max_size(egui::Vec2::new(320.0, 180.0))
                        .corner_radius(6),
                );
            }
            if !p.title.is_empty() {
                ui.label(egui::RichText::new(&p.title).strong());
            }
            if !p.description.is_empty() {
                ui.label(egui::RichText::new(&p.description).small());
            }
            // the host the click opens; a redirect elsewhere is said, never hidden
            if p.site.is_empty() || p.site == host {
                ui.weak(host);
            } else {
                ui.weak(format!("{host} (goes to {})", p.site));
            }
        }
        Some(None) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(format!("Loading a preview of {host}"));
            });
        }
        None => {
            ui.weak(url);
        }
    }
    ui.weak("Click to open in your browser");
}

pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // "https://twitch.tv@evil.com/" opens evil.com: what's before the last @ is a user name
    authority
        .rsplit_once('@')
        .map_or(authority, |(_, h)| h)
        .trim_start_matches("www.")
        .to_string()
}

/// Whether every address of the link's host is on the internet. A link anyone posts in chat
/// must not make the app knock on the person's router or other machines at home (the
/// preview loads on hover), so loopback, private, link-local and similar addresses are out.
fn is_public(url: &str) -> bool {
    use std::net::ToSocketAddrs;
    let Ok(uri) = url.parse::<ureq::http::Uri>() else {
        return false;
    };
    let Some(host) = uri.host() else {
        return false;
    };
    let port = uri
        .port_u16()
        .unwrap_or(if uri.scheme_str() == Some("http") {
            80
        } else {
            443
        });
    let Ok(addrs) = (host.trim_matches(['[', ']']), port).to_socket_addrs() else {
        return false;
    };
    let mut any = false;
    for a in addrs {
        if !public_ip(a.ip()) {
            return false;
        }
        any = true;
    }
    any
}

/// Whether an address is on the internet, not on this computer or the network at home.
fn public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    let public_v4 = |v: std::net::Ipv4Addr| {
        let o = v.octets();
        !(v.is_loopback()
            || v.is_private()
            || v.is_link_local()
            || v.is_unspecified()
            || v.is_broadcast()
            || v.is_documentation()
            || o[0] == 0
            || (o[0] == 100 && o[1] & 0xc0 == 64)
            || (o[0] == 192 && o[1] == 0 && o[2] == 0)
            || (o[0] == 198 && o[1] & 0xfe == 18)
            || o[0] >= 240)
    };
    match ip {
        IpAddr::V4(v) => public_v4(v),
        IpAddr::V6(v) => {
            let s = v.segments();
            let v4 = |hi: u16, lo: u16| std::net::Ipv4Addr::from((hi as u32) << 16 | lo as u32);
            if let Some(m) = v.to_ipv4_mapped() {
                public_v4(m)
            } else if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                // NAT64 and 6to4 addresses carry an IPv4 address that gets reached
                public_v4(v4(s[6], s[7]))
            } else if s[0] == 0x2002 {
                public_v4(v4(s[1], s[2]))
            } else {
                // also ::, ::1 and the old ::a.b.c.d form, and the local NAT64 range
                !(s[..6] == [0; 6]
                    || s[..3] == [0x64, 0xff9b, 1]
                    || s[0] & 0xfe00 == 0xfc00
                    || s[0] & 0xffc0 == 0xfe80
                    || s[0] & 0xffc0 == 0xfec0)
            }
        }
    }
}

/// ureq's own lookup, the one it connects to, held to the same rule: a name can answer
/// differently the second time (DNS rebinding), after `is_public` has passed it. Only the
/// lookup of a proxy itself (often at home) is let through; behind one that looks names up
/// itself, the proxy finds the website and this rule can't reach it.
#[derive(Debug, Default)]
struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        let for_proxy = config.proxy().is_some_and(|p| p.uri() == uri);
        if !for_proxy && !found.iter().all(|a| public_ip(a.ip())) {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(found)
    }
}

/// The agent previews are asked with: a few seconds at most, only internet addresses.
fn preview_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        // redirects are followed in `get_public`, so each address is checked
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    ureq::Agent::with_parts(config, DefaultConnector::default(), PublicOnly::default())
}

/// Asks the website (a few seconds at most, the first 512 KB of a page) and downloads the
/// picture to show.
fn fetch(url: &str) -> Option<Preview> {
    let agent = preview_agent();
    let (url, mut r) = get_public(&agent, url)?;
    let url = url.as_str();
    let kind = r
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    if kind.starts_with("image/") {
        return Some(Preview {
            image: Some(url.to_string()),
            picture: Some(picture(&mut r)?),
            site: host_of(url),
            ..Preview::default()
        });
    }
    if !kind.contains("html") {
        return None;
    }
    // a bigger page is cut off, not refused: its title and picture are at the top
    let mut raw = Vec::new();
    r.body_mut()
        .as_reader()
        .take(MAX_PAGE_BYTES)
        .read_to_end(&mut raw)
        .ok()?;
    let mut p = from_html(&String::from_utf8_lossy(&raw), url);
    // the page's picture is downloaded here with the same checks, never by egui's own web
    // loader (which follows redirects anywhere and has no size limit)
    p.picture = p.image.as_deref().and_then(|i| {
        let (_, mut r) = get_public(&agent, i)?;
        r.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|k| k.to_ascii_lowercase().starts_with("image/"))
            .then(|| picture(&mut r))?
    });
    if p.picture.is_none() {
        p.image = None;
    }
    (!p.title.is_empty() || p.image.is_some()).then_some(p)
}

/// A picture's bytes: at most `MAX_PICTURE_BYTES`, and only a format the image crate reads,
/// no wider or taller than `MAX_PICTURE_SIDE`.
fn picture(r: &mut ureq::http::Response<ureq::Body>) -> Option<Arc<[u8]>> {
    let bytes = r
        .body_mut()
        .with_config()
        .limit(MAX_PICTURE_BYTES)
        .read_to_vec()
        .ok()?;
    if !picture_ok(&bytes) {
        return None;
    }
    still(bytes).map(Into::into)
}

/// A GIF or WebP as a PNG of its first frame: egui would unpack every frame of an animation,
/// and a small file can hold gigabytes of them. Other formats stay as they are.
fn still(bytes: Vec<u8>) -> Option<Vec<u8>> {
    use image::ImageFormat::{Gif, Png, WebP};
    if !matches!(image::guess_format(&bytes), Ok(Gif | WebP)) {
        return Some(bytes);
    }
    let mut png = Vec::new();
    image::load_from_memory(&bytes)
        .ok()?
        .write_to(&mut std::io::Cursor::new(&mut png), Png)
        .ok()?;
    Some(png)
}

fn picture_ok(bytes: &[u8]) -> bool {
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .is_some_and(|(w, h)| w <= MAX_PICTURE_SIDE && h <= MAX_PICTURE_SIDE)
}

/// GET `url`, following up to 5 redirects with every address checked by `is_public`: the
/// final address and its successful response.
fn get_public(
    agent: &ureq::Agent,
    url: &str,
) -> Option<(String, ureq::http::Response<ureq::Body>)> {
    let mut url = url.to_string();
    let mut hops = 0;
    let r = loop {
        if !is_public(&url) {
            return None;
        }
        let r = agent
            .get(&url)
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Yaperino link preview",
            )
            .header("Accept-Language", "en")
            .call()
            .ok()?;
        if !r.status().is_redirection() {
            break r;
        }
        hops += 1;
        let to = r.headers().get("location")?.to_str().ok()?;
        if hops > 5 {
            return None;
        }
        url = absolute(to, &url);
    };
    r.status().is_success().then_some((url, r))
}

/// The page's Open Graph / Twitter card tags, else its <title>.
pub fn from_html(html: &str, url: &str) -> Preview {
    let mut meta: HashMap<String, String> = HashMap::new();
    // ASCII only: full lowercasing can change a character's length, and the offsets
    // found in `lower` are used to slice `html`
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(i) = lower[at..].find("<meta") {
        let start = at + i;
        let end = lower[start..].find('>').map_or(lower.len(), |e| start + e);
        let tag = &html[start..end];
        let key = attr(tag, "property").or_else(|| attr(tag, "name"));
        if let (Some(k), Some(v)) = (key, attr(tag, "content")) {
            meta.entry(k.to_lowercase()).or_insert(v);
        }
        at = end;
    }
    let pick = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| meta.get(*k).filter(|v| !v.trim().is_empty()).cloned())
    };
    let title = pick(&["og:title", "twitter:title"]).or_else(|| {
        let s = lower.find("<title")?;
        let s = s + lower[s..].find('>')? + 1;
        let e = s + lower[s..].find("</title")?;
        Some(html[s..e].to_string())
    });
    let image = pick(&[
        "og:image",
        "og:image:url",
        "twitter:image",
        "twitter:image:src",
    ])
    .map(|i| absolute(&i, url));
    Preview {
        title: clean(&title.unwrap_or_default(), 120),
        description: clean(
            &pick(&["og:description", "twitter:description", "description"]).unwrap_or_default(),
            220,
        ),
        image,
        picture: None,
        // the real host, never og:site_name: a page can name itself anything
        site: host_of(url),
    }
}

/// An attribute's value in a tag (quoted with " or ').
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let s = from + i;
        from = s + name.len();
        // a whole attribute name, followed by =
        let before_ok = s == 0 || lower.as_bytes()[s - 1].is_ascii_whitespace();
        let rest = lower[from..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let v = tag[tag.len() - rest.len() + 1..].trim_start();
        let q = v.chars().next()?;
        if q == '"' || q == '\'' {
            let inner = &v[1..];
            return inner.find(q).map(|e| inner[..e].to_string());
        }
        return Some(v.split_whitespace().next().unwrap_or("").to_string());
    }
    None
}

/// HTML entities decoded, whitespace squashed, cut to `max` characters.
fn clean(s: &str, max: usize) -> String {
    let s = s
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ");
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > max {
        s.chars().take(max - 1).chain(['…']).collect()
    } else {
        s
    }
}

/// A picture address relative to the page made absolute.
fn absolute(img: &str, page: &str) -> String {
    let img = img.replace("&amp;", "&");
    if img.starts_with("http://") || img.starts_with("https://") {
        return img;
    }
    let scheme = if page.starts_with("http://") {
        "http"
    } else {
        "https"
    };
    if let Some(rest) = img.strip_prefix("//") {
        return format!("{scheme}://{rest}");
    }
    let origin = format!(
        "{scheme}://{}",
        page.split_once("://")
            .map_or(page, |(_, r)| r)
            .split('/')
            .next()
            .unwrap_or("")
    );
    if img.starts_with('/') {
        format!("{origin}{img}")
    } else {
        format!("{origin}/{img}")
    }
}

/// A chat word as a link to open: http(s)://... or www...., without the punctuation after
/// it ("look: https://x.y/z." -> "https://x.y/z").
pub fn link_of(word: &str) -> Option<String> {
    let mut w = word.trim_start_matches(['(', '[', '"', '\'']);
    loop {
        w = w.trim_end_matches(['.', ',', '!', '?', ']', ';', ':', '"', '\'']);
        match w.strip_suffix(')') {
            // a ")" without its "(" belongs to the sentence, "Foo_(bar)" to the link
            Some(rest) if w.matches(')').count() > w.matches('(').count() => w = rest,
            _ => break,
        }
    }
    let url = if w.starts_with("https://") || w.starts_with("http://") {
        w.to_string()
    } else if w.starts_with("www.") && w.len() > 6 {
        format!("https://{w}")
    } else {
        return None;
    };
    let host = host_of(&url);
    (host.contains('.') && !host.starts_with('.') && !host.ends_with('.')).then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_answers_differently_the_second_time_is_not_connected_to() {
        // straight to the agent, past `is_public`, as a rebinding name would get
        let e = preview_agent()
            .get("http://127.0.0.1:9/")
            .config()
            .proxy(None)
            .build()
            .call()
            .unwrap_err();
        assert!(matches!(e, ureq::Error::HostNotFound), "{e}");

        // a proxy that needs the name looked up here (SOCKS4) is no way around it
        let through = |url: &str, proxy: &str| {
            preview_agent()
                .get(url)
                .config()
                .proxy(Some(ureq::Proxy::new(proxy).unwrap()))
                .build()
                .call()
                .unwrap_err()
        };
        let e = through("http://127.0.0.1:9/", "socks4://127.0.0.1:9");
        assert!(matches!(e, ureq::Error::HostNotFound), "{e}");
        // the proxy itself may be at home: it is reached (and here refuses)
        let e = through("http://example.com/", "http://127.0.0.1:9");
        assert!(!matches!(e, ureq::Error::HostNotFound), "{e}");
    }

    #[test]
    fn links_to_home_machines_are_never_fetched() {
        for url in [
            "http://127.0.0.1/",
            "http://localhost:8080/x",
            "http://192.168.1.1/",
            "http://10.0.0.5/admin",
            "http://172.16.0.1/",
            "http://169.254.169.254/latest",
            "http://100.64.0.1/",
            "http://0.0.0.0/",
            "http://[::1]/",
            "http://[fe80::1]/",
            "http://[fd00::1]/",
            "http://[::ffff:192.168.0.1]/",
            "http://[::ffff:100.64.0.1]/",
            "http://[fec0::1]/",
            "http://[64:ff9b::192.168.0.1]/",
            "http://[64:ff9b::a9fe:a9fe]/",
            "http://[2002:c0a8:0001::1]/",
            "http://[2002:7f00:1::]/",
            "http://[::7f00:1]/",
            "http://[64:ff9b:1::a00:1]/",
            "http://192.0.0.8/",
            "http://198.18.0.1/",
            "http://198.19.255.1/",
            "http://240.0.0.1/",
            "http://255.255.255.255/",
        ] {
            assert!(!is_public(url), "{url}");
        }
        assert!(is_public("https://8.8.8.8/"));
        assert!(is_public("http://[2606:4700:4700::1111]/"));
        assert!(is_public("http://[64:ff9b::8.8.8.8]/"));
        assert!(is_public("http://[2002:0808:0808::1]/"));
        assert!(is_public("http://198.20.0.1/"));
    }

    #[test]
    fn the_real_host_is_shown() {
        assert_eq!(host_of("https://twitch.tv@evil.com/x"), "evil.com");
        assert_eq!(host_of("https://a@b@www.evil.com?q=@x"), "evil.com");
        assert_eq!(
            link_of("https://twitch.tv@evil.com/"),
            Some("https://twitch.tv@evil.com/".into())
        );
        let p = from_html(
            r#"<meta property="og:site_name" content="Twitch">"#,
            "https://evil.com/",
        );
        assert_eq!(p.site, "evil.com");
    }

    #[test]
    fn old_previews_are_dropped_with_their_pictures() {
        let mut c = Cache::default();
        let done = |i: usize| {
            State::Done(Preview {
                image: Some(format!("https://x.org/{i}.png")),
                ..Preview::default()
            })
        };
        assert!(c.finish("https://x.org/0".into(), done(0)).is_empty());
        assert!(c.finish("https://x.org/f".into(), State::Failed).is_empty());
        for i in 1..MAX_CACHED - 1 {
            assert!(c.finish(format!("https://x.org/{i}"), done(i)).is_empty());
        }
        assert_eq!(c.map.len(), MAX_CACHED);
        let gone = c.finish("https://x.org/new".into(), done(99));
        assert_eq!(gone, vec![picture_uri("https://x.org/0.png")]);
        assert!(!c.map.contains_key("https://x.org/0"));
        // a failed link takes no picture with it
        assert!(c.finish("https://x.org/new2".into(), done(98)).is_empty());
        assert_eq!(c.map.len(), MAX_CACHED);
    }

    #[test]
    fn only_small_real_pictures_are_kept() {
        let png = |w: u32, h: u32| {
            let mut v = Vec::new();
            image::RgbaImage::new(w, h)
                .write_to(&mut std::io::Cursor::new(&mut v), image::ImageFormat::Png)
                .unwrap();
            v
        };
        assert!(picture_ok(&png(16, 16)));
        assert!(!picture_ok(&png(2049, 1)));
        assert!(!picture_ok(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"));
    }

    #[test]
    fn animations_become_a_still_picture() {
        let mut gif = Vec::new();
        let frame = || image::Frame::new(image::RgbaImage::new(8, 4));
        image::codecs::gif::GifEncoder::new(&mut gif)
            .encode_frames([frame(), frame()])
            .unwrap();
        let png = still(gif).expect("a picture");
        assert_eq!(image::guess_format(&png).unwrap(), image::ImageFormat::Png);
        assert!(picture_ok(&png));
        // other formats aren't touched
        assert_eq!(still(png.clone()), Some(png));
    }

    #[test]
    #[ignore]
    fn redirects_are_followed() {
        // http -> https://www.
        let p = fetch("http://wikipedia.org/").expect("a preview");
        assert!(!p.title.is_empty());
    }

    #[test]
    fn letters_that_grow_when_lowercased_dont_shift_the_tags() {
        // İ is 2 bytes but lowercases to 3: offsets from a full lowercase would be off
        let html = "<html><body>İİİİİİİİ<meta property=\"og:title\" content=\"Hello\"></body>";
        assert_eq!(from_html(html, "https://example.com/").title, "Hello");
    }

    #[test]
    fn links_are_found_in_chat_words() {
        assert_eq!(
            link_of("https://example.com/a?b=1"),
            Some("https://example.com/a?b=1".into())
        );
        assert_eq!(
            link_of("(https://example.com)."),
            Some("https://example.com".into())
        );
        assert_eq!(
            link_of("https://en.wikipedia.org/wiki/Foo_(bar)"),
            Some("https://en.wikipedia.org/wiki/Foo_(bar)".into())
        );
        assert_eq!(
            link_of("(https://en.wikipedia.org/wiki/Foo_(bar))."),
            Some("https://en.wikipedia.org/wiki/Foo_(bar)".into())
        );
        assert_eq!(
            link_of("www.example.com"),
            Some("https://www.example.com".into())
        );
        assert_eq!(link_of("http://localhost"), None);
        assert_eq!(link_of("example.com"), None);
        assert_eq!(link_of("hello"), None);
        assert_eq!(host_of("https://www.youtube.com/watch?v=1"), "youtube.com");
    }

    #[test]
    fn page_cards_are_read() {
        let html = r#"<html><head><title>Fallback</title>
            <meta property="og:title" content="A &amp; B">
            <meta name='description' content='Plain description'>
            <meta property="og:image" content="/img/card.png" />
            <meta property="og:site_name" content="Example">
            </head></html>"#;
        let p = from_html(html, "https://example.com/page");
        assert_eq!(p.title, "A & B");
        assert_eq!(p.description, "Plain description");
        assert_eq!(p.image.as_deref(), Some("https://example.com/img/card.png"));
        assert_eq!(p.site, "example.com");
        let plain = from_html("<title>\n  Just a title </title>", "https://x.org");
        assert_eq!((plain.title.as_str(), plain.image), ("Just a title", None));
        assert_eq!(plain.site, "x.org");
    }
}
