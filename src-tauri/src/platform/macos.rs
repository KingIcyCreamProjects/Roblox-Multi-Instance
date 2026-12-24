//! macOS: clients start by running `Roblox.app/Contents/MacOS/RobloxPlayer -protocolString
//! <roblox-player URI>` directly. `open` hands the URI to the running copy, but a direct run
//! starts a new client each time, and the URI (with `browsertrackerid`) shows in the process
//! arguments, so clients map to accounts exactly as on Windows. Windows are handled through
//! the Accessibility API (`ax`), which needs RMI allowed under Privacy & Security.

use super::{Capabilities, Guard, Held, Platform, RobloxInstall};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use zeroize::Zeroizing;

pub const PLAYER: &str = "RobloxPlayer";

pub struct MacOs;

fn app_path() -> Option<PathBuf> {
    let home = dirs::home_dir().map(|h| h.join("Applications/Roblox.app"));
    [Some(PathBuf::from("/Applications/Roblox.app")), home]
        .into_iter()
        .flatten()
        .find(|p| p.join("Contents/MacOS").join(PLAYER).exists())
}

/// Arguments for one client: the player reads the URI from `-protocolString`.
fn launch_args(uri: &str) -> [&str; 2] {
    ["-protocolString", uri]
}

/// Starts one client. `home`: the folder it takes for the user's own (CoreFoundation's variable).
fn start(uri: &str, home: Option<&Path>) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let bin = app_path()
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "Roblox is not installed.")
        })?
        .join("Contents/MacOS")
        .join(PLAYER);
    let mut c = std::process::Command::new(bin);
    if let Some(h) = home {
        c.env("CFFIXED_USER_HOME", h);
    }
    c.args(launch_args(uri))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0) // outlives RMI, untouched by its signals
        .spawn()
        .map(|mut c| {
            // Reap on exit: a zombie still shows in sysinfo, so alive() would stay true.
            std::thread::spawn(move || {
                let _ = c.wait();
            });
        })
}

/// Makes `home` a home folder of its own for one client: its cookies and web pages stay in it,
/// the rest leads to the `real` one (logs, which the watcher reads, settings, pictures).
fn own_home(home: &Path, real: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(home.join("Library"))?;
    for part in ["Library/Logs", "Library/Roblox", "Pictures", "Movies"] {
        let at = home.join(part);
        match std::fs::read_link(&at) {
            Ok(to) if to == real.join(part) => continue,
            // the user folder has another name now (renamed, or moved over from another Mac)
            Ok(_) => std::fs::remove_file(&at)?,
            Err(_) => {}
        }
        std::fs::create_dir_all(real.join(part))?;
        std::os::unix::fs::symlink(real.join(part), at)?;
    }
    Ok(())
}

/// Start time (ms since 1970) of Roblox player `pid`; `None`: gone, or another program.
pub fn start_ms(pid: u32) -> Option<i64> {
    let i = info(pid as libc::pid_t)?;
    let name = i.pbi_name.iter().map(|c| *c as u8);
    name.take_while(|c| *c != 0)
        .eq(PLAYER.bytes())
        .then_some(i.pbi_start_tvsec as i64 * 1000 + i.pbi_start_tvusec as i64 / 1000)
}

/// What the kernel knows of a process, asked directly: to learn a name `sysinfo` reads the
/// arguments and environment of every process first, ten times the work.
fn info(pid: libc::pid_t) -> Option<libc::proc_bsdinfo> {
    // SAFETY: a plain struct of numbers, filled up to the size passed.
    unsafe {
        let mut i: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of_val(&i) as i32;
        let to = (&raw mut i).cast();
        (libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, to, size) == size).then_some(i)
    }
}

/// The Roblox players with their start time (ms), `None` when the process list could not be
/// read (it does not list RMI itself).
fn player_pids() -> Option<Vec<(u32, i64)>> {
    // SAFETY: without a buffer it only counts; then a buffer with its size in bytes.
    let all = unsafe {
        let n = libc::proc_listallpids(std::ptr::null_mut(), 0);
        let mut all = vec![0 as libc::pid_t; n.max(0) as usize + 64]; // some start meanwhile
        let size = std::mem::size_of_val(&all[..]) as i32;
        let n = libc::proc_listallpids(all.as_mut_ptr().cast(), size);
        all.truncate(n.max(0) as usize);
        all
    };
    if !all.contains(&(std::process::id() as libc::pid_t)) {
        return None;
    }
    let all = all.into_iter().map(|p| p as u32);
    Some(all.filter_map(|p| Some((p, start_ms(p)?))).collect())
}

