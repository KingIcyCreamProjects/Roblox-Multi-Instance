//! What every account does right now, as each scan sees it: for the local API's status, and for
//! a restart, which goes back to where the account was. In memory only.

use super::history::Why;
use super::{lock, reconnect_bar, Watcher};
use crate::launch::resolve::Bar;
use serde::Serialize;
use std::collections::HashMap;

/// Worst first: of two clients of one account the better one counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Off,
    /// Cut off from its server, or its client is gone and was not closed on purpose.
    Dropped,
    Starting,
    /// Roblox asks for its bot check.
    Check,
    Playing,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Live {
    pub state: State,
    /// In `state` since (unix ms).
    pub since: i64,
    /// Why it dropped.
    pub why: Option<Why>,
}

/// One client as a scan sees it, or an account that is down.
pub(super) struct Seen {
    pub id: String,
    pub state: State,
    /// Start of the client (unix ms): `since` for an account not seen before.
    pub start: i64,
    pub why: Option<Why>,
}

/// The server a client joined last.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Joined {
    pub join: (u64, String),
    /// See `Track::plain_join`.
    pub plain: bool,
    pub start_place: Option<u64>,
}

#[derive(Default)]
pub(super) struct Board {
    /// `None`: no scan has looked yet, or the watcher is off.
    accounts: Option<HashMap<String, Live>>,
    /// Kept when its client is gone.
    pub joins: HashMap<String, Joined>,
}

impl Board {
    pub fn stop(&mut self) {
        self.accounts = None;
    }

    pub fn scan(&mut self, seen: impl IntoIterator<Item = Seen>, now: i64) {
        let old = self.accounts.take().unwrap_or_default();
        let mut new: HashMap<String, Live> = HashMap::new();
        for s in seen {
            if new.get(&s.id).is_some_and(|l| l.state >= s.state) {
                continue;
            }
            let since = match old.get(&s.id) {
                None => s.start,
                Some(l) if l.state == s.state => l.since,
                Some(_) => now,
            };
            let (state, why) = (s.state, s.why);
            new.insert(s.id, Live { state, since, why });
        }
        self.accounts = Some(new);
    }
}

impl Watcher {
    /// By account id; one that is not in it is off. `None`: the watcher is off.
    pub(crate) fn live(&self) -> Option<HashMap<String, Live>> {
        lock(&self.shared).live.accounts.clone()
    }

    pub(crate) fn last_place(&self, id: &str) -> Option<u64> {
        let sh = lock(&self.shared);
        sh.live.joins.get(id).map(|j| j.join.0)
    }

    /// Where a restart takes account `id`: its server while it still plays there, else the same
    /// game. `target`: see `reconnect_bar`. `presence`: the (place, server) Roblox says it is in,
    /// for a client no scan saw joining. `None`: nowhere to go.
    pub(crate) fn restart_bar(
        &self,
        id: &str,
        target: Option<bool>,
        presence: Option<(u64, Option<String>)>,
    ) -> Option<(Bar, bool)> {
        let (joined, playing) = {
            let sh = lock(&self.shared);
            let on = sh.live.accounts.as_ref().and_then(|a| a.get(id));
            let playing = on.is_some_and(|l| l.state == State::Playing);
            (sh.live.joins.get(id).cloned(), playing)
        };
        let (join, plain, start_place, same) = match (joined, presence) {
            (Some(j), _) => (Some(j.join), j.plain, j.start_place, playing),
            (None, Some((place, job))) => {
                let same = job.is_some();
                let join = (place, job.unwrap_or_default());
                (Some(join), true, Some(place), same)
            }
            (None, None) => (None, false, None, false),
        };
        let (bar, all) = reconnect_bar(join, plain, start_place, target, same);
        (all || target.is_some()).then_some((bar, all))
    }

    #[cfg(test)]
    pub(crate) fn fake_live(&self, id: &str, state: State, join: Option<(u64, &str)>) {
        let mut sh = lock(&self.shared);
        let seen = Seen {
            id: id.into(),
            state,
            start: 5000,
            why: (state == State::Dropped).then_some(Why::Connection),
        };
        sh.live.scan([seen], 9000);
        if let Some((place, job)) = join {
            let j = Joined {
                join: (place, job.into()),
                plain: true,
                start_place: Some(place),
            };
            sh.live.joins.insert(id.into(), j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::resolve::Mode;

    fn seen(id: &str, state: State, start: i64) -> Seen {
        Seen {
            id: id.into(),
            state,
            start,
            why: None,
        }
    }

    #[test]
    fn since_is_when_the_state_began() {
        let mut b = Board::default();
        b.scan([seen("a", State::Playing, 100)], 900);
        let at = |b: &Board| {
            let l = b.accounts.as_ref().unwrap()["a"];
            (l.state, l.since)
        };
        assert_eq!(at(&b), (State::Playing, 100), "RMI started later");
        b.scan([seen("a", State::Playing, 100)], 1000);
        assert_eq!(at(&b), (State::Playing, 100));
        // its new client is loading while the old one still stands there, cut off
        let two = || {
            [
                seen("a", State::Starting, 1990),
                seen("a", State::Dropped, 100),
            ]
        };
        b.scan(two(), 2000);
        assert_eq!(at(&b), (State::Starting, 2000));
        b.scan([seen("a", State::Playing, 1990)], 3000);
        assert_eq!(at(&b), (State::Playing, 3000));
        b.scan([], 4000);
        assert!(b.accounts.as_ref().unwrap().is_empty());
        b.stop();
        assert!(b.accounts.is_none());
    }

    #[test]
    fn a_restart_goes_back_to_where_it_was() {
        let w = Watcher::default();
        let to = |w: &Watcher, target, presence| {
            let (b, all) = w.restart_bar("a", target, presence)?;
            Some((b.destination, b.server, b.mode, all))
        };
        assert_eq!(to(&w, None, None), None, "nowhere to go");
        let saved = (String::new(), String::new(), Mode::default(), false);
        assert_eq!(to(&w, Some(false), None), Some(saved.clone()));
        let job = Some("j".to_owned());
        assert_eq!(
            to(&w, None, Some((7, job.clone()))),
            Some(("7".into(), "j".into(), Mode::Specific, true))
        );
        w.fake_live("a", State::Playing, Some((5, "j5")));
        assert_eq!(
            to(&w, Some(false), Some((7, job))),
            Some(("5".into(), "j5".into(), Mode::Specific, true)),
            "the log beats presence and the saved game"
        );
        w.fake_live("a", State::Dropped, None);
        assert_eq!(
            to(&w, None, None),
            Some(("5".into(), String::new(), Mode::Any, true)),
            "its server may be the reason it dropped"
        );
        assert_eq!(
            to(&w, Some(true), None),
            Some(saved),
            "a private server is only in its link"
        );
    }
}
