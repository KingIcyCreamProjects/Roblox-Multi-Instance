//! Account sync between paired computers (docs/remote-access.md, "Account sync").
//!
//! - Off by default (`/remote/syncAccounts`). Only this computer's Settings page writes it, and
//!   both computers must have it on: each one sends and takes accounts only while its own
//!   switch is on.
//! - Rides the remote-access pairing: a computer holding a token posts to the other's
//!   `/v1/remote/accounts` every `PUSH_EVERY` (Tailscale address only, the token works only
//!   from the IP it paired from). They compare digests and swap their lists only when those
//!   differ.
//! - Last edit wins per account (`Account::updated_at`), the newest cookie wins (`cookie_at`),
//!   a removal newer than the last edit wins (`VaultPayload::sync_removed`).
//! - Never sent: passwords, accounts a friend added through the friend remote, the friend
//!   permission (it opens an account to the internet-facing friend page of that computer),
//!   window spots, launch history. Those stay on their computer.
//! - Everything received is checked like a local edit (`apply_patch`), cookies like a pasted
//!   one (`normalize_cookie`), names like device names, with caps on counts and sizes.

use super::cmds::emit_changed;
use super::{
    apply_patch, clean_group, normalize_cookie, remove, set_groups, set_session, Account,
    AccountSecrets, LaunchTarget, SessionState, GROUPS_MAX,
};
use crate::commands::{guard, verr, Gen};
use crate::vault::model::VaultPayload;
use crate::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::PoisonError;
use tauri::Manager;
use zeroize::Zeroizing;

/// Most accounts one side sends or takes in one swap.
pub const MAX_ACCOUNTS: usize = 500;
/// Most removals remembered (the newest are kept).
pub const MAX_REMOVED: usize = 1000;
/// Most bytes of one swap, either way.
pub const MAX_BYTES: usize = 8 << 20;
/// A received launch target's job id and private link, in bytes.
const JOB_MAX: usize = 100;
const LINK_MAX: usize = 2048;
/// A received `order` is clamped to this (`next_order` adds to it).
const ORDER_MAX: i64 = 1_000_000;
/// A received time further ahead of this computer's clock is ignored (a computer whose clock
/// runs ahead would otherwise win every edit and removal until real time caught up).
const AHEAD_MAX: i64 = 10 * 60 * 1000;
/// Window spots stay on their computer, also when an old import kept them as extra fields.
const WINDOW_KEYS: &str = "Window_";

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// One warning per run for a cause that lasts (it would repeat every round).
fn warn_once(flag: &std::sync::atomic::AtomicBool, msg: &str) {
    if !flag.swap(true, std::sync::atomic::Ordering::Relaxed) {
        log::warn!("account sync: {msg}");
    }
}

/// `/remote/syncAccounts` is on here.
pub fn on(st: &AppState) -> bool {
    st.settings
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .pointer("/remote/syncAccounts")
        == Some(&Value::Bool(true))
}

/// One account as it crosses the network. No `Debug`: it holds the cookie.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct WireAccount {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
    pub alias: Option<String>,
    pub note: Option<String>,
    pub group: String,
    pub color: Option<u8>,
    pub pinned: bool,
    pub order: i64,
    pub launch_target: Option<LaunchTarget>,
    pub fps_cap: Option<u32>,
    pub graphics: Option<u8>,
    pub extra: BTreeMap<String, String>,
    pub updated_at: Option<i64>,
    pub cookie: Zeroizing<String>,
    pub cookie_at: Option<i64>,
    pub session: SessionState,
}

/// One computer's synced accounts, removals and groups.
#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Wire {
    pub accounts: Vec<WireAccount>,
    pub removed: BTreeMap<u64, i64>,
    pub groups: Vec<String>,
    pub group_targets: BTreeMap<String, LaunchTarget>,
    pub groups_at: Option<i64>,
}

impl Wire {
    /// Counts within the caps (bytes are capped where it is read).
    pub fn fits(&self) -> bool {
        self.accounts.len() <= MAX_ACCOUNTS
            && self.removed.len() <= MAX_REMOVED
            && self.groups.len() <= GROUPS_MAX
            && self.group_targets.len() <= GROUPS_MAX
    }
}

/// What a merge changed here.
#[derive(Default, Debug, PartialEq)]
pub struct Changes {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    /// Only the remembered removals changed (still saved: a restart must not forget them).
    pub removals: bool,
}

impl Changes {
    pub fn any(&self) -> bool {
        self.added + self.changed + self.removed > 0 || self.removals
    }
}

/// The accounts this computer syncs: signed in (a Roblox user id and a cookie) and not added by
/// a friend; one per user id, by user id, at most `MAX_ACCOUNTS`.
fn sendable(p: &VaultPayload) -> Vec<&Account> {
    let mut v: Vec<&Account> = p
        .accounts
        .iter()
        .filter(|a| a.user_id.is_some() && !a.friend_added)
        .filter(|a| p.secrets.get(&a.id).is_some_and(|s| !s.cookie.is_empty()))
        .collect();
    v.sort_by_key(|a| a.user_id);
    v.dedup_by_key(|a| a.user_id);
    if v.len() > MAX_ACCOUNTS {
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        warn_once(
            &WARNED,
            &format!(
                "{} accounts past the first {MAX_ACCOUNTS} are not synced",
                v.len() - MAX_ACCOUNTS
            ),
        );
        v.truncate(MAX_ACCOUNTS);
    }
    v
}

