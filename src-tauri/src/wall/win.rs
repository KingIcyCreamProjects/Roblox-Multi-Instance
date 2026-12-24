//! Windows: one thread draws the pictures behind the page (`scene`) and keeps minimized clients
//! in reach (`park`), for as long as the page is open.

use super::park::{self, Parked};
use super::scene::Scene;
use super::{Seen, Tile};
use crate::commands::{state_changed, CmdResult, Gen};
use crate::platform::windows as w;
use crate::AppState;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{sleep, JoinHandle};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use windows::Graphics::Capture::GraphicsCaptureSession;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetForegroundWindow, IsHungAppWindow, IsIconic, IsWindowVisible,
};

/// The page never asks, the pictures lie behind it.
pub const RATE: Option<u32> = None;
/// Time between two pictures: as smooth as the game for a few clients, half of that for many.
fn frame_time(clients: usize) -> Duration {
    Duration::from_millis(if clients > 4 { 31 } else { 15 })
}
/// Time between two looks at which windows there are.
const LOOK: Duration = Duration::from_millis(500);

struct State {
    /// `None`: the page is closed.
    tiles: Option<Vec<Tile>>,
    /// Counts the changes of `tiles`.
    rev: u64,
    gen: Gen,
    thread: Option<JoinHandle<()>>,
    running: bool,
    /// Clients with a picture on screen.
    shown: Vec<u32>,
    /// Clients somebody looks at, also while their picture is not there yet.
    seen: Vec<u32>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Anti-AFK clicks into the clients: they have to stand in their own place for that.
static ASIDE: AtomicBool = AtomicBool::new(false);
static PARKED: AtomicBool = AtomicBool::new(false);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tracker id of every running client, asked once per client.
static KNOWN: Mutex<Option<HashMap<u32, Option<String>>>> = Mutex::new(None);

/// The game windows of real clients, the front one first.
fn windows() -> Vec<(u32, HWND)> {
    let mut all = w::all_game_windows();
    let mut known = lock(&KNOWN);
    let known = known.get_or_insert_default();
    known.retain(|p, _| all.iter().any(|(q, _)| p == q));
    let mut had = vec![];
    all.retain(|&(p, _)| {
        let ok = known.contains_key(&p) || {
            let ok = w::is_player_pid(p);
            if ok {
                let t = w::cmdline(p).and_then(|c| crate::watcher::tracker_from_cmdline(&c));
                known.insert(p, t);
            }
            ok
        };
        ok && !had.contains(&p) && {
            had.push(p);
            true
        }
    });
    all
}

fn iconic(hw: HWND) -> bool {
    // SAFETY: plain query, a stale window reads as not minimized.
    unsafe { IsIconic(hw) != 0 }
}

/// Minimized, also while the wall has it open past the edge of the screen.
pub fn away(hw: HWND) -> bool {
    iconic(hw) || park::past_the_edge(hw)
}

/// The client that is in front of the others.
fn front_of(all: &[(u32, HWND)]) -> Option<u32> {
    all.iter().find(|(_, hw)| !away(*hw)).map(|(p, _)| *p)
}

pub fn clients() -> Vec<Seen> {
    let all = windows();
    let front = front_of(&all);
    let shown = lock(&STATE).as_ref().map_or(vec![], |s| s.shown.clone());
    let quiet = crate::quiet::pids();
    let known = lock(&KNOWN);
    all.iter()
        .map(|&(pid, hw)| {
            // SAFETY: zeroed RECT is a valid out param; a stale window leaves it empty.
            let r = unsafe {
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hw, &mut r);
                r
            };
            Seen {
                pid,
                tracker: known.as_ref().and_then(|k| k.get(&pid)?.clone()),
                size: (r.right.max(0) as u32, r.bottom.max(0) as u32),
                front: front == Some(pid),
                quiet: quiet.contains(&pid),
                picture: shown.contains(&pid),
                blind: None,
            }
        })
        .collect()
}

/// The clients on the wall while it is open.
pub fn seen() -> Vec<u32> {
    lock(&STATE).as_ref().map_or(vec![], |s| s.seen.clone())
}

