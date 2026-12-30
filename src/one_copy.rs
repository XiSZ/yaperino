//! One Yaperino per data folder. Two copies would overwrite each other's settings, and both
//! would renew the same sign-ins, which signs the account out. A second start asks the copy
//! that's already open to show its window (also from the tray) and closes again.
//!
//! The lock belongs to the open file, so Windows / the kernel frees it even after a crash.

use std::fs::{File, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

/// Locked for as long as the app runs.
const LOCK: &str = "yaperino.lock";
/// Made by a second start; the running copy deletes it and shows its window.
const SHOW: &str = "yaperino.show";

#[derive(Debug)]
pub enum Claim {
    /// Start; keep the file open until the app has closed. None: no lock could be made
    /// (a read-only or network folder, say), which must never keep the app from starting.
    Ours(Option<File>),
    /// The copy that's already open has shown its window.
    Shown,
    /// Another copy holds the lock but doesn't react.
    Stuck,
}

/// Claims `dir`, waiting up to `patience` for a copy that's just closing.
pub fn claim(dir: &Path, patience: Duration) -> Claim {
    let _ = std::fs::create_dir_all(dir);
    let Ok(file) = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK))
    else {
        return Claim::Ours(None);
    };
    let show = dir.join(SHOW);
    let start = Instant::now();
    let mut asked = false;
    let mut shown: Option<Instant> = None;
    loop {
        match file.try_lock() {
            Ok(()) => {
                let _ = std::fs::remove_file(&show);
                return Claim::Ours(Some(file));
            }
            Err(TryLockError::Error(_)) => return Claim::Ours(None),
            Err(TryLockError::WouldBlock) => {}
        }
        if !asked {
            // only the program the person just started may hand the focus on
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    AllowSetForegroundWindow, ASFW_ANY,
                };
                AllowSetForegroundWindow(ASFW_ANY);
            }
            asked = std::fs::write(&show, "").is_ok();
        } else if shown.is_none() && !show.exists() {
            shown = Some(Instant::now());
        }
        match shown {
            // a little longer: a copy that was just closing may have answered
            Some(at) if at.elapsed() > Duration::from_secs(3) => return Claim::Shown,
            // it answered, so it isn't stuck, even if the patience runs out now
            Some(_) => {}
            None if start.elapsed() > patience => {
                let _ = std::fs::remove_file(&show);
                return Claim::Stuck;
            }
            None => {}
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// In the running copy: shows the window whenever a second start asks for it.
pub fn answer(dir: &Path, ctx: egui::Context, hwnd: Option<isize>) {
    let show = dir.join(SHOW);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(300));
        // closing, but still busy: leave the second start waiting for the lock
        #[cfg(windows)]
        if hwnd.is_some_and(|h| unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(h as _) == 0
        }) {
            return;
        }
        if std::fs::remove_file(&show).is_err() {
            continue;
        }
        if let Some(h) = hwnd {
            crate::tray::show(h);
        }
        for cmd in [
            egui::ViewportCommand::Minimized(false),
            egui::ViewportCommand::Focus,
        ] {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, cmd);
        }
    });
}

/// Tells the person something while there's no Yaperino window.
pub fn message(text: &str) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, MB_ICONWARNING, MB_SETFOREGROUND,
        };
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        MessageBoxW(
            std::ptr::null_mut(),
            wide(text).as_ptr(),
            wide(crate::APP_ID).as_ptr(),
            MB_ICONWARNING | MB_SETFOREGROUND,
        );
    }
    #[cfg(not(windows))]
    eprintln!("{text}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_copy_waits_asks_or_gives_up_but_never_runs_beside_the_first() {
        let dir = std::env::temp_dir().join(format!("yaperino-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let Claim::Ours(Some(first)) = claim(&dir, Duration::ZERO) else {
            panic!("the first copy starts");
        };
        assert!(matches!(claim(&dir, Duration::ZERO), Claim::Stuck));
        // the first copy answers
        let show = dir.join(SHOW);
        let answers = std::thread::spawn(move || {
            while std::fs::remove_file(&show).is_err() {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        // answering counts even when the patience runs out while we wait a little longer
        assert!(matches!(claim(&dir, Duration::from_secs(1)), Claim::Shown));
        answers.join().unwrap();
        // an update: the old copy is still closing
        let closing = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(first);
        });
        assert!(matches!(
            claim(&dir, Duration::from_secs(20)),
            Claim::Ours(Some(_))
        ));
        closing.join().unwrap();
        assert!(!dir.join(SHOW).exists());
        // no lock possible (the "folder" is a file): start anyway
        assert!(matches!(
            claim(&dir.join(LOCK), Duration::ZERO),
            Claim::Ours(None)
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