/// The extra fields that cross: all but window spots.
fn portable(extra: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    extra
        .iter()
        .filter(|(k, _)| !k.starts_with(WINDOW_KEYS))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// What both sides compare every round: user ids with their edit and cookie times and session
/// checks, removals, the groups time. Equal digests: nothing to swap. No names and no secrets
/// go in.
pub fn digest(p: &VaultPayload) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let mut s = String::new();
    for a in sendable(p) {
        let (u, e, c) = (a.user_id.unwrap_or(0), a.updated_at, a.cookie_at);
        let r = rank(a.session);
        let _ = write!(s, "{u}:{}:{}:{r};", e.unwrap_or(-1), c.unwrap_or(-1));
    }
    s.push('|');
    for (u, t) in &p.sync_removed {
        let _ = write!(s, "{u}:{t};");
    }
    let _ = write!(s, "|{}", p.sync_groups_at.unwrap_or(-1));
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What this computer sends.
pub fn export(p: &VaultPayload) -> Wire {
    let accounts = sendable(p)
        .into_iter()
        .map(|a| WireAccount {
            user_id: a.user_id.unwrap_or(0),
            username: a.username.clone(),
            display_name: a.display_name.clone(),
            alias: a.alias.clone(),
            note: a.note.clone(),
            group: a.group.clone(),
            color: a.color,
            pinned: a.pinned,
            order: a.order,
            launch_target: a.launch_target.clone(),
            fps_cap: a.fps_cap,
            graphics: a.graphics,
            extra: portable(&a.extra),
            updated_at: a.updated_at,
            cookie: p
                .secrets
                .get(&a.id)
                .map(|s| s.cookie.clone())
                .unwrap_or_default(),
            cookie_at: a.cookie_at,
            session: a.session,
        })
        .collect();
    Wire {
        accounts,
        removed: p.sync_removed.clone(),
        groups: p.groups.clone(),
        group_targets: p.group_targets.clone(),
        groups_at: p.sync_groups_at,
    }
}

/// The fields that sync are equal.
fn same_fields(a: &Account, b: &Account) -> bool {
    a.user_id == b.user_id
        && a.username == b.username
        && a.display_name == b.display_name
        && a.alias == b.alias
        && a.note == b.note
        && a.group == b.group
        && a.color == b.color
        && a.pinned == b.pinned
        && a.order == b.order
        && a.launch_target == b.launch_target
        && a.fps_cap == b.fps_cap
        && a.graphics == b.graphics
        && a.extra == b.extra
}

fn cookie<'a>(p: &'a VaultPayload, id: &str) -> &'a str {
    p.secrets.get(id).map_or("", |s| s.cookie.as_str())
}

/// `now`, or just past `prev` when that is later (a time taken from a computer whose clock is a
/// little ahead): a local change always counts as the newest.
fn later(prev: Option<i64>, now: i64) -> Option<i64> {
    Some(prev.map_or(now, |p| now.max(p.saturating_add(1))))
}

/// Before a local change is saved (`cmds::mutate`, Restore, imports): an account whose synced
/// fields changed gets a new `updated_at`, a changed cookie a new `cookie_at`, a new or
/// restored account both (past its removal, if one is remembered); group order or targets
/// changed: a new `sync_groups_at`. With `removals` (sync is on here), a removed account is
/// remembered so the removal spreads.
/// Changes that came from a paired computer are saved by `merge_into` and never stamped here.
pub fn stamp(before: &VaultPayload, after: &mut VaultPayload, now: i64, removals: bool) {
    let old: HashMap<&str, &Account> = before.accounts.iter().map(|a| (a.id.as_str(), a)).collect();
    // (index, fields changed, cookie changed)
    let mut marks = Vec::new();
    for (i, a) in after.accounts.iter().enumerate() {
        if a.user_id.is_none() || a.friend_added {
            continue;
        }
        let c = cookie(after, &a.id);
        match old.get(a.id.as_str()) {
            None => marks.push((i, true, !c.is_empty())),
            Some(b) => {
                let (f, k) = (!same_fields(a, b), c != cookie(before, &a.id));
                if f || k {
                    marks.push((i, f, k));
                }
            }
        }
    }
    for (i, f, k) in marks {
        let a = &mut after.accounts[i];
        // a removal from a computer whose clock is ahead would else undo the add
        let gone = a.user_id.and_then(|u| before.sync_removed.get(&u)).copied();
        if f {
            a.updated_at = later(a.updated_at.max(gone), now);
        }
        if k {
            a.cookie_at = later(a.cookie_at.max(gone), now);
        }
    }
    // a restored backup does not know the removals made since: they still hold
    for (&u, &t) in &before.sync_removed {
        let e = after.sync_removed.entry(u).or_insert(t);
        *e = t.max(*e);
    }
    if removals {
        let live: HashSet<u64> = after.accounts.iter().filter_map(|a| a.user_id).collect();
        for b in before.accounts.iter().filter(|b| !b.friend_added) {
            if let Some(u) = b.user_id.filter(|u| !live.contains(u)) {
                let prev = after
                    .sync_removed
                    .get(&u)
                    .copied()
                    .max(touched(b.updated_at, b.cookie_at));
                if let Some(t) = later(prev, now) {
                    after.sync_removed.insert(u, t);
                }
            }
        }
    }
    if before.groups != after.groups || before.group_targets != after.group_targets {
        after.sync_groups_at = later(after.sync_groups_at, now);
    }
    prune_removed(after);
}

