//! Scan loop plus the per-OS process/window calls.

use super::{
    farm::Event,
    history::Why,
    is_game_client, is_player_log,
    live::{Joined, Seen, State},
    log_settled,
    logparse::{joined_user, rejoin_events, LogRules, Srv},
    persist_rect, pick_log,
    rules::{
        cooldown_open, decide, is_game_title, joined_elsewhere, keep_skipped, rejoin, rejoin_idle,
        wrong_account, Cfg, Rejoin, Snap, REASON_DROPPED, REASON_IDLE, REASON_LEFT,
        REASON_WRONG_ACCOUNT,
    },
    tracker_from_cmdline, Cause, ClientInfo, VaultLookup, PROCESS_NAME,
};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tauri::{AppHandle, Emitter, Manager};

struct Win {
    /// left, top, right, bottom; `None` while minimized or on no monitor.
    rect: Option<[i32; 4]>,
    title: String,
    /// True for a Roblox game window (false for popups/dialogs so they never overwrite saved rects).
    is_game: bool,
}

impl Win {
    fn area(&self) -> i64 {
        self.rect.map_or(0, |[l, t, r, b]| {
            i64::from(r - l).max(0) * i64::from(b - t).max(0)
        })
    }
}

/// Win32 lives in `platform::windows`, shared with the launcher.
#[cfg(windows)]
mod sys {
    use super::Win;
    use crate::platform::windows as w;
    use std::collections::HashSet;
    use zeroize::Zeroizing;

    /// Visible, unowned top-level windows of `pids`: (pid, window).
    pub fn windows_of(pids: &HashSet<u32>) -> Vec<(u32, Win)> {
        let pids: Vec<u32> = pids.iter().copied().collect();
        w::windows_of(&pids)
            .into_iter()
            .map(|(p, h)| {
                (
                    p,
                    Win {
                        // past the edge while the wall shows it: not its own place
                        rect: w::rect(h)
                            .filter(|&[l, t, r, b]| w::on_a_monitor((l, t, r - l, b - t))),
                        title: w::title(h),
                        is_game: w::is_game_window(h),
                    },
                )
            })
            .collect()
    }

    pub fn close_verified(pid: u32, started: i64) -> Result<bool, String> {
        w::close_verified(pid, Some(started), None, true)
    }

    /// At once: see `platform::windows::close_verified`.
    pub fn kill_verified(pid: u32, started: i64) -> Result<bool, String> {
        w::close_verified(pid, Some(started), None, false)
    }

    pub fn cmdline(pid: u32) -> Option<Zeroizing<String>> {
        w::cmdline(pid)
    }

    pub fn start_ms(pid: u32) -> Option<i64> {
        w::start_ms(pid)
    }

    /// Foreground window (as isize, HWND is not Send) and its pid.
    pub fn foreground() -> Option<(isize, u32)> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        // SAFETY: plain queries; a null window is handled.
        unsafe {
            let h = GetForegroundWindow();
            if h.is_null() {
                return None;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            Some((h as isize, pid))
        }
    }

    /// Give the foreground back to `prev`; Windows may refuse (we are a background
    /// process), then minimize `stolen`: SW_MINIMIZE hands activation to the next window
    /// in z-order (normally `prev`); SW_SHOWMINNOACTIVE would leave a foreground window
    /// foreground.
    pub fn refocus(prev: isize, stolen: isize) {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, IsWindow, SetForegroundWindow, ShowWindowAsync, SW_MINIMIZE,
        };
        let (prev, stolen) = (prev as HWND, stolen as HWND);
        // SAFETY: both handles are checked by the calls themselves (stale handles fail);
        // ShowWindowAsync never blocks on a hung window.
        unsafe {
            if IsWindow(prev) == 0
                || SetForegroundWindow(prev) == 0
                || GetForegroundWindow() != prev
            {
                ShowWindowAsync(stolen, SW_MINIMIZE);
            }
        }
    }

    pub fn fullscreen(h: isize) -> bool {
        w::fullscreen(h)
    }

    pub fn is_tracked(pid: u32, tracker: &str) -> bool {
        w::cmdline(pid).is_some_and(|c| w::has_tracker(&c, tracker))
    }

    /// Retitle `pid`'s game windows that show "Roblox" or `name` but not `want`; true if
    /// one was changed.
    pub fn retitle(pid: u32, name: &str, want: &str) -> bool {
        let mut done = false;
        for (_, h) in w::game_windows(&[pid]) {
            if super::needs_retitle(&w::title(h), name, want) {
                done |= w::set_title(h, want);
            }
        }
        done
    }

    /// Watcher-off path: game windows first (no process snapshot), command lines only of
    /// the few whose title may be wrong. Returns early without locking or cloning the vault
    /// when no Roblox game windows exist (the common idle case).
    pub fn retitle_all(st: &crate::AppState, hidden: bool, unlocked: &dyn Fn() -> bool) {
        let wins = w::all_game_windows();
        if wins.is_empty() {
            return;
        }
        // When names are visible, only windows titled "Roblox" can ever need retitling.
        let titled: Vec<(u32, windows_sys::Win32::Foundation::HWND, String)> = wins
            .into_iter()
            .filter_map(|(pid, h)| {
                let cur = w::title(h);
                if !hidden && cur.trim() != "Roblox" {
                    return None;
                }
                Some((pid, h, cur))
            })
            .collect();
        if titled.is_empty() {
            return;
        }
        let accounts: Vec<(String, String)> = match super::super::lock(&st.vault).as_ref() {
            Some(v) => v
                .payload()
                .accounts
                .iter()
                .map(|a| (a.tracker_id.clone(), a.username.clone()))
                .collect(),
            None => return,
        };
        if accounts.is_empty() {
            return;
        }
        for (pid, h, cur) in titled {
            if !super::retitle_candidate(&cur, hidden, &accounts) {
                continue;
            }
            let Some(tr) = w::cmdline(pid).and_then(|c| super::tracker_from_cmdline(&c)) else {
                continue;
            };
            let Some((_, name)) = accounts.iter().find(|a| a.0 == tr) else {
                continue;
            };
            let want = if hidden { "Roblox" } else { name.as_str() };
            if super::needs_retitle(&cur, name, want) && w::set_title(h, want) {
                if !hidden && unlocked() {
                    log::info!("window of {name} retitled");
                } else {
                    log::info!("window of pid {pid} retitled");
                }
            }
        }
    }
}

/// macOS: processes via sysinfo, windows via Accessibility, both in `platform::macos`.
#[cfg(target_os = "macos")]
mod sys {
    use super::Win;
    use crate::platform::macos as m;
    use std::collections::HashSet;
    use zeroize::Zeroizing;

    /// Standard windows of `pids`: (pid, window) with rect as [left, top, right, bottom].
    pub fn windows_of(pids: &HashSet<u32>) -> Vec<(u32, Win)> {
        pids.iter()
            .flat_map(|&p| m::ax::windows(p).into_iter().map(move |w| (p, w)))
            .map(|(p, w)| {
                let rect = (!m::ax::minimized(&w))
                    .then(|| m::ax::frame(&w))
                    .flatten()
                    .map(|[x, y, w, h]| [x, y, x + w, y + h]);
                let title = m::ax::title(&w).unwrap_or_default();
                (
                    p,
                    Win {
                        rect,
                        title,
                        is_game: true,
                    },
                )
            })
            .collect()
    }

    pub fn close_verified(pid: u32, started: i64) -> Result<bool, String> {
        m::close_verified(pid, Some(started), None)
    }

    pub fn cmdline(pid: u32) -> Option<Zeroizing<String>> {
        m::cmdline(pid)
    }

    pub fn start_ms(pid: u32) -> Option<i64> {
        m::start_ms(pid)
    }

    /// Frontmost app as (its pid as the handle, pid).
    pub fn foreground() -> Option<(isize, u32)> {
        m::ax::frontmost_pid().map(|p| (p as isize, p))
    }

    /// Make `prev`'s app frontmost again.
    pub fn refocus(prev: isize, _stolen: isize) {
        m::ax::activate(prev as u32);
    }

    /// Windows only.
    pub fn fullscreen(_: isize) -> bool {
        false
    }

    pub fn is_tracked(pid: u32, tracker: &str) -> bool {
        m::cmdline(pid).is_some_and(|c| m::has_tracker(&c, tracker))
    }

    /// Windows only: titles are not re-applied on macOS.
    pub fn retitle(_: u32, _: &str, _: &str) -> bool {
        false
    }
}

/// Linux: processes from /proc; no window access (Wayland), so titles and rects stay empty.
#[cfg(target_os = "linux")]
mod sys {
    use super::Win;
    use std::collections::HashSet;
    use zeroize::Zeroizing;

    pub fn windows_of(_: &HashSet<u32>) -> Vec<(u32, Win)> {
        Vec::new()
    }

    /// Closes the whole client the process belongs to (several processes per Sober client).
    pub fn close_verified(pid: u32, started: i64) -> Result<bool, String> {
        if start_ms(pid).is_some_and(|ms| (ms.div_euclid(1000) - started).abs() > 2) {
            return Err("That process is no longer this Roblox client.".into());
        }
        let cmd = cmdline(pid).ok_or("The client is gone.")?;
        let tracker = super::tracker_from_cmdline(&cmd).ok_or("Not a client RMI launched.")?;
        Ok(crate::platform::linux::stop(&tracker) > 0)
    }

