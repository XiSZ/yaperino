//! Opening web pages (channel pages, players, sign-in pages) in the default browser,
//! and local folders in the file manager.

/// Only web addresses reach the browser: a plugin's homepage or a chat link could otherwise
/// be a UNC path, `file:` or a custom protocol (`ms-msdt:` and the like) that the shell runs.
pub fn is_web_url(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    u.starts_with("https://") || u.starts_with("http://")
}

/// Opens a web page; anything that isn't http(s) is refused.
pub fn open_url(url: &str) {
    if is_web_url(url) {
        shell_open(url);
    }
}

/// Opens a local folder (logs, plugins, backups, settings) in the file manager. Also the
/// way to open what the user typed in Settings themselves (the custom player's scheme);
/// never pass it text from plugins or chat.
pub fn open_path(path: &str) {
    shell_open(path);
}

/// Windows: asks the shell to open the address, as a double-click on a link would.
/// (Not through `cmd /C start`: cmd treats `&` as "run another command" and cut every
/// address at its first `&`, so e.g. the Twitch player lost `&parent=twitch.tv` and
/// showed "This embed is misconfigured".)
#[cfg(windows)]
fn shell_open(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let (verb, file) = (wide("open"), wide(url));
    // SAFETY: both strings are NUL-terminated UTF-16 that live until the call returns;
    // the window and the other strings may be null.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(target_os = "macos")]
fn shell_open(url: &str) {
    let _ = std::process::Command::new("open").arg(url).spawn();
}

#[cfg(not(any(windows, target_os = "macos")))]
fn shell_open(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

#[cfg(test)]
mod tests {
    use super::is_web_url;

    #[test]
    fn only_web_urls_open_in_the_browser() {
        assert!(is_web_url("https://example.com"));
        assert!(is_web_url("HTTP://example.com/a?b=1&c=2"));
        assert!(!is_web_url("file:///C:/Windows/System32/calc.exe"));
        assert!(!is_web_url(r"\\server\share\evil.exe"));
        assert!(!is_web_url("ms-msdt:/id PCWDiagnostic"));
        assert!(!is_web_url("javascript:alert(1)"));
        assert!(!is_web_url("C:\\Users"));
        assert!(!is_web_url("httpx://example.com"));
    }
}
