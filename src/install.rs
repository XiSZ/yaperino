//! Installing Yaperino for this Windows user (Settings > About), so it shows up in
//! Start and in Settings > Apps > Installed apps like any app, without admin rights:
//! - the program is copied to %LOCALAPPDATA%\Programs\Yaperino\Yaperino.exe,
//! - a Start menu shortcut %APPDATA%\Microsoft\Windows\Start Menu\Programs\Yaperino.lnk,
//! - an Apps list entry under HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Yaperino
//!   whose Uninstall runs `Yaperino.exe --uninstall`.
//!
//! Settings and sign-ins (%APPDATA%\Yaperino) are shared with the copy and kept on uninstall.

use std::path::PathBuf;
use std::process::Command;

pub const UNINSTALL_KEY: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Yaperino";

fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

pub fn install_dir() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Programs")
            .join(crate::APP_ID),
    )
}

pub fn installed_exe() -> Option<PathBuf> {
    install_dir().map(|d| d.join(format!("{}.exe", crate::APP_ID)))
}

pub fn shortcut() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join(format!("{}.lnk", crate::APP_ID)),
    )
}

/// Installed for this user (the copy and its Apps list entry are there).
pub fn is_installed() -> bool {
    installed_exe().is_some_and(|p| p.is_file())
        && no_window(Command::new(crate::paths::system32("reg.exe")).args(["query", UNINSTALL_KEY]))
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
}

/// Is this program the installed copy?
pub fn running_installed() -> bool {
    match (std::env::current_exe().ok(), installed_exe()) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case_path(&b),
        _ => false,
    }
}

trait PathEq {
    fn eq_ignore_ascii_case_path(&self, other: &std::path::Path) -> bool;
}
impl PathEq for PathBuf {
    fn eq_ignore_ascii_case_path(&self, other: &std::path::Path) -> bool {
        self.to_string_lossy()
            .eq_ignore_ascii_case(&other.to_string_lossy())
    }
}

/// A PowerShell single-quoted string.
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The reg.exe lines that make the Apps list entry.
pub fn registry_values(dir: &str, exe: &str, size_kb: u64) -> Vec<(String, &'static str, String)> {
    vec![
        ("DisplayName".into(), "REG_SZ", crate::APP_ID.into()),
        ("DisplayIcon".into(), "REG_SZ", format!("{exe},0")),
        ("DisplayVersion".into(), "REG_SZ", crate::VERSION.into()),
        ("Publisher".into(), "REG_SZ", crate::APP_ID.into()),
        ("InstallLocation".into(), "REG_SZ", dir.into()),
        (
            "UninstallString".into(),
            "REG_SZ",
            format!("\"{exe}\" --uninstall"),
        ),
        ("NoModify".into(), "REG_DWORD", "1".into()),
        ("NoRepair".into(), "REG_DWORD", "1".into()),
        ("EstimatedSize".into(), "REG_DWORD", size_kb.to_string()),
    ]
}

/// Copies the program, makes the Start menu shortcut and the Apps list entry.
/// Running it again updates the copy (the installed copy must be closed).
pub fn install() -> Result<String, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = install_dir().ok_or("no LOCALAPPDATA folder")?;
    let exe = installed_exe().ok_or("no LOCALAPPDATA folder")?;
    // an uninstall helper may still be trying: it must not remove this new copy
    let _ = std::fs::remove_file(removal_marker(&dir));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !running_installed() {
        std::fs::copy(&me, &exe).map_err(|e| {
            format!("Couldn't copy the program (is the installed Yaperino open?): {e}")
        })?;
    }
    let ico = dir.join("yaperino.ico");
    let _ = std::fs::write(&ico, crate::logo::ico(&crate::logo::ICO_SIZES));

    // Start menu shortcut (Windows' own WScript.Shell)
    let lnk = shortcut().ok_or("no APPDATA folder")?;
    let script = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut({}); $s.TargetPath={}; $s.WorkingDirectory={}; $s.IconLocation={}; $s.Description='Chat for Twitch, Kick, YouTube and TikTok'; $s.Save()",
        ps_quote(&lnk.to_string_lossy()),
        ps_quote(&exe.to_string_lossy()),
        ps_quote(&dir.to_string_lossy()),
        ps_quote(&format!("{},0", exe.to_string_lossy())),
    );
    let ok = no_window(
        Command::new(crate::paths::system32(
            r"WindowsPowerShell\v1.0\powershell.exe",
        ))
        .args(["-NoProfile", "-NonInteractive", "-Command", &script]),
    )
    .status()
    .map(|s| s.success())
    .unwrap_or(false);
    if !ok {
        return Err("Couldn't make the Start menu shortcut".into());
    }

    // the Apps list entry (per user, no admin)
    let size_kb = std::fs::metadata(&exe).map(|m| m.len() / 1024).unwrap_or(0);
    for (name, kind, data) in
        registry_values(&dir.to_string_lossy(), &exe.to_string_lossy(), size_kb)
    {
        let ok = no_window(Command::new(crate::paths::system32("reg.exe")).args([
            "add",
            UNINSTALL_KEY,
            "/v",
            &name,
            "/t",
            kind,
            "/d",
            &data,
            "/f",
        ]))
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
        if !ok {
            return Err(format!("Couldn't write the Apps list entry ({name})"));
        }
    }
    Ok(format!(
        "Installed: Yaperino is in Start and in Settings > Apps ({})",
        exe.display()
    ))
}