    pub fn cmdline(pid: u32) -> Option<Zeroizing<String>> {
        let raw = Zeroizing::new(std::fs::read(format!("/proc/{pid}/cmdline")).ok()?);
        let args: Vec<&[u8]> = raw.split(|b| *b == 0).collect();
        Some(Zeroizing::new(
            String::from_utf8_lossy(&args.join(&b' ')).into_owned(),
        ))
    }

    /// Start time from /proc/<pid>/stat field 22 (clock ticks since boot) plus the boot time.
    pub fn start_ms(pid: u32) -> Option<i64> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // the command name (field 2) may hold spaces and parentheses: count from its end
        let ticks: i64 = stat
            .rsplit_once(')')?
            .1
            .split_whitespace()
            .nth(19)?
            .parse()
            .ok()?;
        let boot_s: i64 = std::fs::read_to_string("/proc/stat")
            .ok()?
            .lines()
            .find_map(|l| l.strip_prefix("btime "))?
            .trim()
            .parse()
            .ok()?;
        // ponytail: assumes 100 clock ticks a second (every mainstream Linux build); when it
        // is not, `start_ms_or` sees the mismatch and uses the second-resolution start.
        Some(boot_s * 1000 + ticks * 10)
    }

    pub fn foreground() -> Option<(isize, u32)> {
        None
    }

    pub fn refocus(_: isize, _: isize) {}

    pub fn fullscreen(_: isize) -> bool {
        false
    }

    pub fn is_tracked(pid: u32, tracker: &str) -> bool {
        cmdline(pid).is_some_and(|c| super::tracker_from_cmdline(&c).as_deref() == Some(tracker))
    }
    pub fn retitle(_: u32, _: &str, _: &str) -> bool {
        false
    }
}

#[cfg(not(windows))]
use sys::close_verified as kill_verified;
#[cfg(windows)]
use sys::kill_verified;
pub(crate) use sys::start_ms;
use sys::{close_verified, cmdline, retitle, windows_of};

/// A tracked client's window shows Roblox's own title or the username but not the one
/// RMI wants (Roblox resets it to "Roblox" on a return to its home app; privacy toggles
/// flip `want`). Any other title (a bootstrapper's) is left alone.
fn needs_retitle(cur: &str, name: &str, want: &str) -> bool {
    let cur = cur.trim();
    cur != want && (cur == "Roblox" || cur == name)
}

/// Before knowing a window's account: could `needs_retitle` hold for it? Correct titles
/// never qualify, so a settled set of clients costs no command-line reads.
#[cfg(any(windows, test))]
fn retitle_candidate(cur: &str, hidden: bool, accounts: &[(String, String)]) -> bool {
    let cur = cur.trim();
    if hidden {
        cur != "Roblox" && accounts.iter().any(|a| a.1 == cur)
    } else {
        cur == "Roblox"
    }
}

#[cfg(windows)]
static RETITLE_WAKE: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

/// Wake the Windows watcher-off retitle task (watcher toggle, privacy toggle, vault unlock).
#[cfg(windows)]
pub fn wake_retitle() {
    RETITLE_WAKE.notify_one();
}

/// Windows: re-apply launch titles every 6 s while the watcher is off (its scan does it
/// when on) and the vault is unlocked. Parks with zero wakeups while watching or locked.
#[cfg(windows)]
pub fn spawn_retitle(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let notified = RETITLE_WAKE.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let (watching, unlocked) = {
                let st = app.state::<crate::AppState>();
                let watching = super::rules::wanted(&super::lock(&st.settings));
                let unlocked = super::lock(&st.vault).is_some();
                (watching, unlocked)
            };
            if watching || !unlocked {
                notified.await;
                continue;
            }
            tokio::select! {
                _ = notified => {}
                _ = tokio::time::sleep(std::time::Duration::from_secs(6)) => {}
            }
            let h = app.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                let st = h.state::<crate::AppState>();
                let is_unlocked = || super::lock(&st.vault).is_some();
                if !is_unlocked() {
                    return;
                }
                // Re-read watching/hidden in case they flipped during the sleep.
                let (watching, hidden_now) = {
                    let s = super::lock(&st.settings);
                    (super::rules::wanted(&s), crate::settings::names_hidden(&s))
                };
                if watching {
                    return;
                }
                // catch_unwind: debug builds only (release aborts on panic).
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    sys::retitle_all(st.inner(), hidden_now, &is_unlocked)
                }))
                .is_err()
                {
                    log::error!("retitle pass panicked; continuing");
                }
            })
            .await;
        }
    });
}
pub(super) use sys::{foreground, fullscreen, is_tracked, refocus};

/// Precise start (ms) for log picking: same-second batch launches stay apart.
fn start_ms_or(pid: u32, started_s: i64) -> i64 {
    // A reused pid has another start: fall back to the second-resolution one.
    start_ms(pid)
        .filter(|ms| (ms.div_euclid(1000) - started_s).abs() <= 2)
        .unwrap_or(started_s * 1000)
}

/// Running Roblox clients as (pid, start time) pairs. `None` if the process snapshot is
/// incomplete (missing RMI's own PID).
pub fn running_clients() -> Option<HashSet<(u32, i64)>> {
    Some(clients(&mut System::new())?.0.into_iter().collect())
}

/// The clients as (pid, start in secs), and per client the start of its newest web page: it
/// opens one for its bot check.
type Clients = (Vec<(u32, i64)>, HashMap<u32, i64>);

/// See `running_clients`. sysinfo opens every process there is (11 ms), so Windows is asked
/// for the clients only.
#[cfg(windows)]
fn clients(_: &mut System) -> Option<Clients> {
    use crate::platform::windows as w;
    let (mut pids, mut pages) = (vec![], vec![]);
    let read = w::each_process(|pid, parent, name| {
        if w::is_exe(name, PROCESS_NAME) {
            pids.push(pid);
        } else if w::is_exe(name, w::WEB_PAGE_EXE) {
            pages.push((parent, pid));
        }
    });
    let start = |pid| start_ms(pid).map(|ms| ms.div_euclid(1000));
    // 0: it runs, but Windows does not let RMI ask
    let known = |pid| start(pid).or_else(|| (!w::ended(pid)).then_some(0));
    let found: Vec<_> = pids.iter().filter_map(|p| Some((*p, known(*p)?))).collect();
    let mut web = HashMap::new();
    for (parent, pid) in pages.into_iter().filter(|(p, _)| pids.contains(p)) {
        let t: &mut i64 = web.entry(parent).or_default();
        *t = (*t).max(start(pid).unwrap_or(0));
    }
    read.then_some((found, web))
}

/// Only Windows runs a client's page as a process of it.
#[cfg(not(windows))]
fn clients(sys: &mut System) -> Option<Clients> {
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    sys.process(Pid::from_u32(std::process::id()))?;
    let all = sys.processes().values();
    let found = all
        .filter(|p| p.name().eq_ignore_ascii_case(PROCESS_NAME))
        .map(|p| (p.pid().as_u32(), p.start_time() as i64))
        .collect();
    Some((found, HashMap::new()))
}

/// `watcher_kill`: only RobloxPlayerBeta.exe game clients (never the tray/desktop app);
/// Err if it survived.
pub fn kill_client(pid: u32) -> Result<(), String> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[Pid::from_u32(pid)]),
        true,
        ProcessRefreshKind::nothing(),
    );
    let started = sys
        .process(Pid::from_u32(pid))
        .filter(|p| p.name().eq_ignore_ascii_case(PROCESS_NAME))
        .map(|p| p.start_time() as i64)
        .ok_or("Not a Roblox client process.")?;
    if !cmdline(pid).is_some_and(|c| is_game_client(&c)) {
        return Err("Not a Roblox game client.".into());
    }
    if close_verified(pid, started)? {
        Ok(())
    } else {
        Err("The client did not close.".into())
    }
}

/// A saved account as one scan sees it.
#[derive(Clone)]
struct Acc {
    id: String,
    name: String,
    friend_paused: bool,
    user: Option<u64>,
}

#[derive(Default)]
struct Track {
    pre: bool,
    /// The account RMI launched it for (its tracker id).
    launched: Option<Acc>,
    /// Who plays in it: `launched`, or whoever it joined as instead (`None`: not saved here).
    account: Option<(String, String)>,
    /// User id of its last join, from the log.
    user: Option<u64>,
    /// It joined as another account than `launched`.
    wrong: bool,
    /// The owner knows it stays the wrong account (said once).
    told: bool,
    /// Its bot check is on screen: hands off.
    at_check: bool,
    /// When Roblox answered its last join with a bot check (secs), from the log.
    asked: Option<i64>,
    srv: Srv,
    /// When the client last became idle (start, or last left/disconnect).
    idle_since: i64,
    last_event: Option<i64>,
    log: Option<PathBuf>,
    /// `log`, once it was read. Kept open: Windows takes 10 ms to open a file that is being
    /// written to, and a client writes to its log all the time.
    file: Option<File>,
    /// `log` was created at/after the client started (see `log_settled`).
    log_settled: bool,
    /// Bytes of `log` already parsed.
    log_pos: u64,
    /// Bytes of `log` already looked at between scans (`Scanner::peek`).
    peek_pos: u64,
    /// The log has been read and had content.
    evidence: bool,
    /// The first read skipped the log's start (a long log): a join may sit in the part not
    /// read, so an `Unknown` state there is no evidence of "no server".
    cut: bool,
    rect: Option<[i32; 4]>,
    /// A window titled "Roblox"/expected was seen (past the loading splash).
    game_title_seen: bool,
    /// Last failed close (secs): back off instead of retrying every scan.
    close_failed: Option<i64>,
    /// Last joined (place, jobId) from the log, for auto reconnect.
    last_join: Option<(u64, String)>,
    /// First joined place of the log (the place it was launched into).
    start_place: Option<u64>,
    /// A private/reserved server or teleport marker was seen in the log.
    marked: bool,
    /// Disconnect reason not yet acted on (kept until a reconnect close succeeds).
    reason: Option<u32>,
    /// Disconnect reason this scan read.
    fresh: Option<u32>,
    /// Cut off from its server since its last join, or closed by the watcher: down for the farm
    /// summary, though the client may still show its error screen.
    lost: bool,
    /// Why it is `lost`.
    code: Option<u32>,
    /// A log pick was tried: a client first seen past `LOG_AFTER_MS` still gets one.
    looked: bool,
}

