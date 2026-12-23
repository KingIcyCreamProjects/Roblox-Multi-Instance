//! Run here: a running account moves from one of the owner's paired computers to this one.
//! The other computer closes its client for good (auto-relaunch stays off it), then the UI
//! launches it here with the normal Play, into the server it was in (`spots`). Accounts match
//! by Roblox user id; no cookie or secret crosses the network.
//! Run on: the other way round. The paired computer launches it first, into that server too
//! (a refusal closes nothing), then it closes everywhere else.

use crate::launch::launcher::Host;
use crate::roblox::api::presence;
use crate::AppState;
use serde::Serialize;
use std::time::{Duration, Instant};
use tauri::Manager;

/// What a hand-over needs from the app (vault, process list, auto-relaunch). Blocking calls.
pub trait Local: Send + Sync {
    /// Roblox user ids with a client open here. `None` while the vault is locked.
    fn running(&self) -> Option<Vec<u64>>;
    /// Close these accounts' clients for good. Returns the ids with no client left here
    /// (ids that were not running count as released). `None` while the vault is locked.
    fn release(&self, ids: &[u64]) -> Option<Vec<u64>>;
    /// Start launching these accounts here, each into the server it plays in now, else its
    /// own destination (like Play; no destination opens Roblox's home screen). Returns the ids whose client started (ids
    /// not saved or signed in here are left out). `None` while the vault is locked.
    fn launch(&self, ids: &[u64]) -> Option<Vec<u64>>;
    /// Accounts can be launched here (Roblox or Sober installed).
    fn can_launch(&self) -> bool;
    /// Run on: no automated launch or relaunch of these accounts here while they move.
    /// Returns what it held (give it back with `unhold`, which needs no unlocked vault).
    fn hold(&self, _ids: &[u64]) -> Vec<Held> {
        Vec::new()
    }
    /// Automated launches and relaunches of these held accounts again.
    fn unhold(&self, _held: &[Held]) {}
    /// Account sync: this computer's digest. `None` while locked or sync is off here.
    fn accounts_digest(&self) -> Option<String> {
        None
    }
    /// Account sync: merge the accounts of the paired computer `from`; this computer's set
    /// afterwards and its digest. `None` while locked or sync is off here.
    fn accounts_merge(
        &self,
        _w: &crate::accounts::mirror::Wire,
        _from: &str,
    ) -> Option<(crate::accounts::mirror::Wire, String)> {
        None
    }
}

/// A held account: (user id, account id, username).
pub type Held = (u64, String, String);

/// The real `Local`.
pub struct AppLocal(pub tauri::AppHandle);

impl Local for AppLocal {
    fn running(&self) -> Option<Vec<u64>> {
        running_ids(self.0.state::<AppState>().inner())
    }
    fn release(&self, ids: &[u64]) -> Option<Vec<u64>> {
        release(self.0.state::<AppState>().inner(), ids)
    }
    fn launch(&self, ids: &[u64]) -> Option<Vec<u64>> {
        launch_saved(&self.0, ids, LAUNCH_WAIT)
    }
    fn can_launch(&self) -> bool {
        can_launch(self.0.state::<AppState>().inner())
    }
    fn hold(&self, ids: &[u64]) -> Vec<Held> {
        hold(self.0.state::<AppState>().inner(), ids)
    }
    fn unhold(&self, held: &[Held]) {
        unhold(self.0.state::<AppState>().inner(), held)
    }
    fn accounts_digest(&self) -> Option<String> {
        crate::accounts::mirror::local_digest(self.0.state::<AppState>().inner())
    }
    fn accounts_merge(
        &self,
        w: &crate::accounts::mirror::Wire,
        from: &str,
    ) -> Option<(crate::accounts::mirror::Wire, String)> {
        let st = self.0.state::<AppState>();
        let start = crate::commands::Gen::now(&st.lock_gen);
        crate::accounts::mirror::merge_into(&self.0, w, from, start)
    }
}

