//! `GET /v1/status` and `POST /v1/accounts/{name}/restart`: what every account does right now,
//! as the watcher sees it, and a fresh start of one that hangs.

use super::protocol::ApiError;
use super::ApiResult;
use crate::accounts::{self, PresenceState};
use crate::commands::guard;
use crate::launch::launcher::{start_batch_how, Host, How};
use crate::launch::resolve::cached_place;
use crate::watcher::live::State;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::PoisonError;

#[derive(Serialize)]
struct Row {
    name: String,
    alias: Option<String>,
    state: State,
    game: Option<String>,
    /// In that state since (unix ms), if known.
    since: Option<i64>,
    /// Why it dropped, in plain words.
    reason: Option<&'static str>,
}

/// Blocking: with the watcher off it walks the process list.
pub fn status<H: Host>(h: &H) -> ApiResult<Value> {
    let st = h.st();
    let accs = guard(&st.vault).as_ref().map(|v| {
        let a = v.payload().accounts.iter();
        a.map(|a| {
            let name = (a.username.clone(), a.alias.clone());
            (a.id.clone(), a.tracker_id.clone(), name)
        })
        .collect::<Vec<_>>()
    });
    let Some(accs) = accs else {
        return Ok(json!({ "vaultLocked": true, "accounts": [] }));
    };
    let live = st.watcher.live();
    // The watcher is off: all there is to know is which clients run.
    let running = if live.is_none() {
        let trackers: Vec<String> = accs.iter().map(|a| a.1.clone()).collect();
        st.platform.tracked_clients(&trackers).ok_or_else(|| {
            ApiError::new(503, "busy", "Could not read the running clients; try again")
        })?
    } else {
        Vec::new()
    };
    let games = st.accounts.presence.lock();
    let games = games.unwrap_or_else(PoisonError::into_inner).clone();
    let rows: Vec<Row> = accs
        .into_iter()
        .map(|(id, tracker, (name, alias))| {
            let seen = live.as_ref().and_then(|l| l.get(&id));
            let client = running.iter().find(|(_, t)| *t == tracker).map(|c| c.0);
            let (mut state, mut since) = match (seen, client) {
                (Some(l), _) => (l.state, Some(l.since)),
                (None, Some(pid)) => (State::Playing, crate::watcher::start_ms(pid)),
                (None, None) => (State::Off, None),
            };
            // A launch waits its turn or its client is not up yet.
            if state < State::Starting && st.automation.own_running(&id) {
                (state, since) = (State::Starting, None);
            }
            let reason = seen.filter(|_| state == State::Dropped);
            let game = (state == State::Playing).then(|| {
                let p = games.get(&id).filter(|p| p.state == PresenceState::InGame);
                p.and_then(|p| p.game_name.clone())
                    .or_else(|| Some(cached_place(st.watcher.last_place(&id)?)?.name))
            });
            Row {
                name,
                alias,
                state,
                game: game.flatten(),
                since,
                reason: reason.and_then(|l| l.why).map(|w| w.text()),
            }
        })
        .collect();
    Ok(json!({ "vaultLocked": false, "accounts": rows }))
}

