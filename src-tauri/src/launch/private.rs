//! Private servers: the links accounts were launched with. They stay in the vault, because
//! whoever has such a link gets in. The Play bar offers them again, and a rejoin goes back to the
//! one its account came from.

use super::dest::{parse_destination, Destination};
use super::recents::{self, Recent};
use super::resolve::{cached_place, place_info, Bar};
use super::uri::{JoinRequest, PrivateCode};
use crate::accounts::cmds::mutate;
use crate::commands::{blocking, with_vault, CmdResult, Gen};
use crate::vault::model::VaultPayload;
use serde::{Deserialize, Serialize};
use tauri::Manager;

/// How many links are kept.
const MAX: usize = 8;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PrivateServer {
    pub link: String,
    pub place_id: u64,
    /// Last launch to it (ISO-8601).
    pub last_played_at: String,
}

/// The link of the private server `req` joins. Share links end up here too: this one needs no
/// lookup at the next launch.
pub fn link_of(req: &JoinRequest) -> Option<String> {
    match req {
        JoinRequest::Private {
            place_id,
            code: PrivateCode::Link(c),
        } => {
            let c: String = url::form_urlencoded::byte_serialize(c.as_bytes()).collect();
            Some(format!(
                "https://www.roblox.com/games/{place_id}?privateServerLinkCode={c}"
            ))
        }
        _ => None,
    }
}

/// Account `id` was launched at `at`, to the private server `link` or somewhere else.
pub fn launched(p: &mut VaultPayload, id: &str, at: &str, link: Option<String>) {
    let Some(a) = p.accounts.iter_mut().find(|a| a.id == id) else {
        return;
    };
    a.last_launched_at = Some(at.to_owned());
    a.last_private.clone_from(&link);
    let Some(link) = link else { return };
    let Some(Destination::Private { place_id, .. }) = parse_destination(&link) else {
        return;
    };
    p.private_servers.retain(|s| s.link != link);
    p.private_servers.insert(
        0,
        PrivateServer {
            link,
            place_id,
            last_played_at: at.to_owned(),
        },
    );
    p.private_servers.truncate(MAX);
}

/// Takes the link out of the list. Accounts that play there still rejoin.
pub fn forget(p: &mut VaultPayload, link: &str) {
    p.private_servers.retain(|s| s.link != link);
}

/// The way back to a private server, whatever destination is saved.
pub fn bar(link: String) -> (Bar, bool) {
    let bar = Bar {
        destination: link,
        ..Default::default()
    };
    (bar, true)
}

/// A `PrivateServer` with the name of its game, if one is known.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivateServerView {
    #[serde(flatten)]
    server: PrivateServer,
    name: Option<String>,
}

/// Newest first.
#[tauri::command]
pub async fn private_servers_list(app: tauri::AppHandle) -> CmdResult<Vec<PrivateServerView>> {
    let mut list = blocking(&app, |st| {
        let list = with_vault(&st.vault, |v| Ok(v.payload().private_servers.clone()))?;
        if list.is_empty() {
            return Ok(vec![]);
        }
        let played = recents::read_key::<Recent>(&super::launcher::library(st), "recents");
        let played = played.unwrap_or_default(); // only for the names
        let view = |server: PrivateServer| {
            let r = played.iter().find(|r| r.place_id == server.place_id);
            let name = r.map(|r| r.name.clone());
            PrivateServerView {
                name: name.or_else(|| Some(cached_place(server.place_id)?.name)),
                server,
            }
        };
        CmdResult::Ok(list.into_iter().map(view).collect())
    })
    .await?;
    let st = app.state::<crate::AppState>();
    let ask = list.iter_mut().filter(|s| s.name.is_none()).map(|s| async {
        let p = place_info(&st.roblox, s.server.place_id).await;
        s.name = p.ok().map(|p| p.name);
    });
    futures_util::future::join_all(ask).await;
    Ok(list)
}

#[tauri::command]
pub async fn private_server_forget(app: tauri::AppHandle, link: String) -> CmdResult<()> {
    blocking(&app, move |st| {
        mutate(st, Gen::now(&st.lock_gen), |p| {
            forget(p, &link);
            Ok(())
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::Account;

    fn private(place_id: u64, code: &str) -> JoinRequest {
        let code = PrivateCode::Link(code.into());
        JoinRequest::Private { place_id, code }
    }

    #[test]
    fn a_link_leads_back_to_the_same_server() {
        let link = link_of(&private(5, "a b&c=d")).unwrap();
        assert_eq!(
            parse_destination(&link),
            Some(Destination::Private {
                place_id: 5,
                link_code: "a b&c=d".into()
            })
        );
        assert_eq!(link_of(&JoinRequest::Place { place_id: 5 }), None);
        let code = PrivateCode::Access("x".into());
        assert_eq!(link_of(&JoinRequest::Private { place_id: 5, code }), None);
    }

    #[test]
    fn the_newest_links_are_kept_once() {
        let mut p = VaultPayload::default();
        p.accounts.push(Account {
            id: "a".into(),
            ..Default::default()
        });
        let link = |n: u64| link_of(&private(n, "c"));
        for n in 1..=10 {
            launched(&mut p, "a", "t1", link(n));
        }
        launched(&mut p, "a", "t2", link(9));
        let places = |p: &VaultPayload| -> Vec<u64> {
            p.private_servers.iter().map(|s| s.place_id).collect()
        };
        assert_eq!(places(&p), [9, 10, 8, 7, 6, 5, 4, 3]);
        assert_eq!(p.private_servers[0].last_played_at, "t2");
        assert_eq!(p.accounts[0].last_private, link(9));
        forget(&mut p, &link(9).unwrap());
        assert_eq!(places(&p), [10, 8, 7, 6, 5, 4, 3]);
        assert_eq!(p.accounts[0].last_private, link(9), "it still rejoins");
        launched(&mut p, "a", "t3", None);
        assert_eq!(p.accounts[0].last_private, None, "it went elsewhere");
        assert_eq!(p.accounts[0].last_launched_at.as_deref(), Some("t3"));
        assert_eq!(places(&p).len(), 7);
        launched(&mut p, "gone", "t4", link(1));
        assert_eq!(places(&p).len(), 7, "no such account");
    }
}
