//! Auto-relaunch (spec §9.2). `Engine` is the pure decision core (no I/O, explicit `now`);
//! `Loop` is the app loop that feeds it hub/process/presence observations and launches.
//! Closes RMI makes itself (client helpers, replace-previous, server stop / token
//! regenerate) never relaunch: the close is final (docs/DECISIONS.md).
//! Watcher closes (M9) are not ours in that sense (spec §13: a watcher close counts as a
//! disconnect): the process poll sees the tracked client gone and sets `Obs::exited`,
//! which relaunches. Except a watcher auto reconnect close: the watcher relaunches that
//! one itself, so it calls `Engine::quiet` first (no double launch).

use super::backend::bar_of;
use super::clients::{self, Rules, Seen};
use super::LaunchReq;
use crate::accounts::PresenceState;
use crate::commands::{guard, LOCKED, WAS_LOCKED};
use crate::launch::launcher::{batch_status, start_batch, Host};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{LazyLock, PoisonError};
use tokio::time::{Duration, Instant};

/// Stop relaunching an account after this many relaunches inside `COOLDOWN_WINDOW`.
pub const COOLDOWN_MAX: usize = 5;
pub const COOLDOWN_WINDOW: Duration = Duration::from_secs(600);
/// `relaunch.defaultDelaySec` nobody changed. It is there for a socket that only dropped (a
/// teleport drops it too); a client known to be gone comes back sooner (`Engine::tick`).
const DEFAULT_DELAY: u64 = 60;

/// One account's relaunch config (hub `relaunch` object, `seconds` = delay).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cfg {
    pub enabled: bool,
    pub delay: Duration,
    pub place_id: Option<u64>,
    pub job_id: Option<String>,
}

impl Cfg {
    /// From the hub's `relaunch` value; a missing/invalid `seconds` uses `default_delay`.
    pub fn from_value(v: &Value, default_delay: u64) -> Self {
        Cfg {
            enabled: v["enabled"] == Value::Bool(true),
            delay: Duration::from_secs(
                v["seconds"]
                    .as_u64()
                    .map_or(default_delay, |s| s.min(86_400)),
            ),
            place_id: v["placeId"]
                .as_u64()
                .or_else(|| v["placeId"].as_str().and_then(|s| s.trim().parse().ok())),
            job_id: v["jobId"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        }
    }
}

/// What the loop saw for one account this tick.
#[derive(Clone, Debug, Default)]
pub struct Obs {
    pub account: String,
    pub cfg: Cfg,
    /// Socket connected (or, with `relaunch.usePresence`, presence in game).
    pub up: bool,
    /// Its tracked client process was running and now is not, or the watcher just read in its
    /// log that it lost its server.
    pub exited: bool,
    /// No client of it runs, as of the last process poll, or only one that lost its server.
    pub gone: bool,
    /// An RMI launch of it is running or just ended (its own close is not a crash).
    pub own: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Launch {
        account: String,
        place_id: Option<u64>,
        job_id: Option<String>,
    },
    Note {
        account: String,
        text: String,
    },
}

#[derive(Default)]
struct St {
    prev_up: Option<bool>,
    /// `Obs::own` last tick: its rise clears `quiet`.
    prev_own: bool,
    /// Its client ran at some point while `Obs::own`.
    own_ran: bool,
    prev_enabled: bool,
    /// Due time; `true` = a re-arm after our failed relaunch (the batch's own-launch
    /// grace must not cancel it). One field, so clearing the pending clears both.
    pending: Option<(Instant, bool)>,
    history: VecDeque<Instant>,
    last: Option<Instant>,
    count: u32,
    stopped: bool,
    /// RMI closed this client itself: no trigger until it is up again (or RMI launches it).
    quiet: bool,
    /// `unquiet`: the watcher gave up its reconnect; arm once if still down (not own).
    handback: bool,
    /// Our relaunch is running: `(launch_id, history_ts)`; cleared by `finished`/`retry`/`reset`.
    inflight: Option<(u64, Instant)>,
}

impl St {
    /// How long a drop waits. A client `known` to be gone comes back at once, then 15 s later
    /// for each relaunch in the last minutes. A delay the owner picked always holds.
    fn wait(&self, now: Instant, delay: Duration, known: bool) -> Duration {
        if !known || delay != Duration::from_secs(DEFAULT_DELAY) {
            return delay;
        }
        let recent = |t: &&Instant| **t + COOLDOWN_WINDOW > now;
        let n = self.history.iter().filter(recent).count() as u32;
        delay.min(Duration::from_secs(15) * n)
    }
}

#[derive(Default)]
pub struct Engine {
    st: HashMap<String, St>,
    last_launch: Option<Instant>,
    /// Bumped by `reset`: a relaunch started before it never launches or re-arms after.
    epoch: u64,
    /// Monotonic launch id so stale `finished`/`retry` calls cannot touch a newer launch.
    next_id: u64,
}

fn k(account: &str) -> String {
    account.trim().to_lowercase()
}

fn note(out: &mut Vec<Act>, a: &str, t: &str) {
    out.push(Act::Note {
        account: a.into(),
        text: t.into(),
    })
}

impl Engine {
    /// Feed one tick. At most one `Launch` per call, `spacing` apart globally.
    pub fn tick(&mut self, now: Instant, obs: &[Obs], spacing: Duration) -> Vec<Act> {
        let mut out = vec![];
        for o in obs {
            let s = self.st.entry(k(&o.account)).or_default();
            s.prev_enabled = o.cfg.enabled;
            let (fell, rose) = (
                s.prev_up == Some(true) && !o.up,
                s.prev_up == Some(false) && o.up,
            );
            // Up again, also when the edge was forgotten by `reset` (no "rise" then). Or a
            // new RMI launch of it started (e.g. the watcher's reconnect): its client is
            // watched again. Only the start: a close during that launch stays quiet.
            if (o.up && s.prev_up != Some(true)) || (o.own && !s.prev_own) {
                s.quiet = false;
            }
            // It crashed right after our own launch: that exit was ours to ignore then, but
            // nothing else would ever bring it back.
            let died = s.prev_own && !o.own && s.own_ran && o.gone && !o.up;
            s.own_ran = o.own && (s.own_ran || !o.gone);
            s.prev_own = o.own;
            if o.up {
                s.handback = false;
            }
            s.prev_up = Some(o.up);
            if !o.cfg.enabled {
                s.pending = None;
                s.handback = false;
            } else if rose {
                if s.pending.take().is_some() {
                    note(&mut out, &o.account, "Reconnected; relaunch cancelled");
                }
            } else if o.own {
                if s.pending.is_some_and(|p| !p.1) {
                    s.pending = None;
                    note(
                        &mut out,
                        &o.account,
                        "Launched from RMI; relaunch cancelled",
                    );
                }
            } else if (fell || o.exited || died || s.handback)
                && !s.stopped
                && !s.quiet
                && s.inflight.is_none()
            {
                let known = o.exited || died;
                let wait = s.wait(now, o.cfg.delay, known);
                // A drop seen first by its socket: the exit that follows brings it forward.
                if s.pending.is_none_or(|(at, re)| !re && now + wait < at) {
                    s.handback = false;
                    s.pending = Some((now + wait, false));
                    let why = if known {
                        "Client exited"
                    } else {
                        "Disconnected"
                    };
                    let msg = match wait.as_secs() {
                        0 => format!("{why}; relaunching now"),
                        n => format!("{why}; relaunching in {n} s"),
                    };
                    note(&mut out, &o.account, &msg);
                }
            }
        }
        let mut due: Vec<(Instant, &Obs)> = obs
            .iter()
            .filter_map(|o| Some((self.st[&k(&o.account)].pending?.0, o)))
            .filter(|(p, _)| *p <= now)
            .collect();
        due.sort_by(|a, b| (a.0, &a.1.account).cmp(&(b.0, &b.1.account)));
        if self.last_launch.is_some_and(|l| now < l + spacing) {
            return out;
        }
        for (_, o) in due {
            let s = self.st.get_mut(&k(&o.account)).unwrap();
            s.pending = None;
            while s
                .history
                .front()
                .is_some_and(|t| *t + COOLDOWN_WINDOW <= now)
            {
                s.history.pop_front();
            }
            if s.history.len() >= COOLDOWN_MAX {
                s.stopped = true;
                let msg = format!(
                    "Stopped auto-relaunch: {COOLDOWN_MAX} relaunches in {} min. Turn it off and on to resume.",
                    COOLDOWN_WINDOW.as_secs() / 60
                );
                log::warn!("relaunch {:?}: {msg}", o.account);
                note(&mut out, &o.account, &msg);
                continue;
            }
            self.next_id += 1;
            let launch_id = self.next_id;
            s.history.push_back(now);
            s.last = Some(now);
            s.count += 1;
            s.inflight = Some((launch_id, now));
            self.last_launch = Some(now);
            out.push(Act::Launch {
                account: o.account.clone(),
                place_id: o.cfg.place_id,
                job_id: o.cfg.job_id.clone(),
            });
            break;
        }
        out
    }

    /// Vault locked: due relaunches are dropped (with a note); nothing else changes.
    pub fn locked(&mut self, now: Instant) -> Vec<Act> {
        let mut out = vec![];
        for (a, s) in &mut self.st {
            if s.pending.is_some_and(|p| p.0 <= now) {
                s.pending = None;
                note(&mut out, a, "Vault locked; relaunch skipped");
            }
        }
        out
    }

    /// RMI closed this account's client itself: final, no relaunch until it is up again.
    pub fn quiet(&mut self, account: &str) {
        let s = self.st.entry(k(account)).or_default();
        s.quiet = true;
        s.pending = None;
    }

    /// The watcher's reconnect after `quiet` gave up or failed: auto-relaunch owns the
    /// account again and relaunches it if it is still down. Also when `quiet` is already
    /// clear: the reconnect's own launch start clears it, and that batch may launch nothing.
    /// `tick` still arms only while the account is down and not in an RMI launch.
    pub fn unquiet(&mut self, account: &str) {
        if let Some(s) = self.st.get_mut(&k(account)) {
            s.quiet = false;
            s.handback = true;
        }
    }

    /// The account's relaunch toggle went off → on: clear the cooldown stop. Returns
    /// whether that changed anything.
    pub fn resume(&mut self, account: &str) -> bool {
        let Some(s) = self.st.get_mut(&k(account)) else {
            return false;
        };
        let was = s.stopped;
        s.stopped = false;
        s.history.clear();
        was
    }

    /// Whether `account` was up at the last tick.
    fn was_up(&self, account: &str) -> bool {
        self.st
            .get(&k(account))
            .is_some_and(|s| s.prev_up == Some(true))
    }

    /// Current epoch; hand it back to `finished`/`retry`.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Current in-flight launch id for `account`, if any.
    pub fn inflight_id(&self, account: &str) -> Option<u64> {
        self.st.get(&k(account))?.inflight.map(|(id, _)| id)
    }

    /// Our relaunch batch ended. `rearm` = it failed: try again after that delay (counted).
    /// Ignored after a `reset` since it started.
    pub fn finished(&mut self, account: &str, now: Instant, rearm: Option<Duration>, epoch: u64) {
        self.finished_id(account, now, rearm, epoch, None);
    }

