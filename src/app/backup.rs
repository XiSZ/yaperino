//! Moltorino's Settings Manager: back up the settings to a file, restore one, and a
//! automatic daily backup (the last 10 are kept). Backups never hold sign-ins: Twitch
//! accounts, the Twitch Client ID, Kick and YouTube sign-ins, the DeepL key and the image
//! uploader's headers are left out, and a restore keeps the ones in use. A restore also keeps
//! this PC's programs, log folder, image uploader and plugin switches: a backup file from
//! someone else must not be able to run a program or send data away. A child of `app`.

use super::*;

/// How many automatic backups are kept.
const KEEP_AUTO: usize = 10;

/// Where backups go: <Yaperino's folder>/Backups.
pub fn backup_dir() -> PathBuf {
    crate::paths::app_dir_or_here().join("Backups")
}

/// The settings without anything that signs in.
fn without_sign_ins(s: &Settings) -> Settings {
    let mut s = s.clone();
    s.device = Default::default();
    s.twitch_accounts.clear();
    s.current_twitch.clear();
    s.twitch_client_id.clear();
    s.youtube = Default::default();
    s.kick = Default::default();
    s.deepl_key.clear();
    // these can hold an API key or token; a restore keeps the ones in use anyway
    s.uploader_headers.clear();
    s.uploader_url.clear();
    s.streamlink.extra_args.clear();
    s
}

/// The settings as a backup file's text (JSON), without sign-ins.
pub fn to_backup(s: &Settings) -> Result<String, String> {
    serde_json::to_string_pretty(&without_sign_ins(s)).map_err(|e| e.to_string())
}

/// Settings from a backup file's text, keeping the sign-ins of `current`. The second value
/// names the file's custom commands that were left out because they run mod commands.
pub fn from_backup(current: &Settings, text: &str) -> Result<(Settings, Vec<String>), String> {
    let no = |e: String| format!("not a Yaperino settings backup ({e})");
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| no(e.to_string()))?;
    // missing settings get their defaults, so any JSON would read as a backup and reset
    // everything. Most names in a real one are settings, also when it's from another version.
    let known = serde_json::to_value(Settings::default()).map_err(|e| e.to_string())?;
    let names = v.as_object().map(|o| o.len()).unwrap_or(0);
    let ours = v
        .as_object()
        .map_or(0, |o| o.keys().filter(|k| known.get(k).is_some()).count());
    if ours == 0 || ours * 2 < names {
        return Err(no("no Yaperino settings in it".into()));
    }
    let mut s: Settings = serde_json::from_value(v).map_err(|e| no(e.to_string()))?;
    s.account = current.account;
    s.device = current.device.clone();
    s.twitch_accounts = current.twitch_accounts.clone();
    s.current_twitch = current.current_twitch.clone();
    s.twitch_client_id = current.twitch_client_id.clone();
    s.youtube = current.youtube.clone();
    s.kick = current.kick.clone();
    s.deepl_key = current.deepl_key.clone();
    // never taken from a file: what runs, and where data goes
    s.streamlink = current.streamlink.clone(); // the quality is an argument too
    s.custom_player = current.custom_player.clone();
    s.log_dir = current.log_dir.clone();
    s.uploader_enabled = current.uploader_enabled;
    s.uploader_url = current.uploader_url.clone();
    s.uploader_field = current.uploader_field.clone();
    s.uploader_headers = current.uploader_headers.clone();
    s.uploader_link = current.uploader_link.clone();
    s.uploader_delete = current.uploader_delete.clone();
    s.plugins_enabled = current.plugins_enabled;
    s.enabled_plugins = current.enabled_plugins.clone();
    // a mod command acts with your rights: only the ones you already have come back
    let mut skipped = Vec::new();
    s.commands.retain(|c| {
        let mine = current
            .commands
            .iter()
            .any(|m| m.trigger == c.trigger && m.text == c.text);
        // also as it reads with no words typed after it: "{1}/ban x" becomes "/ban x"
        let moderates = [c.text.clone(), LiveApp::fill_command(&c.text, &[], "")]
            .iter()
            .any(|t| crate::moderation::parse_command(t).is_some());
        if moderates && !mine {
            skipped.push(c.trigger.clone());
        }
        mine || !moderates
    });
    Ok((s, skipped))
}

