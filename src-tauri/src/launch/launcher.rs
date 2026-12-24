//! Batch launcher (spec §6.3): per account validate → FPS → replace previous → ticket →
//! URI → open → optional window rect, staggered by `/launch/delayMs`, cancellable.

use super::clientsettings::write_fps;
use super::dest::{parse_destination, Destination};
use super::recents::{self, Recent};
use super::resolve::{
    cached_place, effective_bar, join_request_checked, place_info, preview_checked, Bar, Preview,
    ResolveError, Scans,
};
use super::uri::{build_launch_uri, build_place_launcher_url};
use crate::accounts::cmds::{expire_session, mutate};
use crate::accounts::{new_id, now_iso, SessionState};
use crate::commands::{ensure_multi, guard, CmdResult, Gen, LOCKED};
use crate::platform::RobloxInstall;
use crate::roblox::{
    api::{auth, users},
    RobloxError, Secret,
};
use crate::vault::model::VaultPayload;
use crate::AppState;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub batch_id: String,
    pub account_id: String,
    /// queued | validating | launching | launched | failed | cancelled
    pub state: &'static str,
    pub message: Option<String>,
    pub game_name: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Done {
    pub batch_id: String,
    pub launched: usize,
    pub failed: usize,
    pub cancelled: usize,
}

/// Why one account didn't launch.
#[derive(Debug, PartialEq)]
pub enum Fail {
    /// User-facing message.
    Error(String),
    Cancelled,
}

impl From<String> for Fail {
    fn from(s: String) -> Self {
        Fail::Error(s)
    }
}

impl From<&str> for Fail {
    fn from(s: &str) -> Self {
        Fail::Error(s.into())
    }
}

/// Runs `launch` for each id in order, starts at least `delay` apart. `launch` returns the
/// game name or why it didn't launch; one failure never stops the batch. Once `launch` has
/// handed the URI to the OS it can no longer be cancelled.
pub async fn run_batch<F, Fut>(
    batch_id: &str,
    ids: Vec<String>,
    delay: Duration,
    cancel: &CancellationToken,
    emit: &(dyn Fn(Progress) + Send + Sync),
    launch: F,
) -> Done
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Result<Option<String>, Fail>>,
{
    let p = |id: &str, state, message, game_name| Progress {
        batch_id: batch_id.into(),
        account_id: id.into(),
        state,
        message,
        game_name,
    };
    for id in &ids {
        emit(p(id, "queued", None, None));
    }
    let mut d = Done {
        batch_id: batch_id.into(),
        ..Default::default()
    };
    let mut next = tokio::time::Instant::now();
    for id in ids {
        if !cancel.is_cancelled() {
            cancel
                .run_until_cancelled(tokio::time::sleep_until(next))
                .await;
        }
        if cancel.is_cancelled() {
            d.cancelled += 1;
            emit(p(&id, "cancelled", None, None));
            continue;
        }
        next = tokio::time::Instant::now() + delay;
        match launch(id.clone()).await {
            Ok(game) => {
                d.launched += 1;
                emit(p(&id, "launched", None, game));
            }
            Err(Fail::Error(m)) => {
                // Failed before opening a client: don't hold the next account for the stagger delay.
                next = tokio::time::Instant::now();
                d.failed += 1;
                emit(p(&id, "failed", Some(m), None));
            }
            Err(Fail::Cancelled) => {
                d.cancelled += 1;
                emit(p(&id, "cancelled", None, None));
            }
        }
    }
    d
}

/// Where to write ClientAppSettings.json: always on a vanilla install (so the custom file is
/// merged every launch), never under a bootstrapper (it owns it).
pub fn settings_dir(install: Option<&RobloxInstall>) -> Option<PathBuf> {
    install
        .filter(|i| i.bootstrapper.is_none())?
        .version_dir
        .clone()
}

/// FPS cap and graphics level (1-10) to start this account's client with; the account's own
/// beats the global one, `None` leaves Roblox's value.
pub fn start_caps(acc_fps: Option<u32>, acc_q: Option<u8>, s: &Value) -> (Option<u32>, Option<u8>) {
    let fps = flag(s, "/fps/unlock").then(|| num(s, "/fps/value", 60) as u32);
    let q = flag(s, "/graphics/set").then(|| num(s, "/graphics/level", 1) as u8);
    (acc_fps.or(fps), acc_q.or(q))
}

const PROGRESS: &str = "launch://progress";
const DONE: &str = "launch://done";
pub(crate) const EXPIRED: &str = "Session expired. Sign in again.";

static BATCHES: LazyLock<Mutex<HashMap<String, CancellationToken>>> =
    LazyLock::new(Default::default);
/// Process-global guard for tests that call `cancel_all()` vs tests asserting a real batch outcome.
#[cfg(test)]
pub(crate) static LIVE_BATCHES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Accounts with a launch in progress, across batches.
static IN_FLIGHT: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// A launch batch is running or waiting its turn.
pub fn busy() -> bool {
    !BATCHES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_empty()
}

/// After a batch ends, how long its accounts stay "ours" for auto-relaunch (old client
/// exit, socket drop).
pub const OWN_GRACE: Duration = Duration::from_secs(30);

/// Error code: this account already has a launch running.
pub const LAUNCH_BUSY: &str = "LAUNCH_BUSY";

struct Flight(String);

impl Flight {
    fn take(id: &str) -> Option<Self> {
        let mut g = IN_FLIGHT.lock().unwrap_or_else(PoisonError::into_inner);
        g.insert(id.to_owned()).then(|| Flight(id.to_owned()))
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        IN_FLIGHT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

/// What the launcher needs from the app: state + events. `AppHandle` in the app, a fake in tests.
pub trait Host: Clone + Send + Sync + 'static {
    fn st(&self) -> &AppState;
    fn emit_json(&self, event: &str, payload: Value);
    /// Fetch missing account headshots in the background.
    fn kick_headshots(&self) {}
}

impl Host for AppHandle {
    fn st(&self) -> &AppState {
        self.state::<AppState>().inner()
    }
    fn kick_headshots(&self) {
        crate::accounts::sync::kick_headshots(self);
    }
    fn emit_json(&self, event: &str, payload: Value) {
        if let Err(e) = Emitter::emit(self, event, payload) {
            log::warn!("could not emit {event}: {e}");
        }
    }
}

fn emit<H: Host>(h: &H, event: &str, p: impl Serialize) {
    let v = serde_json::to_value(p).unwrap_or_default();
    if event == PROGRESS || event == DONE {
        record(event == DONE, &v);
    }
    h.emit_json(event, v);
}

/// Last progress per batch (and its Done), for the API's `GET /v1/launches/{id}`.
static STATUS: LazyLock<Mutex<VecDeque<(String, Value)>>> = LazyLock::new(Default::default);
static STATUS_DONE: LazyLock<std::sync::Condvar> = LazyLock::new(std::sync::Condvar::new);
const STATUS_MAX: usize = 200;

fn status_slot<'a>(g: &'a mut VecDeque<(String, Value)>, id: &str) -> &'a mut Value {
    let i = match g.iter().position(|(b, _)| b == id) {
        Some(i) => i,
        None => {
            if g.len() >= STATUS_MAX {
                // Oldest finished batch first: a still-queued one must stay visible.
                let j = g.iter().position(|(_, v)| v["done"] == true).unwrap_or(0);
                g.remove(j);
            }
            g.push_back((
                id.to_owned(),
                serde_json::json!({ "launchId": id, "done": false }),
            ));
            g.len() - 1
        }
    };
    &mut g[i].1
}

/// Record initial `"queued"` state for all accounts in a batch under one lock acquisition.
fn record_queued_batch(batch_id: &str, account_ids: &[String]) {
    if account_ids.is_empty() {
        return;
    }
    let mut g = STATUS.lock().unwrap_or_else(PoisonError::into_inner);
    let e = status_slot(&mut g, batch_id);
    if let Some(last) = account_ids.last() {
        e["accountId"] = last.clone().into();
        e["state"] = "queued".into();
        e["message"] = Value::Null;
        e["gameName"] = Value::Null;
    }
    let accs = e
        .as_object_mut()
        .expect("object")
        .entry("accounts")
        .or_insert_with(|| Value::Object(Default::default()))
        .as_object_mut()
        .expect("object");
    for id in account_ids {
        accs.insert(
            id.clone(),
            serde_json::json!({ "state": "queued", "message": null, "gameName": null }),
        );
    }
}

fn record(done: bool, v: &Value) {
    let Some(id) = v["batchId"].as_str() else {
        return;
    };
    let mut g = STATUS.lock().unwrap_or_else(PoisonError::into_inner);
    let e = status_slot(&mut g, id);
    if done {
        e["done"] = true.into();
        for k in ["launched", "failed", "cancelled"] {
            e[k] = v[k].clone();
        }
        STATUS_DONE.notify_all();
    } else {
        for k in ["accountId", "state", "message", "gameName"] {
            e[k] = v[k].clone();
        }
        // Every account's latest state, not only the last one's.
        if let Some(a) = v["accountId"].as_str() {
            e["accounts"][a] = serde_json::json!({
                "state": v["state"], "message": v["message"], "gameName": v["gameName"]
            });
        }
    }
}

/// `{launchId, accountId, state, message, gameName, done, accounts: {id: {state, message,
/// gameName}}, launched?, failed?, cancelled?}`; the top-level account fields are the latest event.
pub fn batch_status(id: &str) -> Option<Value> {
    STATUS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(b, _)| b == id)
        .map(|(_, v)| v.clone())
}

fn num(s: &Value, p: &str, d: u64) -> u64 {
    s.pointer(p).and_then(Value::as_u64).unwrap_or(d)
}

fn flag(s: &Value, p: &str) -> bool {
    s.pointer(p).and_then(Value::as_bool).unwrap_or(false)
}

fn user_err(e: RobloxError) -> String {
    match e {
        RobloxError::Unauthorized => EXPIRED.into(),
        // in Roblox's own words if it gave a reason (an account it locked, for example)
        e => crate::tools::message(&e),
    }
}

pub(crate) fn library(st: &AppState) -> PathBuf {
    st.paths.root.join("library.json")
}

/// File I/O, vault saves and platform calls block: keep them off async workers.
async fn blocking<H: Host, T: Send + 'static>(
    h: &H,
    f: impl FnOnce(&AppState) -> T + Send + 'static,
) -> Result<T, String> {
    let h = h.clone();
    tauri::async_runtime::spawn_blocking(move || f(h.st()))
        .await
        .map_err(|e| format!("internal error: {e}"))
}

