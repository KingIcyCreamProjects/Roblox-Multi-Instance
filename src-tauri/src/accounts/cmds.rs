//! Account IPC (docs/contracts/accounts.md). Secrets leave Rust only via `account_reveal`
//! and the clipboard in `account_copy`, both behind a 2-minute re-auth.

use super::*;
use crate::commands::{
    blocking, guard, keys, require_password, verr, with_vault, CmdResult, Gen, LOCKED, WAS_LOCKED,
};
use crate::roblox::{api::users, Secret};
use crate::vault::format::Mode;
use crate::AppState;
use futures_util::stream::{self, StreamExt};
use std::collections::HashSet;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

pub const REAUTH_REQUIRED: &str = "REAUTH_REQUIRED";
const REAUTH_SECS: i64 = 120;
// ponytail: the Undo toast shows 8 s but pauses on hover; Rust holds far longer so the toast is
// the only clock that matters. Exact sync would need a dismiss IPC.
const UNDO_SECS: u64 = 120;
const CLIPBOARD_SECS: u64 = 30;

pub(crate) fn emit_changed(app: &AppHandle) {
    if let Err(e) = app.emit("accounts://changed", ()) {
        log::warn!("could not emit accounts://changed: {e}");
    }
}

/// Run `f` on the payload and save; on any error the payload is rolled back. `start` is the
/// lock generation seen before slow work, so nothing lands in a vault re-opened since.
/// Changes are stamped for account sync (`mirror::stamp`) before the save.
pub(crate) fn mutate<T>(
    st: &AppState,
    start: Gen,
    f: impl FnOnce(&mut VaultPayload) -> CmdResult<T>,
) -> CmdResult<T> {
    // read before the vault lock: no settings lock is taken under it here
    let removals = super::mirror::on(st);
    let mut g = guard(&st.vault);
    start.check(&st.lock_gen)?; // before LOCKED: a lock since `start` reports WAS_LOCKED
    let v = g.as_mut().ok_or(LOCKED)?;
    let mut before = v.payload().clone();
    let r = f(v.payload_mut()).and_then(|t| {
        if v.payload() == &before {
            return Ok(t);
        }
        super::mirror::stamp(&before, v.payload_mut(), super::mirror::now_ms(), removals);
        // Undo only lasts `UNDO_SECS`: the newest backup must still hold a removed account
        let lost = v.payload().accounts.len() < before.accounts.len();
        let saved = if lost { v.save_backed() } else { v.save() };
        saved.map(|_| t).map_err(verr)
    });
    if r.is_err() {
        *v.payload_mut() = before;
    } else {
        before.wipe();
    }
    r
}

/// Roblox rejected `cookie` (401): mark `id` expired in whatever vault is open now, unless
/// that cookie was replaced meanwhile. `Ok(true)` = changed; the caller emits `accounts://changed`.
pub(crate) fn expire_session(st: &AppState, id: &str, cookie: &Secret) -> CmdResult<bool> {
    mutate(st, gen(st), |p| {
        Ok(set_session(
            p,
            id,
            SessionState::Expired,
            Some(cookie.expose()),
        ))
    })
}

fn gen(st: &AppState) -> Gen {
    Gen::now(&st.lock_gen)
}

pub(crate) fn thumb_file(st: &AppState, user_id: u64, size: u32) -> std::path::PathBuf {
    st.paths
        .cache
        .join("thumbs")
        .join(format!("{user_id}-{size}.png"))
}

#[derive(Serialize)]
pub struct AccountsList {
    pub(crate) accounts: Vec<AccountViewRow>,
    pub(crate) groups: Vec<String>,
    #[serde(rename = "groupTargets")]
    pub(crate) group_targets: BTreeMap<String, LaunchTarget>,
}

const THUMBS_CACHE_TTL: Duration = Duration::from_secs(30);

fn scan_thumbs_48(dir: &std::path::Path) -> HashSet<u64> {
    std::fs::read_dir(dir)
        .ok()
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let s = e.file_name().into_string().ok()?;
                    s.strip_suffix("-48.png")?.parse::<u64>().ok()
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) async fn accounts_list_for(state: &AppState) -> CmdResult<AccountsList> {
    let thumbs_dir = state.paths.cache.join("thumbs");
    let thumbs_prefix = format!("{}{}", thumbs_dir.display(), std::path::MAIN_SEPARATOR);
    let cached_thumbs: Option<HashSet<u64>> = {
        let g = state
            .accounts
            .thumbs_48
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.as_ref()
            .filter(|(at, _)| at.elapsed() < THUMBS_CACHE_TTL)
            .map(|(_, set)| set.clone())
    };
    let (mut accounts, groups, group_targets, any_uid) = with_vault(&state.vault, |v| {
        // Lock order matches `Runtime::on_lock_mem` (vault -> presence): avoids cloning the
        // entire presence HashMap before looking up each account.
        let presence = state
            .accounts
            .presence
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let p = v.payload();
        let mut any_uid = false;
        let mut accounts = Vec::with_capacity(p.accounts.len());
        for a in &p.accounts {
            if a.user_id.is_some() {
                any_uid = true;
            }
            let headshot = match (a.user_id, cached_thumbs.as_ref()) {
                (Some(u), Some(set)) if set.contains(&u) => {
                    Some(format!("{thumbs_prefix}{u}-48.png"))
                }
                _ => None,
            };
            accounts.push(AccountViewRow::from_account(
                a,
                p.secrets.get(&a.id),
                presence.get(&a.id),
                headshot,
            ));
        }
        Ok((accounts, groups_view(p), group_targets_view(p), any_uid))
    })?;
    if cached_thumbs.is_none() && any_uid {
        let td = thumbs_dir;
        let have = tauri::async_runtime::spawn_blocking(move || scan_thumbs_48(&td))
            .await
            .map_err(|e| e.to_string())?;
        for row in &mut accounts {
            if let Some(u) = row.user_id.filter(|u| have.contains(u)) {
                row.headshot = Some(format!("{thumbs_prefix}{u}-48.png"));
            }
        }
        *state
            .accounts
            .thumbs_48
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((std::time::Instant::now(), have));
    }
    Ok(AccountsList {
        accounts,
        groups,
        group_targets,
    })
}

