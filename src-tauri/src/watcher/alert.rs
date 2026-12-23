//! Phone alert: one short Discord message when an account stays down, waits at Roblox's bot
//! check, or is back after such a message. Outgoing only, to the webhook link the owner pasted.
//! The link is a secret: whoever has it can post there. It is stored OS-wrapped, kept out of
//! the log, and the UI only ever learns its last characters.

use super::lock;
use crate::vault::store::{write_atomic, Backup};
use crate::AppState;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager};
use zeroize::Zeroizing;

/// Not back this long after a drop: say so.
const DOWN_SECS: i64 = 180;
/// At the bot check this long: whoever sits at the computer had the time to answer it.
const CHECK_SECS: i64 = 60;
/// Shortest time between two messages; what happens meanwhile goes into the next one.
const GAP_SECS: i64 = 30;
const FILE: &str = "discord-webhook.bin";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum What {
    Down,
    Check,
    Back,
}

/// What the owner has been told, account by account. Pure; ids only.
#[derive(Default)]
struct Told {
    said: HashMap<String, What>,
    /// At the bot check since.
    check: HashMap<String, i64>,
    /// Dropped since, and not in a game again: a new client alone is not back yet.
    down: HashMap<String, i64>,
}

/// One look at the accounts.
pub(super) struct Seen<'a> {
    pub playing: &'a HashSet<String>,
    pub check: &'a HashSet<String>,
    /// Dropped and no new client since.
    pub down: &'a HashMap<String, i64>,
    /// Not expected back here (another computer runs it, a friend stopped it).
    pub away: &'a dyn Fn(&str) -> bool,
}

impl Told {
    /// Follow `s` without telling anything yet.
    fn look(&mut self, now: i64, s: &Seen) {
        self.check.retain(|id, _| s.check.contains(id));
        for id in s.check {
            self.check.entry(id.clone()).or_insert(now);
        }
        for (id, at) in s.down {
            self.down.entry(id.clone()).or_insert(*at);
        }
        self.down
            .retain(|id, _| !s.playing.contains(id) && !(s.away)(id));
    }

