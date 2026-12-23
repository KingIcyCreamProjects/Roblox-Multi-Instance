//! Account history: hours played per day and every drop with its reason, kept in
//! `<data>/history.json`. Fed by what the farm summary counts (`farm::Event`). Account ids only,
//! never a name, so it goes on while the vault is locked. Days are the owner's own (local time).

use super::farm::Event;
use super::lock;
use crate::vault::store::{write_atomic, Backup};
use chrono::{DateTime, Datelike, Days, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tauri::Manager;

const FILE: &str = "history.json";
const VERSION: u32 = 1;
/// Not a version: the file is there but could not be read, so nothing is written over it.
const LOCKED: u32 = u32::MAX;
/// Kept this long: the panel and the weekly recap look back two weeks at most.
const KEEP_DAYS: u64 = 35;
/// Drops kept per account, newest last.
const KEEP_DROPS: usize = 100;
/// Hours are written at most this often; a drop at once.
const SAVE_SECS: i64 = 300;
/// Not a Roblox code: one of the watcher's own rules closed the client.
pub(super) const BY_RULE: u32 = u32::MAX;
/// A week with less than this has no recap.
const RECAP_MIN_SECS: i64 = 3600;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    /// Roblox's kick after 20 idle minutes.
    Idle,
    Connection,
    /// The account joined from another device.
    Elsewhere,
    /// Kicked by the game, or its server shut down.
    Server,
    /// Closed by a rule of the watcher (low memory, wrong title, no server).
    Rule,
    /// Roblox gave no reason, or its client just ended.
    #[default]
    #[serde(other)]
    Unknown,
}

impl Why {
    pub fn of(code: Option<u32>) -> Self {
        match code {
            Some(super::rules::REASON_IDLE) => Why::Idle,
            Some(277 | 279) => Why::Connection,
            Some(c) if super::rules::joined_elsewhere(c) => Why::Elsewhere,
            Some(267 | 268 | 274 | 275 | 288) => Why::Server,
            Some(BY_RULE) => Why::Rule,
            _ => Why::Unknown,
        }
    }

