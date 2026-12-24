//! Viewer side: list the tailnet's other computers, pair with one, hand the webview what it
//! needs to open the session socket. Tokens are stored OS-wrapped (DPAPI / keychain) in
//! `remote-keys.bin`, keyed by the peer's Tailscale IPv4, like the friend secrets.

use super::{bind_ok, clean_name, valid_token};
use crate::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::time::Duration;
use tauri::Manager;

const KEYS_FILE: &str = "remote-keys.bin";
const PROBE: Duration = Duration::from_millis(1500);

static PUSH_WAKE: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

/// Wake the paired-computer push loop (vault unlock, pairing, or remote settings change).
pub fn wake_push() {
    PUSH_WAKE.notify_one();
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Peer {
    pub name: String,
    /// windows | macos | linux | ios | android | other
    pub os: String,
    pub ip: String,
    pub online: bool,
    /// The device name RMI answered `hello` with; `None`: no RMI remote there.
    pub rmi: Option<String>,
    pub paired: bool,
    /// Someone is connected to it right now.
    pub busy: bool,
    /// Its screen can be connected to: false when it listens only for account sync.
    pub screen: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Peers {
    pub installed: bool,
    pub running: bool,
    /// The `quick` answer: no computer was asked for its RMI yet.
    pub checking: bool,
    pub peers: Vec<Peer>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connect {
    pub url: String,
    /// Secret: sent as the socket's first message, never in the URL.
    pub token: String,
    pub name: String,
}

fn os_of(s: &str) -> &'static str {
    match s.to_ascii_lowercase().as_str() {
        "windows" => "windows",
        "macos" => "macos",
        "linux" => "linux",
        "ios" => "ios",
        "android" => "android",
        _ => "other",
    }
}

/// Parsed `tailscale status --json`: extracted in a single JSON parse.
#[derive(Debug, Clone, Default)]
pub(crate) struct ParsedStatus {
    pub running: bool,
    pub self_ipv4: Option<Ipv4Addr>,
    pub peers: Vec<Peer>,
}

/// Parse `tailscale status --json` once into running state, self IPv4, and sorted peers.
pub(crate) fn parse_status(json: &str) -> ParsedStatus {
    let v: Value = serde_json::from_str(json).unwrap_or_default();
    let running = v["BackendState"] == "Running";
    let self_ipv4 = v
        .pointer("/Self/TailscaleIPs")
        .and_then(Value::as_array)
        .and_then(|a| {
            a.iter()
                .filter_map(|x| x.as_str()?.parse::<Ipv4Addr>().ok())
                .next()
        });
    let mut peers: Vec<Peer> = v["Peer"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, p)| {
            let ip = p["TailscaleIPs"]
                .as_array()?
                .iter()
                .filter_map(|i| i.as_str()?.parse::<Ipv4Addr>().ok())
                .find(|i| bind_ok(*i))?;
            let dns_label = p["DNSName"].as_str().and_then(|d| d.split('.').next());
            let name = p["HostName"]
                .as_str()
                // every iPhone calls itself "localhost"
                .filter(|h| !h.is_empty() && *h != "localhost")
                .or(dns_label)
                .map(clean_name)
                .unwrap_or_else(|| ip.to_string());
            Some(Peer {
                name,
                os: os_of(p["OS"].as_str().unwrap_or_default()).into(),
                ip: ip.to_string(),
                online: p["Online"] == true,
                rmi: None,
                paired: false,
                busy: false,
                screen: false,
            })
        })
        .collect();
    peers.sort_by_key(|p| p.name.to_lowercase());
    ParsedStatus {
        running,
        self_ipv4,
        peers,
    }
}

/// `tailscale status --json`: (running, peers with a 100.64/10 IPv4), sorted by name.
pub fn parse_peers(json: &str) -> (bool, Vec<Peer>) {
    let s = parse_status(json);
    (s.running, s.peers)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Key {
    pub(super) token: String,
    pub(super) name: String,
}

type Keys = BTreeMap<String, Key>;

fn keys_path(st: &AppState) -> std::path::PathBuf {
    st.paths.root.join(KEYS_FILE)
}

/// Blocking (keyring / DPAPI).
fn load_keys(st: &AppState) -> Result<Keys, String> {
    let path = keys_path(st);
    let b = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Keys::new()),
        Err(e) => return Err(format!("Could not read the saved device keys: {e}")),
    };
    let os = st.os().map_err(|e| e.to_string())?;
    Ok(decode_keys(&path, os.unwrap(&b).map_err(|e| e.to_string())))
}

