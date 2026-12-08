//! Updates: asks GitHub now and then for the latest release and offers it in a bar. In the
//! installed copy on Windows, "Update" downloads `Yaperino.exe`, checks it against the
//! release's `Yaperino.exe.sha256`, puts it in place of the running program (Windows lets
//! a running exe be renamed, not overwritten) and restarts. Elsewhere (macOS, Linux, a copy
//! that isn't installed) the bar only opens the download page.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const LATEST: &str = "https://api.github.com/repos/XiSZ/yaperino/releases/latest";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// The release's page (what's new, downloads).
    pub page: String,
    pub exe: String,
    pub sha256: String,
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

    /// Downloads and swaps in the release, then starts it and closes this one.
    fn install(&self, ctx: &egui::Context, r: Release) {
        if let Ok(mut s) = self.state.lock() {
            *s = State::Installing(r.clone());
        }
        let (state, ctx) = (self.state.clone(), ctx.clone());
        std::thread::spawn(move || {
            match swap(&r) {
                Ok(exe) => {
                    let started = std::process::Command::new(&exe).spawn();
                    if let Err(e) = started {
                        if let Ok(mut s) = state.lock() {
                            *s = State::InstallFailed(
                                r,
                                format!("updated, but couldn't start it ({e}): restart Yaperino"),
                            );
                        }
                    } else {
                        // a real quit, also when closing only hides to the tray
                        crate::tray::QUIT.store(true, std::sync::atomic::Ordering::Relaxed);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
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
                        if can_install() {
                            if ui.button("Update and restart").clicked() {
                                self.install(&ctx, r.clone());
                            }
                        } else if ui.button("Download").clicked() {
                            crate::browser::open_url(&r.page);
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
    })
}

fn download(url: &str, limit: u64) -> Result<Vec<u8>, String> {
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
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bytes = download(&r.exe, 200 * 1024 * 1024)?;
    let sum = download(&r.sha256, 4096)?;
    if !matches_checksum(&bytes, &String::from_utf8_lossy(&sum)) {
        return Err("the download doesn't match its checksum".into());
    }
    let new = exe.with_extension("exe.new");
    let old = exe.with_extension("exe.old");
    std::fs::write(&new, &bytes).map_err(|e| format!("{}: {e}", new.display()))?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| format!("{}: {e}", exe.display()))?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        // put the old one back: never leave no program
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("{}: {e}", exe.display()));
    }
    Ok(exe)
}

/// Deletes the program an update replaced (it was still running then).
pub fn clean_up() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("exe.old"));
    }
}

#[cfg(test)]
mod tests {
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
}
