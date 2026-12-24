//! Platform shell: tray / menu bar (spec §10.10), close-to-tray, autostart and the updater.

use crate::{accounts::Account, commands::CmdResult, launch::recents::Recent, AppState};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Mutex,
};
use tauri::{
    menu::{Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Listener, Manager, Window,
};

const TRAY: &str = "main";
const MAX_ITEMS: usize = 10;
/// Autostart passes this, so "Start minimized" only applies to login starts.
pub const AUTOSTART_ARG: &str = "--autostart";
const QUIT_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
/// The tray icon waits this long at start: the page is up after about 0.3 s.
const TRAY_AFTER: std::time::Duration = std::time::Duration::from_secs(1);
const UPDATE_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 3600);

/// Close-to-tray hint: none → due (window hidden to the tray, a toast there is lost) →
/// shown (on the next show; once per run even if the seen flag can't be saved).
static HINT: AtomicU8 = AtomicU8::new(HINT_NONE);
const HINT_NONE: u8 = 0;
const HINT_DUE: u8 = 1;
const HINT_SHOWN: u8 = 2;
static PENDING: Mutex<Option<tauri_plugin_updater::Update>> = Mutex::new(None);

/// What the update screen shows (`update_phase`): `Installing` while an update installs; `Done`
/// everywhere else (the check at start runs quietly in the background, it never holds RMI shut).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum Phase {
    #[allow(dead_code)]
    Checking,
    Installing {
        version: String,
    },
    Done,
}
static PHASE: Mutex<Phase> = Mutex::new(Phase::Done);
/// Download progress for the update screen: `[bytes so far, total or null]`.
pub const UPDATE_PROGRESS: &str = "update://progress";

fn set_phase(app: &AppHandle, p: Phase) {
    *PHASE.lock().unwrap_or_else(|e| e.into_inner()) = p;
    crate::commands::state_changed(app, &["updatePhase"]);
}

#[tauri::command]
pub fn update_phase() -> Phase {
    PHASE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Submenu entries as (menu id, label). Empty = submenu disabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub presets: Vec<(String, String)>,
    pub recents: Vec<(String, String)>,
    pub favorites: Vec<(String, String)>,
}

static LAST_MENU: Mutex<Option<(bool, Model)>> = Mutex::new(None);
static REFRESH_DIRTY: AtomicBool = AtomicBool::new(false);
static REFRESH_BUSY: AtomicBool = AtomicBool::new(false);
static GUARDS_READY: AtomicBool = AtomicBool::new(false);

/// Startup finished taking multi-instance/cookie guards; login autostart may proceed.
pub fn signal_guards_ready() {
    GUARDS_READY.store(true, Ordering::Release);
}

/// The start-up work is done, and no update is about to restart RMI: launches by themselves may go.
pub fn may_launch() -> bool {
    GUARDS_READY.load(Ordering::Acquire)
        && START_CHECKED.load(Ordering::SeqCst)
        && !update_installing()
}

/// Windows menus treat `&` as a mnemonic marker.
fn text(s: &str) -> String {
    if cfg!(windows) {
        s.replace('&', "&&")
    } else {
        s.to_string()
    }
}

/// Recents newest first; favorites = pinned accounts in list order ("Account N" when
/// `hide`: privacy mode, the native menu can't be blurred). Nothing while locked.
pub fn model(locked: bool, hide: bool, recents: &[Recent], accounts: &[Account]) -> Model {
    if locked {
        return Model {
            presets: vec![],
            recents: vec![],
            favorites: vec![],
        };
    }
    let mut pinned: Vec<&Account> = accounts.iter().filter(|a| a.pinned).collect();
    pinned.sort_by_key(|a| a.order);
    let label = |a: &Account| {
        [
            a.alias.as_deref().unwrap_or(""),
            &a.display_name,
            &a.username,
        ]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("?")
        .to_string()
    };
    Model {
        presets: vec![],
        recents: recents
            .iter()
            .take(MAX_ITEMS)
            .map(|r| {
                let name = if r.name.is_empty() {
                    r.place_id.to_string()
                } else {
                    r.name.clone()
                };
                (format!("r:{}", r.place_id), text(&name))
            })
            .collect(),
        favorites: pinned
            .into_iter()
            .take(MAX_ITEMS)
            .enumerate()
            .map(|(i, a)| {
                let l = if hide {
                    format!("Account {}", i + 1)
                } else {
                    text(&label(a))
                };
                (format!("f:{}", a.id), l)
            })
            .collect(),
    }
}

fn flag(app: &AppHandle, ptr: &str) -> bool {
    let st = app.state::<AppState>();
    let s = st.settings.lock().unwrap_or_else(|e| e.into_inner());
    s.pointer(ptr) == Some(&Value::Bool(true))
}

/// One-shot "an update is being installed" flag: the relaunched app shows its window even
/// when this session began with `--autostart`.
const JUST_INSTALLED: &str = "/updates/justInstalled";

