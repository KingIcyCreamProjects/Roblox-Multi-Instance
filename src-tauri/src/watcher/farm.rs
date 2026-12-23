//! Farm summary: how long each account ran, dropped and came back while the RMI window was away.
//! Pure counting, times in seconds of `vault::mono_now`. Fed by the watcher's scan, the places
//! where RMI closes a client itself, and the window's focus. Account ids only, never a name.
//! In memory, so a restart of RMI starts over; `history` keeps on disk what it counts (`events`).

use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// The window was away at least this long: worth a summary.
const AWAY_SECS: i64 = 30 * 60;
/// RMI closed a client, yet a scan this much later still sees it: that close failed.
const CLOSING_SECS: i64 = 30;
/// Longest time between two scans that counts as running (the setting's maximum). More means the
/// computer slept.
const GAP_SECS: i64 = 600;
/// AFK without clicks: not back this long after the idle kick, and it was a drop after all.
const IDLE_BACK_SECS: i64 = 600;

/// What happened to an account, for `history`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// It ran for so many seconds more.
    Ran(i64),
    Drop,
    /// Back after a drop.
    Back,
    /// Roblox kicked it for idling and RMI puts it right back.
    Idle,
}

#[derive(Default)]
struct Acc {
    ran: i64,
    drops: u32,
    rejoins: u32,
    /// It runs, last seen at this time.
    up: Option<i64>,
    /// Dropped and not back.
    down: bool,
    /// RMI is closing it, since this time: its end is no drop.
    closing: Option<i64>,
    /// RMI rejoins it after an idle kick, since this time: no drop either, unless it stays away.
    idle: Option<i64>,
}

#[derive(Default)]
pub struct Farm {
    accs: HashMap<String, Acc>,
    /// Dropped and not back since this time, whatever the summary shows (the phone alert).
    down: HashMap<String, i64>,
    /// The window has the focus.
    here: bool,
    /// The focus last changed at this time (0: RMI's start, as `mono_now` counts from it).
    since: i64,
    /// The summary waits for the owner, or is on screen.
    due: bool,
    /// Not taken by `history` yet.
    events: Vec<(String, Event)>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub account_id: String,
    pub ran_sec: i64,
    pub drops: u32,
    pub rejoins: u32,
    /// Dropped and not back.
    pub down: bool,
}

impl Farm {
    /// One scan: the accounts whose client runs and is not cut off. True: a summary on screen
    /// has something new to say.
    pub fn scan(&mut self, now: i64, playing: &HashSet<String>) -> bool {
        let mut news = false;
        for id in playing {
            let a = self.accs.entry(id.clone()).or_default();
            if let Some(seen) = a.up {
                let ran = (now - seen).min(GAP_SECS);
                a.ran += ran;
                self.events.push((id.clone(), Event::Ran(ran)));
            }
            a.up = Some(now);
            if a.down {
                a.down = false;
                news = true;
                if a.idle.is_none() {
                    a.rejoins += 1;
                    self.events.push((id.clone(), Event::Back));
                }
            }
            a.idle = None;
            a.closing = a.closing.filter(|c| now - c <= CLOSING_SECS);
        }
        for (id, a) in &mut self.accs {
            if a.up.is_some() && !playing.contains(id) {
                if a.closing.take().is_some() {
                    a.up = None;
                } else if a.idle.is_some() {
                    (a.up, a.down) = (None, true);
                    self.events.push((id.clone(), Event::Idle));
                } else {
                    a.drop();
                    self.events.push((id.clone(), Event::Drop));
                    news = true;
                }
            }
            if a.down && a.idle.is_some_and(|i| now - i >= IDLE_BACK_SECS) {
                a.drop();
                self.events.push((id.clone(), Event::Drop));
                news = true;
            }
        }
        for (id, _) in self.accs.iter().filter(|(_, a)| a.down) {
            self.down.entry(id.clone()).or_insert(now);
        }
        self.down.retain(|id, _| !playing.contains(id));
        news && self.due
    }

    pub fn down(&self) -> &HashMap<String, i64> {
        &self.down
    }

    /// The end of this account's client that comes now is on purpose.
    pub fn closing(&mut self, id: &str, now: i64) {
        if let Some(a) = self.accs.get_mut(id).filter(|a| a.up.is_some()) {
            a.closing = Some(now);
        }
    }

    /// Roblox kicked this account for idling and RMI is about to put it right back.
    pub fn idle(&mut self, id: &str, now: i64) {
        if let Some(a) = self.accs.get_mut(id).filter(|a| a.up.is_some()) {
            a.idle = Some(now);
        }
    }

