//! Presets: a saved set of accounts with one place and one graphics level, started by hand or by
//! its own clock. The presets themselves live in the settings (`presets`, written by the page);
//! what each one did last is in `preset-runs.json` next to them, account ids only.
//!
//! The clock never opens the vault and never wakes the PC. It waits, starts late while that still
//! makes sense, and otherwise says what kept it.

use crate::accounts::Account;
use crate::commands::{guard, state_changed, CmdResult, LOCKED};
use crate::launch::{
    launcher,
    resolve::{Bar, Mode},
};
use crate::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use tauri::{AppHandle, Manager};

const MAX: usize = 50;
const NAME_MAX: usize = 40;
const TICK: Duration = Duration::from_secs(15);
const MIN: i64 = 60;
const DAY: i64 = 24 * 60 * MIN;
/// Without a stop time: how late a start may still be.
const LATE: i64 = 60 * MIN;
/// With one: a start this close to it is no use any more.
const TOO_SHORT: i64 = 10 * MIN;
/// RMI was closed at the stop time: closing accounts long after it would only surprise.
const LATE_STOP: i64 = 15 * MIN;
/// Locked this long before a start: tell the phone while there is time to unlock.
const WARN: i64 = 10 * MIN;
/// Accounts still on their way into the game when the stop comes: wait for them this long.
const STOP_WAIT: Duration = Duration::from_secs(20);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Preset {
    pub id: String,
    pub name: String,
    /// Account ids, in launch order.
    pub accounts: Vec<String>,
    /// Empty: every account goes to the place saved for it.
    pub destination: String,
    pub server: String,
    pub mode: Mode,
    /// 1 to 10; `None`: what the account or the settings say.
    pub graphics: Option<u8>,
    pub schedule: Schedule,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Schedule {
    pub on: bool,
    /// 0 = Sunday, as in JavaScript.
    pub days: Vec<u8>,
    /// "HH:MM", the PC's own clock.
    pub start: String,
    pub stop: Option<String>,
}

/// Seconds of the wall clock: the local time read as if it were UTC. A schedule is about what the
/// clock on the wall says, so everything here counts in it.
fn now_wall() -> i64 {
    chrono::Local::now().naive_local().and_utc().timestamp()
}

/// "2026-12-23T22:00", which JavaScript reads as local time again.
fn iso(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|d| d.format("%Y-%m-%dT%H:%M").to_string())
        .unwrap_or_default()
}

/// "10:05 PM", as the page writes it.
fn time(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|d| d.format("%-I:%M %p").to_string())
        .unwrap_or_default()
}

/// "22:05" → seconds into the day.
fn clock(s: &str) -> Option<i64> {
    let (h, m) = s.split_once(':')?;
    let digits = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
    let two = |s: &str| digits(s).then(|| s.parse::<i64>().ok()).flatten();
    let (h, m) = (two(h)?, two(m)?);
    (h < 24 && m < 60).then_some((h * 60 + m) * MIN)
}

/// One time on the clock: from `at` until `end` (none: until somebody stops it).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Win {
    at: i64,
    end: Option<i64>,
}

impl Schedule {
    fn window(&self, day: i64) -> Option<Win> {
        let wd = (day + 4).rem_euclid(7) as u8; // 1970-01-01 was a Thursday
        if !self.on || !self.days.contains(&wd) {
            return None;
        }
        let start = clock(&self.start)?;
        let end = self.stop.as_deref().and_then(clock);
        Some(Win {
            at: day * DAY + start,
            // "22:00 to 08:00" ends the next morning
            end: end.map(|e| (if e > start { day } else { day + 1 }) * DAY + e),
        })
    }
    /// The latest start that is not in the future.
    fn last(&self, now: i64) -> Option<Win> {
        let today = now.div_euclid(DAY);
        let mut w = (0..=7).filter_map(|d| self.window(today - d));
        w.find(|w| w.at <= now)
    }
    fn next(&self, now: i64) -> Option<Win> {
        let today = now.div_euclid(DAY);
        let mut w = (0..=7).filter_map(|d| self.window(today + d));
        w.find(|w| w.at > now)
    }
}