async fn cancellable<T>(c: &CancellationToken, f: impl Future<Output = T>) -> Result<T, Fail> {
    c.run_until_cancelled(f).await.ok_or(Fail::Cancelled)
}

/// Maximum age of an auth ticket fetched in parallel with destination resolution before
/// fetching a fresh one sequentially (a multi-page server scan or 429 backoff can outlast one).
const TICKET_MAX_AGE: Duration = Duration::from_secs(15);

/// Overlap `join_fut` with `fetch_ticket`, recording when the ticket arrives. If `join_fut`
/// succeeds more than `TICKET_MAX_AGE` after the ticket arrived, drop the stale ticket and
/// fetch a fresh one sequentially under the same cancellation token.
async fn resolve_and_ticket_parallel<JR, JFut, TFut, TFetch>(
    cancel: &CancellationToken,
    join_fut: JFut,
    mut fetch_ticket: TFetch,
) -> Result<
    (
        Result<JR, ResolveError>,
        Result<Zeroizing<String>, RobloxError>,
    ),
    Fail,
>
where
    JFut: Future<Output = Result<JR, ResolveError>>,
    TFut: Future<Output = Result<String, RobloxError>>,
    TFetch: FnMut() -> TFut,
{
    let ticket_fut = async {
        let res = fetch_ticket().await.map(Zeroizing::new);
        (res, tokio::time::Instant::now())
    };
    let (jr, (tr, ticket_at)) =
        cancellable(cancel, async { tokio::join!(join_fut, ticket_fut) }).await?;
    if jr.is_ok() && tr.is_ok() && ticket_at.elapsed() > TICKET_MAX_AGE {
        drop(tr);
        let fresh = cancellable(cancel, fetch_ticket())
            .await?
            .map(Zeroizing::new);
        return Ok((jr, fresh));
    }
    Ok((jr, tr))
}

/// The validated copy `client_settings_set` stored in the data dir, if a file is chosen.
fn custom_settings(s: &Value, st: &AppState) -> Option<Value> {
    s.pointer("/client/customSettingsPath")?.as_str()?;
    match std::fs::read(st.paths.root.join(crate::commands::CLIENT_SETTINGS_COPY))
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
    {
        Ok(v) => Some(v),
        Err(e) => {
            log::warn!("custom client settings unreadable, skipped: {e}");
            None
        }
    }
}

/// Saved session is dead: mark the account (unless its cookie was replaced meanwhile) and
/// fail with the sign-in hint.
async fn expire<H: Host>(h: &H, id: &str, cookie: &Secret) -> Fail {
    let (id2, ck) = (id.to_owned(), Secret::new(cookie.expose()));
    match blocking(h, move |st| expire_session(st, &id2, &ck)).await {
        Ok(Ok(true)) => h.emit_json("accounts://changed", Value::Null),
        Ok(Ok(false)) => {}
        Ok(Err(e)) | Err(e) => log::debug!("session state not saved: {e}"),
    }
    EXPIRED.into()
}

/// Batch-scoped state hoisted once across all accounts in a multi-account batch.
#[derive(Default)]
struct BatchCtx {
    /// Cached once per batch (global client settings + GPU preference applied with it).
    install_done: bool,
    /// Cached `platform.capabilities().multi_instance` from batch start (avoids re-probing
    /// Windows registry/filesystem install state on every account).
    multi_instance: Option<bool>,
    /// Launches to save (account id, time, private server link), flushed once per batch.
    launched_at: Vec<(String, String, Option<String>)>,
    /// Start lock generation for flushing `launched_at`.
    start_gen: Option<Gen>,
    /// Place IDs already queued for `push_recent` in this batch.
    pushed_recents: HashSet<u64>,
    /// True when more than 1 account is in the batch (defer per-account vault fsync).
    defer_save: bool,
    how: How,
    /// Server lists this batch has read (Random server).
    scans: Arc<Scans>,
}

/// Who launches, and what that allows.
#[derive(Default, Clone, Copy)]
pub struct How {
    /// A person (UI, friend Reconnect): ends a friend pause and takes the account back from
    /// another computer. An automated launch is refused instead.
    pub clear_pause: bool,
    /// The watcher puts an account back in: also while the vault is locked, with what the lock
    /// kept of the accounts that ran (`watcher::kept`).
    pub rejoin: bool,
    /// A restart: the account's old client closes first, whatever `launch.replacePrevious` says.
    pub replace: bool,
}

/// The accounts a launch may use, or `None`: locked.
fn vault_for<T>(st: &AppState, how: How, f: impl FnOnce(&VaultPayload) -> T) -> Option<T> {
    if how.rejoin {
        crate::watcher::kept::accounts(st, f)
    } else {
        guard(&st.vault).as_ref().map(|v| f(v.payload()))
    }
}

pub async fn launch_one<H: Host>(
    h: &H,
    cancel: &CancellationToken,
    batch_id: &str,
    id: &str,
    bar: &Bar,
    use_bar_for_all: bool,
) -> Result<Option<String>, Fail> {
    launch_one_in(h, cancel, batch_id, id, bar, use_bar_for_all, None).await
}