/// Those players with their command line (arguments joined by spaces) and start time (s).
fn with_cmd(found: &[(u32, i64)]) -> Vec<(u32, Zeroizing<String>, i64)> {
    if found.is_empty() {
        return vec![];
    }
    let pids: Vec<Pid> = found.iter().map(|p| Pid::from_u32(p.0)).collect();
    let mut s = System::new();
    s.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
    );
    let one = |&(pid, ms): &(u32, i64)| {
        let args = s.process(Pid::from_u32(pid))?.cmd().iter();
        let cmd = args.map(|a| a.to_string_lossy()).collect::<Vec<_>>();
        Some((pid, Zeroizing::new(cmd.join(" ")), ms / 1000))
    };
    found.iter().filter_map(one).collect()
}

/// `with_cmd` of every player. Empty when the process list could not be read: callers that
/// act on "none run" use `snapshot`.
fn players() -> Vec<(u32, Zeroizing<String>, i64)> {
    snapshot().unwrap_or_default()
}

/// `players`, `None` when the process list could not be read.
fn snapshot() -> Option<Vec<(u32, Zeroizing<String>, i64)>> {
    player_pids().map(|p| with_cmd(&p))
}

/// A game is open, not just Roblox's home screen or its app by the clock. `None`: could not look.
pub fn in_game() -> Option<bool> {
    use crate::watcher::{is_game_client, is_home_launch};
    let found = snapshot()?;
    let mut cmds = found.iter().map(|(_, cmd, _)| cmd);
    Some(cmds.any(|c| is_game_client(c) && !is_home_launch(c)))
}

/// The running clients, each with its tracker id.
pub fn trackers() -> Vec<(u32, Option<String>)> {
    let t = |(pid, cmd, _): (_, Zeroizing<String>, _)| {
        (pid, crate::watcher::tracker_from_cmdline(&cmd))
    };
    players().into_iter().map(t).collect()
}

pub fn is_player(pid: u32) -> bool {
    start_ms(pid).is_some()
}

pub fn cmdline(pid: u32) -> Option<Zeroizing<String>> {
    with_cmd(&[(pid, start_ms(pid)?)]).pop().map(|p| p.1)
}

pub fn has_tracker(cmd: &str, t: &str) -> bool {
    crate::watcher::tracker_from_cmdline(cmd).as_deref() == Some(t)
}

/// A kernel that tells nothing counts as alive: never "closed" on a failed read.
fn alive(pid: u32, started: i64) -> bool {
    start_ms(pid).map_or_else(
        || info(std::process::id() as libc::pid_t).is_none(),
        |ms| ms / 1000 == started,
    )
}