/// The keys in `plain`. Undecryptable (a Windows reset, another user profile) or unreadable:
/// those tokens are lost anyway, so the file is set aside as `.bad` and pairing starts
/// fresh instead of failing forever (and never dropping other devices on the next save).
fn decode_keys(path: &std::path::Path, plain: Result<zeroize::Zeroizing<Vec<u8>>, String>) -> Keys {
    // never the serde text: it can quote a token ("invalid type: string \"<token>\"")
    let parse = |p: zeroize::Zeroizing<Vec<u8>>| {
        serde_json::from_slice::<Keys>(&p).map_err(|_| "not valid device keys".to_owned())
    };
    match plain.and_then(parse) {
        Ok(keys) => {
            for k in keys.values() {
                crate::logging::register_secret(&k.token);
            }
            keys
        }
        Err(e) => {
            let bad = path.with_extension(format!("bin.bad-{}", super::unix_secs()));
            match std::fs::rename(path, &bad) {
                Ok(()) => {
                    log::error!("remote: {KEYS_FILE} unreadable ({e}); kept as .bad, pair again")
                }
                Err(re) => {
                    log::error!("remote: {KEYS_FILE} unreadable ({e}), not set aside ({re})")
                }
            }
            Keys::new()
        }
    }
}

/// The keys as last decrypted, with the file's modified time: `push_running` runs every few
/// seconds and must not ask the OS secret store each time. Blocking on a changed file.
/// ponytail: keys that could not be read count as none until the file changes or the app
/// restarts (no asking the secret store again every round); pairing reads them afresh.
static KEYS_CACHE: std::sync::Mutex<Option<(std::time::SystemTime, Keys)>> =
    std::sync::Mutex::new(None);

fn cached_keys(st: &AppState) -> Keys {
    let Ok(at) = std::fs::metadata(keys_path(st)).and_then(|m| m.modified()) else {
        return Keys::new(); // no file: paired with nobody
    };
    let cache = || {
        KEYS_CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    if let Some((_, keys)) = cache().as_ref().filter(|(t, _)| *t == at) {
        return keys.clone();
    }
    // off the cache lock: the OS secret store can stall
    let keys = load_keys(st).unwrap_or_default();
    *cache() = Some((at, keys.clone()));
    keys
}

/// Names of the computers paired with this one, either way round (`report` takes them out of the
/// log). Blocking.
pub(crate) fn peer_names(st: &AppState) -> Vec<String> {
    let mine = cached_keys(st).into_values().map(|k| k.name);
    let theirs = st.remote.status().paired.into_iter().map(|p| p.name);
    mine.chain(theirs).collect()
}

fn invalidate_keys_cache() {
    *KEYS_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// Held around every load-change-save of the keys file (two at once would drop one's change).
fn keys_lock() -> std::sync::MutexGuard<'static, ()> {
    static KEYS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    KEYS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What this computer last started for each host's queued send (by its IP): when, the send's
/// op id, the ids. Repeated in every report to it for `HANDOVER_WAIT`: one lost report must
/// not leave the send waiting there while the accounts run in both places.
static LAUNCHED: std::sync::Mutex<Launched> = std::sync::Mutex::new(BTreeMap::new());

type Launched = BTreeMap<String, (std::time::Instant, Value, Vec<u64>)>;

fn launched() -> std::sync::MutexGuard<'static, Launched> {
    LAUNCHED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Adds the last `launched` answer for `ip` (still within the wait) to a report body.
fn add_launched(b: &mut Value, ip: &str) {
    let mut l = launched();
    l.retain(|_, e| e.0.elapsed() < super::HANDOVER_WAIT);
    if let Some((_, op, ids)) = l.get(ip) {
        b["launched"] = json!(ids);
        b["launchedOp"] = op.clone(); // which send this answers
    }
}

/// The report body: this computer's name and the user ids with a client here. `None` while
/// locked. Blocking.
pub(super) fn report_body(st: &AppState) -> Option<Value> {
    let ids = super::handover::running_ids(st)?;
    let name = st.remote.device_name();
    let can = super::handover::can_launch(st);
    Some(json!({ "name": name, "userIds": ids, "canHandOver": true, "canLaunch": can }))
}

/// One report to `ip`: its answer (`{}` from an older RMI), `None` on any failure.
async fn report(c: &reqwest::Client, ip: &str, port: u16, k: &Key, body: &Value) -> Option<Value> {
    let r = c
        .post(format!("http://{ip}:{port}/v1/remote/running"))
        .bearer_auth(&k.token)
        .json(body)
        .send()
        .await
        .ok()?;
    r.error_for_status().ok()?.json().await.ok()
}

/// Keeps what `ip` says it runs (an older RMI says nothing).
fn note_answer(app: &tauri::AppHandle, ip: &str, k: &Key, v: &Value) {
    let Ok(ids) = serde_json::from_value::<Vec<u64>>(v["userIds"].clone()) else {
        return;
    };
    let name = Some(clean_name(v["name"].as_str().unwrap_or_default()))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| k.name.clone());
    let launch = v["canLaunch"] == true;
    app.state::<AppState>()
        .remote
        .note_host(ip, &name, ids, launch);
}

/// Tell every computer this one is paired with which Roblox accounts (user ids) have a client
/// here, and run account sync, reusing one Tailscale status lookup per round.
/// Returns `true` when unlocked with paired keys (keep ticking every `PUSH_EVERY`), or `false`
/// when locked or unpaired (park on `PUSH_WAKE` with zero background wakeups or disk stats).
pub async fn push_tick(app: &tauri::AppHandle) -> bool {
    let prep = blocking(app, |st| {
        // Vault first (cheap lock): a locked app never asks the OS secret store or stats disk.
        if crate::commands::guard(&st.vault).is_none() {
            return Ok(None);
        }
        let keys = cached_keys(st);
        if keys.is_empty() {
            return Ok(None);
        }
        let Some((me, keys)) = tailnet(keys) else {
            return Ok(Some(None));
        };
        let body = report_body(st);
        let digest = crate::accounts::mirror::local_digest(st);
        Ok(Some(Some((keys, body, digest, st.remote.port(), me))))
    })
    .await;
    let Ok(Some(ready)) = prep else {
        return false;
    };
    let Some((keys, body, digest, port, me)) = ready else {
        return true; // paired & unlocked, just waiting for Tailscale / peers
    };
    let Ok(c) = client_from(Some(me)) else {
        return true;
    };
    if let Some(body) = body {
        push_running_with(app, &c, &keys, body, port).await;
    }
    if let Some(mine) = digest {
        push_accounts_with(app, &c, &keys, mine, port).await;
    }
    true
}

/// Event-driven paired-computer push loop: ticks every `PUSH_EVERY` only while unlocked and
/// paired with at least one computer; parks on `PUSH_WAKE` otherwise.
pub fn spawn_push(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let notified = PUSH_WAKE.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            if !push_tick(&app).await {
                notified.await;
                continue;
            }
            tokio::select! {
                _ = notified => {}
                _ = tokio::time::sleep(super::PUSH_EVERY) => {}
            }
        }
    });
}