impl Track {
    /// The log can show "no server": read with content, this client's own (`log_settled`),
    /// not a home-screen launch, and not a cut log still `Unknown` (it may have joined in
    /// the part not read).
    fn no_server_evidence(&self, home: bool) -> bool {
        self.evidence && self.log_settled && !home && !(self.cut && self.srv == Srv::Unknown)
    }

    /// Its bot check is on screen: not in a server, and it opened a web page since it is not. An
    /// older page (`web`: its start, secs) is a check it passed before it joined and dropped.
    fn checking(&self, home: bool, web: Option<i64>) -> bool {
        self.no_server_evidence(home)
            && self.srv != Srv::Joined
            && web.is_some_and(|s| s >= self.idle_since)
    }

    /// A new log guess: everything read from the old log goes with it.
    fn repick(&mut self, log: Option<PathBuf>, settled: bool, started: i64) {
        self.log = log;
        self.file = None;
        self.log_settled = settled;
        self.log_pos = 0;
        self.peek_pos = 0;
        self.user = None;
        self.evidence = false;
        self.cut = false;
        self.srv = Srv::Unknown;
        self.idle_since = started;
        self.last_event = None;
        self.asked = None;
        self.last_join = None;
        self.start_place = None;
        self.marked = false;
        self.reason = None;
        self.lost = false;
        self.code = None;
    }

    /// Its log, open.
    fn open(&mut self) -> Option<&File> {
        if self.file.is_none() {
            self.file = File::open(self.log.as_ref()?).ok();
        }
        self.file.as_ref()
    }

    /// A join or a drop in the log text since the last look.
    fn news(&mut self) -> bool {
        let mut pos = self.peek_pos.max(self.log_pos);
        let new = self.open().and_then(|f| read_new(f, &mut pos));
        self.peek_pos = pos;
        let Some((text, _)) = new else {
            return false;
        };
        let (join, reason, _) = rejoin_events(&text);
        join.is_some() || reason.is_some()
    }

    /// Take in new log text.
    fn read(&mut self, text: &str, rules: &LogRules, now: i64) {
        self.evidence = true;
        let (join, r, marked) = rejoin_events(text);
        self.marked |= marked;
        if let Some(j) = join {
            self.start_place.get_or_insert(j.0);
            self.last_join = Some(j);
            self.reason = None; // a later join supersedes an old disconnect
            self.lost = false;
            self.code = None;
        }
        self.user = joined_user(text).or(self.user);
        if let Some(r) = r.filter(|r| *r != REASON_LEFT) {
            self.lost = true;
            self.code = Some(r);
        }
        self.reason = r.or(self.reason);
        self.fresh = r;
        if let Some(at) = text.rfind("challengedByGcs") {
            // a join after it: passed
            let mut after = text[at..].lines();
            let passed = after.any(|l| rules.classify(l) == Some(Srv::Joined));
            self.asked = (!passed).then_some(now);
        }
        let new = rules.state_of(text, self.srv);
        if new != self.srv {
            self.srv = new;
            self.last_event = Some(now);
            if matches!(new, Srv::Left | Srv::Disconnected) {
                self.idle_since = now;
            }
        }
    }

    /// Who it was launched for, and who really plays in it (`saved`: every account).
    fn identify(&mut self, launched: Option<&Acc>, saved: &HashMap<String, Acc>) {
        self.launched = launched.cloned();
        self.wrong = wrong_account(launched.and_then(|a| a.user), self.user);
        let plays = if self.wrong {
            saved.values().find(|a| a.user == self.user)
        } else {
            launched
        };
        self.account = plays.map(|a| (a.id.clone(), a.name.clone()));
        self.told &= self.wrong;
    }

    /// The last join was a plain public join of the start place, so its jobId is rejoinable.
    /// A cut (>1 MiB) log may have skipped an earlier private-server or teleport marker.
    fn plain_join(&self) -> bool {
        !self.cut && !self.marked && self.last_join.as_ref().map(|j| j.0) == self.start_place
    }

    /// For the local API's status. `age_s`: since the client started.
    fn state(&self, home: bool, age_s: i64) -> State {
        if self.lost || self.wrong {
            State::Dropped
        } else if self.at_check {
            State::Check
        } else if self.srv == Srv::Unknown
            && (age_s < LOADING_SECS || self.no_server_evidence(home))
        {
            State::Starting
        } else {
            State::Playing
        }
    }
}

/// A client whose log says nothing is taken for loading this long.
const LOADING_SECS: i64 = 120;

/// Wait after a failed close before trying that client again.
const RETRY_FAILED_CLOSE_SECS: i64 = 60;

/// Immutable per-client metadata parsed once per `(pid, started)`.
#[derive(Clone)]
struct CmdInfo {
    tracker: Option<String>,
    game: bool,
    home: bool,
    start_ms: i64,
}

/// `key`'s `CmdInfo`, read once per client. A failed read (it may still be starting) counts for
/// this scan only: kept, the client would be no game for as long as it runs.
fn cmd_info(
    cache: &mut HashMap<(u32, i64), CmdInfo>,
    key: (u32, i64),
    read: impl FnOnce() -> Option<zeroize::Zeroizing<String>>,
) -> CmdInfo {
    if let Some(i) = cache.get(&key) {
        return i.clone();
    }
    let cmd = read();
    let c = cmd.as_deref().map_or("", |c| c.as_str());
    let info = CmdInfo {
        tracker: tracker_from_cmdline(c),
        game: is_game_client(c),
        home: super::is_home_launch(c),
        start_ms: start_ms_or(key.0, key.1),
    };
    if cmd.is_some() {
        cache.insert(key, info.clone());
    }
    info
}

/// While clients run, this often between two scans: did one go, join or drop?
const PEEK: std::time::Duration = std::time::Duration::from_millis(500);

struct Scanner {
    sys: System,
    /// Roblox processes at the last scan.
    pids: HashSet<u32>,
    /// Those of `pids` that `peek` found gone.
    #[cfg(not(target_os = "linux"))]
    ended: HashSet<u32>,
    /// Clients at their bot check at the last scan.
    checks: HashSet<u32>,
    /// Keyed by (pid, start time) so a reused pid is a new client.
    tracks: HashMap<(u32, i64), Track>,
    /// Cached immutable command-line parse + precise start time per live client.
    cmd_cache: HashMap<(u32, i64), CmdInfo>,
    /// Cached Linux isolation flag so scan doesn't shell out to `capabilities()` repeatedly.
    isolated_linux: Option<bool>,
    rules: LogRules,
    /// A join was matched on some client this run, so the rules are known to work.
    proven: bool,
    /// Why each account that is down dropped: its client, and what it logged, may be gone.
    codes: HashMap<String, u32>,
    epoch: Arc<AtomicU64>,
    my: u64,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Linux: a client writes only to its own Sober profile, `<data>/rmi-sober/<tracker>/...`;
/// one without a tracker uses the user's own profile.
fn in_profile(log: &Path, tracker: Option<&str>) -> bool {
    let has = |name: &str| log.components().any(|c| c.as_os_str() == name);
    match tracker {
        Some(t) => has(t),
        None => !has("rmi-sober"),
    }
}

/// May this client have written `log`? Off Linux all clients share one log folder.
fn own_log(log: &Path, tracker: Option<&str>) -> bool {
    !cfg!(target_os = "linux") || in_profile(log, tracker)
}

/// Where Roblox writes its player logs. Linux: one folder per Sober profile.
pub(super) fn log_dirs() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    return dirs::home_dir()
        .map(|h| h.join("Library/Logs/Roblox"))
        .into_iter()
        .collect();
    #[cfg(target_os = "linux")]
    return crate::platform::linux::log_dirs();
    #[cfg(windows)]
    dirs::data_local_dir()
        .map(|d| d.join("Roblox").join("logs"))
        .into_iter()
        .collect()
}

/// Complete new lines since `*pos` (a partial last line waits for the next scan), and
/// whether this read skipped the start of the log: a first read of a huge log only takes its
/// last MiB. At most `READ_CAP` per read; a line longer than that is skipped.
fn read_new(mut f: &File, pos: &mut u64) -> Option<(String, bool)> {
    const READ_CAP: u64 = 4 << 20;
    let len = f.metadata().ok()?.len();
    if *pos > 0 && len == *pos {
        return Some((String::new(), false));
    }
    if len < *pos {
        *pos = 0;
    }
    let from = if *pos == 0 {
        len.saturating_sub(1 << 20)
    } else {
        *pos
    };
    let cut = *pos == 0 && from > 0;
    f.seek(SeekFrom::Start(from)).ok()?;
    let n = (len - from).min(READ_CAP);
    let mut b = Vec::new();
    f.take(n).read_to_end(&mut b).ok()?;
    let end = b.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
    if end == 0 && b.len() as u64 == READ_CAP {
        *pos = from + READ_CAP; // no newline in a full read: never re-read it every scan
        return Some((String::new(), cut));
    }
    *pos = from + end as u64;
    Some((String::from_utf8_lossy(&b[..end]).into_owned(), cut))
}