    /// What to tell now, and count it as told.
    fn news(&mut self, now: i64, s: &Seen) -> Vec<(String, What)> {
        let mut out = vec![];
        for (id, at) in &self.check {
            if now - at >= CHECK_SECS && self.said.get(id) != Some(&What::Check) {
                out.push((id.clone(), What::Check));
            }
        }
        for (id, at) in &self.down {
            if now - at >= DOWN_SECS && !self.said.contains_key(id) && !s.check.contains(id) {
                out.push((id.clone(), What::Down));
            }
        }
        for id in self.said.keys().filter(|id| s.playing.contains(*id)) {
            out.push((id.clone(), What::Back));
        }
        for (id, what) in &out {
            match what {
                What::Back => self.said.remove(id),
                w => self.said.insert(id.clone(), *w),
            };
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// The message never got out: say it again if it still holds.
    fn unsay(&mut self, news: &[(String, What)]) {
        for (id, what) in news {
            match what {
                What::Back => self.said.insert(id.clone(), What::Down),
                _ => self.said.remove(id),
            };
        }
    }
}

/// One message. `name`: `None` while the vault is locked or names are hidden.
fn text(news: &[(String, What)], name: &dyn Fn(&str) -> Option<String>) -> String {
    let part = |want: What| -> Option<(usize, String)> {
        let ids: Vec<&String> = news.iter().filter(|n| n.1 == want).map(|n| &n.0).collect();
        let named: Option<Vec<String>> = ids.iter().map(|id| name(id)).collect();
        let who = match (named, ids.len()) {
            (_, 0) => return None,
            (Some(n), _) => n.join(", "),
            (None, 1) => "An account".into(),
            (None, n) => format!("{n} accounts"),
        };
        Some((ids.len(), who))
    };
    let mut lines = vec![];
    if let Some((n, who)) = part(What::Down) {
        let is = if n == 1 { "is" } else { "are" };
        lines.push(format!("{who} dropped out and {is} not back in the game."));
    }
    if let Some((n, who)) = part(What::Check) {
        let (s, win) = if n == 1 {
            ("s", "its window")
        } else {
            ("", "their windows")
        };
        lines.push(format!(
            "{who} wait{s} at Roblox's bot check. Answer it in {win}."
        ));
    }
    if let Some((n, who)) = part(What::Back) {
        let is = if n == 1 { "is" } else { "are" };
        lines.push(format!("{who} {is} back in the game."));
    }
    lines.join("\n")
}

/// Discord would read `_` and `*` in a name as markup.
fn plain(name: &str) -> String {
    let n: String = name
        .chars()
        .filter(|c| *c != '`' && !c.is_control())
        .take(40)
        .collect();
    format!("`{n}`")
}

/// The one form RMI posts to: https, Discord's own host, a webhook's id and token, nothing else.
fn parse_link(s: &str) -> Option<Zeroizing<String>> {
    let u = url::Url::parse(s.trim()).ok()?;
    let host = u
        .host_str()
        .filter(|h| matches!(*h, "discord.com" | "discordapp.com"))?;
    if u.scheme() != "https" || u.port().is_some() || !u.username().is_empty() {
        return None;
    }
    if u.password().is_some() || u.query().is_some() || u.fragment().is_some() {
        return None;
    }
    let p: Vec<&str> = u.path_segments()?.collect();
    let ["api", "webhooks", id, token] = p[..] else {
        return None;
    };
    let ok = (5..=25).contains(&id.len())
        && id.bytes().all(|c| c.is_ascii_digit())
        && (30..=120).contains(&token.len())
        && token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
    ok.then(|| Zeroizing::new(format!("https://{host}/api/webhooks/{id}/{token}")))
}

#[derive(Default)]
struct State {
    /// `None`: not read yet.
    link: Option<Option<Zeroizing<String>>>,
    told: Told,
    /// No message before this time (`mono_now`).
    next: i64,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);

fn file(st: &AppState) -> PathBuf {
    st.paths.root.join(FILE)
}

/// Keep a link's token out of the log.
fn register(link: &str) {
    if let Some((_, token)) = link.rsplit_once('/') {
        crate::logging::register_secret(token);
    }
}

/// The saved link, read once. Blocking.
fn link(st: &AppState) -> Option<Zeroizing<String>> {
    let mut g = lock(&STATE);
    if let Some(l) = &g.link {
        return l.clone();
    }
    let read = || -> Result<Option<Zeroizing<String>>, String> {
        let blob = match std::fs::read(file(st)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            r => r.map_err(|e| e.to_string())?,
        };
        let os = st.os().map_err(|e| e.to_string())?;
        let raw = os.unwrap(&blob).map_err(|e| e.to_string())?;
        let l = std::str::from_utf8(&raw).ok().and_then(parse_link);
        l.map(Some).ok_or_else(|| "not a webhook link".into())
    };
    let l = read().unwrap_or_else(|e| {
        log::warn!("the saved Discord link can't be read; phone alerts are off: {e}");
        None
    });
    if let Some(l) = &l {
        register(l);
    }
    g.link = Some(l.clone());
    l
}

/// Save `new` (`None`: forget the link). Blocking.
fn save(st: &AppState, new: Option<&str>) -> Result<(), String> {
    let l = match new {
        Some(s) => Some(parse_link(s).ok_or(NOT_A_LINK)?),
        None => None,
    };
    let path = file(st);
    if let Some(l) = &l {
        register(l);
        let os = st.os().map_err(|e| e.to_string())?;
        let blob = os.wrap(l.as_bytes()).map_err(|e| e.to_string())?;
        write_atomic(&path, &blob, Backup::Skip).map_err(|e| e.to_string())?;
    } else if let Err(e) = std::fs::remove_file(&path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(format!("Could not remove the link: {e}"));
        }
    }
    let mut g = lock(&STATE);
    (g.link, g.told) = (Some(l), Told::default());
    Ok(())
}

const NOT_A_LINK: &str = "That is not a Discord webhook link. It starts with https://discord.com/api/webhooks/ and comes from Copy Webhook URL.";

/// Post `text` to `link`. The error is for the owner and never holds the link; with it, how
/// long Discord wants to be left alone.
async fn post(link: &str, text: &str) -> Result<(), (String, i64)> {
    static C: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok()
    });
    let c = C.as_ref().ok_or(("No network client.".to_owned(), 0))?;
    // no pings, whatever a name looks like
    let body = serde_json::json!({
        "username": "RMI", "content": text, "allowed_mentions": { "parse": [] }
    });
    let r = c.post(link).json(&body).send().await;
    let r = r.map_err(|e| (format!("Can't reach Discord: {}", e.without_url()), 0))?;
    let wait = r
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok()?.parse::<f64>().ok())
        .map_or(60, |s| s.clamp(1.0, 3600.0) as i64);
    match r.status().as_u16() {
        200..=299 => Ok(()),
        401 | 403 | 404 => Err((
            "Discord does not know this link any more. Make a new webhook and paste its link."
                .into(),
            600,
        )),
        429 => Err(("Discord asks to slow down. Try again later.".into(), wait)),
        n => Err((format!("Discord answered with an error (HTTP {n})."), 0)),
    }
}