#[tauri::command]
pub async fn accounts_list(state: State<'_, AppState>) -> CmdResult<AccountsList> {
    accounts_list_for(&state).await
}

/// A line that passed validation, applied with the rest of its batch in one save.
type Valid = (
    usize,
    Identity,
    Option<Zeroizing<String>>,
    Option<Zeroizing<String>>,
);

async fn apply_batch(
    app: &AppHandle,
    start: Gen,
    mut out: Vec<AddResult>,
    valid: Vec<Valid>,
) -> CmdResult<Vec<AddResult>> {
    if !valid.is_empty() {
        let st = app.state::<AppState>();
        let _turn = st.accounts.save_turn.lock().await;
        let added = blocking(app, move |st| {
            mutate(st, start, |p| {
                Ok(valid
                    .into_iter()
                    .map(|(line, who, c, pw)| AddResult {
                        line,
                        status: upsert(p, &who, c, pw).0,
                        username: Some(who.username),
                        message: None,
                    })
                    .collect::<Vec<_>>())
            })
        })
        .await?;
        drop(_turn);
        out.extend(added);
        emit_changed(app);
        super::sync::kick_headshots(app);
    }
    out.sort_by_key(|r| r.line);
    Ok(out)
}

/// Bulk add input checks before any Roblox request: the vault must be open (never send
/// cookies only to fail at the save), and a paste is capped (one sequential, rate-limited
/// Roblox call per line, with no cancel).
fn bulk_ok(st: &AppState, text: &str) -> CmdResult<()> {
    if guard(&st.vault).is_none() {
        return Err(LOCKED.into());
    }
    if text.len() > BULK_MAX_BYTES
        || text.lines().filter(|l| !l.trim().is_empty()).count() > BULK_MAX_LINES
    {
        return Err(BULK_TOO_LARGE.into());
    }
    Ok(())
}
/// Coded: the catalog text (`BULK_TOO_LARGE` in src/lib/ipc.ts) states the limit.
const BULK_TOO_LARGE: &str = "BULK_TOO_LARGE";
const BULK_MAX_LINES: usize = 200;
const BULK_MAX_BYTES: usize = 1 << 20;

#[tauri::command]
pub async fn accounts_add_cookies(
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
) -> CmdResult<Vec<AddResult>> {
    let text = Zeroizing::new(text);
    let start = gen(&state);
    bulk_ok(&state, &text)?;
    let (mut out, mut to_check) = (Vec::new(), Vec::new());
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        if raw.trim().is_empty() {
            continue;
        }
        let Some(c) = normalize_cookie(raw).map(Zeroizing::new) else {
            out.push(AddResult::invalid(
                line,
                "This line is not a Roblox session cookie.",
            ));
            continue;
        };
        to_check.push((line, c));
    }
    let valid = check_cookies(&state, start, to_check, &mut out).await?;
    apply_batch(&app, start, out, valid).await
}

/// Asks Roblox whose cookies these are, eight at a time. The good ones come back in line order
/// (accounts are listed in the order they were pasted; of two lines for one account the last
/// one counts), the refused ones go to `out`.
async fn check_cookies(
    st: &AppState,
    start: Gen,
    to_check: Vec<(usize, Zeroizing<String>)>,
    out: &mut Vec<AddResult>,
) -> CmdResult<Vec<Valid>> {
    let mut valid = Vec::with_capacity(to_check.len());
    let mut s = stream::iter(to_check)
        .map(|(line, c)| async move {
            start.check(&st.lock_gen)?;
            let res = users::authenticated(&st.roblox, &Secret::new(c.as_str())).await;
            start.check(&st.lock_gen)?;
            Ok::<_, String>((line, c, res))
        })
        .buffered(8);
    while let Some(item) = s.next().await {
        let (line, c, res) = item?;
        match res {
            Ok(u) => valid.push((
                line,
                Identity {
                    user_id: u.id,
                    username: u.name,
                    display_name: u.display_name,
                },
                Some(c),
                None,
            )),
            Err(crate::roblox::RobloxError::Unauthorized) => out.push(AddResult::invalid(
                line,
                "Roblox says this cookie is signed out or expired.",
            )),
            Err(e) => out.push(AddResult::invalid(line, e.to_string())),
        }
    }
    Ok(valid)
}