/// The client left by its own way out (its window closed, by the owner or by RMI): it logs this
/// at the very end. A crashed or killed one does not.
fn closed_normally(log: &Path) -> bool {
    let tail = || {
        let mut f = std::fs::File::open(log).ok()?;
        let len = f.metadata().ok()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(64 << 10))).ok()?;
        let mut b = Vec::new();
        f.read_to_end(&mut b).ok()?;
        Some(String::from_utf8_lossy(&b).contains("[FLog::SingleSurfaceApp] shutDown"))
    };
    tail().unwrap_or(false)
}

/// Bring a newly-checked client forward only while RMI itself is in front: a game (Roblox or
/// any other) or any other window in front means the person is doing something else, and the
/// CheckBar is enough. Never answers the check; `show_client` only raises the window.
fn bot_check_raise(fg_pid: Option<u32>, own_pid: u32) -> bool {
    fg_pid == Some(own_pid)
}

/// Player/crash logs with creation time in ms.
pub(super) fn logs_created() -> Vec<(PathBuf, i64)> {
    log_dirs()
        .into_iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_player_log))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let t = m.created().or_else(|_| m.modified()).ok()?;
            let ms = t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
            Some((e.path(), ms as i64))
        })
        .collect()
}

#[cfg(windows)]
fn client_memory(_: &System, pid: u32) -> u64 {
    crate::platform::windows::private_bytes(pid)
}
#[cfg(not(windows))]
fn client_memory(sys: &System, pid: u32) -> u64 {
    sys.process(Pid::from_u32(pid)).map_or(0, |p| p.memory())
}

impl Scanner {
    fn live(&self) -> bool {
        self.epoch.load(Ordering::SeqCst) == self.my
    }