    /// In words, for the local API.
    pub fn text(self) -> &'static str {
        match self {
            Why::Idle => "idle for 20 minutes",
            Why::Connection => "lost the connection",
            Why::Elsewhere => "used on another device",
            Why::Server => "the game closed or kicked it",
            Why::Rule => "closed by a watcher rule",
            Why::Unknown => "Roblox gave no reason",
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Drop {
    /// Unix secs.
    pub at: i64,
    pub why: Why,
    /// Back in after so many seconds.
    pub back: Option<i64>,
}

#[derive(Serialize, Deserialize, Default, Clone, Copy)]
#[serde(default)]
struct Day {
    /// Seconds played.
    #[serde(rename = "s")]
    sec: i64,
    /// Idle kicks RMI answered with a rejoin.
    #[serde(rename = "i")]
    idle: u32,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Acc {
    days: BTreeMap<NaiveDate, Day>,
    drops: Vec<Drop>,
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    version: u32,
    /// The Monday of the last week whose recap was closed.
    #[serde(default)]
    recap: Option<NaiveDate>,
    accounts: BTreeMap<String, Acc>,
}

/// One account's panel.
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Panel {
    /// The last 7 days, today last.
    pub days: Vec<PanelDay>,
    /// Newest first.
    pub drops: Vec<Drop>,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PanelDay {
    pub day: NaiveDate,
    pub sec: i64,
    pub drops: usize,
    pub idle: u32,
}

/// Last week in one card.
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Recap {
    /// Its Monday.
    pub from: NaiveDate,
    pub sec: i64,
    /// The week before, for "more than" and "less than"; `None`: nothing kept from it.
    pub before: Option<i64>,
    /// Most played first.
    pub rows: Vec<RecapRow>,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecapRow {
    pub account_id: String,
    pub sec: i64,
    pub drops: usize,
}

fn day_of(at: i64) -> Option<NaiveDate> {
    DateTime::from_timestamp(at, 0).map(|t| t.with_timezone(&Local).date_naive())
}

fn monday(d: NaiveDate) -> NaiveDate {
    d - Days::new(d.weekday().num_days_from_monday().into())
}

impl Acc {
    fn drops_in(&self, from: NaiveDate, to: NaiveDate) -> usize {
        let on = |d: &&Drop| day_of(d.at).is_some_and(|d| from <= d && d < to);
        self.drops.iter().filter(on).count()
    }

    fn sec_in(&self, from: NaiveDate, to: NaiveDate) -> i64 {
        self.days.range(from..to).map(|d| d.1.sec).sum()
    }
}

impl Store {
    fn add(&mut self, id: &str, e: Event, why: Why, at: i64) {
        let Some(today) = day_of(at) else {
            return;
        };
        let a = self.accounts.entry(id.to_owned()).or_default();
        match e {
            Event::Ran(s) => a.days.entry(today).or_default().sec += s,
            Event::Idle => a.days.entry(today).or_default().idle += 1,
            Event::Drop => a.drops.push(Drop {
                at,
                why,
                back: None,
            }),
            Event::Back => {
                if let Some(d) = a.drops.last_mut().filter(|d| d.back.is_none()) {
                    d.back = Some((at - d.at).max(0));
                }
            }
        }
        let extra = a.drops.len().saturating_sub(KEEP_DROPS);
        a.drops.drain(..extra);
    }

    /// Forget what is too old, and accounts with nothing left (removed ones end up here).
    fn prune(&mut self, today: NaiveDate) {
        let first = today - Days::new(KEEP_DAYS);
        self.accounts.retain(|_, a| {
            a.days.retain(|d, _| *d >= first);
            a.drops.retain(|d| day_of(d.at).is_some_and(|d| d >= first));
            !a.days.is_empty() || !a.drops.is_empty()
        });
    }

    fn panel(&self, id: &str, today: NaiveDate) -> Panel {
        let none = Acc::default();
        let a = self.accounts.get(id).unwrap_or(&none);
        let days = (0..7).rev().map(|n| {
            let day = today - Days::new(n);
            let d = a.days.get(&day).copied().unwrap_or_default();
            PanelDay {
                day,
                sec: d.sec,
                idle: d.idle,
                drops: a.drops_in(day, day + Days::new(1)),
            }
        });
        Panel {
            days: days.collect(),
            drops: a.drops.iter().rev().cloned().collect(),
        }
    }

    fn recap(&self, today: NaiveDate) -> Option<Recap> {
        let this = monday(today);
        let (from, before) = (this - Days::new(7), this - Days::new(14));
        if self.recap == Some(from) {
            return None;
        }
        let mut rows: Vec<RecapRow> = self
            .accounts
            .iter()
            .map(|(id, a)| RecapRow {
                account_id: id.clone(),
                sec: a.sec_in(from, this),
                drops: a.drops_in(from, this),
            })
            .filter(|r| r.sec > 0 || r.drops > 0)
            .collect();
        rows.sort_by(|a, b| (b.sec, &a.account_id).cmp(&(a.sec, &b.account_id)));
        let sec = rows.iter().map(|r| r.sec).sum();
        let prev: i64 = self.accounts.values().map(|a| a.sec_in(before, from)).sum();
        (sec >= RECAP_MIN_SECS).then_some(Recap {
            from,
            sec,
            before: (prev > 0).then_some(prev),
            rows,
        })
    }
}

#[derive(Default)]
pub struct History {
    /// `None`: not read yet.
    store: Option<Store>,
    dirty: bool,
    /// Last write, in `vault::mono_now` secs.
    saved: i64,
}

impl History {
    fn store(&mut self, root: &Path) -> &mut Store {
        self.store.get_or_insert_with(|| load(&root.join(FILE)))
    }

    /// Take in what one scan found. `why`: the reason an account dropped for.
    pub fn record(
        &mut self,
        root: &Path,
        events: &[(String, Event)],
        why: impl Fn(&str) -> Why,
        at: i64,
        mono: i64,
    ) {
        let mut now = false;
        for (id, e) in events {
            if *e == Event::Ran(0) {
                continue;
            }
            self.store(root).add(id, *e, why(id), at);
            self.dirty = true;
            now |= matches!(e, Event::Drop | Event::Back);
        }
        if now || mono - self.saved >= SAVE_SECS {
            self.save(root, at, mono);
        }
    }

    /// Write what is new. Blocking.
    pub fn save(&mut self, root: &Path, at: i64, mono: i64) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        self.saved = mono;
        let Some(s) = self.store.as_mut().filter(|s| s.version != LOCKED) else {
            return;
        };
        if let Some(today) = day_of(at) {
            s.prune(today);
        }
        s.version = VERSION;
        let r = serde_json::to_vec(s)
            .map_err(|e| e.to_string())
            .and_then(|b| {
                write_atomic(&root.join(FILE), &b, Backup::Skip).map_err(|e| e.to_string())
            });
        if let Err(e) = r {
            self.dirty = true; // tried again later
            log::warn!("account history not saved: {e}");
        }
    }
}

/// Missing: a new one. Unreadable: set aside, never overwritten.
fn load(path: &Path) -> Store {
    let bad = |e: String| {
        let aside: PathBuf = path.with_extension("json.bad");
        let moved = std::fs::rename(path, &aside);
        log::warn!("account history unreadable ({e}); starting over, old one kept: {moved:?}");
        Store::default()
    };
    match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Store::default(),
        Err(e) => {
            log::warn!("account history can't be read, nothing is kept until RMI restarts: {e}");
            Store {
                version: LOCKED,
                ..Default::default()
            }
        }
        Ok(b) => match serde_json::from_slice::<Store>(&b) {
            Ok(s) if s.version == VERSION => s,
            Ok(s) => bad(format!("version {}", s.version)),
            Err(e) => bad(e.to_string()),
        },
    }
}

fn on(st: &crate::AppState) -> bool {
    lock(&st.settings).pointer("/history/enabled") != Some(&serde_json::Value::Bool(false))
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// The panel of one account; `None` while the history is off.
#[tauri::command(async)]
pub fn history_account(app: tauri::AppHandle, id: String) -> Option<Panel> {
    let st = app.state::<crate::AppState>();
    let mut h = lock(&st.watcher.history);
    on(&st).then(|| h.store(&st.paths.root).panel(&id, today()))
}

/// Last week's recap until the owner closes it.
#[tauri::command(async)]
pub fn history_recap(app: tauri::AppHandle) -> Option<Recap> {
    let st = app.state::<crate::AppState>();
    if !on(&st) {
        return None;
    }
    let mut h = lock(&st.watcher.history);
    h.store(&st.paths.root).recap(today())
}

#[tauri::command(async)]
pub fn history_recap_clear(app: tauri::AppHandle) {
    let st = app.state::<crate::AppState>();
    let mut h = lock(&st.watcher.history);
    h.store(&st.paths.root).recap = Some(monday(today()) - Days::new(7));
    h.dirty = true;
    h.save(
        &st.paths.root,
        chrono::Utc::now().timestamp(),
        crate::vault::mono_now(),
    );
}

/// What a scan found, into the history (or nowhere, while it is off).
pub(super) fn after_scan(
    st: &crate::AppState,
    events: &[(String, Event)],
    why: impl Fn(&str) -> Why,
) {
    if on(st) {
        let at = chrono::Utc::now().timestamp();
        lock(&st.watcher.history).record(&st.paths.root, events, why, at, crate::vault::mono_now());
    }
}

/// The watcher stops: write the hours since the last save.
pub(super) fn flush(st: &crate::AppState) {
    let at = chrono::Utc::now().timestamp();
    lock(&st.watcher.history).save(&st.paths.root, at, crate::vault::mono_now());
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// Noon, local time.
    fn noon(y: i32, m: u32, d: u32) -> i64 {
        Local
            .with_ymd_and_hms(y, m, d, 12, 0, 0)
            .unwrap()
            .timestamp()
    }
    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }
    fn ev(id: &str, e: Event) -> (String, Event) {
        (id.into(), e)
    }

    #[test]
    fn reasons_in_plain_groups() {
        for (code, want) in [
            (Some(278), Why::Idle),
            (Some(277), Why::Connection),
            (Some(264), Why::Elsewhere),
            (Some(273), Why::Elsewhere),
            (Some(267), Why::Server),
            (Some(BY_RULE), Why::Rule),
            (Some(999), Why::Unknown),
            (None, Why::Unknown),
        ] {
            assert_eq!(Why::of(code), want, "{code:?}");
        }
    }

    #[test]
    fn hours_and_drops_survive_a_restart() {
        let d = tempfile::tempdir().unwrap();
        let (t, p) = (noon(2026, 12, 23), d.path());
        let mut h = History::default();
        let why = |_: &str| Why::Connection;
        h.record(p, &[ev("a", Event::Ran(600))], why, t, 1000);
        h.record(p, &[ev("a", Event::Drop)], why, t + 60, 1060);
        h.record(p, &[ev("a", Event::Back)], why, t + 75, 1075);
        h.record(p, &[ev("a", Event::Idle)], why, t + 90, 1090);
        h.save(p, t + 90, 1090);
        let mut again = History::default();
        let panel = again.store(p).panel("a", date(2026, 12, 23));
        let last = panel.days.last().unwrap();
        assert_eq!((last.sec, last.drops, last.idle), (600, 1, 1));
        assert_eq!(panel.days.len(), 7);
        assert_eq!(
            panel.drops,
            [Drop {
                at: t + 60,
                why: Why::Connection,
                back: Some(15)
            }]
        );
        assert_eq!(again.store(p).panel("b", date(2026, 12, 23)).drops, []);
    }

    /// Hours alone wait for the next save; a drop is on disk at once.
    #[test]
    fn hours_are_written_every_few_minutes_and_drops_at_once() {
        let d = tempfile::tempdir().unwrap();
        let (t, p) = (noon(2026, 12, 23), d.path());
        let why = |_: &str| Why::Unknown;
        let mut h = History::default();
        h.record(p, &[ev("a", Event::Ran(6))], why, t, 10);
        assert!(!p.join(FILE).exists());
        h.record(p, &[ev("a", Event::Ran(6))], why, t, SAVE_SECS);
        assert!(p.join(FILE).exists());
        std::fs::remove_file(p.join(FILE)).unwrap();
        h.record(p, &[ev("a", Event::Ran(6))], why, t, SAVE_SECS + 6);
        assert!(!p.join(FILE).exists());
        h.record(p, &[ev("a", Event::Drop)], why, t, SAVE_SECS + 12);
        assert!(p.join(FILE).exists());
    }

    #[test]
    fn it_stays_small() {
        let mut s = Store::default();
        for n in 0..400u32 {
            let at = noon(2026, 1, 1) + i64::from(n) * 86_400;
            s.add("a", Event::Ran(3600), Why::Unknown, at);
            s.add("a", Event::Drop, Why::Unknown, at);
            s.add(
                "gone",
                Event::Ran(i64::from(n < 5)),
                Why::Unknown,
                noon(2026, 1, 1),
            );
        }
        let today = day_of(noon(2026, 1, 1) + 399 * 86_400).unwrap();
        s.prune(today);
        assert_eq!(
            s.accounts.len(),
            1,
            "an account not seen for weeks is forgotten"
        );
        let a = &s.accounts["a"];
        assert!(a.days.len() <= KEEP_DAYS as usize + 1 && a.drops.len() <= KEEP_DROPS);
        assert!(serde_json::to_vec(&s).unwrap().len() < 6000);
    }

    #[test]
    fn a_file_it_cannot_read_is_kept_aside() {
        for bad in ["not json", r#"{"version":9,"accounts":{}}"#] {
            let d = tempfile::tempdir().unwrap();
            let p = d.path().join(FILE);
            std::fs::write(&p, bad).unwrap();
            assert!(load(&p).accounts.is_empty());
            let aside = d.path().join("history.json.bad");
            assert_eq!(std::fs::read_to_string(aside).unwrap(), bad);
        }
        // a reason a newer RMI writes is still a drop
        let s = r#"{"version":1,"accounts":{"a":{"drops":[{"at":5,"why":"flood"}]}}}"#;
        let s: Store = serde_json::from_str(s).unwrap();
        assert_eq!(s.accounts["a"].drops[0].why, Why::Unknown);
    }

    #[test]
    fn one_recap_a_week_until_it_is_closed() {
        let mut s = Store::default();
        // Monday 2026-12-14 to Sunday 2026-12-20
        s.add("a", Event::Ran(4 * 3600), Why::Unknown, noon(2026, 12, 14));
        s.add("b", Event::Ran(5 * 3600), Why::Unknown, noon(2026, 12, 20));
        s.add("b", Event::Drop, Why::Unknown, noon(2026, 12, 20));
        s.add("a", Event::Ran(99 * 3600), Why::Unknown, noon(2026, 12, 21));
        assert_eq!(s.recap(date(2026, 12, 20)), None, "the week still runs");
        let r = s.recap(date(2026, 12, 23)).unwrap();
        assert_eq!(
            (r.from, r.sec, r.before),
            (date(2026, 12, 14), 9 * 3600, None)
        );
        let ids: Vec<_> = r.rows.iter().map(|r| (&*r.account_id, r.drops)).collect();
        assert_eq!(ids, [("b", 1), ("a", 0)]);
        s.recap = Some(date(2026, 12, 14));
        assert_eq!(s.recap(date(2026, 12, 27)), None, "closed");
        let next = s.recap(date(2026, 12, 28)).unwrap();
        assert_eq!((next.sec, next.before), (99 * 3600, Some(9 * 3600)));
    }
}