/// With it: the install ran by itself while RMI was opening, so the restart is that start.
const AT_START: &str = "/updates/installedAtStart";

fn just_installed(app: &AppHandle, on: bool, at_start: bool) {
    let st = app.state::<AppState>();
    let patch = json!({ "updates": { "justInstalled": on, "installedAtStart": on && at_start } });
    if let Err(e) = crate::commands::persist(&st, &patch) {
        log::warn!("update restart flag not saved: {e}");
    }
}

fn model_now(app: &AppHandle) -> (bool, Model) {
    let st = app.state::<AppState>();
    let (hide, presets) = {
        let s = st.settings.lock().unwrap_or_else(|e| e.into_inner());
        let hide = crate::settings::names_hidden(&s);
        let named = crate::presets::tray(&s, hide).into_iter();
        (hide, named.map(|(id, l)| (id, text(&l))).collect())
    };
    let accounts: Option<Vec<Account>> = {
        let g = st.vault.lock().unwrap_or_else(|e| e.into_inner());
        g.as_ref().map(|v| v.payload().accounts.clone())
    };
    let Some(accounts) = accounts else {
        return (
            true,
            Model {
                presets: vec![],
                recents: vec![],
                favorites: vec![],
            },
        );
    };
    let recents = crate::launch::recents::list(&crate::launch::launcher::library(&st), MAX_ITEMS);
    let m = model(false, hide, &recents, &accounts);
    (false, Model { presets, ..m })
}

fn build_menu_from(app: &AppHandle, locked: bool, m: &Model) -> tauri::Result<Menu<tauri::Wry>> {
    let sub = |title: &str, items: &[(String, String)]| {
        items
            .iter()
            .fold(
                SubmenuBuilder::new(app, title).enabled(!items.is_empty()),
                |b, (id, l)| b.text(id, l),
            )
            .build()
    };
    MenuBuilder::new(app)
        .text("open", "Open Roblox Multi Instance")
        .item(
            &MenuItemBuilder::with_id("lock", "Lock vault")
                .enabled(!locked)
                .build(app)?,
        )
        .separator()
        .item(&sub("Presets", &m.presets)?)
        .item(&sub("Recent destinations", &m.recents)?)
        .item(&sub("Favorite accounts", &m.favorites)?)
        .separator()
        .text("quit", "Quit")
        .build()
}

fn refresh(app: &AppHandle) {
    // one rebuild at a time: each reads current state, so the last one to run is fresh
    static ONE: Mutex<()> = Mutex::new(());
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(t) = app.tray_by_id(TRAY) else {
        return;
    };
    let cur = model_now(app);
    {
        let last = LAST_MENU.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref() == Some(&cur) {
            return;
        }
    }
    match build_menu_from(app, cur.0, &cur.1).and_then(|m| t.set_menu(Some(m))) {
        Ok(()) => {
            *LAST_MENU.lock().unwrap_or_else(|e| e.into_inner()) = Some(cur);
        }
        Err(e) => log::warn!("tray menu rebuild failed: {e}"),
    }
}

/// Coalesces bursts of account/recent/vault events into at most one running + one pending rebuild.
fn schedule_refresh(app: &AppHandle) {
    REFRESH_DIRTY.store(true, Ordering::Release);
    if REFRESH_BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let h = app.clone();
    tauri::async_runtime::spawn_blocking(move || loop {
        REFRESH_DIRTY.store(false, Ordering::Release);
        refresh(&h);
        if !REFRESH_DIRTY.load(Ordering::Acquire) {
            REFRESH_BUSY.store(false, Ordering::Release);
            if !REFRESH_DIRTY.load(Ordering::Acquire) || REFRESH_BUSY.swap(true, Ordering::AcqRel) {
                break;
            }
        }
    });
}

/// If a frameless window restored off-screen (e.g. a monitor was unplugged), center it.
fn ensure_on_screen(w: &tauri::WebviewWindow) {
    let (Ok(pos), Ok(size), Ok(mons)) =
        (w.outer_position(), w.outer_size(), w.available_monitors())
    else {
        return;
    };
    if mons.is_empty() {
        return;
    }
    let wx0 = pos.x;
    let wy0 = pos.y;
    let wx1 = wx0.saturating_add(size.width.min(i32::MAX as u32) as i32);
    let wy1 = wy0.saturating_add(size.height.min(i32::MAX as u32) as i32);
    let visible = mons.iter().any(|m| {
        let a = m.work_area();
        let mx0 = a.position.x;
        let my0 = a.position.y;
        let mx1 = mx0.saturating_add(a.size.width.min(i32::MAX as u32) as i32);
        let my1 = my0.saturating_add(a.size.height.min(i32::MAX as u32) as i32);
        let ox = wx1.min(mx1) - wx0.max(mx0);
        let oy = wy1.min(my1) - wy0.max(my0);
        ox >= 40 && oy >= 40
    });
    if !visible {
        if let Err(e) = w.center() {
            log::warn!("centering off-screen window failed: {e}");
        }
    }
}