    /// False: the clients could not be looked at, or the watcher stopped.
    fn scan(&mut self, app: &AppHandle) -> bool {
        let st = app.state::<crate::AppState>();
        let w = &st.watcher;
        // Fast idle path on Windows: when nothing is tracked and startup snapshot is done,
        // one look at the process list skips the settings, vault snapshot cloning, and
        // EnumWindows completely when 0 Roblox processes exist.
        #[cfg(windows)]
        if self.tracks.is_empty() && w.existing.get().is_some() {
            match crate::platform::windows::process_ids(PROCESS_NAME) {
                None => {
                    log::warn!("watcher: process snapshot incomplete; skipping scan");
                    return false;
                }
                Some(pids) if pids.is_empty() => {
                    self.cmd_cache.clear();
                    let mut sh = super::lock(&w.shared);
                    if self.live() {
                        sh.clients.clear();
                    }
                    return true;
                }
                Some(_) => {}
            }
        }
        let (cfg, names_hidden) = {
            let s = st
                .settings
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (Cfg::from_settings(&s), crate::settings::names_hidden(&s))
        };
        let lookup = VaultLookup(app.clone());
        // Pass 1: who runs.
        let Some((pids, web)) = clients(&mut self.sys) else {
            log::warn!("watcher: process snapshot incomplete; skipping scan");
            return false;
        };
        self.pids = pids.iter().map(|p| p.0).collect();
        // Fast idle path on all OSes when no Roblox processes exist and nothing is tracked.
        if pids.is_empty() && self.tracks.is_empty() {
            self.cmd_cache.clear();
            if w.existing.get().is_none() {
                let _ = w.existing.set(HashSet::new());
            }
            let mut sh = super::lock(&w.shared);
            if self.live() {
                sh.clients.clear();
            }
            return true;
        }
        // Single vault snapshot per scan (only when Roblox processes or active tracks exist).
        let snap = |p: &crate::vault::model::VaultPayload| -> HashMap<String, Acc> {
            p.accounts
                .iter()
                .map(|a| {
                    let acc = Acc {
                        id: a.id.clone(),
                        name: a.username.clone(),
                        friend_paused: a.friend_paused,
                        user: a.user_id,
                    };
                    (a.tracker_id.clone(), acc)
                })
                .collect()
        };
        let vault_snap = super::lock(&st.vault).as_ref().map(|v| snap(v.payload()));
        let unlocked = vault_snap.is_some();
        // Locked: only the accounts the lock kept (`kept`).
        let saved = vault_snap.or_else(|| super::kept::accounts(&st, snap));
        // Pass 2: memory only for Roblox clients.
        #[cfg(not(windows))]
        if !pids.is_empty() {
            let pids: Vec<Pid> = pids.iter().map(|p| Pid::from_u32(p.0)).collect();
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&pids),
                true,
                ProcessRefreshKind::nothing().with_memory(),
            );
        }
        let t_now = now();
        // (pid, start secs, private MB, CmdInfo)
        let live: Vec<_> = pids
            .iter()
            .map(|&(pid, started)| {
                let info = cmd_info(&mut self.cmd_cache, (pid, started), || cmdline(pid));
                // Windows: private bytes; the working set shrinks when idle.
                // Linux and macOS: resident is the real use (virtual size is many GB).
                let mb = client_memory(&self.sys, pid) / (1024 * 1024);
                (pid, started, mb, info)
            })
            .collect();
        let keys: HashSet<(u32, i64)> = live.iter().map(|c| (c.0, c.1)).collect();
        self.cmd_cache.retain(|k, _| keys.contains(k));
        // If startup snapshot failed, fall back to the first valid scan's clients.
        if st.watcher.existing.get().is_none() {
            let _ = st.watcher.existing.set(keys.clone());
        }
        // Prune exited clients BEFORE log picking so their logs leave `claimed` immediately.
        self.tracks.retain(|k, t| {
            let alive = keys.contains(k);
            if !alive {
                emit_rect(app, &cfg, t);
                if let Some(a) = t
                    .launched
                    .as_ref()
                    .filter(|_| t.log.as_deref().is_some_and(closed_normally))
                {
                    w.closing(&a.id);
                    super::alert::closed(&a.id);
                }
                super::lock(&w.shared)
                    .fires
                    .remove(&format!("pid:{}:{}", k.0, k.1));
            }
            alive
        });
        let mut main_win: HashMap<u32, Win> = HashMap::new();
        if !keys.is_empty() {
            for (pid, w) in windows_of(&keys.iter().map(|k| k.0).collect()) {
                let visible_titled = !w.title.is_empty();
                if visible_titled
                    && main_win
                        .get(&pid)
                        .is_none_or(|b| (w.is_game, w.area()) > (b.is_game, b.area()))
                {
                    main_win.insert(pid, w);
                }
            }
        }
        let existing = st.watcher.existing.get();
        for (pid, started, _, info) in &live {
            if !info.game {
                continue;
            }
            let pre = existing.is_some_and(|s| s.contains(&(*pid, *started)));
            self.tracks
                .entry((*pid, *started))
                .or_insert_with(|| Track {
                    pre,
                    idle_since: *started,
                    ..Default::default()
                });
        }
        // Logs: look at the directory only if some client has no confirmed log yet, and only
        // while its own log can still appear (`pick_log` takes none created later), or once
        // for a client first seen later (watcher started late, RMI restarted).
        let unsettled = |k: &(u32, i64), t: &Track| {
            (t.log.is_none() && !t.looked)
                || ((t.log.is_none() || t.srv == Srv::Unknown || !t.log_settled)
                    && (t_now - k.1) * 1000 <= super::LOG_AFTER_MS)
        };
        if self.tracks.iter().any(|(k, t)| unsettled(k, t)) {
            let files = logs_created();
            // The tray/desktop app writes a player log too: never hand it to a game client.
            // ponytail: nearest-log guess for non-game pids, same heuristic as for clients.
            let tray: HashSet<PathBuf> = live
                .iter()
                .filter(|c| !c.3.game)
                .filter_map(|c| pick_log(&files, c.3.start_ms, &HashSet::new()))
                .map(PathBuf::from)
                .collect();
            // Linux without pasta: every client runs on the user's own Sober profile (as
            // `open_uri`), tracker or not.
            let isolated = if !cfg!(target_os = "linux") {
                true
            } else {
                *self
                    .isolated_linux
                    .get_or_insert_with(|| st.platform.capabilities().multi_instance)
            };
            let trackers: HashMap<(u32, i64), Option<&str>> = live
                .iter()
                .map(|c| ((c.0, c.1), c.3.tracker.as_deref().filter(|_| isolated)))
                .collect();
            // Oldest first, so a later client can't take an earlier one's log first.
            let mut order: Vec<_> = live.iter().map(|c| (c.3.start_ms, (c.0, c.1))).collect();
            order.sort_unstable();
            for &(start_ms, k) in &order {
                let mut claimed: HashSet<PathBuf> = self
                    .tracks
                    .iter()
                    .filter(|(o, _)| **o != k)
                    .filter_map(|(_, t)| t.log.clone())
                    .collect();
                claimed.extend(tray.iter().cloned());
                let Some(t) = self.tracks.get_mut(&k) else {
                    continue;
                };
                if unsettled(&k, t) {
                    // Linux: clients started seconds apart each write to their own profile;
                    // timing alone swapped their logs.
                    let own: Vec<(PathBuf, i64)> = files
                        .iter()
                        .filter(|(f, _)| own_log(f, trackers.get(&k).copied().flatten()))
                        .cloned()
                        .collect();
                    let pick = pick_log(&own, start_ms, &claimed);
                    if pick != t.log.as_deref() {
                        let settled = pick.is_some_and(|p| {
                            files
                                .iter()
                                .any(|(f, c)| f == p && log_settled(*c, start_ms))
                        });
                        t.repick(pick.map(PathBuf::from), settled, k.1);
                    }
                    t.looked = true;
                }
            }
        }
        // Every client's log first: one that joined as another account explains that account's
        // own kick, whichever comes first below.
        for (pid, started, _, info) in &live {
            let Some(t) = self.tracks.get_mut(&(*pid, *started)) else {
                continue;
            };
            t.fresh = None;
            let mut pos = t.log_pos;
            let new = t.open().and_then(|f| read_new(f, &mut pos));
            t.log_pos = pos;
            if let Some((text, cut)) = new {
                t.cut |= cut;
                if !text.is_empty() {
                    t.read(&text, &self.rules, t_now);
                    self.proven |= t.srv == Srv::Joined;
                }
            }
            // Fresh each scan while unlocked: a renamed or deleted account must not act on a
            // stale match.
            if let Some(map) = &saved {
                let launched = info.tracker.as_deref().and_then(|k| map.get(k));
                // Locked: a client the lock did not keep stays whose it was.
                if unlocked || launched.is_some() {
                    t.identify(launched, map);
                }
            }
            if let (true, Some((id, _))) = (t.wrong, &t.account) {
                super::lock(&w.shared).kicked.insert(id.clone(), t_now);
            }
            // Only Windows runs the page as a process of the client; the log says it elsewhere.
            let page = web.get(pid).copied().max(t.asked);
            t.at_check = t.checking(info.home, page);
        }
        let (epoch, my) = (self.epoch.clone(), self.my);
        let is_live = || epoch.load(Ordering::SeqCst) == my;
        let mut infos = vec![];
        let mut fired = vec![];
        for (pid, started, mem_mb, info) in &live {
            let (tracker, game, home) = (&info.tracker, info.game, info.home);
            if !game {
                infos.push(ClientInfo {
                    pid: *pid,
                    account_id: None,
                    username: None,
                    memory_mb: *mem_mb,
                    title: main_win.get(pid).map(|w| w.title.clone()),
                    started_at: *started,
                    game_client: false,
                    last_server_event: None,
                    at_check: false,
                    lost: false,
                });
                continue;
            }
            let Some(t) = self.tracks.get_mut(&(*pid, *started)) else {
                continue;
            };
            // Locked vault: no names on screen, even cached ones.
            let shown = t.account.as_ref().filter(|_| unlocked);
            // Kicked by our own client that had joined as it: nobody else plays it.
            let ours = |a: &Acc| {
                let sh = super::lock(&w.shared);
                sh.kicked.get(&a.id).is_some_and(|k| t_now - k < 120)
            };
            if t.reason.is_some_and(joined_elsewhere) && t.launched.as_ref().is_some_and(ours) {
                t.reason = Some(REASON_DROPPED);
                t.fresh = t.fresh.and(t.reason);
                t.code = t.reason;
            }
            let reason = t.fresh;
            let main = main_win.get(pid);
            if cfg.save_window_rects && main.is_some_and(|w| w.is_game) {
                t.rect = main.and_then(|w| w.rect).or(t.rect);
            }
            let title = main.map(|w| w.title.clone());
            // Re-apply the launch title (as settings::window_title) whenever Roblox reset it
            // or privacy mode flipped since.
            let launched = t.launched.as_ref().filter(|_| unlocked);
            if let (Some(l), Some(cur)) = (launched, title.as_deref()) {
                let want = match shown {
                    Some((_, name)) if !names_hidden => name.as_str(),
                    _ => "Roblox",
                };
                if needs_retitle(cur, &l.name, want) && retitle(*pid, &l.name, want) {
                    if !names_hidden && lookup.unlocked() {
                        log::info!("watcher: window of {want} retitled");
                    } else {
                        log::info!("watcher: window of pid {pid} retitled");
                    }
                }
            }
            // Launch and Grid Arrange title the window with the username ("Roblox" in privacy
            // mode): not a wrong title.
            let rule_title = title.clone().map(|x| {
                let ours = |n: &String| n == x.trim() || (names_hidden && x.trim() == "Roblox");
                let names = [
                    t.account.as_ref().map(|a| &a.1),
                    t.launched.as_ref().map(|a| &a.name),
                ];
                if names.into_iter().flatten().any(ours) {
                    cfg.expected_title.clone()
                } else {
                    x
                }
            });
            t.game_title_seen |= rule_title
                .as_deref()
                .is_some_and(|x| is_game_title(x, &cfg));
            infos.push(ClientInfo {
                pid: *pid,
                account_id: shown.map(|a| a.0.clone()),
                username: shown.map(|a| a.1.clone()),
                memory_mb: *mem_mb,
                title: title.clone(),
                started_at: *started,
                game_client: true,
                last_server_event: t.last_event,
                at_check: t.at_check,
                lost: t.lost,
            });
            if cfg.reconnect
                && !unlocked
                && t.launched.is_none()
                && reason.is_some_and(|r| r != REASON_LEFT)
            {
                log::info!("watcher: vault locked; not reconnecting pid {pid}");
            }
            let backoff = t
                .close_failed
                .is_some_and(|f| t_now - f < RETRY_FAILED_CLOSE_SECS);
            // Handed over: another computer runs it now, so no rejoin here either.
            let paused = t
                .launched
                .as_ref()
                .is_some_and(|a| a.friend_paused || st.automation.handed_over(&a.id));
            if paused {
                // Drop it: a later unpause or take-back must not fire a stale rejoin.
                t.reason = None;
                if let Some(a) = t.launched.as_ref().filter(|_| t.lost) {
                    w.closing(&a.id);
                }
            }
            // Kicked because the account joined elsewhere (another device, a hand-over):
            // auto-relaunch must not start it here again and kick that session in turn.
            if let (Some(r), Some(a), false) = (reason, t.launched.as_ref(), t.wrong) {
                if joined_elsewhere(r) {
                    st.automation
                        .relaunch
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .quiet(&a.name);
                }
            }
            // It plays as another account than it was launched for: close it and join as the
            // right one, whatever `watcher.reconnect` says.
            let wrong = t.wrong && !(cfg.ignore_existing && t.pre);
            let why = match t.reason {
                _ if wrong => Some((Cause::Wrong, REASON_WRONG_ACCOUNT)),
                Some(REASON_IDLE) if cfg.idle_rejoin => Some((Cause::Idle, REASON_IDLE)),
                r => r.filter(|_| cfg.reconnect).map(|r| (Cause::Dropped, r)),
            };
            // Home-screen clients are never closed and relaunched as dropped either, nor is one
            // while the person answers its bot check.
            if let (true, Some((cause, r)), Some(Acc { id, name, .. }), Some(tr), false) = (
                !home && !paused && !t.at_check,
                why,
                t.launched.clone(),
                tracker,
                backoff,
            ) {
                if !wrong {
                    t.reason = None;
                }
                let known = super::kept::known(&st, &id);
                let d = {
                    let mut sh = super::lock(&w.shared);
                    let hist = sh.history(cause).entry(id.clone()).or_default();
                    match cause {
                        Cause::Idle => rejoin_idle(known, hist, t_now),
                        _ => rejoin(r, known, hist, t_now),
                    }
                };
                let tell = |rejoining: bool| {
                    if lookup.unlocked() {
                        let _ = app.emit(
                            "watcher://wrong-account",
                            serde_json::json!({ "username": name, "rejoining": rejoining }),
                        );
                    }
                };
                let dest = || {
                    super::last_private(&st, &id).is_some()
                        || super::saved_target(&st, &id).is_some_and(|tg| {
                            super::has_destination(
                                t.last_join.clone(),
                                t.plain_join(),
                                t.start_place,
                                tg,
                            )
                        })
                };
                match d {
                    Rejoin::Ignore => {}
                    // Locked: keep the reason so it reconnects once unlocked (field doc).
                    // Rate limit: keep it too (rechecked each scan, uncounted), so the client
                    // reconnects once the hour frees up; see `keep_skipped`.
                    Rejoin::Skip(why) => {
                        if !wrong && keep_skipped(r, known) {
                            t.reason = Some(r);
                        }
                        // Locked: the cached name stays out of the log.
                        let who = if lookup.unlocked() {
                            name.clone()
                        } else {
                            format!("pid {pid}")
                        };
                        if reason.is_some() || (wrong && !t.told) {
                            log::info!("watcher: not reconnecting {who}: {why}");
                        } else {
                            log::debug!("watcher: not reconnecting {who} yet: {why}");
                        }
                        if wrong && lookup.unlocked() && !t.told {
                            tell(false);
                            t.told = true;
                        }
                    }
                    Rejoin::Go { .. } if !dest() => {
                        if !(wrong && t.told) {
                            let who = super::log_who(&st, &id, &name);
                            log::info!("watcher: not reconnecting {who}: no destination known");
                        }
                        if wrong && !t.told {
                            tell(false);
                            t.told = true;
                        }
                    }
                    Rejoin::Go {
                        delay_s,
                        same_server,
                    } => {
                        if !is_live() {
                            return false;
                        }
                        let who = super::log_who(&st, &id, &name);
                        if wrong {
                            log::warn!("watcher: the client of {who} joined as another account; rejoining as {who}");
                        } else {
                            log::info!("watcher: {who} disconnected (reason {r}); reconnecting");
                        }
                        // Before the close: auto-relaunch must not read this exit as a crash
                        // and launch a second client.
                        st.automation
                            .relaunch
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .quiet(&name);
                        let elsewhere = joined_elsewhere(r);
                        // Right back in after an idle kick: not a drop.
                        if r == REASON_IDLE {
                            super::lock(&w.farm).idle(&id, crate::vault::mono_now());
                        }
                        let under_way = super::Rejoining::start(&id);
                        match kill_verified(*pid, *started) {
                            Ok(true) => {
                                if wrong {
                                    tell(true);
                                }
                                super::lock(&w.shared)
                                    .history(cause)
                                    .entry(id.clone())
                                    .or_default()
                                    .push(t_now);
                                tauri::async_runtime::spawn(super::rejoin(
                                    app.clone(),
                                    super::RejoinReq {
                                        id,
                                        name,
                                        tracker: tr.clone(),
                                        last_join: t.last_join.clone(),
                                        plain: t.plain_join(),
                                        start_place: t.start_place,
                                        same_server,
                                        delay_s,
                                        elsewhere,
                                        cause,
                                        epoch: self.epoch.clone(),
                                        my_epoch: self.my,
                                    },
                                    under_way,
                                ));
                                continue;
                            }
                            // Keep the reason: retried after the failed-close backoff.
                            Ok(false) => log::warn!("watcher: pid {pid} survived the close"),
                            Err(e) => log::warn!("watcher: close pid {pid} failed: {e}"),
                        }
                        if !wrong {
                            t.reason = Some(r);
                        }
                        t.close_failed = Some(t_now);
                        // Hand the account back to auto-relaunch unless quieted for joined_elsewhere.
                        if !elsewhere {
                            st.automation
                                .relaunch
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .unquiet(&name);
                        }
                    }
                }
            }
            if t.at_check {
                continue; // the person answers it: never closed under their hands
            }
            let snap = Snap {
                age_s: (t_now - started).max(0) as u64,
                memory_mb: *mem_mb,
                title: rule_title,
                joined: t.srv == Srv::Joined,
                // A home-screen client (empty Play bar) is never judged for No server: it
                // has none on purpose, before and after any game it joins from there.
                evidence: t.no_server_evidence(home),
                left: matches!(t.srv, Srv::Left | Srv::Disconnected),
                proven: self.proven,
                idle_s: (t_now - t.idle_since).max(0) as u64,
                preexisting: t.pre,
                game_title_seen: t.game_title_seen,
            };
            let Some(rule) = decide(&snap, &cfg) else {
                continue;
            };
            let who = t
                .account
                .as_ref()
                .filter(|_| lookup.unlocked())
                .map_or("unknown account", |a| &a.1);
            if !is_live() {
                return false;
            }
            if t.close_failed
                .is_some_and(|f| t_now - f < RETRY_FAILED_CLOSE_SECS)
            {
                continue;
            }
            // Unmapped clients get their own key so they are throttled too.
            let key = t
                .account
                .as_ref()
                .map_or_else(|| format!("pid:{pid}:{started}"), |a| a.0.clone());
            if !cooldown_open(
                super::lock(&w.shared).fires.entry(key.clone()).or_default(),
                t_now,
            ) {
                log::warn!("watcher: {who} closed too often; skipping pid {pid}");
                continue;
            }
            log::info!("watcher: closing pid {pid} ({who}) by rule {}", rule.id());
            match close_verified(*pid, *started) {
                Ok(true) => {
                    t.lost = true;
                    t.code = Some(super::history::BY_RULE);
                    // Only a successful close counts toward the cooldown.
                    super::lock(&w.shared)
                        .fires
                        .entry(key)
                        .or_default()
                        .push(t_now);
                    fired.push((rule.id(), t_now));
                }
                Ok(false) => {
                    t.close_failed = Some(t_now);
                    log::warn!("watcher: pid {pid} survived the close");
                }
                Err(e) => {
                    t.close_failed = Some(t_now);
                    log::warn!("watcher: close pid {pid} failed: {e}");
                }
            }
        }
        let cut = |v: &[ClientInfo]| -> HashSet<u32> {
            v.iter().filter(|c| c.lost).map(|c| c.pid).collect()
        };
        let cut_moved;
        {
            let mut sh = super::lock(&w.shared);
            // Under the lock: `stop()` bumps the epoch, then clears clients under it.
            if !self.live() {
                return false;
            }
            cut_moved = cut(&sh.clients) != cut(&infos);
            sh.clients = infos;
            sh.last_fired.extend(fired.iter().copied());
        }
        let checks: HashSet<u32> = self
            .tracks
            .iter()
            .filter(|(_, t)| t.at_check)
            .map(|(k, _)| k.0)
            .collect();
        if !fired.is_empty() || cut_moved || checks != self.checks {
            crate::commands::state_changed(app, &["watcherStatus"]);
        }
        // New checks only: raise each once, and only while RMI is in front. The person
        // answers the press-and-hold themselves; nothing here presses anything.
        if cfg.bot_check_bring_to_front
            && bot_check_raise(foreground().map(|(_, pid)| pid), std::process::id())
        {
            let mut new_checks: Vec<u32> = checks.difference(&self.checks).copied().collect();
            new_checks.sort_unstable();
            for pid in new_checks {
                let Some((_, _, _, info)) = live.iter().find(|c| c.0 == pid) else {
                    continue;
                };
                let Some(tracker) = &info.tracker else {
                    continue;
                };
                if st.platform.show_client(pid, tracker) {
                    log::info!("watcher: brought pid {pid} to the front at its bot check");
                    // One only: after this RMI is no longer in front, and the CheckBar
                    // still lists the rest. This event is spent either way, so a failure
                    // must be loud, not silent.
                    break;
                }
                log::warn!("watcher: could not bring pid {pid} to the front at its bot check");
            }
        }
        self.checks = checks;
        true
    }

    /// What a scan found, for everything that counts it: the farm summary, the account history,
    /// the local API's status, and which accounts a lock keeps.
    fn tally(&mut self, app: &AppHandle) {
        let st = app.state::<crate::AppState>();
        let w = &st.watcher;
        if !self.live() {
            return;
        }
        for t in self.tracks.values() {
            match (&t.launched, t.code) {
                (Some(a), Some(c)) => drop(self.codes.insert(a.id.clone(), c)),
                (Some(a), None) if !t.wrong => drop(self.codes.remove(&a.id)),
                _ => {}
            }
        }
        let why = |id: &str| Why::of(self.codes.get(id).copied());
        let playing = self.accounts(|t| !t.lost && !t.wrong);
        let (news, events, down) = {
            let mut f = super::lock(&w.farm);
            let news = f.scan(crate::vault::mono_now(), &playing);
            (news, f.events(), f.down().clone())
        };
        if news {
            crate::commands::state_changed(app, &["farm"]);
        }
        super::history::after_scan(&st, &events, why);
        if events.iter().any(|(_, e)| !matches!(e, Event::Ran(_))) {
            crate::commands::state_changed(app, &["history"]);
        }

        let t_now = now();
        let clients = self.tracks.iter().filter_map(|(k, t)| {
            let id = t.launched.as_ref()?.id.clone();
            let home = self.cmd_cache.get(k).is_some_and(|c| c.home);
            let state = t.state(home, t_now - k.1);
            Some(Seen {
                why: (state == State::Dropped && !t.wrong).then(|| why(&id)),
                id,
                state,
                start: k.1 * 1000,
            })
        });
        let gone = down.keys().map(|id| Seen {
            why: Some(why(id)),
            id: id.clone(),
            state: State::Dropped,
            start: t_now * 1000,
        });
        {
            let mut sh = super::lock(&w.shared);
            if !self.live() {
                return;
            }
            sh.live.scan(clients.chain(gone), t_now * 1000);
            for t in self.tracks.values().filter(|t| !t.wrong) {
                if let (Some(a), Some(j)) = (&t.launched, &t.last_join) {
                    let j = Joined {
                        join: j.clone(),
                        plain: t.plain_join(),
                        start_place: t.start_place,
                    };
                    sh.live.joins.insert(a.id.clone(), j);
                }
            }
        }
        if w.seen_running(self.accounts(|_| true)) {
            crate::commands::state_changed(app, &["vault"]); // the unlock screen counts them
        }
    }

    /// Accounts with a client that `pick` takes.
    fn accounts(&self, pick: impl Fn(&Track) -> bool) -> HashSet<String> {
        let t = self.tracks.values().filter(|t| pick(t));
        t.filter_map(|t| Some(t.launched.as_ref()?.id.clone()))
            .collect()
    }

    /// The phone alert's look, after every scan: also when no client runs at all any more.
    fn alert(&self, app: &AppHandle) {
        let st = app.state::<crate::AppState>();
        if !self.live() {
            return;
        }
        let down = super::lock(&st.watcher.farm).down().clone();
        // One a friend stopped, another computer runs now, or that is no longer saved here.
        let away = |id: &str| {
            st.automation.handed_over(id)
                || super::lock(&st.vault).as_ref().is_some_and(|v| {
                    let a = v.payload().accounts.iter().find(|a| a.id == id);
                    a.is_none_or(|a| a.friend_paused)
                })
        };
        let seen = super::alert::Seen {
            playing: &self.accounts(|t| !t.lost && !t.wrong && t.srv == Srv::Joined),
            check: &self.accounts(|t| t.at_check),
            down: &down,
            away: &away,
        };
        super::alert::after_scan(app, crate::vault::mono_now(), &seen);
    }

    /// Something to act on since the last scan? Only new log text is read and nothing is taken
    /// in, so the scan that follows sees it all.
    fn peek(&mut self) -> bool {
        // Asks only the known clients: a list of every process twice a second took 3 % of a core.
        // ponytail: not on Linux, where a client that exits waits for the next scan.
        #[cfg(not(target_os = "linux"))]
        {
            #[cfg(target_os = "macos")]
            let gone = |p: &u32| !crate::platform::macos::is_player(*p);
            #[cfg(windows)]
            let gone = |p: &u32| crate::platform::windows::ended(*p);
            let ended: HashSet<u32> = self.pids.iter().copied().filter(gone).collect();
            // Once each: one that something still holds open stays in the list for a while.
            let news = !ended.is_subset(&self.ended);
            self.ended = ended;
            if news {
                return true;
            }
        }
        self.tracks.values_mut().any(Track::news)
    }

    /// On stop: live clients' last rects are handed over too.
    fn flush(&mut self, app: &AppHandle) {
        let st = app.state::<crate::AppState>();
        let cfg = Cfg::from_settings(
            &st.settings
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for t in self.tracks.values() {
            emit_rect(app, &cfg, t);
        }
        super::history::flush(&st);
    }
}