#[tauri::command]
pub async fn accounts_add_pending(
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
) -> CmdResult<Vec<AddResult>> {
    let text = Zeroizing::new(text);
    let start = gen(&state);
    bulk_ok(&state, &text)?;
    let (mut out, mut ok) = (Vec::new(), Vec::new());
    for (i, raw) in text.lines().enumerate() {
        if raw.trim().is_empty() {
            continue;
        }
        match parse_user_pass(raw) {
            Some(up) => ok.push((i + 1, up)),
            None => out.push(AddResult::invalid(
                i + 1,
                "Use username:password, one per line.",
            )),
        }
    }
    let names: Vec<String> = ok.iter().map(|(_, (u, _))| u.clone()).collect();
    let found = if names.is_empty() {
        Vec::new()
    } else {
        users::by_usernames(&state.roblox, &names)
            .await
            .map_err(|e| e.to_string())?
    };
    let by_name: HashMap<String, &_> = found
        .iter()
        .map(|u| (u.requested_username.to_ascii_lowercase(), u))
        .collect();
    let mut valid = Vec::new();
    for (line, (name, pw)) in ok {
        match by_name.get(&name.to_ascii_lowercase()).copied() {
            Some(u) => valid.push((
                line,
                Identity {
                    user_id: u.id,
                    username: u.name.clone(),
                    display_name: u.display_name.clone(),
                },
                None,
                Some(pw),
            )),
            None => out.push(AddResult::invalid(
                line,
                format!("No Roblox user is named {name}."),
            )),
        }
    }
    apply_batch(&app, start, out, valid).await
}

#[tauri::command]
pub async fn accounts_update(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<String>,
    patch: Value,
) -> CmdResult<()> {
    // all or nothing: one save, one event; FIFO turnstile keeps rapid edits ordered
    let g = gen(&state);
    let _turn = state.accounts.save_turn.lock().await;
    blocking(&app, move |st| {
        mutate(st, g, |p| {
            ids.iter().try_for_each(|id| update(p, id, &patch))
        })
    })
    .await?;
    drop(_turn);
    emit_changed(&app);
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoToken {
    undo_token: String,
}

#[tauri::command]
pub async fn accounts_remove(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> CmdResult<UndoToken> {
    let g = gen(&state);
    let _turn = state.accounts.save_turn.lock().await;
    let gone = blocking(&app, move |st| mutate(st, g, |p| Ok(remove(p, &ids)))).await?;
    drop(_turn);
    let token = new_id();
    hold(&app, g, token.clone(), gone);
    emit_changed(&app);
    Ok(UndoToken { undo_token: token })
}

/// Keep removed items undoable for `UNDO_SECS`, unless a lock (which clears the map) came
/// after `g`: checked under the map's mutex, so a lock can't be undone by a late insert.
fn hold(app: &AppHandle, g: Gen, token: String, items: Vec<Removed>) {
    let st = app.state::<AppState>();
    let mut m = st
        .accounts
        .removed
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !g.current(&st.lock_gen) {
        return; // dropping zeroizes the secrets
    }
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    m.insert(token.clone(), (seq, items));
    drop(m);
    let h = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(UNDO_SECS)).await;
        expire_hold(
            &mut h
                .state::<AppState>()
                .accounts
                .removed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            &token,
            seq,
        );
    });
}

/// Timer end of hold `seq`: a later re-hold of the same token keeps its own timer.
fn expire_hold(m: &mut HashMap<String, (u64, Vec<Removed>)>, token: &str, seq: u64) {
    if m.get(token).is_some_and(|(s, _)| *s == seq) {
        m.remove(token);
    }
}