/// Nobody tells WebView2 that its window is hidden: the page would stay "visible" and keep
/// drawing in the tray all day. macOS and Linux do this on their own.
pub fn page_visible(w: &tauri::WebviewWindow, on: bool) {
    if cfg!(windows) {
        let page: &tauri::Webview = w.as_ref();
        if let Err(e) = if on { page.show() } else { page.hide() } {
            log::warn!("page visible {on} failed: {e}");
        }
    }
}

/// Nor that it is minimized: every animation, the wall's question each second and the picture of
/// another computer went on behind the taskbar. Only on a change, so a resize of the window while
/// it sits in the tray can't wake its page.
pub fn on_resize(w: &Window) {
    static MINIMIZED: AtomicBool = AtomicBool::new(false);
    let Ok(now) = w.is_minimized() else { return };
    if MINIMIZED.swap(now, Ordering::SeqCst) != now {
        if let Some(w) = w.get_webview_window(w.label()) {
            page_visible(&w, !now);
        }
    }
}

/// Unhide, unminimize and focus the main window; shows the pending close-to-tray hint.
pub fn show_main(app: &AppHandle) {
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    ensure_on_screen(&w);
    page_visible(&w, true);
    for r in [w.unminimize(), w.show(), w.set_focus()] {
        if let Err(e) = r {
            log::warn!("showing the window failed: {e}");
        }
    }
    // Marked seen only once actually shown (quitting while hidden keeps it due next time).
    if HINT
        .compare_exchange(HINT_DUE, HINT_SHOWN, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        let _ = app.emit_to("main", "tray://hint", ());
        // Settings file write: off the calling (often main) thread.
        let h = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let st = h.state::<AppState>();
            match crate::commands::persist(&st, &json!({ "onboarding": { "trayToastSeen": true } }))
            {
                Ok(_) => crate::commands::state_changed(&h, &["settings"]),
                Err(e) => log::warn!("tray hint flag not saved: {e}"),
            }
        });
    }
}

/// Every exit path (tray Quit, last window closed, Cmd+Q, updater install): stop automation
/// and the watcher, lock (zeroize) the vault. Idempotent.
pub async fn shutdown(app: &AppHandle) {
    pause(app).await;
    crate::vault::lock(app);
}

/// Stop automation (capped) and the watcher. Returns whether automation was running.
async fn pause(app: &AppHandle) -> bool {
    let st = app.state::<AppState>();
    // a remote session gets its bye and lets go of held keys before the process ends
    st.remote.stop_and_wait().await;
    let s = st.automation.status().await;
    if tokio::time::timeout(QUIT_WAIT, st.automation.stop())
        .await
        .is_err()
    {
        log::warn!("automation did not stop in time; exiting anyway");
    }
    st.watcher.stop_wait(QUIT_WAIT).await;
    s.ws_running || s.api_running
}

/// Undo `pause` after a failed update install.
async fn resume(app: &AppHandle, automation_was_running: bool) {
    crate::watcher::reconcile(app);
    if automation_was_running {
        // Same short retry as at startup: the port may still be held for a moment.
        let st = app.state::<AppState>();
        let automation = &st.automation;
        let mut r = automation.start().await;
        for _ in 1..3 {
            if r.is_ok() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            r = automation.start().await;
        }
        if let Err(e) = r {
            log::error!("automation restart failed: {e}");
        }
    }
}

fn on_menu(app: &AppHandle, id: &str) {
    let play = |payload: Value| {
        if let Err(e) = app.emit_to("main", "tray://play", payload) {
            log::warn!("emit tray://play failed: {e}");
        }
    };
    match id {
        "open" => show_main(app),
        "lock" => {
            let a = app.clone();
            tauri::async_runtime::spawn_blocking(move || crate::vault::lock(&a));
        }
        // RunEvent::Exit runs `shutdown`
        "quit" => app.exit(0),
        _ => {
            if let Some(p) = id.strip_prefix("r:").and_then(|p| p.parse::<u64>().ok()) {
                play(json!({ "placeId": p }));
            } else if let Some(a) = id.strip_prefix("f:") {
                play(json!({ "accountId": a }));
            } else if let Some(p) = id.strip_prefix("p:") {
                play(json!({ "presetId": p }));
            }
        }
    }
}