/// `old`: this Windows cannot hand out pictures of windows.
pub fn note() -> Option<&'static str> {
    let ok = GraphicsCaptureSession::IsSupported().unwrap_or(false);
    (!ok).then_some("old")
}

pub fn front(pid: u32) -> CmdResult<()> {
    w::front(pid).then_some(()).ok_or(super::GONE.into())
}

/// The pictures are behind the page.
pub fn frame(_: u32, _: u32) -> Option<Vec<u8>> {
    None
}

pub fn allow() {}

pub fn show(app: &AppHandle, tiles: Vec<Tile>, gen: Gen) {
    let mut s = lock(&STATE);
    let s = s.get_or_insert_with(|| State {
        tiles: None,
        rev: 0,
        gen,
        thread: None,
        running: false,
        shown: vec![],
        seen: vec![],
    });
    s.tiles = Some(tiles);
    s.rev += 1;
    s.gen = gen;
    if !s.running {
        s.running = true;
        let h = app.clone();
        s.thread = Some(std::thread::spawn(move || run(&h)));
    }
}

pub fn stop() {
    if let Some(s) = lock(&STATE).as_mut() {
        s.tiles = None;
    }
}

/// `stop`, and every client is back in its place. Blocking. One that hangs is left to `rescue`.
pub fn quit() {
    stop();
    let t = lock(&STATE).as_mut().and_then(|s| s.thread.take());
    let t0 = Instant::now();
    while t.as_ref().is_some_and(|t| !t.is_finished()) && t0.elapsed() < Duration::from_secs(2) {
        sleep(Duration::from_millis(10));
    }
}

/// Anti-AFK starts (true: returns once every client is back in its place) or is done.
pub fn aside(on: bool) {
    ASIDE.store(on, Ordering::Release);
    let t = Instant::now();
    while on && PARKED.load(Ordering::Acquire) && t.elapsed() < Duration::from_secs(1) {
        sleep(Duration::from_millis(10));
    }
}

/// While this file is there, clients of RMI may stand past the edge of the screen.
fn marker(st: &AppState) -> PathBuf {
    st.paths.root.join("wall-parked")
}

/// RMI starts: brings back what a crash left past the edge.
pub fn rescue(app: &AppHandle) {
    let f = marker(&app.state::<AppState>());
    if f.exists() {
        windows().iter().for_each(|(_, hw)| park::rescue(*hw));
        let _ = std::fs::remove_file(f);
    }
}

/// RMI's own window, `None` while nobody can see it.
fn page(app: &AppHandle) -> Option<HWND> {
    let hw = app.get_webview_window("main")?.hwnd().ok()?.0;
    // SAFETY: plain queries on RMI's own window.
    unsafe { IsWindowVisible(hw) != 0 && IsIconic(hw) == 0 }.then_some(hw)
}

/// The clients that stand past the edge right now.
struct Lot {
    parked: Vec<Parked>,
    marker: PathBuf,
}

impl Lot {
    /// Parks the minimized ones of `clients`, and lets go of what is none of the wall's any more.
    fn look(&mut self, clients: &[HWND]) {
        self.keep(|p| {
            if !clients.contains(&p.hw) {
                return Some(false);
            }
            // minimized by the person: away again, still with its own place
            (!p.stay()).then_some(false)
        });
        for &hw in clients {
            // SAFETY: plain query.
            let hung = || unsafe { IsHungAppWindow(hw) != 0 };
            if !iconic(hw) || self.parked.iter().any(|p| p.hw == hw) || hung() {
                continue;
            }
            // before the first one: without the file a crash would leave it out there
            if self.parked.is_empty() && std::fs::write(&self.marker, "").is_err() {
                return;
            }
            self.parked.extend(Parked::new(hw));
        }
        self.done();
    }

    /// `back`: `None` stays, `Some(open)` goes back to its place, once it can.
    fn keep(&mut self, back: impl Fn(&mut Parked) -> Option<bool>) {
        for mut p in std::mem::take(&mut self.parked) {
            match p.settled().then(|| back(&mut p)).flatten() {
                None => self.parked.push(p),
                Some(open) => p.back(open),
            }
        }
        self.done();
    }