#[tauri::command]
pub async fn accounts_undo_remove(
    app: AppHandle,
    state: State<'_, AppState>,
    undo_token: String,
) -> CmdResult<()> {
    let g = gen(&state); // before taking the items: a lock in between must drop them
    let _turn = state.accounts.save_turn.lock().await;
    let items = state
        .accounts
        .removed
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&undo_token)
        .ok_or("Undo window has passed.")?
        .1;
    let it = items.clone();
    let r = blocking(&app, move |st| {
        mutate(st, g, |p| {
            restore(p, it);
            Ok(())
        })
    })
    .await;
    drop(_turn);
    if r.is_err() {
        hold(&app, g, undo_token, items); // undoable again, with a fresh timer
    }
    r?;
    emit_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn accounts_reorder(
    app: AppHandle,
    state: State<'_, AppState>,
    group: String,
    ids: Vec<String>,
) -> CmdResult<()> {
    let g = gen(&state);
    let _turn = state.accounts.save_turn.lock().await;
    blocking(&app, move |st| mutate(st, g, |p| reorder(p, &group, &ids))).await?;
    drop(_turn);
    emit_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn groups_reorder(
    app: AppHandle,
    state: State<'_, AppState>,
    groups: Vec<String>,
) -> CmdResult<()> {
    let g = gen(&state);
    let _turn = state.accounts.save_turn.lock().await;
    blocking(&app, move |st| mutate(st, g, |p| set_groups(p, &groups))).await?;
    drop(_turn);
    emit_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn group_rename(
    app: AppHandle,
    state: State<'_, AppState>,
    from: String,
    to: String,
) -> CmdResult<()> {
    let g = gen(&state);
    let _turn = state.accounts.save_turn.lock().await;
    blocking(&app, move |st| {
        mutate(st, g, |p| rename_group(p, &from, &to))
    })
    .await?;
    drop(_turn);
    emit_changed(&app);
    Ok(())
}

/// `target: null` clears the group's saved target.
#[tauri::command]
pub async fn group_target_set(
    app: AppHandle,
    state: State<'_, AppState>,
    group: String,
    target: Option<LaunchTarget>,
    apply_to_members: Option<bool>,
) -> CmdResult<()> {
    let g = gen(&state);
    let _turn = state.accounts.save_turn.lock().await;
    let apply = apply_to_members.unwrap_or(false);
    blocking(&app, move |st| {
        mutate(st, g, |p| set_group_target_apply(p, &group, target, apply))
    })
    .await?;
    drop(_turn);
    emit_changed(&app);
    Ok(())
}

fn reauth_ok(until: i64, now: i64) -> bool {
    until > 0 && now < until
}

/// Clipboard/reveal text for `field`. Secret fields need `reauthed`.
fn field_text(
    p: &VaultPayload,
    id: &str,
    field: &str,
    reauthed: bool,
) -> CmdResult<Zeroizing<String>> {
    let secret = matches!(field, "cookie" | "password");
    if secret && !reauthed {
        return Err(REAUTH_REQUIRED.into());
    }
    let a = &p.accounts[find(p, id)?];
    let s = p.secrets.get(id);
    let t = match field {
        "username" => a.username.clone(),
        "userId" => a
            .user_id
            .ok_or("This account has no user id yet.")?
            .to_string(),
        "profileLink" => format!(
            "https://www.roblox.com/users/{}/profile",
            a.user_id.ok_or("This account has no user id yet.")?
        ),
        "cookie" => match s.filter(|s| !s.cookie.is_empty()) {
            Some(s) => return Ok(s.cookie.clone()),
            None => return Err("No cookie saved for this account.".into()),
        },
        "password" => match s.and_then(|s| s.password.clone()) {
            Some(p) => return Ok(p),
            None => return Err("No password saved for this account.".into()),
        },
        _ => return Err("Unknown field.".into()),
    };
    Ok(Zeroizing::new(t))
}

/// Ensure the shared clipboard handle is open (kept alive: on Linux the owner serves data).
fn clip_handle(st: &mut super::ClipboardState) -> CmdResult<&mut arboard::Clipboard> {
    if st.handle.is_none() {
        st.handle = Some(
            arboard::Clipboard::new().map_err(|e| format!("Could not use the clipboard: {e}"))?,
        );
    }
    Ok(st.handle.as_mut().expect("set above"))
}

fn reauthed(st: &AppState) -> bool {
    reauth_ok(
        st.accounts.reauth_until.load(SeqCst),
        crate::vault::mono_now(),
    )
}

#[tauri::command]
pub async fn account_copy(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    field: String,
) -> CmdResult<()> {
    let g = gen(&state);
    let text = with_vault(&state.vault, |v| {
        let ok = reauthed(&state);
        field_text(v.payload(), &id, &field, ok)
    })?;
    let secret = matches!(field.as_str(), "cookie" | "password");
    copy_text(app, g, text, secret).await
}

/// Copy the automation API token, or `template` with `{token}` filled in (the curl / ws
/// examples): a secret like a cookie (30 s clear, cleared on lock, kept out of Windows
/// clipboard history), not the webview clipboard.
#[tauri::command]
pub async fn automation_token_copy(
    app: AppHandle,
    state: State<'_, AppState>,
    template: Option<String>,
) -> CmdResult<()> {
    let g = gen(&state);
    if crate::commands::guard(&state.vault).is_none() {
        return Err(LOCKED.into());
    }
    // copied before anything loaded it this session: the saved token, not an empty one
    if state.automation.ctx.flag("/automation/enabled") {
        crate::commands::token_ready(&app).await;
    }
    let tok = Zeroizing::new(state.automation.token());
    let text = token_text(&tok, template.as_deref())?;
    copy_text(app, g, text, true).await
}

/// Copy the friend password: a secret like the token (30 s clear, cleared on lock, kept out
/// of Windows clipboard history).
#[tauri::command]
pub async fn friend_password_copy(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let g = gen(&state);
    if crate::commands::guard(&state.vault).is_none() {
        return Err(LOCKED.into());
    }
    crate::commands::friend_token(&app).await;
    let pw = Zeroizing::new(state.friend.password()?);
    copy_text(app, g, pw, true).await
}

/// Copy the owner login's password, the same way.
#[tauri::command]
pub async fn friend_owner_password_copy(
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<()> {
    let g = gen(&state);
    if crate::commands::guard(&state.vault).is_none() {
        return Err(LOCKED.into());
    }
    crate::commands::friend_token(&app).await;
    let pw = Zeroizing::new(state.friend.owner_password()?);
    copy_text(app, g, pw, true).await
}

fn token_text(tok: &str, template: Option<&str>) -> CmdResult<Zeroizing<String>> {
    if tok.is_empty() {
        return Err("No token yet. Turn on Automation first.".into());
    }
    match template {
        None => Ok(Zeroizing::new(tok.to_owned())),
        Some(t) if t.contains("{token}") => Ok(Zeroizing::new(t.replace("{token}", tok))),
        Some(_) => Err("The template needs {token}.".into()),
    }
}

/// Put `text` on the clipboard (off async workers); `secret`: hidden from history, cleared
/// after 30 s and on a lock (`g` = lock generation before `text` was read).
async fn copy_text(app: AppHandle, g: Gen, text: Zeroizing<String>, secret: bool) -> CmdResult<()> {
    let h = app.clone();
    let seq = tauri::async_runtime::spawn_blocking(move || -> CmdResult<u64> {
        let state = h.state::<AppState>();
        let mut cb = state
            .accounts
            .clipboard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if secret && !g.current(&state.lock_gen) {
            return Err(WAS_LOCKED.into());
        }
        // Write first under the unified lock so clipboard contents, clip_seq, and secret stay atomic.
        let c = clip_handle(&mut cb)?;
        let res = if !secret {
            c.set_text(text.as_str())
        } else {
            let set = c.set();
            #[cfg(windows)]
            let set = {
                use arboard::SetExtWindows;
                set.exclude_from_history().exclude_from_cloud()
            };
            #[cfg(target_os = "macos")]
            let set = arboard::SetExtApple::exclude_from_history(set);
            #[cfg(target_os = "linux")]
            let set = arboard::SetExtLinux::exclude_from_history(set);
            set.text(text.as_str())
        };
        res.map_err(|e| format!("Could not use the clipboard: {e}"))?;
        let seq = state.accounts.clip_seq.fetch_add(1, SeqCst) + 1;
        cb.secret = secret.then_some(text);
        if secret && !g.current(&state.lock_gen) {
            // Locked mid-write: clear immediately under the same lock.
            if let Some(s) = cb.secret.take() {
                if let Ok(c) = clip_handle(&mut cb) {
                    if c.get_text()
                        .is_ok_and(|t| Zeroizing::new(t).as_str() == s.as_str())
                    {
                        if let Err(e) = c.clear() {
                            log::warn!("Could not use the clipboard: {e}");
                        }
                    }
                }
            }
            return Err(WAS_LOCKED.into());
        }
        Ok(seq)
    })
    .await
    .map_err(|e| e.to_string())??;
    if secret {
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(CLIPBOARD_SECS)).await;
            let _ = tauri::async_runtime::spawn_blocking(move || {
                let st = app.state::<AppState>();
                clear_secret_clip_at(&st.accounts, seq);
            })
            .await;
        });
    }
    Ok(())
}