fn create(app: &AppHandle) -> tauri::Result<()> {
    // macOS: black template image, tinted by the menu bar. Elsewhere: white.
    let mac = cfg!(target_os = "macos");
    let icon: &[u8] = if mac {
        include_bytes!("../icons/tray-dark.png")
    } else {
        include_bytes!("../icons/tray.png")
    };
    let cur = model_now(app);
    let menu = build_menu_from(app, cur.0, &cur.1)?;
    TrayIconBuilder::with_id(TRAY)
        .icon(tauri::image::Image::from_bytes(icon)?)
        .icon_as_template(mac)
        .tooltip("RMI")
        .menu(&menu)
        .show_menu_on_left_click(mac)
        .on_menu_event(|app, e| on_menu(app, e.id().as_ref()))
        .on_tray_icon_event(|t, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                show_main(t.app_handle());
            }
        })
        .build(app)?;
    *LAST_MENU.lock().unwrap_or_else(|e| e.into_inner()) = Some(cur);
    Ok(())
}

/// Settings saved: apply `tray.enabled`; push the keys in `patch` that touch the OS.
/// Err: start-on-login could not be changed (the setting is put back to the real state).
pub async fn on_settings(app: &AppHandle, patch: &Value) -> CmdResult<()> {
    if patch.get("tray").is_some() {
        queue_tray(app);
    }
    if patch.pointer("/ui/showUsernames").is_some() || patch.get("presets").is_some() {
        schedule_refresh(app); // favorites' labels, the presets
    }
    // E2E instance: never touch the real OS login item or the update server.
    if crate::paths::override_dir().is_some() {
        return Ok(());
    }
    if patch.pointer("/startup/launchOnLogin").is_some() {
        let h = app.clone();
        let want = flag(app, "/startup/launchOnLogin");
        tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
            use tauri_plugin_autostart::ManagerExt;
            let al = h.autolaunch();
            let r = if want { al.enable() } else { al.disable() };
            if let Err(e) = r {
                log::error!("start on login could not be changed: {e}");
                let actual = al.is_enabled().unwrap_or(false);
                let fix = json!({ "startup": { "launchOnLogin": actual } });
                if let Err(e2) = crate::commands::persist(&h.state::<AppState>(), &fix) {
                    log::error!("launchOnLogin not reset: {e2}");
                }
                return Err(crate::commands::AUTOSTART_FAILED.into()); // details logged above
            }
            Ok(())
        })
        .await
        .map_err(|e| format!("internal error: {e}"))??;
    }
    // just switched on, or the other feed: look now
    if (patch.pointer("/updates/auto") == Some(&Value::Bool(true))
        || patch.pointer("/updates/early").is_some() && flag(app, "/updates/auto"))
        && !app.state::<AppState>().portable
    {
        let h = app.clone();
        tauri::async_runtime::spawn(async move { quiet_check(&h).await });
    }
    Ok(())
}

/// `sync_tray` from any other thread.
fn queue_tray(app: &AppHandle) {
    let h = app.clone();
    if let Err(e) = app.run_on_main_thread(move || sync_tray(&h)) {
        log::error!("tray icon failed: {e}");
    }
}

