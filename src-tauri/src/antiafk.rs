//! Anti-AFK: Roblox kicks after 20 idle minutes. Every `antiAfk.everyMin` minutes, once
//! the user has left keyboard and mouse alone for `antiAfk.idleSec` seconds, each
//! running Roblox gets some input (see `Platform::nudge`). Runs with the vault locked too.

use crate::launch::launcher::Host;
use serde_json::Value;
use std::sync::LazyLock;
use tokio::sync::Notify;
use tokio::time::{Duration, Instant};

fn num(s: &Value, p: &str, d: u64) -> u64 {
    s.pointer(p).and_then(Value::as_u64).unwrap_or(d)
}

const RETRY_BACKOFF: Duration = Duration::from_secs(60);
const POLL_ARMED: Duration = Duration::from_secs(2);
const POLL_NO_ROBLOX: Duration = Duration::from_secs(10);
/// Pre-arm lead time before `due_at` so Windows LL input hooks measure at least `idleSec`
/// of continuous user inactivity before the nudge is due, while staying unhooked during cooldown.
const PRE_ARM_PAD: Duration = Duration::from_secs(2);

static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);

/// Wake the anti-AFK task immediately (settings change or Roblox launch).
pub fn wake() {
    WAKE.notify_one();
}

fn read_cfg(s: &Value) -> (bool, u64, u64) {
    let on = |p: &str| s.pointer(p) == Some(&Value::Bool(true));
    (
        // AFK without clicks: the watcher rejoins after the kick instead.
        on("/antiAfk/enabled") && !on("/antiAfk/rejoin"),
        num(s, "/antiAfk/everyMin", 10),
        num(s, "/antiAfk/idleSec", 5),
    )
}

/// Due when enabled, the interval (or zero-nudge retry backoff) passed, and the user has been
/// idle long enough.
fn due_cfg(
    (enabled, every_min, idle_sec): (bool, u64, u64),
    last: Option<Instant>,
    retry_at: Option<Instant>,
    idle_ms: Option<u64>,
    now: Instant,
) -> bool {
    enabled
        && retry_at.is_none_or(|t| now >= t)
        && last.is_none_or(|t| now >= t + Duration::from_secs(every_min * 60))
        && idle_ms.is_some_and(|ms| ms >= idle_sec * 1000)
}

/// How long to wait before calling `idle_ms()` / arming input hooks.
/// `None`: disabled (park until `wake()`). `Some(Duration::ZERO)`: ready to arm/check now.
fn cooldown_wait(
    (enabled, every_min, idle_sec): (bool, u64, u64),
    last: Option<Instant>,
    retry_at: Option<Instant>,
    now: Instant,
) -> Option<Duration> {
    if !enabled {
        return None;
    }
    let next_due = [
        last.map(|t| t + Duration::from_secs(every_min.saturating_mul(60))),
        retry_at,
    ]
    .into_iter()
    .flatten()
    .max();
    let Some(due_at) = next_due else {
        return Some(Duration::ZERO);
    };
    let lead = Duration::from_secs(idle_sec).saturating_add(PRE_ARM_PAD);
    let remaining = due_at.saturating_duration_since(now);
    Some(remaining.saturating_sub(lead))
}

#[cfg(test)]
fn due(s: &Value, last: Option<Instant>, idle_ms: Option<u64>, now: Instant) -> bool {
    due_cfg(read_cfg(s), last, None, idle_ms, now)
}

pub fn spawn(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(run(app, &WAKE));
}

