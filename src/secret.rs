//! Sign-in secrets at rest. On Windows they are encrypted with DPAPI for the current
//! Windows user before they go into app.ron (`enc1:` + hex), so copying the settings file
//! doesn't hand over the accounts. Elsewhere they stay plain text, as before.
//!
//! Use as `#[serde(with = "crate::secret")]` on a `String` field. Loading accepts old plain
//! strings too (they get encrypted at the next save). One that can't be decrypted (another
//! Windows user or PC, or a one-off DPAPI error) stays as the `enc1:` text, so the next save
//! writes it back unchanged and nothing is lost; `is_usable` is false for it, so the app
//! treats it as not signed in and never sends it anywhere.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

const PREFIX: &str = "enc1:";

pub fn serialize<S: Serializer>(v: &str, s: S) -> Result<S::Ok, S::Error> {
    protect(v).serialize(s)
}

pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(unprotect(&String::deserialize(d)?))
}

/// The text as saved: encrypted on Windows; empty stays empty (no DPAPI call, so the
/// sample data of screenshot mode never touches it).
pub fn protect(plain: &str) -> String {
    // a kept blob that didn't decrypt goes back as it was (never encrypted twice)
    if plain.is_empty() || !is_usable(plain) {
        return plain.to_string();
    }
    match dpapi::protect(plain.as_bytes()) {
        Some(blob) => format!("{PREFIX}{}", hex(&blob)),
        None => plain.to_string(),
    }
}

/// The saved text back: plain text passes through, `enc1:` that doesn't decrypt is kept.
pub fn unprotect(saved: &str) -> String {
    let Some(h) = saved.strip_prefix(PREFIX) else {
        return saved.to_string();
    };
    unhex(h)
        .and_then(|b| dpapi::unprotect(&b))
        .and_then(|b| String::from_utf8(b).ok())
        .filter(|p| is_usable(p))
        .unwrap_or_else(|| saved.to_string())
}

/// False for a saved secret that couldn't be decrypted: treat it as not signed in and
/// never send it.
pub fn is_usable(s: &str) -> bool {
    !s.starts_with(PREFIX)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

#[cfg(windows)]
mod dpapi {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        run(data, true)
    }

    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        run(data, false)
    }

    fn run(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(data.len()).ok()?,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let none = std::ptr::null();
        // SAFETY: input points at `data` for the call; DPAPI allocates `out` with LocalAlloc,
        // which is copied and then freed here.
        unsafe {
            let ok = if encrypt {
                CryptProtectData(
                    &input,
                    none as _,
                    none as _,
                    none,
                    none as _,
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    std::ptr::null_mut(),
                    none as _,
                    none,
                    none as _,
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            };
            if ok == 0 || out.pbData.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData as _);
            Some(v)
        }
    }
}

#[cfg(not(windows))]
mod dpapi {
    // shortcut: no OS keychain off Windows (plain text, as before); upgrade when someone asks.
    pub fn protect(_: &[u8]) -> Option<Vec<u8>> {
        None
    }

    pub fn unprotect(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

/// `#[serde(with = "crate::secret::kick")]`: the Kick sign-in with its secrets protected.
pub mod kick {
    use super::*;
    use crate::kick_auth::KickSaved;

    pub fn serialize<S: Serializer>(v: &KickSaved, s: S) -> Result<S::Ok, S::Error> {
        let mut v = v.clone();
        v.client_secret = protect(&v.client_secret);
        v.token = protect(&v.token);
        v.refresh = protect(&v.refresh);
        cookies(&mut v.session.cookies, protect);
        v.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<KickSaved, D::Error> {
        let mut v = KickSaved::deserialize(d)?;
        v.client_secret = unprotect(&v.client_secret);
        v.token = unprotect(&v.token);
        v.refresh = unprotect(&v.refresh);
        cookies(&mut v.session.cookies, unprotect);
        Ok(v)
    }
}

/// `#[serde(with = "crate::secret::youtube")]`: the YouTube sign-in with its secrets protected.
pub mod youtube {
    use super::*;
    use crate::youtube_auth::YouTubeSaved;

    pub fn serialize<S: Serializer>(v: &YouTubeSaved, s: S) -> Result<S::Ok, S::Error> {
        let mut v = v.clone();
        v.client_secret = protect(&v.client_secret);
        v.refresh_token = protect(&v.refresh_token);
        cookies(&mut v.session.cookies, protect);
        v.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<YouTubeSaved, D::Error> {
        let mut v = YouTubeSaved::deserialize(d)?;
        v.client_secret = unprotect(&v.client_secret);
        v.refresh_token = unprotect(&v.refresh_token);
        cookies(&mut v.session.cookies, unprotect);
        Ok(v)
    }
}

/// Web sign-in cookies are the sign-in itself, so their values are protected too.
fn cookies(c: &mut [(String, String)], f: fn(&str) -> String) {
    for (_, v) in c {
        *v = f(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize, Default)]
    struct T {
        #[serde(with = "crate::secret")]
        token: String,
    }

    #[test]
    fn round_trip() {
        let t = T {
            token: "abc123".into(),
        };
        let text = ron::to_string(&t).unwrap();
        // only Windows encrypts; elsewhere the value stays plain text
        #[cfg(windows)]
        {
            assert!(!text.contains("abc123"));
            assert!(text.contains("enc1:"), "{text}");
        }
        let back: T = ron::from_str(&text).unwrap();
        assert_eq!(back.token, "abc123");
        assert_eq!(unprotect(&protect("")), "");
    }

    #[test]
    fn plain_passes_through() {
        let back: T = ron::from_str(r#"(token: "oldplain")"#).unwrap();
        assert_eq!(back.token, "oldplain");
    }

    #[test]
    fn undecryptable_is_kept_and_unusable() {
        // another user's/PC's blob (or garbage): kept byte for byte, written back unchanged
        for blob in ["enc1:zzz", "enc1:00ff"] {
            let text = format!("(token:\"{blob}\")");
            let back: T = ron::from_str(&text).unwrap();
            assert_eq!(back.token, blob);
            assert!(!is_usable(&back.token));
            assert_eq!(ron::to_string(&back).unwrap(), text);
        }
        assert!(is_usable("plain") && is_usable(""));
    }

    #[test]
    fn settings_save_has_no_plain_tokens() {
        let mut s = crate::app::Settings::default();
        s.twitch_accounts.push(crate::account::SavedDevice {
            token: "tw-secret".into(),
            refresh: "tw-refresh".into(),
            ..Default::default()
        });
        s.kick.token = "kick-secret".into();
        s.kick
            .session
            .cookies
            .push(("session_token".into(), "kick-cookie".into()));
        s.youtube.refresh_token = "yt-secret".into();
        s.deepl_key = "deepl-secret".into();
        let text = ron::to_string(&s).unwrap();
        #[cfg(windows)]
        for secret in [
            "tw-secret",
            "tw-refresh",
            "kick-secret",
            "kick-cookie",
            "yt-secret",
            "deepl-secret",
        ] {
            assert!(!text.contains(secret), "{secret} saved in plain text");
        }
        let back: crate::app::Settings = ron::from_str(&text).unwrap();
        assert_eq!(back.twitch_accounts[0].refresh, "tw-refresh");
        assert_eq!(back.kick.session.cookies[0].1, "kick-cookie");
        assert_eq!(back.youtube.refresh_token, "yt-secret");
        assert_eq!(back.deepl_key, "deepl-secret");
    }
}