async fn launch_one_in<H: Host>(
    h: &H,
    cancel: &CancellationToken,
    batch_id: &str,
    id: &str,
    bar: &Bar,
    use_bar_for_all: bool,
    batch_ctx: Option<&std::sync::Mutex<BatchCtx>>,
) -> Result<Option<String>, Fail> {
    let _flight = Flight::take(id).ok_or(LAUNCH_BUSY)?;
    let st = h.st();
    let start = Gen::now(&st.lock_gen);
    let step = |state| {
        let p = Progress {
            batch_id: batch_id.into(),
            account_id: id.into(),
            state,
            message: None,
            game_name: None,
        };
        emit(h, PROGRESS, p);
    };
    let (how, scans) = batch_ctx.map_or_else(Default::default, |c| {
        let g = c.lock().unwrap_or_else(PoisonError::into_inner);
        (g.how, g.scans.clone())
    });
    let (acc, target, cookie) = vault_for(st, how, |p| {
        let a = p
            .accounts
            .iter()
            .find(|a| a.id == id)
            .ok_or("Account not found.")?;
        let c = p
            .secrets
            .get(id)
            .filter(|s| !s.cookie.is_empty())
            .map(|s| Secret::new(s.cookie.as_str()))
            .ok_or(EXPIRED)?;
        Ok::<_, &str>((a.clone(), crate::accounts::target_for(p, a), c))
    })
    .ok_or(LOCKED)??;
    let s = st
        .settings
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let tracker = acc.tracker_id.clone();

    step("validating");
    let bar = effective_bar(target.as_ref(), bar, use_bar_for_all);
    let max = num(&s, "/recents/max", 20) as usize;
    let pages = num(&s, "/launch/randomPages", 5) as u32;
    let need_recents = matches!(
        parse_destination(&bar.destination),
        Some(Destination::Query(_))
    );
    let recents = if need_recents {
        blocking(h, move |st| recents::list(&library(st), max)).await?
    } else {
        Vec::new()
    };
    // The session is not known to be good. A cookie saved with the wrong account (an old
    // manager's mixed-up file) still gets a ticket: the client would sign in as somebody else.
    if acc.session != SessionState::Ok {
        match cancellable(cancel, users::authenticated(&st.roblox, &cookie)).await? {
            Ok(u) if acc.user_id.is_some_and(|x| x != u.id) => return Err(EXPIRED.into()),
            Err(RobloxError::Unauthorized) => return Err(expire(h, id, &cookie).await),
            _ => {} // no answer: the ticket below says why
        }
    }
    // Overlap `auth::ticket` with network-bound destination resolution (server scan, follow,
    // share) once local validation has passed; locally invalid bars still reject before ticket.
    // `auth::ticket` validates the cookie directly (catching 401), saving a redundant
    // `users/authenticated` round-trip per account.
    let ((req, place), ticket) = if super::resolve::can_parallel_ticket(&bar, &recents) {
        let (jr, tr) = resolve_and_ticket_parallel(
            cancel,
            join_request_checked(&st.roblox, &bar, &cookie, &recents, pages, &scans),
            || auth::ticket(&st.roblox, &cookie),
        )
        .await?;
        let jp = match jr {
            Ok(v) => v,
            Err(ResolveError::Unauthorized) => return Err(expire(h, id, &cookie).await),
            Err(ResolveError::Message(m)) => return Err(m.into()),
        };
        let t = match tr {
            Ok(t) => t,
            Err(RobloxError::Unauthorized) => return Err(expire(h, id, &cookie).await),
            Err(e) => return Err(user_err(e).into()),
        };
        (jp, t)
    } else {
        let jp = match cancellable(
            cancel,
            join_request_checked(&st.roblox, &bar, &cookie, &recents, pages, &scans),
        )
        .await?
        {
            Ok(v) => v,
            Err(ResolveError::Unauthorized) => return Err(expire(h, id, &cookie).await),
            Err(ResolveError::Message(m)) => return Err(m.into()),
        };
        let t = match cancellable(cancel, auth::ticket(&st.roblox, &cookie)).await? {
            Ok(t) => Zeroizing::new(t),
            Err(RobloxError::Unauthorized) => return Err(expire(h, id, &cookie).await),
            Err(e) => return Err(user_err(e).into()),
        };
        (jp, t)
    };
    // Commit point: past here cancel is ignored, so a closed previous client is always
    // replaced (cancel never leaves the account with no client). Only a lock still stops it.
    // A friend Disconnect after start_batch cleared the pause still stops this launch, and so
    // does another computer taking the account (Run here there, Run on).
    let paused_in = |st: &AppState, aid: &str| {
        st.automation.handed_over(aid)
            || guard(&st.vault)
                .as_ref()
                .is_some_and(|v| crate::accounts::friend_paused(v.payload(), aid))
    };
    if cancel.is_cancelled() || paused_in(st, id) {
        return Err(Fail::Cancelled);
    }
    start.check(&st.lock_gen)?;

    step("launching");
    let (first_in_batch, known_multi) = match batch_ctx {
        Some(c) => {
            let g = c.lock().unwrap_or_else(PoisonError::into_inner);
            (!g.install_done, g.multi_instance)
        }
        None => (true, None),
    };
    let replace_prev = how.replace || flag(&s, "/launch/replacePrevious");
    // a preset's level beats the account's own while the preset has it
    let level = crate::presets::graphics(id).or(acc.graphics);
    let (fps, quality) = start_caps(acc.fps_cap, level, &s);
    let me = id.to_owned();
    let t = tracker.clone();
    let s2 = s.clone();
    // Run the pre-open platform steps in one blocking hop while preserving the exact order
    // and lock/pause checks before closing previous clients and before opening the URI.
    let (install_changed, before, closing) = blocking(h, move |st| -> Result<_, Fail> {
        let install = if first_in_batch {
            Some(st.platform.roblox_install())
        } else {
            None
        };
        let changed = install
            .as_ref()
            .is_some_and(|i| crate::commands::install_changed(i.as_ref()));
        // Again right before the close: a lock or pause landing now must not leave the account
        // with its client closed and nothing opened.
        start.check(&st.lock_gen)?;
        if paused_in(st, &me) {
            return Err(Fail::Cancelled);
        }
        if replace_prev {
            st.watcher.closing(&me);
            match st.platform.close_tracked(&t) {
                Ok(0) => {}
                Ok(n) => log::info!("closed {n} previous client(s) of account {me}"),
                Err(e) => log::warn!("closing the previous client failed: {e}"),
            }
        }
        // After the close (the old client may have owned the mutex / cookie file). Logged inside;
        // without the mutex sequential launches still work. Idle tray players own the mutex, and
        // one takes over the next launch: before every account (closing a client starts one).
        st.platform.close_idle_trays();
        drop(ensure_multi(st));
        // Global per-install settings (`ClientAppSettings.json` and Windows GPU preference)
        // only need to be applied once per batch.
        if first_in_batch {
            if let Some(dir) = install.as_ref().and_then(|i| settings_dir(i.as_ref())) {
                if let Err(e) = write_fps(&dir, None, custom_settings(&s2, st).as_ref()) {
                    log::warn!("client settings not written: {e}");
                }
            }
            // Windows reads the card choice when the client starts: set for the exe about to start.
            let gpu = s2.pointer("/client/gpu").and_then(Value::as_str);
            st.platform.set_gpu(&st.paths.root, gpu.unwrap_or_default());
            if let Some(v) = guard(&st.vault).as_ref() {
                prune_web(st, v.payload().accounts.iter().map(|a| a.id.as_str()));
            }
        }
        // Per-account FPS/graphics go through Roblox's own settings file (best-effort in a batch).
        if let Err(e) = super::basicsettings::write(&st.paths.root, quality, fps) {
            log::warn!("graphics and FPS not written: {e}");
        }
        // `None`: process list unreadable, so a running client can't be told from the new one.
        let before = st.platform.tracked_pids(&t);
        // Locked or paused meanwhile: nothing more opens with this vault's session.
        start.check(&st.lock_gen)?;
        if paused_in(st, &me) {
            return Err(Fail::Cancelled);
        }
        // One client at a time (Linux without pasta: `flatpak kill` before the start): every
        // other account's running client (all, if unknown) closes with this open. RMI's own
        // close, never a relaunch.
        let multi = known_multi.unwrap_or_else(|| st.platform.capabilities().multi_instance);
        let closing = if multi {
            vec![]
        } else {
            let accs: Vec<(String, String)> = vault_for(st, how, |p| {
                p.accounts
                    .iter()
                    .filter(|a| a.id != me)
                    .map(|a| (a.id.clone(), a.tracker_id.clone()))
                    .collect()
            })
            .unwrap_or_default();
            let trackers: Vec<String> = accs.iter().map(|a| a.1.clone()).collect();
            let running = st.platform.tracked_clients(&trackers);
            let live: Option<HashSet<&str>> = running
                .as_ref()
                .map(|r| r.iter().map(|(_, x)| x.as_str()).collect());
            // again right before the open: the scan above may have taken a while
            start.check(&st.lock_gen)?;
            accs.into_iter()
                .filter(|(_, tr)| live.as_ref().is_none_or(|l| l.contains(tr.as_str())))
                .map(|a| a.0)
                .collect()
        };
        Ok((changed, before, closing))
    })
    .await??;
    if install_changed {
        h.emit_json("state://changed", serde_json::json!(["roblox"])); // Roblox updated or bootstrapper changed
    }
    if let Some(c) = batch_ctx {
        c.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .install_done = true;
    }
    let link = req.as_ref().and_then(super::private::link_of);
    let url = req.map(|r| build_place_launcher_url(&r, &tracker, &new_id()));
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let uri = Zeroizing::new(build_launch_uri(&ticket, ms, &tracker, url.as_deref()));
    drop(ticket);
    start.check(&st.lock_gen)?;
    st.automation.own_begin(&closing);
    let web = web_dir(st, id);
    let opened = blocking(h, move |st| st.platform.open_client(&uri, &web)).await;
    st.automation
        .own_end(&closing, tokio::time::Instant::now() + OWN_GRACE);
    opened?.map_err(|e| format!("Couldn't start Roblox: {e}"))?;

    // Launched: nothing below can fail the account.
    let now = now_iso();
    let deferred = batch_ctx.is_some_and(|c| {
        let mut g = c.lock().unwrap_or_else(PoisonError::into_inner);
        if g.defer_save {
            g.launched_at
                .push((id.to_owned(), now.clone(), link.clone()));
            g.start_gen.get_or_insert(start);
            true
        } else {
            false
        }
    });
    if !deferred {
        let (id2, now2) = (id.to_owned(), now.clone());
        let saved = blocking(h, move |st| {
            // Routine save: Vault::save throttles backups (one per 5 min at most).
            mutate(st, start, |p| {
                super::private::launched(p, &id2, &now2, link);
                Ok(())
            })
        })
        .await;
        match saved {
            Ok(Ok(())) => h.emit_json("accounts://changed", Value::Null),
            Ok(Err(e)) | Err(e) => log::debug!("lastLaunchedAt not saved: {e}"),
        }
    }
    if let Some(pid) = place {
        let should_push = batch_ctx.is_none_or(|c| {
            c.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pushed_recents
                .insert(pid)
        });
        if should_push {
            tauri::async_runtime::spawn(push_recent(h.clone(), pid, now, max));
        }
    }
    // Window titled with the username, "Roblox" in privacy mode (Grid Arrange relies on the
    // tracker, not the title).
    let rect = acc
        .window_rect
        .filter(|_| flag(&s, "/launch/restoreWindowRect"))
        .map(|r| (r.x, r.y, r.w, r.h));
    let minimize = flag(&s, "/launch/startMinimized");
    // Rejoined while the vault is locked: no name on screen.
    let name = if guard(&st.vault).is_some() {
        crate::settings::window_title(&s, &acc.username)
    } else {
        "Roblox".into()
    };
    let h2 = h.clone();
    let (id2, who) = (id.to_owned(), acc.username.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let res = before.map(|b| {
            h2.st()
                .platform
                .setup_window(&tracker, &name, rect, &b, minimize)
        });
        // Check vault lock state right before logging so a lock during the 45-195 s wait
        // never leaks a username into the log file.
        let label = if guard(&h2.st().vault).is_some() {
            who.as_str()
        } else {
            id2.as_str()
        };
        match res {
            Some(Ok(())) => log::info!("window of {label} set up"),
            Some(Err(e)) => log::info!("window of {label} not set up: {e}"),
            None => log::info!("window of {label} not set up: running clients unknown"),
        }
        close_if_paused(h2.st(), &id2, &tracker);
    });
    Ok(place.and_then(cached_place).map(|p| p.name))
}

/// Where account `id`'s client keeps its web pages (see `Platform::open_client`).
fn web_dir(st: &AppState, id: &str) -> PathBuf {
    let name: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    st.paths.cache.join("roblox-web").join(name)
}

/// Delete the web folders of accounts that are gone: each holds that account's sign-in.
fn prune_web<'a>(st: &AppState, ids: impl Iterator<Item = &'a str>) {
    let keep: HashSet<PathBuf> = ids.map(|i| web_dir(st, i)).collect();
    let dirs = std::fs::read_dir(st.paths.cache.join("roblox-web"));
    for d in dirs.into_iter().flatten().flatten().map(|e| e.path()) {
        if !keep.contains(&d) {
            if let Err(e) = std::fs::remove_dir_all(&d) {
                log::debug!("web folder of a removed account not deleted: {e}");
            }
        }
    }
}

/// A friend Disconnect or a hand-over to another computer between the last pause check and
/// the client's start closed nothing: close the client now that its window is up (or setup
/// gave up). Blocking.
fn close_if_paused(st: &AppState, id: &str, tracker: &str) {
    let paused = st.automation.handed_over(id)
        || guard(&st.vault)
            .as_ref()
            .is_some_and(|v| crate::accounts::friend_paused(v.payload(), id));
    if paused {
        st.watcher.closing(id);
        match st.platform.close_tracked(tracker) {
            Ok(n) => log::info!("paused or moved during launch: closed {n} client(s) of {id}"),
            Err(e) => log::warn!("paused or moved during launch; close failed: {e}"),
        }
    }
}

