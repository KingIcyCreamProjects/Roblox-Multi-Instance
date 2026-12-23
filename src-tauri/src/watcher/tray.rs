//! `client.closeFully` (Windows): Roblox leaves a `--launch-to-tray` process by the clock when a
//! client closes, and starts one at sign-in. While the setting is on both go. Which process is
//! a leftover is decided here, without touching the OS.

use super::lock;
use crate::platform::windows as w;
use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;
use tauri::Manager;

/// Left alone this long by everyone: a leftover.
const LEFT_SECS: i64 = 30;
/// Time between two looks.
const EVERY: Duration = Duration::from_secs(10);
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

static WAKE: LazyLock<tokio::sync::Notify> = LazyLock::new(tokio::sync::Notify::new);

/// The setting may have changed.
pub fn wake() {
    WAKE.notify_one();
}

/// A tray process (`--launch-to-tray`, no tracker id: never a client RMI launched).
struct Tray {
    pid: u32,
    started: i64,
    /// Its window is up: the Roblox app, or a game it took over.
    window: bool,
}

#[derive(Default)]
struct Leftovers {
    /// (pid, start) -> when it was last in use.
    used: HashMap<(u32, i64), i64>,
}

impl Leftovers {
    /// The trays to close now. `last_start`: when any Roblox process last started, one already
    /// gone too. A Roblox link starts one that hands the game to the tray and exits, so for a
    /// while after it a tray without a window may be a client on its way up.
    fn due(&mut self, now: i64, trays: &[Tray], last_start: i64, launching: bool) -> Vec<u32> {
        self.used
            .retain(|k, _| trays.iter().any(|t| (t.pid, t.started) == *k));
        let mut out = vec![];
        for t in trays {
            let used = self.used.entry((t.pid, t.started)).or_insert(t.started);
            if t.window {
                *used = now;
            } else if now - *used >= LEFT_SECS {
                out.push(t.pid);
            }
        }
        if launching || now - last_start < LEFT_SECS {
            out.clear();
        }
        out
    }
}

/// A sign-in entry that only puts Roblox by the clock.
fn is_login_entry(command: &str) -> bool {
    command.contains("--launch-to-tray")
        && w::parse_handler_command(command)
            .and_then(|p| Some(p.file_name()?.eq_ignore_ascii_case(super::PROCESS_NAME)))
            .unwrap_or(false)
}

/// Close the leftovers and drop the sign-in entry. Blocking.
fn look(left: &mut Leftovers) {
    for name in w::run_entries(RUN_KEY, &is_login_entry) {
        match w::remove_run_entry(RUN_KEY, &name) {
            Ok(()) => log::info!("removed Roblox's own start at sign-in"),
            Err(e) => log::warn!("Roblox's start at sign-in not removed: {e}"),
        }
    }
    let pids = w::process_ids(super::PROCESS_NAME).unwrap_or_default();
    let trays: Vec<Tray> = pids
        .iter()
        .filter(|p| w::cmdline(**p).is_some_and(|c| w::idle_tray(&c, false)))
        .filter_map(|&pid| {
            Some(Tray {
                pid,
                started: w::start_ms(pid)?.div_euclid(1000),
                window: !w::game_windows(&[pid]).is_empty(),
            })
        })
        .collect();
    if trays.is_empty() {
        left.used.clear();
        return;
    }
    // Every Roblox process starts a log first thing, so a start shows even once it is gone.
    let last_start = pids
        .iter()
        .filter_map(|p| w::start_ms(*p))
        .chain(super::win::logs_created().into_iter().map(|l| l.1))
        .max()
        .unwrap_or(0)
        .div_euclid(1000);
    let now = chrono::Utc::now().timestamp();
    let due = left.due(now, &trays, last_start, crate::launch::launcher::busy());
    if !due.is_empty() {
        w::close_trays(&|p| due.contains(&p));
    }
}

