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

/// Settings from a backup file's text, keeping the sign-ins of `current`.
pub fn from_backup(current: &Settings, text: &str) -> Result<Settings, String> {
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
    Ok(s)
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
        let restored = from_backup(&other, &text).unwrap();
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
        let s = from_backup(&mine, old).unwrap();
        assert!(s.bold_names && !s.timestamps);
        // which account is used is part of the sign-in: "Off" stays off
        assert!(s.account == AccountMode::Off);
    }
}