/// Its client was closed the normal way before it got into a game: the owner knows. One that
/// dropped by itself is fed again by the next look.
pub(super) fn closed(id: &str) {
    lock(&STATE).told.down.remove(id);
}

/// The watcher stopped: nobody knows who is down any more.
pub(super) fn reset() {
    lock(&STATE).told = Told::default();
}

/// After every scan: tell what is new. Blocking (the first read of the link).
pub(super) fn after_scan(app: &AppHandle, now: i64, s: &Seen) {
    let st = app.state::<AppState>();
    let Some(link) = link(&st) else {
        return;
    };
    let news = {
        let mut g = lock(&STATE);
        g.told.look(now, s);
        if now < g.next {
            return;
        }
        let news = g.told.news(now, s);
        if news.is_empty() {
            return;
        }
        g.next = now + GAP_SECS;
        news
    };
    let hidden = crate::settings::names_hidden(&lock(&st.settings));
    let names: HashMap<String, String> =
        lock(&st.vault)
            .as_ref()
            .filter(|_| !hidden)
            .map_or_else(HashMap::new, |v| {
                let a = v.payload().accounts.iter();
                a.map(|a| (a.id.clone(), plain(&a.username))).collect()
            });
    let msg = text(&news, &|id| names.get(id).cloned());
    tauri::async_runtime::spawn(async move {
        if let Err((e, wait)) = post(&link, &msg).await {
            log::warn!("phone alert not sent: {e}");
            let mut g = lock(&STATE);
            g.told.unsay(&news);
            g.next = g.next.max(now + wait);
        }
    });
}

/// Something else worth a look at the phone, if a link is saved.
pub(crate) fn say(app: &AppHandle, text: String) {
    let h = app.clone();
    tauri::async_runtime::spawn(async move {
        let saved = crate::commands::blocking(&h, |st| Ok(link(st))).await;
        if let Ok(Some(l)) = saved {
            if let Err((e, _)) = post(&l, &text).await {
                log::warn!("phone alert not sent: {e}");
            }
        }
    });
}

#[derive(Serialize)]
pub struct AlertStatus {
    /// The end of the saved link, so the owner knows which one it is.
    pub hint: Option<String>,
}

fn status(st: &AppState) -> AlertStatus {
    AlertStatus {
        hint: link(st).map(|l| l[l.len() - 4..].to_owned()),
    }
}

#[tauri::command]
pub async fn alert_status(app: AppHandle) -> Result<AlertStatus, String> {
    crate::commands::blocking(&app, |st| Ok(status(st))).await
}

/// `link` null: forget it.
#[tauri::command]
pub async fn alert_set(app: AppHandle, link: Option<String>) -> Result<AlertStatus, String> {
    let link = link.map(Zeroizing::new);
    crate::commands::blocking(&app, move |st| {
        save(st, link.as_ref().map(|l| l.as_str()))?;
        Ok(status(st))
    })
    .await
}

