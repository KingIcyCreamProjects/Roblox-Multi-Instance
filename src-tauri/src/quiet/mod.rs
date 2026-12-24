//! Quiet AFK (`quiet.enabled`, Windows): a minimized Roblox client works little and makes no
//! sound (`client` does the switching), and is back at full the moment it is opened again. One
//! that is open runs at full, also behind other windows.
//!
//! One thread, only while the setting is on. It sleeps until a window comes to the front or is
//! opened again, and looks at the clients every 2 s. While the wall shows a client it runs at full too, without
//! sound: held back, its picture would stutter.

mod client;

use crate::platform::windows as w;
use crate::AppState;
pub use client::release;
use client::Client;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use tauri::{AppHandle, Manager};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, GetWindowThreadProcessId, PostThreadMessageW, SetTimer,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, MSG, WINEVENT_OUTOFCONTEXT, WM_APP,
    WM_TIMER,
};

const LOOK_MS: u32 = 2000;
/// A client that just started loads its game first: joining at a crawl can fail.
const YOUNG_MS: i64 = 90_000;

static THREAD: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
/// The thread's id, to wake it. 0: none runs.
static ID: AtomicU32 = AtomicU32::new(0);
/// RMI quits. Nothing starts it again: the wall gives its clients back after that.
static STOP: AtomicBool = AtomicBool::new(false);
/// Anti-AFK brings clients to the front one by one: they work, but stay silent.
static NUDGING: AtomicBool = AtomicBool::new(false);
static QUIET: Mutex<Vec<u32>> = Mutex::new(vec![]);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The clients that are quiet right now.
pub fn pids() -> Vec<u32> {
    lock(&QUIET).clone()
}

pub fn nudging(on: bool) {
    NUDGING.store(on, Ordering::Relaxed);
}

fn enabled(st: &AppState) -> bool {
    lock(&st.settings).pointer("/quiet/enabled") == Some(&serde_json::Value::Bool(true))
}

/// Windows remembers a program's mute after it ends, so the next client starts silent. While
/// this file is there that mute may be RMI's, and RMI takes it off the next client it sees.
fn owed(st: &AppState) -> PathBuf {
    st.paths.root.join("quiet-sound")
}

/// RMI starts: takes off what an RMI that was ended the hard way left on its quiet clients.
pub fn rescue() {
    for pid in w::process_ids(w::PLAYER_EXE).unwrap_or_default() {
        if client::release(pid) {
            log::info!("quiet AFK: client {pid} back at full");
        }
    }
}

/// The setting may have changed, the wall shows other clients, or RMI starts.
pub fn sync(app: &AppHandle) {
    let st = app.state::<AppState>();
    let mut t = lock(&THREAD);
    if t.as_ref().is_some_and(|t| !t.is_finished()) {
        // SAFETY: plain post; a thread that just ended only fails it.
        unsafe { PostThreadMessageW(ID.load(Ordering::Acquire), WM_APP, 0, 0) };
    } else if !STOP.load(Ordering::Acquire) && (enabled(&st) || owed(&st).exists()) {
        let h = app.clone();
        *t = Some(std::thread::spawn(move || run(&h)));
    }
}

/// RMI quits: every client back at full. Blocking.
pub fn stop() {
    STOP.store(true, Ordering::Release);
    let t = lock(&THREAD).take();
    if let Some(t) = t {
        // SAFETY: as in `sync`.
        unsafe { PostThreadMessageW(ID.load(Ordering::Acquire), WM_APP, 0, 0) };
        let _ = t.join();
    }
}

thread_local! {
    static CLIENTS: RefCell<HashMap<u32, Client>> = RefCell::default();
}

/// Process whose window is in front.
fn pid_of(hw: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: a null or stale window leaves 0.
    unsafe { GetWindowThreadProcessId(hw, &mut pid) };
    pid
}

/// A window came to the front. If it is a client, it is back at full before it draws again.
unsafe extern "system" fn on_front(
    _: HWINEVENTHOOK,
    _: u32,
    hw: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    CLIENTS.with_borrow_mut(|all| {
        let pid = pid_of(hw);
        let Some(c) = all.get_mut(&pid) else { return };
        c.wake();
        lock(&QUIET).retain(|p| *p != pid);
        if c.muted && !NUDGING.load(Ordering::Relaxed) {
            for (_, v) in client::sounds()
                .unwrap_or_default()
                .iter()
                .filter(|s| s.0 == pid)
            {
                // SAFETY: a session volume owned here.
                c.muted &= unsafe { v.SetMute(false, std::ptr::null()) }.is_err();
            }
        }
    });
}