/// Clear the clipboard if it still holds the last copied secret and no newer copy happened
/// since `seq` (30 s timer, vault lock). Blocking OS clipboard I/O.
pub(crate) fn clear_secret_clip_at(rt: &Runtime, seq: u64) {
    let mut cb = rt
        .clipboard
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if rt.clip_seq.load(SeqCst) != seq {
        return;
    }
    let Some(text) = cb.secret.take() else {
        return;
    };
    let Ok(c) = clip_handle(&mut cb) else {
        return;
    };
    let same = c
        .get_text()
        .is_ok_and(|t| Zeroizing::new(t).as_str() == text.as_str());
    if same {
        if let Err(e) = c.clear() {
            log::warn!("Could not use the clipboard: {e}");
        }
    }
}

/// Clear any tracked copied secret unconditionally (e.g. Windows installer exit).
pub(crate) fn clear_secret_clip(rt: &Runtime) {
    let seq = rt.clip_seq.fetch_add(1, SeqCst) + 1;
    clear_secret_clip_at(rt, seq);
}

#[tauri::command]
pub async fn account_reveal(
    state: State<'_, AppState>,
    id: String,
    field: String,
) -> CmdResult<String> {
    if !matches!(field.as_str(), "cookie" | "password") {
        return Err("Unknown field.".into());
    }
    with_vault(&state.vault, |v| {
        let ok = reauthed(&state);
        field_text(v.payload(), &id, &field, ok).map(|t| t.to_string())
    })
}

#[tauri::command]
pub async fn reauth(
    app: AppHandle,
    state: State<'_, AppState>,
    password: Option<String>,
) -> CmdResult<()> {
    let password = password.map(Zeroizing::new);
    let start = gen(&state);
    if keys(&state.vault)?.mode() == Mode::Os {
        os_confirm(&app, false).await?;
    } else {
        // Argon2 off the async workers
        crate::commands::blocking(&app, move |s| {
            require_password(&s.vault, password.as_deref().map(|s| s.as_str()))
        })
        .await?;
    }
    // Serialize with vault::lock under st.vault so a stale reauth cannot grant or wipe a newer session.
    let g = crate::commands::guard(&state.vault);
    if g.is_none() || !start.current(&state.lock_gen) {
        return Err(WAS_LOCKED.into());
    }
    state
        .accounts
        .reauth_until
        .store(crate::vault::mono_now() + REAUTH_SECS, SeqCst);
    Ok(())
}