async fn push_running_with(
    app: &tauri::AppHandle,
    c: &reqwest::Client,
    keys: &Keys,
    body: Value,
    port: u16,
) {
    // All at once: computers that are off must not delay the report to the ones that are on.
    // An older RMI (404), a computer that is off or no longer paired: try again next time.
    let sends = keys.iter().map(|(ip, k)| {
        let mut body = body.clone();
        add_launched(&mut body, ip);
        async move {
            let mut v = report(c, ip, port, k, &body).await?;
            // An ask can ride any answer, a follow-up's too (the host asks once): acted on,
            // a few rounds at most.
            for _ in 0..3 {
                note_answer(app, ip, k, &v);
                let asked = |f: &str| {
                    let mut ids: Vec<u64> =
                        serde_json::from_value(v[f].clone()).unwrap_or_default();
                    ids.truncate(super::MAX_RUNNING);
                    ids
                };
                let (want, go, op) = (asked("handover"), asked("launch"), v["launchOp"].clone());
                if want.is_empty() && go.is_empty() {
                    return Some(());
                }
                // Released / launched here, then one more report right away so that computer
                // sees them gone, and which started (`launched`, empty when none: it stops
                // waiting).
                let (h, from) = (app.clone(), ip.clone());
                let body = tauri::async_runtime::spawn_blocking(move || {
                    let st = h.state::<AppState>();
                    if !want.is_empty() {
                        super::handover::release(st.inner(), &want);
                    }
                    if !go.is_empty() {
                        let s =
                            super::handover::launch_saved(&h, &go, super::handover::LAUNCH_WAIT)
                                .unwrap_or_default();
                        // runs here now: not offered as running there until its next answer
                        st.remote.c.forget(&from, &s);
                        launched().insert(from.clone(), (std::time::Instant::now(), op, s));
                    }
                    let mut b = report_body(st.inner())?;
                    add_launched(&mut b, &from);
                    Some(b)
                })
                .await
                .ok()??;
                v = report(c, ip, port, k, &body).await?;
            }
            note_answer(app, ip, k, &v);
            Some(())
        }
    });
    futures_util::future::join_all(sends).await;
}

/// After the last account swap with each computer (by its IP): this computer's digest and
/// that one's. A round where neither changed since would swap the same lists again for
/// nothing (one that cannot settle, such as an account a friend added on one side, would
/// otherwise repeat every round), so it is skipped.
static SWAPPED: std::sync::Mutex<BTreeMap<String, (String, String)>> =
    std::sync::Mutex::new(BTreeMap::new());

fn swapped() -> std::sync::MutexGuard<'static, BTreeMap<String, (String, String)>> {
    SWAPPED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A whole list may take a while on a slow link; the digest check uses `PROBE`.
const SWAP_WAIT: Duration = Duration::from_secs(15);

#[derive(Deserialize)]
pub(super) struct SyncAnswer {
    pub(super) digest: String,
    #[serde(default)]
    pub(super) set: Option<crate::accounts::mirror::Wire>,
}

#[derive(Serialize)]
struct SyncBody<'a> {
    set: &'a crate::accounts::mirror::Wire,
}