    /// What happened since the last call.
    pub fn events(&mut self) -> Vec<(String, Event)> {
        std::mem::take(&mut self.events)
    }

    /// Auto-relaunch takes this account for dropped and replaces its client, dead or stuck.
    pub fn dropped(&mut self, id: &str) {
        if let Some(a) = self.accs.get_mut(id).filter(|a| a.up.is_some()) {
            a.drop();
            self.events.push((id.to_owned(), Event::Drop));
        }
    }

    /// Nobody watches the clients any more: what ends from here on is unknown.
    pub fn stop(&mut self) {
        for a in self.accs.values_mut() {
            a.up = None;
            a.closing = None;
            a.idle = None;
        }
        self.down.clear();
    }

    /// The window got or lost the focus. True: show the summary.
    pub fn focus(&mut self, on: bool, now: i64) -> bool {
        let was = std::mem::replace(&mut self.here, on);
        if on == was {
            return self.due;
        }
        let away = now - std::mem::replace(&mut self.since, now);
        if !on {
            if !self.due {
                self.accs.retain(|_, a| a.up.is_some());
                for a in self.accs.values_mut() {
                    (a.ran, a.drops, a.rejoins) = (0, 0, 0);
                }
            }
            return false;
        }
        self.due |= away >= AWAY_SECS && self.accs.values().any(|a| a.ran > 0 || a.drops > 0);
        self.due
    }

    /// The owner closed the summary.
    pub fn clear(&mut self) {
        self.due = false;
    }

    /// The summary while it is due: not back first, then dropped, then the longest time.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = self
            .accs
            .iter()
            .filter(|(_, a)| self.due && (a.ran > 0 || a.drops > 0))
            .map(|(id, a)| Row {
                account_id: id.clone(),
                ran_sec: a.ran,
                drops: a.drops,
                rejoins: a.rejoins,
                down: a.down,
            })
            .collect();
        // the id last: equal rows keep their places
        rows.sort_by(|a, b| {
            (b.down, b.drops > 0, b.ran_sec, &a.account_id).cmp(&(
                a.down,
                a.drops > 0,
                a.ran_sec,
                &b.account_id,
            ))
        });
        rows
    }
}