/// OS-mode user presence for a bulk secret export (password mode re-types the password):
/// never weaker than copying one cookie. A fresh `reauth` window counts.
/// `no_hello_ok`: on a device without Windows Hello, fall back to the plain OK / Cancel
/// dialog (giving the vault a password must stay possible there). A cancelled or failed
/// Hello still refuses.
pub(crate) async fn os_presence(
    app: &AppHandle,
    st: &AppState,
    no_hello_ok: bool,
) -> CmdResult<()> {
    if keys(&st.vault)?.mode() == Mode::Os && !reauthed(st) {
        os_confirm(app, no_hello_ok).await?;
    }
    Ok(())
}

const CONFIRM_MSG: &str = "Roblox Multi Instance wants to show or copy a saved secret.";

/// Windows Hello user-presence check on the main window. `no_hello_ok`: see `os_presence`.
#[cfg(windows)]
async fn os_confirm(app: &AppHandle, no_hello_ok: bool) -> CmdResult<()> {
    use windows::core::HSTRING;
    use windows::Security::Credentials::UI::{
        UserConsentVerificationResult as R, UserConsentVerifier,
    };
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
    let hwnd = app
        .get_webview_window("main")
        .ok_or("The main window is gone.")?
        .hwnd()
        .map_err(|e| e.to_string())?;
    let hwnd = hwnd.0 as isize;
    let r = tauri::async_runtime::spawn_blocking(move || -> windows::core::Result<R> {
        let f = windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
        // SAFETY: a live top-level window handle of this process.
        let op: windows_future::IAsyncOperation<R> = unsafe {
            f.RequestVerificationForWindowAsync(
                windows::Win32::Foundation::HWND(hwnd as _),
                &HSTRING::from(CONFIRM_MSG),
            )?
        };
        op.join()
    })
    .await
    .map_err(|e| e.to_string())?;
    match r {
        Ok(R::Verified) => Ok(()),
        Ok(R::Canceled) => Err("Cancelled.".into()),
        Ok(R::DeviceNotPresent | R::NotConfiguredForUser | R::DisabledByPolicy) if no_hello_ok => {
            plain_confirm(app).await
        }
        Ok(R::DeviceNotPresent | R::NotConfiguredForUser | R::DisabledByPolicy) => Err(
            "Windows Hello is not set up, so Windows can't confirm it's you. Set up a PIN in Windows Settings, or give the vault a password."
                .into(),
        ),
        Ok(_) => Err("Windows could not confirm it's you.".into()),
        Err(e) => {
            log::warn!("Windows Hello prompt failed: {e}");
            Err("Windows could not confirm it's you.".into())
        }
    }
}

// ponytail: plain confirm dialog on mac/linux (presence, not identity); LocalAuthentication/polkit later.
#[cfg(not(windows))]
async fn os_confirm(app: &AppHandle, _no_hello_ok: bool) -> CmdResult<()> {
    plain_confirm(app).await
}

/// OK / Cancel dialog: presence, not identity.
async fn plain_confirm(app: &AppHandle) -> CmdResult<()> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
    let d = app
        .dialog()
        .message(CONFIRM_MSG)
        .title("Confirm it's you")
        .buttons(MessageDialogButtons::OkCancel);
    let ok = tauri::async_runtime::spawn_blocking(move || d.blocking_show())
        .await
        .map_err(|e| e.to_string())?;
    ok.then_some(()).ok_or_else(|| "Cancelled.".into())
}

#[tauri::command]
pub async fn signin_start(
    app: AppHandle,
    account_id: Option<String>,
    username_hint: Option<String>,
    password: Option<String>,
) -> CmdResult<()> {
    let password = password.map(Zeroizing::new).filter(|p| !p.is_empty());
    super::signin::start(app, account_id, username_hint, password).await
}

#[tauri::command]
pub async fn signin_kill_stray(app: AppHandle) -> CmdResult<usize> {
    Ok(super::signin::kill_stray(&app).await)
}

#[tauri::command]
/// `false` = a check is already running (nothing started).
pub async fn accounts_validate(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Option<Vec<String>>,
) -> CmdResult<bool> {
    if guard(&state.vault).is_none() {
        return Err(LOCKED.into());
    }
    let Some(f) = super::sync::Flight::claim(&app) else {
        return Ok(false);
    };
    tauri::async_runtime::spawn(async move { super::sync::validate(&app, ids, f).await });
    Ok(true)
}