/// `POST /v1/remote/accounts` to `ip`; its answer, `None` on any failure (sync off or locked
/// there, an older RMI, unreachable, an answer over `MAX_BYTES`).
pub(super) async fn sync_post(
    c: &reqwest::Client,
    ip: &str,
    port: u16,
    k: &Key,
    body: Vec<u8>,
    wait: Duration,
) -> Option<SyncAnswer> {
    let mut r = c
        .post(format!("http://{ip}:{port}/v1/remote/accounts"))
        .timeout(wait)
        .bearer_auth(&k.token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let max = crate::accounts::mirror::MAX_BYTES;
    let mut b = zeroize::Zeroizing::new(Vec::new());
    while let Some(chunk) = r.chunk().await.ok()? {
        if b.len() + chunk.len() > max {
            return None;
        }
        b.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&b).ok()
}

/// One account sync round with `ip`: compare digests, and when they differ send this
/// computer's list, merge the answer (that computer's list after merging ours) here.
/// Returns `Some(new_digest)` if the local digest changed so subsequent peers see it.
async fn sync_with(
    app: &tauri::AppHandle,
    c: &reqwest::Client,
    ip: &str,
    port: u16,
    k: &Key,
    mine: &str,
) -> Option<String> {
    let theirs = sync_post(c, ip, port, k, b"{}".to_vec(), PROBE)
        .await?
        .digest;
    let same = (mine.to_owned(), theirs.clone());
    if theirs == mine || swapped().get(ip) == Some(&same) {
        return None;
    }
    // the lock generation before the list leaves: a lock meanwhile drops the answer
    let (body, sent_digest, start) = blocking(app, |st| {
        let start = crate::commands::Gen::now(&st.lock_gen);
        let d = crate::accounts::mirror::local_digest(st);
        Ok(crate::accounts::mirror::local_export(st)
            .zip(d)
            .map(|(w, d)| {
                (
                    crate::vault::json_wiped(&SyncBody { set: &w }, false),
                    d,
                    start,
                )
            }))
    })
    .await
    .ok()??;
    if body.len() > crate::accounts::mirror::MAX_BYTES {
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            log::warn!("account sync: this computer's list is over 8 MB and is not sent");
        }
        return None;
    }
    // ponytail: reqwest keeps its own copy of the body; ours is wiped
    let a = sync_post(c, ip, port, k, body.to_vec(), SWAP_WAIT).await?;
    let w = a.set.filter(crate::accounts::mirror::Wire::fits)?;
    let (h, from) = (app.clone(), k.name.clone());
    let (before_merge, (_, after)) = tauri::async_runtime::spawn_blocking(move || {
        let before = crate::accounts::mirror::local_digest(h.state::<AppState>().inner());
        let merged = crate::accounts::mirror::merge_into(&h, &w, &from, start)?;
        Some((before, merged))
    })
    .await
    .ok()??;
    // Only cache `(after, a.digest)` when peers converged or no concurrent local edit happened
    // while the swap was in flight (otherwise the peer is missing our local edit!).
    if after == a.digest || before_merge.as_deref() == Some(sent_digest.as_str()) {
        swapped().insert(ip.to_owned(), (after.clone(), a.digest));
    }
    (after != mine).then_some(after)
}

async fn push_accounts_with(
    app: &tauri::AppHandle,
    c: &reqwest::Client,
    keys: &Keys,
    mut mine: String,
    port: u16,
) {
    // Run sequentially so updates merged from peer A propagate immediately to peer B
    // and `SWAPPED` never caches a post-merge digest that peer B has not seen.
    for (ip, k) in keys {
        if let Some(updated) = sync_with(app, c, ip, port, k, &mine).await {
            mine = updated;
        }
    }
}

/// Run here, direct: asks `ip` (this one holds its token) to close `ids`; the ids it let go.
pub(super) async fn hand_over(
    app: &tauri::AppHandle,
    ip: String,
    name: String,
    ids: Vec<u64>,
) -> Result<Vec<u64>, String> {
    ask(app, "handover", "released", ip, name, ids).await
}

/// Run on, direct: asks `ip` (this one holds its token) to launch `ids`; the ids it started.
pub(super) async fn launch_on(
    app: &tauri::AppHandle,
    ip: String,
    name: String,
    ids: Vec<u64>,
) -> Result<Vec<u64>, String> {
    ask(app, "launch", "started", ip, name, ids).await
}