/// After an in-app update the Apps list still shows the version that was installed: at start
/// the installed copy puts its own number there, over an existing entry only.
pub fn refresh_listed_version() {
    if !cfg!(windows) || !running_installed() {
        return;
    }
    std::thread::spawn(|| {
        let reg = |args: &[&str]| {
            no_window(Command::new(crate::paths::system32("reg.exe")).args(args)).output()
        };
        let Ok(found) = reg(&["query", UNINSTALL_KEY, "/v", "DisplayVersion"]) else {
            return;
        };
        if found.status.success()
            && outdated(&String::from_utf8_lossy(&found.stdout), crate::VERSION)
        {
            let _ = reg(&[
                "add",
                UNINSTALL_KEY,
                "/v",
                "DisplayVersion",
                "/d",
                crate::VERSION,
                "/f",
            ]);
        }
    });
}

/// Does `reg query`'s answer name another version than `version`?
fn outdated(query: &str, version: &str) -> bool {
    query
        .lines()
        .find_map(|l| l.trim().strip_prefix("DisplayVersion"))
        .and_then(|rest| rest.split_whitespace().nth(1))
        .is_some_and(|listed| listed != version)
}

/// Removes the shortcut, the Apps list entry and the installed copy (after this
/// program has closed). Settings and sign-ins stay.
pub fn uninstall() -> Result<(), String> {
    if let Some(l) = shortcut() {
        let _ = std::fs::remove_file(l);
    }
    let _ = no_window(Command::new(crate::paths::system32("reg.exe")).args([
        "delete",
        UNINSTALL_KEY,
        "/f",
    ]))
    .status();
    if let Some(dir) = install_dir().filter(|d| d.is_dir()) {
        // the running copy can't delete itself, nor one that's still open: a hidden helper
        // waits, then removes the folder
        if running_installed() || std::fs::remove_dir_all(&dir).is_err() {
            #[cfg(windows)]
            {
                let marker = removal_marker(&dir);
                std::fs::write(&marker, "").map_err(|e| format!("{}: {e}", marker.display()))?;
                let _ = remove_later(&dir).spawn();
            }
        }
    }
    Ok(())
}

/// The uninstall helper removes `dir` only while this file (next to it) exists.
fn removal_marker(dir: &std::path::Path) -> PathBuf {
    dir.with_extension("uninstall")
}

/// A hidden helper that waits about two seconds, then removes `dir`; while a program in it
/// is still open it tries again, for about a minute. It stops when the marker is gone
/// (Yaperino was installed again).
#[cfg(windows)]
fn remove_later(dir: &std::path::Path) -> Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new(crate::paths::system32("cmd.exe"));
    // raw: cmd doesn't understand the \" that `args` would put around the path
    cmd.arg("/C").raw_arg(format!(
        "ping -n 3 127.0.0.1 >nul & for /L %i in (1,1,60) do @((if not exist \"{1}\" exit 0) & \
         rmdir /s /q \"{0}\" 2>nul & \
         if not exist \"{0}\" (del /q \"{1}\" & exit 0) else ping -n 2 127.0.0.1 >nul)",
        dir.display(),
        removal_marker(dir).display()
    ));
    // so `ping` is found here first, and the helper doesn't sit in the folder it removes
    cmd.current_dir(crate::paths::system32(""));
    no_window(&mut cmd);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_old_listed_version_is_rewritten() {
        let found = "\r\nHKEY_CURRENT_USER\\Software\r\n    DisplayVersion    REG_SZ    0.4.1\r\n";
        assert!(outdated(found, "0.4.2"));
        assert!(!outdated(found, "0.4.1"));
        assert!(!outdated("", "0.4.2"));
    }

    #[cfg(windows)]
    #[test]
    fn the_uninstall_helper_removes_a_folder() {
        let dir = std::env::temp_dir().join(format!("yaperino un test {}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        // the app is still open for longer than the first try
        let exe = dir.join("Yaperino.exe");
        std::fs::copy(crate::paths::system32("ping.exe"), &exe).unwrap();
        let mut open = Command::new(&exe)
            .args(["-n", "6", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::fs::write(removal_marker(&dir), "").unwrap();
        assert!(remove_later(&dir).status().unwrap().success());
        assert!(!dir.exists());
        assert!(!removal_marker(&dir).exists());
        assert!(open.try_wait().unwrap().is_some());
    }

    #[cfg(windows)]
    #[test]
    fn the_uninstall_helper_leaves_a_new_install_alone() {
        let dir = std::env::temp_dir().join(format!("yaperino re test {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Yaperino.exe"), "new").unwrap();
        // no marker: installing again took it away
        assert!(remove_later(&dir).status().unwrap().success());
        assert!(dir.join("Yaperino.exe").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn apps_list_entry() {
        let v = registry_values(
            r"C:\Users\x\AppData\Local\Programs\Yaperino",
            r"C:\Users\x\AppData\Local\Programs\Yaperino\Yaperino.exe",
            12345,
        );
        let get = |n: &str| {
            v.iter()
                .find(|(k, _, _)| k == n)
                .map(|(_, _, d)| d.clone())
                .unwrap()
        };
        assert_eq!(get("DisplayName"), "Yaperino");
        assert_eq!(
            get("UninstallString"),
            r#""C:\Users\x\AppData\Local\Programs\Yaperino\Yaperino.exe" --uninstall"#
        );
        assert!(get("DisplayIcon").ends_with("Yaperino.exe,0"));
        assert_eq!(ps_quote("it's"), "'it''s'");
    }

    #[test]
    fn logo_and_icon() {
        let px = crate::logo::rgba(32);
        assert_eq!(px.len(), 32 * 32 * 4);
        assert_eq!(px[3], 0, "corner is transparent");
        let mid = ((16 * 32 + 16) * 4) as usize;
        assert_eq!(px[mid + 3], 255, "centre is solid");
        let ico = crate::logo::ico(&[16, 32]);
        assert_eq!(&ico[0..6], &[0, 0, 1, 0, 2, 0]);
    }
}