/// After "launched" is out: look the game up (cached 10 min) and record it.
async fn push_recent<H: Host>(h: H, pid: u64, now: String, max: usize) {
    let info = place_info(&h.st().roblox, pid).await.ok();
    let r = Recent {
        place_id: pid,
        name: info
            .as_ref()
            .map_or_else(|| format!("Place {pid}"), |i| i.name.clone()),
        thumbnail: info.and_then(|i| i.wide.or(i.icon)),
        last_played_at: now,
    };
    match blocking(&h, move |st| recents::push(&library(st), r, max)).await {
        Ok(Ok(())) => h.emit_json("recents://changed", Value::Null),
        Ok(Err(e)) => log::warn!("recent not saved: {e}"),
        Err(e) => log::warn!("recent not saved: {e}"),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchId {
    batch_id: String,
}

/// `each`: account id -> its own bar, over both the bar and its saved target (Run here lands
/// each account in the server it played in on the other computer).
#[tauri::command]
pub async fn launch_start(
    app: AppHandle,
    account_ids: Vec<String>,
    bar: Bar,
    use_bar_for_all: bool,
    each: Option<HashMap<String, Bar>>,
) -> CmdResult<BatchId> {
    // Clearing a friend pause saves the vault: off the async worker.
    tauri::async_runtime::spawn_blocking(move || {
        crate::presets::let_go(app.st(), &account_ids);
        let each = each.unwrap_or_default();
        start_batch_each(&app, account_ids, bar, use_bar_for_all, true, each)
    })
    .await
    .map_err(|e| format!("internal error: {e}"))?
    .map(|batch_id| BatchId { batch_id })
}

/// Ends a batch on drop, so a panicking batch still does: leaves `BATCHES`, ends the
/// own-launch mark, emits `launch://done` (a batch with no result counts all as cancelled).
struct Own<H: Host> {
    h: H,
    batch: String,
    ids: Vec<String>,
    done: Option<Done>,
}

impl<H: Host> Drop for Own<H> {
    fn drop(&mut self) {
        BATCHES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.batch);
        let t = tokio::time::Instant::now() + OWN_GRACE;
        self.h.st().automation.own_end(&self.ids, t);
        let d = self.done.take().unwrap_or_else(|| {
            log::error!("launch batch ended without a result");
            Done {
                batch_id: self.batch.clone(),
                cancelled: self.ids.len(),
                ..Default::default()
            }
        });
        emit(&self.h, DONE, d);
    }
}

/// One batch runs at a time, whatever started it (UI, API, auto-relaunch): no interleaving.
/// Holds when the next batch may launch, so `/launch/delayMs` also spaces batches apart.
static TURN: LazyLock<tokio::sync::Mutex<Option<tokio::time::Instant>>> =
    LazyLock::new(Default::default);

/// Live batches with their latest per-account states, for the UI to resync after a reload.
#[tauri::command]
pub fn launch_status() -> Vec<Value> {
    let ids: Vec<String> = BATCHES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .keys()
        .cloned()
        .collect();
    ids.iter().filter_map(|id| batch_status(id)).collect()
}

/// Lock: cancel every batch (accounts not yet past their commit point stop).
pub fn cancel_all() {
    for t in BATCHES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
    {
        t.cancel();
    }
}

/// An automated launch of a friend-paused account.
pub const FRIEND_PAUSED: &str = "Your friend disconnected this account. Reconnect it first.";

/// A multi-account batch where only one Roblox client can run.
pub const ONE_CLIENT: &str = "Only one Roblox client can run on this computer. Pick one account.";

/// An automated launch of an account another computer took (Run here, Run on).
pub const HANDED_OVER: &str =
    "This account was moved to another computer. Launch it here to bring it back.";

/// An automated launch of an account whose client shows Roblox's bot check: it would close the
/// window the person is answering it in.
pub const AT_CHECK: &str =
    "Roblox asks for a check in this account's window. Answer it there first.";

/// Validate, then run the batch in the background. Returns the batch id. Also used by the
/// automation API and auto-relaunch. `clear_pause`: a user's launch (UI, friend Reconnect)
/// ends a friend pause; an automated one (API, relaunch) is refused instead, so a friend
/// Disconnect landing after its own pause check is never undone.
pub fn start_batch<H: Host>(
    h: &H,
    account_ids: Vec<String>,
    bar: Bar,
    use_bar_for_all: bool,
    clear_pause: bool,
) -> CmdResult<String> {
    start_batch_each(
        h,
        account_ids,
        bar,
        use_bar_for_all,
        clear_pause,
        HashMap::new(),
    )
}

/// `start_batch`, where an account in `each` launches into its own bar instead.
pub fn start_batch_each<H: Host>(
    h: &H,
    account_ids: Vec<String>,
    bar: Bar,
    use_bar_for_all: bool,
    clear_pause: bool,
    each: HashMap<String, Bar>,
) -> CmdResult<String> {
    let how = How {
        clear_pause,
        ..Default::default()
    };
    start_batch_how(h, account_ids, bar, use_bar_for_all, how, each)
}

/// `start_batch_each`, for the watcher's rejoins and restarts too.
pub fn start_batch_how<H: Host>(
    h: &H,
    mut account_ids: Vec<String>,
    bar: Bar,
    use_bar_for_all: bool,
    how: How,
    each: HashMap<String, Bar>,
) -> CmdResult<String> {
    let clear_pause = how.clear_pause;
    let mut seen = HashSet::new();
    account_ids.retain(|i| seen.insert(i.clone()));
    if account_ids.is_empty() {
        return Err("Pick at least one account.".into());
    }
    let st = h.st();
    let multi = st.platform.capabilities().multi_instance;
    if !multi && account_ids.len() > 1 {
        return Err(ONE_CLIENT.into());
    }
    // Taken before the unlocked check: a lock landing before the batch is in `BATCHES`
    // (its cancel_all misses it) is caught right after the insert below.
    let gen = Gen::now(&st.lock_gen);
    let of = |p: &VaultPayload| {
        let mut on = p.accounts.iter().filter(|a| seen.contains(&a.id));
        (on.clone().count(), on.any(|a| a.friend_paused))
    };
    let Some((found, paused)) = vault_for(st, how, of) else {
        return Err(LOCKED.into());
    };
    if how.rejoin && found < seen.len() {
        return Err(LOCKED.into()); // not one the lock kept
    }
    let delay = {
        let s = st.settings.lock().unwrap_or_else(PoisonError::into_inner);
        Duration::from_millis(num(&s, "/launch/delayMs", 2500))
    };
    if paused && !clear_pause {
        return Err(FRIEND_PAUSED.into());
    }
    // Locked meanwhile: the batch would only cancel, so nothing below may change state.
    if !gen.current(&st.lock_gen) {
        return Err(LOCKED.into());
    }
    // Another computer runs it: automation here must not pull it back (accounts flapping).
    if !clear_pause && account_ids.iter().any(|i| st.automation.handed_over(i)) {
        return Err(HANDED_OVER.into());
    }
    if !clear_pause && account_ids.iter().any(|i| st.watcher.at_check(i)) {
        return Err(AT_CHECK.into());
    }
    // Counted before the pause save: a second Reconnect during that save sees it running.
    st.automation.own_begin(&account_ids);
    if paused {
        let ids: HashSet<String> = seen;
        let r = mutate(st, gen, move |p| {
            for a in p.accounts.iter_mut().filter(|a| ids.contains(&a.id)) {
                a.friend_paused = false;
            }
            Ok(())
        });
        // Not cleared: launch_one would only report "cancelled", so fail with the reason.
        if let Err(e) = r {
            st.automation
                .own_end(&account_ids, tokio::time::Instant::now());
            return Err(format!("Could not clear the friend pause: {e}"));
        }
        h.emit_json("accounts://changed", Value::Null);
    }
    // Clear handed_over only once the pause save succeeded and the vault is still unlocked.
    if clear_pause && gen.current(&st.lock_gen) {
        st.automation.take_back(&account_ids);
        // where a person sends it wins over a reconnect that still waits
        let off = crate::watcher::Rejoining::call_off;
        account_ids.iter().for_each(|i| off(i));
    }
    // Wake anti-AFK right away so a newly launched Roblox client is picked up without waiting.
    crate::antiafk::wake();
    let batch_id = new_id();
    let token = CancellationToken::new();
    BATCHES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(batch_id.clone(), token.clone());
    if !gen.current(&st.lock_gen) {
        token.cancel(); // locked meanwhile: run_batch reports every account cancelled
    }
    // Known to `batch_status` / `launch_status` before the task runs (it may wait its turn).
    record_queued_batch(&batch_id, &account_ids);
    let (a, b) = (h.clone(), batch_id.clone());
    // Made before the spawn: if the task never runs, dropping it still ends the own mark.
    let own = Own {
        h: a.clone(),
        batch: b.clone(),
        ids: account_ids.clone(),
        done: None,
    };
    tauri::async_runtime::spawn(async move {
        let mut own = own;
        // A cancel while waiting skips the wait; run_batch then cancels every account.
        let mut turn = token.run_until_cancelled(TURN.lock()).await;
        if let Some(&Some(t)) = turn.as_deref() {
            token.run_until_cancelled(tokio::time::sleep_until(t)).await;
        }
        let emit_p = |p: Progress| emit(&a, PROGRESS, p);
        let batch_ctx = std::sync::Mutex::new(BatchCtx {
            defer_save: account_ids.len() > 1,
            multi_instance: Some(multi),
            how,
            ..Default::default()
        });
        let (ar, br, barr, tr, er, ctxr) = (&a, &b, &bar, &token, &each, &batch_ctx);
        // The next batch waits out the delay from the last start, as accounts in one batch do.
        let last = Mutex::new(tokio::time::Instant::now());
        let lastr = &last;
        let d = run_batch(&b, account_ids, delay, &token, &emit_p, move |id| {
            *lastr.lock().unwrap_or_else(PoisonError::into_inner) = tokio::time::Instant::now();
            let (bar, all) = er.get(&id).map_or((barr, use_bar_for_all), |b| (b, true));
            async move { launch_one_in(ar, tr, br, &id, bar, all, Some(ctxr)).await }
        })
        .await;
        // Flush deferred lastLaunchedAt updates in a single vault save + event.
        let (launched_at, start_gen) = {
            let mut g = batch_ctx.lock().unwrap_or_else(PoisonError::into_inner);
            (std::mem::take(&mut g.launched_at), g.start_gen)
        };
        if let (false, Some(start)) = (launched_at.is_empty(), start_gen) {
            let saved = blocking(&a, move |st| {
                mutate(st, start, |p| {
                    for (id, at, link) in launched_at {
                        super::private::launched(p, &id, &at, link);
                    }
                    Ok(())
                })
            })
            .await;
            match saved {
                Ok(Ok(())) => a.emit_json("accounts://changed", Value::Null),
                Ok(Err(e)) | Err(e) => log::debug!("lastLaunchedAt batch save: {e}"),
            }
        }
        if let Some(t) = turn.as_deref_mut().filter(|_| d.launched > 0) {
            *t = Some(*last.lock().unwrap_or_else(PoisonError::into_inner) + delay);
        }
        log::info!(
            "launch batch done: {} launched, {} failed, {} cancelled",
            d.launched,
            d.failed,
            d.cancelled
        );
        own.done = Some(d);
    });
    Ok(batch_id)
}

#[tauri::command]
pub async fn launch_cancel(batch_id: String) -> CmdResult<()> {
    cancel(&batch_id);
    Ok(())
}

pub(crate) fn cancel(batch_id: &str) {
    if let Some(t) = BATCHES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(batch_id)
    {
        t.cancel();
    }
}

/// Follows batch `id` (blocking) for up to `wait`, then cancels what has not started and
/// waits up to `settle` more. The accounts that launched, plus any still past the commit
/// point then (they launch anyway).
pub fn wait_launched(id: &str, wait: Duration, settle: Duration) -> Vec<String> {
    let t0 = std::time::Instant::now();
    let cancel_at = t0 + wait;
    let end_at = cancel_at + settle;
    let mut cancelled = false;
    let mut g = STATUS.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        let now = std::time::Instant::now();
        let entry = g.iter().find(|(b, _)| b == id).map(|(_, v)| v);
        let done = entry.is_some_and(|v| v["done"] == true);
        if done || now >= end_at {
            let up = |s: &Value| s == "launched" || (!done && s == "launching");
            let Some(accs) = entry.and_then(|v| v["accounts"].as_object()) else {
                return Vec::new();
            };
            return accs
                .iter()
                .filter(|(_, a)| up(&a["state"]))
                .map(|(k, _)| k.clone())
                .collect();
        }
        if !cancelled && now >= cancel_at {
            cancelled = true;
            drop(g);
            cancel(id);
            g = STATUS.lock().unwrap_or_else(PoisonError::into_inner);
            continue;
        }
        let next_deadline = if cancelled { end_at } else { cancel_at };
        let rem = next_deadline.saturating_duration_since(now);
        let (guard_next, _) = STATUS_DONE
            .wait_timeout(g, rem)
            .unwrap_or_else(PoisonError::into_inner);
        g = guard_next;
    }
}