/// The loop, for the app's lifetime. `wake`: `WAKE` (each test brings its own).
async fn run<H: Host>(h: H, wake: &Notify) {
    let mut last = None;
    let mut retry_at = None;
    // A round the user cut short: the clients that had their input, and when the first got it.
    let mut had: Vec<u32> = vec![];
    let mut began = None;
    loop {
        let notified = wake.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        let cfg = {
            let s = h
                .st()
                .settings
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            read_cfg(&s)
        };

        let wait = match cooldown_wait(cfg, last, retry_at, Instant::now()) {
            None => {
                notified.await;
                continue;
            }
            Some(d) if !d.is_zero() => {
                tokio::select! {
                    _ = notified => {}
                    _ = tokio::time::sleep(d) => {}
                }
                continue;
            }
            Some(_) => {
                let h2 = h.clone();
                let (running, front) = tokio::task::spawn_blocking(move || {
                    let p = &h2.st().platform;
                    let running = p.roblox_running() == Some(true);
                    (running, running && p.fullscreen_front())
                })
                .await
                .unwrap_or_default();
                if !running {
                    // No Roblox running: avoid arming Windows LL input hooks and back off
                    // process snapshots until a launch or settings change wakes us.
                    POLL_NO_ROBLOX
                } else if front {
                    // Nobody is nudged while a game is played, so no hooks in its input either.
                    retry_at = Some(Instant::now() + RETRY_BACKOFF);
                    continue;
                } else {
                    let h2 = h.clone();
                    let idle = tokio::task::spawn_blocking(move || h2.st().platform.idle_ms())
                        .await
                        .ok()
                        .flatten();
                    if due_cfg(cfg, last, retry_at, idle, Instant::now()) {
                        let (h2, mut skip) = (h.clone(), had.clone());
                        skip.extend(h.st().watcher.checking_pids());
                        let (done, left) =
                            tokio::task::spawn_blocking(move || h2.st().platform.nudge(&skip))
                                .await
                                .unwrap_or_default();
                        log::info!("anti-AFK: nudged {} client(s)", done.len());
                        if !done.is_empty() {
                            began.get_or_insert_with(Instant::now);
                            had.extend(done);
                        }
                        if left || had.is_empty() {
                            // Deferred (a fullscreen game in front), or the user came back
                            // halfway: the ones left get theirs in 60 s, not a full everyMin
                            // later, which would be past Roblox's 20-min kick.
                            retry_at = Some(Instant::now() + RETRY_BACKOFF);
                        } else {
                            had.clear();
                            last = began.take();
                            retry_at = None;
                        }
                        continue;
                    }
                    POLL_ARMED
                }
            }
        };

        tokio::select! {
            _ = notified => {}
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn due_needs_enabled_interval_and_idle() {
        let on = json!({"antiAfk": {"enabled": true, "everyMin": 10, "idleSec": 5}});
        let now = Instant::now();
        assert!(due(&on, None, Some(5000), now));
        assert!(!due(&on, None, Some(4999), now), "user active");
        assert!(!due(&on, None, None, now), "idle unknown");
        assert!(!due(
            &json!({"antiAfk": {"enabled": false}}),
            None,
            Some(9e6 as u64),
            now
        ));
        let ago = |m: u64| now.checked_sub(Duration::from_secs(m * 60));
        assert!(!due(&on, ago(9), Some(9000), now), "too soon");
        if let Some(t) = ago(10) {
            assert!(due(&on, Some(t), Some(9000), now));
        }
    }

    #[test]
    fn due_defaults_and_strict_enabled() {
        let now = Instant::now();
        // missing or wrong-typed keys fall back to 10 min / 5 s
        let bare = json!({"antiAfk": {"enabled": true, "everyMin": "5"}});
        assert!(due(&bare, None, Some(5000), now));
        assert!(!due(&bare, None, Some(4999), now));
        if let Some(t) = now.checked_sub(Duration::from_secs(9 * 60)) {
            assert!(!due(&bare, Some(t), Some(9000), now), "default is 10 min");
        }
        // only a real `true` enables
        assert!(!due(
            &json!({"antiAfk": {"enabled": "true"}}),
            None,
            Some(9000),
            now
        ));
    }

    #[test]
    fn cooldown_wait_parks_when_off_and_leaves_pre_arm_window() {
        let now = Instant::now();
        assert_eq!(cooldown_wait((false, 10, 5), None, None, now), None);
        assert_eq!(
            cooldown_wait((true, 10, 5), None, None, now),
            Some(Duration::ZERO)
        );
        // Right after nudge: 10 min (600 s) minus 5 s idle minus 2 s pad = 593 s sleep without hooks.
        assert_eq!(
            cooldown_wait((true, 10, 5), Some(now), None, now),
            Some(Duration::from_secs(593))
        );
        // Inside the pre-arm window (5 s left <= 7 s lead): arm immediately.
        assert_eq!(
            cooldown_wait((true, 10, 5), None, Some(now + Duration::from_secs(5)), now),
            Some(Duration::ZERO)
        );
        // Retry backoff (60 s) with 5 s idle -> sleeps 53 s before arming.
        assert_eq!(
            cooldown_wait((true, 10, 5), None, Some(now + RETRY_BACKOFF), now),
            Some(Duration::from_secs(53))
        );
    }

    // ---- The loop on a paused clock ----------------------------------------------------

    use crate::automation::backend::tests::{host_with, TH};
    use crate::platform::{Capabilities, Platform, RobloxInstall};
    use std::sync::{Arc, Mutex};

    /// One running Roblox and a user, on the test's clock.
    #[derive(Default)]
    struct Sim {
        running: bool,
        /// Hands on the keyboard without a break until then.
        busy_until: Option<Instant>,
        /// `nudge` is refused (a fullscreen game came to the front since).
        refuse: bool,
        /// A fullscreen game is in front.
        game: bool,
        /// Clients running (0 = one), and how many a round reaches before the user is back.
        clients: u32,
        reach: Option<usize>,
        got: Vec<(u32, Instant)>,
        /// Input is only seen since the hooks went in; they go once nobody asks for 30 s.
        hooked: Option<Instant>,
        asked: Vec<Instant>,
        snapshots: usize,
        tries: Vec<Instant>,
        nudged: Vec<Instant>,
        on_nudge: Option<Box<dyn FnOnce() + Send>>,
    }
    #[derive(Clone, Default)]
    struct Plat(Arc<Mutex<Sim>>);
    impl Plat {
        fn sim(&self) -> std::sync::MutexGuard<'_, Sim> {
            self.0.lock().unwrap()
        }
    }
    impl Platform for Plat {
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        fn roblox_install(&self) -> Option<RobloxInstall> {
            None
        }
        fn open_uri(&self, _: &str) -> std::io::Result<()> {
            panic!("no real launches in tests")
        }
        fn roblox_running(&self) -> Option<bool> {
            let mut s = self.sim();
            s.snapshots += 1;
            Some(s.running)
        }
        fn fullscreen_front(&self) -> bool {
            self.sim().game
        }
        fn idle_ms(&self) -> Option<u64> {
            let (mut s, now) = (self.sim(), Instant::now());
            if s.asked
                .last()
                .is_none_or(|t| now - *t > Duration::from_secs(30))
            {
                s.hooked = Some(now);
            }
            s.asked.push(now);
            let input = s.busy_until.map(|t| t.min(now));
            let since = input.max(s.hooked)?;
            Some((now - since).as_millis() as u64)
        }
        fn nudge(&self, skip: &[u32]) -> (Vec<u32>, bool) {
            let mut s = self.sim();
            let now = Instant::now();
            s.tries.push(now);
            if let Some(f) = s.on_nudge.take() {
                f();
            }
            if s.refuse {
                return (vec![], true);
            }
            s.nudged.push(now);
            let mut pids: Vec<u32> = (0..s.clients.max(1))
                .filter(|p| !skip.contains(p))
                .collect();
            let all = pids.len();
            pids.truncate(s.reach.unwrap_or(all));
            s.got.extend(pids.iter().map(|p| (*p, now)));
            let left = pids.len() < all;
            (pids, left)
        }
    }

    const MIN: u64 = 60;

    async fn secs(n: u64) {
        tokio::time::sleep(Duration::from_secs(n)).await;
    }

    fn set(h: &TH, ptr: &str, v: Value) {
        *h.0.settings.lock().unwrap().pointer_mut(ptr).unwrap() = v;
    }

    /// The loop on a host with one running client; anti-AFK at 10 min / 5 s, on or off.
    fn start(dir: &std::path::Path, on: bool) -> (TH, Plat, Arc<Notify>) {
        let p = Plat::default();
        p.sim().running = true;
        let h = host_with(dir, Box::new(p.clone()));
        set(&h, "/antiAfk/enabled", json!(on));
        let w = Arc::new(Notify::new());
        let (h2, w2) = (h.clone(), w.clone());
        tokio::spawn(async move { run(h2, &w2).await });
        (h, p, w)
    }

    /// Seconds between one nudge and the next.
    fn gaps(p: &Plat) -> Vec<u64> {
        let s = p.sim();
        s.nudged
            .windows(2)
            .map(|w| (w[1] - w[0]).as_secs())
            .collect()
    }

    /// Five hours of cycles: every gap just past `everyMin`, far from Roblox's 20 min, and
    /// the input hooks asked for only right before each nudge.
    #[tokio::test(start_paused = true)]
    async fn every_cycle_nudges_just_past_the_interval() {
        let d = tempfile::tempdir().unwrap();
        let (_h, p, _w) = start(d.path(), true);
        secs(5 * 60 * MIN).await;
        let g = gaps(&p);
        assert!(g.len() >= 28, "{} gaps", g.len());
        assert!(g.iter().all(|s| (600..=604).contains(s)), "{g:?}");
        let s = p.sim();
        assert!(
            s.asked.len() <= s.nudged.len() * 8,
            "hooks stay off between"
        );
    }

    /// Hands on the keyboard when it is due: the nudge waits for them, then comes at once,
    /// and the next ones keep their interval.
    #[tokio::test(start_paused = true)]
    async fn input_delays_a_nudge_and_never_loses_it() {
        let d = tempfile::tempdir().unwrap();
        let (_h, p, _w) = start(d.path(), true);
        secs(MIN).await;
        assert_eq!(p.sim().nudged.len(), 1);
        for busy_min in [12, 15, 11, 14] {
            let until = Instant::now() + Duration::from_secs(busy_min * MIN);
            p.sim().busy_until = Some(until);
            let n = p.sim().nudged.len();
            secs(busy_min * MIN).await;
            assert_eq!(p.sim().nudged.len(), n, "never under the user's hands");
            secs(10).await;
            assert_eq!(p.sim().nudged.len(), n + 1);
            let late = (p.sim().nudged[n] - until).as_secs();
            assert!(late <= 5 + POLL_ARMED.as_secs(), "{late} s after the input");
        }
        assert!(gaps(&p).iter().all(|s| *s < 17 * MIN), "{:?}", gaps(&p));
    }

    /// While the user plays a fullscreen game nothing hooks into its mouse and keys, and the
    /// nudge comes within a minute after it.
    #[tokio::test(start_paused = true)]
    async fn a_fullscreen_game_keeps_its_input_to_itself() {
        let d = tempfile::tempdir().unwrap();
        let (_h, p, _w) = start(d.path(), true);
        secs(MIN).await;
        assert_eq!(p.sim().nudged.len(), 1);
        p.sim().game = true;
        let asked = p.sim().asked.len();
        let looks = p.sim().snapshots;
        secs(16 * MIN).await;
        assert_eq!(p.sim().asked.len(), asked);
        assert!(p.sim().snapshots - looks <= 9, "one look a minute");
        p.sim().game = false;
        secs(MIN + 5).await;
        assert_eq!(p.sim().nudged.len(), 2);
    }

    /// A refused nudge is tried again every 60 s, not a whole interval later.
    #[tokio::test(start_paused = true)]
    async fn refused_nudge_is_retried_every_minute() {
        let d = tempfile::tempdir().unwrap();
        let (_h, p, _w) = start(d.path(), true);
        secs(MIN).await;
        p.sim().refuse = true;
        secs(14 * MIN).await;
        assert_eq!(p.sim().nudged.len(), 1);
        let tries = p.sim().tries[1..].to_vec();
        assert!(tries.len() >= 4, "{} tries", tries.len());
        for w in tries.windows(2) {
            assert!((60..=63).contains(&(w[1] - w[0]).as_secs()));
        }
        p.sim().refuse = false;
        secs(MIN + 5).await;
        assert_eq!(p.sim().nudged.len(), 2);
        assert!(gaps(&p)[0] < 17 * MIN, "{:?}", gaps(&p));
        secs(11 * MIN).await;
        assert!((600..=604).contains(&gaps(&p)[1]), "{:?}", gaps(&p));
    }

    /// The user comes back halfway through every round: the clients not reached yet get theirs a
    /// minute later, not a whole interval later (20 idle minutes is Roblox's kick).
    #[tokio::test(start_paused = true)]
    async fn a_round_cut_short_goes_on_with_the_clients_left() {
        let d = tempfile::tempdir().unwrap();
        let (_h, p, _w) = start(d.path(), true);
        {
            let mut s = p.sim();
            s.clients = 5;
            s.reach = Some(2);
        }
        secs(3 * 60 * MIN).await;
        let s = p.sim();
        for c in 0..5 {
            let at: Vec<Instant> = s.got.iter().filter(|g| g.0 == c).map(|g| g.1).collect();
            assert!(at.len() >= 17, "client {c}: {} nudges", at.len());
            for w in at.windows(2) {
                let gap = (w[1] - w[0]).as_secs();
                assert!((600..=604).contains(&gap), "client {c}: {gap} s");
            }
        }
    }

    /// A click of ours must never land on Roblox's bot check: that client is left out, the
    /// others get theirs on time.
    #[tokio::test(start_paused = true)]
    async fn a_client_at_the_bot_check_gets_no_input() {
        let d = tempfile::tempdir().unwrap();
        let (h, p, _w) = start(d.path(), true);
        p.sim().clients = 3;
        h.0.watcher.fake_client("a", true, false); // pid 1
        secs(11 * MIN).await;
        let got: Vec<u32> = p.sim().got.iter().map(|g| g.0).collect();
        assert_eq!(got, [0, 2, 0, 2]);
    }

    /// Off: parked, nothing is even looked at. On again: back at once, however long it was.
    #[tokio::test(start_paused = true)]
    async fn parks_while_off_and_comes_back_when_turned_on() {
        let d = tempfile::tempdir().unwrap();
        let (h, p, w) = start(d.path(), false);
        for round in 1..=3 {
            let before = p.sim().snapshots;
            secs(3 * 60 * MIN).await;
            assert_eq!(p.sim().snapshots, before, "parked");
            set(&h, "/antiAfk/enabled", json!(true));
            w.notify_one();
            secs(10).await;
            assert_eq!(p.sim().nudged.len(), round * 2 - 1);
            secs(10 * MIN).await; // asleep until the next one, which comes
            assert_eq!(p.sim().nudged.len(), round * 2);
            secs(MIN).await; // asleep again when it goes off
            set(&h, "/antiAfk/enabled", json!(false));
            w.notify_one();
        }
    }

    /// No Roblox: no hooks. A launch wakes it; one started outside RMI is found in 10 s.
    #[tokio::test(start_paused = true)]
    async fn launch_is_picked_up_with_and_without_a_wake() {
        let d = tempfile::tempdir().unwrap();
        let (_h, p, w) = start(d.path(), true);
        p.sim().running = false;
        secs(60 * MIN).await;
        assert!(p.sim().asked.len() <= 1, "no hooks without Roblox");
        p.sim().running = true;
        w.notify_one();
        secs(8).await;
        assert_eq!(p.sim().nudged.len(), 1, "woken by the launch");
        p.sim().running = false; // exits while the loop sleeps
        secs(60 * MIN).await;
        assert_eq!(p.sim().nudged.len(), 1);
        p.sim().running = true;
        secs(10 + 8).await;
        assert_eq!(p.sim().nudged.len(), 2, "found by the slow poll");
    }

    /// A wake that lands while the loop is busy nudging (not waiting yet) still counts.
    #[tokio::test(start_paused = true)]
    async fn wake_during_a_nudge_is_not_lost() {
        let d = tempfile::tempdir().unwrap();
        let (h, p, w) = start(d.path(), true);
        let (h2, w2) = (h.clone(), w.clone());
        p.sim().on_nudge = Some(Box::new(move || {
            set(&h2, "/antiAfk/enabled", json!(false));
            w2.notify_one();
        }));
        secs(30 * MIN).await;
        assert_eq!(p.sim().nudged.len(), 1, "off took effect");
        let (h2, w2) = (h.clone(), w.clone());
        p.sim().on_nudge = Some(Box::new(move || {
            set(&h2, "/antiAfk/everyMin", json!(1));
            w2.notify_one();
        }));
        set(&h, "/antiAfk/enabled", json!(true));
        w.notify_one();
        secs(10).await;
        assert_eq!(p.sim().nudged.len(), 2);
        secs(64).await;
        assert_eq!(p.sim().nudged.len(), 3, "the new interval, not 10 min");
    }

    /// Needs no vault: a lock and unlock in the middle change nothing.
    #[tokio::test(start_paused = true)]
    async fn keeps_going_while_the_vault_is_locked() {
        let d = tempfile::tempdir().unwrap();
        let (h, p, _w) = start(d.path(), true);
        secs(15 * MIN).await;
        let v = h.0.vault.lock().unwrap().take();
        secs(60 * MIN).await;
        *h.0.vault.lock().unwrap() = v;
        secs(60 * MIN).await;
        let g = gaps(&p);
        assert!(g.len() >= 12, "{} gaps", g.len());
        assert!(g.iter().all(|s| (600..=604).contains(s)), "{g:?}");
    }
}
