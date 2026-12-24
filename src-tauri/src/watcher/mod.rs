//! Client watcher (spec §13). `capabilities().watcher` gates it. The process/window calls
//! are per OS in `win`; Linux has processes and logs but no window access, so its title and
//! rect features do nothing. Pure logic lives in `rules`/`logparse`.

pub mod alert;
pub mod farm;
pub mod history;
pub(crate) mod kept;
pub(crate) mod live;
pub mod logparse;
mod logs;
pub mod rules;
#[cfg(windows)]
pub mod tray;
mod win;

pub use logs::spawn as spawn_log_cleanup;

pub use win::kill_client;
pub(crate) use win::start_ms;
#[cfg(windows)]
pub use win::{spawn_retitle, wake_retitle};

use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

#[cfg(windows)]
pub const PROCESS_NAME: &str = "RobloxPlayerBeta.exe";
/// Sober's Roblox process shows up under its main thread's name. Other programs' "Main"
/// processes carry no tracker id, so they are never judged or closed (`is_game_client`).
#[cfg(target_os = "linux")]
pub const PROCESS_NAME: &str = "Main";
#[cfg(target_os = "macos")]
pub const PROCESS_NAME: &str = crate::platform::macos::PLAYER;

/// Maps a roblox-player tracker id to the owning account.
pub trait AccountLookup: Send + Sync {
    /// `(account_id, username)`
    fn by_tracker(&self, tracker: &str) -> Option<(String, String)>;
}

/// Tracker id from a client command line: `browsertrackerid:<n>` (inside the
/// roblox-player URI), `--browsertrackerid <n>` / `=<n>`, or `-b <n>`.
pub fn tracker_from_cmdline(cmd: &str) -> Option<String> {
    use regex::Regex;
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)(?:browsertrackerid[:=\s]\s*|(?:^|\s)-b\s+)(\d+)").unwrap()
    });
    re.captures(cmd).map(|c| c[1].to_string())
}

/// Zero-allocation ASCII case-insensitive substring check (no heap copy of command lines
/// containing auth tickets).
fn contains_ci(hay: &str, needle: &[u8]) -> bool {
    hay.as_bytes()
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

/// A game client carries a tracker id or launch args (a bare roblox-player URI only with
/// `launchmode:play`); the desktop/tray app is also a RobloxPlayerBeta.exe but has
/// neither, and must never be judged or closed.
pub fn is_game_client(cmd: &str) -> bool {
    tracker_from_cmdline(cmd).is_some()
        || (contains_ci(cmd, b"roblox-player:") && contains_ci(cmd, b"launchmode:play"))
        || cmd
            .split_whitespace()
            .any(|a| matches!(a, "-j" | "--play" | "--joinurl"))
}

/// Launched to the home screen (empty Play bar, `launchmode:app` + a tracker).
pub fn is_home_launch(cmd: &str) -> bool {
    contains_ci(cmd, b"launchmode:app")
}

/// Only real game logs: `..._Player_XXXXX_last.log`, never the CrashHandler's.
pub fn is_player_log(name: &str) -> bool {
    name.ends_with(".log") && name.contains("_Player_") && !name.contains("CrashHandler")
}

/// A log created slightly before (clock skew) or up to this long after the client started.
const LOG_BEFORE_MS: i64 = 5_000;
const LOG_AFTER_MS: i64 = 120_000;

/// Log for a client: the player log whose creation time (ms) is nearest the client's
/// start, preferring one created at/after it, skipping logs another client already owns.
/// `started_ms`: precise process creation time, so same-second launches stay apart.
pub fn pick_log<'a>(
    files: &'a [(PathBuf, i64)],
    started_ms: i64,
    claimed: &HashSet<PathBuf>,
) -> Option<&'a Path> {
    files
        .iter()
        .filter(|(p, c)| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_player_log)
                && !claimed.contains(p)
                && (started_ms - LOG_BEFORE_MS..=started_ms + LOG_AFTER_MS).contains(c)
        })
        .min_by_key(|(_, c)| ((*c < started_ms), (c - started_ms).abs()))
        .map(|(p, _)| p.as_path())
}

/// A log created (ms) at/after the client's start (ms) is its own; an earlier one may be
/// a foreign log (an exited client's), so keep re-picking and do not judge on it.
pub fn log_settled(created_ms: i64, started_ms: i64) -> bool {
    created_ms >= started_ms
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    pub pid: u32,
    pub account_id: Option<String>,
    pub username: Option<String>,
    /// Private (committed) memory, not working set.
    pub memory_mb: u64,
    pub title: Option<String>,
    pub started_at: i64,
    /// False for the Roblox desktop/tray app: listed, never closed.
    pub game_client: bool,
    pub last_server_event: Option<i64>,
    /// Roblox's bot check is on screen: RMI leaves the client alone until it is answered.
    pub at_check: bool,
    /// Cut off from its server since its last join.
    pub lost: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleStatus {
    pub id: &'static str,
    pub enabled: bool,
    pub last_fired_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub running: bool,
    pub clients: Vec<ClientInfo>,
    pub rules: Vec<RuleStatus>,
}

#[derive(Default)]
struct Shared {
    clients: Vec<ClientInfo>,
    last_fired: HashMap<&'static str, i64>,
    /// account id -> recent close times (cooldown).
    fires: HashMap<String, Vec<i64>>,
    /// account id -> recent auto reconnect times (rate limit).
    rejoins: HashMap<String, Vec<i64>>,
    /// The same for clients that had joined as another account: a limit of its own.
    swaps: HashMap<String, Vec<i64>>,
    /// The same for idle kicks (AFK without clicks): three an hour are normal there.
    idles: HashMap<String, Vec<i64>>,
    /// account id -> when a client launched for another account last played as it, which kicks
    /// the account's own client.
    kicked: HashMap<String, i64>,
    /// Accounts with a client at the last scan.
    running: HashSet<String>,
    /// What each account does and where it last played (see `live`).
    live: live::Board,
}

/// Why the watcher rejoins an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    Dropped,
    /// Its client had joined as another account: rejoined even with `watcher.reconnect` off.
    Wrong,
    /// Kicked for idling, with AFK without clicks on.
    Idle,
}