    pub fn finished_id(
        &mut self,
        account: &str,
        now: Instant,
        rearm: Option<Duration>,
        epoch: u64,
        launch_id: Option<u64>,
    ) {
        let cur = self.epoch == epoch;
        if let Some(s) = self.st.get_mut(&k(account)) {
            let mine = match launch_id {
                Some(id) => s.inflight.is_some_and(|(cur_id, _)| cur_id == id),
                None => cur,
            };
            if mine {
                s.inflight = None;
            }
            if let Some(d) = rearm.filter(|_| cur && mine && s.prev_enabled && !s.stopped) {
                s.pending = Some((now + d, true));
            }
        }
    }

    /// Launch was not attempted (offline, unknown account): undo its count; `delay` = try
    /// again after it (not after a `reset` since it started).
    /// Returns whether it re-armed.
    pub fn retry(
        &mut self,
        account: &str,
        now: Instant,
        delay: Option<Duration>,
        epoch: u64,
    ) -> bool {
        self.retry_id(account, now, delay, epoch, None)
    }

    pub fn retry_id(
        &mut self,
        account: &str,
        now: Instant,
        delay: Option<Duration>,
        epoch: u64,
        launch_id: Option<u64>,
    ) -> bool {
        let cur = self.epoch == epoch;
        let Some(s) = self.st.get_mut(&k(account)) else {
            return false;
        };
        let matched = match launch_id {
            Some(id) => s.inflight.filter(|(cur_id, _)| *cur_id == id),
            None if cur => s.inflight,
            None => None,
        };
        if let Some((_, ts)) = matched {
            s.inflight = None;
            if let Some(pos) = s.history.iter().rposition(|t| *t == ts) {
                s.history.remove(pos);
            }
            s.count = s.count.saturating_sub(1);
        } else if launch_id.is_some() || !cur {
            return false;
        }
        let d = delay.filter(|_| cur && s.prev_enabled && !s.stopped);
        if let Some(d) = d {
            s.pending = Some((now + d, false));
        }
        d.is_some()
    }

    /// Forget edges and pending relaunches (server stop, token regenerate, automation
    /// toggled): what follows is not a fall. Counts and cooldowns stay. Relaunches already
    /// spawned neither launch nor re-arm after this (`epoch`).
    pub fn reset(&mut self) {
        self.epoch += 1;
        for s in self.st.values_mut() {
            s.prev_up = None;
            s.pending = None;
            s.inflight = None;
        }
    }

    /// `{pendingAt, lastRelaunch, count, stopped, launching}`; times are unix ms.
    pub fn status(&self, account: &str, now: Instant, now_ms: i64) -> Value {
        let Some(s) = self.st.get(&k(account)) else {
            return json!({ "pendingAt": null, "lastRelaunch": null, "count": 0, "stopped": false, "launching": false });
        };
        let ms = |t: Instant| {
            let d = |a: Instant, b: Instant| a.saturating_duration_since(b).as_millis() as i64;
            now_ms + d(t, now) - d(now, t)
        };
        json!({
            "pendingAt": s.pending.map(|p| ms(p.0)),
            "lastRelaunch": s.last.map(ms),
            "count": s.count,
            "stopped": s.stopped,
            "launching": s.inflight.is_some(),
        })
    }
}

// ---- App loop ----------------------------------------------------------------------------

/// Process poll / helper cadence, in loop ticks (1 s each). One look at the processes is cheap
/// on Windows, so an exit is seen at once there.
const POLL_EVERY: u64 = if cfg!(windows) { 1 } else { 5 };
/// Offline: ask again after this long, however long the relaunch delay is.
const OFFLINE_RETRY: Duration = Duration::from_secs(5);
/// Stop following a relaunch batch after this long (counts as failed).
const FOLLOW_MAX: Duration = Duration::from_secs(600);

/// Any HTTP answer from roblox.com within 5 s counts as online. The app has no proxy
/// setting, so a plain client matches how the Roblox client itself connects. One question at
/// a time, its answer good for a second: accounts that drop together ask once.
pub(crate) async fn online() -> bool {
    static LAST: tokio::sync::Mutex<Option<(Instant, bool)>> = tokio::sync::Mutex::const_new(None);
    let mut last = LAST.lock().await;
    if let Some((_, up)) = last.filter(|(t, _)| t.elapsed() < Duration::from_secs(1)) {
        return up;
    }
    let up = ask_roblox().await;
    *last = Some((Instant::now(), up));
    up
}

async fn ask_roblox() -> bool {
    static C: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .ok()
    });
    match C.as_ref() {
        Some(c) => c.head("https://www.roblox.com").send().await.is_ok(),
        None => false,
    }
}

fn num(s: &Value, p: &str, d: u64) -> u64 {
    s.pointer(p).and_then(Value::as_u64).unwrap_or(d)
}

/// A relaunch to run: hub account name, saved account id, target, retry delay.
#[derive(Debug)]
struct Relaunch {
    account: String,
    id: String,
    place_id: Option<u64>,
    job_id: Option<String>,
    delay: Duration,
    check: bool,
    /// Engine epoch when it was decided (`Engine::reset` cancels it).
    epoch: u64,
    /// Unique launch id inside `Engine` so stale tasks never clear a newer relaunch.
    launch_id: u64,
}

#[derive(Default)]
struct Loop {
    n: u64,
    /// Automation was on / servers were up at the last tick.
    active: bool,
    serving: bool,
    /// Trackers whose client was running at the last poll.
    had: HashSet<String>,
    /// Accounts whose client had lost its server at the last tick (`Watcher::lost`).
    lost: HashSet<String>,
    seen: HashMap<u32, Seen>,
    global_since: Option<Instant>,
    last_min: Option<Instant>,
    /// Helper-close survivors: pid -> when the close failed (retried after a back-off).
    failed: HashMap<u32, Instant>,
}

/// Back-off before a helper close survivor is tried again (as the watcher's).
const RETRY_FAILED_CLOSE: Duration = Duration::from_secs(60);

/// True when the relaunch / client-helper loop has no active work and can park on `relaunch_wake`.
fn should_park(enabled: bool, serving: bool, helpers_on: bool, unlocked: bool) -> bool {
    !enabled || (!serving && !helpers_on) || (!serving && !unlocked)
}

/// Start the 1 s relaunch + helper loop (runs for the app's lifetime; parks with zero wakeups
/// while automation is off, or while neither servers nor client helpers are active).
pub fn spawn<H: Host>(h: H) {
    tauri::async_runtime::spawn(run(h));
}

async fn run<H: Host>(h: H) {
    let h2 = h.clone();
    let helpers =
        tokio::task::spawn_blocking(move || h2.st().platform.capabilities().client_helpers)
            .await
            .unwrap_or(false);
    let mut l = Loop::default();
    let mut serving = false;
    let wake = h.st().automation.relaunch_wake.clone();
    loop {
        let notified = wake.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        let up = h.st().automation.serving();
        serving = up.unwrap_or(serving);
        for r in l.step(&h, helpers, serving).await {
            tokio::spawn(relaunch(h.clone(), r));
        }

        // Busy starting or stopping (`None`): its wake may be spent already, so never park then.
        let park = up.is_some() && {
            let st = h.st();
            let (enabled, helpers_on) = {
                let g = st.settings.lock().unwrap_or_else(PoisonError::into_inner);
                (
                    g.pointer("/automation/enabled") == Some(&Value::Bool(true)),
                    helpers && any_client_helper_enabled(&g),
                )
            };
            let unlocked = guard(&st.vault).is_some();
            should_park(enabled, serving, helpers_on, unlocked)
        };
        if park {
            notified.await;
        } else {
            tokio::select! {
                _ = notified => {}
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
            }
        }
    }
}

/// Clears the relaunch's in-flight mark on drop (also if the task panics); `rearm` set =
/// it failed, try again after that delay.
struct Fin<'a> {
    auto: &'a super::Automation,
    account: &'a str,
    rearm: Option<Duration>,
    epoch: u64,
    launch_id: u64,
    done: bool,
}

impl Drop for Fin<'_> {
    fn drop(&mut self) {
        if !self.done {
            let mut e = self
                .auto
                .relaunch
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            e.finished_id(
                self.account,
                Instant::now(),
                self.rearm,
                self.epoch,
                Some(self.launch_id),
            );
            drop(e);
        }
        // "Launching" ends now: refresh the snapshot (not only via an earlier note).
        self.auto.ctx.hub.touch(self.account);
    }
}

