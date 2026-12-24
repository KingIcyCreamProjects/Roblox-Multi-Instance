//! Background work (spec §5.4, §6.6): presence polling, session validation, headshot cache.
//! Loops idle while the vault is locked; results are dropped if a lock happened mid-flight.

use super::cmds::{emit_changed, mutate, thumb_file};
use super::{map_presence, now_iso, session_of, set_session, SessionState};
use crate::commands::{blocking, guard, CmdResult, Gen};
use crate::roblox::{
    api::{games, presence, thumbnails, users},
    RobloxClient, RobloxError, Secret,
};
use crate::AppState;
use futures_util::stream::{self, StreamExt};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::PoisonError;
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Manager};

const THUMB_TTL: Duration = Duration::from_secs(24 * 3600);
const GAME_TTL: Duration = Duration::from_secs(600);

fn setting(app: &AppHandle, ptr: &str) -> Option<serde_json::Value> {
    let st = app.state::<AppState>();
    let s = st.settings.lock().unwrap_or_else(PoisonError::into_inner);
    s.pointer(ptr).cloned()
}

fn unlocked(st: &AppState) -> bool {
    guard(&st.vault).is_some()
}

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(presence_loop(app.clone()));
    tauri::async_runtime::spawn(validate_loop(app.clone()));
    tauri::async_runtime::spawn(renew_loop(app));
}

/// Saves the session cookies Roblox renews (`RobloxClient::take_renewed`). Parked until one
/// arrives.
async fn renew_loop(app: AppHandle) {
    let roblox = app.state::<AppState>().roblox.clone();
    loop {
        roblox.wait_renewed().await;
        // The replies of one round land together: one save. A session check still running gives
        // its verdict on the cookie it sent, so that one stays until it is done.
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if !app.state::<AppState>().accounts.validating.load(SeqCst) {
                break;
            }
        }
        match blocking(&app, save_renewed).await {
            Ok(0) => {}
            Ok(n) => log::info!("Roblox renewed the session of {n} account(s)"),
            Err(e) => log::info!("renewed sessions not saved, the old ones still work: {e}"),
        }
    }
}

/// Puts each renewed cookie in place of the one it was sent for (an account that signed in
/// again meanwhile keeps its own). How many changed.
fn save_renewed(st: &AppState) -> CmdResult<usize> {
    let start = Gen::now(&st.lock_gen);
    let list = st.roblox.take_renewed();
    if list.is_empty() {
        return Ok(0);
    }
    mutate(st, start, |p| {
        let mut n = 0;
        for (sent, new) in &list {
            for s in p.secrets.values_mut() {
                if s.cookie.as_str() == sent.expose() {
                    s.cookie = zeroize::Zeroizing::new(new.expose().to_owned());
                    n += 1;
                }
            }
        }
        Ok(n)
    })
}

/// Remaining time until `last + interval`, or `Duration::ZERO` when due now.
fn remaining_wait(last: Option<Instant>, interval: Duration, now: Instant) -> Duration {
    match last {
        None => Duration::ZERO,
        Some(t) => (t + interval).saturating_duration_since(now),
    }
}

