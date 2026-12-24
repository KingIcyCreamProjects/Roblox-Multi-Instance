//! What a lock leaves in memory, so accounts that are playing can still rejoin: only the ones
//! with a client running at that moment, and of each only what a launch needs (its Roblox
//! session, tracker, saved destination and window settings). The vault's key, the passwords, the
//! notes and every other account are gone, as with any lock. Never on disk, read by nothing but
//! the watcher and its own launches, wiped at the unlock, when the watcher stops, and account by
//! account once a client is gone for good. Its Roblox client holds the same session anyway.

use super::{lock, rules, Rejoining, Watcher};
use crate::accounts::{target_for, Account, AccountSecrets};
use crate::vault::model::VaultPayload;
use crate::AppState;
use std::collections::{HashMap, HashSet};

/// No client and no rejoin under way for this long: gone for good. A launch can first install a
/// Roblox update, so not at once.
const GONE_SECS: i64 = 15 * 60;

pub(super) struct Kept {
    p: VaultPayload,
    /// Account id -> last seen with a client (`mono_now`).
    seen: HashMap<String, i64>,
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.p.wipe();
    }
}

impl Kept {
    fn of(p: &VaultPayload, runs: impl Fn(&str) -> bool, now: i64) -> Option<Self> {
        let mut k = VaultPayload::default();
        for a in &p.accounts {
            let cookie = p.secrets.get(&a.id).map(|s| s.cookie.clone());
            let Some(cookie) = cookie.filter(|c| !c.is_empty()) else {
                continue;
            };
            if a.friend_paused || !runs(&a.id) {
                continue;
            }
            k.accounts.push(Account {
                id: a.id.clone(),
                user_id: a.user_id,
                username: a.username.clone(),
                tracker_id: a.tracker_id.clone(),
                launch_target: target_for(p, a),
                last_private: a.last_private.clone(),
                fps_cap: a.fps_cap,
                graphics: a.graphics,
                window_rect: a.window_rect,
                session: a.session,
                ..Default::default()
            });
            let s = AccountSecrets {
                cookie,
                ..Default::default()
            };
            k.secrets.insert(a.id.clone(), s);
        }
        let seen = k.accounts.iter().map(|a| (a.id.clone(), now)).collect();
        (!k.accounts.is_empty()).then_some(Self { p: k, seen })
    }

    /// Forget accounts whose client is gone for good. False: nothing left.
    fn prune(&mut self, runs: impl Fn(&str) -> bool, now: i64) -> bool {
        self.seen.retain(|id, at| {
            if runs(id) {
                *at = now;
            }
            now - *at < GONE_SECS
        });
        let seen = &self.seen;
        self.p.accounts.retain(|a| seen.contains_key(&a.id));
        self.p.secrets.retain(|id, _| seen.contains_key(id));
        !seen.is_empty()
    }
}

/// The accounts the watcher may launch: the vault's, or while it is locked what the lock kept.
pub(crate) fn accounts<T>(st: &AppState, f: impl FnOnce(&VaultPayload) -> T) -> Option<T> {
    // The vault's lock is held throughout: a lock or an unlock lands before or after, never
    // between the two looks.
    let v = lock(&st.vault);
    match v.as_ref() {
        Some(v) => Some(f(v.payload())),
        None => lock(&st.watcher.kept).as_ref().map(|k| f(&k.p)),
    }
}

/// Account `id` may be launched by the watcher now.
pub(crate) fn known(st: &AppState, id: &str) -> bool {
    accounts(st, |p| p.accounts.iter().any(|a| a.id == id)) == Some(true)
}

/// Something to keep at a lock: the watcher runs and brings accounts back.
pub(crate) fn wanted(st: &AppState) -> bool {
    let c = rules::Cfg::from_settings(&lock(&st.settings));
    st.watcher.running() && (c.reconnect || c.idle_rejoin)
}

impl Watcher {
    /// The vault is being locked: keep the running accounts of `p`. `also`: one RMI launched
    /// moments ago, before a scan could see its client.
    pub(crate) fn keep(&self, p: &VaultPayload, also: impl Fn(&str) -> bool) {
        let on = lock(&self.shared).running.clone();
        let runs = |id: &str| on.contains(id) || Rejoining::has(id) || also(id);
        let k = Kept::of(p, runs, crate::vault::mono_now());
        if let Some(k) = &k {
            log::info!(
                "watcher: {} running account(s) can still rejoin",
                k.seen.len()
            );
        }
        *lock(&self.kept) = k;
    }

