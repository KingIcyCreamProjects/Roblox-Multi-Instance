//! One client: started with its own web folder, brought to the front.

use super::*;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use windows_sys::Win32::UI::{
    Shell::{AssocQueryStringW, ASSOCF_IS_PROTOCOL, ASSOCSTR_COMMAND},
    WindowsAndMessaging::{SetForegroundWindow, SW_RESTORE},
};

/// WebView2 reads this before the folder the app asks for.
const WEB_DIR: &str = "WEBVIEW2_USER_DATA_FOLDER";

/// Debug builds only: the command a launch runs instead of Roblox (E2E with a dummy client).
pub(super) fn test_handler() -> Option<String> {
    cfg!(debug_assertions)
        .then(|| std::env::var("RMI_PLAYER_CMD").ok())
        .flatten()
        .filter(|s| !s.is_empty())
}

/// The command Windows runs for a `roblox-player:` link, the user's own choice included.
fn handler_command() -> Option<String> {
    if let Some(c) = test_handler() {
        return Some(c);
    }
    let mut buf = vec![0u16; 2048];
    let mut n = buf.len() as u32;
    let (link, verb) = (wide("roblox-player"), wide("open"));
    // SAFETY: NUL-terminated strings; buffer and its length match.
    let r = unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_COMMAND,
            link.as_ptr(),
            verb.as_ptr(),
            buf.as_mut_ptr(),
            &mut n,
        )
    };
    let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
    (r == 0 && len > 0).then(|| String::from_utf16_lossy(&buf[..len]))
}

/// The program and its arguments for `uri`. `None`: not a plain `exe ... %1` command, or a
/// link that could end the argument it goes into.
fn command_for(handler: &str, uri: &str) -> Option<(PathBuf, String)> {
    let exe = parse_handler_command(handler)?;
    let h = handler.trim();
    let quotes = if h.starts_with('"') { 2 } else { 0 };
    let args = &h[exe.to_str()?.len() + quotes..];
    let safe = !uri.contains(|c: char| c == '"' || c.is_whitespace() || c.is_control());
    (safe && args.contains("%1")).then(|| (exe, args.trim_start().replacen("%1", uri, 1)))
}

/// `open_uri`, with Roblox's web pages kept in `web`. All clients share one web folder
/// otherwise, and with it the sign-in cookie: after a bot check in it, the client joined as
/// whichever account had opened the page last.
pub(super) fn open(uri: &str, web: &Path) -> io::Result<()> {
    let bad = |m: &str| io::Error::other(m.to_owned());
    let h = handler_command().ok_or_else(|| bad("no roblox-player command"))?;
    let (exe, args) = command_for(&h, uri)
        .filter(|(e, _)| e.is_file())
        .ok_or_else(|| bad("unusual roblox-player command"))?;
    std::fs::create_dir_all(web)?;
    Command::new(exe)
        .raw_arg(args)
        .env(WEB_DIR, web)
        .show_window(SW_SHOWMINNOACTIVE as u16)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

/// Bring this client's window to the front. False: no window, or no longer that client (`None`:
/// any client).
pub(super) fn show(pid: u32, tracker: Option<&str>) -> bool {
    // SAFETY: handle checked, closed by `Handle`; held open so the pid can't be reused.
    let _held = unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let h = Handle(h);
        let same = |t| cmdline_of(h.0).is_some_and(|c| has_tracker(&c, t));
        if !image_is_player(h.0) || !tracker.is_none_or(same) {
            return false;
        }
        h
    };
    let Some(&(_, hw)) = game_windows(&[pid]).first() else {
        return false;
    };
    // SAFETY: a window from EnumWindows; each call tolerates one that closed meanwhile, and
    // ShowWindowAsync never blocks on a hung one.
    unsafe {
        if IsIconic(hw) != 0 {
            ShowWindowAsync(hw, SW_RESTORE);
        }
        SetForegroundWindow(hw) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_link_goes_into_the_handler_command_once() {
        let f = |h, u| command_for(h, u).map(|(e, a)| (e.display().to_string(), a));
        let uri = "roblox-player:1+gameinfo:a%2Bb%1c";
        assert_eq!(
            f(r#""C:\R x\RobloxPlayerBeta.exe" %1"#, uri),
            Some((r"C:\R x\RobloxPlayerBeta.exe".into(), uri.into()))
        );
        assert_eq!(
            f(r#"C:\B\Bloxstrap.exe -player "%1""#, uri),
            Some((r"C:\B\Bloxstrap.exe".into(), format!("-player \"{uri}\"")))
        );
        assert_eq!(f(r#""C:\B\x.exe" -url"#, uri), None, "no place for a link");
        for bad in ["a\" --x", "a b", "a\nb"] {
            assert_eq!(f(r#""C:\B\x.exe" "%1""#, bad), None, "{bad}");
        }
    }
}