/// `POST /v1/remote/{route}` with `ids` to `ip`; the ids in the answer's `field`.
async fn ask(
    app: &tauri::AppHandle,
    route: &str,
    field: &str,
    ip: String,
    name: String,
    ids: Vec<u64>,
) -> Result<Vec<u64>, String> {
    let unreachable = || format!("Could not reach {name}.");
    let k = ip.clone();
    // Bind to Tailscale's local IPv4 while Tailscale is Running so Bearer tokens never leave
    // over LAN/ISP CGNAT if Tailscale went down mid-window.
    let (key, me) = blocking(app, move |st| {
        Ok(cached_keys(st).remove(&k).zip(tailscale_self_ip()))
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(unreachable)?;
    let port = app.state::<AppState>().remote.port();
    let r = client_from(Some(me))?
        .post(format!("http://{ip}:{port}/v1/remote/{route}"))
        .timeout(super::HANDOVER_WAIT) // closing clients takes a few seconds
        .bearer_auth(&key.token)
        .json(&json!({ "userIds": ids }))
        .send()
        .await
        .map_err(|_| unreachable())?;
    match r.status().as_u16() {
        200 => {
            let v: Value = r.json().await.map_err(|_| unreachable())?;
            serde_json::from_value(v[field].clone()).map_err(|_| unreachable())
        }
        404 => Err(format!("Update RMI on {name} first.")),
        409 => Err(format!("RMI is locked on {name}.")),
        _ => Err(unreachable()),
    }
}

/// Blocking.
fn save_keys(st: &AppState, keys: &Keys) -> Result<(), String> {
    let os = st.os().map_err(|e| e.to_string())?;
    let plain = zeroize::Zeroizing::new(serde_json::to_vec(keys).map_err(|e| e.to_string())?);
    let blob = os.wrap(&plain).map_err(|e| e.to_string())?;
    crate::vault::store::write_atomic(&keys_path(st), &blob, crate::vault::store::Backup::Skip)
        .map_err(|e| e.to_string())?;
    invalidate_keys_cache();
    Ok(())
}

async fn blocking<T: Send + 'static>(
    app: &tauri::AppHandle,
    f: impl FnOnce(&AppState) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let h = app.clone();
    tauri::async_runtime::spawn_blocking(move || f(h.state::<AppState>().inner()))
        .await
        .map_err(|e| e.to_string())?
}

fn peer_ip(ip: &str) -> Result<Ipv4Addr, String> {
    ip.parse()
        .ok()
        .filter(|i| bind_ok(*i))
        .ok_or_else(|| "That is not a Tailscale address.".into())
}

/// HTTP client whose connections leave from `me` (this computer's Tailscale address) when given.
/// No redirects: an answer that points elsewhere must never get a body sent on (an account list
/// carries cookies). Cached per local IP so repeated 10-15 s polls reuse keep-alive connections.
fn client_from(me: Option<Ipv4Addr>) -> Result<reqwest::Client, String> {
    static CLIENTS: std::sync::Mutex<Option<(Option<Ipv4Addr>, reqwest::Client)>> =
        std::sync::Mutex::new(None);
    {
        let g = CLIENTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((ip, c)) = g.as_ref() {
            if *ip == me {
                return Ok(c.clone());
            }
        }
    }
    let mut b = reqwest::Client::builder()
        .timeout(PROBE)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none());
    if let Some(ip) = me {
        b = b.local_address(std::net::IpAddr::V4(ip));
    }
    let c = b.build().map_err(|e| e.to_string())?;
    *CLIENTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((me, c.clone()));
    Ok(c)
}

/// This computer's Tailscale IPv4 from the shared 5 s status cache. Blocking.
pub(super) fn cached_self_ipv4() -> Option<Ipv4Addr> {
    status_cached()?.self_ipv4
}

/// This computer's Tailscale IPv4 while Tailscale is Running. Blocking.
fn tailscale_self_ip() -> Option<Ipv4Addr> {
    let s = status_cached()?;
    if !s.running {
        return None;
    }
    s.self_ipv4.filter(|i| bind_ok(*i))
}

type StatusCache = Option<(std::time::Instant, Option<std::sync::Arc<ParsedStatus>>)>;
static STATUS_CACHE: std::sync::Mutex<StatusCache> = std::sync::Mutex::new(None);

fn store_status_cache(parsed: Option<std::sync::Arc<ParsedStatus>>) {
    *STATUS_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        Some((std::time::Instant::now(), parsed));
}

/// `tailscale status --json`, asked and parsed at most every 5 s (both 15 s pushes use it). Blocking.
fn status_cached() -> Option<std::sync::Arc<ParsedStatus>> {
    {
        let c = STATUS_CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, parsed)) = c
            .as_ref()
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(5))
        {
            return parsed.clone();
        }
    }
    let parsed = crate::friend::tailscale::status_json()
        .as_deref()
        .map(parse_status)
        .map(std::sync::Arc::new);
    store_status_cache(parsed.clone());
    parsed
}

/// This computer's Tailscale IPv4 and the paired computers Tailscale lists as peers right now.
/// Reports and account lists go only through the tunnel to a computer Tailscale vouches for:
/// with Tailscale off or logged out nothing is sent (a 100.x address would otherwise be tried
/// over whatever network the computer is on). Blocking.
fn tailnet(keys: Keys) -> Option<(Ipv4Addr, Keys)> {
    let s = status_cached()?;
    if !s.running {
        return None;
    }
    let me = s.self_ipv4.filter(|i| bind_ok(*i))?;
    let listed: std::collections::HashSet<&str> = s.peers.iter().map(|p| p.ip.as_str()).collect();
    let keys: Keys = keys
        .into_iter()
        .filter(|(ip, _)| listed.contains(ip.as_str()))
        .collect();
    (!keys.is_empty()).then_some((me, keys))
}