/// A window was opened again, maybe without coming to the front: the next look is due now.
unsafe extern "system" fn on_open(
    _: HWINEVENTHOOK,
    _: u32,
    hw: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if CLIENTS.with_borrow(|all| all.contains_key(&pid_of(hw))) {
        // SAFETY: a plain post to this thread.
        unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_APP, 0, 0) };
    }
}

fn run(app: &AppHandle) {
    let st = app.state::<AppState>();
    // SAFETY: hook, timer and COM belong to this thread and are undone on it; the messages are
    // the thread's own.
    unsafe {
        let com = CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as _);
        ID.store(GetCurrentThreadId(), Ordering::Release);
        let hook = |event, f| {
            let null = std::ptr::null_mut();
            SetWinEventHook(event, event, null, Some(f), 0, 0, WINEVENT_OUTOFCONTEXT)
        };
        let hooks = [
            hook(EVENT_SYSTEM_FOREGROUND, on_front as _),
            hook(EVENT_SYSTEM_MINIMIZEEND, on_open as _),
        ];
        SetTimer(std::ptr::null_mut(), 0, LOOK_MS, None);
        while look(app, &st) && !STOP.load(Ordering::Acquire) {
            rest();
        }
        for h in hooks {
            UnhookWinEvent(h);
        }
        CLIENTS.with_borrow_mut(|all| {
            all.values_mut().for_each(Client::wake);
            sound(all, &owed(&st));
            all.clear();
        });
        lock(&QUIET).clear();
        ID.store(0, Ordering::Release);
        if com >= 0 {
            CoUninitialize();
        }
    }
}

/// Sleeps until the next look is due.
fn rest() {
    // SAFETY: the messages are the thread's own.
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            if matches!(m.message, WM_TIMER | WM_APP) {
                return;
            }
            DispatchMessageW(&m);
        }
    }
}

/// Every window of this client is minimized.
fn minimized(pid: u32, windows: &[(u32, HWND)]) -> bool {
    let mut own = windows.iter().filter(|w| w.0 == pid).peekable();
    own.peek().is_some() && own.all(|w| crate::wall::away(w.1))
}

/// One look at the clients. False: nothing left to do, the thread can end.
fn look(app: &AppHandle, st: &AppState) -> bool {
    let (on, owed) = (enabled(st), owed(st));
    let windows = w::all_game_windows();
    let now = chrono::Utc::now().timestamp_millis();
    let checking = st.watcher.checking_pids();
    let seen = crate::wall::seen();
    CLIENTS.with_borrow_mut(|all| {
        all.retain(|_, c| !c.ended());
        for &(pid, _) in &windows {
            if !all.contains_key(&pid) && w::is_player_pid(pid) {
                let c = Client::open(pid, w::holder_pid());
                // asked again while the process is held open: this pid is that client for good
                if let Some(c) = c.filter(|_| w::is_player_pid(pid)) {
                    all.insert(pid, c);
                }
            }
        }
        for (pid, c) in all.iter_mut() {
            c.look();
            let young = w::start_ms(*pid).is_none_or(|t| now - t < YOUNG_MS);
            if !on || !minimized(*pid, &windows) || young || checking.contains(pid) {
                c.wake();
            } else {
                c.hush(seen.contains(pid));
            }
        }
        if !NUDGING.load(Ordering::Relaxed) {
            sound(all, &owed);
        }
        let mut now: Vec<u32> = all.iter().filter(|c| c.1.quiet).map(|c| *c.0).collect();
        now.sort_unstable();
        let changed = std::mem::replace(&mut *lock(&QUIET), now.clone()) != now;
        if changed {
            log::info!("quiet AFK: {} client(s) quiet", now.len());
            crate::commands::state_changed(app, &["wall"]);
        }
    });
    on || owed.exists()
}

/// What to do with one client's sound. `is`: muted now. `first`: seen for the first time.
/// `owed`: that mute may be RMI's, from a client before it. Returns (mute it or not, muted by
/// RMI).
fn verdict(quiet: bool, is: bool, first: bool, mine: bool, owed: bool) -> (Option<bool>, bool) {
    let mine = is && (mine || (first && owed));
    match (quiet, is) {
        (true, false) => (Some(true), true),
        (false, true) if mine => (Some(false), false),
        _ => (None, mine),
    }
}

