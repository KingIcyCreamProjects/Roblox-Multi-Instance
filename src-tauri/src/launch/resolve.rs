//! Play-bar destination → preview chip (`destination_resolve`) and → `JoinRequest` (launcher).

use super::dest::{parse_destination, parse_server, Destination, ServerTarget, ShareKind};
use super::recents::Recent;
use super::uri::{JoinRequest, PrivateCode};
use crate::accounts::Presence;
use crate::roblox::{
    api::{games, presence, servers, thumbnails, users},
    RobloxClient, RobloxError, Secret,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

pub(crate) const TTL: Duration = Duration::from_secs(600);
const SHARE_TTL: Duration = Duration::from_secs(30);
const FOLLOW_TTL: Duration = Duration::from_secs(60);
const SCAN_TTL: Duration = Duration::from_secs(30);
const CACHE_MAX: usize = 512;
pub const SHARE_FAILED: &str = "Couldn't resolve this share link";

#[derive(Debug, PartialEq)]
pub enum ResolveError {
    Unauthorized,
    Message(String),
}

impl ResolveError {
    pub fn into_message(self) -> String {
        match self {
            Self::Unauthorized => "Session expired. Sign in again.".into(),
            Self::Message(m) => m,
        }
    }
}

impl From<String> for ResolveError {
    fn from(s: String) -> Self {
        Self::Message(s)
    }
}

impl From<&str> for ResolveError {
    fn from(s: &str) -> Self {
        Self::Message(s.into())
    }
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Any,
    Specific,
    Random,
    Smallest,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Bar {
    pub destination: String,
    pub server: String,
    pub mode: Mode,
    /// Explicit opt-in (the Play bar): an empty bar opens Roblox on its home screen.
    /// Automation and auto-reconnect never set it, so an empty bar there still fails.
    pub home: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Follow {
    pub user_id: u64,
    pub username: String,
    pub presence: Option<Presence>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub universe_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playing: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private_link_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow: Option<Follow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn err(kind: &'static str, e: impl Into<String>) -> Preview {
    Preview {
        kind,
        error: Some(e.into()),
        ..Default::default()
    }
}

#[derive(Clone)]
pub struct PlaceInfo {
    pub universe_id: u64,
    pub name: String,
    pub icon: Option<String>,
    /// The game's 16:9 picture (Home shows it big).
    pub wide: Option<String>,
    pub playing: Option<u64>,
}

/// Key → (value, expiry). Expired entries are dropped on the next store.
pub(crate) type Cache<T> = LazyLock<Mutex<HashMap<String, (T, Instant)>>>;
static PLACES: Cache<PlaceInfo> = LazyLock::new(Default::default);
static PLACE_UNIVERSE: Cache<u64> = LazyLock::new(Default::default);
static PREVIEWS: Cache<Preview> = LazyLock::new(Default::default);
static SHARES: Cache<(u64, Option<String>)> = LazyLock::new(Default::default);
static FOLLOW_USERS: Cache<(u64, String)> = LazyLock::new(Default::default);

pub(crate) fn cached<T: Clone>(c: &Cache<T>, k: &str) -> Option<T> {
    let g = c.lock().unwrap_or_else(PoisonError::into_inner);
    g.get(k)
        .filter(|(_, exp)| *exp > Instant::now())
        .map(|(v, _)| v.clone())
}

pub(crate) fn store<T>(c: &Cache<T>, k: String, v: T, ttl: Duration) {
    let mut g = c.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    g.retain(|_, (_, exp)| *exp > now);
    if !g.contains_key(&k) {
        while g.len() >= CACHE_MAX {
            let Some(oldest) = g
                .iter()
                .min_by_key(|(_, (_, exp))| *exp)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            g.remove(&oldest);
        }
    }
    g.insert(k, (v, now + ttl));
}

/// Name, icon and player count of a place (public calls, 10 min cache).
/// Cache only, no network.
pub fn cached_place(place_id: u64) -> Option<PlaceInfo> {
    cached(&PLACES, &place_id.to_string())
}

/// Place id → universe id, cached 10 min and shared across destination resolve and Discover.
pub async fn universe_of_cached(c: &RobloxClient, place_id: u64) -> Result<u64, RobloxError> {
    let k = place_id.to_string();
    if let Some(u) = cached(&PLACE_UNIVERSE, &k) {
        return Ok(u);
    }
    if let Some(p) = cached(&PLACES, &k) {
        store(&PLACE_UNIVERSE, k, p.universe_id, TTL);
        return Ok(p.universe_id);
    }
    let u = games::universe_of(c, place_id).await?;
    store(&PLACE_UNIVERSE, k, u, TTL);
    Ok(u)
}

pub async fn place_info(c: &RobloxClient, place_id: u64) -> Result<PlaceInfo, RobloxError> {
    let k = place_id.to_string();
    if let Some(p) = cached(&PLACES, &k) {
        return Ok(p);
    }
    let universe_id = universe_of_cached(c, place_id).await?;
    let unis = [universe_id];
    let (info_res, icon_res, wide) = tokio::join!(
        games::by_universe(c, &unis),
        thumbnails::game_icon(c, universe_id),
        thumbnails::game_thumbs(c, &unis),
    );
    let g = info_res?
        .into_iter()
        .next()
        .ok_or_else(|| RobloxError::Decode("no game details".into()))?;
    let icon = match icon_res {
        Ok(t) => t
            .filter(|t| t.state == "Completed")
            .and_then(|t| t.image_url),
        Err(e) => {
            log::debug!("game icon {universe_id}: {e}");
            None
        }
    };
    let p = PlaceInfo {
        universe_id,
        name: g.name,
        icon,
        wide: wide.ok().and_then(|mut w| w.remove(&universe_id)),
        playing: g.playing,
    };
    store(&PLACES, k, p.clone(), TTL);
    Ok(p)
}

/// `{privateServerInviteData | experienceInviteData}` → (placeId, linkCode?).
pub fn map_share(v: &Value) -> Option<(u64, Option<String>)> {
    let place = |d: &Value| d.get("placeId").and_then(Value::as_u64).filter(|&p| p != 0);
    if let Some(d) = v.get("privateServerInviteData").filter(|d| d.is_object()) {
        let code = d.get("linkCode").and_then(Value::as_str)?;
        return Some((place(d)?, Some(code.to_owned())));
    }
    let d = v.get("experienceInviteData").filter(|d| d.is_object())?;
    Some((place(d)?, None))
}

pub async fn share(
    c: &RobloxClient,
    code: &str,
    kind: ShareKind,
    cookie: &Secret,
) -> Result<(u64, Option<String>), String> {
    share_checked(c, code, kind, cookie)
        .await
        .map_err(|e| match e {
            ResolveError::Unauthorized => SHARE_FAILED.into(),
            ResolveError::Message(m) => m,
        })
}

pub async fn share_checked(
    c: &RobloxClient,
    code: &str,
    kind: ShareKind,
    cookie: &Secret,
) -> Result<(u64, Option<String>), ResolveError> {
    let t = match kind {
        ShareKind::Server => "Server",
        ShareKind::ExperienceInvite => "ExperienceInvite",
    };
    let key = format!("{t}:{code}");
    if let Some(hit) = cached(&SHARES, &key) {
        return Ok(hit);
    }
    match games::resolve_share(c, code, t, cookie).await {
        Ok(v) => match map_share(&v) {
            Some(hit) => {
                store(&SHARES, key, hit.clone(), SHARE_TTL);
                Ok(hit)
            }
            None => {
                log::info!("share link resolve: unexpected answer shape");
                Err(ResolveError::Message(SHARE_FAILED.to_owned()))
            }
        },
        Err(RobloxError::Unauthorized) => Err(ResolveError::Unauthorized),
        Err(e) => {
            log::info!("share link resolve failed: {e}");
            Err(ResolveError::Message(SHARE_FAILED.into()))
        }
    }
}

async fn follow_user(c: &RobloxClient, name: &str) -> Result<(u64, String), String> {
    let key = name.to_ascii_lowercase();
    if let Some(hit) = cached(&FOLLOW_USERS, &key) {
        return Ok(hit);
    }
    let u = users::by_usernames(c, &[name.to_owned()])
        .await
        .map_err(|e| e.to_string())?;
    let hit = u
        .into_iter()
        .next()
        .map(|u| (u.id, u.name))
        .ok_or_else(|| format!("No Roblox user named {name}."))?;
    store(&FOLLOW_USERS, key, hit.clone(), FOLLOW_TTL);
    Ok(hit)
}

fn place_preview(kind: &'static str, place_id: u64, r: Result<PlaceInfo, RobloxError>) -> Preview {
    match r {
        Ok(p) => Preview {
            kind,
            place_id: Some(place_id),
            universe_id: Some(p.universe_id),
            name: Some(p.name),
            icon: p.icon,
            playing: p.playing,
            ..Default::default()
        },
        Err(e) => {
            log::debug!("place {place_id}: {e}");
            Preview {
                kind,
                place_id: Some(place_id),
                // Only a transient failure gets its own text; the rest means "no such game".
                error: Some(match e {
                    RobloxError::Network(_) | RobloxError::RateLimited => e.to_string(),
                    _ => "Couldn't find that game.".into(),
                }),
                ..Default::default()
            }
        }
    }
}

/// Preview chip for the Play bar. `cookie` is any signed-in account (share links only).
pub async fn preview(c: &RobloxClient, input: &str, cookie: Option<&Secret>) -> Preview {
    preview_checked(c, input, cookie).await.0
}

/// `preview`, also reporting whether a share-link lookup got 401 on `cookie`.
pub async fn preview_checked(
    c: &RobloxClient,
    input: &str,
    cookie: Option<&Secret>,
) -> (Preview, bool) {
    let key = input.trim().to_owned();
    if let Some(p) = cached(&PREVIEWS, &key) {
        return (p, false);
    }
    let mut expired = false;
    let p = match parse_destination(&key) {
        None => err("invalid", "Enter a place id, game link or @username."),
        Some(Destination::Query(_)) => Preview {
            kind: "query",
            ..Default::default()
        },
        Some(Destination::Place(id)) => place_preview("place", id, place_info(c, id).await),
        Some(Destination::Private {
            place_id,
            link_code,
        }) => Preview {
            private_link_code: Some(link_code),
            ..place_preview("private", place_id, place_info(c, place_id).await)
        },
        Some(Destination::Job { place_id, job_id }) => Preview {
            job_id: Some(job_id),
            ..place_preview("job", place_id, place_info(c, place_id).await)
        },
        Some(Destination::Follow(name)) => match follow_user(c, &name).await {
            Ok((user_id, username)) => {
                let presence = presence::get(c, &[user_id], None)
                    .await
                    .ok()
                    .and_then(|v| v.into_iter().next())
                    .map(|p| crate::accounts::map_presence(&p, None, &crate::accounts::now_iso()));
                Preview {
                    kind: "follow",
                    follow: Some(Follow {
                        user_id,
                        username,
                        presence,
                    }),
                    ..Default::default()
                }
            }
            Err(e) => err("follow", e),
        },
        Some(Destination::Share { code, kind }) => match cookie {
            None => err("share", "Sign in to an account to resolve share links."),
            Some(ck) => match share_checked(c, &code, kind, ck).await {
                Ok((place_id, link)) => Preview {
                    private_link_code: link,
                    ..place_preview("share", place_id, place_info(c, place_id).await)
                },
                Err(ResolveError::Unauthorized) => {
                    expired = true;
                    err("share", "Session expired. Sign in again.")
                }
                Err(ResolveError::Message(e)) => err("share", e),
            },
        },
    };
    // Only clean answers are cached; follow presence goes stale fast and query keystrokes are
    // local/unbounded.
    if p.error.is_none() && !matches!(p.kind, "follow" | "query") {
        store(&PREVIEWS, key, p.clone(), TTL);
    }
    (p, expired)
}

/// Saved per-account target beats the bar unless "use bar for all".
pub fn effective_bar(
    t: Option<&crate::accounts::LaunchTarget>,
    bar: &Bar,
    use_bar_for_all: bool,
) -> Bar {
    let Some(t) = t.filter(|_| !use_bar_for_all) else {
        return bar.clone();
    };
    let dest = t.place_id.map(|p| p.to_string()).unwrap_or_default();
    match (&t.private_link, &t.job_id, t.place_id) {
        (Some(l), _, _) => Bar {
            destination: dest,
            server: l.clone(),
            mode: Mode::Specific,
            ..Default::default()
        },
        (None, Some(j), Some(_)) => Bar {
            destination: dest,
            server: j.clone(),
            mode: Mode::Specific,
            ..Default::default()
        },
        (None, None, Some(_)) => Bar {
            destination: dest,
            mode: match t.mode {
                Some(m @ (Mode::Random | Mode::Smallest)) => m,
                _ => Mode::Any,
            },
            ..Default::default()
        },
        _ => bar.clone(),
    }
}

/// Random: any non-full server. Smallest: fewest players, not empty, not full.
pub fn pick_server(s: &[servers::Server], mode: Mode) -> Option<&servers::Server> {
    let open = s
        .iter()
        .filter(|s| s.id.is_some() && s.playing < s.max_players);
    match mode {
        Mode::Random => {
            let v: Vec<_> = open.collect();
            (!v.is_empty()).then(|| v[rand::random_range(0..v.len())])
        }
        Mode::Smallest => open.filter(|s| s.playing > 0).min_by_key(|s| s.playing),
        _ => None,
    }
}

/// Server lists read for one batch (by place): its next accounts pick from them too. A list is
/// several pages and Roblox limits it hard.
pub type Scans = Mutex<HashMap<u64, (Vec<servers::Server>, Instant)>>;

async fn scan(
    c: &RobloxClient,
    place_id: u64,
    mode: Mode,
    pages: u32,
    scans: &Scans,
) -> Result<String, String> {
    // Smallest reads one page and wants it fresh: the account before may have filled that one.
    if mode == Mode::Random {
        let g = scans.lock().unwrap_or_else(PoisonError::into_inner);
        let list = g.get(&place_id).filter(|(_, at)| at.elapsed() < SCAN_TTL);
        if let Some(id) = list.and_then(|(l, _)| pick_server(l, mode)?.id.clone()) {
            return Ok(id);
        }
    }
    // Roblox lists the fullest servers first, thousands of them in a big game: the smallest is
    // never on those pages, so ask for the emptiest first.
    let query = match mode {
        Mode::Smallest => "&excludeFullGames=true&sortOrder=Asc",
        _ => "&excludeFullGames=true",
    };
    let mut all = vec![];
    let mut cursor: Option<String> = None;
    for _ in 0..pages.max(1) {
        let kind = servers::Kind::Public;
        let page = servers::page_by(c, place_id, kind, cursor.as_deref(), None, query);
        let (s, next) = match page.await {
            Ok(r) => r,
            // Roblox limits this list hard: an open server from the pages read so far is
            // enough, the launch must not fail over a later page.
            Err(e) if pick_server(&all, mode).is_some() => {
                log::info!("server scan of {place_id} cut short: {e}");
                break;
            }
            Err(e) => return Err(e.to_string()),
        };
        all.extend(s);
        // emptiest first: the pages after only hold fuller ones
        if mode == Mode::Smallest && pick_server(&all, mode).is_some() {
            break;
        }
        match next {
            Some(n) if !n.is_empty() => cursor = Some(n),
            _ => break,
        }
    }
    let id = pick_server(&all, mode)
        .and_then(|s| s.id.clone())
        .ok_or("No open server found. Try Any server.")?;
    if mode == Mode::Random {
        let mut g = scans.lock().unwrap_or_else(PoisonError::into_inner);
        g.insert(place_id, (all, Instant::now()));
    }
    Ok(id)
}

/// True when local destination/server checks pass and `join_request_checked` will perform
/// network I/O, so `auth::ticket` can overlap with it without firing on invalid bars.
pub(crate) fn can_parallel_ticket(bar: &Bar, recents: &[Recent]) -> bool {
    if bar.home && bar.destination.trim().is_empty() && bar.server.trim().is_empty() {
        return false;
    }
    if bar.mode == Mode::Specific {
        if matches!(
            parse_server(&bar.server),
            Some(ServerTarget::PrivateLink { .. })
        ) {
            return false;
        }
        match parse_destination(&bar.server) {
            Some(Destination::Job { .. }) => return false,
            Some(Destination::Share { .. }) => return true,
            _ => {}
        }
    }
    match parse_destination(&bar.destination) {
        Some(Destination::Follow(_) | Destination::Share { .. }) => true,
        Some(Destination::Place(_)) => matches!(bar.mode, Mode::Random | Mode::Smallest),
        Some(Destination::Query(q)) => {
            matches!(bar.mode, Mode::Random | Mode::Smallest)
                && recents
                    .iter()
                    .any(|r| r.name.eq_ignore_ascii_case(q.trim()))
        }
        _ => false,
    }
}

/// Bar → join request (+ the place id for recents; none when following). Empty bar with
/// `home` → `(None, None)`: no game, Roblox opens on its home screen.
pub async fn join_request(
    c: &RobloxClient,
    bar: &Bar,
    cookie: &Secret,
    recents: &[Recent],
    pages: u32,
) -> Result<(Option<JoinRequest>, Option<u64>), String> {
    join_request_checked(c, bar, cookie, recents, pages, &Scans::default())
        .await
        .map_err(ResolveError::into_message)
}

pub async fn join_request_checked(
    c: &RobloxClient,
    bar: &Bar,
    cookie: &Secret,
    recents: &[Recent],
    pages: u32,
    scans: &Scans,
) -> Result<(Option<JoinRequest>, Option<u64>), ResolveError> {
    if bar.home && bar.destination.trim().is_empty() && bar.server.trim().is_empty() {
        return Ok((None, None));
    }
    let (r, p) = game_request(c, bar, cookie, recents, pages, scans).await?;
    Ok((Some(r), p))
}

async fn game_request(
    c: &RobloxClient,
    bar: &Bar,
    cookie: &Secret,
    recents: &[Recent],
    pages: u32,
    scans: &Scans,
) -> Result<(JoinRequest, Option<u64>), ResolveError> {
    let server = parse_server(&bar.server);
    if bar.mode == Mode::Specific {
        if let Some(ServerTarget::PrivateLink {
            place_id,
            link_code,
        }) = server
        {
            let code = PrivateCode::Link(link_code);
            return Ok((JoinRequest::Private { place_id, code }, Some(place_id)));
        }
        // A game-instance link names its place too, like a private server link.
        if let Some(Destination::Job { place_id, job_id }) = parse_destination(&bar.server) {
            return Ok((JoinRequest::Job { place_id, job_id }, Some(place_id)));
        }
        // A share link in the server field (or a saved privateLink) is resolved like the
        // destination field would be.
        if let Some(Destination::Share { code, kind }) = parse_destination(&bar.server) {
            return Ok(match share_checked(c, &code, kind, cookie).await? {
                (place_id, Some(link)) => {
                    let code = PrivateCode::Link(link);
                    (JoinRequest::Private { place_id, code }, Some(place_id))
                }
                (place_id, None) => (JoinRequest::Place { place_id }, Some(place_id)),
            });
        }
    }
    let place_id = match parse_destination(&bar.destination) {
        None => return Err("Enter a destination first.".into()),
        Some(Destination::Place(p)) => p,
        Some(Destination::Private {
            place_id,
            link_code,
        }) => {
            let code = PrivateCode::Link(link_code);
            return Ok((JoinRequest::Private { place_id, code }, Some(place_id)));
        }
        Some(Destination::Job { place_id, job_id }) => {
            return Ok((JoinRequest::Job { place_id, job_id }, Some(place_id)))
        }
        Some(Destination::Follow(name)) => {
            let (user_id, _) = follow_user(c, &name).await?;
            return Ok((JoinRequest::Follow { user_id }, None));
        }
        Some(Destination::Share { code, kind }) => {
            match share_checked(c, &code, kind, cookie).await? {
                (place_id, Some(link)) => {
                    let code = PrivateCode::Link(link);
                    return Ok((JoinRequest::Private { place_id, code }, Some(place_id)));
                }
                (p, None) => p,
            }
        }
        Some(Destination::Query(q)) => recents
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(q.trim()))
            .map(|r| r.place_id)
            .ok_or("Pick a game from the list or paste a link.")?,
    };
    let req = match bar.mode {
        Mode::Any => JoinRequest::Place { place_id },
        Mode::Specific => match server {
            Some(ServerTarget::JobId(job_id)) => JoinRequest::Job { place_id, job_id },
            _ => return Err("Enter a server JobId or private server link.".into()),
        },
        m => JoinRequest::Job {
            place_id,
            job_id: scan(c, place_id, m, pages, scans).await?,
        },
    };
    Ok((req, Some(place_id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::LaunchTarget;
    use serde_json::json;

    fn srv(id: &str, playing: u32, max: u32) -> servers::Server {
        servers::Server {
            id: Some(id.into()),
            playing,
            max_players: max,
            ..Default::default()
        }
    }

    #[test]
    fn smallest_skips_empty_and_full() {
        let s = [
            srv("full", 10, 10),
            srv("empty", 0, 10),
            srv("b", 5, 10),
            srv("a", 2, 10),
        ];
        assert_eq!(
            pick_server(&s, Mode::Smallest).unwrap().id.as_deref(),
            Some("a")
        );
        assert!(pick_server(&[srv("e", 0, 5)], Mode::Smallest).is_none());
    }

    #[test]
    fn random_only_non_full() {
        let s = [srv("full", 10, 10), srv("ok", 3, 10)];
        for _ in 0..20 {
            assert_eq!(
                pick_server(&s, Mode::Random).unwrap().id.as_deref(),
                Some("ok")
            );
        }
        assert!(pick_server(&[srv("full", 1, 1)], Mode::Random).is_none());
    }

    #[test]
    fn saved_target_beats_bar_unless_use_bar_for_all() {
        let bar = Bar {
            destination: "1".into(),
            server: String::new(),
            mode: Mode::Random,
            ..Default::default()
        };
        let t = LaunchTarget {
            place_id: Some(9),
            job_id: Some("j".into()),
            private_link: None,
            mode: None,
        };
        let e = effective_bar(Some(&t), &bar, false);
        assert_eq!(
            (e.destination.as_str(), e.server.as_str(), e.mode),
            ("9", "j", Mode::Specific)
        );
        assert_eq!(effective_bar(Some(&t), &bar, true), bar);
        assert_eq!(effective_bar(None, &bar, false), bar);
        let link = LaunchTarget {
            private_link: Some("https://www.roblox.com/games/9?privateServerLinkCode=L".into()),
            ..Default::default()
        };
        assert_eq!(effective_bar(Some(&link), &bar, false).mode, Mode::Specific);
        // an empty saved target means "no saved target"
        assert_eq!(
            effective_bar(Some(&LaunchTarget::default()), &bar, false),
            bar
        );
    }

    #[test]
    fn account_then_group_then_bar() {
        use crate::accounts::{target_for, Account};
        let bar = Bar {
            destination: "1".into(),
            ..Default::default()
        };
        let mut p = crate::vault::model::VaultPayload::default();
        let mut a = Account {
            group: "RC".into(),
            ..Default::default()
        };
        p.accounts.push(a.clone());
        let run = |p: &crate::vault::model::VaultPayload, a: &Account, all| {
            effective_bar(target_for(p, a).as_ref(), &bar, all)
        };
        assert_eq!(run(&p, &a, false), bar);
        let g = LaunchTarget {
            private_link: Some("https://www.roblox.com/share?code=G&type=Server".into()),
            ..Default::default()
        };
        p.group_targets.insert("RC".into(), g);
        assert_eq!(run(&p, &a, false).mode, Mode::Specific);
        assert_eq!(run(&p, &a, true), bar);
        // an empty own target does not hide the group's
        a.launch_target = Some(LaunchTarget::default());
        assert_eq!(run(&p, &a, false).mode, Mode::Specific);
        a.launch_target = Some(LaunchTarget {
            place_id: Some(5),
            ..Default::default()
        });
        let e = run(&p, &a, false);
        assert_eq!((e.destination.as_str(), e.mode), ("5", Mode::default()));
        assert_eq!(run(&p, &a, true), bar);
    }

    #[test]
    fn saved_mode_picks_server() {
        let t = LaunchTarget {
            place_id: Some(5),
            mode: Some(Mode::Smallest),
            ..Default::default()
        };
        let e = effective_bar(Some(&t), &Bar::default(), false);
        assert_eq!((e.destination.as_str(), e.mode), ("5", Mode::Smallest));
    }

    #[test]
    fn share_answer_mapping() {
        let ps = json!({"privateServerInviteData": {"placeId": 5, "linkCode": "LC", "status": "Valid"}, "experienceInviteData": null});
        assert_eq!(map_share(&ps), Some((5, Some("LC".into()))));
        let ex = json!({"privateServerInviteData": null, "experienceInviteData": {"placeId": 6}});
        assert_eq!(map_share(&ex), Some((6, None)));
        assert_eq!(map_share(&json!({})), None);
        assert_eq!(
            map_share(&json!({"privateServerInviteData": {"placeId": 5}})),
            None
        );
    }

    #[tokio::test]
    async fn bar_to_join_request_without_network() {
        let c = RobloxClient::new(crate::roblox::BaseUrls::all("http://127.0.0.1:9"));
        let ck = Secret::new("x");
        let rec = [Recent {
            place_id: 77,
            name: "Doors".into(),
            thumbnail: None,
            last_played_at: String::new(),
        }];
        let jr = |d: &str, s: &str, m: Mode| Bar {
            destination: d.into(),
            server: s.into(),
            mode: m,
            home: true,
        };
        let j = "11111111-2222-3333-4444-555555555555";
        let (r, p) = join_request(&c, &jr("doors", "", Mode::Any), &ck, &rec, 1)
            .await
            .unwrap();
        assert!(matches!(r, Some(JoinRequest::Place { place_id: 77 })) && p == Some(77));
        let (r, _) = join_request(&c, &jr("5", j, Mode::Specific), &ck, &rec, 1)
            .await
            .unwrap();
        assert!(matches!(r, Some(JoinRequest::Job { place_id: 5, .. })));
        let link = "https://www.roblox.com/games/8/x?privateServerLinkCode=LC";
        let (r, p) = join_request(&c, &jr("", link, Mode::Specific), &ck, &rec, 1)
            .await
            .unwrap();
        assert!(
            matches!(r, Some(JoinRequest::Private { place_id: 8, code: PrivateCode::Link(ref l) }) if l == "LC")
                && p == Some(8)
        );
        // a game-instance link in the server field brings its own place
        let inst = format!("https://www.roblox.com/games/9/x?gameInstanceId={j}");
        let (r, p) = join_request(&c, &jr("", &inst, Mode::Specific), &ck, &rec, 1)
            .await
            .unwrap();
        assert!(matches!(r, Some(JoinRequest::Job { place_id: 9, .. })) && p == Some(9));
        assert!(join_request(&c, &jr("5", "", Mode::Specific), &ck, &rec, 1)
            .await
            .is_err());
        // no game at all: Roblox home, whatever the mode
        for m in [Mode::Any, Mode::Specific, Mode::Random] {
            let (r, p) = join_request(&c, &jr(" ", "", m), &ck, &rec, 1)
                .await
                .unwrap();
            assert!(r.is_none() && p.is_none());
        }
        // without the opt-in (automation, auto-reconnect) an empty bar still fails
        let empty = Bar::default();
        assert_eq!(
            join_request(&c, &empty, &ck, &rec, 1)
                .await
                .err()
                .as_deref(),
            Some("Enter a destination first.")
        );
        // a server but no game still needs the game
        assert!(join_request(&c, &jr("", j, Mode::Specific), &ck, &rec, 1)
            .await
            .is_err());
        assert!(join_request(&c, &jr("nope", "", Mode::Any), &ck, &rec, 1)
            .await
            .is_err());
    }

    #[test]
    fn cache_honors_ttl_and_store_drops_expired() {
        let c: Cache<u32> = LazyLock::new(Default::default);
        store(&c, "a".into(), 1, Duration::ZERO);
        assert_eq!(cached(&c, "a"), None, "expired at once");
        store(&c, "b".into(), 2, Duration::from_secs(3600));
        assert_eq!(cached(&c, "b"), Some(2));
        assert_eq!(c.lock().unwrap().len(), 1, "store drops expired entries");
    }

    #[test]
    fn place_errors_show_transient_text_only() {
        let info = PlaceInfo {
            universe_id: 3,
            name: "Doors".into(),
            icon: Some("i".into()),
            wide: None,
            playing: Some(4),
        };
        let ok = place_preview("place", 5, Ok(info));
        assert_eq!(
            (ok.universe_id, ok.name.as_deref(), ok.playing, ok.error),
            (Some(3), Some("Doors"), Some(4), None)
        );
        let net = RobloxError::Network("down".into());
        let p = place_preview("place", 5, Err(RobloxError::Network("down".into())));
        assert_eq!(p.error, Some(net.to_string()));
        let rl = place_preview("place", 5, Err(RobloxError::RateLimited));
        assert_eq!(rl.error, Some(RobloxError::RateLimited.to_string()));
        for e in [
            RobloxError::Decode("x".into()),
            RobloxError::Unauthorized,
            RobloxError::Message("m".into()),
        ] {
            let p = place_preview("place", 5, Err(e));
            assert_eq!(p.error.as_deref(), Some("Couldn't find that game."));
            assert_eq!(p.place_id, Some(5));
        }
    }

    #[test]
    fn pick_server_skips_no_id_and_any_mode_picks_nothing() {
        let ghost = || servers::Server {
            id: None,
            playing: 1,
            max_players: 10,
            ..Default::default()
        };
        assert!(pick_server(&[ghost()], Mode::Smallest).is_none());
        assert!(pick_server(&[ghost()], Mode::Random).is_none());
        assert!(pick_server(&[srv("a", 1, 10)], Mode::Any).is_none());
    }

    #[test]
    fn map_share_rejects_place_zero_and_non_object_invites() {
        assert_eq!(
            map_share(&json!({"privateServerInviteData": {"placeId": 0, "linkCode": "LC"}})),
            None
        );
        assert_eq!(
            map_share(&json!({"experienceInviteData": {"placeId": 0}})),
            None
        );
        assert_eq!(map_share(&json!({"experienceInviteData": "x"})), None);
    }

    #[test]
    fn saved_job_without_place_and_saved_mode_rules() {
        let bar = Bar {
            destination: "1".into(),
            ..Default::default()
        };
        let job_only = LaunchTarget {
            job_id: Some("j".into()),
            ..Default::default()
        };
        assert_eq!(effective_bar(Some(&job_only), &bar, false), bar);
        let saved = |m: Option<Mode>| LaunchTarget {
            place_id: Some(5),
            mode: m,
            ..Default::default()
        };
        assert_eq!(
            effective_bar(Some(&saved(Some(Mode::Specific))), &bar, false).mode,
            Mode::Any
        );
        assert_eq!(
            effective_bar(Some(&saved(Some(Mode::Random))), &bar, false).mode,
            Mode::Random
        );
    }

    #[tokio::test]
    async fn preview_answers_without_network() {
        let c = RobloxClient::new(crate::roblox::BaseUrls::all("http://127.0.0.1:9"));
        let p = preview(&c, "  ", None).await;
        assert_eq!((p.kind, p.error.is_some()), ("invalid", true));
        assert_eq!(preview(&c, "adopt me", None).await.kind, "query");
        let share = preview(&c, "https://www.roblox.com/share?code=a&type=Server", None).await;
        assert_eq!(
            share,
            err("share", "Sign in to an account to resolve share links.")
        );
    }

    #[tokio::test]
    async fn specific_mode_resolves_share_in_server_field() {
        let c = RobloxClient::new(crate::roblox::BaseUrls::all("http://127.0.0.1:9"));
        let bar = Bar {
            destination: "5".into(),
            server: "https://www.roblox.com/share?code=abc&type=Server".into(),
            mode: Mode::Specific,
            home: false,
        };
        let Err(e) = join_request(&c, &bar, &Secret::new("x"), &[], 1).await else {
            panic!("share must go through resolve, which fails offline");
        };
        assert_eq!(e, SHARE_FAILED);
    }

    #[tokio::test]
    async fn scan_uses_the_pages_it_got_when_a_later_one_fails() {
        use axum::{extract::Query, http::StatusCode, response::IntoResponse, routing::get, Json};
        let page = |playing: u32| {
            move |Query(q): Query<HashMap<String, String>>| async move {
                if q.contains_key("cursor") {
                    return StatusCode::BAD_REQUEST.into_response();
                }
                let s = json!([{"id": "j1", "playing": playing, "maxPlayers": 10}]);
                Json(json!({"nextPageCursor": "n", "data": s})).into_response()
            }
        };
        let app = axum::Router::new()
            .route("/v1/games/5/servers/Public", get(page(3)))
            .route("/v1/games/6/servers/Public", get(page(10)));
        let c = crate::roblox::mock(app).await;
        for m in [Mode::Smallest, Mode::Random] {
            let r = scan(&c, 5, m, 3, &Scans::default()).await;
            assert_eq!(r.as_deref(), Ok("j1"));
        }
        // only full servers so far: the failure is the answer
        let e = scan(&c, 6, Mode::Smallest, 3, &Scans::default())
            .await
            .unwrap_err();
        assert!(!e.contains("No open server"), "{e}");
    }

    /// Roblox's list as it is: 700 servers, the fullest first unless asked otherwise.
    #[tokio::test]
    async fn smallest_finds_the_emptiest_and_a_batch_reads_the_list_once() {
        use axum::{extract::Query, routing::get, Json};
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        static HITS: AtomicUsize = AtomicUsize::new(0);
        let list = |Query(q): Query<HashMap<String, String>>| async move {
            HITS.fetch_add(1, SeqCst);
            let mut all: Vec<u32> = (0..700).map(|i| 700 - i).collect();
            if q.get("sortOrder").is_some_and(|o| o == "Asc") {
                all.reverse();
            }
            let at: usize = q.get("cursor").map_or(0, |c| c.parse().unwrap());
            let data: Vec<Value> = all[at..at + 100]
                .iter()
                .map(|n| json!({"id": format!("s{n}"), "playing": n, "maxPlayers": 1000}))
                .collect();
            let next = (at + 100 < 700).then(|| (at + 100).to_string());
            Json(json!({"nextPageCursor": next, "data": data}))
        };
        let app = axum::Router::new().route("/v1/games/5/servers/Public", get(list));
        let c = crate::roblox::mock(app).await;
        let batch = Scans::default();
        assert_eq!(
            scan(&c, 5, Mode::Smallest, 5, &batch).await.as_deref(),
            Ok("s1"),
            "the one with the fewest players, not the smallest of the 500 fullest"
        );
        assert_eq!(HITS.swap(0, SeqCst), 1);
        for _ in 0..10 {
            scan(&c, 5, Mode::Random, 5, &batch).await.unwrap();
        }
        assert_eq!(HITS.swap(0, SeqCst), 5, "ten accounts, one list");
        // the next batch reads its own
        scan(&c, 5, Mode::Random, 5, &Scans::default())
            .await
            .unwrap();
        assert_eq!(HITS.load(SeqCst), 5);
    }

    #[test]
    fn can_parallel_ticket_rejects_local_and_invalid_bars() {
        let rec = vec![Recent {
            place_id: 5,
            name: "Obby".into(),
            thumbnail: None,
            last_played_at: "2026-01-01T00:00:00Z".into(),
        }];
        let bar = |dest: &str, server: &str, mode: Mode| Bar {
            destination: dest.into(),
            server: server.into(),
            mode,
            home: false,
        };
        // Local-only and locally invalid bars must not start auth::ticket early.
        assert!(!can_parallel_ticket(&bar("", "", Mode::Any), &rec));
        assert!(!can_parallel_ticket(&bar("5", "", Mode::Any), &rec));
        assert!(!can_parallel_ticket(&bar("5", "", Mode::Specific), &rec));
        assert!(!can_parallel_ticket(&bar("nope", "", Mode::Random), &rec));
        // Network-bound validated bars may overlap auth::ticket.
        assert!(can_parallel_ticket(&bar("5", "", Mode::Random), &rec));
        assert!(can_parallel_ticket(&bar("5", "", Mode::Smallest), &rec));
        assert!(can_parallel_ticket(&bar("@bob", "", Mode::Any), &rec));
        assert!(can_parallel_ticket(&bar("obby", "", Mode::Random), &rec));
        assert!(can_parallel_ticket(
            &bar(
                "5",
                "https://www.roblox.com/share?code=abc&type=Server",
                Mode::Specific
            ),
            &rec
        ));
    }

    #[tokio::test]
    async fn universe_of_cached_and_place_info_share_cache() {
        use axum::{routing::get, Json, Router};
        use std::sync::{
            atomic::{AtomicUsize, Ordering::SeqCst},
            Arc,
        };
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let app = Router::new()
            .route(
                "/universes/v1/places/777123/universe",
                get(move || {
                    let h = h.clone();
                    async move {
                        h.fetch_add(1, SeqCst);
                        Json(json!({"universeId": 888123}))
                    }
                }),
            )
            .route(
                "/v1/games",
                get(|| async {
                    Json(json!({"data": [{"id": 888123, "name": "Cached Place", "playing": 42}]}))
                }),
            )
            .route(
                "/v1/games/icons",
                get(|| async {
                    Json(json!({"data": [{"targetId": 888123, "state": "Completed", "imageUrl": "https://tr.rbxcdn.com/i.png"}]}))
                }),
            )
            .route(
                "/v1/games/multiget/thumbnails",
                get(|| async {
                    Json(json!({"data": [{"universeId": 888123, "thumbnails": [{"targetId": 1, "state": "Completed", "imageUrl": "https://tr.rbxcdn.com/w.png"}]}]}))
                }),
            );
        let c = crate::roblox::mock(app).await;
        let u1 = universe_of_cached(&c, 777123).await.unwrap();
        let u2 = universe_of_cached(&c, 777123).await.unwrap();
        let info = place_info(&c, 777123).await.unwrap();
        assert_eq!((u1, u2, info.universe_id), (888123, 888123, 888123));
        assert_eq!(info.name, "Cached Place");
        assert_eq!(info.icon.as_deref(), Some("https://tr.rbxcdn.com/i.png"));
        assert_eq!(info.wide.as_deref(), Some("https://tr.rbxcdn.com/w.png"));
        assert_eq!(
            hits.load(SeqCst),
            1,
            "universe_of should only be called once across cached lookups and place_info"
        );
    }
}