    /// Unlocked, or nobody rejoins any more.
    pub(crate) fn unkeep(&self) {
        *lock(&self.kept) = None;
    }

    pub(crate) fn kept(&self) -> usize {
        lock(&self.kept).as_ref().map_or(0, |k| k.seen.len())
    }

    /// After every scan: the accounts with a client now. True: fewer are kept.
    pub(super) fn seen_running(&self, ids: HashSet<String>) -> bool {
        let before = self.kept();
        let mut k = lock(&self.kept);
        let runs = |id: &str| ids.contains(id) || Rejoining::has(id);
        if k.as_mut()
            .is_some_and(|k| !k.prune(runs, crate::vault::mono_now()))
        {
            *k = None;
        }
        drop(k);
        lock(&self.shared).running = ids;
        self.kept() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::LaunchTarget;
    use serde_json::json;

    /// `a` and `b` in a group with a destination, `c` paused by a friend, `d` signed out.
    fn vault() -> VaultPayload {
        serde_json::from_value(json!({
            "accounts": [
                {"id": "a", "username": "A", "group": "g", "note": "my note", "trackerId": "1",
                 "extra": {"k": "v"}, "graphics": 3},
                {"id": "b", "username": "B", "group": "g", "trackerId": "2"},
                {"id": "c", "username": "C", "friendPaused": true},
                {"id": "d", "username": "D"}
            ],
            "secrets": {
                "a": {"cookie": "ck-a", "password": "pw-a"},
                "b": {"cookie": "ck-b"},
                "c": {"cookie": "ck-c"},
                "d": {"cookie": "", "password": "pw-d"}
            },
            "groupTargets": {"g": {"placeId": 7}},
            "other": "x"
        }))
        .unwrap()
    }

    #[test]
    fn only_running_accounts_and_only_what_a_launch_needs() {
        let k = Kept::of(&vault(), |id| id != "b", 0).unwrap();
        let ids: Vec<&str> = k.p.accounts.iter().map(|a| &*a.id).collect();
        assert_eq!(
            ids,
            ["a"],
            "not b (no client), c (paused) or d (signed out)"
        );
        let all = serde_json::to_string(&k.p).unwrap();
        for gone in ["pw-a", "pw-d", "ck-b", "ck-c", "my note", "\"k\"", "other"] {
            assert!(!all.contains(gone), "{gone} stayed in memory: {all}");
        }
        assert_eq!(&*k.p.secrets["a"].cookie, "ck-a");
        let t = target_for(&k.p, &k.p.accounts[0]);
        let want = LaunchTarget {
            place_id: Some(7),
            ..Default::default()
        };
        assert_eq!(t, Some(want), "its group's destination");
        assert!(Kept::of(&vault(), |_| false, 0).is_none());
    }

    #[test]
    fn an_account_gone_for_good_is_wiped() {
        let mut k = Kept::of(&vault(), |id| id < "c", 0).unwrap();
        assert!(k.prune(|id| id == "a", GONE_SECS - 1));
        assert_eq!(k.p.secrets.len(), 2, "still being launched, maybe");
        assert!(k.prune(|id| id == "a", GONE_SECS));
        assert!(k.p.secrets.contains_key("a") && k.p.secrets.len() == 1);
        assert_eq!(k.p.accounts.len(), 1);
        assert!(!k.prune(|_| false, 3 * GONE_SECS));
    }

    /// Locked: the running account is still there for the watcher, everything else is not, and
    /// the unlock takes it back.
    #[test]
    fn a_lock_keeps_the_running_account_until_the_unlock() {
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_state(
            d.path(),
            crate::roblox::RobloxClient::new(crate::roblox::BaseUrls::prod()),
        );
        *lock(&st.vault).as_mut().unwrap().payload_mut() = vault();
        assert!(known(&st, "a") && known(&st, "b"));
        st.watcher.seen_running(HashSet::from(["a".to_owned()]));
        let v = lock(&st.vault).take().unwrap();
        assert!(!known(&st, "a"), "locked and nothing kept");
        st.watcher.keep(v.payload(), |_| false);
        assert!(known(&st, "a") && !known(&st, "b"));
        assert_eq!(st.watcher.kept(), 1);
        st.watcher.seen_running(HashSet::new());
        assert!(known(&st, "a"), "its client just dropped");
        *lock(&st.vault) = Some(v);
        st.watcher.unkeep();
        assert!(known(&st, "b") && st.watcher.kept() == 0);
    }
}