/// `presets` as it may be stored: what does not fit is mended or left out.
pub fn clean(v: &Value) -> Value {
    let text = |s: &str, max: usize| -> String {
        let s: String = s
            .chars()
            .filter(|c| !c.is_control() && !crate::remote::invisible(*c))
            .collect();
        s.trim().chars().take(max).collect()
    };
    let mut ids = HashSet::new();
    let mut out: Vec<Preset> = vec![];
    for p in v.as_array().map(Vec::as_slice).unwrap_or_default() {
        let Ok(mut p) = serde_json::from_value::<Preset>(p.clone()) else {
            continue;
        };
        p.id = text(&p.id, 64);
        if p.id.is_empty() || !ids.insert(p.id.clone()) || out.len() == MAX {
            continue;
        }
        p.name = text(&p.name, NAME_MAX);
        if p.name.is_empty() {
            p.name = format!("Preset {}", out.len() + 1);
        }
        let mut seen = HashSet::new();
        p.accounts
            .retain(|a| !a.is_empty() && seen.insert(a.clone()));
        p.destination = text(&p.destination, 2000);
        p.server = text(&p.server, 2000);
        p.graphics = p.graphics.map(|g| g.clamp(1, 10));
        let s = &mut p.schedule;
        s.days.retain(|d| *d < 7);
        s.days.sort_unstable();
        s.days.dedup();
        if clock(&s.start).is_none() {
            (s.on, s.start) = (false, "20:00".into());
        }
        s.stop = s.stop.take().filter(|t| clock(t).is_some());
        // a clock without a day would look on and never ring
        s.on &= !s.days.is_empty();
        out.push(p);
    }
    json!(out)
}

fn all(st: &AppState) -> Vec<Preset> {
    let s = st.settings.lock().unwrap_or_else(PoisonError::into_inner);
    s.get("presets")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// What kept a scheduled start (or stop) from happening.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Why {
    /// The vault was locked.
    Locked,
    /// No internet.
    Offline,
    /// The PC was off or asleep, or RMI was not open.
    Closed,
    /// RMI refused the launch; the reason comes with it.
    Refused,
    /// The stop time passed while RMI was closed: the accounts kept running.
    NotStopped,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Miss {
    at: i64,
    why: Why,
    text: Option<String>,
}

/// An account a preset started. The tracker finds its client again while the vault is locked.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Held {
    id: String,
    tracker: String,
    /// Only in memory: names do not belong in a plain file.
    #[serde(skip)]
    user: String,
}

/// What one preset did last.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
struct Run {
    /// The schedule this belongs to. A new or changed one counts from now on: saving a preset at
    /// 22:05 with "22:00" in it must not start anything.
    sig: String,
    /// The last start on the clock that was dealt with, however it went.
    seen: Option<i64>,
    held: Vec<Held>,
    graphics: Option<u8>,
    /// The clock stops it then.
    until: Option<i64>,
    miss: Option<Miss>,
    /// Due, but held up by this.
    #[serde(skip)]
    waiting: Option<Why>,
    /// The phone was told about this start.
    #[serde(skip)]
    warned: Option<i64>,
    #[serde(skip)]
    batch: Option<String>,
}

#[derive(Debug, PartialEq)]
enum Act {
    Start(Win),
    Stop,
    /// Tell the owner: this start cannot happen while the vault is locked.
    Warn(i64),
}