/// Mutes the quiet clients and gives the others their sound back. A client the person muted in
/// Windows' mixer stays muted.
fn sound(all: &mut HashMap<u32, Client>, owed: &std::path::Path) {
    if all.is_empty() {
        return;
    }
    let sounds = match client::sounds() {
        Ok(s) => s,
        Err(e) => return log::warn!("quiet: no sound list: {e}"),
    };
    let was_owed = owed.exists();
    let mut heard = false;
    for (pid, c) in all.iter_mut() {
        let mut mine = None; // stays None while it has no sound yet
        for (_, v) in sounds.iter().filter(|s| s.0 == *pid) {
            // SAFETY: a session volume owned here.
            let Ok(is) = (unsafe { v.GetMute() }) else {
                continue;
            };
            let (set, by_rmi) = verdict(c.quiet, is.as_bool(), !c.heard, c.muted, was_owed);
            if set == Some(true) {
                // before the mute: a crash right after it must not leave the next client silent
                if let Err(e) = std::fs::write(owed, "") {
                    log::warn!("quiet: not muted, the note about it was not saved: {e}");
                    continue;
                }
            }
            // SAFETY: as above.
            let ok = set.is_none_or(|on| unsafe { v.SetMute(on, std::ptr::null()) }.is_ok());
            mine = Some(mine == Some(true) || if ok { by_rmi } else { c.muted });
        }
        if let Some(m) = mine {
            c.muted = m;
            c.heard = true;
            heard |= !c.quiet && !m;
        }
    }
    // what Windows remembers now is a client with sound
    if was_owed && heard && all.values().all(|c| !c.muted) {
        let _ = std::fs::remove_file(owed);
    }
}

#[cfg(test)]
mod tests {
    use super::{minimized, verdict};
    use windows_sys::Win32::UI::WindowsAndMessaging as ws;

    #[test]
    fn only_a_minimized_client_goes_quiet() {
        let null = std::ptr::null_mut;
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // layered without a picture and not in the taskbar: nothing of it shows
        let style = ws::WS_EX_LAYERED | ws::WS_EX_TOOLWINDOW | ws::WS_EX_NOACTIVATE;
        // SAFETY: windows of this thread, closed at the end.
        unsafe {
            let new = || {
                let (c, n) = (class.as_ptr(), std::ptr::null());
                ws::CreateWindowExW(
                    style,
                    c,
                    n,
                    ws::WS_POPUP,
                    9,
                    9,
                    9,
                    9,
                    null(),
                    null(),
                    null(),
                    n.cast(),
                )
            };
            let (a, b) = (new(), new());
            ws::ShowWindow(a, ws::SW_SHOWNOACTIVATE);
            ws::ShowWindow(b, ws::SW_SHOWMINNOACTIVE);
            assert!(!minimized(1, &[(1, a)]), "open, also behind others");
            assert!(minimized(1, &[(1, b), (2, a)]));
            assert!(
                !minimized(1, &[(1, b), (1, a)]),
                "one of its windows is open"
            );
            assert!(!minimized(3, &[(1, b)]), "no window");
            let far = ws::SWP_NOSIZE | ws::SWP_NOACTIVATE;
            ws::SetWindowPos(a, null(), 200_000, 0, 0, 0, far);
            assert!(minimized(1, &[(1, a)]), "parked for the wall");
            ws::DestroyWindow(a);
            ws::DestroyWindow(b);
        }
    }

    #[test]
    fn only_rmis_own_mute_is_taken_off() {
        // goes quiet, stays quiet, comes back
        assert_eq!(verdict(true, false, true, false, false), (Some(true), true));
        assert_eq!(verdict(true, true, false, true, true), (None, true));
        assert_eq!(
            verdict(false, true, false, true, true),
            (Some(false), false)
        );
        // muted by the person in the mixer: left alone in both states
        assert_eq!(verdict(true, true, false, false, true), (None, false));
        assert_eq!(verdict(false, true, true, false, false), (None, false));
        // born silent because the client before it ended muted by RMI
        assert_eq!(
            verdict(false, true, true, false, true),
            (Some(false), false)
        );
        assert_eq!(verdict(true, true, true, false, true), (None, true));
        // the person turned the sound back on: RMI's mute is over, a quiet one is muted again
        assert_eq!(verdict(false, false, false, true, true), (None, false));
    }
}
