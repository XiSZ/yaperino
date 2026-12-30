//! Updates: asks GitHub now and then for the latest release and offers it in a bar. In the
//! installed copy on Windows, "Update" downloads `Yaperino.exe`, checks it against the
//! release's `Yaperino.exe.sha256` and its ed25519 signature `Yaperino.exe.sig` (made with
//! the owner's private key, see PUBLISHING.md > Update signing), puts it in place of the running program (Windows lets
//! a running exe be renamed, not overwritten) and restarts. Elsewhere (macOS, Linux, a copy
//! that isn't installed) the bar only opens the download page.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const LATEST: &str = "https://api.github.com/repos/XiSZ/yaperino/releases/latest";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// The public half of the key releases are signed with (hex), or `UNSET`: then nothing
/// installs by itself. A checksum from the same release can't prove who made the exe.
const UPDATE_KEY: &str = include_str!("update_key.txt");

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// The release's page (what's new, downloads).
    pub page: String,
    pub exe: String,
    pub sha256: String,
    /// `Yaperino.exe.sig`: the hex ed25519 signature over the exe.
    pub sig: String,
}

#[derive(Clone, Default, Debug)]
pub enum State {
    #[default]
    Unknown,
    UpToDate,
    Available(Release),
    Installing(Release),
    /// The update didn't work (the reason); the program wasn't changed.
    InstallFailed(Release, String),
    /// Asking GitHub didn't work (shown in Settings > About only).
    CheckFailed(String),
}

#[derive(Default)]
pub struct Updater {
    state: Arc<Mutex<State>>,
    last: Option<Instant>,
    /// "Later" was clicked for this version: no bar for it any more.
    dismissed: String,
}

impl Updater {
    /// Screenshot test only: show this release as available.
    pub fn pretend(&self, r: Release) {
        if let Ok(mut s) = self.state.lock() {
            *s = State::Available(r);
        }
    }

    pub fn state(&self) -> State {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Asks GitHub in the background: every few hours, or now with `now`.
    pub fn check(&mut self, ctx: &egui::Context, now: bool) {
        if !now && self.last.is_some_and(|t| t.elapsed() < CHECK_EVERY) {
            return;
        }
        self.last = Some(Instant::now());
        let (state, ctx) = (self.state.clone(), ctx.clone());
        std::thread::spawn(move || {
            let found = match latest() {
                Ok(Some(r)) => State::Available(r),
                Ok(None) => State::UpToDate,
                Err(e) => State::CheckFailed(e),
            };
            if let Ok(mut s) = state.lock() {
                if !matches!(*s, State::Installing(_)) {
                    *s = found;
                }
            }
            ctx.request_repaint();
        });
    }

    /// Downloads and swaps in the release, then closes this one; `restart` starts the new one.
    fn install(&self, ctx: &egui::Context, r: Release) {
        if let Ok(mut s) = self.state.lock() {
            *s = State::Installing(r.clone());
        }
        let (state, ctx) = (self.state.clone(), ctx.clone());
        std::thread::spawn(move || {
            match swap(&r) {
                Ok(exe) => {
                    if let Ok(mut next) = RESTART.lock() {
                        *next = Some(exe);
                    }
                    // a real quit, also when closing only hides to the tray
                    crate::tray::QUIT.store(true, std::sync::atomic::Ordering::Relaxed);
                    ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                }
                Err(e) => {
                    if let Ok(mut s) = state.lock() {
                        *s = State::InstallFailed(r, e);
                    }
                }
            }
            ctx.request_repaint();
        });
    }

    /// The bar over the chats when a new version is out.
    pub fn bar(&mut self, ui: &mut egui::Ui) {
        let state = self.state();
        let r = match &state {
            State::Available(r) | State::Installing(r) | State::InstallFailed(r, _) => r.clone(),
            _ => return,
        };
        if self.dismissed == r.version && matches!(state, State::Available(_)) {
            return;
        }
        let ctx = ui.ctx().clone();
        let fill = crate::style::theme::c().accent.gamma_multiply(0.25);
        egui::Panel::top("update-bar")
            .frame(
                egui::Frame::new()
                    .fill(fill)
                    .inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| match &state {
                    State::Installing(_) => {
                        ui.spinner();
                        ui.label(format!("Downloading Yaperino {}...", r.version));
                    }
                    State::InstallFailed(_, e) => {
                        ui.label(format!("Update to {} didn't work: {e}", r.version));
                        if ui.button("Download page").clicked() {
                            crate::browser::open_url(&r.page);
                        }
                        if ui.button("Close").clicked() {
                            self.dismissed = r.version.clone();
                            if let Ok(mut s) = self.state.lock() {
                                *s = State::Available(r.clone());
                            }
                        }
                    }
                    _ => {
                        ui.label(format!("Yaperino {} is out.", r.version));
                        if can_install() && signed_release(&r) {
                            if ui.button("Update and restart").clicked() {
                                self.install(&ctx, r.clone());
                            }
                        } else {
                            let b = ui.button("Download");
                            let b = if can_install() {
                                b.on_hover_text(
                                    "This release isn't signed with Yaperino's update key, \
                                     so it isn't installed by itself: download it from the page.",
                                )
                            } else {
                                b
                            };
                            if b.clicked() {
                                crate::browser::open_url(&r.page);
                            }
                        }
                        if ui.link("What's new").clicked() {
                            crate::browser::open_url(&r.page);
                        }
                        if ui.button("Later").clicked() {
                            self.dismissed = r.version.clone();
                        }
                    }
                });
            });
    }
}