/// One look at the clock.
fn plan(s: &Schedule, r: &mut Run, now: i64, unlocked: bool) -> Option<Act> {
    let sig = format!("{s:?}");
    if r.sig != sig {
        if r.until.is_some() {
            // running on the old clock: its new stop time counts
            let day = r.seen.map(|at| at.div_euclid(DAY));
            let w = day.and_then(|d| s.window(d));
            r.until = w.and_then(|w| w.end).filter(|e| *e > now);
        }
        r.sig = sig;
        r.seen = r.seen.max(s.last(now).map(|w| w.at));
        (r.miss, r.waiting) = (None, None);
    }
    if let Some(u) = r.until.filter(|u| now >= *u) {
        r.until = None;
        if !r.held.is_empty() {
            if now - u <= LATE_STOP {
                return Some(Act::Stop);
            }
            r.held.clear();
            r.miss = Some(Miss {
                at: u,
                why: Why::NotStopped,
                text: None,
            });
        }
    }
    let due = s.last(now).filter(|w| r.seen.is_none_or(|x| x < w.at));
    let Some(w) = due else {
        r.waiting = None;
        let soon = s.next(now).filter(|w| !unlocked && w.at - now <= WARN)?;
        return warn(r, soon.at);
    };
    let latest = match w.end {
        Some(e) => e - TOO_SHORT.min((e - w.at) / 2),
        None => w.at + LATE,
    };
    if now > latest {
        r.seen = Some(w.at);
        r.miss = Some(Miss {
            at: w.at,
            why: r.waiting.take().unwrap_or(Why::Closed),
            text: None,
        });
        return None;
    }
    if !unlocked {
        r.waiting = Some(Why::Locked);
        return warn(r, w.at);
    }
    Some(Act::Start(w))
}

/// Once per start.
fn warn(r: &mut Run, at: i64) -> Option<Act> {
    (r.warned.replace(at) != Some(at)).then_some(Act::Warn(at))
}

type Runs = BTreeMap<String, Run>;
static RUNS: Mutex<Runs> = Mutex::new(Runs::new());

fn runs() -> std::sync::MutexGuard<'static, Runs> {
    RUNS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn file(st: &AppState) -> PathBuf {
    st.paths.root.join("preset-runs.json")
}

/// Change what the presets did last, and keep it.
fn update<T>(st: &AppState, f: impl FnOnce(&mut Runs) -> T) -> T {
    let mut g = runs();
    let before = json!(*g);
    let out = f(&mut g);
    let after = json!(*g);
    if before != after {
        if let Err(e) = crate::settings::save(&file(st), &after) {
            log::warn!("preset-runs.json not saved: {e}");
        }
    }
    out
}

/// The graphics level a preset holds account `id` at, for its launch and every relaunch.
pub fn graphics(id: &str) -> Option<u8> {
    let g = runs();
    g.values()
        .filter(|r| r.held.iter().any(|h| h.id == id))
        .find_map(|r| r.graphics)
}

/// The owner launches these accounts for something else: no preset looks after them any more.
pub fn let_go(st: &AppState, ids: &[String]) {
    update(st, |g| {
        for r in g.values_mut() {
            r.held.retain(|h| !ids.contains(&h.id));
        }
    });
}

/// Accounts with a client right now. `None`: locked, or the process list can't be read. Blocking.
fn live(st: &AppState) -> Option<HashSet<String>> {
    let all: Vec<(String, String)> = {
        let g = guard(&st.vault);
        let a = g.as_ref()?.payload().accounts.iter();
        a.map(|a| (a.tracker_id.clone(), a.id.clone())).collect()
    };
    let trackers: Vec<String> = all.iter().map(|a| a.0.clone()).collect();
    let up: HashSet<String> = st
        .platform
        .tracked_clients(&trackers)?
        .into_iter()
        .map(|c| c.1)
        .collect();
    Some(
        all.into_iter()
            .filter(|a| up.contains(&a.0))
            .map(|a| a.1)
            .collect(),
    )
}

const EMPTY: &str = "None of this preset's accounts are in RMI any more. Edit it and pick some.";