/// Launch, then follow the batch to its end: success clears the in-flight mark, failure
/// re-arms (counts toward the cooldown) and posts why. A reset since it was decided
/// (server stop, token regenerate) cancels it before launch and drops its re-arm.
async fn relaunch<H: Host>(h: H, r: Relaunch) {
    use crate::launch::launcher::{AT_CHECK, FRIEND_PAUSED, HANDED_OVER};
    let auto = &h.st().automation;
    let eng = || auto.relaunch.lock().unwrap_or_else(PoisonError::into_inner);
    let hub = &auto.ctx.hub;
    let mut fin = Fin {
        auto,
        account: &r.account,
        rearm: None,
        epoch: r.epoch,
        launch_id: r.launch_id,
        done: false,
    };
    if r.check && !online().await {
        let wait = r.delay.min(OFFLINE_RETRY);
        let rearmed = eng().retry_id(
            &r.account,
            Instant::now(),
            Some(wait),
            r.epoch,
            Some(r.launch_id),
        );
        fin.done = true;
        if rearmed {
            let msg = format!("Offline; retrying in {} s", wait.as_secs());
            hub.note(&r.account, "warn", &msg);
        }
        return;
    }
    let req = LaunchReq {
        place_id: r.place_id,
        job_id: r.job_id,
        ..Default::default()
    };
    let (uid, private) = guard(&h.st().vault)
        .as_ref()
        .and_then(|v| {
            let a = v.payload().accounts.iter().find(|a| a.id == r.id)?;
            Some((a.user_id, a.last_private.clone()))
        })
        .unwrap_or_default();
    // It played on a private server of that game: back to that one.
    let private = private.filter(|l| {
        use crate::launch::dest::{parse_destination, Destination};
        let Some(Destination::Private { place_id, .. }) = parse_destination(l) else {
            return false;
        };
        req.job_id.is_none() && req.place_id.is_none_or(|p| p == place_id)
    });
    let (bar, given) = private.map_or_else(|| bar_of(&req), crate::launch::private::bar);
    // A paired computer reports it running (a plain Play there, no hand-over here): starting it
    // here would kick that session. Read before the engine lock.
    let elsewhere = {
        uid.is_some_and(|u| {
            h.st()
                .remote
                .running_elsewhere()
                .iter()
                .any(|(i, _)| *i == u)
        })
    };
    // Verify epoch and backstops under the engine lock, then release it BEFORE running
    // blocking OS/subprocess work in `start_batch`.
    {
        let mut e = eng();
        if e.epoch() != r.epoch
            || elsewhere
            || h.st().automation.own_running(&r.id)
            || h.st().automation.handed_over(&r.id)
            || guard(&h.st().vault)
                .as_ref()
                .is_some_and(|v| crate::accounts::friend_paused(v.payload(), &r.id))
        {
            e.retry_id(&r.account, Instant::now(), None, r.epoch, Some(r.launch_id));
            fin.done = true;
            return;
        }
    }
    h.st().watcher.dropped(&r.id);
    let (h2, id2) = (h.clone(), r.id.clone());
    let started =
        tokio::task::spawn_blocking(move || start_batch(&h2, vec![id2], bar, given, false))
            .await
            .map_err(|e| format!("internal error: {e}"))
            .and_then(|res| res);
    // Locked: the account id in the log, never the username (locked state logs no usernames).
    let who = || {
        if guard(&h.st().vault).is_some() {
            r.account.clone()
        } else {
            format!("id {}", r.id)
        }
    };
    let why = match started {
        Err(e) if e == LOCKED || e == WAS_LOCKED => {
            eng().retry_id(&r.account, Instant::now(), None, r.epoch, Some(r.launch_id));
            fin.done = true;
            hub.note(&r.account, "relaunch", "Vault locked; relaunch skipped");
            return;
        }
        Err(e) if e == FRIEND_PAUSED || e == HANDED_OVER => {
            eng().retry_id(&r.account, Instant::now(), None, r.epoch, Some(r.launch_id));
            fin.done = true;
            return;
        }
        // Not a failure: `step` waits while the check lasts, and one that is over (its window
        // was closed) is gone from the watcher in a moment.
        Err(e) if e == AT_CHECK => {
            let soon = Some(Duration::from_secs(1));
            eng().retry_id(&r.account, Instant::now(), soon, r.epoch, Some(r.launch_id));
            fin.done = true;
            return;
        }
        Err(e) => e,
        Ok(b) => {
            log::info!("relaunch {:?}: launch {b}", who());
            hub.note(&r.account, "relaunch", "Relaunching");
            let end = Instant::now() + FOLLOW_MAX;
            let done = loop {
                match batch_status(&b) {
                    Some(v) if v["done"] == true => break Some(v),
                    None => break None,
                    _ if Instant::now() >= end => break None,
                    _ => tokio::time::sleep(Duration::from_secs(1)).await,
                }
            };
            match done {
                Some(v) if v["launched"].as_u64().unwrap_or(0) > 0 => {
                    hub.note(&r.account, "relaunch", "Relaunched");
                    return;
                }
                Some(v) if v["cancelled"].as_u64().unwrap_or(0) > 0 => {
                    // Vault lock, friend pause, or hand-over cancelled the batch: never burn cooldown.
                    eng().retry_id(&r.account, Instant::now(), None, r.epoch, Some(r.launch_id));
                    fin.done = true;
                    if guard(&h.st().vault).is_none() {
                        hub.note(&r.account, "relaunch", "Vault locked; relaunch skipped");
                    }
                    return;
                }
                Some(v) => v["message"]
                    .as_str()
                    .or(v["state"].as_str())
                    .unwrap_or("launch failed")
                    .to_owned(),
                None => {
                    // Evicted or still running after FOLLOW_MAX: it may yet launch, so a
                    // re-arm could launch twice. The next exit/disconnect re-triggers.
                    log::warn!("relaunch {:?}: launch status lost", who());
                    let t = "Relaunch status lost; not retried";
                    hub.note(&r.account, "warn", t);
                    return;
                }
            }
        }
    };
    fin.rearm = Some(r.delay);
    log::warn!("relaunch {:?} failed: {why}", who());
    let msg = format!(
        "Relaunch failed: {why}; retrying in {} s",
        r.delay.as_secs()
    );
    hub.note(&r.account, "error", &msg);
}

/// Scalar settings needed by one relaunch/helper tick (avoids cloning the whole settings JSON tree).
struct StepSettings {
    any_helper: bool,
    minimize_every_sec: u64,
    close_after_min: u64,
    close_global: bool,
    max_instances: usize,
    use_presence: bool,
    default_delay: u64,
    spacing_sec: u64,
    check_internet: bool,
}

impl StepSettings {
    fn from_value(s: &Value) -> Self {
        let minimize_every_sec = num(s, "/clients/minimizeEverySec", 0);
        let close_after_min = num(s, "/clients/closeAfterMin", 0);
        let max_instances = num(s, "/clients/maxInstances", 0) as usize;
        Self {
            any_helper: minimize_every_sec > 0 || close_after_min > 0 || max_instances > 0,
            minimize_every_sec,
            close_after_min,
            close_global: s.pointer("/clients/closeScope").and_then(Value::as_str)
                == Some("global"),
            max_instances,
            use_presence: s.pointer("/relaunch/usePresence") == Some(&Value::Bool(true))
                && s.pointer("/presence/enabled") != Some(&Value::Bool(false)),
            default_delay: num(s, "/relaunch/defaultDelaySec", DEFAULT_DELAY),
            spacing_sec: num(s, "/relaunch/spacingSec", 0),
            check_internet: s.pointer("/relaunch/checkInternet") != Some(&Value::Bool(false)),
        }
    }
}

fn any_client_helper_enabled(s: &Value) -> bool {
    num(s, "/clients/minimizeEverySec", 0) > 0
        || num(s, "/clients/closeAfterMin", 0) > 0
        || num(s, "/clients/maxInstances", 0) > 0
}

fn parse_place_id(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        .filter(|&p| p > 0)
}

impl Loop {
    /// One 1 s tick. Returns the relaunches to start.
    async fn step<H: Host>(&mut self, h: &H, helpers: bool, serving: bool) -> Vec<Relaunch> {
        let st = h.st();
        let auto = &st.automation;
        let eng = || auto.relaunch.lock().unwrap_or_else(PoisonError::into_inner);
        // Extract only scalar settings needed for this tick without cloning the full JSON tree.
        let cfg = {
            let g = st.settings.lock().unwrap_or_else(PoisonError::into_inner);
            if g.pointer("/automation/enabled") != Some(&Value::Bool(true)) {
                drop(g);
                if self.active {
                    *self = Loop::default();
                    eng().reset();
                    auto.ctx.hub.touch_all();
                }
                return vec![];
            }
            StepSettings::from_value(&g)
        };
        self.active = true;
        // Toggles turned off → on since the last tick (any path, even while it slept).
        for a in auto.ctx.hub.take_reenabled() {
            if eng().resume(&a) {
                auto.ctx.hub.touch(&a);
            }
        }
        if self.serving && !serving {
            eng().reset();
            auto.ctx.hub.touch_all();
        }
        self.serving = serving;
        let now = Instant::now();
        let need_poll = serving || (helpers && cfg.any_helper);
        if !need_poll {
            self.had.clear();
            self.seen.clear();
            self.global_since = None;
            self.n += 1;
            return vec![];
        }
        // Only an account with auto-relaunch on, or a client helper, wants to know what runs.
        let wanted = (helpers && cfg.any_helper) || auto.ctx.hub.any_relaunch();
        if !wanted {
            self.had.clear();
        }
        let poll_now = wanted && self.n.is_multiple_of(POLL_EVERY);
        // (username, id, trackerId, friendPaused) of every saved account.
        let accts: Vec<(String, String, String, bool)> = {
            let g = guard(&st.vault);
            match g.as_ref() {
                Some(v) => v
                    .payload()
                    .accounts
                    .iter()
                    .map(|a| {
                        let (u, i, t) = (a.username.clone(), a.id.clone(), a.tracker_id.clone());
                        (u, i, t, a.friend_paused)
                    })
                    .collect(),
                None => {
                    drop(g);
                    // Frozen while locked: no polls, helper timers or edges; only due
                    // relaunches are skipped.
                    if serving {
                        for a in eng().locked(now) {
                            if let Act::Note { account, text } = a {
                                auto.ctx.hub.note(&account, "relaunch", &text);
                            }
                        }
                    }
                    return vec![];
                }
            }
        };
        let mut exited = HashSet::new();
        if poll_now {
            let trackers: Vec<String> = accts.iter().map(|a| a.2.clone()).collect();
            let h2 = h.clone();
            let live =
                tokio::task::spawn_blocking(move || h2.st().platform.tracked_clients(&trackers))
                    .await
                    .ok()
                    .flatten();
            // Unreadable process list: unknown, not "all exited"; keep `had` for the next poll.
            if let Some(live) = live {
                let alive: HashSet<String> = live.iter().map(|(_, t)| t.clone()).collect();
                exited = self.had.difference(&alive).cloned().collect();
                self.had = alive;
                if helpers {
                    self.helpers(h, &cfg, &live, &accts, now).await;
                }
            }
        }
        self.n += 1;
        if !serving {
            return vec![];
        }

        let lost = st.watcher.lost();
        let dropped: HashSet<String> = lost.difference(&self.lost).cloned().collect();
        self.lost = lost;

        // Presence switched off empties the presence map: fall back to the socket, else
        // every account would look disconnected.
        let presence = if cfg.use_presence {
            Some(
                st.accounts
                    .presence
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone(),
            )
        } else {
            None
        };
        let default_delay = cfg.default_delay;
        let by_name: HashMap<String, usize> = accts
            .iter()
            .enumerate()
            .map(|(i, a)| (a.0.to_ascii_lowercase(), i))
            .collect();
        let find = |name: &str| by_name.get(&name.to_ascii_lowercase()).map(|&i| &accts[i]);
        let spacing = Duration::from_secs(cfg.spacing_sec);
        // Engine lock spans the hub read: a stop/regenerate either precedes it or resets.
        let mut e = eng();
        let (view, moved) = auto.ctx.hub.relaunch_view();
        // Re-keyed by `hello`: the client lives on under its new name, not a fall.
        for a in &moved {
            e.quiet(a);
        }
        let mut obs: Vec<Obs> = view
            .into_iter()
            .map(|(account, connected, r, hub_place)| {
                let mut cfg = Cfg::from_value(&r, default_delay);
                if cfg.place_id.is_none() {
                    // Fall back to the place the script last reported (no job: it may be gone).
                    cfg.place_id = hub_place.as_ref().and_then(parse_place_id);
                }
                let acct = find(&account);
                // A friend disconnected it, or another computer runs it: never relaunch (cfg
                // off clears any pending, so no countdown is promised).
                if acct.is_some_and(|a| a.3 || auto.handed_over(&a.1)) {
                    cfg.enabled = false;
                }
                let up = if let Some(ref presence) = presence {
                    // No entry = not asked yet (a lock empties the map; the first answer after
                    // it can take a while or fail): keep the last state, that is not a fall.
                    acct.is_some_and(|a| {
                        presence.get(&a.1).map_or_else(
                            || e.was_up(&account),
                            |p| p.state == PresenceState::InGame,
                        )
                    })
                } else {
                    connected
                };
                Obs {
                    exited: acct.is_some_and(|a| exited.contains(&a.2) || dropped.contains(&a.1)),
                    gone: acct
                        .is_some_and(|a| !self.had.contains(&a.2) || self.lost.contains(&a.1)),
                    own: acct.is_some_and(|a| auto.own_busy(&a.1)),
                    account,
                    cfg,
                    up,
                }
            })
            .collect();
        // At Roblox's bot check: nothing is decided until the person has answered it.
        let id = |o: &Obs| find(&o.account).is_some_and(|a| st.watcher.at_check(&a.1));
        obs.retain(|o| o.exited || !id(o));
        let acts = e.tick(now, &obs, spacing);
        let check = cfg.check_internet;
        let mut out = vec![];
        let mut notes = vec![];
        for a in acts {
            match a {
                Act::Note { account, text } => notes.push((account, "relaunch", text)),
                Act::Launch {
                    account,
                    place_id,
                    job_id,
                } => {
                    let launch_id = e.inflight_id(&account).unwrap_or(0);
                    match find(&account) {
                        None => {
                            let ep = e.epoch();
                            e.retry_id(&account, now, None, ep, Some(launch_id)); // not a relaunch: uncounted
                            let t = "No saved account with this name; not relaunched";
                            notes.push((account, "warn", t.into()));
                        }
                        Some(a) => out.push(Relaunch {
                            id: a.1.clone(),
                            delay: obs
                                .iter()
                                .find(|o| o.account == account)
                                .map_or(Duration::from_secs(default_delay), |o| o.cfg.delay),
                            account,
                            place_id,
                            job_id,
                            check,
                            epoch: e.epoch(),
                            launch_id,
                        }),
                    }
                }
            }
        }
        drop(e);
        for (account, level, text) in notes {
            log::info!("relaunch {account:?}: {text}");
            auto.ctx.hub.note(&account, level, &text);
        }
        out
    }