/// What a peer's RMI answers `hello` with, if it does.
struct Hello {
    name: String,
    /// In a session.
    busy: bool,
    /// Its screen can be connected to (an older RMI does not say: it only listened for that).
    screen: bool,
}

async fn hello(c: &reqwest::Client, ip: &str, port: u16) -> Option<Hello> {
    let v: Value = c
        .get(format!("http://{ip}:{port}/v1/remote/hello"))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    (v["app"] == "rmi" && v["proto"] == 1).then(|| Hello {
        name: clean_name(v["name"].as_str().unwrap_or("RMI")),
        busy: v["busy"] == true,
        screen: v["screen"] != false,
    })
}

/// Paired computers no longer in the tailnet: listed offline so their token can be removed.
fn add_gone(peers: &mut Vec<Peer>, keys: &Keys) {
    let have: std::collections::HashSet<String> = peers.iter().map(|p| p.ip.clone()).collect();
    for (ip, k) in keys {
        if !have.contains(ip) {
            peers.push(Peer {
                name: k.name.clone(),
                os: "other".into(),
                ip: ip.clone(),
                online: false,
                rmi: None,
                paired: true,
                busy: false,
                screen: false,
            });
        }
    }
}

/// `quick`: only what Tailscale knows. Asking each computer takes up to `PROBE`.
#[tauri::command]
pub async fn remote_peers(app: tauri::AppHandle, quick: Option<bool>) -> Result<Peers, String> {
    let quick = quick == Some(true);
    let (installed, parsed, keys) = blocking(&app, |st| {
        let status = crate::friend::tailscale::status_json();
        let (installed, parsed) = match status.as_deref() {
            Some(j) => (true, Some(std::sync::Arc::new(parse_status(j)))),
            None => (crate::friend::tailscale::installed(), None),
        };
        store_status_cache(parsed.clone());
        let keys = if parsed.as_ref().is_some_and(|p| p.running) {
            cached_keys(st)
        } else {
            Keys::new()
        };
        Ok((installed, parsed, keys))
    })
    .await?;
    let Some(parsed) = parsed.filter(|p| p.running) else {
        return Ok(Peers {
            installed,
            running: false,
            checking: false,
            peers: Vec::new(),
        });
    };
    let me = parsed.self_ipv4.filter(|i| bind_ok(*i));
    let mut peers = parsed.peers.clone();
    let port = app.state::<AppState>().remote.port();
    let c = client_from(me)?;
    let mut set = tokio::task::JoinSet::new();
    // there is no RMI for phones: asking one only waits `PROBE` out
    let asked = |p: &Peer| !quick && p.online && !matches!(p.os.as_str(), "ios" | "android");
    for (i, p) in peers.iter().enumerate().filter(|(_, p)| asked(p)) {
        let (c, ip) = (c.clone(), p.ip.clone());
        set.spawn(async move { (i, hello(&c, &ip, port).await) });
    }
    while let Some(Ok((i, h))) = set.join_next().await {
        if let Some(h) = h {
            peers[i].rmi = Some(h.name);
            peers[i].busy = h.busy;
            peers[i].screen = h.screen;
        }
    }
    for p in &mut peers {
        p.paired = keys.contains_key(&p.ip);
    }
    add_gone(&mut peers, &keys);
    Ok(Peers {
        installed,
        running: true,
        checking: quick,
        peers,
    })
}

/// Trades the code shown on `ip` for a token and saves it; returns the peer's name.
#[tauri::command]
pub async fn remote_pair(
    app: tauri::AppHandle,
    ip: String,
    code: String,
) -> Result<String, String> {
    let ip = peer_ip(&ip)?;
    let st = app.state::<AppState>();
    let (port, me) = (st.remote.port(), st.remote.device_name());
    // before the code is spent: a keys file that cannot be read must not cost a pairing,
    // and pairing codes only leave through the active Tailscale tunnel
    let self_ip = blocking(&app, |st| {
        load_keys(st)?;
        tailscale_self_ip().ok_or_else(|| "Tailscale is not running on this computer.".to_owned())
    })
    .await?;
    let r = client_from(Some(self_ip))?
        .post(format!("http://{ip}:{port}/v1/remote/pair"))
        .json(&json!({ "code": code, "name": me }))
        // the code works once: a slow answer must not cost it (`PROBE` is for quick checks)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|_| {
            "Could not reach that computer. Check RMI is running there with remote access on."
                .to_owned()
        })?;
    let ok = r.status().is_success();
    let v: Value = r.json().await.unwrap_or_default();
    if !ok {
        // RMI's codes in RMI's words: text from a node not yet trusted is never shown
        let msg = match v.pointer("/error/code").and_then(Value::as_str) {
            Some("no_code") => "Show a pairing code on that computer first.",
            Some("bad_code") => "Wrong code. Check it and try again.",
            Some("off") => "Remote access is switched off on that computer.",
            Some("save_failed") => "That computer could not save the pairing. Try again.",
            _ => "Pairing failed. Try again.",
        };
        return Err(msg.into());
    }
    let token = v["token"]
        .as_str()
        .filter(|t| valid_token(t))
        .ok_or("That computer gave an invalid answer.")?
        .to_owned();
    crate::logging::register_secret(&token);
    let name = Some(clean_name(v["name"].as_str().unwrap_or_default()))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| ip.to_string());
    let (k, n) = (ip.to_string(), name.clone());
    blocking(&app, move |st| {
        let _g = keys_lock();
        let mut keys = load_keys(st)?;
        keys.insert(k, Key { token, name: n });
        save_keys(st, &keys)
    })
    .await?;
    wake_push();
    Ok(name)
}