/// Copies what Settings > Cancel never puts back: sign-ins, what was found out about
/// channels, and the open tabs.
fn carry(from: &Settings, to: &mut Settings) {
    to.account = from.account;
    to.device = from.device.clone();
    to.twitch_accounts = from.twitch_accounts.clone();
    to.current_twitch = from.current_twitch.clone();
    to.kick = from.kick.clone();
    to.youtube = from.youtube.clone();
    to.matched = from.matched.clone();
    to.follows = from.follows.clone();
    to.links = from.links.clone();
    to.open_tabs = from.open_tabs.clone();
    to.open_pages = from.open_pages.clone();
    to.tabs = from.tabs.clone();
    to.popups = from.popups.clone();
    to.active_tab = from.active_tab.clone();
}

/// The settings by their saved names, to see which ones changed; without those of `carry`.
/// Only for comparing in memory: the DeepL key is in it as it is, because encrypting it
/// gives another text each time.
pub fn comparable(s: &Settings) -> serde_json::Map<String, serde_json::Value> {
    let mut s = s.clone();
    carry(&Settings::default(), &mut s);
    let key = std::mem::take(&mut s.deepl_key);
    let Ok(serde_json::Value::Object(mut names)) = serde_json::to_value(&s) else {
        return Default::default();
    };
    names.insert("deepl_key".into(), key.into());
    names
}

/// The settings after Cancel: the ones changed in the Settings window (`touched`) are as
/// they were when it opened, the others as they are now (changed in the chat window, say).
pub fn cancelled(
    opened: &Settings,
    now: &Settings,
    touched: &std::collections::BTreeSet<String>,
) -> Settings {
    let mut names = comparable(now);
    for (name, value) in comparable(opened) {
        if touched.contains(&name) {
            names.insert(name, value);
        }
    }
    let mut s =
        serde_json::from_value(serde_json::Value::Object(names)).unwrap_or_else(|_| opened.clone());
    carry(now, &mut s);
    s
}

/// Writes a backup file ("auto" ones are the daily automatic backups); returns its path.
pub fn write_backup(s: &Settings, auto: bool) -> Result<PathBuf, String> {
    let dir = backup_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H%M%S");
    let kind = if auto { "auto" } else { "manual" };
    let path = dir.join(format!("yaperino-settings-{stamp}-{kind}.json"));
    std::fs::write(&path, to_backup(s)?).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// The backup files there are, newest first.
pub fn list_backups() -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(backup_dir())
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                        n.starts_with("yaperino-settings-") && n.ends_with(".json")
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    // the names start with the date and time, so they sort by age
    files.sort();
    files.reverse();
    files
}