/// Drops the removals of accounts that are here (an account edited after its removal, or
/// signed in again) and keeps the newest `MAX_REMOVED`.
fn prune_removed(p: &mut VaultPayload) {
    let live: HashSet<u64> = p
        .accounts
        .iter()
        .filter(|a| !a.friend_added)
        .filter_map(|a| a.user_id)
        .collect();
    p.sync_removed.retain(|u, _| !live.contains(u));
    if p.sync_removed.len() > MAX_REMOVED {
        let mut v: Vec<(u64, i64)> = p.sync_removed.iter().map(|(u, t)| (*u, *t)).collect();
        v.sort_by_key(|&(u, t)| (std::cmp::Reverse(t), u));
        v.truncate(MAX_REMOVED);
        p.sync_removed = v.into_iter().collect();
    }
}

/// The account's last edit or sign-in, whichever is later: a removal older than that loses.
fn touched(edited: Option<i64>, signed_in: Option<i64>) -> Option<i64> {
    edited.max(signed_in)
}

/// A removal no older than the account's last edit or sign-in removes it here. The count
/// removed.
fn settle(p: &mut VaultPayload) -> usize {
    let gone: Vec<String> = p
        .accounts
        .iter()
        .filter(|a| !a.friend_added)
        .filter(|a| {
            a.user_id
                .and_then(|u| p.sync_removed.get(&u))
                .is_some_and(|&t| touched(a.updated_at, a.cookie_at).is_none_or(|e| e <= t))
        })
        .map(|a| a.id.clone())
        .collect();
    // dropped at once: their secrets zeroize
    let n = remove(p, &gone).len();
    prune_removed(p);
    n
}

/// What the session checks say of a cookie: working, not checked yet, signed out.
fn rank(s: SessionState) -> u8 {
    match s {
        SessionState::Ok => 2,
        SessionState::Unknown => 1,
        SessionState::Expired | SessionState::Pending => 0,
    }
}

/// `r`'s cookie replaces `a`'s (a different one): a signed-out cookie never replaces one that
/// may still work, whatever its age; else the newer one; as old, the better session check.
fn newer_cookie(r: &WireAccount, a: &Account) -> bool {
    let key = |s: SessionState, at: Option<i64>| (rank(s) > 0, at, rank(s));
    key(r.session, r.cookie_at) > key(a.session, a.cookie_at)
}

/// The session check two computers agree on for the same cookie: one that saw it signed out
/// wins (a cookie never works again), else one that saw it work.
fn same_cookie_session(mine: SessionState, theirs: SessionState) -> SessionState {
    use SessionState::{Expired, Ok, Unknown};
    match (mine, theirs) {
        (Expired, _) | (_, Expired) => Expired,
        (Ok, _) | (_, Ok) => Ok,
        _ => Unknown,
    }
}

/// `Pending` is only ever the state of a never signed-in account; one with a cookie is unknown.
fn arrived(s: SessionState) -> SessionState {
    if s == SessionState::Pending {
        SessionState::Unknown
    } else {
        s
    }
}

/// A received launch target: within the byte caps, a job id of letters, digits and dashes
/// (Roblox's are UUIDs), a private link that is an https URL.
fn checked_target(t: &LaunchTarget) -> Option<LaunchTarget> {
    let job_ok =
        |j: &String| j.len() <= JOB_MAX && j.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let link_ok =
        |l: &String| l.len() <= LINK_MAX && url::Url::parse(l).is_ok_and(|u| u.scheme() == "https");
    let ok = t.job_id.as_ref().is_none_or(job_ok) && t.private_link.as_ref().is_none_or(link_ok);
    ok.then(|| t.clone())
}

/// Copies `r`'s synced fields onto `a`, each checked like a local edit; a field this computer
/// refuses keeps its value here (logged without names).
fn take_fields(a: &mut Account, r: &WireAccount) {
    let name = crate::remote::clean_name(&r.username);
    if !name.is_empty() {
        a.username = name;
    }
    let shown = crate::remote::clean_name(&r.display_name);
    if !shown.is_empty() {
        a.display_name = shown;
    }
    // window spots kept here, the rest as sent
    let mut extra: BTreeMap<String, String> = a
        .extra
        .iter()
        .filter(|(k, _)| k.starts_with(WINDOW_KEYS))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    extra.extend(portable(&r.extra));
    let mut fields = vec![
        ("alias", json!(r.alias)),
        ("note", json!(r.note)),
        ("group", json!(r.group)),
        ("color", json!(r.color)),
        ("pinned", json!(r.pinned)),
        ("fpsCap", json!(r.fps_cap)),
        ("graphics", json!(r.graphics)),
        ("extra", json!(extra)),
    ];
    // a target this computer refuses is not a "clear": it keeps its own
    let target = match &r.launch_target {
        None => Some(Value::Null),
        Some(t) => checked_target(t).map(|t| json!(t)),
    };
    let mut refused = usize::from(target.is_none());
    if let Some(t) = target {
        fields.push(("launchTarget", t));
    }
    // Fast path: one JSON round-trip when every field is valid; per-field fallback otherwise.
    let batch: serde_json::Map<String, Value> = fields
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect();
    if apply_patch(a, &Value::Object(batch)).is_err() {
        refused += fields
            .into_iter()
            .filter(|(k, v)| apply_patch(a, &json!({ *k: v })).is_err())
            .count();
    }
    if refused > 0 {
        log::warn!("account sync: kept {refused} field(s) this computer refuses");
    }
    a.order = r.order.clamp(0, ORDER_MAX);
}