#[tauri::command]
pub async fn destination_resolve(
    app: AppHandle,
    state: State<'_, AppState>,
    input: String,
) -> CmdResult<Preview> {
    // Share links need a signed-in account; public calls never send a cookie.
    let picked = guard(&state.vault).as_ref().and_then(|v| {
        let p = v.payload();
        p.accounts
            .iter()
            .filter(|a| a.session == SessionState::Ok)
            .find_map(|a| {
                p.secrets
                    .get(&a.id)
                    .filter(|s| !s.cookie.is_empty())
                    .map(|s| (a.id.clone(), Secret::new(s.cookie.as_str())))
            })
    });
    let cookie = picked.as_ref().map(|(_, c)| c);
    let (p, expired) = preview_checked(&state.roblox, &input, cookie).await;
    if expired {
        if let Some((id, ck)) = picked {
            let _ = expire(&app, &id, &ck).await;
        }
    }
    Ok(p)
}

#[tauri::command]
pub async fn recents_list(app: AppHandle) -> CmdResult<Vec<Recent>> {
    let list = blocking(&app, |st| {
        let max = num(
            &st.settings.lock().unwrap_or_else(PoisonError::into_inner),
            "/recents/max",
            20,
        );
        // Unreadable is an error the UI shows, not an empty list (missing file or key is).
        recents::read_key::<Recent>(&library(st), "recents").map(|mut v| {
            v.truncate(max as usize);
            v
        })
    })
    .await?
    .map_err(|e| format!("Could not read recents: {e}"))?;
    let small = list.iter().filter(|r| recents::small(r));
    crate::discover::fill_thumbnails(&app, small.map(|r| r.place_id).collect());
    Ok(list)
}