/// Main thread only (that also makes it one at a time). Elsewhere building the icon waits for
/// the main thread, and closing the window comes here too: with a lock between the two, both
/// would wait for ever.
fn sync_tray(app: &AppHandle) {
    match (flag(app, "/tray/enabled"), app.tray_by_id(TRAY)) {
        (true, None) => {
            if let Err(e) = create(app) {
                log::error!("tray icon failed: {e}");
            }
        }
        (false, Some(_)) => {
            app.remove_tray_by_id(TRAY);
            *LAST_MENU.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        _ => {}
    }
}

/// The OS owns "start on login" (Task Manager, Login Items): mirror it into the setting.
fn read_autostart(app: &AppHandle) {
    use tauri_plugin_autostart::ManagerExt;
    let Ok(on) = app.autolaunch().is_enabled() else {
        return;
    };
    if on {
        // rewrite the entry: one made before `--portable` was passed lacks it, and one made
        // before the app moved (another folder, a renamed portable copy) points at nothing
        if let Err(e) = app.autolaunch().enable() {
            log::warn!("start on login entry not refreshed: {e}");
        }
    }
    if flag(app, "/startup/launchOnLogin") != on {
        let st = app.state::<AppState>();
        let patch = json!({ "startup": { "launchOnLogin": on } });
        match crate::commands::persist(&st, &patch) {
            Ok(_) => crate::commands::state_changed(app, &["settings"]),
            Err(e) => log::warn!("start-on-login state not saved: {e}"),
        }
    }
}

/// `startup.accounts`: comma-separated names, each an alias, display name or username (any
/// case). Friend-paused accounts are left out: an automated launch of one is refused, and
/// that would fail the whole batch. So are accounts whose client runs already (`live`
/// tracker ids): the restart after an update keeps `--autostart`, and launching those again
/// would close and reopen them.
fn login_ids(names: &str, accounts: &[Account], live: &[String]) -> Vec<String> {
    let want: Vec<String> = names
        .split(',')
        .map(|n| n.trim().to_lowercase())
        .filter(|n| !n.is_empty())
        .collect();
    accounts
        .iter()
        .filter(|a| !a.friend_paused && !live.contains(&a.tracker_id))
        .filter(|a| {
            [
                a.alias.as_deref().unwrap_or(""),
                &a.display_name,
                &a.username,
            ]
            .iter()
            .any(|s| want.contains(&s.to_lowercase()))
        })
        .map(|a| a.id.clone())
        .collect()
}

/// Login start: launch the `startup.accounts` accounts into their saved targets, once the
/// vault is open and roblox.com answers (after a crash the PC is back before its network).
fn login_launch(app: &AppHandle) {
    let names = {
        let st = app.state::<AppState>();
        let s = st.settings.lock().unwrap_or_else(|e| e.into_inner());
        let n = s.pointer("/startup/accounts").and_then(Value::as_str);
        n.unwrap_or_default().to_owned()
    };
    if names.trim().is_empty() {
        return;
    }
    let h = app.clone();
    tauri::async_runtime::spawn(async move {
        // An update found at start installs first: its restart does the launching. Also wait for
        // startup multi-instance guards before launching any Roblox client.
        while !may_launch() {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        // ponytail: one batch, no retry of an account that fails; 5 s polls for 10 min
        for _ in 0..120 {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            if !crate::automation::relaunch::online().await {
                continue;
            }
            let h2 = h.clone();
            // Tracker ids with a client up; `None` while locked (wait for the unlock) or when
            // the process list could not be read (ask again: unknown is not "none run").
            let live = tauri::async_runtime::spawn_blocking(move || {
                let st = h2.state::<AppState>();
                let trackers: Vec<String> = {
                    let g = st.vault.lock().unwrap_or_else(|e| e.into_inner());
                    let all = g.as_ref()?.payload().accounts.iter();
                    all.map(|a| a.tracker_id.clone()).collect()
                };
                let clients = st.platform.tracked_clients(&trackers)?;
                Some(clients.into_iter().map(|(_, t)| t).collect::<Vec<String>>())
            })
            .await
            .ok()
            .flatten();
            let Some(live) = live else { continue };
            // no await from here to the launch: a friend pause can't land in between
            let ids = {
                let st = h.state::<AppState>();
                let g = st.vault.lock().unwrap_or_else(|e| e.into_inner());
                g.as_ref()
                    .map(|v| login_ids(&names, &v.payload().accounts, &live))
            };
            let Some(ids) = ids else { continue }; // locked: wait for the unlock
            if ids.is_empty() {
                return log::info!("login start: nothing to launch (no match, or running already)");
            }
            return match crate::launch::launcher::start_batch(
                &h,
                ids,
                crate::launch::resolve::Bar::default(),
                false,
                false,
            ) {
                Ok(b) => log::info!("login start: launch {b}"),
                Err(e) => log::warn!("login start: launch failed: {e}"),
            };
        }
        log::warn!("login start: accounts not launched (vault locked or offline for 10 min)");
    });
}

/// Main window close: hide to the tray when there is one.
pub fn on_close(w: &Window, api: &tauri::CloseRequestApi) {
    let app = w.app_handle();
    sync_tray(app); // a tray that failed to build earlier gets one more try
    if app.tray_by_id(TRAY).is_none() {
        if flag(app, "/tray/enabled") {
            log::warn!("no tray icon, so closing the window quits");
        }
        // Not left to "last window closed": the hidden remote indicator (kept after a session)
        // or a sign-in window would keep RMI running with no way back to it.
        app.exit(0);
        return;
    }
    api.prevent_close();
    #[cfg(target_os = "macos")]
    if w.is_fullscreen().unwrap_or(false) {
        return leave_full_screen(w.clone());
    }
    hide(w);
}

/// macOS gives a full-screen window a Space of its own, and leaves that behind black when the
/// window is hidden there: out of full screen first, which takes about a second.
#[cfg(target_os = "macos")]
fn leave_full_screen(w: Window) {
    if let Err(e) = w.set_fullscreen(false) {
        log::warn!("leaving full screen failed: {e}");
    }
    tauri::async_runtime::spawn(async move {
        // `is_fullscreen` says no at once; the window itself only once it is back
        for _ in 0..30 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let (tx, rx) = tokio::sync::oneshot::channel();
            let at = w.clone();
            let _ = w.run_on_main_thread(move || {
                const FULL_SCREEN: usize = 1 << 14; // NSWindowStyleMaskFullScreen
                let mask = at.ns_window().map_or(0, |p| {
                    // SAFETY: RMI's own NSWindow, on the main thread.
                    unsafe { objc2::msg_send![p.cast::<objc2::runtime::AnyObject>(), styleMask] }
                });
                let _ = tx.send(mask & FULL_SCREEN != 0);
            });
            if !rx.await.unwrap_or(false) {
                break;
            }
        }
        hide(&w);
    });
}

fn hide(w: &Window) {
    let app = w.app_handle();
    if let Err(e) = w.hide() {
        log::warn!("hide failed: {e}");
    } else if let Some(w) = app.get_webview_window("main") {
        page_visible(&w, false);
    }
    if !flag(app, "/onboarding/trayToastSeen") {
        let _ = HINT.compare_exchange(HINT_NONE, HINT_DUE, Ordering::SeqCst, Ordering::SeqCst);
    }
}

/// Setup: tray, autostart, menu refresh listeners, start minimized, quiet background update checks.
pub fn init(app: &AppHandle) {
    let isolated = crate::paths::override_dir().is_some(); // E2E: no login item, no updater
    let is_portable = app.state::<AppState>().portable;
    for ev in ["accounts://changed", "recents://changed", "vault://locked"] {
        let h = app.clone();
        app.listen_any(ev, move |_| schedule_refresh(&h));
    }
    // The page asks for the window when a tray play has nothing to launch, so its toast is seen.
    let h = app.clone();
    app.listen_any("tray://show", move |_| show_main(&h));
    // The window is created hidden (no flash at login); show it unless starting in the tray.
    // The relaunch after an update keeps argv, so a login session would come back hidden.
    let updated = flag(app, JUST_INSTALLED);
    // That update installed itself while RMI was starting: this restart is still the start.
    let still_starting = flag(app, AT_START);
    if updated {
        let h = app.clone();
        tauri::async_runtime::spawn_blocking(move || just_installed(&h, false, false));
    }
    let autostart = std::env::args().any(|a| a == AUTOSTART_ARG);
    // Not after an update the user installed mid-session: accounts they closed stay closed.
    let login = autostart && (!updated || still_starting);
    let minimized = (!updated || still_starting) && autostart && flag(app, "/startup/minimized");
    if !minimized {
        show_main(app);
        // The tray icon holds the main thread 3 to 8 ms (longer while Explorer starts), and that
        // thread hands the page its files: after the first paint. Not `run_on_main_thread` from
        // here, that runs at once on this thread. A window closed before then makes it (`on_close`).
        let h = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(TRAY_AFTER).await;
            queue_tray(&h);
        });
    } else {
        sync_tray(app);
        if app.tray_by_id(TRAY).is_none() {
            show_main(app);
            if let Some(Err(e)) = app.get_webview_window("main").map(|w| w.minimize()) {
                log::warn!("start minimized failed: {e}");
            }
        } else if let Some(w) = app.get_webview_window("main") {
            page_visible(&w, false);
        }
    }
    if isolated {
        START_CHECKED.store(true, Ordering::SeqCst);
        return;
    }
    let h_as = app.clone();
    tauri::async_runtime::spawn_blocking(move || read_autostart(&h_as));
    if login {
        login_launch(app);
    }
    if is_portable {
        START_CHECKED.store(true, Ordering::SeqCst);
        return;
    }
    // Check in the background right away (and every 6 h), without holding up the start. What the
    // first check finds installs itself (`updates.install`); any later one waits behind the
    // in-app "Restart to update" bar.
    let h = app.clone();
    tauri::async_runtime::spawn(async move {
        if flag(&h, "/updates/auto") {
            let asked = std::time::Instant::now();
            quiet_check(&h).await;
            // `!updated`: an install that left the version where it was must not loop.
            if !updated && asked.elapsed() < START_CHECK {
                install_at_start(&h).await;
            }
        }
        START_CHECKED.store(true, Ordering::SeqCst);
        loop {
            tokio::time::sleep(UPDATE_EVERY).await;
            if flag(&h, "/updates/auto") {
                quiet_check(&h).await;
            }
        }
    });
}