/// Merges a paired computer's `w` into `p`, now. Deterministic, so two computers that merged
/// each other's lists hold the same synced accounts (and digests) afterwards.
pub fn merge(p: &mut VaultPayload, w: &Wire) -> Changes {
    merge_at(p, w, now_ms())
}

/// `merge` with this computer's clock at `now`: times more than `AHEAD_MAX` past it are
/// ignored (that account, removal or group order waits until the clocks agree).
fn merge_at(p: &mut VaultPayload, w: &Wire, now: i64) -> Changes {
    let mut ch = Changes::default();
    if !w.fits() {
        return ch;
    }
    let ahead = |t: Option<i64>| t.is_some_and(|t| t > now.saturating_add(AHEAD_MAX));
    let mut skipped = 0;
    let removals_before = p.sync_removed.clone();
    for (&u, &t) in &w.removed {
        if ahead(Some(t)) {
            skipped += 1;
            continue;
        }
        let e = p.sync_removed.entry(u).or_insert(t);
        *e = (*e).max(t);
    }
    let mut seen = HashSet::new();
    for r in &w.accounts {
        if r.user_id == 0 || !seen.insert(r.user_id) {
            continue;
        }
        if ahead(r.updated_at) || ahead(r.cookie_at) {
            skipped += 1;
            continue;
        }
        let Some(c) = normalize_cookie(&r.cookie).map(Zeroizing::new) else {
            continue;
        };
        match p.accounts.iter().position(|a| a.user_id == Some(r.user_id)) {
            // a friend's account here (friend remote) is never touched
            Some(i) if p.accounts[i].friend_added => {}
            Some(i) => {
                let mut changed = false;
                if r.updated_at > p.accounts[i].updated_at {
                    let a = &mut p.accounts[i];
                    take_fields(a, r);
                    a.updated_at = r.updated_at;
                    changed = true;
                }
                let id = p.accounts[i].id.clone();
                let mine = cookie(p, &id);
                if mine != c.as_str() && (mine.is_empty() || newer_cookie(r, &p.accounts[i])) {
                    p.secrets.entry(id.clone()).or_default().cookie = c;
                    p.accounts[i].cookie_at = r.cookie_at;
                    set_session(p, &id, arrived(r.session), None);
                    changed = true;
                } else if mine == c.as_str() {
                    // the same cookie saved on both: the later time and the session check both
                    // agree on, so the digests agree
                    if r.cookie_at > p.accounts[i].cookie_at {
                        p.accounts[i].cookie_at = r.cookie_at;
                        changed = true;
                    }
                    let had = p.accounts[i].session;
                    let s = same_cookie_session(had, arrived(r.session));
                    if s != had {
                        set_session(p, &id, s, None);
                        changed = true;
                    }
                }
                ch.changed += usize::from(changed);
            }
            None => {
                // still removed here unless edited or signed in over there since
                let removed = p.sync_removed.get(&r.user_id);
                let at = touched(r.updated_at, r.cookie_at);
                if removed.is_some_and(|&t| at.is_none_or(|e| e <= t)) {
                    continue;
                }
                let mut a: Account = serde_json::from_value(json!({})).expect("defaults");
                a.user_id = Some(r.user_id);
                take_fields(&mut a, r);
                if a.username.is_empty() {
                    continue;
                }
                a.updated_at = r.updated_at;
                a.cookie_at = r.cookie_at;
                a.session = arrived(r.session);
                let s = AccountSecrets {
                    cookie: c,
                    ..Default::default()
                };
                p.secrets.insert(a.id.clone(), s);
                p.accounts.push(a);
                ch.added += 1;
            }
        }
    }
    ch.removed = settle(p);
    if ahead(w.groups_at) {
        skipped += 1;
    } else if w.groups_at > p.sync_groups_at && set_groups(p, &w.groups).is_ok() {
        p.group_targets = w
            .group_targets
            .iter()
            .filter_map(|(g, t)| Some((clean_group(g).ok()?, checked_target(t)?)))
            .collect();
        p.sync_groups_at = w.groups_at;
        ch.changed += 1;
    }
    ch.removals = p.sync_removed != removals_before;
    if skipped > 0 {
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        warn_once(
            &WARNED,
            &format!(
                "{skipped} change(s) dated over 10 minutes ahead of this computer's clock were \
                 ignored; check the clock on both computers"
            ),
        );
    }
    ch
}

/// This computer's digest. `None` while locked or sync is off here.
pub fn local_digest(st: &AppState) -> Option<String> {
    if !on(st) {
        return None;
    }
    guard(&st.vault).as_ref().map(|v| digest(v.payload()))
}

/// What this computer sends. `None` while locked or sync is off here.
pub fn local_export(st: &AppState) -> Option<Wire> {
    if !on(st) {
        return None;
    }
    guard(&st.vault).as_ref().map(|v| export(v.payload()))
}