#[tauri::command]
pub async fn recents_clear(app: AppHandle) -> CmdResult<()> {
    blocking(&app, |st| recents::clear(&library(st)))
        .await?
        .map_err(|e| format!("Could not clear recents: {e}"))?;
    app.emit_json("recents://changed", Value::Null);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{Capabilities, Platform};
    use crate::vault::{
        oswrap::FakeOsWrap,
        store::{CreateMode, Vault},
    };
    use tokio::time::Instant;

    #[test]
    fn settings_dir_unless_bootstrapper_and_account_caps_win() {
        let vanilla = RobloxInstall {
            version_dir: Some(PathBuf::from("v")),
            bootstrapper: None,
        };
        let boot = RobloxInstall {
            version_dir: Some(PathBuf::from("v")),
            bootstrapper: Some("Bloxstrap".into()),
        };
        assert_eq!(settings_dir(Some(&boot)), None);
        assert_eq!(settings_dir(None), None);
        assert_eq!(settings_dir(Some(&vanilla)), Some(PathBuf::from("v")));
        let on = serde_json::json!({"fps": {"unlock": true, "value": 144}, "graphics": {"set": true, "level": 2}});
        let off = serde_json::json!({"fps": {"unlock": false, "value": 144}, "graphics": {"set": false, "level": 2}});
        assert_eq!(start_caps(None, None, &on), (Some(144), Some(2)));
        assert_eq!(start_caps(Some(60), Some(7), &on), (Some(60), Some(7)));
        assert_eq!(start_caps(Some(60), Some(7), &off), (Some(60), Some(7)));
        assert_eq!(start_caps(None, None, &off), (None, None));
    }

    // ---- run_batch ----

    type Log = Arc<Mutex<Vec<Progress>>>;
    type Launch = std::pin::Pin<Box<dyn Future<Output = Result<Option<String>, Fail>>>>;

    fn ids(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    fn states(log: &Log, id: &str) -> Vec<&'static str> {
        states_of(&log.lock().unwrap(), id)
    }

    fn states_of(l: &[Progress], id: &str) -> Vec<&'static str> {
        l.iter()
            .filter(|p| p.account_id == id)
            .map(|p| p.state)
            .collect()
    }

    async fn run(
        n: &[&str],
        cancel: &CancellationToken,
        launch: impl Fn(String) -> Launch,
    ) -> (Done, Log) {
        let log: Log = Arc::default();
        let l2 = log.clone();
        let emit = move |p: Progress| l2.lock().unwrap().push(p);
        let d = run_batch("b", ids(n), Duration::from_secs(2), cancel, &emit, launch).await;
        (d, log)
    }

    #[tokio::test(start_paused = true)]
    async fn staggers_in_order() {
        let t0 = Instant::now();
        let starts = Arc::new(Mutex::new(vec![]));
        let s2 = starts.clone();
        let (d, log) = run(&["a", "b", "c"], &CancellationToken::new(), move |id| {
            s2.lock().unwrap().push((id, t0.elapsed().as_secs()));
            Box::pin(async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                Ok(Some("Doors".into()))
            })
        })
        .await;
        let s = starts.lock().unwrap().clone();
        assert_eq!(s, vec![("a".into(), 0), ("b".into(), 2), ("c".into(), 4)]);
        assert_eq!((d.launched, d.failed, d.cancelled), (3, 0, 0));
        assert_eq!(states(&log, "a"), ["queued", "launched"]);
        let l = log.lock().unwrap();
        assert!(
            l[..3].iter().all(|p| p.state == "queued"),
            "all queued first"
        );
        assert_eq!(l.last().unwrap().game_name.as_deref(), Some("Doors"));
    }

    #[tokio::test(start_paused = true)]
    async fn one_failure_does_not_stop_batch() {
        let (d, log) = run(&["a", "b", "c"], &CancellationToken::new(), |id| {
            Box::pin(async move {
                if id == "b" {
                    Err(EXPIRED.into())
                } else {
                    Ok(None)
                }
            })
        })
        .await;
        assert_eq!((d.launched, d.failed, d.cancelled), (2, 1, 0));
        assert_eq!(states(&log, "b"), ["queued", "failed"]);
        let l = log.lock().unwrap();
        let f = l.iter().find(|p| p.state == "failed").unwrap();
        assert_eq!(f.message.as_deref(), Some(EXPIRED));
        assert_eq!(states_of(&l, "c"), ["queued", "launched"]);
    }

    #[tokio::test(start_paused = true)]
    async fn cancel_during_stagger_cancels_rest() {
        let c = CancellationToken::new();
        let c2 = c.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            c2.cancel();
        });
        let t0 = Instant::now();
        let (d, log) = run(&["a", "b", "c"], &c, |_| Box::pin(async { Ok(None) })).await;
        assert_eq!((d.launched, d.failed, d.cancelled), (1, 0, 2));
        assert_eq!(states(&log, "b"), ["queued", "cancelled"]);
        assert_eq!(states(&log, "c"), ["queued", "cancelled"]);
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "no waiting after cancel"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn cancelled_mid_launch_counts_as_cancelled() {
        let c = CancellationToken::new();
        let c2 = c.clone();
        let (d, log) = run(&["a", "b"], &c, move |_| {
            c2.cancel();
            Box::pin(async { Err(Fail::Cancelled) })
        })
        .await;
        assert_eq!((d.launched, d.cancelled), (0, 2));
        assert_eq!(states(&log, "a"), ["queued", "cancelled"]);
    }

    // ---- launch_one with a fake platform, fake session/ticket server ----

    type Calls = Arc<Mutex<Vec<String>>>;

    struct FakePlat {
        calls: Calls,
        install: RobloxInstall,
    }

    impl Platform for FakePlat {
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                launch: true,
                multi_instance: true,
                ..Default::default()
            }
        }
        fn roblox_install(&self) -> Option<RobloxInstall> {
            Some(self.install.clone())
        }
        fn open_uri(&self, uri: &str) -> std::io::Result<()> {
            assert!(
                uri.contains("gameinfo:TICKET") && uri.contains("browsertrackerid:123456789012")
            );
            self.calls.lock().unwrap().push("open".into());
            Ok(())
        }
        /// A player once a URI opened, unless the test said none starts.
        fn tracked_pids(&self, _: &str) -> Option<Vec<u32>> {
            let c = self.calls.lock().unwrap();
            let up = c.iter().any(|s| s == "open") && !c.iter().any(|s| s == "no player");
            Some(if up { vec![99] } else { vec![] })
        }
        fn close_tracked(&self, t: &str) -> std::io::Result<usize> {
            assert_eq!(t, "123456789012");
            self.calls.lock().unwrap().push("close".into());
            Ok(1)
        }
        fn close_idle_trays(&self) {
            self.calls.lock().unwrap().push("trays".into());
        }
        fn hold_multi(&self) -> std::io::Result<crate::platform::Guard> {
            self.calls.lock().unwrap().push("hold".into());
            Err(std::io::ErrorKind::Unsupported.into())
        }
    }

    #[derive(Clone)]
    struct TestHost(Arc<AppState>, Calls);

    impl Host for TestHost {
        fn st(&self) -> &AppState {
            &self.0
        }
        fn emit_json(&self, event: &str, p: Value) {
            if event == "state://changed" {
                return; // install_changed is process-wide: order across tests varies
            }
            let s = p.get("state").and_then(Value::as_str).unwrap_or(event);
            self.1.lock().unwrap().push(s.to_owned());
        }
    }

    async fn server(calls: Calls) -> String {
        use axum::{http::HeaderMap, http::StatusCode, response::IntoResponse, routing::*, Json};
        let c1 = calls.clone();
        let app = axum::Router::new()
            .route(
                "/v1/users/authenticated",
                get(move |h: HeaderMap| async move {
                    let ok = h
                        .get("cookie")
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|c| c.contains("good"));
                    c1.lock().unwrap().push("validate".into());
                    if ok {
                        Json(serde_json::json!({"id": 7, "name": "bob", "displayName": "Bob"}))
                            .into_response()
                    } else {
                        StatusCode::UNAUTHORIZED.into_response()
                    }
                }),
            )
            .route(
                "/v1/authentication-ticket",
                post(move |h: HeaderMap| async move {
                    let ok = h
                        .get("cookie")
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|c| c.contains("good"));
                    calls.lock().unwrap().push("ticket".into());
                    if ok {
                        [("rbx-authentication-ticket", "TICKET")].into_response()
                    } else {
                        StatusCode::UNAUTHORIZED.into_response()
                    }
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        url
    }

    /// Unlocked vault with account `id` (cookie `cookie`), vanilla or bootstrapped install.
    async fn host(
        dir: &std::path::Path,
        id: &str,
        cookie: &str,
        settings: Value,
        bootstrapper: bool,
    ) -> TestHost {
        let calls: Calls = Arc::default();
        let url = server(calls.clone()).await;
        let plat = FakePlat {
            calls: calls.clone(),
            install: RobloxInstall {
                version_dir: Some(dir.join("ver")),
                bootstrapper: bootstrapper.then(|| "Bloxstrap".into()),
            },
        };
        let s = crate::settings::apply_patch(&crate::settings::defaults(), &settings).unwrap();
        let st = AppState::for_test(&dir.join("data"), Box::new(plat), &url, s);
        let mut v = Vault::create(&st.paths.vault(), CreateMode::Os, Arc::new(FakeOsWrap)).unwrap();
        v.payload_mut().accounts.push(
            serde_json::from_value(serde_json::json!({
                "id": id, "username": "bob", "trackerId": "123456789012", "session": "ok"
            }))
            .unwrap(),
        );
        v.payload_mut().secrets.insert(
            id.into(),
            serde_json::from_value(serde_json::json!({ "cookie": cookie })).unwrap(),
        );
        *st.vault.lock().unwrap() = Some(v);
        TestHost(Arc::new(st), calls)
    }

    fn bar(dest: &str) -> Bar {
        Bar {
            destination: dest.into(),
            ..Default::default()
        }
    }

    fn account(h: &TestHost, id: &str) -> crate::accounts::Account {
        let g = h.0.vault.lock().unwrap();
        let p = g.as_ref().unwrap().payload();
        p.accounts.iter().find(|a| a.id == id).unwrap().clone()
    }

    fn client_settings(d: &std::path::Path) -> std::path::PathBuf {
        d.join("ver")
            .join("ClientSettings")
            .join("ClientAppSettings.json")
    }

    #[tokio::test]
    async fn launch_one_steps_settings_and_recents() {
        let d = tempfile::tempdir().unwrap();
        let s = serde_json::json!({"client": {"customSettingsPath": "C:/picked.json"}});
        let h = host(d.path(), "L1", "good", s, false).await;
        // the stored copy (not the picked path) is merged
        std::fs::write(
            h.st().paths.root.join("client-settings.json"),
            r#"{"Custom":2}"#,
        )
        .unwrap();
        let cs = client_settings(d.path());
        std::fs::create_dir_all(cs.parent().unwrap()).unwrap();
        std::fs::write(&cs, r#"{"Keep":1,"DFIntTaskSchedulerTargetFps":60}"#).unwrap();

        let r = launch_one(&h, &CancellationToken::new(), "b", "L1", &bar("5"), false).await;
        assert_eq!(r, Ok(None));
        let calls = h.1.lock().unwrap().clone();
        let order: Vec<_> = calls
            .iter()
            .filter(|c| c.as_str() != "accounts://changed")
            .map(String::as_str)
            .collect();
        assert_eq!(
            order,
            [
                "validating",
                "ticket",
                "launching",
                "close",
                "trays",
                "hold",
                "open"
            ]
        );
        assert!(calls.contains(&"accounts://changed".to_string()));
        // no cap: our FPS key is removed, other keys kept, custom copy merged
        let v: Value = serde_json::from_slice(&std::fs::read(&cs).unwrap()).unwrap();
        assert_eq!(v, serde_json::json!({"Keep": 1, "Custom": 2}));
        assert!(account(&h, "L1").last_launched_at.is_some());
        // recent is pushed after "launched" (detached)
        let lib = library(h.st());
        let mut rec = vec![];
        for _ in 0..200 {
            rec = recents::list(&lib, 20);
            if !rec.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(rec.first().map(|r| r.place_id), Some(5));
    }

    #[tokio::test]
    async fn a_private_server_is_remembered_until_a_launch_elsewhere() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "L1p", "good", serde_json::json!({}), false).await;
        let link = "https://www.roblox.com/games/5?privateServerLinkCode=abc";
        let kept = || {
            let last = account(&h, "L1p").last_private;
            let g = guard(&h.st().vault);
            let all = &g.as_ref().unwrap().payload().private_servers;
            (last, all.iter().map(|s| s.link.clone()).collect::<Vec<_>>())
        };
        let go = |to: &'static str| {
            let h = h.clone();
            async move { launch_one(&h, &CancellationToken::new(), "b", "L1p", &bar(to), false).await }
        };
        go(link).await.unwrap();
        assert_eq!(kept(), (Some(link.into()), vec![link.into()]));
        go("5").await.unwrap();
        assert_eq!(kept(), (None, vec![link.into()]));
    }

    #[tokio::test]
    async fn expired_session_fails_and_marks_account() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "L2", "bad", serde_json::json!({}), false).await;
        let r = launch_one(&h, &CancellationToken::new(), "b", "L2", &bar("5"), false).await;
        assert_eq!(r, Err(Fail::Error(EXPIRED.into())));
        assert_eq!(account(&h, "L2").session, SessionState::Expired);
        assert!(!h.1.lock().unwrap().contains(&"open".to_string()));
    }

    /// A session check found the saved cookie signs in as somebody else ("bob" is user 7).
    #[tokio::test]
    async fn another_users_cookie_never_opens_a_client() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "L2b", "good", serde_json::json!({}), false).await;
        let set = |uid: u64, s: SessionState| {
            let mut g = h.0.vault.lock().unwrap();
            let a = &mut g.as_mut().unwrap().payload_mut().accounts[0];
            (a.user_id, a.session) = (Some(uid), s);
        };
        for s in [SessionState::Expired, SessionState::Unknown] {
            set(8, s);
            let r = launch_one(&h, &CancellationToken::new(), "b", "L2b", &bar("5"), false).await;
            assert_eq!(r, Err(EXPIRED.into()));
            assert!(!h.1.lock().unwrap().contains(&"open".to_string()));
        }
        // its own cookie, wrongly marked signed out: still launches
        set(7, SessionState::Expired);
        let r = launch_one(&h, &CancellationToken::new(), "b", "L2b", &bar("5"), false).await;
        assert_eq!(r, Ok(None));
    }

    #[tokio::test]
    async fn replace_off_and_bootstrapper_skip_close_and_settings() {
        let d = tempfile::tempdir().unwrap();
        let s = serde_json::json!({"launch": {"replacePrevious": false}, "fps": {"unlock": true}});
        let h = host(d.path(), "L3", "good", s, true).await;
        let r = launch_one(&h, &CancellationToken::new(), "b", "L3", &bar("5"), false).await;
        assert_eq!(r, Ok(None));
        let calls = h.1.lock().unwrap().clone();
        assert!(!calls.contains(&"close".to_string()), "{calls:?}");
        assert!(calls.contains(&"open".to_string()));
        assert!(
            !client_settings(d.path()).exists(),
            "bootstrapper owns client settings"
        );
    }

    #[tokio::test]
    async fn duplicate_in_flight_and_cancel_before_open() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "L4", "good", serde_json::json!({}), false).await;
        let held = Flight::take("L4").unwrap();
        let r = launch_one(&h, &CancellationToken::new(), "b", "L4", &bar("5"), false).await;
        assert_eq!(r, Err(Fail::Error(LAUNCH_BUSY.into())));
        drop(held);
        let c = CancellationToken::new();
        c.cancel();
        let r = launch_one(&h, &c, "b", "L4", &bar("5"), false).await;
        assert_eq!(r, Err(Fail::Cancelled));
        assert!(!h.1.lock().unwrap().contains(&"open".to_string()));
    }

    #[tokio::test]
    async fn status_keeps_every_account_and_a_dropped_batch_still_ends() {
        use serde_json::json as j;
        record(
            false,
            &j!({"batchId": "S1", "accountId": "a", "state": "failed", "message": "x"}),
        );
        record(
            false,
            &j!({"batchId": "S1", "accountId": "b", "state": "launched"}),
        );
        let v = batch_status("S1").unwrap();
        assert_eq!(v["accounts"]["a"]["state"], "failed");
        assert_eq!(v["accounts"]["a"]["message"], "x");
        assert_eq!(v["state"], "launched");

        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "L6", "good", serde_json::json!({}), false).await;
        BATCHES
            .lock()
            .unwrap()
            .insert("S2".into(), CancellationToken::new());
        record(
            false,
            &j!({"batchId": "S2", "accountId": "a", "state": "queued"}),
        );
        assert!(launch_status().iter().any(|v| v["launchId"] == "S2"));
        drop(Own {
            h: h.clone(),
            batch: "S2".into(),
            ids: ids(&["a", "b"]),
            done: None,
        });
        assert!(!launch_status().iter().any(|v| v["launchId"] == "S2"));
        let v = batch_status("S2").unwrap();
        assert_eq!(
            (v["done"].clone(), v["cancelled"].clone()),
            (j!(true), j!(2))
        );
    }

    #[test]
    fn start_caps_defaults_when_value_missing() {
        let s = serde_json::json!({"fps": {"unlock": true}, "graphics": {"set": true}});
        assert_eq!(start_caps(None, None, &s), (Some(60), Some(1)));
    }

    #[test]
    fn user_err_hides_status_body_and_maps_expiry() {
        assert_eq!(user_err(RobloxError::Unauthorized), EXPIRED);
        let e = user_err(RobloxError::Status {
            code: 500,
            body_snippet: "secret-body".into(),
        });
        assert!(!e.contains("secret-body"), "{e}");
        assert!(e.contains("500"), "{e}");
        assert_eq!(
            user_err(RobloxError::RateLimited),
            RobloxError::RateLimited.to_string()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn pre_cancelled_batch_launches_nothing() {
        let c = CancellationToken::new();
        c.cancel();
        let (d, log) = run(&["a", "b"], &c, |_| Box::pin(async { Ok(None) })).await;
        assert_eq!((d.launched, d.cancelled), (0, 2));
        assert_eq!(states(&log, "a"), ["queued", "cancelled"]);
    }

    #[tokio::test]
    async fn launch_one_rejects_before_any_launch_step() {
        let d = tempfile::tempdir().unwrap();
        let c = CancellationToken::new();
        let h = host(d.path(), "L7", "good", serde_json::json!({}), false).await;
        assert_eq!(
            launch_one(&h, &c, "b", "nope", &bar("5"), false).await,
            Err(Fail::Error("Account not found.".into()))
        );
        let specific = Bar {
            destination: "5".into(),
            server: String::new(),
            mode: crate::launch::resolve::Mode::Specific,
            ..Default::default()
        };
        assert_eq!(
            launch_one(&h, &c, "b", "L7", &specific, false).await,
            Err(Fail::Error(
                "Enter a server JobId or private server link.".into()
            ))
        );
        let calls = h.1.lock().unwrap().clone();
        assert!(!calls.contains(&"ticket".to_string()), "{calls:?}");
        assert!(!calls.contains(&"open".to_string()), "{calls:?}");

        // no cookie stored: expired without a session check
        let d2 = tempfile::tempdir().unwrap();
        let h2 = host(d2.path(), "L8", "", serde_json::json!({}), false).await;
        assert_eq!(
            launch_one(&h2, &c, "b", "L8", &bar("5"), false).await,
            Err(Fail::Error(EXPIRED.into()))
        );
        assert!(!h2.1.lock().unwrap().contains(&"validate".to_string()));
    }

    #[tokio::test]
    async fn locked_vault_stops_launch_and_batch_start() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "L9", "good", serde_json::json!({}), false).await;
        *h.0.vault.lock().unwrap() = None;
        assert_eq!(
            launch_one(&h, &CancellationToken::new(), "b", "L9", &bar("5"), false).await,
            Err(Fail::Error(LOCKED.into()))
        );
        assert_eq!(
            start_batch(&h, vec!["L9".into()], bar("5"), false, true),
            Err(LOCKED.into())
        );
        assert_eq!(
            start_batch(&h, vec![], bar("5"), false, true),
            Err("Pick at least one account.".into())
        );
    }

    #[tokio::test]
    async fn custom_settings_needs_picked_path_and_stored_copy() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "L10", "good", serde_json::json!({}), false).await;
        let st = h.st();
        let copy = st.paths.root.join(crate::commands::CLIENT_SETTINGS_COPY);
        std::fs::write(&copy, r#"{"K":1}"#).unwrap();
        // copy stored but no path picked
        assert_eq!(custom_settings(&serde_json::json!({}), st), None);
        let picked = serde_json::json!({"client": {"customSettingsPath": "C:/x.json"}});
        assert_eq!(
            custom_settings(&picked, st),
            Some(serde_json::json!({"K": 1}))
        );
        std::fs::write(&copy, "[oops").unwrap();
        assert_eq!(
            custom_settings(&picked, st),
            None,
            "unreadable copy skipped"
        );
    }

    #[tokio::test]
    async fn stale_cookie_expiry_is_ignored() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "L11", "good", serde_json::json!({}), false).await;
        let r = expire(&h, "L11", &Secret::new("older-cookie")).await;
        assert_eq!(r, Fail::Error(EXPIRED.into()));
        assert_eq!(account(&h, "L11").session, SessionState::Ok);
        assert!(!h
            .1
            .lock()
            .unwrap()
            .contains(&"accounts://changed".to_string()));
    }

    /// `cancel_all` cancels every live batch in the process: tests asserting a real batch's
    /// outcome hold `super::LIVE_BATCHES` so it never runs mid-batch.
    /// Tests that start a launching batch also pass `launch.delayMs` 0: the process-global TURN
    /// would otherwise make the next batch wait the real 2.5 s stagger.
    use super::LIVE_BATCHES;

    #[test]
    fn cancel_all_cancels_live_batches() {
        let _g = LIVE_BATCHES.blocking_lock();
        let t = CancellationToken::new();
        BATCHES.lock().unwrap().insert("CA1".into(), t.clone());
        cancel_all();
        assert!(t.is_cancelled());
        BATCHES.lock().unwrap().remove("CA1");
    }

    #[tokio::test]
    async fn push_recent_falls_back_to_place_name() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "L12", "good", serde_json::json!({}), false).await;
        // the test server has no game details: the name falls back to the id
        push_recent(h.clone(), 9, "2026-01-01T00:00:00Z".into(), 20).await;
        let rec = recents::list(&library(h.st()), 20);
        assert_eq!(rec.len(), 1);
        assert_eq!((rec[0].place_id, rec[0].name.as_str()), (9, "Place 9"));
        assert!(h
            .1
            .lock()
            .unwrap()
            .contains(&"recents://changed".to_string()));
    }

    #[tokio::test]
    async fn start_batch_dedupes_account_ids() {
        let _g = LIVE_BATCHES.lock().await;
        let d = tempfile::tempdir().unwrap();
        let h = host(
            d.path(),
            "D1",
            "good",
            serde_json::json!({"launch": {"delayMs": 0}}),
            false,
        )
        .await;
        let id = start_batch(&h, vec!["D1".into(), "D1".into()], bar("5"), false, true).unwrap();
        let mut v = Value::Null;
        for _ in 0..500 {
            if let Some(s) = batch_status(&id).filter(|s| s["done"] == true) {
                v = s;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(v["launched"], 1, "{v}");
    }

    #[tokio::test]
    async fn start_batch_clears_friend_pause() {
        let d = tempfile::tempdir().unwrap();
        let h = host(
            d.path(),
            "FP1",
            "good",
            serde_json::json!({"launch": {"delayMs": 0}}),
            false,
        )
        .await;
        for a in
            h.0.vault
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .payload_mut()
                .accounts
                .iter_mut()
        {
            a.friend_paused = true;
        }
        assert!(account(&h, "FP1").friend_paused);
        // automated launch: refused, the pause stays, nothing counted as running
        assert_eq!(
            start_batch(&h, vec!["FP1".into()], bar("5"), false, false),
            Err(FRIEND_PAUSED.into())
        );
        assert!(account(&h, "FP1").friend_paused);
        assert!(!h.0.automation.own_running("FP1"));
        start_batch(&h, vec!["FP1".into()], bar("5"), false, true).unwrap();
        assert!(!account(&h, "FP1").friend_paused);
        assert!(h
            .1
            .lock()
            .unwrap()
            .contains(&"accounts://changed".to_string()));
    }

    #[tokio::test]
    async fn pause_after_open_closes_the_new_client() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "FP3", "good", serde_json::json!({}), false).await;
        close_if_paused(h.st(), "FP3", "123456789012");
        assert!(!h.1.lock().unwrap().contains(&"close".to_string()));
        h.0.vault
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .payload_mut()
            .accounts[0]
            .friend_paused = true;
        close_if_paused(h.st(), "FP3", "123456789012");
        assert!(h.1.lock().unwrap().contains(&"close".to_string()));
    }

    #[tokio::test]
    async fn hand_over_after_open_closes_the_new_client() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "HO2", "good", serde_json::json!({}), false).await;
        h.0.automation.hand_over(&["HO2".into()]);
        close_if_paused(h.st(), "HO2", "123456789012");
        assert!(h.1.lock().unwrap().contains(&"close".to_string()));
    }

    #[tokio::test]
    async fn handed_over_account_stops_before_open() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "HO1", "good", serde_json::json!({}), false).await;
        // Another computer took it after this launch's batch started.
        h.0.automation.hand_over(&["HO1".into()]);
        let r = launch_one(&h, &CancellationToken::new(), "b", "HO1", &bar("5"), false).await;
        assert_eq!(r, Err(Fail::Cancelled));
        assert!(!h.1.lock().unwrap().contains(&"open".to_string()));
    }

    /// Run on: an account sent here counts as started only once its client really started.
    #[tokio::test(flavor = "multi_thread")]
    async fn sent_accounts_count_only_once_they_launch() {
        let _g = LIVE_BATCHES.lock().await;
        let s = serde_json::json!({"launch": {"delayMs": 0}});
        let d = tempfile::tempdir().unwrap();
        let sent = |id: &str, cookie: &str, player: bool| {
            let (dir, id, cookie, s) = (
                d.path().join(id),
                id.to_owned(),
                cookie.to_owned(),
                s.clone(),
            );
            async move {
                std::fs::create_dir_all(&dir).unwrap();
                let h = host(&dir, &id, &cookie, s, false).await;
                if !player {
                    h.1.lock().unwrap().push("no player".into());
                }
                h.0.vault
                    .lock()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .payload_mut()
                    .accounts[0]
                    .user_id = Some(7);
                let h2 = h.clone();
                let got = tokio::task::spawn_blocking(move || {
                    crate::remote::handover::launch_saved(&h2, &[7], Duration::from_secs(9))
                });
                (got.await.unwrap(), h)
            }
        };
        assert_eq!(sent("R1", "good", true).await.0, Some(vec![7]));
        // Session check fails here: it would run nowhere if the other computer let it go.
        assert_eq!(sent("R2", "bad", true).await.0, Some(vec![]));
        // Windows took the URI but no player started: unknown, so it stays where it runs.
        let (got, h) = sent("R4", "good", false).await;
        assert_eq!(got, Some(vec![]));
        assert!(h.1.lock().unwrap().contains(&"open".to_string()));
        // No cookie: not even started.
        let (got, h) = sent("R3", "", true).await;
        assert_eq!(got, Some(vec![]));
        assert!(!h.1.lock().unwrap().contains(&"validating".to_string()));
    }

    /// Locked: the watcher puts back an account the lock kept; a person's or a program's launch
    /// of the same account, and a rejoin of any other, do not start.
    #[tokio::test]
    async fn a_locked_vault_only_lets_the_watcher_put_a_running_account_back() {
        let _g = LIVE_BATCHES.lock().await;
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "K1", "good", serde_json::json!({}), false).await;
        let v = h.0.vault.lock().unwrap().take().unwrap();
        let go =
            |id: &str, how| start_batch_how(&h, ids(&[id]), bar("5"), true, how, HashMap::new());
        let rejoin = How {
            rejoin: true,
            ..Default::default()
        };
        assert_eq!(go("K1", rejoin), Err(LOCKED.into()), "nothing kept");
        h.0.watcher.keep(v.payload(), |id| id == "K1");
        drop(v);
        assert_eq!(go("K1", How::default()), Err(LOCKED.into()));
        assert_eq!(go("other", rejoin), Err(LOCKED.into()));
        let b = go("K1", rejoin).unwrap();
        let up = tokio::task::spawn_blocking(move || {
            wait_launched(&b, Duration::from_secs(9), Duration::ZERO)
        });
        assert_eq!(up.await.unwrap(), ["K1"]);
        assert!(h.1.lock().unwrap().contains(&"open".to_string()));
    }

    #[tokio::test]
    async fn a_restart_closes_the_old_client_once_the_new_one_can_open() {
        let _g = LIVE_BATCHES.lock().await;
        let how = How {
            replace: true,
            ..Default::default()
        };
        for (id, cookie, closed) in [("RS1", "good", true), ("RS2", "bad", false)] {
            let d = tempfile::tempdir().unwrap();
            let s = serde_json::json!({"launch": {"replacePrevious": false}});
            let h = host(d.path(), id, cookie, s, false).await;
            let b = start_batch_how(&h, ids(&[id]), bar("5"), true, how, HashMap::new()).unwrap();
            tokio::task::spawn_blocking(move || {
                wait_launched(&b, Duration::from_secs(9), Duration::ZERO)
            })
            .await
            .unwrap();
            let calls = h.1.lock().unwrap().clone();
            assert_eq!(calls.contains(&"close".to_string()), closed, "{calls:?}");
        }
    }

    #[tokio::test]
    async fn friend_pause_mid_launch_cancels_before_open() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path(), "FP2", "good", serde_json::json!({}), false).await;
        // Friend Disconnect lands after start_batch cleared the pause.
        {
            let mut g = h.0.vault.lock().unwrap();
            let p = g.as_mut().unwrap().payload_mut();
            p.accounts.iter_mut().for_each(|a| a.friend_paused = true);
        }
        let r = launch_one(&h, &CancellationToken::new(), "b", "FP2", &bar("5"), false).await;
        assert_eq!(r, Err(Fail::Cancelled));
        assert!(!h.1.lock().unwrap().contains(&"open".to_string()));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_batch_probes_once_and_starts_each_account_apart() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let _g = LIVE_BATCHES.lock().await;
        struct CountingPlat {
            caps: Arc<AtomicUsize>,
            trays: Arc<AtomicUsize>,
            webs: Arc<Mutex<Vec<PathBuf>>>,
            install: RobloxInstall,
        }
        impl Platform for CountingPlat {
            fn capabilities(&self) -> Capabilities {
                self.caps.fetch_add(1, SeqCst);
                Capabilities {
                    launch: true,
                    multi_instance: true,
                    ..Default::default()
                }
            }
            fn roblox_install(&self) -> Option<RobloxInstall> {
                Some(self.install.clone())
            }
            fn open_uri(&self, _: &str) -> std::io::Result<()> {
                unreachable!("opened with a shared web folder")
            }
            fn open_client(&self, _: &str, web: &std::path::Path) -> std::io::Result<()> {
                self.webs.lock().unwrap().push(web.to_owned());
                Ok(())
            }
            fn tracked_pids(&self, _: &str) -> Option<Vec<u32>> {
                Some(vec![])
            }
            fn close_tracked(&self, _: &str) -> std::io::Result<usize> {
                Ok(0)
            }
            fn close_idle_trays(&self) {
                self.trays.fetch_add(1, SeqCst);
            }
            fn hold_multi(&self) -> std::io::Result<crate::platform::Guard> {
                Err(std::io::ErrorKind::Unsupported.into())
            }
        }
        let d = tempfile::tempdir().unwrap();
        let calls: Calls = Arc::default();
        let url = server(calls.clone()).await;
        let caps = Arc::new(AtomicUsize::new(0));
        let (trays, webs) = (Arc::new(AtomicUsize::new(0)), Arc::default());
        let plat = CountingPlat {
            caps: caps.clone(),
            trays: trays.clone(),
            webs: Arc::clone(&webs),
            install: RobloxInstall {
                version_dir: Some(d.path().join("ver")),
                bootstrapper: None,
            },
        };
        let s = crate::settings::apply_patch(
            &crate::settings::defaults(),
            &serde_json::json!({"launch": {"delayMs": 0}}),
        )
        .unwrap();
        let st = AppState::for_test(&d.path().join("data"), Box::new(plat), &url, s);
        let mut v = Vault::create(&st.paths.vault(), CreateMode::Os, Arc::new(FakeOsWrap)).unwrap();
        for id in ["M1", "M2", "M3"] {
            v.payload_mut().accounts.push(
                serde_json::from_value(serde_json::json!({
                    "id": id, "username": id, "trackerId": "123456789012", "session": "ok"
                }))
                .unwrap(),
            );
            v.payload_mut().secrets.insert(
                id.into(),
                serde_json::from_value(serde_json::json!({ "cookie": "good" })).unwrap(),
            );
        }
        *st.vault.lock().unwrap() = Some(v);
        let gone = web_dir(&st, "gone");
        std::fs::create_dir_all(gone.join("EBWebView")).unwrap();
        std::fs::create_dir_all(web_dir(&st, "M2")).unwrap();
        let h = TestHost(Arc::new(st), calls);
        let bid = start_batch(
            &h,
            vec!["M1".into(), "M2".into(), "M3".into()],
            bar("5"),
            false,
            true,
        )
        .unwrap();
        let bid2 = bid.clone();
        let up = tokio::task::spawn_blocking(move || {
            wait_launched(&bid2, Duration::from_secs(5), Duration::from_secs(1))
        })
        .await
        .unwrap();
        assert_eq!(up.len(), 3);
        assert_eq!(
            caps.load(SeqCst),
            1,
            "capabilities() should be probed once per batch, not per account"
        );
        assert_eq!(trays.load(SeqCst), 3, "a tray would take over any of them");
        // Clients sharing a web folder share its sign-in (the wrong account joined).
        let want = ["M1", "M2", "M3"].map(|i| web_dir(h.st(), i));
        assert_eq!(*webs.lock().unwrap(), want);
        assert!(want.iter().all(|w| !w.ends_with("roblox-web")));
        assert!(
            !gone.exists() && want[1].exists(),
            "only a removed account's"
        );
        for id in ["M1", "M2", "M3"] {
            assert!(account(&h, id).last_launched_at.is_some());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn parallel_ticket_refreshes_only_after_slow_resolve() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let c = CancellationToken::new();

        // Fast resolve (< 15 s after ticket arrives): keeps the overlapped ticket.
        let calls = Arc::new(AtomicUsize::new(0));
        let (jr, tr) = resolve_and_ticket_parallel(
            &c,
            async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                Ok::<_, ResolveError>("ok")
            },
            || {
                let calls = calls.clone();
                async move {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    let n = calls.fetch_add(1, SeqCst) + 1;
                    Ok(format!("T{n}"))
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(jr, Ok("ok"));
        assert_eq!(tr.unwrap().as_str(), "T1");
        assert_eq!(calls.load(SeqCst), 1);

        // Slow resolve (> 15 s after ticket arrives): refetches sequentially and uses fresh ticket.
        let calls = Arc::new(AtomicUsize::new(0));
        let (jr, tr) = resolve_and_ticket_parallel(
            &c,
            async {
                tokio::time::sleep(Duration::from_secs(16)).await;
                Ok::<_, ResolveError>("ok")
            },
            || {
                let calls = calls.clone();
                async move {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    let n = calls.fetch_add(1, SeqCst) + 1;
                    Ok(format!("T{n}"))
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(jr, Ok("ok"));
        assert_eq!(tr.unwrap().as_str(), "T2");
        assert_eq!(calls.load(SeqCst), 2);

        // Slow ticket, fast resolve: ticket just arrived (elapsed == 0), no refetch.
        let calls = Arc::new(AtomicUsize::new(0));
        let (jr, tr) = resolve_and_ticket_parallel(
            &c,
            async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                Ok::<_, ResolveError>("ok")
            },
            || {
                let calls = calls.clone();
                async move {
                    tokio::time::sleep(Duration::from_secs(20)).await;
                    let n = calls.fetch_add(1, SeqCst) + 1;
                    Ok(format!("T{n}"))
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(jr, Ok("ok"));
        assert_eq!(tr.unwrap().as_str(), "T1");
        assert_eq!(calls.load(SeqCst), 1);

        // Slow failed resolve: no wasted ticket refresh.
        let calls = Arc::new(AtomicUsize::new(0));
        let (jr, _) = resolve_and_ticket_parallel(
            &c,
            async {
                tokio::time::sleep(Duration::from_secs(20)).await;
                Err::<(), _>(ResolveError::Message("none".into()))
            },
            || {
                let calls = calls.clone();
                async move {
                    let n = calls.fetch_add(1, SeqCst) + 1;
                    Ok(format!("T{n}"))
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(jr, Err(ResolveError::Message("none".into())));
        assert_eq!(calls.load(SeqCst), 1);

        // Cancel during the sequential refresh still returns Fail::Cancelled.
        let cancel_mid = CancellationToken::new();
        let cancel_mid2 = cancel_mid.clone();
        let calls = Arc::new(AtomicUsize::new(0));
        let r = resolve_and_ticket_parallel(
            &cancel_mid,
            async {
                tokio::time::sleep(Duration::from_secs(16)).await;
                Ok::<_, ResolveError>("ok")
            },
            || {
                let calls = calls.clone();
                let tok = cancel_mid2.clone();
                async move {
                    let n = calls.fetch_add(1, SeqCst) + 1;
                    if n == 2 {
                        tok.cancel();
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                    Ok(format!("T{n}"))
                }
            },
        )
        .await;
        assert!(matches!(r, Err(Fail::Cancelled)));
        assert_eq!(calls.load(SeqCst), 2);
    }
}