#[tauri::command]
pub async fn alert_test(app: AppHandle) -> Result<(), String> {
    /// The button: one message every few seconds is plenty.
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let saved = crate::commands::blocking(&app, |st| Ok(link(st))).await?;
    let l = saved.ok_or("Paste your webhook link first.")?;
    {
        let mut g = lock(&LAST);
        if g.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return Err("One moment: a test was just sent.".into());
        }
        *g = Some(std::time::Instant::now());
    }
    post(&l, "RMI can reach you here.")
        .await
        .map_err(|(e, _)| e)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| (*s).to_owned()).collect()
    }

    /// (playing, at the check, down since) at `now`, once a scan every 10 s would.
    fn at(
        t: &mut Told,
        now: i64,
        p: &[&str],
        c: &[&str],
        d: &[(&str, i64)],
    ) -> Vec<(String, What)> {
        let (playing, check) = (set(p), set(c));
        let down = d.iter().map(|(i, s)| ((*i).to_owned(), *s)).collect();
        let s = Seen {
            playing: &playing,
            check: &check,
            down: &down,
            away: &|id| id == "elsewhere",
        };
        t.look(now, &s);
        t.news(now, &s)
    }

    fn one(id: &str, w: What) -> Vec<(String, What)> {
        vec![(id.to_owned(), w)]
    }

    #[test]
    fn a_drop_is_told_once_when_it_lasts_and_again_when_it_is_over() {
        let mut t = Told::default();
        assert!(at(&mut t, 0, &["a"], &[], &[]).is_empty());
        assert!(at(&mut t, 100, &[], &[], &[("a", 100)]).is_empty());
        assert!(
            at(&mut t, 279, &[], &[], &[("a", 100)]).is_empty(),
            "may be back soon"
        );
        assert_eq!(
            at(&mut t, 280, &[], &[], &[("a", 100)]),
            one("a", What::Down)
        );
        assert!(at(&mut t, 900, &[], &[], &[("a", 100)]).is_empty(), "said");
        assert_eq!(at(&mut t, 910, &["a"], &[], &[]), one("a", What::Back));
        assert!(at(&mut t, 920, &["a"], &[], &[]).is_empty());
        // a new client that never gets into the game is not back
        assert!(at(&mut t, 930, &[], &[], &[("a", 930)]).is_empty());
        assert!(at(&mut t, 940, &[], &[], &[]).is_empty());
        assert_eq!(at(&mut t, 1110, &[], &[], &[]), one("a", What::Down));
        assert_eq!(at(&mut t, 1120, &["a"], &[], &[]), one("a", What::Back));
        assert!(at(&mut t, 9999, &[], &[], &[("elsewhere", 0)]).is_empty());
        // a quick rejoin says nothing at all
        assert!(at(&mut t, 11000, &[], &[], &[("a", 11000)]).is_empty());
        assert!(at(&mut t, 11010, &["a"], &[], &[]).is_empty());
        assert!(at(&mut t, 12000, &["a"], &[], &[]).is_empty());
    }

    #[test]
    fn a_bot_check_is_told_after_a_minute_also_after_a_drop() {
        let mut t = Told::default();
        let d = [("a", 0)];
        assert!(at(&mut t, 0, &[], &["a"], &d).is_empty());
        assert!(at(&mut t, 59, &[], &["a"], &d).is_empty());
        assert_eq!(at(&mut t, 60, &[], &["a"], &d), one("a", What::Check));
        assert!(
            at(&mut t, 500, &[], &["a"], &d).is_empty(),
            "not down as well"
        );
        assert_eq!(at(&mut t, 510, &["a"], &[], &[]), one("a", What::Back));
        // told as down first: the check is news the owner can act on
        assert_eq!(
            at(&mut t, 1200, &[], &[], &[("a", 1000)]),
            one("a", What::Down)
        );
        assert!(at(&mut t, 1210, &[], &["a"], &[("a", 1000)]).is_empty());
        assert_eq!(
            at(&mut t, 1270, &[], &["a"], &[("a", 1000)]),
            one("a", What::Check)
        );
    }

    #[test]
    fn a_message_that_did_not_go_out_is_said_again_if_it_still_holds() {
        let mut t = Told::default();
        let n = at(&mut t, 200, &[], &[], &[("a", 0)]);
        t.unsay(&n);
        assert_eq!(at(&mut t, 230, &[], &[], &[("a", 0)]), n);
        let back = at(&mut t, 240, &["a"], &[], &[]);
        t.unsay(&back);
        assert_eq!(at(&mut t, 270, &["a"], &[], &[]), back);
        // back before it could be told as down: nothing to say
        let n = at(&mut t, 900, &[], &[], &[("b", 0)]);
        t.unsay(&n);
        assert!(at(&mut t, 930, &["b"], &[], &[]).is_empty());
    }

    #[test]
    fn messages_name_accounts_only_when_allowed() {
        let news = [
            ("a".to_owned(), What::Down),
            ("b".to_owned(), What::Down),
            ("c".to_owned(), What::Check),
            ("d".to_owned(), What::Back),
        ];
        let named = text(&news, &|id| Some(plain(&format!("x_{id}`*"))));
        assert_eq!(
            named,
            "`x_a*`, `x_b*` dropped out and are not back in the game.\n\
             `x_c*` waits at Roblox's bot check. Answer it in its window.\n\
             `x_d*` is back in the game."
        );
        let anon = text(&news, &|_| None);
        assert!(anon.starts_with("2 accounts dropped out"), "{anon}");
        assert!(anon.contains("An account waits"), "{anon}");
    }

    const TOKEN: &str = "abcdefghijABCDEFGHIJ0123456789_-abcdefghijABCDEFGHIJ0123456789_-abcd";

    #[test]
    fn only_a_discord_webhook_link_is_taken() {
        let ok = format!("https://discord.com/api/webhooks/123456789012345678/{TOKEN}");
        assert_eq!(parse_link(&format!("  {ok}\n")).unwrap().as_str(), ok);
        assert!(parse_link(&ok.replace("discord.com", "discordapp.com")).is_some());
        for bad in [
            ok.replace("https", "http"),
            ok.replace("discord.com", "discord.com.evil.example"),
            ok.replace("discord.com", "evil.example"),
            ok.replace("discord.com", "evil.discord.com"),
            ok.replace("discord.com", "discord.com:8443"),
            ok.replace("discord.com", "discord.com@evil.example"),
            ok.replace("discord.com", "me:pw@discord.com"),
            ok.replace("/api/webhooks/", "/api/users/"),
            ok.replace("/api/webhooks/", "/api/webhooks/../"),
            format!("{ok}/github"),
            format!("{ok}?wait=true"),
            format!("{ok}#x"),
            ok.replace(TOKEN, "short"),
            ok.replace("123456789012345678", "12x"),
            String::new(),
        ] {
            assert!(parse_link(&bad).is_none(), "{bad}");
        }
    }

    #[tokio::test]
    async fn posts_without_pings_or_redirects_and_never_shows_the_link() {
        use axum::{http::StatusCode, response::Redirect, routing::post as on, Json, Router};
        let got: std::sync::Arc<Mutex<Vec<serde_json::Value>>> = Default::default();
        let g = got.clone();
        let app = Router::new()
            .route(
                "/ok",
                on(move |Json(v): Json<serde_json::Value>| async move {
                    lock(&g).push(v);
                    StatusCode::NO_CONTENT
                }),
            )
            .route("/gone", on(|| async { StatusCode::NOT_FOUND }))
            .route("/moved", on(|| async { Redirect::temporary("/ok") }))
            .route(
                "/slow",
                on(|| async { (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "12.5")]) }),
            );
        let url = crate::roblox::mock_url(app).await;
        post(&format!("{url}/ok"), "hi @everyone").await.unwrap();
        {
            let v = lock(&got);
            assert_eq!(v[0]["content"], "hi @everyone");
            assert_eq!(v[0]["allowed_mentions"], serde_json::json!({"parse": []}));
        }
        assert!(post(&format!("{url}/gone"), "x").await.is_err());
        assert!(post(&format!("{url}/moved"), "x").await.is_err());
        assert_eq!(lock(&got).len(), 1, "a redirect is not followed");
        assert_eq!(post(&format!("{url}/slow"), "x").await.unwrap_err().1, 12);
        let (e, _) = post("http://127.0.0.1:1/SECRET", "x").await.unwrap_err();
        assert!(!e.contains("SECRET") && !e.contains("127.0.0.1"), "{e}");
    }

    #[test]
    fn the_link_is_stored_encrypted_and_only_its_end_is_shown() {
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_state(
            d.path(),
            crate::roblox::RobloxClient::new(crate::roblox::BaseUrls::prod()),
        );
        *lock(&st.os_wrap) = Some(std::sync::Arc::new(crate::vault::oswrap::FakeOsWrap));
        *lock(&STATE) = State::default();
        assert!(status(&st).hint.is_none());
        assert_eq!(
            save(&st, Some("https://evil.example/x")),
            Err(NOT_A_LINK.into())
        );
        let l = format!("https://discord.com/api/webhooks/123456789012345678/{TOKEN}");
        save(&st, Some(&l)).unwrap();
        let raw = std::fs::read(file(&st)).unwrap();
        let has = |s: &str| raw.windows(s.len()).any(|w| w == s.as_bytes());
        assert!(!has(TOKEN) && !has("discord"));
        assert_eq!(status(&st).hint.as_deref(), Some("abcd"));
        assert!(!crate::logging::redact(&format!("x {l} y")).contains(TOKEN));
        *lock(&STATE) = State::default(); // as after a restart
        assert_eq!(status(&st).hint.as_deref(), Some("abcd"));
        save(&st, None).unwrap();
        assert!(!file(&st).exists() && status(&st).hint.is_none());
        *lock(&STATE) = State::default();
        std::fs::write(file(&st), b"junk").unwrap();
        assert!(status(&st).hint.is_none(), "unreadable: off");
    }
}