/// Starts account `name` again where it was. Its old client closes only once the new one is
/// about to open, so a launch Roblox refuses leaves it as it was.
pub async fn restart<H: Host>(h: &H, name: &str) -> ApiResult<()> {
    let st = h.st();
    let (id, target, private) = {
        let g = guard(&st.vault);
        let p = g.as_ref().ok_or_else(super::backend::locked)?.payload();
        let a = p
            .accounts
            .iter()
            .find(|a| a.username.eq_ignore_ascii_case(name.trim()))
            .ok_or_else(|| super::no_account(name))?;
        let t = accounts::target_for(p, a).map(|t| t.private_link.is_some());
        (a.id.clone(), t, a.last_private.clone())
    };
    if st.automation.own_running(&id) {
        return Err(ApiError::new(409, "busy", "This account is starting"));
    }
    let presence = {
        let g = st.accounts.presence.lock();
        let g = g.unwrap_or_else(PoisonError::into_inner);
        let p = g.get(&id).filter(|p| p.state == PresenceState::InGame);
        p.and_then(|p| Some((p.place_id?, p.job_id.clone())))
    };
    let back = match private {
        Some(link) => Some(crate::launch::private::bar(link)),
        None => st.watcher.restart_bar(&id, target, presence),
    };
    let Some((bar, all)) = back else {
        return Err(ApiError::new(
            409,
            "no_game",
            "No game to go back to. Launch it first",
        ));
    };
    let how = How {
        replace: true,
        ..Default::default()
    };
    let h2 = h.clone();
    tokio::task::spawn_blocking(move || {
        start_batch_how(&h2, vec![id], bar, all, how, HashMap::new())
    })
    .await
    .map_err(|e| ApiError::new(500, "internal", e.to_string()))?
    .map(|_| ())
    .map_err(super::backend::cmd_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::backend::tests::{host, host_with};
    use crate::platform::{Capabilities, Platform, RobloxInstall};

    #[tokio::test]
    async fn status_says_what_each_account_does() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path());
        h.0.watcher.fake_live("A", State::Dropped, Some((5, "job")));
        let s = status(&h).unwrap();
        assert_eq!(
            s,
            json!({ "vaultLocked": false, "accounts": [
                { "name": "Alice", "alias": null, "state": "dropped", "game": null,
                  "since": 5000, "reason": "lost the connection" },
                { "name": "bob", "alias": null, "state": "off", "game": null,
                  "since": null, "reason": null }
            ]})
        );
        // its rejoin runs
        h.0.automation.own_begin(&["A".into()]);
        let s = status(&h).unwrap();
        assert_eq!(s["accounts"][0]["state"], "starting");
        assert_eq!(s["accounts"][0]["reason"], Value::Null);
        h.0.watcher.fake_live("A", State::Playing, None);
        let p = accounts::Presence {
            state: PresenceState::InGame,
            place_id: Some(5),
            universe_id: None,
            game_name: Some("Doors".into()),
            job_id: None,
            updated_at: String::new(),
        };
        h.0.accounts.presence.lock().unwrap().insert("A".into(), p);
        let s = status(&h).unwrap();
        let a = &s["accounts"][0];
        assert_eq!(
            (&a["state"], &a["game"]),
            (&json!("playing"), &json!("Doors"))
        );
        *h.0.vault.lock().unwrap() = None;
        assert_eq!(
            status(&h).unwrap(),
            json!({ "vaultLocked": true, "accounts": [] }),
            "no names while locked"
        );
    }

    /// The watcher is off: a running client is all there is to tell.
    #[test]
    fn status_without_the_watcher_lists_running_clients() {
        struct One(bool);
        impl Platform for One {
            fn capabilities(&self) -> Capabilities {
                Capabilities::default()
            }
            fn roblox_install(&self) -> Option<RobloxInstall> {
                None
            }
            fn open_uri(&self, _: &str) -> std::io::Result<()> {
                Ok(())
            }
            fn tracked_clients(&self, t: &[String]) -> Option<Vec<(u32, String)>> {
                self.0.then(|| vec![(0, t[1].clone())])
            }
        }
        let d = tempfile::tempdir().unwrap();
        let s = status(&host_with(d.path(), Box::new(One(true)))).unwrap();
        assert_eq!(s["accounts"][0]["state"], "off");
        assert_eq!(s["accounts"][1]["state"], "playing");
        let e = status(&host_with(&d.path().join("b"), Box::new(One(false)))).unwrap_err();
        assert_eq!(e.status, 503, "unreadable is not off");
    }

    #[tokio::test]
    async fn a_restart_is_refused_where_it_could_do_harm() {
        let d = tempfile::tempdir().unwrap();
        let h = host(d.path());
        let code = |r: ApiResult<()>| r.map_err(|e| (e.status, e.code)).unwrap_err();
        assert_eq!(code(restart(&h, "nobody").await).0, 404);
        assert_eq!(code(restart(&h, "alice").await), (409, "no_game"));
        h.0.watcher.fake_live("A", State::Playing, Some((5, "job")));
        h.0.automation.own_begin(&["A".into()]);
        assert_eq!(code(restart(&h, "alice").await), (409, "busy"));
        h.0.automation
            .own_end(&["A".into()], tokio::time::Instant::now());
        h.0.watcher.fake_client("A", true, false);
        assert_eq!(code(restart(&h, "alice").await), (409, "bot_check"));
        *h.0.vault.lock().unwrap() = None;
        assert_eq!(code(restart(&h, "alice").await).0, 423);
    }
}