/// Close `pid` if it is still the same Roblox player (`started` s, `tracker`): SIGTERM,
/// then SIGKILL after 1 s (Roblox ignores SIGTERM while in a game). `Ok(true)` = gone.
pub fn close_verified(
    pid: u32,
    started: Option<i64>,
    tracker: Option<&str>,
) -> Result<bool, String> {
    let all = snapshot().ok_or("Could not read the process list.")?;
    let Some((_, cmd, st)) = all.into_iter().find(|p| p.0 == pid) else {
        return Ok(true);
    };
    if started.is_some_and(|s| (s - st).abs() > 2) || tracker.is_some_and(|t| !has_tracker(&cmd, t))
    {
        return Err("That process is no longer this Roblox client.".into());
    }
    let pid_t = pid as libc::pid_t;
    for (i, sig) in [libc::SIGTERM, libc::SIGKILL].into_iter().enumerate() {
        if i > 0 {
            // Re-verify before SIGKILL so a reused PID or unreadable snapshot is never killed.
            let Some(cur) = snapshot() else {
                return Ok(false);
            };
            let same = cur
                .iter()
                .any(|p| p.0 == pid && p.2 == st && tracker.is_none_or(|t| has_tracker(&p.1, t)));
            if !same {
                return Ok(true);
            }
        }
        // SAFETY: plain signal to a pid just re-checked to be this client.
        unsafe { libc::kill(pid_t, sig) };
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end {
            if !alive(pid, st) {
                return Ok(true);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(!alive(pid, st))
}

fn tracked(t: &str) -> Vec<u32> {
    tracked_known(t).unwrap_or_default()
}

/// `tracked`, `None` when the process list could not be read.
fn tracked_known(t: &str) -> Option<Vec<u32>> {
    let all = snapshot()?.into_iter();
    Some(all.filter(|p| has_tracker(&p.1, t)).map(|p| p.0).collect())
}

struct NoLock;
impl Held for NoLock {}

impl Platform for MacOs {
    fn capabilities(&self) -> Capabilities {
        let launch = app_path().is_some();
        Capabilities {
            os: "macos",
            launch,
            launch_reason: (!launch).then(|| "Install Roblox from roblox.com first.".into()),
            multi_instance: true,
            cookie_lock: false,
            window_rect: true,
            watcher: true,
            client_helpers: true,
            ..Default::default()
        }
    }

    fn roblox_install(&self) -> Option<RobloxInstall> {
        Some(RobloxInstall {
            // ClientSettings live next to the player binary on macOS.
            version_dir: Some(app_path()?.join("Contents/MacOS")),
            bootstrapper: None,
        })
    }

    fn open_uri(&self, uri: &str) -> std::io::Result<()> {
        start(uri, None)
    }

    /// Clients with one home share its cookies: the bot check came up signed in as the account
    /// that started last, whichever client it was in.
    fn open_client(&self, uri: &str, web: &Path) -> std::io::Result<()> {
        let real = dirs::home_dir().ok_or(std::io::ErrorKind::NotFound)?;
        match own_home(web, &real) {
            Ok(()) => start(uri, Some(web)),
            Err(e) => {
                log::warn!("this client shares the sign-in of the others: {e}");
                start(uri, None)
            }
        }
    }

    fn show_client(&self, pid: u32, tracker_id: &str) -> bool {
        tracked(tracker_id).contains(&pid) && crate::wall::front(pid).is_ok()
    }

    fn roblox_running(&self) -> Option<bool> {
        player_pids().map(|p| !p.is_empty())
    }

    /// macOS has no singleton lock to hold: each direct run is its own client.
    fn hold_multi(&self) -> std::io::Result<Guard> {
        Ok(Box::new(NoLock))
    }

    fn close_tracked(&self, tracker_id: &str) -> std::io::Result<usize> {
        // Unknown is not "nothing to close": a caller must not report the client closed.
        let n = tracked_known(tracker_id)
            .ok_or_else(|| std::io::Error::other(super::UNREADABLE))?
            .into_iter()
            .filter(|&p| close_verified(p, None, Some(tracker_id)).unwrap_or(false))
            .count();
        Ok(n)
    }

    fn close_pid(&self, pid: u32, tracker_id: &str) -> std::io::Result<bool> {
        close_verified(pid, None, Some(tracker_id)).map_err(std::io::Error::other)
    }

    fn setup_window(
        &self,
        tracker_id: &str,
        _name: &str, // macOS can't retitle another app's window
        rect: Option<(i32, i32, i32, i32)>,
        skip: &[u32],
        minimize: bool,
    ) -> std::io::Result<()> {
        if !ax::trusted(false) {
            return Err(std::io::Error::other(ax::NOT_TRUSTED));
        }
        // A newer poll for the same tracker (quick relaunch) supersedes this one.
        static POLLS: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(Default::default);
        let poll = |bump: bool| {
            let mut g = POLLS.lock().unwrap_or_else(PoisonError::into_inner);
            let n = g.entry(tracker_id.to_owned()).or_default();
            *n += u64::from(bump);
            *n
        };
        let me = poll(true);
        // A saved place on a display that is gone would leave one pixel of the window to grab.
        let rect = rect.filter(|&(x, y, w, h)| ax::on_a_display([x, y, w, h]));
        let end = Instant::now() + Duration::from_secs(45);
        while Instant::now() < end {
            if poll(false) != me {
                return Err(std::io::Error::other("superseded by a newer launch"));
            }
            for pid in tracked(tracker_id)
                .into_iter()
                .filter(|p| !skip.contains(p))
            {
                if let Some(w) = ax::windows(pid).into_iter().next() {
                    if let Some((x, y, w2, h)) = rect {
                        if !ax::set_frame(&w, [x, y, w2, h]) {
                            return Err(std::io::Error::other("Could not move the Roblox window."));
                        }
                    }
                    if minimize && !ax::set_minimized(&w, true) {
                        return Err(std::io::Error::other(
                            "Could not minimize the Roblox window.",
                        ));
                    }
                    return Ok(());
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "The Roblox window did not appear.",
        ))
    }

    fn tracked_pids(&self, tracker_id: &str) -> Option<Vec<u32>> {
        tracked_known(tracker_id)
    }

    fn tracked_clients(&self, trackers: &[String]) -> Option<Vec<(u32, String)>> {
        let all = snapshot()?.into_iter().filter_map(|(pid, cmd, _)| {
            let t = crate::watcher::tracker_from_cmdline(&cmd)?;
            trackers.contains(&t).then_some((pid, t))
        });
        Some(all.collect())
    }

    fn minimize(&self, clients: &[(u32, String)]) -> usize {
        if clients.is_empty() {
            return 0;
        }
        let live: HashSet<(u32, String)> = players()
            .into_iter()
            .filter_map(|(pid, cmd, _)| Some((pid, crate::watcher::tracker_from_cmdline(&cmd)?)))
            .collect();
        clients
            .iter()
            .filter(|(pid, t)| live.contains(&(*pid, t.clone())))
            .flat_map(|(pid, _)| ax::windows(*pid))
            .filter(|w| ax::set_minimized(w, true))
            .count()
    }

    fn idle_ms(&self) -> Option<u64> {
        // SAFETY: plain query; 0 = combined session state, !0 = any input event type.
        let s = unsafe { keys::CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
        (s >= 0.0).then_some((s * 1000.0) as u64)
    }

    fn nudge(&self, skip: &[u32]) -> (Vec<u32>, bool) {
        if !ax::trusted(false) {
            return (vec![], false);
        }
        let prev = ax::frontmost_pid();
        // A minimized client gets no keys: it is open for its Space, and goes back after that.
        let opened = std::cell::RefCell::new(vec![]);
        let put_back = || {
            for w in opened.take() {
                ax::set_minimized(&w, true);
            }
        };
        let forward = |pid| {
            put_back(); // the one before
            let away = ax::windows(pid).into_iter().filter(ax::minimized);
            opened.replace(away.filter(|w| ax::set_minimized(w, false)).collect());
            let ok = ax::activate(pid);
            if ok {
                // let it come forward; out of the Dock takes longer
                let ms = if opened.borrow().is_empty() { 150 } else { 700 };
                std::thread::sleep(Duration::from_millis(ms));
            }
            ok
        };
        let press = |pid| {
            let ok = ax::frontmost_pid() == Some(pid);
            if ok {
                keys::space();
            }
            ok
        };
        let pids = players()
            .into_iter()
            .map(|(pid, _, _)| pid)
            .filter(|pid| !skip.contains(pid));
        let r = nudge_round(pids, || self.idle_ms(), Instant::now, forward, press);
        put_back();
        if let Some(p) = prev {
            ax::activate(p);
        }
        r
    }
}

/// Bring each client `forward` and `press` Space in it, until the user is back. Returns the ones
/// that got it, and whether the user ended the round before the last one.
fn nudge_round(
    pids: impl Iterator<Item = u32>,
    idle_ms: impl Fn() -> Option<u64>,
    now: impl Fn() -> Instant,
    forward: impl Fn(u32) -> bool,
    press: impl Fn(u32) -> bool,
) -> (Vec<u32>, bool) {
    let mut done = vec![];
    let mut ours: Option<Instant> = None;
    let back = |ours: Option<Instant>| {
        idle_ms().is_some_and(|ms| user_input(ms, ours.map(|t| now().duration_since(t))))
    };
    for pid in pids {
        if back(ours) {
            return (done, true);
        }
        if !forward(pid) {
            continue;
        }
        if back(ours) {
            return (done, true); // typing now: Space would land in the middle of it
        }
        if press(pid) {
            ours = Some(now());
            done.push(pid);
        }
    }
    (done, false)
}

/// The last input, `idle_ms` ago, was the user's. macOS counts RMI's own Space as input too:
/// `ours` is the time since that, and only something newer is the user (60 ms of slack for the
/// clock and the wait inside `keys::space`). Else the first client's Space ended the round and
/// the others were never nudged.
fn user_input(idle_ms: u64, ours: Option<Duration>) -> bool {
    idle_ms < 1000 && ours.is_none_or(|d| u128::from(idle_ms) + 60 < d.as_millis())
}

/// Synthetic Space for anti-AFK (needs the Accessibility permission).
mod keys {
    use std::ffi::c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        pub fn CGEventSourceSecondsSinceLastEventType(state: i32, ty: u32) -> f64;
        fn CGEventCreateKeyboardEvent(src: *const c_void, key: u16, down: bool) -> *mut c_void;
        fn CGEventPost(tap: u32, e: *mut c_void);
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(o: *const c_void);
    }

    const SPACE: u16 = 49; // kVK_Space

    pub fn space() {
        for down in [true, false] {
            // SAFETY: event created (+1), posted to the HID tap (0), released once.
            unsafe {
                let e = CGEventCreateKeyboardEvent(std::ptr::null(), SPACE, down);
                if !e.is_null() {
                    CGEventPost(0, e);
                    CFRelease(e);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(90));
        }
    }
}

/// Roblox game windows in slot order (see `grid::slots`), ranked by `order`; accounts ranked
/// `keep` or later are skipped. Same contract as the Windows version.
pub fn ordered_windows(order: &[(String, String)], keep: usize) -> Vec<(usize, u32, ax::Win)> {
    let wins = players()
        .into_iter()
        .flat_map(|(pid, cmd, _)| {
            let rank = crate::watcher::tracker_from_cmdline(&cmd)
                .and_then(|tr| order.iter().position(|(t, _)| t.as_str() == tr))
                .unwrap_or(usize::MAX);
            ax::windows(pid).into_iter().map(move |w| (rank, pid, w))
        })
        .filter(|w| w.0 < keep || w.0 == usize::MAX)
        .collect();
    crate::grid::slots(wins)
}

/// Tiles the Roblox windows on `work` (points, top-left origin) per `layout`; see the
/// Windows version. Returns windows handled.
pub fn arrange_grid(
    order: &[(String, String)],
    keep: usize,
    work: crate::accounts::Rect,
    layout: &crate::grid::Layout,
    main: Option<usize>,
) -> Result<usize, String> {
    if !ax::trusted(true) {
        return Err(ax::NOT_TRUSTED.into());
    }
    let wins = ordered_windows(order, keep);
    let main = main
        .and_then(|m| wins.iter().position(|w| w.0 == m))
        .unwrap_or(0);
    let plan = crate::grid::plan(wins.len(), work, layout, main);
    let mut failed = 0;
    for ((_, _, w), t) in wins.iter().zip(&plan) {
        if t.minimize {
            failed += usize::from(!ax::set_minimized(w, true));
            continue;
        }
        let (c, (cw, ch)) = (t.cell, t.size());
        // Roblox may refuse to go below its minimum size: place it by the size it took.
        let ok = (!ax::minimized(w) || ax::set_minimized(w, false))
            && ax::set_frame(w, [c.x, c.y, cw, ch])
            && ax::frame(w).is_some_and(|f| {
                let (x, y) = t.pos(work, (f[2], f[3]));
                ax::set_frame(w, [x, y, f[2], f[3]])
            });
        failed += usize::from(!ok);
    }
    // Raise back to front so the plan's z order holds.
    let mut z: Vec<usize> = (0..wins.len()).filter(|&i| !plan[i].minimize).collect();
    z.sort_by_key(|&i| plan[i].z);
    for i in z {
        ax::raise(&wins[i].2);
    }
    if failed > 0 {
        return Err(format!(
            "Could not arrange {failed} of {} Roblox windows.",
            wins.len()
        ));
    }
    Ok(wins.len())
}

/// Frames (x, y, w, h in points) of the visible Roblox windows in grid slot order.
pub fn identify_frames(order: &[(String, String)], keep: usize) -> Vec<[i32; 4]> {
    // Untrusted: no windows are visible; the system prompt is the only hint we can give.
    if !ax::trusted(true) {
        return vec![];
    }
    ordered_windows(order, keep)
        .iter()
        .filter(|w| !ax::minimized(&w.2))
        .filter_map(|w| ax::frame(&w.2))
        .collect()
}

/// Thin Accessibility (AXUIElement) wrapper.
pub mod ax {
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::{CFString, CFStringRef};
    use std::ffi::c_void;

    pub const NOT_TRUSTED: &str =
        "Allow RMI in System Settings > Privacy & Security > Accessibility (macOS 27: System & App \
         Protection Override), then try again. \
         If RMI is already listed and on (common after an update), remove it with the minus \
         button and add it again.";

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Size {
        w: f64,
        h: f64,
    }
    /// CGRect
    #[repr(C)]
    struct Rect(Point, Size);
    const POINT: u32 = 1; // kAXValueCGPointType
    const SIZE: u32 = 2; // kAXValueCGSizeType

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
        fn AXUIElementCreateSystemWide() -> CFTypeRef;
        fn AXUIElementCopyAttributeValue(e: CFTypeRef, a: CFStringRef, v: *mut CFTypeRef) -> i32;
        fn AXUIElementSetAttributeValue(e: CFTypeRef, a: CFStringRef, v: CFTypeRef) -> i32;
        fn AXUIElementPerformAction(e: CFTypeRef, a: CFStringRef) -> i32;
        fn AXUIElementGetPid(e: CFTypeRef, pid: *mut i32) -> i32;
        fn AXValueCreate(t: u32, v: *const c_void) -> CFTypeRef;
        fn AXValueGetValue(v: CFTypeRef, t: u32, out: *mut c_void) -> u8;
        fn AXIsProcessTrustedWithOptions(o: CFTypeRef) -> u8;
        static kAXTrustedCheckOptionPrompt: CFStringRef;
        // CoreGraphics
        fn CGMainDisplayID() -> u32;
        fn CGGetDisplaysWithRect(r: Rect, max: u32, out: *mut u32, n: *mut u32) -> i32;
    }

    /// (x, y, w, h) in points is on a connected display, at least a part of it.
    pub fn on_a_display([x, y, w, h]: [i32; 4]) -> bool {
        let [x, y, w, h] = [x, y, w, h].map(f64::from);
        let (mut first, mut n) = (0, 0);
        // SAFETY: room for one display, and the count. The first call connects to the window
        // server: without one the second ends the program.
        let err = unsafe {
            CGMainDisplayID();
            CGGetDisplaysWithRect(Rect(Point { x, y }, Size { w, h }), 1, &mut first, &mut n)
        };
        err != 0 || n > 0
    }

    /// One window of another app.
    pub struct Win(CFType);

    fn s(a: &'static str) -> CFString {
        CFString::from_static_string(a)
    }

    fn get(e: &CFType, attr: &'static str) -> Option<CFType> {
        let mut v: CFTypeRef = std::ptr::null();
        // SAFETY: e is a live AXUIElement; v is written only on success (+1 retained).
        let err = unsafe {
            AXUIElementCopyAttributeValue(e.as_CFTypeRef(), s(attr).as_concrete_TypeRef(), &mut v)
        };
        // SAFETY: owned reference from a Copy call.
        (err == 0 && !v.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(v) })
    }

    fn set(e: &CFType, attr: &'static str, v: &CFType) -> bool {
        // SAFETY: live element and value.
        unsafe {
            AXUIElementSetAttributeValue(
                e.as_CFTypeRef(),
                s(attr).as_concrete_TypeRef(),
                v.as_CFTypeRef(),
            ) == 0
        }
    }

    /// A +1 reference from a Create call; `None` for null (wrapping null panics).
    fn owned(r: CFTypeRef) -> Option<CFType> {
        // SAFETY: an owned reference from a Create call, checked non-null.
        (!r.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(r) })
    }

    fn app(pid: i32) -> Option<CFType> {
        // SAFETY: returns a new (+1) element, or null.
        owned(unsafe { AXUIElementCreateApplication(pid) })
    }

    /// RMI may use Accessibility. `prompt`: let macOS show its "allow" dialog once.
    pub fn trusted(prompt: bool) -> bool {
        // SAFETY: the extern static is a constant CFString.
        let key = unsafe { CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt) };
        let opts = CFDictionary::from_CFType_pairs(&[(key, CFBoolean::from(prompt))]);
        // SAFETY: a valid dictionary.
        unsafe { AXIsProcessTrustedWithOptions(opts.as_CFTypeRef()) != 0 }
    }

    /// Standard windows of `pid`, front to back.
    pub fn windows(pid: u32) -> Vec<Win> {
        let Some(list) = app(pid as i32).and_then(|a| get(&a, "AXWindows")) else {
            return vec![];
        };
        // SAFETY: AXWindows is a CFArray of AXUIElements.
        let arr: CFArray<CFType> =
            unsafe { CFArray::wrap_under_get_rule(list.as_CFTypeRef().cast()) };
        arr.iter()
            .map(|w| Win(w.clone()))
            .filter(|w| {
                let role = get(&w.0, "AXSubrole").and_then(|r| r.downcast::<CFString>());
                // macOS calls a minimized window a dialog
                role.is_some_and(|r| r == "AXStandardWindow") || minimized(w)
            })
            .collect()
    }

    pub fn title(w: &Win) -> Option<String> {
        get(&w.0, "AXTitle")?
            .downcast::<CFString>()
            .map(|t| t.to_string())
    }

    fn value<T: Default>(w: &Win, attr: &'static str, kind: u32) -> Option<T> {
        let v = get(&w.0, attr)?;
        let mut out = T::default();
        // SAFETY: kind matches T's layout (CGPoint / CGSize).
        (unsafe { AXValueGetValue(v.as_CFTypeRef(), kind, (&raw mut out).cast()) } != 0)
            .then_some(out)
    }

    /// (x, y, w, h) in points.
    pub fn frame(w: &Win) -> Option<[i32; 4]> {
        let p: Point = value(w, "AXPosition", POINT)?;
        let z: Size = value(w, "AXSize", SIZE)?;
        Some([p.x as i32, p.y as i32, z.w as i32, z.h as i32])
    }

    pub fn set_frame(w: &Win, [x, y, cw, ch]: [i32; 4]) -> bool {
        let p = Point {
            x: x.into(),
            y: y.into(),
        };
        let z = Size {
            w: cw.into(),
            h: ch.into(),
        };
        // SAFETY: AXValueCreate copies the struct; +1 result, or null.
        let (pv, zv) = unsafe {
            (
                owned(AXValueCreate(POINT, (&raw const p).cast())),
                owned(AXValueCreate(SIZE, (&raw const z).cast())),
            )
        };
        let (Some(pv), Some(zv)) = (pv, zv) else {
            return false;
        };
        // Size, move, size again: a window resized near a screen edge can be pushed back.
        let a = set(&w.0, "AXSize", &zv);
        let b = set(&w.0, "AXPosition", &pv);
        set(&w.0, "AXSize", &zv) && (a || b)
    }

    pub fn minimized(w: &Win) -> bool {
        get(&w.0, "AXMinimized")
            .and_then(|v| v.downcast::<CFBoolean>())
            .is_some_and(bool::from)
    }

    pub fn set_minimized(w: &Win, on: bool) -> bool {
        set(&w.0, "AXMinimized", &CFBoolean::from(on).as_CFType())
    }

    /// Bring this window to the front of its app's windows without activating the app.
    pub fn raise(w: &Win) {
        // SAFETY: live element.
        unsafe { AXUIElementPerformAction(w.0.as_CFTypeRef(), s("AXRaise").as_concrete_TypeRef()) };
    }

    /// Pid of the frontmost app.
    pub fn frontmost_pid() -> Option<u32> {
        // SAFETY: new (+1) system-wide element, or null.
        let sys = owned(unsafe { AXUIElementCreateSystemWide() })?;
        let a = get(&sys, "AXFocusedApplication")?;
        let mut pid = 0;
        // SAFETY: a is an AXUIElement.
        (unsafe { AXUIElementGetPid(a.as_CFTypeRef(), &mut pid) } == 0).then_some(pid as u32)
    }

    /// Make `pid`'s app frontmost again.
    pub fn activate(pid: u32) -> bool {
        app(pid as i32)
            .is_some_and(|a| set(&a, "AXFrontmost", &CFBoolean::true_value().as_CFType()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_home_leads_to_the_real_logs() {
        let t = std::env::temp_dir().join(format!("rmi-home-{}", std::process::id()));
        let (home, real) = (t.join("web/a"), t.join("real"));
        own_home(&home, &real).unwrap();
        own_home(&home, &real).unwrap(); // the next launch
        std::fs::write(home.join("Library/Logs/x"), "log").unwrap();
        assert!(real.join("Library/Logs/x").exists());
        // the user folder got another name
        let renamed = t.join("renamed");
        std::fs::rename(&real, &renamed).unwrap();
        own_home(&home, &renamed).unwrap();
        assert!(home.join("Library/Logs/x").exists());
        let real = renamed;
        // the account is gone: its folder goes, the real one stays
        std::fs::remove_dir_all(&home).unwrap();
        assert!(real.join("Library/Logs/x").exists());
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn a_place_on_a_display_that_is_gone_is_no_place() {
        assert!(ax::on_a_display([100, 100, 800, 600]));
        assert!(!ax::on_a_display([90_000, 100, 800, 600]));
    }

    #[test]
    fn the_kernel_names_the_same_players_as_sysinfo() {
        let mine = info(std::process::id() as libc::pid_t).unwrap();
        assert!(mine.pbi_start_tvsec > 1_700_000_000);
        assert!(!is_player(std::process::id()));
        assert!(!alive(std::process::id(), mine.pbi_start_tvsec as i64));
        let mut s = System::new();
        s.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
        let all = s.processes().values().filter(|p| p.name() == PLAYER);
        let want: HashSet<_> = all
            .map(|p| (p.pid().as_u32(), p.start_time() as i64))
            .collect();
        let got = player_pids().expect("the list holds this test");
        assert_eq!(
            got.iter()
                .map(|p| (p.0, p.1 / 1000))
                .collect::<HashSet<_>>(),
            want
        );
        for (pid, ms) in got {
            assert!(alive(pid, ms / 1000) && !alive(pid, ms / 1000 + 5));
            assert!(cmdline(pid).is_some_and(|c| c.contains(PLAYER)));
        }
    }

    #[test]
    fn player_gets_uri_via_protocol_string() {
        let uri = "roblox-player:1+launchmode:play+browsertrackerid:42";
        assert_eq!(launch_args(uri), ["-protocolString", uri]);
        assert!(has_tracker(&launch_args(uri).join(" "), "42"));
    }

    #[test]
    fn a_nudge_round_reaches_every_client_until_the_user_is_back() {
        use std::cell::{Cell, RefCell};
        // the user types at `types_at` (ms); macOS sees RMI's Space as input as well
        let round = |types_at: Option<u64>| {
            let (start, ms, last) = (Instant::now(), Cell::new(60_000u64), Cell::new(0u64));
            let got = RefCell::new(Vec::new());
            let pass = |by: u64| {
                if let Some(t) = types_at.filter(|t| (ms.get()..ms.get() + by).contains(t)) {
                    last.set(t);
                }
                ms.set(ms.get() + by);
            };
            let (done, cut) = nudge_round(
                [1, 2, 3, 4].into_iter(),
                || Some(ms.get() - last.get()),
                || start + Duration::from_millis(ms.get()),
                |pid| {
                    pass(150);
                    pid != 3 // this one does not come forward
                },
                |pid| {
                    pass(90); // key down, key up, as in `keys::space`
                    last.set(ms.get());
                    pass(90);
                    got.borrow_mut().push(pid);
                    true
                },
            );
            assert_eq!(done, got.into_inner());
            assert_eq!(cut, types_at.is_some());
            done
        };
        assert_eq!(round(None), [1, 2, 4]);
        // client 1 takes 330 ms; typing while client 2 comes forward stops it there
        assert_eq!(round(Some(60_430)), [1]);
        assert_eq!(round(Some(60_010)), [0u32; 0]);
    }

    #[test]
    fn rmis_own_space_does_not_end_the_nudge_round() {
        let ms = Duration::from_millis;
        assert!(user_input(300, None), "the user, before the first client");
        assert!(!user_input(1000, None), "left alone");
        // the last input is RMI's Space (sent up to 90 ms before `ours` starts)
        assert!(!user_input(90, Some(ms(1))));
        assert!(!user_input(240, Some(ms(150))));
        // the user typed after it
        assert!(user_input(20, Some(ms(150))));
    }
}