/// Start `p`. By the clock (`by`): only what is not running yet, and nothing a friend stopped or
/// another computer took. By hand: like Play, except that accounts this preset has up stay.
/// Blocking.
fn start(app: &AppHandle, p: &Preset, by: Option<Win>) -> CmdResult<()> {
    let st = app.state::<AppState>();
    let st = st.inner();
    let up = live(st);
    let mut accs: Vec<Account> = {
        let g = guard(&st.vault);
        let v = g.as_ref().ok_or(LOCKED)?;
        let a = &v.payload().accounts;
        p.accounts
            .iter()
            .filter_map(|id| a.iter().find(|a| a.id == *id).cloned())
            .collect()
    };
    if accs.is_empty() {
        return Err(EMPTY.into());
    }
    if by.is_some() {
        accs.retain(|a| !a.friend_paused && !st.automation.handed_over(&a.id));
    }
    let mine: HashSet<String> = runs()
        .get(&p.id)
        .map(|r| r.held.iter().map(|h| h.id.clone()).collect())
        .unwrap_or_default();
    let stays = |a: &Account| {
        let runs = up.as_ref().is_some_and(|u| u.contains(&a.id));
        runs && (by.is_some() || mine.contains(&a.id)) || by.is_some() && st.watcher.at_check(&a.id)
    };
    let ids: Vec<String> = accs
        .iter()
        .filter(|a| !stays(a))
        .map(|a| a.id.clone())
        .collect();
    if by.is_none() {
        let_go(st, &ids);
    }
    // Held before the launch: it reads the graphics level from here.
    let before = update(st, |g| {
        let r = g.entry(p.id.clone()).or_default();
        let before = r.clone();
        r.held = accs
            .iter()
            .map(|a| Held {
                id: a.id.clone(),
                tracker: a.tracker_id.clone(),
                user: a.username.clone(),
            })
            .collect();
        r.graphics = p.graphics;
        before
    });
    let bar = Bar {
        destination: p.destination.clone(),
        server: p.server.clone(),
        mode: p.mode,
        home: true,
    };
    let batch = if ids.is_empty() {
        Ok(None) // everything runs already
    } else {
        let to_all = !p.destination.is_empty();
        launcher::start_batch(app, ids, bar, to_all, by.is_none()).map(Some)
    };
    update(st, |g| {
        let r = g.entry(p.id.clone()).or_default();
        let batch = match batch {
            Ok(b) => b,
            Err(e) => {
                (r.held, r.graphics) = (before.held, before.graphics);
                return Err(e);
            }
        };
        (r.batch, r.miss, r.waiting) = (batch, None, None);
        // By hand while its time on the clock runs: that start is done, and so is its stop.
        let now = now_wall();
        let on = p.schedule.last(now);
        let on = on.filter(|w| w.end.is_some_and(|e| now < e) || w.at + LATE > now);
        if let Some(w) = by.or(on) {
            (r.seen, r.until) = (Some(w.at), w.end);
        }
        Ok(())
    })
}

/// Stop what `id` started, except what another running preset needs as well. Blocking.
fn stop(app: &AppHandle, id: &str) {
    let st = app.state::<AppState>();
    let st = st.inner();
    let (batch, held) = update(st, |g| {
        let Some(r) = g.get_mut(id) else {
            return (None, vec![]);
        };
        r.until = None;
        let (batch, mut held) = (r.batch.take(), std::mem::take(&mut r.held));
        held.retain(|h| !g.values().any(|o| o.held.iter().any(|x| x.id == h.id)));
        (batch, held)
    });
    if let Some(b) = batch {
        launcher::cancel(&b);
    }
    for h in &held {
        crate::watcher::Rejoining::call_off(&h.id);
    }
    // Their rows wait for nothing any more.
    crate::accounts::cmds::emit_changed(app);
    // Before the close, for every one of them: auto-relaunch must not read it as a crash.
    {
        let names: BTreeMap<String, String> =
            guard(&st.vault)
                .as_ref()
                .map_or_else(Default::default, |v| {
                    let a = v.payload().accounts.iter();
                    a.map(|a| (a.id.clone(), a.username.clone())).collect()
                });
        let r = &st.automation.relaunch;
        let mut r = r.lock().unwrap_or_else(PoisonError::into_inner);
        for h in &held {
            r.quiet(names.get(&h.id).unwrap_or(&h.user));
        }
    }
    // One that is past the point of no return opens its client in any case: close it after that.
    let t = std::time::Instant::now();
    while t.elapsed() < STOP_WAIT && held.iter().any(|h| st.automation.own_running(&h.id)) {
        std::thread::sleep(Duration::from_millis(250));
    }
    for part in held.chunks(8) {
        std::thread::scope(|s| {
            for h in part {
                s.spawn(move || {
                    st.watcher.closing(&h.id);
                    if let Err(e) = st.platform.close_tracked(&h.tracker) {
                        log::warn!("preset stop: a client did not close: {e}");
                    }
                });
            }
        });
    }
}