impl Cause {
    /// Its switch is on.
    fn wanted(self, s: &serde_json::Value) -> bool {
        let on = |p| s.pointer(p) == Some(&serde_json::Value::Bool(true));
        match self {
            Cause::Dropped => on("/watcher/enabled") && on("/watcher/reconnect"),
            Cause::Wrong => on("/watcher/enabled"),
            Cause::Idle => on("/antiAfk/rejoin"),
        }
    }
}

impl Shared {
    /// Rejoin history, one per cause.
    fn history(&mut self, c: Cause) -> &mut HashMap<String, Vec<i64>> {
        match c {
            Cause::Dropped => &mut self.rejoins,
            Cause::Wrong => &mut self.swaps,
            Cause::Idle => &mut self.idles,
        }
    }
}

pub struct Watcher {
    shared: Arc<Mutex<Shared>>,
    running: AtomicBool,
    /// Bumped on every start/stop; a scanner whose generation is stale does nothing more.
    epoch: Arc<AtomicU64>,
    /// Wakes the current run only (each start gets its own), so a stop can never hand its
    /// permit to the next run while the old one sleeps a full interval.
    wake: Mutex<Arc<tokio::sync::Notify>>,
    /// Clients (pid, start time) already running when the app started.
    existing: OnceLock<HashSet<(u32, i64)>>,
    /// Cached platform watcher capability (avoids blocking `capabilities()` on every settings save).
    capable: OnceLock<bool>,
    /// Serializes `reconcile` (read setting + start/stop) against quick toggles.
    reconciling: Mutex<()>,
    /// Farm summary counts; `farm::Farm` says who feeds it.
    farm: Mutex<farm::Farm>,
    history: Mutex<history::History>,
    /// Running accounts that can rejoin while the vault is locked.
    kept: Mutex<Option<kept::Kept>>,
    /// The current run, so an exit can wait for its final rect flush (`stop_wait`).
    task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

impl Default for Watcher {
    fn default() -> Self {
        Self {
            shared: Default::default(),
            running: AtomicBool::new(false),
            epoch: Default::default(),
            wake: Default::default(),
            existing: OnceLock::new(),
            capable: OnceLock::new(),
            reconciling: Mutex::new(()),
            farm: Default::default(),
            history: Default::default(),
            kept: Default::default(),
            task: Mutex::new(None),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Watcher {
    pub fn status(&self, cfg: &rules::Cfg) -> Status {
        let sh = lock(&self.shared);
        Status {
            running: self.running.load(Ordering::Relaxed),
            clients: sh.clients.clone(),
            rules: rules::Rule::ALL
                .iter()
                .map(|r| RuleStatus {
                    id: r.id(),
                    enabled: cfg.enabled(*r),
                    last_fired_at: sh.last_fired.get(r.id()).copied(),
                })
                .collect(),
        }
    }

    pub(crate) fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn start(&self, app: tauri::AppHandle) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let my = self.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        let wake = Arc::new(tokio::sync::Notify::new());
        *lock(&self.wake) = wake.clone();
        let t = tauri::async_runtime::spawn(win::run(app, self.epoch.clone(), my, wake));
        *lock(&self.task) = Some(t);
    }

    /// `stop`, then wait (at most `max`) for the run's final flush: on exit the vault is
    /// locked next, and a flush after that can't save the window rects.
    pub(crate) async fn stop_wait(&self, max: std::time::Duration) {
        self.stop();
        let t = lock(&self.task).take();
        if let Some(t) = t {
            if tokio::time::timeout(max, t).await.is_err() {
                log::warn!("watcher: final flush did not finish in time");
            }
        }
    }

    /// RMI is about to close this account's client: no drop in the farm summary.
    pub(crate) fn closing(&self, id: &str) {
        lock(&self.farm).closing(id, crate::vault::mono_now());
    }

    /// Auto-relaunch takes this account for dropped.
    pub(crate) fn dropped(&self, id: &str) {
        lock(&self.farm).dropped(id);
    }

    /// The account whose client is `pid`.
    pub(crate) fn account_of(&self, pid: u32) -> Option<String> {
        let sh = lock(&self.shared);
        let c = sh.clients.iter().find(|c| c.pid == pid)?;
        c.account_id.clone()
    }

    /// `watcher_kill` closes a client by its pid.
    pub(crate) fn closing_pid(&self, pid: u32) {
        if let Some(id) = self.account_of(pid) {
            self.closing(&id);
        }
    }

    /// Account `id`'s client shows Roblox's bot check: automation keeps its hands off.
    pub(crate) fn at_check(&self, id: &str) -> bool {
        let sh = lock(&self.shared);
        sh.clients
            .iter()
            .any(|c| c.at_check && c.account_id.as_deref() == Some(id))
    }

    /// Clients that show Roblox's bot check: no click of ours may land there.
    pub(crate) fn checking_pids(&self) -> Vec<u32> {
        let sh = lock(&self.shared);
        let c = sh.clients.iter().filter(|c| c.at_check);
        c.map(|c| c.pid).collect()
    }

    /// One client of account `id`, as a scan would report it.
    #[cfg(test)]
    pub(crate) fn fake_client(&self, id: &str, at_check: bool, lost: bool) {
        lock(&self.shared).clients = vec![ClientInfo {
            pid: 1,
            account_id: Some(id.into()),
            username: None,
            memory_mb: 0,
            title: None,
            started_at: 0,
            game_client: true,
            last_server_event: None,
            at_check,
            lost,
        }];
    }

    /// Accounts whose client lost its server and still stands there.
    pub(crate) fn lost(&self) -> HashSet<String> {
        let sh = lock(&self.shared);
        let on = |lost| {
            sh.clients
                .iter()
                .filter(move |c| c.lost == lost)
                .filter_map(|c| c.account_id.clone())
                .collect::<HashSet<_>>()
        };
        &on(true) - &on(false)
    }

    /// The main window got or lost the focus: true when a farm summary waits.
    pub(crate) fn focus(&self, on: bool) -> bool {
        lock(&self.farm).focus(on, crate::vault::mono_now())
    }

    pub(crate) fn farm_rows(&self) -> Vec<farm::Row> {
        lock(&self.farm).rows()
    }

    pub(crate) fn farm_clear(&self) {
        lock(&self.farm).clear();
    }

    /// Close history (`fires`, `last_fired`) is kept on purpose: a stop/start must not reset
    /// the cooldown that stops a close/relaunch loop.
    pub(crate) fn stop(&self) {
        if self.running.swap(false, Ordering::SeqCst) {
            self.epoch.fetch_add(1, Ordering::SeqCst);
            lock(&self.wake).notify_one();
            self.blank();
            alert::reset();
        }
    }

    /// Run `my` died on its own: mark stopped unless a newer start or stop already happened.
    fn ended(&self, my: u64) {
        let next = self
            .epoch
            .compare_exchange(my, my + 1, Ordering::SeqCst, Ordering::SeqCst);
        if next.is_ok() {
            self.running.store(false, Ordering::SeqCst);
            self.blank();
        }
    }

    /// Nobody watches any more: what a scan found is no longer true.
    fn blank(&self) {
        {
            let mut sh = lock(&self.shared);
            sh.clients.clear();
            sh.running.clear();
            sh.live.stop();
        }
        lock(&self.farm).stop();
        self.unkeep();
    }
}

/// Remember the clients already running now, once per app run (spec: "ignore clients
/// already running when Roblox Multi Instance starts").
pub fn init(app: &tauri::AppHandle) {
    use tauri::Manager;
    let st = app.state::<crate::AppState>();
    let cap = *st
        .watcher
        .capable
        .get_or_init(|| st.platform.capabilities().watcher);
    if cap {
        if let Some(running) = win::running_clients() {
            let _ = st.watcher.existing.set(running);
        }
    }
}

/// Start/stop the scan task to match the settings (`rules::wanted`, and the platform
/// capability), and make a running scan pick up new settings now. Call at startup and after every
/// settings save.
pub fn reconcile(app: &tauri::AppHandle) {
    use tauri::Manager;
    let st = app.state::<crate::AppState>();
    let _g = lock(&st.watcher.reconciling);
    let cap = *st
        .watcher
        .capable
        .get_or_init(|| st.platform.capabilities().watcher);
    let want = cap && rules::wanted(&lock(&st.settings));
    if want {
        st.watcher.start(app.clone());
        lock(&st.watcher.wake).notify_one();
    } else {
        st.watcher.stop();
    }
    #[cfg(windows)]
    win::wake_retitle();
    crate::commands::state_changed(app, &["watcherStatus"]);
}

/// Vault-backed lookup: `accounts[].trackerId` -> `accounts[].id` / `username`.
/// Locked vault = no mapping (clients show as unknown).
pub struct VaultLookup(pub tauri::AppHandle);

impl VaultLookup {
    pub fn unlocked(&self) -> bool {
        use tauri::Manager;
        lock(&self.0.state::<crate::AppState>().vault).is_some()
    }
}

impl AccountLookup for VaultLookup {
    fn by_tracker(&self, tracker: &str) -> Option<(String, String)> {
        use tauri::Manager;
        let st = self.0.state::<crate::AppState>();
        let g = lock(&st.vault);
        g.as_ref()?
            .payload()
            .accounts
            .iter()
            .find(|a| a.tracker_id == tracker)
            .map(|a| (a.id.clone(), a.username.clone()))
    }
}

/// Store a client's last window rect (left, top, right, bottom) on the account. Blocking
/// vault IO: call off the async runtime. Locked vault: ignored.
fn persist_rect(app: &tauri::AppHandle, account_id: &str, rect: [i32; 4]) {
    use crate::accounts::{cmds, Rect};
    use tauri::Manager;
    let [l, t, r, b] = rect;
    let rect = Rect {
        x: l,
        y: t,
        w: r - l,
        h: b - t,
    };
    let st = app.state::<crate::AppState>();
    let start = crate::commands::Gen::now(&st.lock_gen);
    // Err skips the save (locked, unknown account, unchanged).
    let saved = cmds::mutate(&st, start, |p| {
        match p.accounts.iter_mut().find(|a| a.id == account_id) {
            Some(a) if rect_differs(a.window_rect, rect) => {
                a.window_rect = Some(rect);
                Ok(())
            }
            _ => Err(String::new()),
        }
    });
    if saved.is_ok() {
        cmds::emit_changed(app);
    }
}

fn rect_differs(old: Option<crate::accounts::Rect>, new: crate::accounts::Rect) -> bool {
    old != Some(new)
}

/// Auto reconnect of one account whose disconnected client the watcher just closed.
struct RejoinReq {
    id: String,
    name: String,
    tracker: String,
    last_join: Option<(u64, String)>,
    /// `last_join` was a plain public join of the start place (see `Track::plain_join`).
    plain: bool,
    start_place: Option<u64>,
    same_server: bool,
    delay_s: u64,
    /// Disconnect came from `joined_elsewhere` (264/273/276): never unquiet auto-relaunch.
    elsewhere: bool,
    cause: Cause,
    /// Watcher generation that scheduled this reconnect (stale across watcher stop/restart).
    epoch: Arc<AtomicU64>,
    my_epoch: u64,
}

/// Bar (and `use_bar_for_all`) of an auto reconnect. `target`: the account/group saved
/// target exists, `Some(true)` = it is a private server link.
/// A plain public join with no private target: the last place (+ jobId on the first try).
/// Else (private/reserved server, teleport, private target) the saved target, else the
/// start place on any server.
fn reconnect_bar(
    last_join: Option<(u64, String)>,
    plain: bool,
    start_place: Option<u64>,
    target: Option<bool>,
    same_server: bool,
) -> (crate::launch::resolve::Bar, bool) {
    use crate::launch::resolve::{Bar, Mode};
    match (
        last_join.filter(|_| plain && target != Some(true)),
        start_place,
    ) {
        (Some((place, job)), _) => (
            Bar {
                destination: place.to_string(),
                server: if same_server { job } else { String::new() },
                mode: if same_server {
                    Mode::Specific
                } else {
                    Mode::Any
                },
                ..Default::default()
            },
            true,
        ),
        (None, Some(place)) if target.is_none() => (
            Bar {
                destination: place.to_string(),
                server: String::new(),
                mode: Mode::Any,
                ..Default::default()
            },
            true,
        ),
        _ => (Bar::default(), false),
    }
}

/// Account `id`'s saved target for `reconnect_bar` (`Some(true)` = private link); outer
/// `None` = its login is not at hand (vault locked, account gone).
fn saved_target(st: &crate::AppState, id: &str) -> Option<Option<bool>> {
    kept::accounts(st, |p| {
        let a = p.accounts.iter().find(|a| a.id == id)?;
        Some(crate::accounts::target_for(p, a).map(|t| t.private_link.is_some()))
    })
    .flatten()
}

/// The private server account `id` was launched to: every way back leads there again.
fn last_private(st: &crate::AppState, id: &str) -> Option<String> {
    kept::accounts(st, |p| {
        let a = p.accounts.iter().find(|a| a.id == id)?;
        a.last_private.clone()
    })
    .flatten()
}

/// A friend disconnected account `id` (vault locked = false).
fn friend_paused(st: &crate::AppState, id: &str) -> bool {
    lock(&st.vault)
        .as_ref()
        .is_some_and(|v| crate::accounts::friend_paused(v.payload(), id))
}

/// A reconnect has somewhere to go: a bar from the log, or the saved target. Checked
/// before the close, so a client is never closed for a launch that can't happen.
fn has_destination(
    last_join: Option<(u64, String)>,
    plain: bool,
    start_place: Option<u64>,
    target: Option<bool>,
) -> bool {
    target.is_some() || reconnect_bar(last_join, plain, start_place, target, false).1
}

/// Username only while the vault is currently unlocked; account id when locked.
fn log_who<'a>(st: &crate::AppState, id: &'a str, name: &'a str) -> &'a str {
    if lock(&st.vault).is_some() {
        name
    } else {
        id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RejoinOutcome {
    /// Client already running/launched, or moved to another device: no hand-back.
    Done,
    /// A friend paused it: stay quiet.
    KeepQuiet,
    /// Gave up, its launch kept failing, or the watcher went off: auto-relaunch (its own
    /// switch) takes over, unless `elsewhere`.
    Handback,
    /// The vault was locked under the launch, which ends every launch: once more.
    Again,
    /// The launch failed, as it does while Roblox has trouble: once more, a bit later.
    Later,
}

/// Seconds before each new try of a reconnect whose launch failed.
const LATER: [u64; 5] = [30, 60, 120, 300, 600];
/// How long a reconnect waits for the internet.
const OFFLINE_MAX: std::time::Duration = std::time::Duration::from_secs(12 * 3600);

/// How the finished launch of a reconnect went.
fn after_launch(status: &serde_json::Value) -> RejoinOutcome {
    if status["launched"].as_u64().unwrap_or(0) > 0 {
        RejoinOutcome::Done
    } else if status["failed"].as_u64().unwrap_or(0) > 0
        && status["message"] != crate::launch::launcher::EXPIRED
    {
        RejoinOutcome::Later
    } else {
        RejoinOutcome::Handback // stopped by the user, or its login has to be renewed first
    }
}

fn should_handback(elsewhere: bool, outcome: RejoinOutcome) -> bool {
    !elsewhere && outcome == RejoinOutcome::Handback
}

/// Reconnects under way. Their client is closed already and they still need its login, for as
/// long as a fullscreen game or the network holds them up (see `vault::clients_running` and
/// `kept`).
static REJOINS: Mutex<Vec<UnderWay>> = Mutex::new(Vec::new());

/// What holds a reconnect up. Its account's row says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Wait {
    Internet,
    /// Its launch failed, as it does while Roblox has trouble: another try follows.
    Roblox,
    /// A fullscreen game is in front (`watcher.waitForGame`).
    Game,
}

struct UnderWay {
    no: u64,
    account: String,
    wait: Option<Wait>,
    /// Its launch, once that is on its way.
    batch: Option<String>,
}

pub(crate) struct Rejoining(u64);
impl Rejoining {
    pub(crate) fn start(id: &str) -> Self {
        static NO: AtomicU64 = AtomicU64::new(0);
        let no = NO.fetch_add(1, Ordering::Relaxed);
        lock(&REJOINS).push(UnderWay {
            no,
            account: id.to_owned(),
            wait: None,
            batch: None,
        });
        Self(no)
    }
    /// What account `id` waits for.
    pub(crate) fn waits(id: &str) -> Option<Wait> {
        lock(&REJOINS).iter().find(|r| r.account == id)?.wait
    }
    /// It waits for `on` now, `None` = it goes on. True: that is new.
    fn hold(&self, on: Option<Wait>) -> bool {
        lock(&REJOINS)
            .iter_mut()
            .find(|r| r.no == self.0)
            .is_some_and(|r| std::mem::replace(&mut r.wait, on) != on)
    }
    pub(crate) fn any() -> bool {
        !lock(&REJOINS).is_empty()
    }
    pub(crate) fn has(id: &str) -> bool {
        lock(&REJOINS).iter().any(|r| r.account == id)
    }
    /// This account is not wanted back any more: its preset stops, or a person launches it.
    pub(crate) fn call_off(id: &str) {
        lock(&REJOINS).retain(|r| {
            if r.account == id {
                r.batch.as_deref().map(crate::launch::launcher::cancel);
            }
            r.account != id
        });
    }
    /// Nobody called it off.
    fn wanted(&self) -> bool {
        lock(&REJOINS).iter().any(|r| r.no == self.0)
    }
    /// Its launch is on its way: one called off just now is cancelled.
    fn launching(&self, batch: &str) {
        match lock(&REJOINS).iter_mut().find(|r| r.no == self.0) {
            Some(r) => r.batch = Some(batch.to_owned()),
            None => crate::launch::launcher::cancel(batch),
        }
    }
}
impl Drop for Rejoining {
    fn drop(&mut self) {
        lock(&REJOINS).retain(|r| r.no != self.0);
    }
}

/// Wait out the delay (and for the network), then relaunch through the launcher (TURN
/// serializes it with every other batch); target per `reconnect_bar`. Stands down if the
/// account already has a client or an RMI launch, or is called off. Every give-up hands the
/// account back to auto-relaunch, unless a friend paused it or it joined elsewhere.
async fn rejoin(app: tauri::AppHandle, mut r: RejoinReq, under_way: Rejoining) {
    use tauri::Manager;
    let (mut again, mut later) = ([2, 2].into_iter(), LATER.into_iter());
    let hold = |on| {
        if under_way.hold(on) {
            crate::accounts::cmds::emit_changed(&app);
        }
    };
    let outcome = loop {
        let outcome = rejoin_go(&app, &r, &under_way, &hold).await;
        let wait = match outcome {
            _ if !under_way.wanted() => break RejoinOutcome::KeepQuiet,
            RejoinOutcome::Again => again.next(),
            RejoinOutcome::Later => later.next(),
            o => break o,
        };
        let Some(s) = wait else {
            break RejoinOutcome::Handback;
        };
        if outcome == RejoinOutcome::Later {
            hold(Some(Wait::Roblox));
        }
        r.delay_s = s;
    };
    hold(None);
    if should_handback(r.elsewhere, outcome) {
        app.state::<crate::AppState>()
            .automation
            .relaunch
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .unquiet(&r.name);
    }
}

/// `rejoin` body.
async fn rejoin_go(
    app: &tauri::AppHandle,
    r: &RejoinReq,
    under_way: &Rejoining,
    hold: &(impl Fn(Option<Wait>) + Sync),
) -> RejoinOutcome {
    use std::time::Duration;
    use tauri::{Emitter, Manager};
    let still_live = || r.epoch.load(Ordering::SeqCst) == r.my_epoch && under_way.wanted();
    tokio::time::sleep(Duration::from_secs(r.delay_s)).await;
    if !still_live() {
        return RejoinOutcome::Handback;
    }
    // watcher.waitForGame: no launch while a fullscreen app (a game) is in front; every
    // check below runs fresh once it is gone. Stop waiting immediately on lock/pause/stop.
    let wait = || async {
        if !still_live() {
            return false;
        }
        let st = app.state::<crate::AppState>();
        let on = {
            let s = lock(&st.settings);
            s.pointer("/watcher/waitForGame") == Some(&serde_json::Value::Bool(true))
                && r.cause.wanted(&s)
        };
        if !on
            || !kept::known(&st, &r.id)
            || friend_paused(&st, &r.id)
            || st.automation.handed_over(&r.id)
        {
            return false;
        }
        // Process and window queries: off the async workers.
        tauri::async_runtime::spawn_blocking(|| {
            other_app_front().is_some_and(|(h, _)| win::fullscreen(h))
        })
        .await
        .unwrap_or(false)
    };
    let st = app.state::<crate::AppState>();
    let t0 = tokio::time::Instant::now();
    // Until the vault check below, the vault may be locked: account id in logs, not the name.
    loop {
        if wait().await {
            log::info!(
                "watcher: a fullscreen app is in front; holding reconnect of {}",
                r.id
            );
            hold(Some(Wait::Game));
            while wait().await {
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
        if !still_live() {
            return RejoinOutcome::Handback;
        }
        if crate::automation::relaunch::online().await {
            break;
        }
        hold(Some(Wait::Internet));
        if t0.elapsed() >= OFFLINE_MAX || !r.cause.wanted(&lock(&st.settings)) {
            log::warn!("watcher: still offline; not reconnecting {}", r.id);
            return RejoinOutcome::Handback;
        }
        let long = t0.elapsed() > Duration::from_secs(600);
        tokio::time::sleep(Duration::from_secs(if long { 10 } else { 2 })).await;
    }
    hold(None);
    if !still_live() {
        return RejoinOutcome::Handback;
    }
    // Turned off during the wait (the watcher itself too: its stop does not end this task).
    if !r.cause.wanted(&lock(&st.settings)) {
        return RejoinOutcome::Handback;
    }
    if friend_paused(&st, &r.id) {
        log::info!("watcher: {} is friend-paused; not reconnecting", r.id);
        return RejoinOutcome::KeepQuiet;
    }
    let Some(target) = saved_target(&st, &r.id) else {
        log::info!("watcher: vault locked; not reconnecting {}", r.id);
        return RejoinOutcome::Handback;
    };
    let private = last_private(&st, &r.id);
    // The saved target may have been cleared during the delay.
    if private.is_none() && !has_destination(r.last_join.clone(), r.plain, r.start_place, target) {
        log::info!(
            "watcher: not reconnecting {}: no destination known",
            log_who(&st, &r.id, &r.name)
        );
        return RejoinOutcome::Handback;
    }
    let (bar, all) = match private {
        Some(link) => crate::launch::private::bar(link),
        None => reconnect_bar(
            r.last_join.clone(),
            r.plain,
            r.start_place,
            target,
            r.same_server,
        ),
    };
    let (a, tracker) = (app.clone(), r.tracker.clone());
    // Foreground before the launch (guarded only when it is not Roblox or RMI), and its pids;
    // both block, so off the async workers.
    let (prev, pids) = tauri::async_runtime::spawn_blocking(move || {
        let pids = a.state::<crate::AppState>().platform.tracked_pids(&tracker);
        (other_app_front(), pids)
    })
    .await
    .unwrap_or((None, None));
    if !still_live() {
        return RejoinOutcome::Handback;
    }
    let Some(pids) = pids else {
        // Unknown is not "none run": no launch over a client that may still be there.
        log::warn!(
            "watcher: process list unreadable; not reconnecting {} yet",
            log_who(&st, &r.id, &r.name)
        );
        return RejoinOutcome::Later;
    };
    if !pids.is_empty() {
        log::info!(
            "watcher: {} already has a client; not reconnecting",
            log_who(&st, &r.id, &r.name)
        );
        return RejoinOutcome::Done;
    }
    // A queued / validating RMI launch has no process yet. Not its grace: that may belong to
    // the launch whose client was just closed.
    if st.automation.own_running(&r.id) {
        log::info!(
            "watcher: {} has an RMI launch; not reconnecting",
            log_who(&st, &r.id, &r.name)
        );
        return RejoinOutcome::Done;
    }
    // Another computer took it meanwhile (Run here there, Run on, or a paired computer's
    // plain Play it reports): it stays closed here.
    let uid = kept::accounts(&st, |p| p.accounts.iter().find(|a| a.id == r.id)?.user_id).flatten();
    let elsewhere = uid.is_some_and(|u| st.remote.running_elsewhere().iter().any(|(i, _)| *i == u));
    if elsewhere || st.automation.handed_over(&r.id) {
        log::info!(
            "watcher: {} runs on another computer now; not reconnecting",
            log_who(&st, &r.id, &r.name)
        );
        return RejoinOutcome::Done;
    }
    // A pause can land while the close ran: start_batch would clear it.
    if friend_paused(&st, &r.id) {
        log::info!(
            "watcher: {} is friend-paused; not reconnecting",
            log_who(&st, &r.id, &r.name)
        );
        return RejoinOutcome::KeepQuiet;
    }
    let gen = crate::commands::Gen::now(&st.lock_gen);
    let how = crate::launch::launcher::How {
        rejoin: true,
        ..Default::default()
    };
    let ids = vec![r.id.clone()];
    let batch = crate::launch::launcher::start_batch_how(app, ids, bar, all, how, HashMap::new());
    let batch = match batch {
        Ok(b) => b,
        Err(_) if !gen.current(&st.lock_gen) => return RejoinOutcome::Again,
        Err(e) => {
            log::warn!(
                "watcher: reconnect of {} failed: {e}",
                log_who(&st, &r.id, &r.name)
            );
            return RejoinOutcome::Handback;
        }
    };
    under_way.launching(&batch);
    // Every 20 minutes and as expected: no message for an idle kick.
    if r.cause != Cause::Idle && lock(&st.vault).is_some() {
        let _ = app.emit(
            "watcher://reconnect",
            serde_json::json!({ "username": r.name }),
        );
    }
    if let Some((prev, _)) = prev {
        let (b, tracker) = (batch.clone(), r.tracker.clone());
        let _ = tauri::async_runtime::spawn_blocking(move || keep_focus(prev, &tracker, &b)).await;
    }
    // Follow the batch to its end (at most 10 min): no launch = hand back.
    for _ in 0..600 {
        match crate::launch::launcher::batch_status(&batch) {
            Some(v) if v["done"] == true => {
                return match after_launch(&v) {
                    RejoinOutcome::Done => RejoinOutcome::Done,
                    _ if !gen.current(&st.lock_gen) => RejoinOutcome::Again,
                    o => o,
                };
            }
            None => return RejoinOutcome::Done, // evicted: unknown, don't risk a second launch
            _ => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    }
    RejoinOutcome::Done
}

/// The foreground window and its pid, unless it is RMI or a Roblox client.
fn other_app_front() -> Option<(isize, u32)> {
    win::foreground().filter(|(_, pid)| {
        *pid != std::process::id() && {
            #[cfg(windows)]
            {
                !crate::platform::windows::is_player_pid(*pid)
            }
            #[cfg(not(windows))]
            {
                let mut s = sysinfo::System::new();
                let p = sysinfo::Pid::from_u32(*pid);
                s.refresh_processes_specifics(
                    sysinfo::ProcessesToUpdate::Some(&[p]),
                    true,
                    sysinfo::ProcessRefreshKind::nothing(),
                );
                !s.process(p)
                    .is_some_and(|p| p.name().eq_ignore_ascii_case(PROCESS_NAME))
            }
        }
    })
}

/// Until the batch ends (+30 s, at most 10 min): if the new client takes the foreground
/// from `prev`, hand it back. Stops when the user moves to any other window, and after
/// the first hand-back, or the fifth when `prev` is fullscreen (a game: the client may
/// grab again while it loads; more than that is the user wanting the client).
// ponytail: a 50 ms poll, not a WinEvent hook (no message loop to run). Best effort:
// Windows' foreground lock can refuse SetForegroundWindow to a background process, so the
// fallback minimizes the new client (its restore rect, restoreWindowRect and Grid
// Arrange's SW_RESTORE stay intact). A bootstrapper window first is not covered.
fn keep_focus(prev: isize, tracker: &str, batch: &str) {
    use std::time::{Duration, Instant};
    let hard = Instant::now() + Duration::from_secs(600);
    let (mut end, mut gave, mut n) = (hard, 0u32, 0u32);
    let game = win::fullscreen(prev);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
        n += 1;
        if end == hard && n % 10 == 0 {
            match crate::launch::launcher::batch_status(batch) {
                Some(v) if v["done"] == true => {
                    if v["launched"].as_u64().unwrap_or(0) == 0 {
                        return; // reconnect batch failed/cancelled: nothing will grab focus
                    }
                    end = Instant::now() + Duration::from_secs(30);
                }
                None => end = Instant::now() + Duration::from_secs(30),
                _ => {}
            }
        }
        match win::foreground() {
            Some((fg, _)) if fg == prev => {}
            Some((fg, pid)) if win::is_tracked(pid, tracker) => {
                win::refocus(prev, fg);
                if gave == 0 {
                    log::info!("watcher: gave the foreground back after reconnect");
                }
                gave += 1;
                if !game || gave >= 5 {
                    return;
                }
            }
            Some(_) => return,
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reconnect_can_be_called_off() {
        let (a, b) = (Rejoining::start("off-a"), Rejoining::start("off-b"));
        a.launching("off-batch");
        Rejoining::call_off("off-a");
        assert!(!a.wanted() && !Rejoining::has("off-a"));
        assert!(b.wanted() && Rejoining::has("off-b"));
        // The next one of that account is its own: the old one ending leaves it alone.
        let next = Rejoining::start("off-a");
        drop(a);
        assert!(next.wanted() && Rejoining::has("off-a"));
    }

    #[test]
    fn a_held_up_reconnect_says_what_it_waits_for() {
        let r = Rejoining::start("wait-a");
        assert_eq!(Rejoining::waits("wait-a"), None);
        assert!(r.hold(Some(Wait::Internet)));
        assert!(!r.hold(Some(Wait::Internet)), "nothing new to show");
        assert_eq!(Rejoining::waits("wait-a"), Some(Wait::Internet));
        assert!(r.hold(None));
        assert!(!r.hold(None));
        assert!(r.hold(Some(Wait::Roblox)));
        Rejoining::call_off("wait-a");
        assert_eq!(Rejoining::waits("wait-a"), None);
        assert!(!r.hold(Some(Wait::Roblox)), "called off");
    }

    #[test]
    fn a_failed_reconnect_launch_is_tried_again() {
        let after = |launched, failed, cancelled, message| {
            after_launch(&serde_json::json!({
                "launched": launched, "failed": failed, "cancelled": cancelled, "message": message
            }))
        };
        use RejoinOutcome::*;
        assert_eq!(after(1, 0, 0, None), Done);
        assert_eq!(after(0, 1, 0, Some("Roblox had a problem.")), Later);
        assert_eq!(after(0, 0, 1, None), Handback, "the user cancelled it");
        let expired = Some(crate::launch::launcher::EXPIRED);
        assert_eq!(after(0, 1, 0, expired), Handback, "sign in first");
    }

    #[test]
    fn rejoin_skips_friend_paused() {
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_state(
            d.path(),
            crate::roblox::RobloxClient::new(crate::roblox::BaseUrls::prod()),
        );
        let acct = serde_json::from_value(serde_json::json!({"id": "A"})).unwrap();
        let mut g = lock(&st.vault);
        g.as_mut().unwrap().payload_mut().accounts.push(acct);
        drop(g);
        assert!(!friend_paused(&st, "A"));
        lock(&st.vault).as_mut().unwrap().payload_mut().accounts[0].friend_paused = true;
        assert!(friend_paused(&st, "A"));
        assert!(!friend_paused(&st, "nope"));
    }

    #[test]
    fn rect_only_if_changed() {
        use crate::accounts::Rect;
        let r = Rect {
            x: 1,
            y: 2,
            w: 3,
            h: 4,
        };
        assert!(rect_differs(None, r));
        assert!(!rect_differs(Some(r), r));
        assert!(rect_differs(Some(Rect { x: 0, ..r }), r));
    }

    #[test]
    fn reconnect_bar_decisions() {
        use crate::launch::resolve::Mode;
        let j = || Some((5u64, "job".to_string()));
        let b = |lj, plain, sp, t, same| {
            let (b, all) = reconnect_bar(lj, plain, sp, t, same);
            (b.destination, b.server, b.mode, all)
        };
        let s = |x: &str| x.to_string();
        // plain public join: last place, jobId on the first try only
        assert_eq!(
            b(j(), true, Some(5), None, true),
            (s("5"), s("job"), Mode::Specific, true)
        );
        assert_eq!(
            b(j(), true, Some(5), Some(false), false),
            (s("5"), s(""), Mode::Any, true)
        );
        // private target wins over a plain join
        assert_eq!(
            b(j(), true, Some(5), Some(true), true),
            (s(""), s(""), Mode::default(), false)
        );
        // private server / teleport: saved target, else the start place on any server
        assert_eq!(
            b(j(), false, Some(1), Some(false), true),
            (s(""), s(""), Mode::default(), false)
        );
        assert_eq!(
            b(j(), false, Some(1), None, true),
            (s("1"), s(""), Mode::Any, true)
        );
        assert_eq!(
            b(None, true, None, None, true),
            (s(""), s(""), Mode::default(), false)
        );
    }

    #[test]
    fn tracker_variants() {
        let t = |s: &str| tracker_from_cmdline(s);
        assert_eq!(
            t("RobloxPlayerBeta.exe roblox-player:1+launchmode:play+gameinfo:abc+browsertrackerid:123456789+robloxLocale:en_us"),
            Some("123456789".into())
        );
        assert_eq!(t("x.exe --browsertrackerid 42 --app"), Some("42".into()));
        assert_eq!(t("x.exe --browsertrackerid=77"), Some("77".into()));
        assert_eq!(
            t("x.exe --app -t tok -j url -b 555 --launchtime=1"),
            Some("555".into())
        );
        assert_eq!(t("BROWSERTRACKERID:9"), Some("9".into()));
    }

    #[test]
    fn game_vs_tray_client() {
        assert!(is_game_client(
            "x.exe --app -t tok -j https://x -b 5 --launchtime=1"
        ));
        assert!(is_game_client("x.exe roblox-player:1+launchmode:play"));
        assert!(!is_game_client("x.exe roblox-player:1+launchmode:app"));
        assert!(is_game_client(
            "x.exe roblox-player:1+launchmode:app+browsertrackerid:7"
        ));
        assert!(is_home_launch(
            "x.exe roblox-player:1+launchmode:app+browsertrackerid:7"
        ));
        assert!(!is_home_launch(
            "x.exe roblox-player:1+launchmode:play+browsertrackerid:7"
        ));
        assert!(is_game_client("x.exe --play -t tok"));
        assert!(!is_game_client(
            "C:/Roblox/Versions/v/RobloxPlayerBeta.exe --app"
        ));
        assert!(!is_game_client(""));
        // the tray app's own log must not look like a server event either
        let line = "2026-10-20T06:23:08.324Z,0.324703,5b84,6,Info [FLog::Systray] Systray initialized in sync mode";
        assert_eq!(logparse::LogRules::embedded().classify(line), None);
    }

    #[test]
    fn tracker_absent() {
        assert_eq!(tracker_from_cmdline("x.exe --app -b notnum"), None);
        assert_eq!(tracker_from_cmdline("x.exe --sub-b 12"), None);
        assert_eq!(tracker_from_cmdline(""), None);
    }

    #[test]
    fn player_log_names() {
        assert!(is_player_log(
            "0.744.0.7441080_20261024T070146Z_Player_3E7C8_last.log"
        ));
        assert!(!is_player_log(
            "0.744.0.7441080_20261024T070146Z_Player_BC909_CrashHandler_last.log"
        ));
        assert!(!is_player_log("RobloxPlayerInstaller_E5283.log"));
        assert!(!is_player_log("cacert.pem"));
    }

    fn f(n: &str, c: i64) -> (PathBuf, i64) {
        (PathBuf::from(format!("x_Player_{n}_last.log")), c)
    }

    #[test]
    fn pick_log_nearest_player_log() {
        let none = HashSet::new();
        let crash = (PathBuf::from("x_Player_C_CrashHandler_last.log"), 1_000_000);
        let files = vec![
            crash,
            f("old", 900_000),
            f("a", 1_010_000),
            f("b", 1_002_000),
        ];
        assert_eq!(
            pick_log(&files, 1_000_000, &none),
            Some(files[3].0.as_path())
        );
        // crash handler alone is never picked
        assert_eq!(pick_log(&files[..1], 1_000_000, &none), None);
        // too old
        assert_eq!(pick_log(&files[1..2], 1_000_000, &none), None);
    }

    #[test]
    fn pick_log_prefers_after_start_and_skips_claimed() {
        let files = vec![f("before", 997_000), f("after", 1_004_000)];
        let none = HashSet::new();
        // 3 s before vs 4 s after: after wins because created >= started is preferred
        assert_eq!(
            pick_log(&files, 1_000_000, &none),
            Some(files[1].0.as_path())
        );
        let claimed = HashSet::from([files[1].0.clone()]);
        assert_eq!(
            pick_log(&files, 1_000_000, &claimed),
            Some(files[0].0.as_path())
        );
        // ms precision: 400 ms apart still ordered
        let t = vec![f("p", 1_000_700), f("q", 1_000_300)];
        assert_eq!(pick_log(&t, 1_000_000, &none), Some(t[1].0.as_path()));
    }

    #[test]
    fn pick_log_same_second_batch_keeps_each_own_log() {
        // Two clients started 500 ms apart within one second, each log 50 ms after start.
        let files = vec![f("b", 1_000_650), f("a", 1_000_150)];
        let none = HashSet::new();
        assert_eq!(
            pick_log(&files, 1_000_100, &none),
            Some(files[1].0.as_path())
        );
        assert_eq!(
            pick_log(&files, 1_000_600, &none),
            Some(files[0].0.as_path())
        );
    }

    #[test]
    fn log_settled_only_at_or_after_start() {
        assert!(log_settled(1_000_000, 1_000_000));
        assert!(log_settled(1_000_001, 1_000_000));
        assert!(!log_settled(999_999, 1_000_000));
        // Same-second launch: foreign log created 450 ms before this client started is not settled.
        assert!(!log_settled(1_000_150, 1_000_600));
    }

    #[test]
    fn destination_from_target_or_bar() {
        assert!(
            has_destination(None, false, None, Some(true)),
            "saved target"
        );
        assert!(has_destination(None, false, None, Some(false)));
        assert!(has_destination(None, true, Some(1), None), "start place");
        assert!(!has_destination(None, true, None, None));
        assert!(
            !has_destination(Some((5, "j".into())), false, None, None),
            "private join, no target"
        );
    }

    #[test]
    fn status_lists_rules_with_last_fired() {
        let w = Watcher::default();
        lock(&w.shared).last_fired.insert("lowMemory", 123);
        let cfg =
            rules::Cfg::from_settings(&serde_json::json!({"watcher": {"closeLowMemory": true}}));
        let s = w.status(&cfg);
        assert!(!s.running);
        assert_eq!(s.rules.len(), rules::Rule::ALL.len());
        let low = s.rules.iter().find(|r| r.id == "lowMemory").unwrap();
        assert!(low.enabled);
        assert_eq!(low.last_fired_at, Some(123));
        let no = s.rules.iter().find(|r| r.id == "noServer").unwrap();
        assert!(!no.enabled && no.last_fired_at.is_none());
    }

    #[test]
    fn stale_run_cannot_end_newer_one() {
        let w = Watcher::default();
        w.running.store(true, Ordering::SeqCst);
        w.epoch.store(5, Ordering::SeqCst);
        w.ended(4);
        assert!(w.running.load(Ordering::SeqCst), "run 4 is stale");
        w.ended(5);
        assert!(!w.running.load(Ordering::SeqCst));
        assert_eq!(w.epoch.load(Ordering::SeqCst), 6);
        // stop bumps the epoch only when running
        w.running.store(true, Ordering::SeqCst);
        w.stop();
        assert_eq!(w.epoch.load(Ordering::SeqCst), 7);
        w.stop();
        assert_eq!(w.epoch.load(Ordering::SeqCst), 7, "already stopped");
    }

    #[test]
    fn pick_log_window_edges_inclusive() {
        let none = HashSet::new();
        let start = 1_000_000;
        let at = |c: i64| vec![f("x", c)];
        // [start - 5 s, start + 120 s], both ends included
        assert!(pick_log(&at(start - LOG_BEFORE_MS), start, &none).is_some());
        assert!(pick_log(&at(start - LOG_BEFORE_MS - 1), start, &none).is_none());
        assert!(pick_log(&at(start + LOG_AFTER_MS), start, &none).is_some());
        assert!(pick_log(&at(start + LOG_AFTER_MS + 1), start, &none).is_none());
    }

    #[test]
    fn tracker_bare_flag_at_start() {
        assert_eq!(tracker_from_cmdline("-b 7 --app"), Some("7".into()));
        assert_eq!(tracker_from_cmdline("-b"), None);
    }
}