/// Merges `w` from the paired computer `from` and saves it: this computer's set afterwards
/// and its digest. `None` while locked, when the vault was locked since `start` (the swap
/// began before that: the next round redoes it), when sync is off here, or when the save
/// failed (the vault stays as it was and the next round tries again). A merge that removes
/// accounts always backs up the vault first, so Restore can bring them back.
pub(crate) fn merge_into(
    app: &tauri::AppHandle,
    w: &Wire,
    from: &str,
    start: Gen,
) -> Option<(Wire, String)> {
    let st = app.state::<AppState>();
    if !on(&st) {
        return None;
    }
    let (ch, out) = {
        // merge and save under one vault lock: a lock meanwhile cannot slip in between
        let mut g = guard(&st.vault);
        if !start.current(&st.lock_gen) {
            return None;
        }
        let v = g.as_mut()?;
        let mut before = v.payload().clone();
        let ch = merge(v.payload_mut(), w);
        if ch.any() {
            let saved = if ch.removed > 0 {
                v.save_backed()
            } else {
                v.save()
            };
            if let Err(e) = saved {
                log::warn!("account sync with {from}: not saved ({})", verr(e));
                *v.payload_mut() = before;
                return None;
            }
        }
        before.wipe();
        (ch, (export(v.payload()), digest(v.payload())))
    };
    if ch.any() {
        log::info!(
            "account sync with {from}: {} added, {} changed, {} removed",
            ch.added,
            ch.changed,
            ch.removed
        );
        emit_changed(app);
    }
    if ch.added > 0 {
        super::sync::kick_headshots(app);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A valid-looking `.ROBLOSECURITY` value for `tag`.
    fn ck(tag: &str) -> String {
        super::super::tests::cookie(tag)
    }

    fn acct(p: &mut VaultPayload, uid: u64, name: &str, c: &str) -> String {
        let mut a: Account = serde_json::from_value(json!({})).unwrap();
        a.user_id = Some(uid);
        a.username = name.into();
        a.display_name = name.into();
        a.session = SessionState::Ok;
        let id = a.id.clone();
        p.secrets.insert(
            id.clone(),
            AccountSecrets {
                cookie: Zeroizing::new(c.into()),
                password: Some(Zeroizing::new("pw".into())),
                ..Default::default()
            },
        );
        p.accounts.push(a);
        id
    }

    /// A local change the way `cmds::mutate` saves it.
    fn edit(p: &mut VaultPayload, now: i64, f: impl FnOnce(&mut VaultPayload)) {
        let before = p.clone();
        f(p);
        stamp(&before, p, now, true);
    }

    /// One full swap: `b` sends to `a`, `a` merges and answers, `b` merges the answer.
    fn swap(a: &mut VaultPayload, b: &mut VaultPayload) {
        merge(a, &export(b));
        merge(b, &export(a));
    }

    fn by(p: &VaultPayload, uid: u64) -> &Account {
        p.accounts.iter().find(|a| a.user_id == Some(uid)).unwrap()
    }

    #[test]
    fn first_swap_unions_and_converges_without_passwords() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        acct(&mut a, 1, "one", &ck("a1"));
        acct(&mut b, 2, "two", &ck("b2"));
        assert_ne!(digest(&a), digest(&b));
        swap(&mut a, &mut b);
        assert_eq!(digest(&a), digest(&b));
        assert_eq!((a.accounts.len(), b.accounts.len()), (2, 2));
        let got = by(&a, 2);
        assert_eq!(got.username, "two");
        let s = &a.secrets[&got.id];
        assert_eq!(s.cookie.as_str(), ck("b2"));
        assert!(s.password.is_none(), "passwords never cross");
        // nothing left to do: a second swap changes nothing
        assert!(!merge(&mut a, &export(&b)).any());
        assert!(!merge(&mut b, &export(&a)).any());
    }

    #[test]
    fn the_last_edit_wins_and_spreads() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        acct(&mut a, 1, "one", &ck("a1"));
        swap(&mut a, &mut b);
        edit(&mut a, 100, |p| p.accounts[0].alias = Some("Main".into()));
        edit(&mut b, 200, |p| p.accounts[0].note = Some("farm".into()));
        swap(&mut a, &mut b);
        for p in [&a, &b] {
            assert_eq!(by(p, 1).note.as_deref(), Some("farm"));
            assert_eq!(
                by(p, 1).alias,
                None,
                "b's later edit carries all its fields"
            );
            assert_eq!(by(p, 1).updated_at, Some(200));
        }
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn a_removal_spreads_and_a_later_re_add_wins() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        let id = acct(&mut a, 1, "one", &ck("a1"));
        acct(&mut a, 2, "two", &ck("a2"));
        swap(&mut a, &mut b);
        edit(&mut a, 100, |p| {
            remove(p, std::slice::from_ref(&id));
        });
        assert_eq!(a.sync_removed.get(&1), Some(&100));
        swap(&mut a, &mut b);
        assert!(b.accounts.iter().all(|x| x.user_id != Some(1)));
        assert!(!b.secrets.values().any(|s| s.cookie.as_str() == ck("a1")));
        // it does not come back from b
        swap(&mut a, &mut b);
        assert_eq!((a.accounts.len(), b.accounts.len()), (1, 1));
        // signed in again on b later: back on both, the removal forgotten
        edit(&mut b, 300, |p| {
            acct(p, 1, "one", &ck("b1"));
        });
        swap(&mut a, &mut b);
        assert_eq!((a.accounts.len(), b.accounts.len()), (2, 2));
        assert!(a.sync_removed.is_empty() && b.sync_removed.is_empty());
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn removals_are_remembered_only_while_sync_is_on() {
        let mut a = VaultPayload::default();
        let id = acct(&mut a, 1, "one", &ck("a1"));
        let before = a.clone();
        remove(&mut a, &[id]);
        stamp(&before, &mut a, 5, false);
        assert!(a.sync_removed.is_empty());
    }

    #[test]
    fn the_newest_cookie_wins_and_a_working_one_breaks_a_tie() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        let ia = acct(&mut a, 1, "one", &ck("a1"));
        let ib = acct(&mut b, 1, "one", &ck("b1"));
        // same age (never stamped), b's expired: a's working one wins on both
        b.accounts[0].session = SessionState::Expired;
        swap(&mut a, &mut b);
        assert_eq!(b.secrets[&ib].cookie.as_str(), ck("a1"));
        assert_eq!(b.accounts[0].session, SessionState::Ok);
        // signed in again on b: the newer cookie wins on a
        edit(&mut b, 50, |p| {
            p.secrets.get_mut(&ib).unwrap().cookie = Zeroizing::new(ck("b2"));
        });
        swap(&mut a, &mut b);
        assert_eq!(a.secrets[&ia].cookie.as_str(), ck("b2"));
        assert_eq!(a.accounts[0].cookie_at, Some(50));
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn the_same_cookie_saved_twice_settles_on_the_later_time() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        acct(&mut a, 1, "one", &ck("x"));
        acct(&mut b, 1, "one", &ck("x"));
        a.accounts[0].cookie_at = Some(10);
        b.accounts[0].cookie_at = Some(20);
        swap(&mut a, &mut b);
        assert_eq!(a.accounts[0].cookie_at, Some(20));
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn friend_added_accounts_and_the_friend_permission_stay_here() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        acct(&mut a, 1, "friend", &ck("f"));
        a.accounts[0].friend_added = true;
        acct(&mut a, 2, "mine", &ck("m"));
        a.accounts[1].friend_allowed = true;
        a.accounts[1].updated_at = Some(9);
        swap(&mut a, &mut b);
        assert_eq!(b.accounts.len(), 1);
        assert!(!by(&b, 2).friend_allowed);
        // b's copy of the friend's account never overwrites a's
        acct(&mut b, 1, "other", &ck("o"));
        b.accounts[1].updated_at = Some(99);
        merge(&mut a, &export(&b));
        assert_eq!(by(&a, 1).username, "friend");
        assert_eq!(a.secrets[&by(&a, 1).id].cookie.as_str(), ck("f"));
    }

    #[test]
    fn bad_input_is_refused_or_kept_out() {
        let mut a = VaultPayload::default();
        let ok = |uid, c: &str| WireAccount {
            user_id: uid,
            username: "name\u{202e}x".into(),
            display_name: "d".into(),
            cookie: Zeroizing::new(c.into()),
            updated_at: Some(1),
            order: i64::MAX,
            color: Some(42),
            note: Some("n".into()),
            launch_target: Some(LaunchTarget {
                job_id: Some("j".repeat(JOB_MAX + 1)),
                ..Default::default()
            }),
            ..Default::default()
        };
        let w = Wire {
            accounts: vec![ok(0, &ck("z")), ok(5, "not\na cookie"), ok(6, &ck("six"))],
            ..Default::default()
        };
        let ch = merge(&mut a, &w);
        assert_eq!(ch.added, 1, "no user id or a bad cookie: dropped");
        let got = by(&a, 6);
        assert_eq!(got.username, "namex", "bidi override stripped");
        assert_eq!(got.order, ORDER_MAX);
        assert_eq!(got.color, None, "a color out of range is refused");
        assert_eq!(
            got.note.as_deref(),
            Some("n"),
            "the other fields still apply"
        );
        assert_eq!(got.launch_target, None, "an oversized target is dropped");
        let too_many = Wire {
            accounts: (1..=MAX_ACCOUNTS as u64 + 1)
                .map(|u| ok(u, &ck("c")))
                .collect(),
            ..Default::default()
        };
        assert!(!too_many.fits());
        assert!(!merge(&mut VaultPayload::default(), &too_many).any());
    }

    #[test]
    fn group_order_and_targets_follow_the_latest() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        acct(&mut a, 1, "one", &ck("a1"));
        swap(&mut a, &mut b);
        edit(&mut a, 70, |p| {
            p.accounts[0].group = "Farm".into();
            set_groups(p, &["Farm".into(), "Unsorted".into()]).unwrap();
            p.group_targets.insert(
                "Farm".into(),
                LaunchTarget {
                    place_id: Some(42),
                    ..Default::default()
                },
            );
        });
        assert_eq!(a.sync_groups_at, Some(70));
        swap(&mut a, &mut b);
        assert_eq!(b.groups, ["Farm", "Unsorted"]);
        assert_eq!(b.group_targets["Farm"].place_id, Some(42));
        assert_eq!(by(&b, 1).group, "Farm");
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn undo_of_a_removal_brings_it_back_everywhere() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        let id = acct(&mut a, 1, "one", &ck("a1"));
        swap(&mut a, &mut b);
        let mut held = Vec::new();
        edit(&mut a, 100, |p| held = remove(p, std::slice::from_ref(&id)));
        swap(&mut a, &mut b);
        assert!(b.accounts.is_empty());
        edit(&mut a, 110, |p| super::super::restore(p, held));
        swap(&mut a, &mut b);
        assert_eq!((a.accounts.len(), b.accounts.len()), (1, 1));
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn removals_are_capped_to_the_newest() {
        let mut p = VaultPayload::default();
        for u in 0..(MAX_REMOVED as u64 + 10) {
            p.sync_removed.insert(u + 1, u as i64);
        }
        prune_removed(&mut p);
        assert_eq!(p.sync_removed.len(), MAX_REMOVED);
        assert!(!p.sync_removed.contains_key(&1), "the oldest went first");
    }

    #[test]
    fn digest_ignores_names_and_secrets() {
        let mut a = VaultPayload::default();
        acct(&mut a, 1, "one", &ck("a1"));
        let d = digest(&a);
        a.accounts[0].username = "renamed".into();
        a.secrets.values_mut().next().unwrap().cookie = Zeroizing::new(ck("zz"));
        assert_eq!(digest(&a), d);
        a.accounts[0].updated_at = Some(1);
        assert_ne!(digest(&a), d);
    }

    #[test]
    fn digest_sees_a_session_check_so_a_working_cookie_reaches_the_other_side() {
        // both from before sync (no times): only the session checks differ
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        acct(&mut a, 1, "one", &ck("a1"));
        let ib = acct(&mut b, 1, "one", &ck("b1"));
        b.accounts[0].session = SessionState::Expired;
        assert_ne!(digest(&a), digest(&b), "the swap is not skipped");
        swap(&mut a, &mut b);
        assert_eq!(b.secrets[&ib].cookie.as_str(), ck("a1"));
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn a_newer_signed_out_cookie_never_replaces_a_working_one() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        let ia = acct(&mut a, 1, "one", &ck("a1"));
        let ib = acct(&mut b, 1, "one", &ck("b1"));
        a.accounts[0].cookie_at = Some(100);
        b.accounts[0].cookie_at = Some(200);
        b.accounts[0].session = SessionState::Expired;
        swap(&mut a, &mut b);
        assert_eq!(a.secrets[&ia].cookie.as_str(), ck("a1"));
        assert_eq!(b.secrets[&ib].cookie.as_str(), ck("a1"));
        assert_eq!(b.accounts[0].session, SessionState::Ok);
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn the_same_cookie_takes_the_signed_out_check() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        acct(&mut a, 1, "one", &ck("x"));
        acct(&mut b, 1, "one", &ck("x"));
        b.accounts[0].session = SessionState::Expired;
        swap(&mut a, &mut b);
        assert_eq!(a.accounts[0].session, SessionState::Expired);
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn signing_in_again_beats_an_older_removal_from_the_other_side() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        let id = acct(&mut a, 1, "one", &ck("a1"));
        swap(&mut a, &mut b);
        // removed on a at 100 while b was off; b signs it in again at 200 (cookie only)
        edit(&mut a, 100, |p| {
            remove(p, std::slice::from_ref(&id));
        });
        let ib = b.accounts[0].id.clone();
        edit(&mut b, 200, |p| {
            p.secrets.get_mut(&ib).unwrap().cookie = Zeroizing::new(ck("b2"));
        });
        assert_eq!(b.accounts[0].updated_at, None, "only the cookie changed");
        swap(&mut a, &mut b);
        assert_eq!((a.accounts.len(), b.accounts.len()), (1, 1));
        assert_eq!(a.secrets[&a.accounts[0].id].cookie.as_str(), ck("b2"));
        assert!(a.sync_removed.is_empty() && b.sync_removed.is_empty());
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn times_far_ahead_of_this_clock_are_ignored() {
        let now = 1_000_000;
        let far = now + AHEAD_MAX + 1;
        let mut a = VaultPayload::default();
        let id = acct(&mut a, 1, "one", &ck("a1"));
        a.accounts[0].updated_at = Some(now - 5);
        let mut w = Wire::default();
        w.removed.insert(1, far);
        w.removed.insert(9, now);
        w.accounts.push(WireAccount {
            user_id: 2,
            username: "two".into(),
            cookie: Zeroizing::new(ck("b2")),
            updated_at: Some(far),
            ..Default::default()
        });
        w.groups = vec!["Late".into(), "Unsorted".into()];
        w.groups_at = Some(far);
        let ch = merge_at(&mut a, &w, now);
        assert_eq!((ch.added, ch.removed), (0, 0));
        assert!(
            a.accounts.iter().any(|x| x.id == id),
            "a removal from the future is ignored"
        );
        assert!(!a.groups.contains(&"Late".to_string()));
        assert_eq!(
            a.sync_removed.get(&9),
            Some(&now),
            "on-time removals still count"
        );
        assert!(
            ch.removals && ch.any(),
            "a removal-only change is still saved"
        );
    }

    #[test]
    fn a_local_edit_always_stamps_past_the_stored_time() {
        let mut a = VaultPayload::default();
        acct(&mut a, 1, "one", &ck("a1"));
        a.accounts[0].updated_at = Some(5_000);
        edit(&mut a, 100, |p| p.accounts[0].alias = Some("x".into()));
        assert_eq!(a.accounts[0].updated_at, Some(5_001));
    }

    #[test]
    fn a_refused_target_keeps_this_computers_and_window_spots_stay() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        acct(&mut a, 1, "one", &ck("a1"));
        swap(&mut a, &mut b);
        let good = LaunchTarget {
            place_id: Some(7),
            ..Default::default()
        };
        a.accounts[0].launch_target = Some(good.clone());
        a.accounts[0].extra.insert("Window_X".into(), "40".into());
        b.accounts[0].updated_at = Some(900);
        b.accounts[0].note = Some("n".into());
        b.accounts[0].launch_target = Some(LaunchTarget {
            job_id: Some("not a job id".into()),
            ..Default::default()
        });
        b.accounts[0].extra.insert("Window_Y".into(), "9".into());
        b.accounts[0].extra.insert("Tag".into(), "t".into());
        assert!(!export(&b).accounts[0].extra.contains_key("Window_Y"));
        merge(&mut a, &export(&b));
        let got = by(&a, 1);
        assert_eq!(got.note.as_deref(), Some("n"));
        assert_eq!(got.launch_target, Some(good));
        assert_eq!(got.extra.get("Window_X").map(String::as_str), Some("40"));
        assert_eq!(got.extra.get("Tag").map(String::as_str), Some("t"));
        assert!(!got.extra.contains_key("Window_Y"));
    }

    #[test]
    fn restore_and_import_win_over_the_next_sync() {
        // b removed account 1 and a followed; a restores a backup that has it
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        let id = acct(&mut a, 1, "one", &ck("a1"));
        swap(&mut a, &mut b);
        let backup = a.clone();
        let ib = b.accounts[0].id.clone();
        edit(&mut b, 100, |p| {
            remove(p, std::slice::from_ref(&ib));
        });
        swap(&mut a, &mut b);
        assert!(a.accounts.is_empty());
        // what commands::restore_impl does: the backup, stamped like a local edit
        let mut restored = backup;
        stamp(&a, &mut restored, 200, true);
        a = restored;
        swap(&mut a, &mut b);
        assert!(a.accounts.iter().any(|x| x.id == id));
        assert_eq!(
            b.accounts.len(),
            1,
            "the restore spread instead of being undone"
        );
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn a_restore_keeps_the_removals_the_backup_does_not_know() {
        // the backup is older than account 1, which was added, synced to b and removed on a
        // while b was off
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        let backup = a.clone();
        let id = acct(&mut a, 1, "one", &ck("a1"));
        swap(&mut a, &mut b);
        edit(&mut a, 100, |p| {
            remove(p, std::slice::from_ref(&id));
        });
        let mut restored = backup;
        stamp(&a, &mut restored, 200, true);
        a = restored;
        swap(&mut a, &mut b);
        assert!(
            a.accounts.is_empty() && b.accounts.is_empty(),
            "the removed account must not come back from b"
        );
    }

    #[test]
    fn an_account_added_again_beats_a_removal_from_a_clock_ahead() {
        let mut p = VaultPayload::default();
        p.sync_removed.insert(1, 5_000);
        let before = p.clone();
        acct(&mut p, 1, "one", &ck("a1"));
        stamp(&before, &mut p, 1_000, true);
        assert_eq!(p.accounts[0].updated_at, Some(5_001));
        assert_eq!(p.accounts[0].cookie_at, Some(5_001));
        // the other computer still sends its removal: the account stays
        p.sync_removed.insert(1, 5_000);
        assert_eq!(settle(&mut p), 0);
        assert_eq!(p.accounts.len(), 1);
    }

    #[test]
    fn removal_stamps_past_clock_skew_and_strips_bidi() {
        let (mut a, mut b) = (VaultPayload::default(), VaultPayload::default());
        acct(&mut a, 1, "one", &ck("a1"));
        a.accounts[0].updated_at = Some(5_000);
        swap(&mut a, &mut b);
        // b's local clock is behind a's stored timestamp: removal must still advance past 5_000.
        let before = b.clone();
        let ib = b.accounts[0].id.clone();
        remove(&mut b, std::slice::from_ref(&ib));
        stamp(&before, &mut b, 1_000, true);
        assert!(b.sync_removed.get(&1).copied().unwrap_or(0) > 5_000);
        swap(&mut a, &mut b);
        assert!(a.accounts.is_empty(), "skewed clock must not resurrect");

        // Synced alias/group strip bidi and zero-width characters.
        let (mut c, mut d) = (VaultPayload::default(), VaultPayload::default());
        acct(&mut c, 2, "two", &ck("a2"));
        c.accounts[0].updated_at = Some(100);
        c.accounts[0].alias = Some("Al\u{202E}ice\u{200B}".into());
        c.accounts[0].group = "Fa\u{202E}rm\u{FEFF}".into();
        c.groups = vec!["Fa\u{202E}rm\u{FEFF}".into()];
        c.sync_groups_at = Some(100);
        merge(&mut d, &export(&c));
        assert_eq!(d.accounts[0].alias.as_deref(), Some("Alice"));
        assert_eq!(d.accounts[0].group, "Farm");
        assert_eq!(d.groups, vec!["Farm".to_string()]);
    }
}