/// The check at start is over and no install took the app down: a login start may launch.
static START_CHECKED: AtomicBool = AtomicBool::new(false);

/// Only when RMI opens, like a game launcher: a session in use is never restarted under the user.
/// An answer slower than this comes too late for that.
const START_CHECK: std::time::Duration = std::time::Duration::from_secs(10);

/// Installs the update the check at start found, if any and if `updates.install` is on.
async fn install_at_start(app: &AppHandle) {
    let found = PENDING.lock().unwrap_or_else(|e| e.into_inner()).is_some();
    if !found || !flag(app, "/updates/install") {
        return;
    }
    log::info!("update found at start: installing");
    // returns only when it failed: carry on with this version
    if let Err(e) = install(app, true).await {
        log::info!("update not installed at start: {e}");
    }
}

/// Background check: failures are logged (info), never shown.
async fn quiet_check(app: &AppHandle) {
    if let Err(e) = check(app).await {
        log::info!("update check failed: {e}");
    }
}

/// The updater runs the installer, which updates the installed copy, never a portable exe.
const PORTABLE: &str =
    "Portable mode can't update itself. Download the new version and replace the exe.";

fn portable(app: &AppHandle) -> CmdResult<()> {
    if app.state::<AppState>().portable {
        return Err(PORTABLE.into());
    }
    Ok(())
}

