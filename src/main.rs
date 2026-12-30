#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Yaperino: a Chatterino-style chat for Twitch, Kick, YouTube and TikTok, with a
//! Chatty-style list of the followed channels that are live (Alt+L).
//!
//! Start options:
//! - `--screenshot <file.png>`: draw sample data once and save a picture (for checks)
//! - `--web-login kick|youtube`: the sign-in window (see weblogin.rs)
//! - `--write-logo <folder>`: write yaperino.png and yaperino.ico there
//! - `--uninstall`: remove the Start menu entry and the Apps list entry (see install.rs)

mod account;
mod app;
mod browser;
mod chat;
mod demo;
mod emotes;
mod eventsub;
mod fetch;
mod hotkeys;
mod install;
mod kick_auth;
mod linkpreview;
mod logo;
mod model;
mod moderation;
mod modlog;
mod namehistory;
mod one_copy;
mod otherchat;
mod paths;
mod platforms;
mod plugins;
mod rules;
mod secret;
mod spell;
mod streamlink;
mod style;
mod tiktokchat;
mod tray;
mod update;
mod weblogin;
mod ws;
mod youtube_auth;

use std::path::PathBuf;

/// The app's name (also its settings folder: %APPDATA%\Yaperino).
pub const APP_ID: &str = "Yaperino";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Settings saved by an earlier test build ("live-streams") move to the new folder once.
fn move_old_settings() {
    let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) else {
        return;
    };
    let new_dir = appdata.join(APP_ID).join("data");
    let new = new_dir.join("app.ron");
    if new.exists() {
        return;
    }
    let old = appdata.join("live-streams").join("data").join("app.ron");
    if old.is_file() && std::fs::create_dir_all(&new_dir).is_ok() {
        let _ = std::fs::copy(&old, &new);
    }
}

/// eframe rewrites app.ron in place, so a crash or power cut while it saves can leave the
/// file half written; eframe would then start from defaults and save those over all the
/// settings. So keep the last copy that reads (app.ron.good) and put it back when app.ron
/// doesn't read; the broken file is kept beside it.
fn keep_good_settings(file: &std::path::Path) {
    let reads = |p: &std::path::Path| {
        std::fs::read_to_string(p)
            .is_ok_and(|s| ron::from_str::<std::collections::HashMap<String, String>>(&s).is_ok())
    };
    if !file.exists() {
        return;
    }
    let good = file.with_extension("ron.good");
    if reads(file) {
        // a window saved while minimized: put back its last normal place
        if let Ok(text) = std::fs::read_to_string(file) {
            if let Ok(mut kv) = ron::from_str::<std::collections::HashMap<String, String>>(&text) {
                if unpark_window(&mut kv) {
                    if let Ok(t) = ron::Options::default().to_string_pretty(&kv, Default::default())
                    {
                        let _ = std::fs::write(file, t);
                    }
                }
            }
        }
        let _ = std::fs::copy(file, &good);
        return;
    }
    // only the newest broken one is kept: they hold sign-ins
    remove_broken(file);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let _ = std::fs::rename(file, file.with_extension(format!("broken-{stamp}.ron")));
    if reads(&good) {
        let _ = std::fs::copy(&good, file);
    }
}