/// Look at every clock, for as long as RMI runs.
pub fn spawn(app: AppHandle) {
    {
        let st = app.state::<AppState>();
        match std::fs::read(file(&st)).map(|b| serde_json::from_slice::<Runs>(&b)) {
            Ok(Ok(r)) => *runs() = r,
            Ok(Err(e)) => log::warn!("preset-runs.json is not readable, starting fresh: {e}"),
            Err(_) => {} // the first time
        }
    }
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(TICK).await;
            tick(&app).await;
        }
    });
}

async fn tick(app: &AppHandle) {
    let (presets, unlocked, hidden) = {
        let st = app.state::<AppState>();
        let hidden = {
            let s = st.settings.lock().unwrap_or_else(PoisonError::into_inner);
            crate::settings::names_hidden(&s)
        };
        let open = guard(&st.vault).is_some();
        (all(&st), open, hidden)
    };
    if presets.is_empty() && runs().is_empty() {
        return;
    }
    let before = runs().clone();
    let acts: Vec<(Preset, Act)> = update(&app.state::<AppState>(), |g| {
        g.retain(|id, _| presets.iter().any(|p| p.id == *id));
        let now = now_wall();
        let act = |p: Preset| {
            let r = g.entry(p.id.clone()).or_default();
            plan(&p.schedule, r, now, unlocked).map(|a| (p, a))
        };
        presets.into_iter().filter_map(act).collect()
    });
    for (p, act) in acts {
        let name = if hidden { "A preset" } else { &p.name };
        match act {
            Act::Stop => {
                log::info!("preset: its stop time is here");
                let h = app.clone();
                let _ = tauri::async_runtime::spawn_blocking(move || stop(&h, &p.id)).await;
            }
            Act::Warn(at) => {
                let late = now_wall() >= at;
                let what = if late { "is due" } else { "starts" };
                let text = format!(
                    "{name} {what} at {}, but RMI is locked. It can start once you unlock it.",
                    time(at)
                );
                crate::watcher::alert::say(app, text);
            }
            Act::Start(w) => {
                if let Some(e) = by_clock(app, &p, w).await {
                    let text = format!("{name} did not start at {}. {e}", time(w.at));
                    crate::watcher::alert::say(app, text);
                }
            }
        }
    }
    if *runs() != before {
        state_changed(app, &["presets"]);
    }
}