async fn check(app: &AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_updater::UpdaterExt;
    portable(app)?;
    // The plugin sets no timeout: a stalled connection would hang the check, or hold the
    // install slot (and block Automation start) for the whole session. Idle limits, not a
    // total one, so a slow but moving download still finishes. The found Update keeps them.
    let root = app.state::<AppState>().paths.root.clone();
    let bad = crate::updates::bad(&root);
    let mut b = app
        .updater_builder()
        // the one that did not start here is not offered a second time
        .version_comparator(move |now, new| {
            new.version > now && bad.as_deref() != Some(&*new.version.to_string())
        });
    if flag(app, "/updates/early") {
        let feeds = crate::updates::early_feeds().await;
        if !feeds.is_empty() {
            b = b.endpoints(feeds).map_err(|e| e.to_string())?;
        }
    }
    let u = b
        .configure_client(|b| {
            b.connect_timeout(std::time::Duration::from_secs(15))
                .read_timeout(std::time::Duration::from_secs(30))
        })
        .build()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?;
    let v = u.as_ref().map(|u| u.version.clone());
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = u;
    crate::commands::state_changed(app, &["update"]); // found or gone
    Ok(v)
}

/// Version of an available update. `force` checks now; otherwise the last check's result.
#[tauri::command]
pub async fn update_check(app: AppHandle, force: bool) -> CmdResult<Option<String>> {
    if !force {
        let g = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        return Ok(g.as_ref().map(|u| u.version.clone())); // portable: never set
    }
    portable(&app)?;
    check(&app).await.map_err(|e| {
        log::info!("update check failed: {e}");
        "Couldn't check for updates.".into()
    })
}

pub const UPDATE_BUSY: &str = "UPDATE_BUSY";
static INSTALLING: AtomicBool = AtomicBool::new(false);

/// An update is downloading or installing (background work must not be restarted: Windows
/// exits inside `install`).
pub fn update_installing() -> bool {
    INSTALLING.load(Ordering::SeqCst)
}

/// The in-flight install slot; dropping it (failure) frees it for a retry.
struct Installing;
impl Installing {
    fn take() -> Option<Self> {
        (!INSTALLING.swap(true, Ordering::SeqCst)).then_some(Installing)
    }
}
impl Drop for Installing {
    fn drop(&mut self) {
        INSTALLING.store(false, Ordering::SeqCst);
    }
}

/// Download, install and restart into the update found by the last check.
#[tauri::command]
pub async fn update_install(app: AppHandle) -> CmdResult<()> {
    install(&app, false).await
}

/// `update_install`; with `at_start`, RMI running it by itself as it opens
/// (`updates.install`). Returns only on failure.
async fn install(app: &AppHandle, at_start: bool) -> CmdResult<()> {
    let app = app.clone();
    // One install at a time, whatever the UI thinks (it may have remounted mid-download).
    portable(&app)?;
    let _busy = Installing::take().ok_or(UPDATE_BUSY)?;
    // cloned: a failed attempt leaves it pending for a retry
    let u = PENDING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or("No update to install.")?;
    // The update screen covers the app until RMI restarts; a failure hands it back.
    set_phase(
        &app,
        Phase::Installing {
            version: u.version.clone(),
        },
    );
    let r = install_held(&app, u, at_start).await;
    set_phase(&app, Phase::Done);
    r
}