/// Runs for the app's lifetime; no wakeups while the setting is off.
pub fn spawn(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut left = Leftovers::default();
        loop {
            let on = lock(&app.state::<crate::AppState>().settings).pointer("/client/closeFully")
                == Some(&serde_json::Value::Bool(true));
            if !on {
                left = Leftovers::default();
                WAKE.notified().await;
                continue;
            }
            let r = tauri::async_runtime::spawn_blocking(move || {
                look(&mut left);
                left
            });
            left = r.await.unwrap_or_default();
            let _ = tokio::time::timeout(EVERY, WAKE.notified()).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tray(pid: u32, started: i64, window: bool) -> Tray {
        Tray {
            pid,
            started,
            window,
        }
    }

    #[test]
    fn only_trays_nobody_uses_are_leftovers() {
        let mut l = Leftovers::default();
        // running since 0, windowless, nothing started lately
        assert_eq!(l.due(1000, &[tray(1, 0, false)], 0, false), [1]);
        // its window is up (the app, or a game it took over): never, and not right after either
        let mut l = Leftovers::default();
        assert!(l.due(1000, &[tray(1, 0, true)], 0, false).is_empty());
        assert!(l.due(1029, &[tray(1, 0, false)], 0, false).is_empty());
        assert_eq!(l.due(1030, &[tray(1, 0, false)], 0, false), [1]);
        // just started
        let mut l = Leftovers::default();
        assert!(l.due(1000, &[tray(1, 980, false)], 980, false).is_empty());
        assert_eq!(l.due(1010, &[tray(1, 980, false)], 980, false), [1]);
    }

    #[test]
    fn nothing_closes_while_a_roblox_start_may_be_on_its_way() {
        let old = [tray(1, 0, false), tray(2, 0, false)];
        let mut l = Leftovers::default();
        // a link was opened 5 s ago: its process may have handed the game to a tray
        assert!(l.due(1000, &old, 995, false).is_empty());
        assert!(l.due(1024, &old, 995, false).is_empty());
        assert_eq!(l.due(1025, &old, 995, false), [1, 2]);
        assert!(l.due(1026, &old, 995, true).is_empty(), "RMI is launching");
        // a reused pid is another process
        assert!(l.due(2000, &[tray(1, 1999, false)], 0, false).is_empty());
    }

    #[test]
    fn only_robloxs_own_tray_start_is_a_login_entry() {
        let exe = r"C:\U\AppData\Local\Roblox\Versions\version-1\RobloxPlayerBeta.exe";
        assert!(is_login_entry(&format!("\"{exe}\" --launch-to-tray")));
        assert!(is_login_entry(&format!("{exe} --launch-to-tray")));
        assert!(!is_login_entry(&format!("\"{exe}\"")), "opens Roblox");
        assert!(!is_login_entry(r#""C:\x\Other.exe" --launch-to-tray"#));
        assert!(!is_login_entry(
            r#""C:\RobloxPlayerBeta.exe\Other.exe" --launch-to-tray"#
        ));
        assert!(!is_login_entry(""));
    }

    #[test]
    fn login_entries_are_found_and_removed_by_name() {
        let key = format!(r"Software\RMI test {}", std::process::id());
        w::set_run_entry(
            &key,
            "Roblox",
            r#""C:\R\RobloxPlayerBeta.exe" --launch-to-tray"#,
        );
        w::set_run_entry(&key, "Other", r#""C:\x\Other.exe" --launch-to-tray"#);
        assert_eq!(w::run_entries(&key, &is_login_entry), ["Roblox"]);
        w::remove_run_entry(&key, "Roblox").unwrap();
        assert!(w::run_entries(&key, &is_login_entry).is_empty());
        assert_eq!(w::run_entries(&key, &|_| true), ["Other"]);
        w::remove_test_key(&key);
        assert!(w::run_entries(&key, &|_| true).is_empty(), "no key");
    }
}