/// Deletes the `app.broken-<time>.ron` files beside `file`.
fn remove_broken(file: &std::path::Path) {
    let Some(files) = file.parent().and_then(|d| std::fs::read_dir(d).ok()) else {
        return;
    };
    for f in files.flatten() {
        let name = f.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("app.broken-") && name.ends_with(".ron") {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// The folder with app.ron: YAPERINO_DATA, or eframe's own.
fn settings_dir() -> Option<PathBuf> {
    std::env::var_os("YAPERINO_DATA")
        .map(PathBuf::from)
        .or_else(|| eframe::storage_dir(APP_ID))
}

/// Sign out: the spare copies of the settings still hold the sign-in, so delete them. The
/// next quit or start makes a new app.ron.good.
#[allow(dead_code)] // called where the accounts are signed out (settings_ui.rs)
pub fn forget_settings_copies() {
    if let Some(dir) = settings_dir() {
        remove_copies(&dir.join("app.ron"));
    }
}

fn remove_copies(file: &std::path::Path) {
    let _ = std::fs::remove_file(file.with_extension("ron.good"));
    remove_broken(file);
}

/// Windows parks a minimized window at -32000, -32000 (160 x 28 big). eframe saves that
/// place when the app is closed while minimized (from the tray, say), and the window then
/// comes back tiny in the top-left corner. `LiveApp::save` keeps the last normal place
/// under "window_normal" and saves that instead.
pub fn parked(window: &str) -> bool {
    window.contains("x:-32000.0")
}

/// Settings saved by a version without that: the parked place is put back to the last
/// normal one, or dropped (the window then opens at its default size). True if changed.
fn unpark_window(kv: &mut std::collections::HashMap<String, String>) -> bool {
    if !kv.get("window").is_some_and(|w| parked(w)) {
        return false;
    }
    match kv.get("window_normal").filter(|w| !parked(w)).cloned() {
        Some(n) => kv.insert("window".into(), n),
        None => kv.remove("window"),
    };
    true
}

/// The window icon (the logo at 64 px).
pub fn icon() -> egui::IconData {
    egui::IconData {
        rgba: logo::rgba(64),
        width: 64,
        height: 64,
    }
}

fn write_logo(dir: &str) -> std::io::Result<()> {
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("yaperino.ico"), logo::ico(&logo::ICO_SIZES))?;
    let img = image::RgbaImage::from_raw(512, 512, logo::rgba(512)).expect("logo size");
    img.save(dir.join("yaperino.png"))
        .map_err(std::io::Error::other)
}

/// Started straight from the build folder (target\debug or target\release)? Then run a copy
/// from %LOCALAPPDATA%\Yaperino\run instead and exit, so the build's own program file is
/// never locked and the next build can always replace it. A copy per build (named by its
/// size and time) so an older copy that is still running doesn't get in the way.
fn run_from_copy(args: &[String]) -> bool {
    if std::env::var_os("YAPERINO_IN_PLACE").is_some() {
        return false;
    }
    let Ok(me) = std::env::current_exe() else {
        return false;
    };
    let in_build = me
        .components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case("target"));
    if !in_build {
        return false;
    }
    let Some(dir) =
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(APP_ID).join("run"))
    else {
        return false;
    };
    let Ok(meta) = std::fs::metadata(&me) else {
        return false;
    };
    let stamp = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let copy = dir.join(format!("{APP_ID}-{}-{stamp}.exe", meta.len()));
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    if !copy.is_file() && std::fs::copy(&me, &copy).is_err() {
        return false;
    }
    // older copies that are no longer running
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            if e.path() != copy {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    std::process::Command::new(&copy)
        .args(args.iter().skip(1))
        .spawn()
        .is_ok()
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // checks (--screenshot) and helper starts run where they are; the app itself runs from a copy
    let special = ["--screenshot", "--web-login", "--write-logo", "--uninstall"];
    if !args.iter().any(|a| special.contains(&a.as_str())) && run_from_copy(&args) {
        return Ok(());
    }
    // the sign-in window for Kick / YouTube (see weblogin.rs)
    if let Some(i) = args.iter().position(|a| a == "--web-login") {
        std::process::exit(weblogin::run(
            args.get(i + 1).map(String::as_str).unwrap_or(""),
        ));
    }
    if let Some(i) = args.iter().position(|a| a == "--write-logo") {
        let r = write_logo(args.get(i + 1).map(String::as_str).unwrap_or("."));
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    if args.iter().any(|a| a == "--uninstall") {
        std::process::exit(if install::uninstall().is_ok() { 0 } else { 1 });
    }
    let shot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(|p| app::Shot::new(PathBuf::from(p)));

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(APP_ID)
        .with_app_id(APP_ID)
        // Chatterino-style own title bar (Settings > Customization can bring Windows' back)
        .with_decorations(false)
        .with_icon(icon())
        .with_inner_size([1570.0, 950.0])
        .with_min_inner_size([360.0, 240.0]);
    if shot.is_some() {
        // never steal focus from what the person is doing during a check
        viewport = viewport.with_active(false).with_position([20.0, 20.0]);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    // YAPERINO_DATA=<folder>: this run keeps its settings there (for trying a build without
    // touching the real ones)
    let data = std::env::var_os("YAPERINO_DATA").map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport,
        persist_window: shot.is_none(),
        run_and_return: true,
        persistence_path: data.as_ref().map(|d| d.join("app.ron")),
        ..Default::default()
    };
    if shot.is_some() {
        return eframe::run_native(
            APP_ID,
            options,
            Box::new(move |cc| Ok(Box::new(app::LiveApp::new(cc, shot)))),
        );
    }
    let dir = settings_dir();
    let mut lock = None;
    if let Some(dir) = &dir {
        match one_copy::claim(dir, std::time::Duration::from_secs(15)) {
            one_copy::Claim::Ours(l) => lock = l,
            one_copy::Claim::Shown => return Ok(()),
            one_copy::Claim::Stuck => {
                one_copy::message(
                    "Yaperino is already running but doesn't answer. Close it (in the Task \
                     Manager if need be), then start it again.",
                );
                return Ok(());
            }
        }
    }
    // before the settings are read: a version that was just replaced may still be saving them
    update::clean_up();
    if data.is_none() {
        move_old_settings();
    }
    if let Some(dir) = &dir {
        keep_good_settings(&dir.join("app.ron"));
    }
    let settings = dir.as_ref().map(|d| d.join("app.ron"));
    let result = eframe::run_native(
        APP_ID,
        options,
        Box::new(move |cc| {
            if let Some(dir) = &dir {
                #[cfg(windows)]
                let hwnd = tray::hwnd_of(cc);
                #[cfg(not(windows))]
                let hwnd = None;
                one_copy::answer(dir, cc.egui_ctx.clone(), hwnd);
            }
            Ok(Box::new(app::LiveApp::new(cc, None)))
        }),
    );
    // the settings are saved now; without this the spare copy keeps an account that was
    // signed out until the next start
    if let Some(file) = settings {
        keep_good_settings(&file);
    }
    // let the updated program have them
    drop(lock);
    update::restart();
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_half_written_settings_file_gets_the_last_good_copy_back() {
        let dir = std::env::temp_dir().join(format!("yaperino-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("app.ron");
        // written the way eframe writes app.ron
        let kv = std::collections::HashMap::from([(
            "app".to_string(),
            "(name: \"a \\\"b\\\" ü\", list: [1, 2])".to_string(),
        )]);
        let good = ron::Options::default()
            .to_string_pretty(&kv, Default::default())
            .unwrap();
        let good = good.as_str();
        std::fs::write(&file, good).unwrap();
        super::keep_good_settings(&file);
        assert_eq!(
            std::fs::read_to_string(dir.join("app.ron.good")).unwrap(),
            good
        );
        // cut off mid-write
        std::fs::write(&file, "{\n    \"app\": \"(x:").unwrap();
        std::fs::write(dir.join("app.broken-1.ron"), "older").unwrap();
        super::keep_good_settings(&file);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), good);
        let broken = std::fs::read_dir(&dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains("broken")
            })
            .count();
        assert_eq!(broken, 1);
        // signed out: only app.ron itself stays
        super::remove_copies(&file);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert!(file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_window_closed_while_minimized_comes_back_where_it_was() {
        let parked = "(normal_geometry:(outer_position_pixels:Some((x:-32000.0,y:-32000.0)),scale_factor:1.0,inner_size_points:(x:160.0,y:28.0)),fullscreen:false,maximized:false)";
        let normal = "(normal_geometry:(outer_position_pixels:Some((x:2600.0,y:40.0)),scale_factor:1.0,inner_size_points:(x:1500.0,y:900.0)),fullscreen:false,maximized:false)";
        let mut kv = std::collections::HashMap::from([
            ("window".to_string(), parked.to_string()),
            ("window_normal".to_string(), normal.to_string()),
        ]);
        assert!(super::unpark_window(&mut kv));
        assert_eq!(kv["window"], normal);
        // nothing to go back to: dropped
        let mut kv = std::collections::HashMap::from([("window".to_string(), parked.to_string())]);
        assert!(super::unpark_window(&mut kv));
        assert!(!kv.contains_key("window"));
        // a normal place stays
        let mut kv = std::collections::HashMap::from([("window".to_string(), normal.to_string())]);
        assert!(!super::unpark_window(&mut kv));
    }
}