/// Only the installed copy on Windows replaces itself (not a build or a portable copy).
pub fn can_install() -> bool {
    cfg!(windows) && crate::install::running_installed()
}

/// Is `tag` (`v0.4.10`) newer than `current` (`0.4.9`)?
pub fn newer(tag: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.trim()
            .trim_start_matches('v')
            .split('.')
            .map(|n| n.parse().unwrap_or(0))
            .collect()
    };
    parse(tag) > parse(current)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(format!("Yaperino/{}", crate::VERSION))
        .build()
        .into()
}

/// The latest release when it's newer than this program.
fn latest() -> Result<Option<Release>, String> {
    let v: serde_json::Value = agent()
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_json()
        .map_err(|e| e.to_string())?;
    Ok(release_of(&v).filter(|r| newer(&r.version, crate::VERSION)))
}

fn release_of(v: &serde_json::Value) -> Option<Release> {
    let tag = v.get("tag_name")?.as_str()?;
    let asset = |name: &str| {
        v.get("assets")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
            .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name))
            .and_then(|a| a.get("browser_download_url")?.as_str())
            .unwrap_or("")
            .to_string()
    };
    Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        page: v
            .get("html_url")
            .and_then(|u| u.as_str())
            .unwrap_or("https://github.com/XiSZ/yaperino/releases/latest")
            .to_string(),
        exe: asset("Yaperino.exe"),
        sha256: asset("Yaperino.exe.sha256"),
        sig: asset("Yaperino.exe.sig"),
    })
}

/// Only GitHub's own https hosts: the release's download links come from the GitHub API, so
/// anything else means a tampered or broken answer.
fn trusted_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    // no user info, port or backslash tricks: plain host names only
    host.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && (host == "github.com" || host.ends_with(".githubusercontent.com"))
}