/// macOS WebKit treats `tauri://localhost` as a secure page and blocks `ws://` to anything but
/// loopback (mixed content), so the viewer connects to a loopback relay (one per peer, kept for
/// the app's life) that forwards to the peer with the Host its DNS-rebinding guard expects.
#[cfg(target_os = "macos")]
async fn relay(to: std::net::SocketAddrV4) -> Result<u16, String> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    static RELAYS: Mutex<Option<HashMap<std::net::SocketAddrV4, u16>>> = Mutex::new(None);
    let relays = || {
        RELAYS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    if let Some(p) = relays().get_or_insert_with(HashMap::new).get(&to) {
        return Ok(*p);
    }
    let l = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    // two calls at once: the first one's relay is kept, this listener is dropped
    let kept = *relays()
        .get_or_insert_with(HashMap::new)
        .entry(to)
        .or_insert(port);
    if kept != port {
        return Ok(kept);
    }
    tokio::spawn(async move {
        while let Ok((mut a, _)) = l.accept().await {
            tokio::spawn(async move {
                // the HTTP upgrade request; the viewer sends nothing more before the 101. A
                // client that stalls before its end is dropped.
                let mut head = Vec::new();
                let mut b = [0u8; 4096];
                let read = async {
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match a.read(&mut b).await {
                            Ok(n @ 1..) if head.len() < 16384 => head.extend_from_slice(&b[..n]),
                            _ => return false,
                        }
                    }
                    true
                };
                if !matches!(tokio::time::timeout(PROBE * 4, read).await, Ok(true)) {
                    return;
                }
                let head = String::from_utf8_lossy(&head);
                // only the viewer's own upgrade: other loopback clients (a browser page) are
                // dropped before anything reaches the device
                let path = head
                    .strip_prefix("GET ")
                    .and_then(|r| r.split(' ').next())
                    .and_then(|p| p.split('?').next());
                let origin = head
                    .split("\r\n")
                    .filter_map(|l| l.split_once(':'))
                    .find(|(k, _)| k.eq_ignore_ascii_case("origin"))
                    .map(|(_, v)| v.trim());
                if path != Some("/v1/remote/ws")
                    || !origin.is_some_and(|o| super::origin_ok(Some(o)))
                {
                    return;
                }
                let head: String = head
                    .split_inclusive("\r\n")
                    .map(|l| {
                        if l.to_ascii_lowercase().starts_with("host:") {
                            format!("Host: {to}\r\n")
                        } else {
                            l.to_owned()
                        }
                    })
                    .collect();
                let me = tokio::task::spawn_blocking(tailscale_self_ip)
                    .await
                    .ok()
                    .flatten();
                let Some(me) = me else {
                    log::warn!("remote: relay aborted because Tailscale is not running");
                    return;
                };
                let conn = async {
                    let sock = tokio::net::TcpSocket::new_v4()?;
                    sock.bind(std::net::SocketAddr::V4(std::net::SocketAddrV4::new(me, 0)))?;
                    sock.connect(std::net::SocketAddr::V4(to)).await
                };
                let Ok(Ok(mut c)) = tokio::time::timeout(PROBE * 2, conn).await else {
                    log::warn!("remote: relay could not reach the device");
                    return;
                };
                let _ = (a.set_nodelay(true), c.set_nodelay(true)); // small input messages
                if c.write_all(head.as_bytes()).await.is_ok() {
                    let _ = tokio::io::copy_bidirectional(&mut a, &mut c).await;
                }
            });
        }
    });
    Ok(port)
}