/// `install` with the install slot held. Returns only on failure.
async fn install_held(
    app: &AppHandle,
    u: tauri_plugin_updater::Update,
    at_start: bool,
) -> CmdResult<()> {
    let app = app.clone();
    let fail = |e: tauri_plugin_updater::Error| {
        let m = format!("The update could not be installed: {e}");
        log::warn!("{m}");
        m
    };
    let (mut got, mut shown) = (0u64, u64::MAX);
    let on_chunk = |n: usize, total: Option<u64>| {
        got += n as u64;
        // per whole percent (per MiB when the size is unknown), not per chunk
        let step = total.map_or(got >> 20, |t| got * 100 / t.max(1));
        if step != shown {
            shown = step;
            let _ = app.emit(UPDATE_PROGRESS, (got, total));
        }
    };
    let bytes = u.download(on_chunk, || {}).await.map_err(fail)?;
    // Nobody asked for this restart: check before pausing background work so a busy launch
    // doesn't bounce automation/watcher unnecessarily.
    if at_start && crate::launch::launcher::busy() {
        return Err("a launch is running; the update waits for the next start".into());
    }
    // Windows exits inside `install` (no RunEvent::Exit): stop background work first, but keep
    // the vault open so a failure still shows in Settings. Elsewhere restart() -> Exit -> shutdown.
    let was_running = cfg!(windows) && pause(&app).await;
    if at_start && crate::launch::launcher::busy() {
        if cfg!(windows) {
            resume(&app, was_running).await;
        }
        return Err("a launch is running; the update waits for the next start".into());
    }
    if cfg!(windows) {
        crate::accounts::signin::close_session_windows(&app);
    }
    // Settings write and installer run block: off the async workers.
    let a = app.clone();
    let done = tauri::async_runtime::spawn_blocking(move || {
        if cfg!(windows) {
            // Windows exits inside u.install(): never leave a copied secret on the clipboard.
            crate::accounts::cmds::clear_secret_clip(&a.state::<AppState>().accounts);
        }
        // The way back, should the new version not start. Without one the update still goes on.
        if let Err(e) = crate::updates::keep(&a.state::<AppState>().paths.root) {
            log::warn!("this version could not be kept for the way back: {e}");
        }
        // Set before install: Windows relaunches from inside it.
        just_installed(&a, true, at_start);
        let r = u.install(bytes);
        if r.is_err() {
            just_installed(&a, false, false);
        }
        r
    })
    .await
    .map_err(|e| format!("internal error: {e}"))
    .and_then(|r| r.map_err(fail));
    if let Err(m) = done {
        if cfg!(windows) {
            resume(&app, was_running).await;
        }
        return Err(m);
    }
    app.restart()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recent(id: u64, name: &str) -> Recent {
        Recent {
            place_id: id,
            name: name.into(),
            thumbnail: None,
            last_played_at: String::new(),
        }
    }

    fn acct(id: &str, pinned: bool, order: i64, alias: Option<&str>, user: &str) -> Account {
        Account {
            id: id.into(),
            pinned,
            order,
            alias: alias.map(Into::into),
            username: user.into(),
            ..Default::default()
        }
    }

    #[test]
    fn login_ids_match_any_name_and_skip_friend_paused() {
        let mut paused = acct("3", false, 0, None, "Carl");
        paused.friend_paused = true;
        let mut shown = acct("4", false, 0, None, "user4");
        shown.display_name = "Dee".into();
        let all = [
            acct("1", false, 0, Some("Main"), "alice"),
            acct("2", false, 0, None, "Bob"),
            paused,
            shown,
        ];
        assert_eq!(
            login_ids(" main, BOB ,carl,dee,,nobody", &all, &[]),
            ["1", "2", "4"]
        );
        assert!(login_ids("", &all, &[]).is_empty());
        // a client that runs already is not launched again (the restart after an update)
        let mut up = acct("5", false, 0, None, "Eve");
        up.tracker_id = "t5".into();
        let all = [acct("1", false, 0, Some("Main"), "alice"), up];
        assert_eq!(login_ids("main, eve", &all, &["t5".into()]), ["1"]);
    }

    #[test]
    fn update_screen_phases_as_the_page_reads_them() {
        let j = |p: Phase| serde_json::to_value(p).unwrap();
        assert_eq!(j(Phase::Checking), json!({ "phase": "checking" }));
        assert_eq!(
            j(Phase::Installing {
                version: "1.2.0".into()
            }),
            json!({ "phase": "installing", "version": "1.2.0" })
        );
        assert_eq!(j(Phase::Done), json!({ "phase": "done" }));
    }

    #[test]
    fn one_install_at_a_time() {
        let a = Installing::take().expect("free");
        assert!(Installing::take().is_none(), "second install refused");
        drop(a); // the first one failed
        assert!(Installing::take().is_some(), "retry allowed");
    }

    #[test]
    fn locked_is_empty() {
        let m = model(
            true,
            false,
            &[recent(1, "A")],
            &[acct("a", true, 0, None, "u")],
        );
        assert!(m.recents.is_empty() && m.favorites.is_empty());
    }

    #[test]
    fn builds_items() {
        let rs: Vec<Recent> = (1..=12).map(|i| recent(i, "")).collect();
        let accts = [
            acct("b", true, 2, None, "bob"),
            acct("x", false, 0, None, "nope"),
            acct("a", true, 1, Some("Al"), "al1"),
        ];
        let m = model(false, false, &rs, &accts);
        assert_eq!(m.recents.len(), MAX_ITEMS);
        assert_eq!(m.recents[0], ("r:1".into(), "1".into()));
        assert_eq!(
            m.favorites,
            vec![("f:a".into(), "Al".into()), ("f:b".into(), "bob".into())]
        );
        // privacy mode: no names in the native menu
        let m = model(false, true, &rs, &accts);
        assert_eq!(
            m.favorites,
            vec![
                ("f:a".into(), "Account 1".into()),
                ("f:b".into(), "Account 2".into())
            ]
        );
    }

    #[test]
    fn escapes_ampersand_on_windows() {
        let m = model(false, false, &[recent(5, "Cops & Robbers")], &[]);
        let want = if cfg!(windows) {
            "Cops && Robbers"
        } else {
            "Cops & Robbers"
        };
        assert_eq!(m.recents[0].1, want);
    }
}