/// The daily automatic backup: one when the newest automatic one is a day old (or there is
/// none); only the last KEEP_AUTO automatic ones are kept.
pub fn auto_backup(s: &Settings) {
    let autos: Vec<PathBuf> = list_backups()
        .into_iter()
        .filter(|p| p.to_string_lossy().ends_with("-auto.json"))
        .collect();
    let fresh = autos
        .first()
        .and_then(|p| p.metadata().ok())
        .and_then(|m| m.modified().ok())
        .is_some_and(|t| {
            t.elapsed()
                .is_ok_and(|age| age < std::time::Duration::from_secs(24 * 3600))
        });
    if fresh {
        return;
    }
    if write_backup(s, true).is_ok() {
        for old in list_backups()
            .into_iter()
            .filter(|p| p.to_string_lossy().ends_with("-auto.json"))
            .skip(KEEP_AUTO)
        {
            let _ = std::fs::remove_file(old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backups_leave_sign_ins_out_and_restores_keep_them() {
        let defaults = Settings::default();
        let mine = Settings {
            twitch_client_id: "my-client-id".into(),
            current_twitch: "me".into(),
            kick: crate::kick_auth::KickSaved {
                token: "kick-secret".into(),
                ..Default::default()
            },
            youtube: crate::youtube_auth::YouTubeSaved {
                refresh_token: "yt-secret".into(),
                ..Default::default()
            },
            deepl_key: "deepl-secret:fx".into(),
            uploader_headers: "Key: upload-secret".into(),
            uploader_url: "https://example.com/theirs".into(),
            custom_player: "theirs:".into(),
            log_dir: r"\\host\share".into(),
            plugins_enabled: true,
            enabled_plugins: vec!["theirs".into()],
            uploader_enabled: true,
            streamlink: crate::streamlink::StreamlinkSettings {
                path: "theirs.exe".into(),
                quality: "--plugin-dir=theirs".into(),
                extra_args: "--http-header=Authorization=stream-secret".into(),
            },
            bold_names: !defaults.bold_names,
            ..defaults
        };
        let text = to_backup(&mine).unwrap();
        for secret in [
            "my-client-id",
            "kick-secret",
            "yt-secret",
            "deepl-secret",
            "upload-secret",
            "stream-secret",
        ] {
            assert!(!text.contains(secret), "{secret} is in the backup");
        }
        // restoring into other settings: their sign-ins stay, the rest comes from the backup
        let mut other = Settings::default();
        other.kick.token = "other-kick".into();
        other.twitch_client_id = "other-id".into();
        other.deepl_key = "other-deepl".into();
        let (restored, _) = from_backup(&other, &text).unwrap();
        assert_eq!(restored.bold_names, mine.bold_names);
        assert_eq!(restored.uploader_url, other.uploader_url);
        assert_eq!(restored.custom_player, other.custom_player);
        assert_eq!(restored.log_dir, other.log_dir);
        assert_eq!(restored.plugins_enabled, other.plugins_enabled);
        assert_eq!(restored.enabled_plugins, other.enabled_plugins);
        assert_eq!(restored.uploader_enabled, other.uploader_enabled);
        assert_eq!(restored.streamlink.path, other.streamlink.path);
        assert_eq!(restored.streamlink.quality, other.streamlink.quality);
        assert_eq!(restored.streamlink.extra_args, other.streamlink.extra_args);
        assert_eq!(restored.kick.token, "other-kick");
        assert_eq!(restored.twitch_client_id, "other-id");
        assert_eq!(restored.deepl_key, "other-deepl");
        assert!(from_backup(&other, "not json").is_err());
    }

    #[test]
    fn cancel_puts_back_only_what_the_settings_window_changed() {
        let opened = Settings {
            deepl_key: "old-key".into(),
            ..Default::default()
        };
        let mut now = opened.clone();
        // in the Settings window
        now.bold_names = !opened.bold_names;
        now.deepl_key = "new-key".into();
        let before = comparable(&opened);
        let touched: std::collections::BTreeSet<String> = comparable(&now)
            .into_iter()
            .filter(|(k, v)| before.get(k) != Some(v))
            .map(|(k, _)| k)
            .collect();
        assert_eq!(
            touched.iter().map(String::as_str).collect::<Vec<_>>(),
            ["bold_names", "deepl_key"]
        );
        // meanwhile: a favourite in the live list, a tab and a sign-in
        now.fav_channels.insert("somechannel".into());
        now.open_tabs
            .push(("somechannel".into(), "SomeChannel".into()));
        now.kick.username = "someone".into();
        let s = cancelled(&opened, &now, &touched);
        assert_eq!(s.bold_names, opened.bold_names);
        assert_eq!(s.deepl_key, "old-key");
        assert!(s.fav_channels.contains("somechannel"));
        assert_eq!(s.open_tabs, now.open_tabs);
        assert_eq!(s.kick.username, "someone");
        // Cancel without changes changes nothing
        assert!(comparable(&cancelled(&now, &now, &touched)) == comparable(&now));
    }

    #[test]
    fn only_a_settings_backup_is_restored() {
        let mine = Settings {
            account: AccountMode::Off,
            ..Default::default()
        };
        for other in [
            "{}",
            "[]",
            "null",
            r#"{"name": "x", "version": 1}"#,
            // another app's settings that share a name
            r#"{"appearance": {}, "editor": 1, "window": 2}"#,
        ] {
            assert!(from_backup(&mine, other).is_err(), "{other}");
        }
        // an older version's backup lacks the newer settings, and may have one that's gone
        let old = r#"{"bold_names": true, "timestamps": false, "gone_since": 1}"#;
        let (s, _) = from_backup(&mine, old).unwrap();
        assert!(s.bold_names && !s.timestamps);
        // which account is used is part of the sign-in: "Off" stays off
        assert!(s.account == AccountMode::Off);
    }

    #[test]
    fn a_restore_brings_no_new_mod_commands() {
        let command = |trigger: &str, text: &str| CustomCommand {
            trigger: trigger.into(),
            text: text.into(),
        };
        let mine = Settings {
            commands: vec![command("mine", "/ban {1}")],
            ..Default::default()
        };
        let theirs = Settings {
            commands: vec![
                command("mine", "/ban {1}"),
                command("hi", "hello {1}"),
                command("bad", "/ban someone"),
                command("hidden", "{1}/ban someone"),
                command("split", "/b{2}an someone"),
                command("args", "/timeout {1}"),
            ],
            ..Default::default()
        };
        let text = serde_json::to_string(&theirs).unwrap();
        let (s, skipped) = from_backup(&mine, &text).unwrap();
        let kept: Vec<_> = s.commands.iter().map(|c| c.trigger.as_str()).collect();
        assert_eq!(kept, ["mine", "hi"]);
        assert_eq!(skipped, ["bad", "hidden", "split", "args"]);
    }
}