/// What the viewer needs to open the session with `ip`.
#[tauri::command]
pub async fn remote_connect(app: tauri::AppHandle, ip: String) -> Result<Connect, String> {
    let ip = peer_ip(&ip)?;
    let port = app.state::<AppState>().remote.port();
    let key = blocking(&app, load_keys)
        .await?
        .remove(&ip.to_string())
        .ok_or("Pair with this computer first.")?;
    #[cfg(target_os = "macos")]
    let url = format!(
        "ws://127.0.0.1:{}/v1/remote/ws",
        relay(std::net::SocketAddrV4::new(ip, port)).await?
    );
    #[cfg(not(target_os = "macos"))]
    let url = format!("ws://{ip}:{port}/v1/remote/ws");
    Ok(Connect {
        url,
        token: key.token,
        name: key.name,
    })
}

/// Forget the token for `ip` (the other computer keeps its entry until removed there).
#[tauri::command]
pub async fn remote_forget(app: tauri::AppHandle, ip: String) -> Result<(), String> {
    let ip = peer_ip(&ip)?.to_string();
    // its answers and sync cache go too: Run here / Run on stop offering it at once
    app.state::<AppState>().remote.forget_host(&ip);
    swapped().remove(&ip);
    blocking(&app, move |st| {
        let _g = keys_lock();
        let mut keys = load_keys(st)?;
        if keys.remove(&ip).is_some() {
            save_keys(st, &keys)?;
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peers_parsed_filtered_sorted() {
        let j = json!({
            "BackendState": "Running",
            "Self": {"TailscaleIPs": ["100.100.1.1", "fd7a::1"]},
            "Peer": {
                "a": {"HostName": "zeta", "OS": "windows", "TailscaleIPs": ["100.64.0.9", "fd7a::9"], "Online": true},
                "b": {"HostName": "", "DNSName": "alpha.tail.ts.net.", "OS": "macOS", "TailscaleIPs": ["100.127.3.4"], "Online": false},
                "c": {"HostName": "gamma", "OS": "linux", "TailscaleIPs": ["192.168.1.5"]},
                "e": {"HostName": "localhost", "DNSName": "iphone.tail.ts.net.", "OS": "iOS", "TailscaleIPs": ["100.80.0.2"]},
                "d": {"HostName": "Phone\u{7}", "OS": "iOS", "TailscaleIPs": ["100.80.0.1"], "Online": true}
            }
        })
        .to_string();
        let (running, p) = parse_peers(&j);
        assert!(running);
        let names: Vec<_> = p.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["alpha", "iphone", "Phone", "zeta"]);
        assert_eq!(p[0].os, "macos");
        assert!(!p[0].online);
        assert_eq!(p[3].ip, "100.64.0.9");
        assert_eq!(p[2].os, "ios");
        let parsed = parse_status(&j);
        assert_eq!(parsed.running, running);
        assert_eq!(parsed.peers, p);
        assert_eq!(parsed.self_ipv4, Some(Ipv4Addr::new(100, 100, 1, 1)));
        assert_eq!(
            crate::friend::tailscale::self_ipv4(&j),
            Some(Ipv4Addr::new(100, 100, 1, 1))
        );
        let (running, p) = parse_peers(r#"{"BackendState":"Stopped"}"#);
        assert!(!running && p.is_empty());
        assert_eq!(parse_peers("not json").1, vec![]);
    }

    #[test]
    fn paired_but_gone_listed_offline() {
        let mut peers = parse_peers(
            &json!({"BackendState": "Running", "Peer": {"a": {"HostName": "here", "TailscaleIPs": ["100.64.0.9"], "Online": true}}})
                .to_string(),
        )
        .1;
        let key = |n: &str| Key {
            token: "t".into(),
            name: n.into(),
        };
        let keys = Keys::from([
            ("100.64.0.9".into(), key("here")),
            ("100.64.0.7".into(), key("Old PC")),
        ]);
        add_gone(&mut peers, &keys);
        assert_eq!(peers.len(), 2);
        assert_eq!(
            (peers[1].name.as_str(), peers[1].online, peers[1].paired),
            ("Old PC", false, true)
        );
    }

    #[test]
    fn unreadable_keys_set_aside_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(KEYS_FILE);
        let good = br#"{"100.64.0.9":{"token":"t","name":"PC"}}"#.to_vec();
        assert_eq!(decode_keys(&path, Ok(good.into())).len(), 1);
        for bad in [
            Err("DPAPI failed".to_owned()),
            Ok(b"not json".to_vec().into()),
        ] {
            std::fs::write(&path, b"blob").unwrap();
            assert!(decode_keys(&path, bad).is_empty());
            assert!(!path.exists(), "moved away");
            let kept = std::fs::read_dir(dir.path())
                .unwrap()
                .flatten()
                .find(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with("remote-keys.bin.bad-")
                })
                .unwrap();
            assert_eq!(std::fs::read(kept.path()).unwrap(), b"blob");
        }
    }

    #[test]
    fn only_tailscale_peer_addresses() {
        assert!(peer_ip("100.64.0.1").is_ok());
        for bad in ["127.0.0.1", "192.168.0.2", "100.128.0.1", "example.com", ""] {
            assert!(peer_ip(bad).is_err(), "{bad}");
        }
    }
}