/// Returns why it will not start at all.
async fn by_clock(app: &AppHandle, p: &Preset, w: Win) -> Option<String> {
    // The same as a login start: not before the start-up work, not into an update.
    if !crate::shell::may_launch() {
        return None;
    }
    if !crate::automation::relaunch::online().await {
        if let Some(r) = runs().get_mut(&p.id) {
            r.waiting = Some(Why::Offline);
        }
        return None;
    }
    let (h, p2) = (app.clone(), p.clone());
    let done = tauri::async_runtime::spawn_blocking(move || start(&h, &p2, Some(w))).await;
    match done {
        Ok(Ok(())) => log::info!("preset started by its clock"),
        // locked in this very moment: the next look says so
        Ok(Err(e)) if e == LOCKED => {}
        Ok(Err(e)) => {
            log::warn!("preset not started by its clock: {e}");
            update(&app.state::<AppState>(), |g| {
                let r = g.entry(p.id.clone()).or_default();
                (r.seen, r.waiting) = (Some(w.at), None);
                r.miss = Some(Miss {
                    at: w.at,
                    why: Why::Refused,
                    text: Some(e.clone()),
                });
            });
            return Some(e);
        }
        Err(e) => log::error!("preset start: {e}"),
    }
    None
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Missed {
    at: String,
    why: Why,
    text: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    id: String,
    /// This preset started accounts that run now (or are on their way).
    on: bool,
    /// How many of its accounts run, whoever started them.
    up: usize,
    until: Option<String>,
    next: Option<String>,
    waiting: Option<Why>,
    miss: Option<Missed>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    presets: Vec<Row>,
    /// The PC goes to sleep after this many idle minutes; 0: never, null: nobody knows.
    sleep_min: Option<u32>,
}

#[tauri::command]
pub async fn presets_status(app: AppHandle) -> CmdResult<Status> {
    crate::commands::blocking(&app, |st| {
        let presets = all(st);
        // only asked for when there is something to show
        let up = (!presets.is_empty()).then(|| live(st)).flatten();
        let up = up.unwrap_or_default();
        let (g, now) = (runs().clone(), now_wall());
        let row = |p: Preset| {
            let r = g.get(&p.id).cloned().unwrap_or_default();
            let runs = |id: &String| up.contains(id) || st.automation.own_running(id);
            Row {
                on: r.held.iter().any(|h| runs(&h.id)),
                up: p.accounts.iter().filter(|a| up.contains(*a)).count(),
                until: r.until.map(iso),
                next: p.schedule.next(now).map(|w| iso(w.at)),
                waiting: r.waiting,
                miss: r.miss.map(|m| Missed {
                    at: iso(m.at),
                    why: m.why,
                    text: m.text,
                }),
                id: p.id,
            }
        };
        Ok(Status {
            presets: presets.into_iter().map(row).collect(),
            sleep_min: sleep_min(),
        })
    })
    .await
}

fn find(st: &AppState, id: &str) -> CmdResult<Preset> {
    let p = all(st).into_iter().find(|p| p.id == id);
    p.ok_or_else(|| "This preset is gone.".into())
}

#[tauri::command]
pub async fn preset_start(app: AppHandle, id: String) -> CmdResult<()> {
    let h = app.clone();
    let r = tauri::async_runtime::spawn_blocking(move || {
        let p = find(&h.state::<AppState>(), &id)?;
        start(&h, &p, None)
    })
    .await
    .map_err(|e| format!("internal error: {e}"))?;
    state_changed(&app, &["presets"]);
    r
}

#[tauri::command]
pub async fn preset_stop(app: AppHandle, id: String) -> CmdResult<()> {
    let h = app.clone();
    tauri::async_runtime::spawn_blocking(move || stop(&h, &id))
        .await
        .map_err(|e| format!("internal error: {e}"))?;
    state_changed(&app, &["presets"]);
    Ok(())
}

/// The tray's submenu: (menu id, label).
pub fn tray(s: &Value, hide: bool) -> Vec<(String, String)> {
    let p: Vec<Preset> = s
        .get("presets")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    p.into_iter()
        .take(10)
        .enumerate()
        .map(|(i, p)| {
            let name = if hide {
                format!("Preset {}", i + 1)
            } else {
                p.name
            };
            (format!("p:{}", p.id), name)
        })
        .collect()
}

/// Windows: the sleep timer of the power plan in use, for the power it is on now.
#[cfg(windows)]
fn sleep_min() -> Option<u32> {
    use windows_sys::Win32::System::Power::{
        CallNtPowerInformation, SystemPowerPolicyCurrent, SYSTEM_POWER_POLICY,
    };
    // SAFETY: plain data, filled by the call; its size is passed along.
    unsafe {
        let mut p: SYSTEM_POWER_POLICY = std::mem::zeroed();
        let r = CallNtPowerInformation(
            SystemPowerPolicyCurrent,
            std::ptr::null(),
            0,
            (&raw mut p).cast(),
            size_of::<SYSTEM_POWER_POLICY>() as u32,
        );
        (r == 0).then_some(p.IdleTimeout.div_ceil(60))
    }
}

#[cfg(not(windows))]
fn sleep_min() -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wednesday 23 December 2026, `h`:`m` on the wall, `d` days later.
    fn wed(d: i64, h: i64, m: i64) -> i64 {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let t = day.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp();
        t + d * DAY + h * 60 * MIN + m * MIN
    }

    fn sched(days: &[u8], start: &str, stop: Option<&str>) -> Schedule {
        Schedule {
            on: true,
            days: days.to_vec(),
            start: start.into(),
            stop: stop.map(Into::into),
        }
    }

    const ALL: &[u8] = &[0, 1, 2, 3, 4, 5, 6];

    /// Known to the clock since `now`, nothing done yet.
    fn known(s: &Schedule, now: i64) -> Run {
        let mut r = Run::default();
        assert_eq!(plan(s, &mut r, now, true), None, "a new schedule is quiet");
        r
    }

    fn held() -> Vec<Held> {
        vec![Held {
            id: "a".into(),
            tracker: "1".into(),
            user: "u".into(),
        }]
    }

    #[test]
    fn windows_know_days_and_midnight() {
        let s = sched(&[3], "22:00", Some("08:00")); // Wednesday
        let w = s.last(wed(1, 3, 0)).unwrap();
        assert_eq!((w.at, w.end), (wed(0, 22, 0), Some(wed(1, 8, 0))));
        assert_eq!(s.next(wed(1, 3, 0)).unwrap().at, wed(7, 22, 0));
        assert_eq!(s.next(wed(0, 9, 0)).unwrap().at, wed(0, 22, 0));
        assert_eq!(
            sched(&[3], "10:00", Some("12:00")).window(wed(0, 0, 0) / DAY),
            Some(Win {
                at: wed(0, 10, 0),
                end: Some(wed(0, 12, 0))
            })
        );
        assert_eq!(sched(&[], "10:00", None).last(wed(0, 11, 0)), None);
        assert_eq!(iso(wed(0, 22, 5)), "2026-12-23T22:05");
        assert_eq!(time(wed(0, 22, 5)), "10:05 PM");
        for bad in ["24:00", "9:00", "10:60", "1000", "", "-1:00", "+1:00"] {
            assert_eq!(clock(bad), None, "{bad}");
        }
    }

    #[test]
    fn saving_a_preset_after_its_time_starts_nothing() {
        let s = sched(ALL, "22:00", None);
        let mut r = known(&s, wed(0, 22, 5));
        assert_eq!(plan(&s, &mut r, wed(0, 22, 6), true), None);
        let w = Win {
            at: wed(1, 22, 0),
            end: None,
        };
        assert_eq!(
            plan(&s, &mut r, wed(1, 22, 0), true),
            Some(Act::Start(w)),
            "the next evening it does"
        );
        // changed to an hour ago: same rule
        let s = sched(ALL, "21:00", None);
        assert_eq!(plan(&s, &mut r, wed(1, 22, 0), true), None);
        assert_eq!(r.miss, None);
    }

    #[test]
    fn locked_waits_warns_once_and_then_says_so() {
        let s = sched(ALL, "22:00", None);
        let mut r = known(&s, wed(0, 12, 0));
        assert_eq!(plan(&s, &mut r, wed(0, 21, 40), false), None, "too early");
        let warn = Some(Act::Warn(wed(0, 22, 0)));
        assert_eq!(plan(&s, &mut r, wed(0, 21, 51), false), warn);
        assert_eq!(plan(&s, &mut r, wed(0, 21, 52), false), None, "once");
        assert_eq!(plan(&s, &mut r, wed(0, 22, 0), false), None);
        assert_eq!(r.waiting, Some(Why::Locked));
        // unlocked twenty minutes late: it still starts
        let mut late = r.clone();
        assert!(matches!(
            plan(&s, &mut late, wed(0, 22, 20), true),
            Some(Act::Start(_))
        ));
        assert_eq!(plan(&s, &mut r, wed(0, 23, 1), false), None);
        let m = r.miss.clone().unwrap();
        assert_eq!((m.at, m.why), (wed(0, 22, 0), Why::Locked));
        // and it does not start after all, an hour and a bit too late
        assert_eq!(plan(&s, &mut r, wed(0, 23, 2), true), None);
        assert_eq!(r.miss.unwrap().why, Why::Locked);
    }

    #[test]
    fn asleep_or_closed_starts_late_only_while_it_makes_sense() {
        let s = sched(ALL, "22:00", Some("08:00"));
        // back at three in the morning: five hours left
        let mut r = known(&s, wed(0, 12, 0));
        assert!(matches!(
            plan(&s, &mut r, wed(1, 3, 0), true),
            Some(Act::Start(_))
        ));
        // back five minutes before the end
        let mut r = known(&s, wed(0, 12, 0));
        assert_eq!(plan(&s, &mut r, wed(1, 7, 55), true), None);
        assert_eq!(r.miss.unwrap().why, Why::Closed);
    }

    #[test]
    fn stops_on_time_and_not_hours_later() {
        let s = sched(ALL, "22:00", Some("08:00"));
        let mut r = known(&s, wed(0, 12, 0));
        (r.seen, r.until, r.held) = (Some(wed(0, 22, 0)), Some(wed(1, 8, 0)), held());
        assert_eq!(plan(&s, &mut r, wed(1, 7, 59), true), None);
        let mut late = r.clone();
        assert_eq!(plan(&s, &mut r, wed(1, 8, 0), false), Some(Act::Stop));
        // RMI was closed at eight and opens at noon: whoever plays now is left alone
        assert_eq!(plan(&s, &mut late, wed(1, 12, 0), true), None);
        assert!(late.held.is_empty());
        assert_eq!(late.miss.unwrap().why, Why::NotStopped);
    }

    #[test]
    fn a_new_stop_time_counts_for_the_run_that_is_on() {
        let s = sched(ALL, "22:00", Some("08:00"));
        let mut r = known(&s, wed(0, 12, 0));
        (r.seen, r.until, r.held) = (Some(wed(0, 22, 0)), Some(wed(1, 8, 0)), held());
        let earlier = sched(ALL, "22:00", Some("06:00"));
        assert_eq!(plan(&earlier, &mut r, wed(1, 3, 0), true), None);
        assert_eq!(r.until, Some(wed(1, 6, 0)));
        // a stop time that is over already does not pull the plug by surprise
        let past = sched(ALL, "22:00", Some("02:00"));
        assert_eq!(plan(&past, &mut r, wed(1, 3, 0), true), None);
        assert_eq!((r.until, r.held.len()), (None, 1));
    }

    #[test]
    fn clean_mends_what_it_can() {
        let v = clean(&json!([
            { "id": "a", "name": "  Night\n ", "accounts": ["1", "1", ""], "graphics": 40,
              "schedule": { "on": true, "days": [6, 0, 0, 9], "start": "22:00", "stop": "25:00" } },
            { "id": "a", "name": "twin" },
            { "id": "b", "schedule": { "on": true, "days": [1], "start": "soon" } },
            { "id": "c", "schedule": { "on": true, "days": [], "start": "10:00" } },
            { "id": "" }, 7, { "id": "d", "accounts": "x" }
        ]));
        let p: Vec<Preset> = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(
            p.iter().map(|p| &*p.id).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert_eq!((&*p[0].name, &*p[1].name), ("Night", "Preset 2"));
        assert_eq!(p[0].accounts, ["1"]);
        assert_eq!(p[0].graphics, Some(10));
        assert_eq!(p[0].schedule, sched(&[0, 6], "22:00", None));
        assert!(!p[1].schedule.on && !p[2].schedule.on);
        assert_eq!(clean(&v), v, "cleaning twice changes nothing");
        assert_eq!(clean(&json!({ "a": 1 })), json!([]));
    }

    #[test]
    fn the_run_file_keeps_no_names() {
        let r = Run {
            held: held(),
            ..Default::default()
        };
        assert!(!json!(r).to_string().contains("\"u\""));
    }

    #[test]
    fn tray_hides_names_when_asked() {
        let s = json!({ "presets": [{ "id": "x", "name": "Night" }] });
        assert_eq!(tray(&s, false), [("p:x".into(), "Night".into())]);
        assert_eq!(tray(&s, true), [("p:x".into(), "Preset 1".into())]);
    }

    #[cfg(windows)]
    #[test]
    fn windows_answers_about_sleep() {
        assert!(sleep_min().is_some());
    }
}