/// Event-driven presence poller: parks with zero wakeups when disabled or locked, and sleeps
/// the exact remaining `presence.intervalSec` (woken immediately on settings or unlock changes).
async fn presence_loop(app: AppHandle) {
    let mut last: Option<Instant> = None;
    let mut last_gen = None;
    loop {
        let wake = app.state::<AppState>().accounts.sync_wake.clone();
        let notified = wake.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        let (on, secs) = {
            let st = app.state::<AppState>();
            let s = st.settings.lock().unwrap_or_else(PoisonError::into_inner);
            (
                s.pointer("/presence/enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                s.pointer("/presence/intervalSec")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(30)
                    .clamp(15, 300),
            )
        };
        if !on {
            last = None;
            let cleared = {
                let st = app.state::<AppState>();
                let mut map = st
                    .accounts
                    .presence
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if map.is_empty() {
                    false
                } else {
                    map.clear();
                    true
                }
            };
            if cleared {
                emit_changed(&app);
            }
            notified.await;
            continue;
        }
        if !unlocked(&app.state::<AppState>()) {
            last = None;
            notified.await;
            continue;
        }
        // A lock since the last tick emptied the presence map: refill it right away.
        let g = Some(Gen::now(&app.state::<AppState>().lock_gen));
        if g != last_gen {
            last = None;
            last_gen = g;
        }
        let wait = remaining_wait(last, Duration::from_secs(secs), Instant::now());
        if wait.is_zero() {
            presence_tick(&app).await;
            last = Some(Instant::now());
            continue;
        }
        tokio::select! {
            _ = notified => {}
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

async fn presence_tick(app: &AppHandle) {
    let st_guard = app.state::<AppState>();
    let st: &AppState = &st_guard;
    let start = Gen::now(&st.lock_gen);
    // Authenticated presence shows game info; use the first account with a good session.
    let snap = guard(&st.vault).as_ref().map(|v| {
        let p = v.payload();
        let ids: Vec<(String, u64)> = p
            .accounts
            .iter()
            .filter_map(|a| a.user_id.map(|u| (a.id.clone(), u)))
            .collect();
        let cookie = p
            .accounts
            .iter()
            .filter(|a| a.session == SessionState::Ok)
            .find_map(|a| {
                let s = p.secrets.get(&a.id).filter(|s| !s.cookie.is_empty())?;
                Some((a.id.clone(), Secret::new(s.cookie.as_str())))
            });
        (ids, cookie)
    });
    let Some((ids, owner)) = snap else { return };
    if ids.is_empty() {
        return;
    }
    let uids: Vec<u64> = ids
        .iter()
        .map(|(_, u)| *u)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let (res, dead) = fetch_presence(&st.roblox, &uids, owner.as_ref().map(|(_, c)| c)).await;
    if let (true, Some((id, c))) = (dead, &owner) {
        let (id, c) = (id.clone(), Secret::new(c.expose()));
        match blocking(app, move |st| super::cmds::expire_session(st, &id, &c)).await {
            Ok(true) => emit_changed(app),
            Ok(false) => {}
            Err(e) => log::debug!("session state not saved: {e}"),
        }
    }
    let pres = match res {
        Ok(p) => p,
        Err(e) => {
            log::debug!("presence: {e}");
            return;
        }
    };
    let names = game_names(st, pres.iter().filter_map(|p| p.universe_id).collect()).await;
    let now = now_iso();
    let pres_by_uid: HashMap<u64, &presence::Presence> =
        pres.iter().map(|p| (p.user_id, p)).collect();
    let id_to_uid: HashMap<&str, u64> = ids.iter().map(|(i, u)| (i.as_str(), *u)).collect();
    let mut changed = false;
    {
        let mut map = st
            .accounts
            .presence
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !start.current(&st.lock_gen) {
            return;
        }
        // entries for removed accounts, or users Roblox no longer reports, go
        let before = map.len();
        map.retain(|id, _| {
            id_to_uid
                .get(id.as_str())
                .is_some_and(|u| pres_by_uid.contains_key(u))
        });
        changed |= map.len() != before;
        for (id, uid) in &ids {
            let Some(&p) = pres_by_uid.get(uid) else {
                continue;
            };
            let name = p.universe_id.and_then(|u| names.get(&u).cloned());
            let np = map_presence(p, name, &now);
            changed |= map.get(id).is_none_or(|o| !o.same(&np));
            map.insert(id.clone(), np);
        }
    }
    if changed {
        emit_changed(app);
    }
}

/// Presence with `cookie`; if Roblox rejects that cookie (401), fall back to public presence so
/// one dead session can't freeze presence for every account. `true` = the cookie is dead.
async fn fetch_presence(
    c: &RobloxClient,
    uids: &[u64],
    cookie: Option<&Secret>,
) -> (crate::roblox::Result<Vec<presence::Presence>>, bool) {
    match presence::get(c, uids, cookie).await {
        Err(RobloxError::Unauthorized) => (presence::get(c, uids, None).await, true),
        r => (r, false),
    }
}

/// universeId → name, cached 10 min. Failures just mean no names this round.
async fn game_names(
    st: &AppState,
    universes: HashSet<u64>,
) -> std::collections::HashMap<u64, String> {
    let need: Vec<u64> = {
        let c = st
            .accounts
            .games
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        universes
            .iter()
            .filter(|u| c.get(u).is_none_or(|(_, t)| t.elapsed() > GAME_TTL))
            .copied()
            .collect()
    };
    if !need.is_empty() {
        match games::by_universe(&st.roblox, &need).await {
            Ok(gs) => {
                let mut c = st
                    .accounts
                    .games
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                for g in gs {
                    c.insert(g.id, (g.name, Instant::now()));
                }
            }
            Err(e) => log::debug!("game names: {e}"),
        }
    }
    let c = st
        .accounts
        .games
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    universes
        .into_iter()
        .filter_map(|u| c.get(&u).map(|(n, _)| (u, n.clone())))
        .collect()
}

/// On every unlock, then every `session.validateIntervalMin`.
/// Parks with zero wakeups while locked and sleeps the exact remaining interval while unlocked.
async fn validate_loop(app: AppHandle) {
    let mut last_gen = None;
    let mut last_run = Instant::now();
    loop {
        let wake = app.state::<AppState>().accounts.sync_wake.clone();
        let notified = wake.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        let (is_unlocked, g, mins) = {
            let st = app.state::<AppState>();
            let g = Some(Gen::now(&st.lock_gen));
            let is_unlocked = unlocked(&st);
            let mins = st
                .settings
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pointer("/session/validateIntervalMin")
                .and_then(|v| v.as_u64());
            (is_unlocked, g, mins)
        };
        if !is_unlocked {
            notified.await;
            continue;
        }
        let interval = Duration::from_secs(mins.unwrap_or(30).max(5).saturating_mul(60));
        let wait = if g != last_gen || validate_due(last_run, mins) {
            // only a pass that actually ran resets the schedule (busy or locked: retry in 5 s)
            let ran = match Flight::claim(&app) {
                Some(f) => validate(&app, None, f).await,
                None => false,
            };
            if ran {
                last_gen = g;
                last_run = Instant::now();
                kick_headshots(&app);
                continue;
            }
            Duration::from_secs(5)
        } else {
            remaining_wait(Some(last_run), interval, Instant::now())
        };
        tokio::select! {
            _ = notified => {}
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

/// Whether `session.validateIntervalMin` (default 30, at least 5) has passed since `last_run`.
fn validate_due(last_run: Instant, mins: Option<u64>) -> bool {
    let mins = mins.unwrap_or(30).max(5);
    last_run.elapsed() >= Duration::from_secs(mins.saturating_mul(60))
}

/// Single flight for validation: claimed before a pass is started (so a caller knows at once
/// whether it runs) and held by the pass; dropping it frees the slot.
pub(crate) struct Flight(AppHandle);
impl Flight {
    pub(crate) fn claim(app: &AppHandle) -> Option<Self> {
        let busy = app
            .state::<AppState>()
            .accounts
            .validating
            .swap(true, SeqCst);
        (!busy).then(|| Flight(app.clone()))
    }
}
impl Drop for Flight {
    fn drop(&mut self) {
        self.0
            .state::<AppState>()
            .accounts
            .validating
            .store(false, SeqCst);
    }
}

/// Check sessions (all, or `ids`) against Roblox; rate limited by the client.
/// `false` = skipped (locked, or a lock happened mid-pass). Results that couldn't be saved
/// are dropped but the pass still counts.
pub(crate) async fn validate(app: &AppHandle, ids: Option<Vec<String>>, _flight: Flight) -> bool {
    let st_guard = app.state::<AppState>();
    let st: &AppState = &st_guard;
    let start = Gen::now(&st.lock_gen);
    let list: Vec<(String, Secret)> = match guard(&st.vault).as_ref() {
        Some(v) => {
            let p = v.payload();
            p.accounts
                .iter()
                .filter(|a| ids.as_ref().is_none_or(|ids| ids.contains(&a.id)))
                .filter_map(|a| {
                    let s = p.secrets.get(&a.id).filter(|s| !s.cookie.is_empty())?;
                    Some((a.id.clone(), Secret::new(s.cookie.as_str())))
                })
                .collect()
        }
        None => return false,
    };
    let stopped = AtomicBool::new(false);
    let mut results = Vec::with_capacity(list.len());
    let mut s = stream::iter(list)
        .map(|(id, c)| {
            let stopped = &stopped;
            async move {
                if stopped.load(Relaxed) || !start.current(&st.lock_gen) {
                    stopped.store(true, Relaxed);
                    return None;
                }
                let r = users::authenticated(&st.roblox, &c).await;
                if !start.current(&st.lock_gen) {
                    stopped.store(true, Relaxed);
                    return None;
                }
                Some(Checked {
                    id,
                    cookie: c,
                    session: session_of(&r),
                    user: r.ok(),
                })
            }
        })
        .buffer_unordered(8);
    while let Some(item) = s.next().await {
        match item {
            Some(c) => results.push(c),
            None => return false, // locked: stop; cookies drop (zeroized) here
        }
    }
    if !start.current(&st.lock_gen) {
        return false;
    }
    let h = app.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let st = h.state::<AppState>();
        let mut g = guard(&st.vault);
        let v = g.as_mut()?;
        if !start.current(&st.lock_gen) {
            return None;
        }
        let mut before = v.payload().clone();
        let changed = if apply_checks(v.payload_mut(), results, &now_iso()) {
            if let Err(e) = v.save() {
                // Memory must match disk: the pass is dropped. Still counts as run, so the
                // next try waits the normal interval (no 5 s retry storm against Roblox).
                *v.payload_mut() = before;
                log::warn!("saving session states failed: {}", crate::commands::verr(e));
                false
            } else {
                before.wipe();
                true
            }
        } else {
            before.wipe();
            false
        };
        Some(changed)
    })
    .await
    .ok()
    .flatten();
    let Some(changed) = outcome else {
        return false;
    };
    if changed {
        emit_changed(app);
    }
    true
}

pub(crate) struct Checked {
    pub id: String,
    /// The cookie that was checked; a result only applies if it is still the saved one.
    pub cookie: Secret,
    pub session: SessionState,
    pub user: Option<users::AuthUser>,
}

/// Apply results; returns whether anything changed (to save). A check that could not reach
/// Roblox (`Unknown`) is no verdict: it keeps the old state and `lastValidatedAt`. An `Ok`
/// account that has lost its cookie becomes `Expired` (it needs a sign-in).
pub(crate) fn apply_checks(
    p: &mut crate::vault::model::VaultPayload,
    results: Vec<Checked>,
    now: &str,
) -> bool {
    let mut dirty = false;
    let lost: Vec<String> = p
        .accounts
        .iter()
        .filter(|a| a.session == SessionState::Ok)
        .filter(|a| p.secrets.get(&a.id).is_none_or(|s| s.cookie.is_empty()))
        .map(|a| a.id.clone())
        .collect();
    for id in lost {
        dirty |= set_session(p, &id, SessionState::Expired, None);
    }
    let by_id: HashMap<String, usize> = p
        .accounts
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id.clone(), i))
        .collect();
    for c in results
        .into_iter()
        .filter(|c| c.session != SessionState::Unknown)
    {
        let same = p
            .secrets
            .get(&c.id)
            .is_some_and(|s| s.cookie.as_str() == c.cookie.expose());
        if !same {
            continue; // cookie replaced (re-sign-in, paste) while we were checking
        }
        let Some(&idx) = by_id.get(&c.id) else {
            continue;
        };
        // A cookie that signs in as someone else (mis-paired import) is no good session for
        // this account: it needs a sign-in. The cookie itself is kept, and the row keeps its name.
        let saved_uid = p.accounts[idx].user_id;
        let other = match (&c.user, saved_uid) {
            (Some(u), Some(x)) if u.id != x => {
                // RMI's own id: a Roblox user id resolves publicly to the username
                log::warn!(
                    "session check: the cookie of account {} belongs to another user",
                    c.id
                );
                true
            }
            _ => false,
        };
        let session = if other {
            SessionState::Expired
        } else {
            c.session
        };
        let _ = set_session(p, &c.id, session, None);
        let a = &mut p.accounts[idx];
        a.last_validated_at = Some(now.to_owned());
        dirty = true; // saved too, or the next unlock forgets the check
        if let Some(u) = c.user.filter(|_| !other) {
            if a.username != u.name || a.display_name != u.display_name {
                a.username = u.name;
                a.display_name = u.display_name;
                dirty = true;
            }
        }
    }
    dirty
}

fn fresh(path: &std::path::Path) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| {
            SystemTime::now()
                .duration_since(t)
                .is_ok_and(|d| d < THUMB_TTL)
        })
}

fn images_on(app: &AppHandle) -> bool {
    setting(app, "/images/enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

async fn save_image(st: &AppState, url: &str, dest: std::path::PathBuf) -> bool {
    match st.roblox.get_cdn(url).await {
        Ok(b) => tokio::task::spawn_blocking(move || {
            let r = dest
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| {
                    // own temp name: concurrent fetches of one image never share a .tmp
                    let tmp = dest.with_extension(format!("{}.tmp", super::new_id()));
                    let r = std::fs::write(&tmp, &b).and_then(|_| std::fs::rename(&tmp, &dest));
                    if r.is_err() {
                        let _ = std::fs::remove_file(&tmp);
                    }
                    r
                });
            r.inspect_err(|e| log::warn!("thumbnail write failed: {e}"))
                .is_ok()
        })
        .await
        .unwrap_or(false),
        Err(e) => {
            log::debug!("thumbnail download: {e}");
            false
        }
    }
}

/// Fetch missing or stale 48 px headshots for every account. Roblox draws a picture it has
/// not made in this size yet and answers "Pending" meanwhile: asked again in a moment, or a new
/// account had no picture until the next session check, half an hour later.
async fn headshots(app: &AppHandle) {
    for _ in 0..4 {
        if !images_on(app) {
            return;
        }
        let (saved, pending) = fetch_headshots(&app.state::<AppState>()).await;
        if saved {
            emit_changed(app);
        }
        if !pending {
            return;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// One round of `headshots`: whether it saved any, and whether some are still being drawn.
async fn fetch_headshots(st: &AppState) -> (bool, bool) {
    const NONE: (bool, bool) = (false, false);
    let start = Gen::now(&st.lock_gen);
    let uids: Vec<u64> = match guard(&st.vault).as_ref() {
        Some(v) => v
            .payload()
            .accounts
            .iter()
            .filter_map(|a| a.user_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect(),
        None => return NONE,
    };
    if uids.is_empty() {
        return NONE;
    }
    let thumbs_dir = st.paths.cache.join("thumbs");
    let need: Vec<u64> = tokio::task::spawn_blocking(move || {
        uids.into_iter()
            .filter(|u| !fresh(&thumbs_dir.join(format!("{u}-48.png"))))
            .collect()
    })
    .await
    .unwrap_or_default();
    if need.is_empty() || !start.current(&st.lock_gen) {
        return NONE;
    }
    let thumbs = match thumbnails::headshots(&st.roblox, &need, "48x48").await {
        Ok(t) => t,
        Err(e) => {
            log::debug!("headshots: {e}");
            return NONE;
        }
    };
    if !start.current(&st.lock_gen) {
        return NONE;
    }
    let pending = thumbs.iter().any(|t| t.state == "Pending");
    let jobs: Vec<(u64, String)> = thumbs
        .into_iter()
        .filter(|t| t.state == "Completed")
        .filter_map(|t| Some((t.target_id, t.image_url?)))
        .collect();
    let mut any = false;
    let mut s = stream::iter(jobs)
        .map(|(uid, url)| async move {
            if !start.current(&st.lock_gen) {
                return false;
            }
            let ok = save_image(st, &url, thumb_file(st, uid, 48)).await;
            if ok {
                st.accounts.note_thumb_48(uid, true);
            }
            ok
        })
        .buffer_unordered(8);
    while let Some(ok) = s.next().await {
        any |= ok;
        if !start.current(&st.lock_gen) {
            return NONE;
        }
    }
    (any, pending)
}

pub fn kick_headshots(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { headshots(&app).await });
}

/// Cached 420x420 full-body PNG path, fetched when missing or stale.
pub async fn avatar_full(app: &AppHandle, user_id: u64) -> Option<String> {
    let st_guard = app.state::<AppState>();
    let st: &AppState = &st_guard;
    let start = Gen::now(&st.lock_gen);
    let f = thumb_file(st, user_id, 420);
    let f_check = f.clone();
    let is_fresh = tokio::task::spawn_blocking(move || fresh(&f_check))
        .await
        .unwrap_or(false);
    let mut saved = false;
    if !is_fresh && images_on(app) && start.current(&st.lock_gen) {
        if let Ok(Some(t)) = thumbnails::avatar(&st.roblox, user_id, "420x420").await {
            if start.current(&st.lock_gen) {
                if let (true, Some(url)) = (t.state == "Completed", t.image_url.as_deref()) {
                    saved = save_image(st, url, f.clone()).await;
                }
            }
        }
    }
    if !start.current(&st.lock_gen) {
        return None;
    }
    if is_fresh || saved {
        return Some(f.display().to_string());
    }
    let f_out = f.clone();
    let exists = tokio::task::spawn_blocking(move || f_out.is_file())
        .await
        .unwrap_or(false);
    exists.then(|| f.display().to_string())
}

#[cfg(test)]
mod tests {
    use crate::accounts::{session_of, SessionState};
    use crate::roblox::{api::users, BaseUrls, RobloxClient, Secret};
    use axum::{http::HeaderMap, http::StatusCode, response::IntoResponse, routing::get, Router};

    /// Mock users API: cookie "good" → 200, anything else → 401.
    async fn serve() -> RobloxClient {
        async fn me(h: HeaderMap) -> axum::response::Response {
            let c = h.get("cookie").and_then(|v| v.to_str().ok()).unwrap_or("");
            if c == ".ROBLOSECURITY=good" {
                axum::Json(serde_json::json!({"id": 1, "name": "a", "displayName": "A"}))
                    .into_response()
            } else {
                StatusCode::UNAUTHORIZED.into_response()
            }
        }
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let app = Router::new().route("/v1/users/authenticated", get(me));
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        RobloxClient::new(BaseUrls::all(&url))
    }

    #[tokio::test]
    async fn a_picture_still_being_drawn_is_asked_for_again() {
        use crate::accounts::{cmds::mutate, upsert, Identity};
        use crate::commands::Gen;
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        static BLOCKED: AtomicBool = AtomicBool::new(false);
        let heads = || async {
            let state = ["Pending", "Blocked"][usize::from(BLOCKED.load(SeqCst))];
            axum::Json(serde_json::json!({"data": [{"targetId": 7, "state": state}]}))
        };
        let app = Router::new().route("/v1/users/avatar-headshot", get(heads));
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_state(d.path(), crate::roblox::mock(app).await);
        assert_eq!(super::fetch_headshots(&st).await, (false, false), "empty");
        let who = Identity {
            user_id: 7,
            username: "a".into(),
            display_name: String::new(),
        };
        mutate(&st, Gen::now(&st.lock_gen), |p| {
            Ok(upsert(p, &who, None, None))
        })
        .unwrap();
        assert_eq!(super::fetch_headshots(&st).await, (false, true));
        BLOCKED.store(true, SeqCst);
        assert_eq!(super::fetch_headshots(&st).await, (false, false));
    }

    /// Roblox may send a new session cookie with any reply and refuses the old one later.
    #[tokio::test]
    async fn renewed_cookies_are_saved_for_the_account_that_sent_the_old_one() {
        use super::save_renewed;
        use crate::accounts::{cmds::mutate, tests::cookie, upsert, Identity};
        use crate::commands::{guard, Gen};
        use axum::{http::header::SET_COOKIE, routing::post, Json};
        let (old, mid, new) = (cookie("old"), cookie("mid"), cookie("new"));
        let (o, m, n) = (old.clone(), mid.clone(), new.clone());
        // every reply renews: old -> mid with the CSRF 403, mid -> new, new stays
        let renew = move |h: &HeaderMap| {
            let c = h.get("cookie").unwrap().to_str().unwrap();
            let next = if c.contains(&o) { &m } else { &n };
            [(SET_COOKIE, format!(".ROBLOSECURITY={next}; HttpOnly"))]
        };
        let r2 = renew.clone();
        let app = Router::new()
            .route(
                "/v1/authentication-ticket",
                post(move |h: HeaderMap| async move {
                    let t = [("x-csrf-token", "tok")];
                    if h.contains_key("x-csrf-token") {
                        ([("rbx-authentication-ticket", "T")], StatusCode::OK).into_response()
                    } else {
                        (StatusCode::FORBIDDEN, renew(&h), t).into_response()
                    }
                }),
            )
            .route(
                "/v1/users/authenticated",
                get(move |h: HeaderMap| async move {
                    let u = serde_json::json!({"id": 1, "name": "a", "displayName": "A"});
                    (r2(&h), Json(u))
                }),
            )
            .route(
                "/v1/logoutfromallsessionsandreauthenticate",
                post(|| async { [(SET_COOKIE, ".ROBLOSECURITY=; expires=Thu, 01 Jan 1970")] }),
            );
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_state(d.path(), crate::roblox::mock(app).await);
        let add = |uid, c: &str| {
            let who = Identity {
                user_id: uid,
                username: format!("u{uid}"),
                display_name: String::new(),
            };
            let c = zeroize::Zeroizing::new(c.to_owned());
            mutate(&st, Gen::now(&st.lock_gen), |p| {
                Ok(upsert(p, &who, Some(c), None).1)
            })
            .unwrap()
        };
        let (a, b) = (add(1, &old), add(2, &cookie("other")));
        let saved = |id: &str| {
            let g = guard(&st.vault);
            let p = g.as_ref().unwrap().payload();
            let at = p.accounts.iter().find(|x| x.id == id).unwrap().cookie_at;
            (p.secrets[id].cookie.to_string(), at)
        };
        let before = (saved(&a), saved(&b));
        assert_eq!(save_renewed(&st), Ok(0));

        let ck = Secret::new(old.as_str());
        crate::roblox::api::auth::ticket(&st.roblox, &ck)
            .await
            .unwrap();
        users::authenticated(&st.roblox, &Secret::new(mid.as_str()))
            .await
            .unwrap();
        users::authenticated(&st.roblox, &Secret::new(new.as_str()))
            .await
            .unwrap();
        assert_eq!(save_renewed(&st), Ok(2), "old -> mid -> new, in order");
        assert_eq!(saved(&a).0, new);
        assert!(saved(&a).1 > before.0 .1, "account sync sends the new one");
        assert_eq!(saved(&b), before.1, "nobody else's cookie changes");
        assert_eq!(save_renewed(&st), Ok(0));

        // a cleared cookie is no new one, and a lock drops what was not saved yet
        crate::roblox::api::account::signout_others(&st.roblox, &Secret::new(new.as_str()))
            .await
            .unwrap();
        assert!(st.roblox.take_renewed().is_empty());
        users::authenticated(&st.roblox, &ck).await.unwrap();
        st.roblox.clear_csrf();
        assert_eq!(save_renewed(&st), Ok(0));
        assert_eq!(saved(&a).0, new);
    }

    #[test]
    fn stale_results_ignored() {
        use super::{apply_checks, Checked};
        use crate::accounts::{upsert, Identity};
        use zeroize::Zeroizing;
        let mut p = crate::vault::model::VaultPayload::default();
        let who = |n: &str| Identity {
            user_id: 1,
            username: n.into(),
            display_name: n.into(),
        };
        let (_, id) = upsert(&mut p, &who("a"), Some(Zeroizing::new("old".into())), None);
        let check = |c: &str| Checked {
            id: id.clone(),
            cookie: Secret::new(c),
            session: SessionState::Expired,
            user: None,
        };
        // cookie replaced since the snapshot: no change
        assert!(!apply_checks(&mut p, vec![check("older")], "t"));
        assert_eq!(p.accounts[0].session, SessionState::Ok);
        assert!(apply_checks(&mut p, vec![check("old")], "t"));
        assert_eq!(p.accounts[0].session, SessionState::Expired);
        assert_eq!(p.accounts[0].last_validated_at.as_deref(), Some("t"));
        // offline: no verdict, nothing changes
        let offline = Checked {
            session: SessionState::Unknown,
            ..check("old")
        };
        assert!(!apply_checks(&mut p, vec![offline], "t2"));
        assert_eq!(p.accounts[0].session, SessionState::Expired);
        assert_eq!(p.accounts[0].last_validated_at.as_deref(), Some("t"));
        // ok without a cookie: needs a sign-in
        p.accounts[0].session = SessionState::Ok;
        p.secrets.clear();
        assert!(apply_checks(&mut p, vec![], "t3"));
        assert_eq!(p.accounts[0].session, SessionState::Expired);
    }

    #[test]
    fn cookie_of_another_user_needs_sign_in() {
        use super::{apply_checks, Checked};
        use crate::accounts::{upsert, Identity};
        use zeroize::Zeroizing;
        let mut p = crate::vault::model::VaultPayload::default();
        let who = Identity {
            user_id: 1,
            username: "a".into(),
            display_name: "A".into(),
        };
        let (_, id) = upsert(&mut p, &who, Some(Zeroizing::new("c".into())), None);
        let check = || Checked {
            id: id.clone(),
            cookie: Secret::new("c"),
            session: SessionState::Ok,
            user: Some(users::AuthUser {
                id: 2,
                name: "b".into(),
                display_name: "B".into(),
            }),
        };
        assert!(apply_checks(&mut p, vec![check()], "t"));
        assert_eq!(p.accounts[0].session, SessionState::Expired);
        assert_eq!(p.accounts[0].username, "a"); // not renamed to the other user
        assert_eq!(p.secrets[&id].cookie.as_str(), "c"); // cookie kept
                                                         // no stored userId: nothing to compare, the check is trusted as before
        p.accounts[0].user_id = None;
        assert!(apply_checks(&mut p, vec![check()], "t2"));
        assert_eq!(p.accounts[0].session, SessionState::Ok);
        assert_eq!(p.accounts[0].username, "b");
    }

    #[test]
    fn shorter_validate_interval_applies_at_once() {
        use super::validate_due;
        use std::time::{Duration, Instant};
        let Some(ten_min_ago) = Instant::now().checked_sub(Duration::from_secs(600)) else {
            return; // clock started less than 10 min ago (fresh boot)
        };
        assert!(validate_due(ten_min_ago, Some(5)));
        assert!(!validate_due(ten_min_ago, Some(60)));
        assert!(!validate_due(ten_min_ago, None)); // default 30
        assert!(validate_due(ten_min_ago, Some(0))); // floor of 5
    }

    #[test]
    fn remaining_wait_computes_exact_sleep_until_next_tick() {
        use super::remaining_wait;
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let iv = Duration::from_secs(30);
        assert_eq!(remaining_wait(None, iv, now), Duration::ZERO);
        assert_eq!(remaining_wait(Some(now), iv, now), iv);
        if let Some(t) = now.checked_sub(Duration::from_secs(12)) {
            assert_eq!(remaining_wait(Some(t), iv, now), Duration::from_secs(18));
        }
        if let Some(t) = now.checked_sub(Duration::from_secs(40)) {
            assert_eq!(remaining_wait(Some(t), iv, now), Duration::ZERO);
        }
    }

    #[tokio::test]
    async fn dead_presence_cookie_falls_back_to_public() {
        use axum::routing::post;
        async fn pres(h: HeaderMap) -> axum::response::Response {
            match h.get("cookie").and_then(|v| v.to_str().ok()) {
                Some(c) if c != ".ROBLOSECURITY=good" => StatusCode::UNAUTHORIZED.into_response(),
                _ => axum::Json(serde_json::json!({"userPresences": [
                    {"userId": 1, "userPresenceType": 1}
                ]}))
                .into_response(),
            }
        }
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let app = Router::new().route("/v1/presence/users", post(pres));
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let c = RobloxClient::new(BaseUrls::all(&url));
        let (r, dead) = super::fetch_presence(&c, &[1], Some(&Secret::new("stale"))).await;
        assert!(dead);
        assert_eq!(r.unwrap()[0].user_id, 1);
        let (r, dead) = super::fetch_presence(&c, &[1], Some(&Secret::new("good"))).await;
        assert!(!dead);
        assert_eq!(r.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn session_states_from_server() {
        let c = serve().await;
        let ok = users::authenticated(&c, &Secret::new("good")).await;
        assert_eq!(session_of(&ok), SessionState::Ok);
        let bad = users::authenticated(&c, &Secret::new("stale")).await;
        assert_eq!(session_of(&bad), SessionState::Expired);
        let down = RobloxClient::new(BaseUrls::all("http://127.0.0.1:9"));
        let r = users::authenticated(&down, &Secret::new("good")).await;
        assert_eq!(session_of(&r), SessionState::Unknown);
    }

    #[test]
    fn check_takes_new_name_and_stamps_time() {
        use super::{apply_checks, Checked};
        use crate::accounts::{upsert, Identity};
        use zeroize::Zeroizing;
        let mut p = crate::vault::model::VaultPayload::default();
        let who = Identity {
            user_id: 1,
            username: "old".into(),
            display_name: "Old".into(),
        };
        let (_, id) = upsert(&mut p, &who, Some(Zeroizing::new("c".into())), None);
        let renamed = Checked {
            id: id.clone(),
            cookie: Secret::new("c"),
            session: SessionState::Ok,
            user: Some(users::AuthUser {
                id: 1,
                name: "new".into(),
                display_name: "New".into(),
            }),
        };
        assert!(apply_checks(&mut p, vec![renamed], "t"));
        let a = &p.accounts[0];
        assert_eq!(
            (a.username.as_str(), a.display_name.as_str()),
            ("new", "New")
        );
        assert_eq!(a.last_validated_at.as_deref(), Some("t"));
    }

    #[test]
    fn fresh_needs_recent_existing_file() {
        use super::fresh;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("48.png");
        assert!(!fresh(&f), "missing");
        std::fs::write(&f, b"x").unwrap();
        assert!(fresh(&f), "just written");
    }

    #[test]
    fn cookie_sweep_leaves_pending_alone() {
        use super::apply_checks;
        use crate::accounts::{upsert, Identity};
        use zeroize::Zeroizing;
        let mut p = crate::vault::model::VaultPayload::default();
        let who = Identity {
            user_id: 2,
            username: "p".into(),
            display_name: "P".into(),
        };
        upsert(&mut p, &who, None, Some(Zeroizing::new("pw".into())));
        assert!(!apply_checks(&mut p, vec![], "t"));
        assert_eq!(p.accounts[0].session, SessionState::Pending);
    }
}