fn download(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    if !trusted_url(url) {
        return Err(format!("not a GitHub download: {url}"));
    }
    agent()
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

/// Is `bytes` the file the checksum file (`<hex>  Yaperino.exe`) describes?
fn matches_checksum(bytes: &[u8], checksum_file: &str) -> bool {
    use sha2::Digest;
    let want = checksum_file
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    want.len() == 64 && format!("{:x}", sha2::Sha256::digest(bytes)) == want
}

/// Puts the release's exe in place of the running one; the old one stays as `.exe.old`
/// until the next start. Returns the program to start.
fn swap(r: &Release) -> Result<std::path::PathBuf, String> {
    if r.exe.is_empty() || r.sha256.is_empty() {
        return Err("the release has no Yaperino.exe with a checksum".into());
    }
    if !signed_release(r) {
        return Err("the release isn't signed with Yaperino's update key: not installed".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bytes = download(&r.exe, 200 * 1024 * 1024)?;
    let sum = download(&r.sha256, 4096)?;
    if !matches_checksum(&bytes, &String::from_utf8_lossy(&sum)) {
        return Err("the download doesn't match its checksum".into());
    }
    let sig = download(&r.sig, 4096)?;
    verify_signature(&bytes, &String::from_utf8_lossy(&sig), UPDATE_KEY)?;
    swap_files(&exe, &bytes, |a, b| std::fs::rename(a, b))
}

/// Can this release install by itself: it has a signature and this build has a key?
fn signed_release(r: &Release) -> bool {
    !r.sig.is_empty() && public_key(UPDATE_KEY).is_some()
}

/// Hex text (whitespace around it ignored) as exactly `N` bytes.
fn hex_bytes<const N: usize>(text: &str) -> Option<[u8; N]> {
    let t = text.trim().as_bytes();
    // from_str_radix alone would also take a "+" sign
    if t.len() != N * 2 || !t.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut out = [0u8; N];
    for (o, pair) in out.iter_mut().zip(t.chunks(2)) {
        *o = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// The embedded key; `None` for the `UNSET` placeholder or anything that isn't a key.
fn public_key(text: &str) -> Option<ed25519_dalek::VerifyingKey> {
    ed25519_dalek::VerifyingKey::from_bytes(&hex_bytes::<32>(text)?).ok()
}

/// Is `sig_file` (hex, 64 bytes) `key`'s ed25519 signature over exactly `bytes`?
fn verify_signature(bytes: &[u8], sig_file: &str, key: &str) -> Result<(), String> {
    let key = public_key(key).ok_or("this build has no update key: not installed")?;
    let sig = hex_bytes::<64>(sig_file).ok_or("the release's signature file is broken")?;
    key.verify_strict(bytes, &ed25519_dalek::Signature::from_bytes(&sig))
        .map_err(|_| "the download's signature doesn't match Yaperino's update key".into())
}

/// The file steps of `swap`: `bytes` go in place of `exe`, the old one stays as `.exe.old`.
/// `rename` is `std::fs::rename` (a test passes one that fails).
fn swap_files(
    exe: &std::path::Path,
    bytes: &[u8],
    rename: impl Fn(&std::path::Path, &std::path::Path) -> std::io::Result<()>,
) -> Result<std::path::PathBuf, String> {
    let new = exe.with_extension("exe.new");
    let old = exe.with_extension("exe.old");
    std::fs::write(&new, bytes).map_err(|e| format!("{}: {e}", new.display()))?;
    let _ = std::fs::remove_file(&old);
    rename(exe, &old).map_err(|e| format!("{}: {e}", exe.display()))?;
    if let Err(e) = rename(&new, exe) {
        // put the old one back: never leave no program
        let _ = rename(&old, exe);
        return Err(format!("{}: {e}", exe.display()));
    }
    Ok(exe.to_path_buf())
}

/// The program to start once this one has closed (an update was installed).
static RESTART: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

/// After the window has closed and the settings are saved: starts the updated program. Not
/// earlier, or both would run at once, renew the same sign-ins and overwrite each other's
/// settings.
pub fn restart() {
    let Some(exe) = RESTART.lock().ok().and_then(|mut r| r.take()) else {
        return;
    };
    // an antivirus may still be reading the new file
    if let Err(e) = retry(Duration::from_secs(5), || {
        std::process::Command::new(&exe).spawn()
    }) {
        crate::one_copy::message(&format!(
            "Yaperino was updated but couldn't start again ({e}). Please start it yourself."
        ));
    }
}

/// Tries `f` for up to `time`.
fn retry<T, E>(time: Duration, mut f: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    let start = Instant::now();
    loop {
        match f() {
            Err(_) if start.elapsed() < time => std::thread::sleep(Duration::from_millis(200)),
            r => return r,
        }
    }
}

/// Deletes the program an update replaced. Versions up to 0.4.13 start the new one before
/// they close, so this first waits until the old one has saved its settings and is gone.
pub fn clean_up() {
    if let Ok(exe) = std::env::current_exe() {
        remove_old(&exe.with_extension("exe.old"), Duration::from_secs(10));
    }
}

fn remove_old(old: &std::path::Path, patience: Duration) {
    // Windows refuses to open a running program for writing
    const SHARING_VIOLATION: i32 = 32;
    let _ = retry(patience, || {
        match std::fs::File::options().write(true).open(old) {
            Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => Err(e),
            _ => Ok(()),
        }
    });
    let _ = std::fs::remove_file(old);
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn an_update_waits_for_the_old_program_to_close() {
        let dir = temp_dir("old-running");
        let old = dir.join("Yaperino.exe.old");
        std::fs::copy(crate::paths::system32("ping.exe"), &old).unwrap();
        let mut running = std::process::Command::new(&old)
            .args(["-n", "3", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        super::remove_old(&old, std::time::Duration::from_secs(30));
        assert!(running.try_wait().unwrap().is_some(), "didn't wait");
        assert!(!old.exists());
        // nothing to wait for: no delay
        let start = std::time::Instant::now();
        super::remove_old(&old, std::time::Duration::from_secs(30));
        assert!(start.elapsed().as_secs() < 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn newer_compares_numbers_not_text() {
        assert!(super::newer("v0.4.10", "0.4.9"));
        assert!(super::newer("v0.5.0", "0.4.12"));
        assert!(!super::newer("v0.4.7", "0.4.7"));
        assert!(!super::newer("v0.4.6", "0.4.7"));
    }

    #[test]
    fn release_of_finds_exe_and_checksum() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"tag_name":"v0.4.8","html_url":"https://x/r","assets":[
                {"name":"Yaperino-macos.zip","browser_download_url":"https://x/m"},
                {"name":"Yaperino.exe","browser_download_url":"https://x/e"},
                {"name":"Yaperino.exe.sha256","browser_download_url":"https://x/s"}]}"#,
        )
        .unwrap();
        let r = super::release_of(&v).unwrap();
        assert_eq!(
            (r.version.as_str(), r.exe.as_str(), r.sha256.as_str()),
            ("0.4.8", "https://x/e", "https://x/s")
        );
    }

    /// Network test: the latest GitHub release downloads and matches its checksum.
    #[test]
    #[ignore]
    fn latest_release_matches_its_checksum() {
        let v: serde_json::Value = super::agent()
            .get(super::LATEST)
            .call()
            .unwrap()
            .body_mut()
            .read_json()
            .unwrap();
        let r = super::release_of(&v).unwrap();
        let exe = super::download(&r.exe, 200 * 1024 * 1024).unwrap();
        let sum = super::download(&r.sha256, 4096).unwrap();
        assert!(super::matches_checksum(
            &exe,
            &String::from_utf8_lossy(&sum)
        ));
    }

    #[test]
    fn checksum_must_match() {
        // sha256("abc")
        let sum =
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  Yaperino.exe\n";
        assert!(super::matches_checksum(b"abc", sum));
        assert!(!super::matches_checksum(b"abd", sum));
        assert!(!super::matches_checksum(b"abc", ""));
    }

    #[test]
    fn downloads_only_from_github() {
        for ok in [
            "https://github.com/XiSZ/yaperino/releases/download/v1/Yaperino.exe",
            "https://objects.githubusercontent.com/x",
            "https://release-assets.githubusercontent.com/x?a=b",
        ] {
            assert!(super::trusted_url(ok), "{ok}");
        }
        for bad in [
            "http://github.com/x",
            "https://evil.com/x",
            "https://github.com.evil.com/x",
            "https://githubusercontent.com.evil.com/x",
            "https://github.com@evil.com/x",
            "https://github.com:8443/x",
            "https://github.com\\@evil.com/x",
            "https://evilgithubusercontent.com/x",
            "",
        ] {
            assert!(!super::trusted_url(bad), "{bad}");
        }
    }

    /// A fresh signing key and its public key as hex, like src/update_key.txt holds.
    fn test_key() -> (ed25519_dalek::SigningKey, String) {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).unwrap();
        let k = ed25519_dalek::SigningKey::from_bytes(&seed);
        let hex = k
            .verifying_key()
            .to_bytes()
            .into_iter()
            .map(|b| format!("{b:02x}"));
        (k, hex.collect())
    }

    fn sign_hex(k: &ed25519_dalek::SigningKey, bytes: &[u8]) -> String {
        use ed25519_dalek::Signer;
        let s = k
            .sign(bytes)
            .to_bytes()
            .into_iter()
            .map(|b| format!("{b:02x}"));
        s.collect::<String>() + "\n"
    }

    #[test]
    fn signature_checks() {
        let (k, public) = test_key();
        let sig = sign_hex(&k, b"the exe");
        // valid
        assert!(super::verify_signature(b"the exe", &sig, &public).is_ok());
        // tampered bytes
        assert!(super::verify_signature(b"the exf", &sig, &public).is_err());
        // wrong key
        let (_, other) = test_key();
        assert!(super::verify_signature(b"the exe", &sig, &other).is_err());
        // missing or broken signature
        assert!(super::verify_signature(b"the exe", "", &public).is_err());
        assert!(super::verify_signature(b"the exe", &sig[2..], &public).is_err());
        // no key configured
        assert!(super::public_key("UNSET\n").is_none());
        assert!(super::verify_signature(b"the exe", &sig, "UNSET\n").is_err());
    }

    /// The shipped key file is a real key or the UNSET placeholder, nothing broken.
    #[test]
    fn embedded_key_parses() {
        assert!(
            super::UPDATE_KEY.trim() == "UNSET" || super::public_key(super::UPDATE_KEY).is_some()
        );
    }

    #[test]
    fn unsigned_release_is_refused_before_any_download() {
        let r = super::Release {
            exe: "https://evil.com/e".into(),
            sha256: "https://evil.com/s".into(),
            ..Default::default()
        };
        assert!(!super::signed_release(&r));
        let err = super::swap(&r).unwrap_err();
        assert!(err.contains("isn't signed"), "{err}");
    }

    #[test]
    fn release_of_finds_signature() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"tag_name":"v1","assets":[{"name":"Yaperino.exe.sig","browser_download_url":"https://x/g"}]}"#,
        )
        .unwrap();
        assert_eq!(super::release_of(&v).unwrap().sig, "https://x/g");
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("yaperino-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn swap_files_replaces_and_keeps_old() {
        let d = temp_dir("swap-ok");
        let exe = d.join("Yaperino.exe");
        std::fs::write(&exe, b"old").unwrap();
        let out = super::swap_files(&exe, b"new", |a, b| std::fs::rename(a, b)).unwrap();
        assert_eq!(out, exe);
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(d.join("Yaperino.exe.old")).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn swap_files_restores_old_when_final_rename_fails() {
        let d = temp_dir("swap-fail");
        let exe = d.join("Yaperino.exe");
        std::fs::write(&exe, b"old").unwrap();
        let new = exe.with_extension("exe.new");
        let err = super::swap_files(&exe, b"new", |a, b| {
            if a == new {
                Err(std::io::Error::other("locked"))
            } else {
                std::fs::rename(a, b)
            }
        })
        .unwrap_err();
        assert!(err.contains("locked"), "{err}");
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&d);
    }
}