impl Acc {
    fn drop(&mut self) {
        self.up = None;
        self.closing = None;
        self.idle = None;
        self.down = true;
        self.drops += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| (*s).to_owned()).collect()
    }

    /// The owner left at 0; `a` and `b` run.
    fn away() -> Farm {
        let mut f = Farm::default();
        f.focus(true, 0);
        f.scan(0, &on(&["a", "b"]));
        assert!(!f.focus(false, 0));
        f
    }

    /// The owner is back after an hour: (id, ran, drops, rejoins, down).
    fn back(mut f: Farm) -> Vec<(String, i64, u32, u32, bool)> {
        f.focus(true, 3600);
        f.rows()
            .into_iter()
            .map(|r| (r.account_id, r.ran_sec, r.drops, r.rejoins, r.down))
            .collect()
    }

    fn row(
        id: &str,
        ran: i64,
        drops: u32,
        rejoins: u32,
        down: bool,
    ) -> (String, i64, u32, u32, bool) {
        (id.into(), ran, drops, rejoins, down)
    }

    #[test]
    fn a_client_that_ends_by_itself_dropped_and_stays_not_back() {
        let mut f = away();
        f.scan(300, &on(&["a", "b"]));
        f.scan(306, &on(&["b"]));
        f.scan(600, &on(&["b"]));
        // gave up: `a` never came back; it goes first though `b` ran longer
        assert_eq!(
            back(f),
            [row("a", 300, 1, 0, true), row("b", 600, 0, 0, false)]
        );
    }

    #[test]
    fn a_rejoin_adds_up_the_time_on_both_sides_of_the_gap() {
        let mut f = away();
        f.scan(300, &on(&["a", "b"]));
        f.scan(310, &on(&["b"]));
        f.scan(400, &on(&["a", "b"])); // back
        f.scan(700, &on(&["a", "b"]));
        assert_eq!(
            back(f),
            [row("a", 600, 1, 1, false), row("b", 700, 0, 0, false)]
        );
    }

    #[test]
    fn several_drops_count_each() {
        let mut f = away();
        for t in [100, 300, 500] {
            f.scan(t, &on(&["a"]));
            f.scan(t + 100, &on(&["a", "b"]));
        }
        f.scan(700, &on(&["a"]));
        assert_eq!(
            back(f),
            [row("b", 0, 4, 3, true), row("a", 700, 0, 0, false)]
        );
    }

    #[test]
    fn a_client_closed_on_purpose_is_no_drop() {
        let mut f = away();
        f.scan(300, &on(&["a", "b"]));
        f.closing("a", 301);
        f.scan(306, &on(&["a", "b"])); // still closing
        f.scan(312, &on(&["b"]));
        f.scan(400, &on(&["a", "b"])); // played again by hand: no rejoin
        assert_eq!(
            back(f),
            [row("b", 400, 0, 0, false), row("a", 306, 0, 0, false)]
        );
    }

    #[test]
    fn a_close_that_failed_does_not_hide_a_later_drop() {
        let mut f = away();
        f.closing("a", 1);
        f.scan(60, &on(&["a", "b"]));
        f.scan(120, &on(&["b"]));
        assert_eq!(back(f)[0], row("a", 60, 1, 0, true));
    }

    #[test]
    fn auto_relaunch_replacing_a_stuck_client_is_one_drop_and_one_rejoin() {
        let mut f = away();
        f.dropped("a");
        f.closing("a", 10); // the launch closes the old client
        f.scan(12, &on(&["b"]));
        f.dropped("a"); // not twice
        f.scan(20, &on(&["a", "b"]));
        assert_eq!(back(f)[0], row("a", 0, 1, 1, false));
    }

    /// AFK without clicks: three kicks an hour are not three drops an hour.
    #[test]
    fn an_idle_kick_is_no_drop_unless_it_stays_away() {
        let mut f = away();
        f.events();
        f.scan(300, &on(&["a", "b"]));
        f.idle("a", 300);
        f.scan(300, &on(&["b"]));
        assert!(f.down().contains_key("a"), "the phone alert still counts");
        f.scan(330, &on(&["a", "b"])); // back
        f.idle("b", 400);
        f.scan(400, &on(&["a"]));
        f.scan(400 + IDLE_BACK_SECS, &on(&["a"])); // `b` never came back
        let e = |id: &str| -> Vec<Event> {
            let e = f.events.iter().filter(|e| e.0 == id);
            e.map(|e| e.1).filter(|e| *e != Event::Ran(0)).collect()
        };
        assert_eq!(
            e("a"),
            [
                Event::Ran(300),
                Event::Idle,
                Event::Ran(70),
                Event::Ran(600)
            ]
        );
        assert_eq!(
            e("b"),
            [Event::Ran(300), Event::Ran(30), Event::Idle, Event::Drop]
        );
        assert_eq!(
            back(f),
            [row("b", 330, 1, 0, true), row("a", 970, 0, 0, false)]
        );
    }

    #[test]
    fn only_after_half_an_hour_away_and_only_if_something_ran() {
        let mut f = away();
        f.scan(600, &on(&["a", "b"]));
        assert!(!f.focus(true, AWAY_SECS - 1));
        assert!(f.rows().is_empty());
        f.focus(false, 2000);
        assert!(
            !f.focus(true, 2000 + AWAY_SECS),
            "no scan since: nothing ran"
        );
        // started with the computer, never focused: away since the start
        let mut f = Farm::default();
        f.scan(5, &on(&["a"]));
        f.scan(500, &on(&["a"]));
        assert!(f.focus(true, AWAY_SECS));
    }

    #[test]
    fn it_stays_until_closed_and_the_next_absence_starts_over() {
        let mut f = away();
        f.scan(500, &on(&["a"]));
        assert!(f.focus(true, AWAY_SECS));
        assert!(
            f.scan(AWAY_SECS + 1, &on(&["a", "b"])),
            "news for the open summary"
        );
        f.focus(false, AWAY_SECS + 2);
        assert!(f.focus(true, AWAY_SECS + 3), "not closed: still there");
        f.clear();
        assert!(f.rows().is_empty());
        f.focus(false, 4000);
        f.scan(4100, &on(&["a", "b"]));
        assert!(f.focus(true, 4000 + AWAY_SECS));
        assert!(f.rows().iter().all(|r| r.drops == 0 && r.rejoins == 0));
    }

    #[test]
    fn watcher_off_or_the_computer_asleep_counts_nothing() {
        let mut f = away();
        f.scan(100, &on(&["a", "b"]));
        f.stop();
        f.scan(3000, &on(&["a"]));
        assert_eq!(
            back(f),
            [row("a", 100, 0, 0, false), row("b", 100, 0, 0, false)]
        );
        let mut f = away();
        f.scan(9 * 3600, &on(&["a", "b"]));
        f.focus(true, 9 * 3600);
        assert_eq!(f.rows()[0].ran_sec, GAP_SECS);
    }
}