#[tauri::command]
pub async fn avatar_full(
    app: AppHandle,
    state: State<'_, AppState>,
    user_id: u64,
) -> CmdResult<Option<String>> {
    if guard(&state.vault).is_none() {
        return Err(LOCKED.into());
    }
    Ok(super::sync::avatar_full(&app, user_id).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_hold_timer_spares_a_re_hold() {
        let mut m = HashMap::new();
        m.insert("t".to_string(), (2, Vec::new()));
        expire_hold(&mut m, "t", 1); // first hold's timer
        assert!(m.contains_key("t"));
        expire_hold(&mut m, "t", 2);
        assert!(m.is_empty());
    }

    #[test]
    fn token_copy_text() {
        assert_eq!(token_text("abc", None).unwrap().as_str(), "abc");
        assert_eq!(
            token_text("abc", Some("Bearer {token} x"))
                .unwrap()
                .as_str(),
            "Bearer abc x"
        );
        assert!(token_text("abc", Some("no placeholder")).is_err());
        assert!(token_text("", None).is_err());
    }

    #[tokio::test]
    async fn pasted_cookies_keep_their_line_order() {
        use axum::{http::HeaderMap, http::StatusCode, response::IntoResponse, routing::get};
        // the earlier the line, the slower the answer
        let me = |h: HeaderMap| async move {
            let c = h.get("cookie").unwrap().to_str().unwrap();
            let n: u64 = c.rsplit('=').next().unwrap().parse().unwrap();
            tokio::time::sleep(Duration::from_millis(200 - 60 * n)).await;
            if n == 2 {
                return StatusCode::UNAUTHORIZED.into_response();
            }
            let u = json!({"id": n, "name": format!("u{n}"), "displayName": "U"});
            axum::Json(u).into_response()
        };
        let app = axum::Router::new().route("/v1/users/authenticated", get(me));
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_state(d.path(), crate::roblox::mock(app).await);
        let lines = (1..=3)
            .map(|n| (n, Zeroizing::new(n.to_string())))
            .collect();
        let mut out = Vec::new();
        let ok = check_cookies(&st, gen(&st), lines, &mut out).await.unwrap();
        let got: Vec<_> = ok.iter().map(|v| (v.0, v.1.user_id)).collect();
        assert_eq!(got, [(1, 1), (3, 3)]);
        assert_eq!((out.len(), out[0].line), (1, 2));
    }

    #[test]
    fn copy_secret_needs_reauth() {
        let mut p = VaultPayload::default();
        let who = Identity {
            user_id: 3,
            username: "u".into(),
            display_name: "U".into(),
        };
        let (_, id) = upsert(&mut p, &who, Some(Zeroizing::new("ck".into())), None);
        for f in ["cookie", "password"] {
            assert_eq!(field_text(&p, &id, f, false).unwrap_err(), REAUTH_REQUIRED);
        }
        assert_eq!(field_text(&p, &id, "cookie", true).unwrap().as_str(), "ck");
        assert!(field_text(&p, &id, "password", true).is_err(), "none saved");
        assert_eq!(
            field_text(&p, &id, "username", false).unwrap().as_str(),
            "u"
        );
        assert_eq!(
            field_text(&p, &id, "profileLink", false).unwrap().as_str(),
            "https://www.roblox.com/users/3/profile"
        );
        assert!(field_text(&p, "nope", "username", true).is_err());
        assert!(reauth_ok(100 + REAUTH_SECS, 100 + REAUTH_SECS - 1));
        assert!(!reauth_ok(100 + REAUTH_SECS, 100 + REAUTH_SECS));
        assert!(!reauth_ok(0, 1), "never re-authed");
    }

    #[test]
    fn field_text_missing_pieces() {
        let mut p = VaultPayload::default();
        let who = Identity {
            user_id: 4,
            username: "u".into(),
            display_name: "U".into(),
        };
        let (_, id) = upsert(&mut p, &who, None, None);
        // legacy row: no user id, no secrets yet
        p.accounts
            .push(serde_json::from_value(json!({"id": "nouid", "username": "n"})).unwrap());
        assert_eq!(field_text(&p, &id, "userId", false).unwrap().as_str(), "4");
        assert_eq!(
            field_text(&p, "nouid", "userId", false).unwrap_err(),
            "This account has no user id yet."
        );
        assert_eq!(
            field_text(&p, "nouid", "profileLink", false).unwrap_err(),
            "This account has no user id yet."
        );
        assert_eq!(
            field_text(&p, "nouid", "cookie", true).unwrap_err(),
            "No cookie saved for this account."
        );
        assert_eq!(
            field_text(&p, &id, "password", true).unwrap_err(),
            "No password saved for this account."
        );
        assert_eq!(
            field_text(&p, "nope", "cookie", true).unwrap_err(),
            "Account not found."
        );
        assert_eq!(
            field_text(&p, &id, "bogus", true).unwrap_err(),
            "Unknown field."
        );
    }

    #[test]
    fn expire_session_ignores_replaced_cookie() {
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_state(
            d.path(),
            crate::roblox::RobloxClient::new(crate::roblox::BaseUrls::all("http://127.0.0.1:9")),
        );
        let who = Identity {
            user_id: 3,
            username: "u".into(),
            display_name: "U".into(),
        };
        let id = mutate(&st, Gen::now(&st.lock_gen), |p| {
            Ok(upsert(p, &who, Some(Zeroizing::new("ck".into())), None).1)
        })
        .unwrap();
        assert!(!expire_session(&st, &id, &Secret::new("old")).unwrap());
        assert!(expire_session(&st, &id, &Secret::new("ck")).unwrap());
        assert!(
            !expire_session(&st, &id, &Secret::new("ck")).unwrap(),
            "already expired"
        );
        let s = guard(&st.vault).as_ref().unwrap().payload().accounts[0].session;
        assert_eq!(s, SessionState::Expired);
    }

    #[test]
    fn mutate_rolls_back_and_respects_lock_generation() {
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_state(
            d.path(),
            crate::roblox::RobloxClient::new(crate::roblox::BaseUrls::all("http://127.0.0.1:9")),
        );
        let who = Identity {
            user_id: 3,
            username: "u".into(),
            display_name: "U".into(),
        };
        let r: CmdResult<()> = mutate(&st, Gen::now(&st.lock_gen), |p| {
            upsert(p, &who, None, None);
            Err("nope".into())
        });
        assert_eq!(r, Err("nope".to_string()));
        assert!(guard(&st.vault)
            .as_ref()
            .unwrap()
            .payload()
            .accounts
            .is_empty());
        let g = Gen::now(&st.lock_gen);
        st.lock_gen
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let r = mutate(&st, g, |p| {
            upsert(p, &who, None, None);
            Ok(())
        });
        assert_eq!(r, Err(WAS_LOCKED.to_string()));
        assert!(guard(&st.vault)
            .as_ref()
            .unwrap()
            .payload()
            .accounts
            .is_empty());
    }

    #[test]
    fn removing_an_account_leaves_a_backup_that_has_it() {
        use crate::vault::store::{backup_dir, parse_backup_name};
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_state(
            d.path(),
            crate::roblox::RobloxClient::new(crate::roblox::BaseUrls::all("http://127.0.0.1:9")),
        );
        let who = Identity {
            user_id: 3,
            username: "u".into(),
            display_name: "U".into(),
        };
        // both within the 5 minutes in which a routine save makes no second backup
        let id = mutate(&st, gen(&st), |p| Ok(upsert(p, &who, None, None).1)).unwrap();
        mutate(&st, gen(&st), |p| Ok(remove(p, &[id]))).unwrap();
        let dir = backup_dir(&st.paths.vault());
        let (_, newest) = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter_map(|e| {
                Some((
                    parse_backup_name(&e.file_name().to_string_lossy())?,
                    e.path(),
                ))
            })
            .max()
            .unwrap();
        let g = guard(&st.vault);
        let v = g.as_ref().unwrap();
        assert!(v.payload().accounts.is_empty());
        assert_eq!(v.backup_payload(&newest).unwrap().accounts.len(), 1);
    }

    #[test]
    fn mutate_stamps_edits_and_removals_for_account_sync() {
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_state(
            d.path(),
            crate::roblox::RobloxClient::new(crate::roblox::BaseUrls::all("http://127.0.0.1:9")),
        );
        let who = Identity {
            user_id: 3,
            username: "u".into(),
            display_name: "U".into(),
        };
        let c = || Some(Zeroizing::new(super::super::tests::cookie("m")));
        let id = mutate(&st, gen(&st), |p| Ok(upsert(p, &who, c(), None).1)).unwrap();
        let at = |f: fn(&Account) -> Option<i64>| {
            guard(&st.vault)
                .as_ref()
                .unwrap()
                .payload()
                .accounts
                .first()
                .and_then(f)
        };
        assert!(at(|a| a.updated_at).is_some() && at(|a| a.cookie_at).is_some());
        // sync off: a removal is not remembered
        mutate(&st, gen(&st), |p| Ok(remove(p, std::slice::from_ref(&id)))).unwrap();
        let removed = || {
            guard(&st.vault)
                .as_ref()
                .unwrap()
                .payload()
                .sync_removed
                .clone()
        };
        assert!(removed().is_empty());
        st.settings.lock().unwrap()["remote"]["syncAccounts"] = json!(true);
        let id = mutate(&st, gen(&st), |p| Ok(upsert(p, &who, c(), None).1)).unwrap();
        mutate(&st, gen(&st), |p| Ok(remove(p, &[id]))).unwrap();
        assert!(removed().contains_key(&3));
    }

    #[tokio::test]
    async fn accounts_list_typed_view_matches_contract_and_tracks_thumb_cache() {
        let d = tempfile::tempdir().unwrap();
        let st = crate::test_state(
            d.path(),
            crate::roblox::RobloxClient::new(crate::roblox::BaseUrls::all("http://127.0.0.1:9")),
        );
        let who = Identity {
            user_id: 42,
            username: "alpha".into(),
            display_name: "Alpha".into(),
        };
        let id = mutate(&st, gen(&st), |p| {
            let (_, id) = upsert(p, &who, Some(Zeroizing::new("ck".into())), None);
            p.accounts[0]
                .other
                .insert("unknownFutureKey".into(), json!(1));
            Ok(id)
        })
        .unwrap();
        let thumbs_dir = st.paths.cache.join("thumbs");
        std::fs::create_dir_all(&thumbs_dir).unwrap();
        std::fs::write(thumbs_dir.join("42-48.png"), b"png").unwrap();

        let list = accounts_list_for(&st).await.unwrap();
        assert_eq!(list.accounts.len(), 1);
        let v = serde_json::to_value(&list.accounts[0]).unwrap();
        assert_eq!(v["id"], id);
        assert_eq!(v["hasCookie"], true);
        assert_eq!(v["hasPassword"], false);
        assert!(v["headshot"]
            .as_str()
            .is_some_and(|s| s.ends_with("42-48.png")));
        assert!(
            v.get("unknownFutureKey").is_none(),
            "other keys stay hidden"
        );

        // Cache invalidation via note_thumb_48 reflects deletions and additions immediately.
        st.accounts.note_thumb_48(42, false);
        let list2 = accounts_list_for(&st).await.unwrap();
        assert_eq!(list2.accounts[0].headshot, None);
        st.accounts.note_thumb_48(42, true);
        let list3 = accounts_list_for(&st).await.unwrap();
        assert!(list3.accounts[0].headshot.is_some());
    }
}