    /// Minimize / close RMI-launched clients per `clients.*`. Only tracker-id clients are
    /// in `live`, so nothing else is touched. A helper close is final (no relaunch). One at
    /// Roblox's bot check is left alone: the person answers it.
    async fn helpers<H: Host>(
        &mut self,
        h: &H,
        cfg: &StepSettings,
        live: &[(u32, String)],
        accts: &[(String, String, String, bool)],
        now: Instant,
    ) {
        clients::update(&mut self.seen, live, now);
        if self.seen.is_empty() {
            self.global_since = None;
            return;
        }
        let global_since = *self.global_since.get_or_insert(now);
        let checking = h.st().watcher.checking_pids();
        let every = cfg.minimize_every_sec;
        if every > 0
            && self
                .last_min
                .is_none_or(|t| now >= t + Duration::from_secs(every))
        {
            self.last_min = Some(now);
            let c: Vec<(u32, String)> = self
                .seen
                .iter()
                .filter(|(p, _)| !checking.contains(p))
                .map(|(p, x)| (*p, x.tracker.clone()))
                .collect();
            let h = h.clone();
            let _ = tokio::task::spawn_blocking(move || h.st().platform.minimize(&c)).await;
        }
        let mins = cfg.close_after_min;
        let r = Rules {
            close_after: (mins > 0).then(|| Duration::from_secs(mins * 60)),
            global: cfg.close_global,
            max: cfg.max_instances,
        };
        self.failed.retain(|p, _| self.seen.contains_key(p));
        let mut close = clients::to_close(&self.seen, r, global_since, now);
        close.retain(|c| {
            !checking.contains(&c.0)
                && self
                    .failed
                    .get(&c.0)
                    .is_none_or(|t| now >= *t + RETRY_FAILED_CLOSE)
        });
        let global_due = r.global && r.close_after.is_some_and(|d| global_since + d <= now);
        if close.is_empty() {
            if global_due && self.failed.is_empty() {
                self.global_since = Some(now);
            }
            return;
        }
        // Forget them now so the next poll does not close them twice while they exit.
        let stash: Vec<(u32, clients::Seen)> = close
            .iter()
            .filter_map(|c| self.seen.remove(&c.0).map(|x| (c.0, x)))
            .collect();
        // Quiet only accounts left with no client: an account's exit fires only then.
        let quieted: Vec<(String, String)> = accts
            .iter()
            .filter(|a| {
                close.iter().any(|c| c.1 == a.2) && !self.seen.values().any(|x| x.tracker == a.2)
            })
            .map(|a| (a.0.clone(), a.2.clone()))
            .collect();
        {
            let mut e = h
                .st()
                .automation
                .relaunch
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for (name, _) in &quieted {
                e.quiet(name);
            }
        }
        let h2 = h.clone();
        let ids: HashMap<String, String> =
            accts.iter().map(|a| (a.2.clone(), a.1.clone())).collect();
        let failed = tokio::task::spawn_blocking(move || {
            let mut failed = vec![];
            for (pid, t) in close {
                if let Some(id) = ids.get(&t) {
                    h2.st().watcher.closing(id);
                }
                // Verified close of this pid only: re-checked as this tracker's player.
                match h2.st().platform.close_pid(pid, &t) {
                    Ok(true) => log::info!("client helper closed pid {pid}"),
                    Ok(false) => {
                        log::warn!("client helper: pid {pid} survived the close");
                        failed.push(pid);
                    }
                    Err(e) => {
                        log::warn!("client helper close pid {pid} failed: {e}");
                        failed.push(pid);
                    }
                }
            }
            failed
        })
        .await
        .unwrap_or_default();
        // Survivors: keep their first-seen time (retried, not "newest") and hand their
        // account back to auto-relaunch, as the watcher does after a failed close.
        for (pid, x) in stash.into_iter().filter(|(p, _)| failed.contains(p)) {
            if let Some((name, _)) = quieted.iter().find(|(_, t)| *t == x.tracker) {
                h.st()
                    .automation
                    .relaunch
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .unquiet(name);
            }
            self.failed.insert(pid, now);
            self.seen.insert(pid, x);
        }
        if global_due && failed.is_empty() && self.failed.is_empty() {
            self.global_since = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(delay: u64) -> Cfg {
        Cfg {
            enabled: true,
            delay: Duration::from_secs(delay),
            place_id: Some(5),
            job_id: None,
        }
    }

    fn obs(account: &str, up: bool) -> Obs {
        Obs {
            account: account.into(),
            cfg: cfg(60),
            up,
            ..Default::default()
        }
    }

    const SP: Duration = Duration::from_secs(9);

    fn launches(a: &[Act]) -> Vec<&str> {
        a.iter()
            .filter_map(|a| match a {
                Act::Launch { account, .. } => Some(account.as_str()),
                Act::Note { .. } => None,
            })
            .collect()
    }

    async fn at(s: u64) -> Instant {
        tokio::time::advance(Duration::from_secs(s)).await;
        Instant::now()
    }

    #[test]
    fn cfg_parses_hub_value_with_default_delay() {
        let c = Cfg::from_value(&json!({"enabled": true, "placeId": "77", "jobId": " "}), 60);
        assert_eq!(
            c,
            Cfg {
                enabled: true,
                delay: Duration::from_secs(60),
                place_id: Some(77),
                job_id: None
            }
        );
        let c = Cfg::from_value(&json!({"seconds": 30, "jobId": "j"}), 60);
        assert!(
            !c.enabled && c.delay == Duration::from_secs(30) && c.job_id.as_deref() == Some("j")
        );
        assert!(!Cfg::from_value(&Value::Null, 60).enabled);
    }

    #[tokio::test(start_paused = true)]
    async fn disconnect_relaunches_after_delay() {
        let mut e = Engine::default();
        let t0 = Instant::now();
        assert!(e.tick(t0, &[obs("a", true)], SP).is_empty());
        assert!(launches(&e.tick(at(1).await, &[obs("a", false)], SP)).is_empty());
        assert!(launches(&e.tick(at(59).await, &[obs("a", false)], SP)).is_empty());
        let acts = e.tick(at(1).await, &[obs("a", false)], SP);
        assert_eq!(
            acts,
            vec![Act::Launch {
                account: "a".into(),
                place_id: Some(5),
                job_id: None
            }]
        );
        let s = e.status("A", Instant::now(), 1_000);
        assert_eq!(s["count"], 1);
        assert_eq!(s["launching"], true);
        assert_eq!(s["lastRelaunch"], 1_000);
        assert_eq!(s["pendingAt"], Value::Null);
        // Fires once.
        assert!(launches(&e.tick(at(100).await, &[obs("a", false)], SP)).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn never_up_does_not_relaunch_and_disabled_does_nothing() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", false)], SP);
        assert!(launches(&e.tick(at(120).await, &[obs("a", false)], SP)).is_empty());
        let mut off = obs("b", true);
        off.cfg.enabled = false;
        e.tick(Instant::now(), &[off.clone()], SP);
        off.up = false;
        e.tick(Instant::now(), &[off.clone()], SP);
        assert!(launches(&e.tick(at(120).await, &[off], SP)).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn process_exit_triggers_even_while_never_connected() {
        let mut e = Engine::default();
        let mut o = obs("a", false);
        o.cfg = cfg(45);
        e.tick(Instant::now(), std::slice::from_ref(&o), SP);
        o.exited = true;
        e.tick(at(1).await, &[o.clone()], SP);
        o.exited = false;
        let s = e.status("a", Instant::now(), 0);
        assert_eq!(s["pendingAt"], 45_000, "the owner's own delay holds");
        assert_eq!(launches(&e.tick(at(45).await, &[o], SP)), ["a"]);
    }

    /// The default delay is for a socket that may be back (a teleport). A client that is gone
    /// has nothing to wait for; one that keeps going waits longer each time.
    #[tokio::test(start_paused = true)]
    async fn a_known_exit_relaunches_at_once_then_backs_off() {
        let mut e = Engine::default();
        let gone = Obs {
            exited: true,
            ..obs("a", false)
        };
        e.tick(Instant::now(), &[obs("a", true)], SP);
        // the socket drops a moment before the process is seen gone
        assert!(launches(&e.tick(at(1).await, &[obs("a", false)], SP)).is_empty());
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], 60_000);
        assert_eq!(
            launches(&e.tick(at(1).await, std::slice::from_ref(&gone), SP)),
            ["a"]
        );
        for want in [15_000, 30_000] {
            let ep = e.epoch();
            e.finished("a", Instant::now(), None, ep);
            e.tick(at(20).await, &[obs("a", true)], SP);
            e.tick(at(1).await, std::slice::from_ref(&gone), SP);
            assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], want);
            let acts = e.tick(at(want / 1000).await, &[obs("a", false)], SP);
            assert_eq!(launches(&acts), ["a"]);
        }
    }

    /// Its exit in the 30 s after our own launch is taken for the old client's. Nothing else
    /// ever told auto-relaunch about it, so the account stayed down for good.
    #[tokio::test(start_paused = true)]
    async fn a_crash_right_after_our_launch_relaunches_after_the_grace() {
        let o = |own, exited, gone| Obs {
            own,
            exited,
            gone,
            ..obs("a", false)
        };
        let mut e = Engine::default();
        e.tick(Instant::now(), &[o(true, false, true)], SP); // launching
        e.tick(at(3).await, &[o(true, false, false)], SP); // its client runs
        e.tick(at(3).await, &[o(true, true, true)], SP); // and crashes
        let acts = e.tick(at(27).await, &[o(false, false, true)], SP);
        assert_eq!(launches(&acts), ["a"]);
        // a launch that never started a client (failed, cancelled) is the owner's to repeat
        let mut e = Engine::default();
        e.tick(Instant::now(), &[o(true, false, true)], SP);
        e.tick(at(30).await, &[o(false, false, true)], SP);
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_cancels_pending() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        let acts = e.tick(at(10).await, &[obs("a", true)], SP);
        assert!(acts.iter().any(|a| matches!(a, Act::Note { .. })));
        assert!(launches(&e.tick(at(100).await, &[obs("a", true)], SP)).is_empty());
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
    }

    #[tokio::test(start_paused = true)]
    async fn spacing_staggers_due_accounts_in_order() {
        let mut e = Engine::default();
        let all = |up| [obs("a", up), obs("b", up), obs("c", up)];
        e.tick(Instant::now(), &all(true), SP);
        e.tick(
            at(1).await,
            &[obs("b", false), obs("a", true), obs("c", true)],
            SP,
        );
        e.tick(at(1).await, &all(false), SP);
        // b due at 61, a/c at 62.
        assert_eq!(launches(&e.tick(at(60).await, &all(false), SP)), ["b"]);
        assert!(launches(&e.tick(at(8).await, &all(false), SP)).is_empty());
        assert_eq!(launches(&e.tick(at(1).await, &all(false), SP)), ["a"]);
        assert_eq!(launches(&e.tick(at(9).await, &all(false), SP)), ["c"]);
    }

    #[tokio::test(start_paused = true)]
    async fn locked_vault_skips_and_drops_pending() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        assert!(e.locked(at(30).await).is_empty(), "not due yet: kept");
        let acts = e.locked(at(30).await);
        assert!(acts.iter().any(|a| matches!(a, Act::Note { .. })));
        assert!(launches(&e.tick(at(60).await, &[obs("a", false)], SP)).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn cooldown_after_five_in_ten_minutes_until_reenabled() {
        let mut e = Engine::default();
        let mut o = obs("a", true);
        o.cfg.delay = Duration::from_secs(10);
        let cycle = |e: &mut Engine, o: &Obs| {
            let mut d = o.clone();
            d.up = false;
            e.tick(Instant::now(), std::slice::from_ref(o), SP);
            e.tick(Instant::now(), &[d], SP);
        };
        for _ in 0..5 {
            cycle(&mut e, &o);
            let mut d = o.clone();
            d.up = false;
            assert_eq!(launches(&e.tick(at(10).await, &[d], SP)), ["a"]);
            e.finished("a", Instant::now(), None, 0);
            at(5).await;
        }
        cycle(&mut e, &o);
        let mut d = o.clone();
        d.up = false;
        let acts = e.tick(at(10).await, &[d.clone()], SP);
        assert!(launches(&acts).is_empty());
        assert!(acts.iter().any(|a| matches!(a, Act::Note { .. })));
        assert_eq!(e.status("a", Instant::now(), 0)["stopped"], true);
        // Re-enabling clears the stop.
        assert!(e.resume("A"));
        cycle(&mut e, &o);
        assert_eq!(launches(&e.tick(at(10).await, &[d], SP)), ["a"]);
    }

    /// A reset forgets the edge: an account already up after it is "up again" for quiet,
    /// so its next real crash relaunches.
    #[tokio::test(start_paused = true)]
    async fn quiet_clears_when_up_after_reset() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.quiet("a");
        e.reset();
        e.tick(at(1).await, &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        assert_ne!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
    }

    /// A relaunch decided before a reset neither re-arms nor retries after it.
    #[tokio::test(start_paused = true)]
    async fn reset_drops_inflight_rearm_and_retry() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        assert_eq!(
            launches(&e.tick(at(60).await, &[obs("a", false)], SP)),
            ["a"]
        );
        let ep = e.epoch();
        e.reset();
        e.finished("a", Instant::now(), Some(Duration::from_secs(5)), ep);
        assert!(!e.retry("a", Instant::now(), Some(Duration::from_secs(5)), ep));
        let s = e.status("a", Instant::now(), 0);
        assert_eq!(
            (s["pendingAt"].clone(), s["launching"].clone()),
            (Value::Null, json!(false))
        );
    }

    /// A lock drops a due re-arm; a later RMI launch still cancels the next normal pending.
    #[tokio::test(start_paused = true)]
    async fn lock_clears_rearm_flag_with_pending() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        e.tick(at(60).await, &[obs("a", false)], SP);
        e.finished("a", Instant::now(), Some(Duration::from_secs(5)), e.epoch());
        e.locked(at(5).await);
        // An exit with no reconnect in between arms a normal pending.
        let ex = Obs {
            exited: true,
            ..obs("a", false)
        };
        e.tick(at(1).await, &[ex], SP);
        assert_ne!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
        let own = Obs {
            own: true,
            ..obs("a", false)
        };
        e.tick(at(1).await, &[own], SP);
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
    }