    fn done(&self) {
        let any = !self.parked.is_empty();
        if PARKED.swap(any, Ordering::AcqRel) && !any {
            let _ = std::fs::remove_file(&self.marker);
        }
    }
}

/// Somebody looks at these clients now: a quiet one of them goes at full until that ends.
fn look_at(app: &AppHandle, pids: Vec<u32>) {
    let new = lock(&STATE)
        .as_mut()
        .is_some_and(|s| std::mem::replace(&mut s.seen, pids.clone()) != pids);
    if new {
        crate::quiet::sync(app);
    }
}

fn run(app: &AppHandle) {
    let st = app.state::<AppState>();
    // SAFETY: undone at the end of this thread, after everything WinRT is gone.
    let com = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    let mut lot = Lot {
        parked: vec![],
        marker: marker(&st),
    };
    let mut scene: Option<Scene> = None;
    let mut all: Vec<(u32, HWND)> = vec![];
    let (mut front, mut top, mut drawn) = (None, std::ptr::null_mut(), 0);
    let (mut looked, mut failed): (Option<Instant>, Option<Instant>) = (None, None);
    loop {
        let t0 = Instant::now();
        let want = lock(&STATE).as_mut().and_then(|s| {
            if !s.gen.current(&st.lock_gen) {
                s.tiles = None; // locked meanwhile
            }
            Some((s.tiles.clone()?, s.rev))
        });
        let Some(((tiles, rev), page)) = want.zip(page(app)) else {
            (scene, looked) = (None, None);
            lot.keep(|_| Some(false));
            look_at(app, vec![]);
            if let Some(s) = lock(&STATE).as_mut() {
                s.shown.clear();
                // a client that hangs is waited for
                if s.tiles.is_none() && lot.parked.is_empty() {
                    s.running = false;
                    break;
                }
            }
            sleep(Duration::from_millis(100));
            continue;
        };
        let frame = frame_time(tiles.len());
        look_at(app, tiles.iter().map(|t| t.pid).collect());
        let aside = ASIDE.load(Ordering::Acquire);
        // SAFETY: plain query.
        let up = unsafe { GetForegroundWindow() };
        // picked in the taskbar or here: it comes home, open
        lot.keep(|p| aside.then_some(false).or((p.hw == up).then_some(true)));
        let mut new = rev != drawn;
        let was = front;
        if std::mem::replace(&mut top, up) != up || looked.is_none_or(|t| t.elapsed() >= LOOK) {
            looked = Some(t0);
            let now = windows();
            new |= now.len() != all.len() || now.iter().any(|w| !all.contains(w));
            all = now;
            front = front_of(&all);
            if !aside {
                let shown = all.iter().filter(|w| tiles.iter().any(|t| t.pid == w.0));
                lot.look(&shown.map(|w| w.1).collect::<Vec<_>>());
            }
        }
        if scene.is_none() && failed.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            match Scene::new(windows::Win32::Foundation::HWND(page)) {
                Ok(s) => (scene, new) = (Some(s), true),
                Err(e) => {
                    if failed.replace(t0).is_none() {
                        log::warn!("wall: no pictures: {e}");
                    }
                }
            }
        }
        if let Some(s) = &mut scene {
            let window_of = |pid| {
                let w = all.iter().find(|w| w.0 == pid)?;
                Some(windows::Win32::Foundation::HWND(w.1))
            };
            drawn = rev;
            let set = if new { s.set(tiles, window_of) } else { Ok(()) };
            if let Err(e) = set.and_then(|()| s.paint()) {
                // the graphics card was reset, or its driver updated
                if failed.replace(t0).is_none() {
                    log::warn!("wall: pictures start over: {e}");
                }
                scene = None;
            }
        }
        let shown = scene.as_ref().map_or(vec![], Scene::shown);
        let changed = lock(&STATE)
            .as_mut()
            .is_some_and(|s| std::mem::replace(&mut s.shown, shown.clone()) != shown);
        if changed || was != front {
            state_changed(app, &["wall"]);
        }
        sleep(frame.saturating_sub(t0.elapsed()));
    }
    if com {
        // SAFETY: pairs with the call above; scene and captures are gone.
        unsafe { RoUninitialize() };
    }
}
