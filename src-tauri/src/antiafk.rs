//! Anti-AFK: Roblox kicks after 20 idle minutes. Every `antiAfk.everyMin` minutes, once
//! the user has left keyboard and mouse alone for `antiAfk.idleSec` seconds, each
//! running Roblox gets some input (see `Platform::nudge`). Runs with the vault locked too.

use crate::AppState;
use serde_json::Value;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use tauri::Manager;
use tokio::sync::Notify;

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
    (
        s.pointer("/antiAfk/enabled").and_then(Value::as_bool) == Some(true),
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
    tauri::async_runtime::spawn(async move {
        let mut last = None;
        let mut retry_at = None;
        loop {
            let notified = WAKE.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let cfg = {
                let st = app.state::<AppState>();
                let s = st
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
                    let h = app.clone();
                    let running = tauri::async_runtime::spawn_blocking(move || {
                        h.state::<AppState>().platform.roblox_running() == Some(true)
                    })
                    .await
                    .unwrap_or(false);
                    if !running {
                        // No Roblox running: avoid arming Windows LL input hooks and back off
                        // process snapshots until a launch or settings change wakes us.
                        POLL_NO_ROBLOX
                    } else {
                        let h = app.clone();
                        let idle = tauri::async_runtime::spawn_blocking(move || {
                            h.state::<AppState>().platform.idle_ms()
                        })
                        .await
                        .ok()
                        .flatten();
                        if due_cfg(cfg, last, retry_at, idle, Instant::now()) {
                            let h = app.clone();
                            let n = tauri::async_runtime::spawn_blocking(move || {
                                h.state::<AppState>().platform.nudge()
                            })
                            .await
                            .unwrap_or(0);
                            log::info!("anti-AFK: nudged {n} client(s)");
                            if n > 0 {
                                last = Some(Instant::now());
                                retry_at = None;
                            } else {
                                // Deferred (e.g. fullscreen game in front): retry in 60 s instead
                                // of burning a full everyMin cycle and risking Roblox's 20-min kick.
                                retry_at = Some(Instant::now() + RETRY_BACKOFF);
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
    });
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
}