    #[tokio::test(start_paused = true)]
    async fn retry_rearms_without_counting() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        assert_eq!(
            launches(&e.tick(at(60).await, &[obs("a", false)], SP)),
            ["a"]
        );
        e.retry("a", Instant::now(), Some(Duration::from_secs(30)), 0);
        let s = e.status("a", Instant::now(), 0);
        assert_eq!(s["count"], 0);
        assert_eq!(s["pendingAt"], 30_000);
        assert!(launches(&e.tick(at(29).await, &[obs("a", false)], SP)).is_empty());
        assert_eq!(
            launches(&e.tick(at(1).await, &[obs("a", false)], SP)),
            ["a"]
        );
    }

    /// I2: our own launch (and its replace-previous close) is not a crash; while our
    /// relaunch is in flight, its old client's exit is ignored too.
    #[tokio::test(start_paused = true)]
    async fn own_launch_and_inflight_suppress_triggers() {
        let mut e = Engine::default();
        let own = |up, exited| Obs {
            own: true,
            exited,
            ..obs("a", up)
        };
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.tick(at(1).await, &[own(false, true)], SP);
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
        // A pending relaunch is cancelled by an RMI launch.
        e.tick(at(1).await, &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        let acts = e.tick(at(1).await, &[own(false, false)], SP);
        assert!(acts.iter().any(|a| matches!(a, Act::Note { .. })));
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
        // In flight: the old client's exit seen after launch does not re-arm.
        e.tick(at(1).await, &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        assert_eq!(
            launches(&e.tick(at(60).await, &[obs("a", false)], SP)),
            ["a"]
        );
        let ex = Obs {
            exited: true,
            ..obs("a", false)
        };
        e.tick(at(5).await, std::slice::from_ref(&ex), SP);
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
        e.finished("a", Instant::now(), None, 0);
        e.tick(at(1).await, &[ex], SP);
        assert_ne!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
    }

    /// I4: a failed relaunch re-arms and counts toward the cooldown.
    #[tokio::test(start_paused = true)]
    async fn failed_relaunch_rearms_and_counts() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        assert_eq!(
            launches(&e.tick(at(60).await, &[obs("a", false)], SP)),
            ["a"]
        );
        e.finished("a", Instant::now(), Some(Duration::from_secs(60)), 0);
        let s = e.status("a", Instant::now(), 0);
        assert_eq!(
            (s["count"].clone(), s["pendingAt"].clone()),
            (json!(1), json!(60_000))
        );
        assert_eq!(
            launches(&e.tick(at(60).await, &[obs("a", false)], SP)),
            ["a"]
        );
        assert_eq!(e.status("a", Instant::now(), 0)["count"], 2);
    }

    /// Helper close: final until the account is up again.
    #[tokio::test(start_paused = true)]
    async fn quiet_until_up_again() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.quiet("A");
        e.tick(at(1).await, &[obs("a", false)], SP);
        e.tick(
            at(5).await,
            &[Obs {
                exited: true,
                ..obs("a", false)
            }],
            SP,
        );
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
        e.tick(at(1).await, &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        assert_ne!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
    }

    /// Watcher reconnect launched: the new client crashing before it is up relaunches. A
    /// close during that launch (helper) stays quiet.
    #[tokio::test(start_paused = true)]
    async fn quiet_clears_when_rmi_launches_again() {
        let own = |own| Obs {
            own,
            ..obs("a", false)
        };
        let exited = Obs {
            exited: true,
            cfg: cfg(45),
            ..obs("a", false)
        };
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", false)], SP);
        e.quiet("a");
        e.tick(at(1).await, std::slice::from_ref(&exited), SP); // the watcher's close
        e.tick(at(5).await, &[own(true)], SP); // its reconnect launch
        e.quiet("a"); // closed again during that launch
        e.tick(at(1).await, &[own(true)], SP);
        e.tick(at(30).await, &[own(false)], SP);
        e.tick(at(1).await, std::slice::from_ref(&exited), SP);
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
        e.tick(at(5).await, &[own(true)], SP); // a later launch
        e.tick(at(30).await, &[own(false)], SP);
        e.tick(at(1).await, &[exited], SP); // its client crashed
        assert_ne!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
    }

    /// Watcher reconnect gave up: relaunch takes over while the account is still down.
    #[tokio::test(start_paused = true)]
    async fn unquiet_hands_back() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.quiet("a");
        e.tick(at(1).await, &[obs("a", false)], SP);
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
        e.unquiet("a");
        e.tick(at(1).await, &[obs("a", false)], SP);
        assert_ne!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
        // The reconnect's launch start cleared quiet, then the batch launched nothing:
        // still handed back once it is no longer an RMI launch.
        let own = |own| Obs {
            own,
            ..obs("a", false)
        };
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.quiet("a");
        e.tick(at(1).await, &[obs("a", false)], SP);
        e.tick(at(5).await, &[own(true)], SP);
        e.unquiet("a");
        e.tick(at(1).await, &[own(true)], SP);
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
        e.tick(at(1).await, &[own(false)], SP);
        assert_ne!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
        // Up: no hand-back.
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.unquiet("a");
        e.tick(at(1).await, &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", true)], SP);
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
    }

    // ---- Loop with a fake platform + host --------------------------------------------

    use crate::accounts::Presence;
    use crate::automation::backend::tests::{host_with, TH};
    use crate::platform::{Capabilities, Platform, RobloxInstall};
    use std::sync::{Arc, Mutex};

    const TA: &str = "100000";
    const TB: &str = "200000";

    #[derive(Clone, Default)]
    struct Plat {
        live: Arc<Mutex<Vec<(u32, String)>>>,
        closed: Arc<Mutex<Vec<String>>>,
        minimized: Arc<Mutex<Vec<u32>>>,
        /// close_pid leaves the client running (survivor).
        stuck: Arc<Mutex<bool>>,
        /// Process lists asked for.
        polls: Arc<std::sync::atomic::AtomicUsize>,
        helpers: bool,
    }
    impl Platform for Plat {
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                client_helpers: self.helpers,
                ..Default::default()
            }
        }
        fn roblox_install(&self) -> Option<RobloxInstall> {
            None
        }
        fn open_uri(&self, _: &str) -> std::io::Result<()> {
            panic!("no real launches in tests")
        }
        fn tracked_clients(&self, t: &[String]) -> Option<Vec<(u32, String)>> {
            self.polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let l = self.live.lock().unwrap();
            Some(l.iter().filter(|c| t.contains(&c.1)).cloned().collect())
        }
        fn minimize(&self, c: &[(u32, String)]) -> usize {
            self.minimized.lock().unwrap().extend(c.iter().map(|c| c.0));
            c.len()
        }
        fn close_pid(&self, pid: u32, t: &str) -> std::io::Result<bool> {
            self.closed.lock().unwrap().push(t.into());
            if *self.stuck.lock().unwrap() {
                return Ok(false);
            }
            self.live.lock().unwrap().retain(|c| c.0 != pid);
            Ok(true)
        }
    }

    impl Plat {
        fn set(&self, v: &[(u32, &str)]) {
            *self.live.lock().unwrap() = v.iter().map(|(p, t)| (*p, t.to_string())).collect();
        }
    }

    fn fixture(dir: &std::path::Path) -> (TH, Plat) {
        fixture_with(dir, Plat::default())
    }

    fn fixture_with(dir: &std::path::Path, p: Plat) -> (TH, Plat) {
        let h = host_with(dir, Box::new(p.clone()));
        set(&h, "/automation/enabled", json!(true));
        (h, p)
    }

    fn set(h: &TH, ptr: &str, v: Value) {
        *h.0.settings.lock().unwrap().pointer_mut(ptr).unwrap() = v;
    }

    /// Connected hub client with relaunch on (`delay` s).
    fn arm(h: &TH, name: &str, delay: u64) -> u64 {
        let hub = &h.0.automation.ctx.hub;
        let id = hub.fake_connect(name);
        let r = json!({ "enabled": true, "seconds": delay, "placeId": 5 });
        hub.set_relaunch(name, &r).unwrap();
        id
    }

    /// Five ticks, 1 s apart, with a process poll in them. Returns relaunched account ids.
    async fn poll(l: &mut Loop, h: &TH, serving: bool) -> Vec<String> {
        let mut out = vec![];
        for _ in 0..5 {
            out.extend(l.step(h, true, serving).await.into_iter().map(|r| r.id));
            tokio::time::advance(Duration::from_secs(1)).await;
        }
        out
    }

    fn pending(h: &TH, a: &str) -> Value {
        let e = h.0.automation.relaunch.lock().unwrap();
        e.status(a, Instant::now(), 0)["pendingAt"].clone()
    }

    fn in_game() -> Presence {
        presence(PresenceState::InGame)
    }

    fn presence(state: PresenceState) -> Presence {
        Presence {
            state,
            place_id: None,
            universe_id: None,
            game_name: None,
            job_id: None,
            updated_at: String::new(),
        }
    }

    fn console(h: &TH, a: &str) -> String {
        h.0.automation
            .ctx
            .hub
            .snapshot()
            .into_iter()
            .filter(|s| s.account.eq_ignore_ascii_case(a))
            .flat_map(|s| s.console.into_iter().map(|l| l.text))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn pause(h: &TH, id: &str) {
        let mut g = h.0.vault.lock().unwrap();
        for a in g.as_mut().unwrap().payload_mut().accounts.iter_mut() {
            a.friend_paused = a.id == id;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn paused_account_never_relaunches() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        let mut l = Loop::default();
        arm(&h, "Alice", 0);
        p.set(&[(1, TA)]);
        assert!(poll(&mut l, &h, true).await.is_empty());
        pause(&h, "A");
        p.set(&[]);
        for _ in 0..3 {
            assert!(poll(&mut l, &h, true).await.is_empty());
        }
    }

    /// The watcher read a drop in the log: no waiting for the socket's 60 s. While the client
    /// shows its bot check nothing is relaunched, and no automation closes it.
    #[tokio::test(start_paused = true)]
    async fn a_lost_server_relaunches_now_but_never_at_a_bot_check() {
        use crate::launch::launcher::{start_batch, AT_CHECK};
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        let mut l = Loop::default();
        let c = arm(&h, "Alice", 60);
        p.set(&[(1, TA)]);
        assert!(poll(&mut l, &h, true).await.is_empty());
        h.0.watcher.fake_client("A", true, false);
        h.0.automation.ctx.hub.fake_disconnect(c);
        for _ in 0..30 {
            assert!(poll(&mut l, &h, true).await.is_empty(), "being answered");
        }
        let r = start_batch(&h, vec!["A".into()], Default::default(), false, false);
        assert_eq!(r, Err(AT_CHECK.into()));
        h.0.watcher.fake_client("A", false, true);
        assert_eq!(poll(&mut l, &h, true).await, ["A"]);
    }

    /// It lost its server within the grace of RMI's own launch and stands at the error screen:
    /// nothing else would ever bring it back.
    #[tokio::test(start_paused = true)]
    async fn a_server_lost_right_after_our_launch_relaunches_after_the_grace() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        let mut l = Loop::default();
        let c = arm(&h, "Alice", 60);
        let own = &h.0.automation;
        own.own_begin(&["A".into()]);
        p.set(&[(1, TA)]);
        own.own_end(&["A".into()], Instant::now() + Duration::from_secs(20));
        assert!(poll(&mut l, &h, true).await.is_empty());
        h.0.watcher.fake_client("A", false, true);
        own.ctx.hub.fake_disconnect(c);
        assert!(poll(&mut l, &h, true).await.is_empty(), "our own launch");
        let mut got = vec![];
        for _ in 0..4 {
            got.extend(poll(&mut l, &h, true).await);
        }
        assert_eq!(got, ["A"]);
    }

    /// The person closed the window at its bot check, and the watcher has not looked since:
    /// refused once, tried again at once, and not counted as a failed relaunch.
    #[tokio::test(start_paused = true)]
    async fn a_refusal_at_a_bot_check_that_is_over_costs_a_second() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        let mut l = Loop::default();
        arm(&h, "Alice", 60);
        set(&h, "/relaunch/checkInternet", json!(false));
        p.set(&[(1, TA)]);
        poll(&mut l, &h, true).await;
        h.0.watcher.fake_client("A", true, false);
        p.set(&[]);
        let r = l.step(&h, true, true).await.remove(0);
        relaunch(h.clone(), r).await;
        h.0.watcher.fake_client("A", false, false);
        assert_eq!(poll(&mut l, &h, true).await, ["A"]);
        let s = h.0.automation.relaunch.lock().unwrap();
        assert_eq!(s.status("Alice", Instant::now(), 0)["count"], 1);
    }

    /// Review Focus 3: a relaunch already counting down is dropped by a later pause.
    #[tokio::test(start_paused = true)]
    async fn pending_relaunch_dropped_when_paused() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        let mut l = Loop::default();
        arm(&h, "Alice", 45);
        p.set(&[(1, TA)]);
        poll(&mut l, &h, true).await;
        p.set(&[]);
        assert!(poll(&mut l, &h, true).await.is_empty());
        assert_ne!(pending(&h, "Alice"), Value::Null);
        pause(&h, "A");
        for _ in 0..14 {
            assert!(poll(&mut l, &h, true).await.is_empty());
        }
        assert_eq!(pending(&h, "Alice"), Value::Null);
    }

    /// Handed to another computer: no countdown is promised (none pending), none launched.
    #[tokio::test(start_paused = true)]
    async fn handed_over_account_gets_no_countdown() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        let mut l = Loop::default();
        arm(&h, "Alice", 60);
        p.set(&[(1, TA)]);
        poll(&mut l, &h, true).await;
        h.0.automation.hand_over(&["A".into()]);
        p.set(&[]);
        for _ in 0..14 {
            assert!(poll(&mut l, &h, true).await.is_empty());
        }
        assert_eq!(pending(&h, "Alice"), Value::Null);
    }

    #[tokio::test(start_paused = true)]
    async fn loop_relaunches_on_process_exit() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        let mut l = Loop::default();
        arm(&h, "Alice", 0);
        p.set(&[(1, TA)]);
        assert!(poll(&mut l, &h, true).await.is_empty());
        p.set(&[]);
        assert_eq!(poll(&mut l, &h, true).await, ["A"]);
    }

    /// Watcher auto reconnect quiets the account before its close: no second launch.
    #[tokio::test(start_paused = true)]
    async fn loop_watcher_reconnect_close_never_relaunches() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        let mut l = Loop::default();
        arm(&h, "Alice", 0);
        p.set(&[(1, TA)]);
        assert!(poll(&mut l, &h, true).await.is_empty());
        h.0.automation.relaunch.lock().unwrap().quiet("alice");
        p.set(&[]);
        for _ in 0..3 {
            assert!(poll(&mut l, &h, true).await.is_empty());
        }
        assert_eq!(pending(&h, "Alice"), Value::Null);
    }

    #[tokio::test(start_paused = true)]
    async fn loop_presence_mode_uses_in_game() {
        let d = tempfile::tempdir().unwrap();
        let (h, _) = fixture(d.path());
        set(&h, "/relaunch/usePresence", json!(true));
        let mut l = Loop::default();
        arm(&h, "Alice", 0);
        h.0.accounts
            .presence
            .lock()
            .unwrap()
            .insert("A".into(), in_game());
        assert!(poll(&mut l, &h, true).await.is_empty());
        h.0.accounts
            .presence
            .lock()
            .unwrap()
            .insert("A".into(), presence(PresenceState::Online));
        assert_eq!(poll(&mut l, &h, true).await, ["A"]);
    }

    /// A lock empties the presence map. Until the first answer after the unlock (slow, 429, no
    /// internet) nothing is known: that is no fall, and the running client stays.
    #[tokio::test(start_paused = true)]
    async fn loop_presence_unknown_after_unlock_is_not_a_fall() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        set(&h, "/relaunch/usePresence", json!(true));
        let mut l = Loop::default();
        arm(&h, "Alice", 0);
        p.set(&[(1, TA)]);
        let put = |s| {
            let mut g = h.0.accounts.presence.lock().unwrap();
            g.insert("A".into(), presence(s));
        };
        put(PresenceState::InGame);
        poll(&mut l, &h, true).await;
        let v = h.0.vault.lock().unwrap().take();
        h.0.accounts.on_lock_mem();
        poll(&mut l, &h, true).await;
        *h.0.vault.lock().unwrap() = v;
        assert!(poll(&mut l, &h, true).await.is_empty());
        assert_eq!(pending(&h, "Alice"), Value::Null);
        // The first answer decides: it left the game meanwhile.
        put(PresenceState::Online);
        assert_eq!(poll(&mut l, &h, true).await, ["A"]);
    }

    /// Presence off (empty map): usePresence falls back to the socket.
    #[tokio::test(start_paused = true)]
    async fn loop_presence_mode_with_presence_off_uses_socket() {
        let d = tempfile::tempdir().unwrap();
        let (h, _) = fixture(d.path());
        set(&h, "/relaunch/usePresence", json!(true));
        set(&h, "/presence/enabled", json!(false));
        let mut l = Loop::default();
        let ca = arm(&h, "Alice", 0);
        for _ in 0..3 {
            assert!(poll(&mut l, &h, true).await.is_empty());
        }
        h.0.automation.ctx.hub.fake_disconnect(ca);
        assert_eq!(poll(&mut l, &h, true).await, ["A"]);
    }

    /// I3: a maxInstances close is final; its exit and socket drop never relaunch.
    #[tokio::test(start_paused = true)]
    async fn loop_helper_close_never_relaunches() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        set(&h, "/clients/maxInstances", json!(1));
        let mut l = Loop::default();
        let ca = arm(&h, "Alice", 0);
        arm(&h, "bob", 0);
        p.set(&[(1, TA)]);
        assert!(poll(&mut l, &h, true).await.is_empty());
        p.set(&[(1, TA), (2, TB)]);
        assert!(poll(&mut l, &h, true).await.is_empty());
        assert_eq!(*p.closed.lock().unwrap(), [TA]);
        h.0.automation.ctx.hub.fake_disconnect(ca);
        for _ in 0..3 {
            assert!(poll(&mut l, &h, true).await.is_empty());
        }
        assert_eq!(pending(&h, "Alice"), Value::Null);
        assert_eq!(*p.closed.lock().unwrap(), [TA], "no rotation");
    }

    /// The person answers its bot check: no timer minimizes or closes that window meanwhile.
    #[tokio::test(start_paused = true)]
    async fn helpers_leave_a_client_at_the_bot_check_alone() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        set(&h, "/clients/maxInstances", json!(1));
        set(&h, "/clients/minimizeEverySec", json!(60));
        let mut l = Loop::default();
        h.0.watcher.fake_client("A", true, false); // pid 1
        p.set(&[(1, TA)]);
        poll(&mut l, &h, true).await;
        p.set(&[(1, TA), (2, TB)]);
        for _ in 0..13 {
            poll(&mut l, &h, true).await;
        }
        assert_eq!(*p.minimized.lock().unwrap(), [2]);
        assert!(p.closed.lock().unwrap().is_empty());
        h.0.watcher.fake_client("A", false, false);
        poll(&mut l, &h, true).await;
        assert_eq!(
            *p.closed.lock().unwrap(),
            [TA],
            "answered: the rules are back"
        );
    }

    /// A close survivor is retried after a back-off, not on every poll.
    #[tokio::test(start_paused = true)]
    async fn helper_close_survivor_backs_off() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        set(&h, "/clients/maxInstances", json!(1));
        *p.stuck.lock().unwrap() = true;
        let mut l = Loop::default();
        p.set(&[(1, TA)]);
        poll(&mut l, &h, true).await;
        p.set(&[(1, TA), (2, TB)]);
        for _ in 0..6 {
            poll(&mut l, &h, true).await;
        }
        assert_eq!(*p.closed.lock().unwrap(), [TA], "one try in 30 s");
        for _ in 0..7 {
            poll(&mut l, &h, true).await;
        }
        assert_eq!(*p.closed.lock().unwrap(), [TA, TA], "retried after 60 s");
    }

    /// I1: no relaunch while the servers are down; a token regenerate is not a fall.
    #[tokio::test(start_paused = true)]
    async fn loop_ignores_server_stop_and_token_regenerate() {
        let d = tempfile::tempdir().unwrap();
        let (h, _) = fixture(d.path());
        let mut l = Loop::default();
        let ca = arm(&h, "Alice", 0);
        arm(&h, "bob", 0);
        assert!(poll(&mut l, &h, true).await.is_empty());
        h.0.automation.ctx.hub.fake_disconnect(ca);
        assert!(poll(&mut l, &h, false).await.is_empty());
        assert!(
            poll(&mut l, &h, true).await.is_empty(),
            "stop reset the edge"
        );
        let _ =
            h.0.automation
                .regenerate_token(d.path(), || Err("no keyring in tests".into()));
        assert!(poll(&mut l, &h, true).await.is_empty());
        assert_eq!(pending(&h, "bob"), Value::Null);
    }

    /// I5: automation off → on starts clean.
    #[tokio::test(start_paused = true)]
    async fn loop_resets_when_automation_toggles() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        let mut l = Loop::default();
        let ca = arm(&h, "Alice", 60);
        p.set(&[(1, TA)]);
        poll(&mut l, &h, true).await;
        h.0.automation.ctx.hub.fake_disconnect(ca);
        poll(&mut l, &h, true).await;
        assert_ne!(pending(&h, "Alice"), Value::Null);
        set(&h, "/automation/enabled", json!(false));
        poll(&mut l, &h, true).await;
        p.set(&[]);
        set(&h, "/automation/enabled", json!(true));
        assert_eq!(pending(&h, "Alice"), Value::Null);
        assert!(l.had.is_empty());
        assert!(poll(&mut l, &h, true).await.is_empty());
    }

    /// Locked vault freezes helpers and edges: no timer reset, no spurious notes.
    #[tokio::test(start_paused = true)]
    async fn loop_freezes_while_locked() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        set(&h, "/relaunch/usePresence", json!(true));
        let mut l = Loop::default();
        arm(&h, "Alice", 0);
        h.0.accounts
            .presence
            .lock()
            .unwrap()
            .insert("A".into(), in_game());
        p.set(&[(1, TA)]);
        poll(&mut l, &h, true).await;
        let since = l.seen[&1].since;
        let v = h.0.vault.lock().unwrap().take();
        poll(&mut l, &h, true).await;
        poll(&mut l, &h, true).await;
        *h.0.vault.lock().unwrap() = v;
        assert!(poll(&mut l, &h, true).await.is_empty());
        assert_eq!(l.seen[&1].since, since);
        assert!(!console(&h, "Alice").contains("Disconnected"));
    }

    /// I4: a relaunch whose batch fails re-arms (counted) and says why.
    #[tokio::test]
    async fn relaunch_follows_batch_and_rearms_on_failure() {
        let _lb = crate::launch::launcher::LIVE_BATCHES.lock().await;
        let d = tempfile::tempdir().unwrap();
        let (h, _) = fixture(d.path());
        arm(&h, "Alice", 0);
        let launch_id = {
            let mut e = h.0.automation.relaunch.lock().unwrap();
            let o = Obs {
                account: "Alice".into(),
                cfg: cfg(0),
                ..Default::default()
            };
            e.tick(Instant::now(), &[Obs { exited: true, ..o }], SP);
            e.inflight_id("Alice").unwrap()
        };
        let r = Relaunch {
            account: "Alice".into(),
            id: "A".into(),
            place_id: Some(5),
            job_id: None,
            delay: Duration::from_secs(60),
            check: false,
            epoch: 0,
            launch_id,
        };
        relaunch(h.clone(), r).await;
        assert!(console(&h, "Alice").contains("Relaunch failed"));
        assert_ne!(pending(&h, "Alice"), Value::Null);
        let e = h.0.automation.relaunch.lock().unwrap();
        assert_eq!(e.status("Alice", Instant::now(), 0)["count"], 1);
    }

    /// Another RMI launch of the account started after this relaunch was decided: no second
    /// launch (it would close the new client or run two of the account).
    #[tokio::test]
    async fn relaunch_skips_when_account_already_launching() {
        let d = tempfile::tempdir().unwrap();
        let (h, _) = fixture(d.path());
        arm(&h, "Alice", 0);
        let launch_id = {
            let mut e = h.0.automation.relaunch.lock().unwrap();
            let o = Obs {
                account: "Alice".into(),
                cfg: cfg(0),
                ..Default::default()
            };
            e.tick(Instant::now(), &[Obs { exited: true, ..o }], SP);
            e.inflight_id("Alice").unwrap()
        };
        h.0.automation.own_begin(&["A".into()]);
        let r = Relaunch {
            account: "Alice".into(),
            id: "A".into(),
            place_id: Some(5),
            job_id: None,
            delay: Duration::from_secs(60),
            check: false,
            epoch: 0,
            launch_id,
        };
        relaunch(h.clone(), r).await;
        assert!(!console(&h, "Alice").contains("Relaunch"), "never launched");
        let e = h.0.automation.relaunch.lock().unwrap();
        assert_eq!(
            e.status("Alice", Instant::now(), 0)["count"],
            0,
            "not counted"
        );
    }

    /// I4 in the loop: a failed relaunch re-arms, and its batch's own-launch grace does
    /// not cancel that re-arm, so a second launch happens.
    #[tokio::test]
    async fn loop_failed_relaunch_launches_again() {
        let _lb = crate::launch::launcher::LIVE_BATCHES.lock().await;
        let d = tempfile::tempdir().unwrap();
        let (h, p) = fixture(d.path());
        set(&h, "/relaunch/checkInternet", json!(false));
        set(&h, "/relaunch/spacingSec", json!(0));
        let mut l = Loop::default();
        arm(&h, "Alice", 0);
        p.set(&[(1, TA)]);
        let steps = async |l: &mut Loop| {
            let mut out = vec![];
            for _ in 0..POLL_EVERY {
                out.extend(l.step(&h, true, true).await);
            }
            out
        };
        assert!(steps(&mut l).await.is_empty());
        p.set(&[]);
        let mut r = steps(&mut l).await;
        assert_eq!(r.len(), 1);
        relaunch(h.clone(), r.remove(0)).await;
        assert!(console(&h, "Alice").contains("Relaunch failed"));
        assert!(h.0.automation.own_busy("A"), "inside the batch grace");
        let again: Vec<String> = steps(&mut l).await.into_iter().map(|r| r.id).collect();
        assert_eq!(again, ["A"]);
        assert!(!console(&h, "Alice").contains("relaunch cancelled"));
    }

    /// Toggle off → on clears the cooldown stop even while the servers are down.
    #[tokio::test(start_paused = true)]
    async fn loop_reenable_clears_stop_while_not_serving() {
        let d = tempfile::tempdir().unwrap();
        let (h, _) = fixture(d.path());
        let mut l = Loop::default();
        arm(&h, "Alice", 0);
        h.0.automation
            .relaunch
            .lock()
            .unwrap()
            .st
            .entry("alice".into())
            .or_default()
            .stopped = true;
        let hub = &h.0.automation.ctx.hub;
        hub.set_relaunch("Alice", &json!({ "enabled": false }))
            .unwrap();
        hub.set_relaunch("Alice", &json!({ "enabled": true }))
            .unwrap();
        poll(&mut l, &h, false).await;
        let e = h.0.automation.relaunch.lock().unwrap();
        assert_eq!(e.status("Alice", Instant::now(), 0)["stopped"], false);
    }

    /// A `hello` re-key moves the client to another name: the old name did not crash.
    #[tokio::test(start_paused = true)]
    async fn loop_hello_rekey_is_not_a_fall() {
        let d = tempfile::tempdir().unwrap();
        let (h, _) = fixture(d.path());
        let mut l = Loop::default();
        let id = arm(&h, "Alice", 60);
        poll(&mut l, &h, true).await;
        let m = crate::automation::protocol::Msg::new("hello", None, json!({ "account": "bob" }));
        h.0.automation.ctx.hub.handle(id, m);
        poll(&mut l, &h, true).await;
        assert_eq!(pending(&h, "Alice"), Value::Null);
    }

    /// A launch for a hub name with no saved account does not count toward the cooldown.
    #[tokio::test(start_paused = true)]
    async fn loop_unknown_account_is_uncounted() {
        let d = tempfile::tempdir().unwrap();
        let (h, _) = fixture(d.path());
        let mut l = Loop::default();
        let id = arm(&h, "Nobody", 0);
        poll(&mut l, &h, true).await;
        h.0.automation.ctx.hub.fake_disconnect(id);
        assert!(poll(&mut l, &h, true).await.is_empty());
        assert!(console(&h, "Nobody").contains("No saved account"));
        let e = h.0.automation.relaunch.lock().unwrap();
        assert_eq!(e.status("Nobody", Instant::now(), 0)["count"], 0);
    }

    #[test]
    fn cfg_clamps_delay_and_rejects_bad_values() {
        let c = Cfg::from_value(&json!({"enabled": "true"}), 0);
        assert!(!c.enabled, "enabled needs a real true");
        let c = Cfg::from_value(&json!({"seconds": 999_999_999u64}), 60);
        assert_eq!(c.delay, Duration::from_secs(86_400));
        assert_eq!(
            Cfg::from_value(&json!({"seconds": "30"}), 60).delay,
            Duration::from_secs(60)
        );
        assert_eq!(
            Cfg::from_value(&json!({"placeId": " 12 "}), 0).place_id,
            Some(12)
        );
        assert_eq!(
            Cfg::from_value(&json!({"placeId": "abc"}), 0).place_id,
            None
        );
        assert_eq!(Cfg::from_value(&json!({"placeId": -1}), 0).place_id, None);
    }

    /// Relaunches older than `COOLDOWN_WINDOW` no longer count: a sixth one after the
    /// window is allowed, not a stop.
    #[tokio::test(start_paused = true)]
    async fn cooldown_forgets_relaunches_older_than_window() {
        let mut e = Engine::default();
        let mut o = obs("a", true);
        o.cfg.delay = Duration::from_secs(1);
        let mut d = o.clone();
        d.up = false;
        e.tick(Instant::now(), std::slice::from_ref(&o), SP);
        for _ in 0..COOLDOWN_MAX {
            e.tick(Instant::now(), std::slice::from_ref(&d), SP);
            let acts = e.tick(at(1).await, std::slice::from_ref(&d), SP);
            assert_eq!(launches(&acts), ["a"]);
            e.finished("a", Instant::now(), None, 0);
            e.tick(Instant::now(), std::slice::from_ref(&o), SP);
            at(10).await;
        }
        at(COOLDOWN_WINDOW.as_secs()).await;
        e.tick(Instant::now(), std::slice::from_ref(&d), SP);
        let acts = e.tick(at(1).await, std::slice::from_ref(&d), SP);
        assert_eq!(launches(&acts), ["a"]);
        assert_eq!(e.status("a", Instant::now(), 0)["stopped"], false);
    }

    #[tokio::test(start_paused = true)]
    async fn failed_relaunch_does_not_rearm_when_toggle_is_off() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        assert_eq!(
            launches(&e.tick(at(60).await, &[obs("a", false)], SP)),
            ["a"]
        );
        let mut off = obs("a", false);
        off.cfg.enabled = false;
        e.tick(Instant::now(), &[off], SP);
        e.finished("a", Instant::now(), Some(Duration::from_secs(5)), e.epoch());
        assert_eq!(e.status("a", Instant::now(), 0)["pendingAt"], Value::Null);
    }

    #[tokio::test(start_paused = true)]
    async fn retry_without_delay_gives_up_and_uncounts() {
        let mut e = Engine::default();
        e.tick(Instant::now(), &[obs("a", true)], SP);
        e.tick(at(1).await, &[obs("a", false)], SP);
        assert_eq!(
            launches(&e.tick(at(60).await, &[obs("a", false)], SP)),
            ["a"]
        );
        assert!(!e.retry("a", Instant::now(), None, 0));
        let s = e.status("a", Instant::now(), 0);
        assert_eq!(
            (
                s["count"].clone(),
                s["pendingAt"].clone(),
                s["launching"].clone()
            ),
            (json!(0), Value::Null, json!(false))
        );
        assert!(!e.resume("never-seen"), "nothing to clear");
    }

    #[test]
    fn should_park_when_disabled_or_idle_without_servers_or_helpers() {
        assert!(should_park(false, false, false, true));
        assert!(should_park(false, true, true, true));
        assert!(should_park(true, false, false, true));
        assert!(should_park(true, false, true, false));
        assert!(!should_park(true, true, false, false));
        assert!(!should_park(true, false, true, true));
    }

    // ---- The spawned loop on a paused clock --------------------------------------------

    /// `run` itself, on ephemeral ports. Relaunches are bob's: no session, so each one fails
    /// at once without a web request, and `count` says how often the loop acted.
    fn running(dir: &std::path::Path, p: Plat) -> (TH, Plat) {
        let (h, p) = fixture_with(dir, p);
        set(&h, "/ws/port", json!(0));
        set(&h, "/api/port", json!(0));
        set(&h, "/relaunch/checkInternet", json!(false));
        tokio::spawn(run(h.clone()));
        (h, p)
    }

    async fn secs(n: u64) {
        tokio::time::sleep(Duration::from_secs(n)).await;
    }

    fn polls(p: &Plat) -> usize {
        p.polls.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn count(h: &TH) -> u64 {
        let e = h.0.automation.relaunch.lock().unwrap();
        e.status("bob", Instant::now(), 0)["count"]
            .as_u64()
            .unwrap()
    }

    /// Launches run on the real clock: hold the paused one until bob's has ended (RMI leaves
    /// a client alone during its own launch), then wait for the failed launch's re-arm.
    async fn launch_over(h: &TH) {
        while h.0.automation.own_running("B") {
            // A blocking task in flight keeps the paused clock still.
            tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(1)))
                .await
                .unwrap();
        }
        while pending(h, "bob").is_null() {
            secs(1).await;
        }
    }

    /// Process poll (5 s) + `arm`'s delay + spacing and tick slack, under one re-arm.
    const DELAY: u64 = 20;
    const ACTED: u64 = 5 + DELAY + 3;

    /// `start` sends its wake just before it lets go of the server lock: a loop that looks in
    /// between cannot tell whether the servers run, and parking there would be for good.
    #[tokio::test(start_paused = true)]
    async fn run_never_parks_while_the_servers_are_starting() {
        let d = tempfile::tempdir().unwrap();
        let (h, p) = running(d.path(), Plat::default());
        secs(60).await;
        assert_eq!(polls(&p), 0, "parked: servers down, no helper on");
        let a = &h.0.automation;
        {
            let mut servers = a.running.lock().await;
            *servers = Some(a.bind_noted().await.unwrap());
            a.wake_relaunch();
            secs(2).await;
        }
        arm(&h, "bob", DELAY); // its polls show the loop is awake
        secs(30).await;
        assert!(polls(&p) >= 5, "{} polls in 30 s", polls(&p));
        a.stop().await;
    }

    /// Crashes after short and long quiet stretches: each is acted on after its delay.
    #[tokio::test(start_paused = true)]
    async fn run_acts_on_every_crash_however_long_it_was_quiet() {
        let _lb = crate::launch::launcher::LIVE_BATCHES.lock().await;
        let d = tempfile::tempdir().unwrap();
        let (h, p) = running(d.path(), Plat::default());
        h.0.automation.start().await.unwrap();
        for (i, quiet_min) in [1, 11, 180, 12, 35, 11].into_iter().enumerate() {
            let c = arm(&h, "bob", DELAY);
            p.set(&[(i as u32 + 1, TB)]);
            secs(quiet_min * 60).await;
            assert_eq!(count(&h), i as u64);
            p.set(&[]);
            h.0.automation.ctx.hub.fake_disconnect(c);
            secs(DELAY - 1).await;
            assert_eq!(count(&h), i as u64, "not before its delay");
            secs(ACTED - DELAY + 1).await;
            assert_eq!(count(&h), i as u64 + 1, "after {quiet_min} min");
            launch_over(&h).await; // the client coming back then cancels the re-arm
        }
        h.0.automation.stop().await;
    }

    /// A client that goes while the vault is locked is noticed once it opens again.
    #[tokio::test(start_paused = true)]
    async fn run_notices_an_exit_from_while_the_vault_was_locked() {
        let _lb = crate::launch::launcher::LIVE_BATCHES.lock().await;
        let d = tempfile::tempdir().unwrap();
        let (h, p) = running(d.path(), Plat::default());
        h.0.automation.start().await.unwrap();
        let c = arm(&h, "bob", DELAY);
        p.set(&[(1, TB)]);
        secs(60).await;
        let v = h.0.vault.lock().unwrap().take();
        secs(30).await;
        p.set(&[]);
        h.0.automation.ctx.hub.fake_disconnect(c);
        secs(3600).await;
        assert_eq!(count(&h), 0);
        *h.0.vault.lock().unwrap() = v;
        h.0.automation.wake_relaunch();
        secs(ACTED).await;
        assert_eq!(count(&h), 1);
        launch_over(&h).await;
        h.0.automation.stop().await;
    }

    /// Automation off: parked. On again (the loop asleep for an hour): the next crash counts.
    #[tokio::test(start_paused = true)]
    async fn run_parks_while_off_and_works_again_when_turned_on() {
        let _lb = crate::launch::launcher::LIVE_BATCHES.lock().await;
        let d = tempfile::tempdir().unwrap();
        let (h, p) = running(d.path(), Plat::default());
        let a = &h.0.automation;
        for i in 0..3 {
            a.start().await.unwrap();
            let c = arm(&h, "bob", DELAY);
            p.set(&[(i as u32 + 1, TB)]);
            secs(60).await;
            p.set(&[]);
            a.ctx.hub.fake_disconnect(c);
            secs(ACTED).await;
            assert_eq!(count(&h), i + 1);
            launch_over(&h).await;
            set(&h, "/automation/enabled", json!(false));
            a.reconcile().await.unwrap();
            secs(5).await;
            let n = polls(&p);
            secs(3600).await;
            assert_eq!(polls(&p), n, "parked");
            set(&h, "/automation/enabled", json!(true));
        }
    }

    /// Servers up with scripts connected, but no auto-relaunch on and no helper: nobody needs the
    /// process list. Turned on with the client already running, its exit still counts.
    #[tokio::test(start_paused = true)]
    async fn run_reads_processes_only_when_relaunch_or_a_helper_wants_them() {
        let _lb = crate::launch::launcher::LIVE_BATCHES.lock().await;
        let d = tempfile::tempdir().unwrap();
        let (h, p) = running(d.path(), Plat::default());
        let hub = &h.0.automation.ctx.hub;
        h.0.automation.start().await.unwrap();
        hub.fake_connect("bob");
        p.set(&[(1, TB)]);
        secs(600).await;
        assert_eq!(polls(&p), 0);
        arm(&h, "bob", DELAY);
        secs(10).await;
        assert!(polls(&p) > 0);
        p.set(&[]);
        secs(ACTED).await;
        assert_eq!(count(&h), 1);
        launch_over(&h).await;
    }

    /// Client helpers without the servers: parked until one is on and the vault is open.
    #[tokio::test(start_paused = true)]
    async fn run_wakes_for_helpers_and_unlock() {
        let d = tempfile::tempdir().unwrap();
        let plat = Plat {
            helpers: true,
            ..Default::default()
        };
        let (h, p) = running(d.path(), plat);
        p.set(&[(1, TA)]);
        secs(600).await;
        assert_eq!(polls(&p), 0);
        set(&h, "/clients/maxInstances", json!(1));
        h.0.automation.wake_relaunch();
        secs(10).await;
        p.set(&[(1, TA), (2, TB)]);
        secs(10).await;
        assert_eq!(*p.closed.lock().unwrap(), [TA]);
        let v = h.0.vault.lock().unwrap().take();
        secs(5).await;
        let n = polls(&p);
        p.set(&[(2, TB), (3, TA)]);
        secs(3600).await;
        assert_eq!(polls(&p), n, "parked while locked");
        *h.0.vault.lock().unwrap() = v;
        h.0.automation.wake_relaunch();
        secs(10).await;
        assert_eq!(p.closed.lock().unwrap().len(), 2, "back after the unlock");
    }
}