/// `Local::hold`. Blocking.
pub(super) fn hold(st: &AppState, ids: &[u64]) -> Vec<Held> {
    let Some(mut accs) = saved(st) else {
        return Vec::new();
    };
    accs.retain(|a| ids.contains(&a.0));
    // only clients here (an account handed away earlier must stay so after `unhold`); an
    // unreadable process list holds them all
    if let Some(here) = live(st, &accs) {
        accs.retain(|a| here.contains(&a.0));
    }
    let held: Vec<Held> = accs
        .into_iter()
        .map(|(uid, user, _, id)| (uid, id, user))
        .collect();
    let names: Vec<String> = held.iter().map(|h| h.1.clone()).collect();
    st.automation.hand_over(&names);
    let mut r = relaunch(st);
    for (_, _, user) in &held {
        r.quiet(user);
    }
    held
}

/// `Local::unhold`. Blocking.
pub(super) fn unhold(st: &AppState, held: &[Held]) {
    let names: Vec<String> = held.iter().map(|h| h.1.clone()).collect();
    st.automation.take_back(&names);
    let mut r = relaunch(st);
    for (_, _, user) in held {
        r.unquiet(user);
    }
}

fn relaunch(st: &AppState) -> std::sync::MutexGuard<'_, crate::automation::relaunch::Engine> {
    st.automation
        .relaunch
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Each account's latest `launch_saved`, by account id: a late-client watch for an earlier
/// one leaves the account alone once a newer launch of it started.
static LAUNCHES: std::sync::Mutex<Option<std::collections::HashMap<String, u64>>> =
    std::sync::Mutex::new(None);

/// The account's launch generation; `bump` starts a new one.
fn launch_gen(id: &str, bump: bool) -> u64 {
    let mut g = LAUNCHES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let n = g
        .get_or_insert_with(Default::default)
        .entry(id.into())
        .or_default();
    *n += u64::from(bump);
    *n
}

/// Roblox (or Sober, with pasta for more than one client) is there to launch. Blocking.
pub(crate) fn can_launch(st: &AppState) -> bool {
    let c = st.platform.capabilities();
    c.launch && c.multi_instance
}

/// How long `Local::launch` takes at most: `HANDOVER_WAIT * 3 / 8`, inside the asker's wait.
pub(super) const LAUNCH_WAIT: Duration =
    Duration::from_secs(super::HANDOVER_WAIT.as_secs() * 3 / 8);

