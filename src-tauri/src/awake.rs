//! `client.keepAwake` (macOS): the Mac stays awake while a game runs. Asleep, every account loses
//! its game. The screen still turns off. With the lid shut macOS allows it on the charger only.

use core_foundation::base::TCFType;
use core_foundation::string::{CFString, CFStringRef};
use std::sync::PoisonError;
use std::time::{Duration, Instant};
use tauri::Manager;

/// How often it looks for games.
const EVERY: Duration = Duration::from_secs(15);
/// It stays awake this long without a game: one that crashed is about to come back.
const GAP: Duration = Duration::from_secs(180);

/// The setting changed: look right away.
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub fn wake() {
    WAKE.notify_one();
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithName(
        kind: CFStringRef,
        level: u32,
        name: CFStringRef,
        id: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

/// The Mac can't fall asleep while this lives. macOS drops it with the process.
struct Awake(Vec<u32>);

impl Awake {
    fn new() -> Self {
        // the second is the one for a shut lid
        let kinds = ["PreventUserIdleSystemSleep", "PreventSystemSleep"];
        let held = kinds.iter().filter_map(|kind| {
            let (kind, name) = (CFString::new(kind), CFString::new("RMI: a game is running"));
            let mut id = 0;
            // SAFETY: both strings outlive the call; 255 is kIOPMAssertionLevelOn.
            let r = unsafe {
                IOPMAssertionCreateWithName(
                    kind.as_concrete_TypeRef(),
                    255,
                    name.as_concrete_TypeRef(),
                    &mut id,
                )
            };
            if r != 0 {
                log::warn!("keeping the Mac awake failed: {r:#x}");
            }
            (r == 0).then_some(id)
        });
        Self(held.collect())
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        for id in &self.0 {
            // SAFETY: an id from `new`, released once.
            unsafe { IOPMAssertionRelease(*id) };
        }
    }
}

/// Stay awake at `now`? `busy`: a game runs or comes back, `None` = could not look. `last`: when
/// one was last seen.
fn stay(busy: Option<bool>, last: &mut Option<Instant>, now: Instant) -> bool {
    if busy == Some(true) {
        *last = Some(now);
    }
    last.is_some_and(|t| now.duration_since(t) < GAP)
}

/// Runs for the app's lifetime; no wakeups while the setting is off.
pub fn spawn(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let (mut held, mut last) = (None, None);
        loop {
            let on = app
                .state::<crate::AppState>()
                .settings
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pointer("/client/keepAwake")
                == Some(&serde_json::Value::Bool(true));
            if !on {
                (held, last) = (None, None);
                WAKE.notified().await;
                continue;
            }
            let look = || {
                if crate::watcher::Rejoining::any() {
                    return Some(true);
                }
                crate::platform::macos::in_game()
            };
            let busy = tauri::async_runtime::spawn_blocking(look).await;
            let stay = stay(busy.unwrap_or_default(), &mut last, Instant::now());
            if stay != held.is_some() {
                log::info!("the Mac {} fall asleep", if stay { "can't" } else { "may" });
                held = stay.then(Awake::new);
            }
            let _ = tokio::time::timeout(EVERY, WAKE.notified()).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stays_awake_from_the_first_game_until_well_after_the_last() {
        let (t, mut last) = (Instant::now(), None);
        let at = |s| t + Duration::from_secs(s);
        assert!(!stay(Some(false), &mut last, at(0)));
        assert!(!stay(None, &mut last, at(0)), "could not look");
        assert!(stay(Some(true), &mut last, at(15)));
        assert!(stay(Some(false), &mut last, at(30)), "it may come back");
        assert!(stay(None, &mut last, at(45)));
        assert!(stay(Some(true), &mut last, at(180)), "it did");
        assert!(stay(Some(false), &mut last, at(359)));
        assert!(!stay(Some(false), &mut last, at(360)));
    }
}