/// Blocking (vault save): call from the scan thread or `spawn_blocking`.
fn emit_rect(app: &AppHandle, cfg: &Cfg, t: &Track) {
    if let (true, Some(rect), Some(a)) = (cfg.save_window_rects, t.rect, &t.launched) {
        persist_rect(app, &a.id, rect);
    }
}

pub async fn run(app: AppHandle, epoch: Arc<AtomicU64>, my: u64, wake: Arc<tokio::sync::Notify>) {
    // File read: off the async workers.
    let root = app.state::<crate::AppState>().paths.root.clone();
    let Ok((rules, src)) =
        tauri::async_runtime::spawn_blocking(move || LogRules::load(&root)).await
    else {
        log::error!("watcher: rules load failed; stopping");
        app.state::<crate::AppState>().watcher.ended(my);
        return;
    };
    log::info!("watcher: started ({src} rules)");
    let mut sc = Scanner {
        sys: System::new(),
        pids: HashSet::new(),
        #[cfg(not(target_os = "linux"))]
        ended: HashSet::new(),
        checks: HashSet::new(),
        tracks: HashMap::new(),
        cmd_cache: HashMap::new(),
        isolated_linux: None,
        rules,
        proven: false,
        codes: HashMap::new(),
        epoch: epoch.clone(),
        my,
    };
    while sc.live() {
        let a = app.clone();
        let Ok(back) = tauri::async_runtime::spawn_blocking(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if sc.scan(&a) {
                    sc.tally(&a);
                }
                sc.alert(&a);
            }));
            // Debug builds only: release builds abort on panic (Cargo.toml `panic = "abort"`).
            if r.is_err() {
                // A track may be half-updated: start every client over next scan.
                sc.tracks.clear();
                log::error!("watcher: scan panicked; continuing");
            }
            sc
        })
        .await
        else {
            log::error!("watcher: scan task failed; stopping");
            app.state::<crate::AppState>().watcher.ended(my);
            return;
        };
        sc = back;
        let secs = app
            .state::<crate::AppState>()
            .settings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pointer("/watcher/scanSec")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(6);
        // Woken early by a settings save or stop, or by what a client does (`peek`).
        let until = tokio::time::Instant::now() + std::time::Duration::from_secs(secs);
        loop {
            let next = if sc.tracks.is_empty() {
                until
            } else {
                until.min(tokio::time::Instant::now() + PEEK)
            };
            if tokio::time::timeout_at(next, wake.notified()).await.is_ok() || next == until {
                break;
            }
            let Ok((news, back)) = tauri::async_runtime::spawn_blocking(move || {
                let news = sc.peek();
                (news, sc)
            })
            .await
            else {
                log::error!("watcher: look between scans failed; stopping");
                app.state::<crate::AppState>().watcher.ended(my);
                return;
            };
            sc = back;
            if news {
                break;
            }
        }
    }
    let a = app.clone();
    if let Err(e) = tauri::async_runtime::spawn_blocking(move || sc.flush(&a)).await {
        log::warn!("watcher: final flush failed: {e}");
    }
    log::info!("watcher: stopped");
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    fn read_new(p: &std::path::Path, pos: &mut u64) -> Option<(String, bool)> {
        super::read_new(&std::fs::File::open(p).ok()?, pos)
    }

    /// One failed read must not make a client "no game" for good; a good one is read once.
    #[test]
    fn cmd_info_reads_again_after_a_failed_read() {
        let mut cache = std::collections::HashMap::new();
        let k = (u32::MAX, 5);
        assert!(!super::cmd_info(&mut cache, k, || None).game);
        let cmd = "x.exe roblox-player:1+launchmode:play+browsertrackerid:42";
        let i = super::cmd_info(&mut cache, k, || Some(cmd.to_owned().into()));
        assert!(i.game && i.tracker.as_deref() == Some("42"));
        assert!(super::cmd_info(&mut cache, k, || panic!("read twice")).game);
    }

    #[test]
    fn read_new_only_new_complete_lines() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("l.log");
        std::fs::write(&p, "a\nb\npart").unwrap();
        let mut pos = 0;
        let f = std::fs::File::open(&p).unwrap(); // open all along, as `Track` has it
        let read = |pos: &mut u64| super::read_new(&f, pos).unwrap().0;
        assert_eq!(read(&mut pos), "a\nb\n");
        assert_eq!(read(&mut pos), "");
        std::fs::OpenOptions::new()
            .append(true)
            .open(&p)
            .unwrap()
            .write_all(b"ial\nc\n")
            .unwrap();
        assert_eq!(read(&mut pos), "partial\nc\n");
        std::fs::write(&p, "z\n").unwrap(); // rotated/truncated
        assert_eq!(read(&mut pos), "z\n");
        assert!(!read_new(&p, &mut 0).unwrap().1, "small log: read whole");
    }

    #[test]
    fn read_new_skips_a_line_longer_than_the_cap() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("long.log");
        std::fs::write(&p, "a\n").unwrap();
        let mut pos = 0;
        read_new(&p, &mut pos).unwrap();
        let body = "a\n".to_string() + &"x".repeat(5 << 20);
        std::fs::write(&p, &body).unwrap();
        assert_eq!(read_new(&p, &mut pos).unwrap().0, "");
        assert_eq!(pos, 2 + (4 << 20), "moved past it, not re-read every scan");
    }

    #[test]
    fn read_new_first_read_of_big_log_takes_last_mib() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("big.log");
        let line = format!("{}\n", "x".repeat(999));
        let body = line.repeat(1100) + "last\n";
        std::fs::write(&p, &body).unwrap();
        let mut pos = 0;
        let (got, cut) = read_new(&p, &mut pos).unwrap();
        assert!(cut, "the start was skipped");
        assert!(!got.is_empty() && got.len() <= 1 << 20);
        assert!(got.ends_with("last\n"));
        assert_eq!(pos, body.len() as u64);
        assert_eq!(read_new(&p, &mut pos).unwrap(), (String::new(), false));
    }

    #[test]
    fn a_cut_log_still_unknown_is_no_evidence_of_no_server() {
        use crate::watcher::logparse::Srv;
        let mut t = track(None, None, false);
        (t.srv, t.cut) = (Srv::Unknown, false);
        assert!(t.no_server_evidence(false), "whole log, no join: evidence");
        t.cut = true;
        assert!(
            !t.no_server_evidence(false),
            "join may be in the part not read"
        );
        t.srv = Srv::Left;
        assert!(t.no_server_evidence(false), "a leave seen since: evidence");
        assert!(!t.no_server_evidence(true), "home-screen launch");
    }

    #[test]
    fn only_a_client_that_left_by_itself_logs_its_shutdown() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.log");
        std::fs::write(&p, "x\n1,2,3,6 [FLog::SingleSurfaceApp] shutDown:\nbye\n").unwrap();
        assert!(super::closed_normally(&p));
        std::fs::write(&p, "x\n1,2,3,6 [FLog::Network] Lost connection\n").unwrap();
        assert!(!super::closed_normally(&p), "crashed or killed");
        assert!(!super::closed_normally(&d.path().join("nope.log")));
    }

    /// The client's log can show up, or go, at any time, also while RMI has it open.
    #[test]
    fn a_log_that_is_missing_or_deleted_is_no_news() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.log");
        let mut t = super::Track {
            log: Some(p.clone()),
            ..Default::default()
        };
        assert!(!t.news() && t.file.is_none(), "tried again next time");
        std::fs::write(&p, "x\n").unwrap();
        assert!(!t.news() && t.file.is_some());
        std::fs::remove_file(&p).unwrap();
        assert!(!p.exists(), "RMI's hold does not keep it");
        assert!(!t.news());
        t.repick(None, false, 0);
        assert!(t.open().is_none(), "the old log is let go");
    }

    #[test]
    fn retitle_only_roblox_or_username_titles() {
        use super::needs_retitle;
        assert!(needs_retitle("Roblox", "bob", "bob"), "reset to home app");
        assert!(needs_retitle("bob", "bob", "Roblox"), "privacy turned on");
        assert!(!needs_retitle(" bob ", "bob", "bob"), "already right");
        assert!(
            !needs_retitle("Roblox", "bob", "Roblox"),
            "privacy: already right"
        );
        assert!(
            !needs_retitle("Bloxstrap", "bob", "bob"),
            "someone else's title"
        );
    }

    #[test]
    fn retitle_candidates_skip_correct_titles() {
        use super::retitle_candidate;
        let acc = [("1".to_string(), "bob".to_string())];
        assert!(
            retitle_candidate("Roblox", false, &acc),
            "reset: look it up"
        );
        assert!(!retitle_candidate("bob", false, &acc), "already named");
        assert!(
            retitle_candidate(" bob ", true, &acc),
            "privacy on: hide the name"
        );
        assert!(
            !retitle_candidate("Roblox", true, &acc),
            "privacy: already right"
        );
        assert!(
            !retitle_candidate("Bloxstrap", true, &acc),
            "not ours to change"
        );
        assert!(!retitle_candidate("Bloxstrap", false, &acc));
    }

    #[test]
    fn window_area_zero_when_minimized_or_inverted() {
        let w = |rect| super::Win {
            rect,
            title: String::new(),
            is_game: true,
        };
        assert_eq!(w(Some([0, 0, 10, 20])).area(), 200);
        assert_eq!(w(None).area(), 0, "minimized");
        assert_eq!(w(Some([10, 0, 0, 20])).area(), 0, "inverted");
    }

    fn track(
        last_join: Option<(u64, String)>,
        start_place: Option<u64>,
        marked: bool,
    ) -> super::Track {
        use crate::watcher::logparse::Srv;
        super::Track {
            account: Some(("id".into(), "name".into())),
            srv: Srv::Joined,
            last_event: Some(9),
            log: Some(std::path::PathBuf::from("a.log")),
            log_settled: true,
            log_pos: 42,
            user: Some(7),
            evidence: true,
            rect: Some([1, 2, 3, 4]),
            game_title_seen: true,
            last_join,
            start_place,
            marked,
            reason: Some(277),
            lost: true,
            looked: true,
            ..Default::default()
        }
    }

    const JOIN: &str = "2026-12-23T02:19:16.015Z,5.0,6974,6 [FLog::Output] ! Joining game '00000000-0000-4000-8000-000000000000' place 1 at 10.0.0.1\n";
    fn plays(user: u64) -> String {
        format!("{JOIN}2026-12-23T02:19:16.015Z,5.0,6974,6 [FLog::GameJoinLoadTime] Report game_join_loadtime: placeid:1, userid:{user}, \n")
    }

    /// Two accounts share one web folder: after a bot check the client of `a` went on as `b`.
    #[test]
    fn a_client_that_joined_as_another_account_is_known_by_its_log() {
        let acc = |id: &str, user| super::Acc {
            id: id.into(),
            name: format!("name-{id}"),
            friend_paused: false,
            user,
        };
        let saved = std::collections::HashMap::from([
            ("1".to_owned(), acc("a", Some(11))),
            ("2".to_owned(), acc("b", Some(22))),
        ]);
        let rules = crate::watcher::logparse::LogRules::embedded();
        let mut t = super::Track::default();
        let mut joined = |text: String| {
            t.read(&text, &rules, 5);
            t.identify(saved.get("1"), &saved);
            let who = t.account.as_ref().map(|a| a.1.clone());
            (t.wrong, who, t.launched.as_ref().unwrap().id.clone())
        };
        let a = "a".to_owned();
        let right = (false, Some("name-a".into()), a.clone());
        assert_eq!(joined(JOIN.into()), right, "no id read yet");
        assert_eq!(joined(plays(11)), right);
        assert_eq!(joined(plays(22)), (true, Some("name-b".into()), a.clone()));
        assert!(joined("nothing new\n".into()).0, "still wrong");
        assert_eq!(joined(plays(33)), (true, None, a), "not saved here");
        assert_eq!(joined(plays(11)), right);
    }

    #[test]
    fn news_is_a_join_or_a_drop_and_the_scan_still_reads_it() {
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a_Player_1_last.log");
        std::fs::write(&p, "start\n").unwrap();
        let add = |s: &str| {
            let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
            f.write_all(s.as_bytes()).unwrap();
        };
        let mut t = super::Track {
            log: Some(p.clone()),
            ..Default::default()
        };
        assert!(!t.news());
        add("chatter\n");
        assert!(!t.news());
        add(JOIN);
        assert!(t.news());
        assert!(!t.news(), "said once");
        add("x [FLog::Network] Lost connection with reason : Lost connection to the game server\n");
        assert!(t.news());
        let (text, _) = read_new(&p, &mut t.log_pos).unwrap();
        assert!(text.starts_with("start") && text.contains("Lost connection"));
        assert!(!t.news(), "the scan took it");
    }

    /// What the status, the account history and AFK without clicks go by.
    #[test]
    fn a_clients_state_and_why_it_dropped_come_from_its_log() {
        use crate::watcher::live::State;
        let rules = crate::watcher::logparse::LogRules::embedded();
        let mut t = super::Track {
            log_settled: true,
            ..Default::default()
        };
        assert_eq!(t.state(false, 5), State::Starting);
        assert_eq!(t.state(false, 500), State::Playing, "its log says nothing");
        t.read("start\n", &rules, 1);
        assert_eq!(t.state(false, 500), State::Starting, "never got in");
        t.read(JOIN, &rules, 2);
        assert_eq!((t.state(false, 5), t.code), (State::Playing, None));
        let idle = "x [FLog::Network] Lost connection with reason : You were disconnected for being idle 20 minutes\n";
        t.read(idle, &rules, 3);
        assert_eq!(t.state(false, 500), State::Dropped);
        assert_eq!((t.code, t.reason), (Some(278), Some(278)));
        t.at_check = true;
        t.read(JOIN, &rules, 4);
        assert_eq!((t.state(false, 500), t.code), (State::Check, None));
    }

    #[test]
    fn a_web_page_is_a_bot_check_only_before_the_join() {
        use crate::watcher::logparse::Srv;
        let mut t = track(None, None, false);
        (t.srv, t.idle_since) = (Srv::Unknown, 100);
        assert!(t.checking(false, Some(103)));
        assert!(!t.checking(false, None), "still loading");
        assert!(!t.checking(true, Some(103)), "home screen");
        t.srv = Srv::Joined;
        assert!(!t.checking(false, Some(103)), "in the game");
        // dropped: the page of the check it passed at 103 must not hold up the rejoin
        (t.srv, t.idle_since) = (Srv::Disconnected, 900);
        assert!(!t.checking(false, Some(103)));
        assert!(
            t.checking(false, Some(905)),
            "it rejoins by itself: a new one"
        );
    }

    #[test]
    fn a_bot_check_raises_only_while_rmi_is_in_front() {
        assert!(super::bot_check_raise(Some(7), 7), "RMI in front");
        assert!(!super::bot_check_raise(Some(99), 7), "a game is in front");
        assert!(!super::bot_check_raise(None, 7), "no foreground window");
    }

    #[test]
    fn the_log_says_that_a_join_met_a_bot_check() {
        const ASKED: &str = "2026-12-24T01:57:08.330Z,1.3,6dd73000,12 [DFLog::HttpTraceError] HttpResponse(#18 0x1) status:403 url:{ \"https://gamejoin.roblox.com/v1/join-game\" } challengedByGcs\n";
        let rules = crate::watcher::logparse::LogRules::embedded();
        let mut t = super::Track {
            log_settled: true,
            ..Default::default()
        };
        t.read(ASKED, &rules, 5);
        assert!(t.checking(false, t.asked));
        t.read(JOIN, &rules, 9);
        assert!(!t.checking(false, t.asked), "answered");
        // one read of the whole log: it passed the check before it joined
        t.asked = None;
        t.read(&format!("{ASKED}{JOIN}"), &rules, 20);
        assert_eq!(t.asked, None);
    }

    #[test]
    fn logs_belong_to_their_profile() {
        use super::in_profile;
        use std::path::Path;
        let a = Path::new("/d/rmi-sober/111/.var/app/x/logs/a_Player_1_last.log");
        let own = Path::new("/home/u/.var/app/x/logs/b_Player_2_last.log");
        assert!(in_profile(a, Some("111")));
        assert!(!in_profile(a, Some("222"))); // another account's profile
        assert!(!in_profile(a, None));
        assert!(in_profile(own, None));
        assert!(!in_profile(own, Some("111")));
    }

    #[test]
    fn plain_join_is_start_place_and_unmarked() {
        let j = |p| Some((p, "job".to_string()));
        assert!(track(j(1), Some(1), false).plain_join());
        assert!(
            !track(j(2), Some(1), false).plain_join(),
            "joined elsewhere"
        );
        assert!(
            !track(j(1), Some(1), true).plain_join(),
            "private/teleport marker"
        );
        let mut cut = track(j(1), Some(1), false);
        cut.cut = true;
        assert!(!cut.plain_join(), "cut log may have skipped a marker");
    }

    #[test]
    fn repick_resets_log_state_keeps_client() {
        let mut t = track(Some((1, "job".into())), Some(1), true);
        t.repick(None, false, 500);
        assert!(t.log.is_none() && !t.log_settled);
        assert_eq!(
            (t.log_pos, t.evidence, t.cut, t.srv),
            (0, false, false, crate::watcher::logparse::Srv::Unknown)
        );
        assert_eq!(t.idle_since, 500);
        assert_eq!(t.last_event, None);
        assert!(t.last_join.is_none() && t.start_place.is_none());
        assert!(!t.marked && t.reason.is_none() && t.user.is_none());
        assert!(t.account.is_some() && t.game_title_seen);
    }
}