/// `Local::launch`: only the ids with a new client here count (the other computer closes
/// those); unknown (still launching, or Windows took the launch and no player started) stays
/// where it runs. Blocking, at most `within` (inside the asker's wait).
pub(crate) fn launch_saved<H: Host>(h: &H, ids: &[u64], within: Duration) -> Option<Vec<u64>> {
    use crate::accounts::SessionState::{Expired, Pending};
    let st = h.st();
    // (user id, account id, tracker id) of the saved accounts asked for; a dead session would
    // only fail here, after the other computer let go
    let accs: Vec<(u64, String, String)> = {
        let g = crate::commands::guard(&st.vault);
        let p = g.as_ref()?.payload();
        let signed_in = |id: &str| p.secrets.get(id).is_some_and(|s| !s.cookie.is_empty());
        p.accounts
            .iter()
            .filter(|a| !matches!(a.session, Expired | Pending) && signed_in(&a.id))
            .filter_map(|a| Some((a.user_id?, a.id.clone(), a.tracker_id.clone())))
            .filter(|a| ids.contains(&a.0))
            .collect()
    };
    if accs.is_empty() || !can_launch(st) {
        return Some(Vec::new());
    }
    let t0 = Instant::now();
    // the server each still plays in over there (it closes there only after this launch);
    // only query valid saved accounts we are actually going to launch
    let valid_ids: Vec<u64> = accs.iter().map(|a| a.0).collect();
    let by_uid: std::collections::HashMap<u64, &str> =
        accs.iter().map(|a| (a.0, a.1.as_str())).collect();
    let each = tokio::runtime::Handle::try_current()
        .map(|rt| rt.block_on(spots(st, &valid_ids)))
        .unwrap_or_default()
        .iter()
        .filter_map(|s| Some(((*by_uid.get(&s.user_id)?).to_owned(), s.bar())))
        .collect();
    let within = within.saturating_sub(t0.elapsed());
    let bar = crate::launch::resolve::Bar {
        home: true,
        ..Default::default()
    };
    let accounts = accs.iter().map(|a| a.1.clone()).collect();
    let trackers: Vec<String> = accs.iter().map(|a| a.2.clone()).collect();
    let t0 = Instant::now();
    // Unreadable process list: no new client could be told apart, so none launches here.
    let Some(before) = st.platform.tracked_clients(&trackers) else {
        return Some(Vec::new());
    };
    let before_pids: std::collections::HashSet<u32> = before.iter().map(|b| b.0).collect();
    // a newer launch of these: an earlier one's late-client watch leaves them alone
    let gens: Vec<u64> = accs.iter().map(|a| launch_gen(&a.1, true)).collect();
    // The owner asked for it on the other computer: a user's launch, so a pause ends.
    match crate::launch::launcher::start_batch_each(h, accounts, bar, false, true, each) {
        Ok(b) => {
            let up: std::collections::HashSet<String> =
                crate::launch::launcher::wait_launched(&b, within * 2 / 3, within / 6)
                    .into_iter()
                    .collect();
            // A started launch is not a player: count only a client that was not there before.
            loop {
                // Unreadable: nothing counted yet (asked again until `within`).
                let now = st.platform.tracked_clients(&trackers).unwrap_or_default();
                let new_trackers: std::collections::HashSet<&str> = now
                    .iter()
                    .filter(|c| !before_pids.contains(&c.0))
                    .map(|c| c.1.as_str())
                    .collect();
                let ok_set: std::collections::HashSet<u64> = accs
                    .iter()
                    .filter(|a| up.contains(&a.1) && new_trackers.contains(a.2.as_str()))
                    .map(|a| a.0)
                    .collect();
                if ok_set.len() >= up.len() || t0.elapsed() >= within {
                    let late: Vec<_> = accs
                        .iter()
                        .zip(&gens)
                        .filter(|(a, _)| up.contains(&a.1) && !ok_set.contains(&a.0))
                        .map(|(a, g)| (a.clone(), *g))
                        .collect();
                    close_late(h.clone(), late, before);
                    return Some(ids.iter().copied().filter(|i| ok_set.contains(i)).collect());
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        Err(e) if e == crate::commands::LOCKED => None,
        Err(e) => {
            log::warn!("remote: could not start the sent accounts: {e}");
            Some(Vec::new())
        }
    }
}

/// How long a client of a sent account that was still launching when the answer went is
/// watched for (a Roblox update can hold a launch this long). Short in tests: no watch
/// thread outlives them.
const LATE: Duration = if cfg!(test) {
    Duration::from_millis(600)
} else {
    Duration::from_secs(120)
};

/// Run on, here the target: accounts past the point a launch can be cancelled, without a
/// client yet when the answer went, were not counted (they stay where they ran). A client of
/// theirs that shows up within `LATE` is closed again: an account never runs in two places.
/// A newer `launch_saved` of an account (a retried send) ends its watch.
/// ponytail: a plain Play of the same account here within `LATE` is closed too; have the
/// launcher bump `launch_gen` if that ever bites.
fn close_late<H: Host>(h: H, late: Vec<((u64, String, String), u64)>, before: Vec<(u32, String)>) {
    if late.is_empty() {
        return;
    }
    let run = move || {
        let st = h.st();
        let (mut left, t0, mut warned) = (late, Instant::now(), Vec::new());
        while t0.elapsed() < LATE {
            left.retain(|(a, g)| launch_gen(&a.1, false) == *g);
            if left.is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
            let trackers: Vec<String> = left.iter().map(|a| a.0 .2.clone()).collect();
            let Some(now) = st.platform.tracked_clients(&trackers) else {
                continue;
            };
            let (shown, wait): (Vec<_>, Vec<_>) = left.into_iter().partition(|(a, _)| {
                now.iter()
                    .any(|c| c.1 == a.2 && !before.iter().any(|b| b.0 == c.0))
            });
            // a close that had to be tried again and shows no client any more: it worked
            left = wait;
            left.retain(|(a, _)| !warned.contains(&a.0));
            for ((uid, id, tracker), g) in shown {
                // another computer runs it: no automated launch brings it back here
                st.automation.hand_over(std::slice::from_ref(&id));
                if let Some(a) = saved(st).into_iter().flatten().find(|a| a.0 == uid) {
                    relaunch(st).quiet(&a.1);
                }
                st.watcher.closing(&id);
                // closed only once the process list shows it gone; else tried again
                let closed = matches!(st.platform.close_tracked(&tracker), Ok(n) if n > 0)
                    && st
                        .platform
                        .tracked_clients(std::slice::from_ref(&tracker))
                        .is_some_and(|c| c.is_empty());
                if closed {
                    log::info!("remote: closed a sent account that started too late");
                } else {
                    if !warned.contains(&uid) {
                        log::warn!("remote: could not close a late sent account; trying again");
                        warned.push(uid);
                    }
                    left.push(((uid, id, tracker), g));
                }
            }
        }
        if left.iter().any(|(a, _)| warned.contains(&a.0)) {
            log::warn!("remote: a late sent account may run here and where it was sent from");
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("remote-late".into())
        .spawn(run)
    {
        log::warn!("remote: late launches not watched: {e}");
    }
}

/// What a send did: the ids launching on the target, and those of them still running where
/// they were (a close failed or could not be asked): two places until closed there.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Sent {
    pub started: Vec<u64>,
    pub still: Vec<u64>,
    /// A computer whose older RMI runs some of the asked accounts: those were not sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub ip: String,
    pub device: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Elsewhere {
    pub user_id: u64,
    pub device: String,
    pub ip: String,
}

/// The server an account plays in right now (Run here and Run on land it there): its place,
/// and the server's JobId when Roblox shows it (else any server of that place).
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Spot {
    pub user_id: u64,
    pub place_id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
}

impl Spot {
    /// The launch bar into this server.
    pub fn bar(&self) -> crate::launch::resolve::Bar {
        use crate::launch::resolve::{Bar, Mode};
        Bar {
            destination: self.place_id.to_string(),
            server: self.job_id.clone().unwrap_or_default(),
            mode: if self.job_id.is_some() {
                Mode::Specific
            } else {
                Mode::Any
            },
            home: false,
        }
    }
}

/// How long one account's presence is waited for.
const SPOT_WAIT: Duration = Duration::from_secs(3);

/// Where these accounts play right now, each read with its own saved cookie (Roblox shows an
/// account its own server). Accounts not in a game, not saved or signed in here, or not
/// answered within `SPOT_WAIT` are left out.
pub(crate) async fn spots(st: &AppState, ids: &[u64]) -> Vec<Spot> {
    use crate::launch::dest::{parse_server, ServerTarget};
    use futures_util::StreamExt;
    let want: std::collections::HashSet<u64> = ids.iter().copied().collect();
    let cookies: Vec<(u64, crate::roblox::Secret)> = {
        let g = crate::commands::guard(&st.vault);
        let Some(v) = g.as_ref() else {
            return Vec::new();
        };
        let p = v.payload();
        p.accounts
            .iter()
            .filter_map(|a| Some((a.user_id?, p.secrets.get(&a.id)?)))
            .filter(|(uid, s)| want.contains(uid) && !s.cookie.is_empty())
            .map(|(uid, s)| (uid, crate::roblox::Secret::new(s.cookie.as_str())))
            .collect()
    };
    let c = &st.roblox;
    let deadline = tokio::time::Instant::now() + SPOT_WAIT;
    let one = |(uid, ck): (u64, crate::roblox::Secret)| async move {
        let got = tokio::time::timeout_at(deadline, presence::get(c, &[uid], Some(&ck))).await;
        let p = got.ok()?.ok()?.into_iter().find(|p| p.user_id == uid)?;
        // 2: in a game
        let place_id = p.place_id.filter(|_| p.user_presence_type == 2)?;
        let job_id = p
            .game_id
            .filter(|j| matches!(parse_server(j), Some(ServerTarget::JobId(ref x)) if x == j));
        Some(Spot {
            user_id: uid,
            place_id,
            job_id,
        })
    };
    let mut out = Vec::new();
    let mut stream = futures_util::stream::iter(cookies)
        .map(one)
        .buffer_unordered(8);
    let _ = tokio::time::timeout_at(deadline, async {
        while let Some(item) = stream.next().await {
            if let Some(spot) = item {
                out.push(spot);
            }
        }
    })
    .await;
    out
}

/// (user id, username, tracker id, account id).
type Saved = (u64, String, String, String);

/// Saved accounts with a user id. `None` while locked.
fn saved(st: &AppState) -> Option<Vec<Saved>> {
    let g = crate::commands::guard(&st.vault);
    let all = g.as_ref()?.payload().accounts.iter();
    let row = |a: &crate::accounts::Account| {
        Some((
            a.user_id?,
            a.username.clone(),
            a.tracker_id.clone(),
            a.id.clone(),
        ))
    };
    Some(all.filter_map(row).collect())
}

/// The ids of `accs` with a live client (one process scan). `None`: the process list could
/// not be read.
fn live(st: &AppState, accs: &[Saved]) -> Option<Vec<u64>> {
    let trackers: Vec<String> = accs.iter().map(|a| a.2.clone()).collect();
    let live = st.platform.tracked_clients(&trackers)?;
    let live_set: std::collections::HashSet<&str> = live.iter().map(|(_, t)| t.as_str()).collect();
    Some(
        accs.iter()
            .filter(|a| live_set.contains(a.2.as_str()))
            .map(|a| a.0)
            .collect(),
    )
}

/// Roblox user ids with a client here. `None` while locked or unknown. Blocking.
pub(crate) fn running_ids(st: &AppState) -> Option<Vec<u64>> {
    let accs = saved(st)?;
    live(st, &accs)
}

/// `Local::release`. Blocking.
pub(crate) fn release(st: &AppState, ids: &[u64]) -> Option<Vec<u64>> {
    let want: std::collections::HashSet<u64> = ids.iter().copied().collect();
    let mut accs: Vec<_> = saved(st)?
        .into_iter()
        .filter(|a| want.contains(&a.0))
        .collect();
    // An RMI launch of it here (queued or running) would start it again after the close:
    // not released, it stays here.
    let busy: std::collections::HashSet<u64> = accs
        .iter()
        .filter(|a| st.automation.own_running(&a.3))
        .map(|a| a.0)
        .collect();
    accs.retain(|a| !busy.contains(&a.0));
    st.automation
        .hand_over(&accs.iter().map(|a| a.3.clone()).collect::<Vec<_>>());
    {
        let mut r = st
            .automation
            .relaunch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (_, user, _, _) in &accs {
            // Before the close: auto-relaunch must not read this exit as a crash and bring the
            // client back here (the other computer runs it now).
            r.quiet(user);
        }
    }
    // Only close accounts currently running here (falling back to all if snapshot is unreadable),
    // with bounded concurrency so we never spawn 256 simultaneous process-snapshot threads.
    let to_close: Vec<&Saved> = match live(st, &accs) {
        Some(running) => {
            let run_set: std::collections::HashSet<u64> = running.into_iter().collect();
            accs.iter().filter(|a| run_set.contains(&a.0)).collect()
        }
        None => accs.iter().collect(),
    };
    for chunk in to_close.chunks(8) {
        std::thread::scope(|s| {
            for (_, user, tracker, id) in chunk {
                s.spawn(move || {
                    st.watcher.closing(id);
                    if let Err(e) = st.platform.close_tracked(tracker) {
                        if crate::commands::guard(&st.vault).is_some() {
                            log::warn!("remote: could not close {user}: {e}");
                        } else {
                            log::warn!("remote: could not close a client: {e}");
                        }
                    }
                });
            }
        });
    }
    // Unreadable process list: every one counts as a survivor, never as handed over.
    let still: std::collections::HashSet<u64> = live(st, &accs)
        .unwrap_or_else(|| accs.iter().map(|a| a.0).collect())
        .into_iter()
        .collect();
    let unlocked = crate::commands::guard(&st.vault).is_some();
    let handed: Vec<&Saved> = accs.iter().filter(|a| !still.contains(&a.0)).collect();
    if unlocked {
        for (_, user, _, _) in &handed {
            log::info!("remote: handed {user} over");
        }
    } else if !handed.is_empty() {
        log::info!("remote: handed {} account(s) over", handed.len());
    }
    // Survivors still run here: watched by auto-relaunch again, like a failed helper close.
    {
        let mut r = st
            .automation
            .relaunch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (_, user, _, id) in accs.iter().filter(|a| still.contains(&a.0)) {
            r.unquiet(user);
            st.automation.take_back(std::slice::from_ref(id));
        }
    }
    let kept = |i: &&u64| !still.contains(i) && !busy.contains(i);
    Some(ids.iter().filter(kept).copied().collect())
}

/// Every account a paired computer runs. Empty while locked.
#[tauri::command(async)] // waits for a vault save: never on the main thread
pub fn remote_elsewhere(state: tauri::State<'_, AppState>) -> Vec<Elsewhere> {
    if crate::commands::guard(&state.vault).is_none() {
        return Vec::new();
    }
    state.remote.elsewhere()
}

/// What Run here freed: the ids now free to launch here, and where those played over there.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RunHere {
    pub released: Vec<u64>,
    pub spots: Vec<Spot>,
}

/// The paired computers running `user_ids` close them; the ids now free to launch here, with
/// the server each was in (read before the close). Up to `HANDOVER_WAIT` plus `SPOT_WAIT`.
#[tauri::command]
pub async fn remote_run_here(app: tauri::AppHandle, user_ids: Vec<u64>) -> Result<RunHere, String> {
    let st = app.state::<AppState>();
    let gen = unlocked(&st)?;
    let mut spots = spots(&st, &user_ids).await;
    let a = &app;
    let ask = |ip, name, ids| async move {
        gen.check(&a.state::<AppState>().lock_gen)?;
        super::viewer::hand_over(a, ip, name, ids).await
    };
    let out = st.remote.clone().run_here(&user_ids, ask).await;
    // Locked meanwhile: the UI must not launch into a locked vault (and says so).
    gen.check(&st.lock_gen)?;
    let released = out?;
    spots.retain(|s| released.contains(&s.user_id));
    Ok(RunHere { released, spots })
}

/// A hand-over starts only while unlocked; a lock meanwhile wins (no further ask goes out).
fn unlocked(st: &AppState) -> Result<crate::commands::Gen, String> {
    let gen = crate::commands::Gen::now(&st.lock_gen);
    if crate::commands::guard(&st.vault).is_none() {
        return Err(crate::commands::LOCKED.into());
    }
    Ok(gen)
}

/// Paired computers that can take accounts right now (a report or answer within PEER_TTL
/// that said so). Empty while locked.
#[tauri::command(async)] // waits for a vault save: never on the main thread
pub fn remote_targets(state: tauri::State<'_, AppState>) -> Vec<Target> {
    if crate::commands::guard(&state.vault).is_none() {
        return Vec::new();
    }
    state.remote.targets()
}

/// Sends the accounts to the paired computer at `ip`: it launches them, then they are closed
/// wherever else they run (here included). Returns the user ids now launching there.
#[tauri::command]
pub async fn remote_send(
    app: tauri::AppHandle,
    user_ids: Vec<u64>,
    ip: String,
) -> Result<Sent, String> {
    let st = app.state::<AppState>();
    let gen = unlocked(&st)?;
    let a = &app;
    let lock_gen = &st.lock_gen;
    let ask = |ip, name, ids| async move {
        gen.check(lock_gen)?;
        super::viewer::launch_on(a, ip, name, ids).await
    };
    let pull = |ip, name, ids| async move {
        gen.check(lock_gen)?;
        super::viewer::hand_over(a, ip, name, ids).await
    };
    let out = st.remote.clone().send(&user_ids, &ip, ask, pull).await;
    gen.check(&st.lock_gen)?;
    out
}
