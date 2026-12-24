//! Updates in two steps, and the way back. The early feed (`updates.early`) reads GitHub's list of
//! releases and takes pre-releases too; everyone else gets what is marked "latest". Before an
//! update installs, the version that runs is copied to `<data>/previous`. A new version that twice
//! never got as far as a working window is replaced by that copy on its third start.
//!
//! Only `boot.json` and `previous` belong to this. The vault and the settings are never touched.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager};

const ME: &str = env!("CARGO_PKG_VERSION");
/// Starts without a working window before the version before comes back.
const TRIES: u32 = 2;
/// The window works for this long: the version is good.
const PROVEN: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
struct Boot {
    /// The version `previous` holds, while the one after it is not proven.
    kept: Option<String>,
    /// Starts of the new version that never proved it.
    starts: u32,
    /// The process of the last of them.
    pid: u32,
    /// Did not start here: not offered again.
    bad: Option<String>,
    /// The owner still has to hear that `bad` was replaced.
    tell: bool,
}

fn file(root: &Path) -> PathBuf {
    root.join("boot.json")
}

fn read(root: &Path) -> Boot {
    let b = std::fs::read(file(root)).ok();
    b.and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write(root: &Path, b: &Boot) -> io::Result<()> {
    crate::settings::save(&file(root), &json!(b))
}

#[derive(Debug, PartialEq)]
enum Next {
    Go,
    /// Nothing to go back to any more: throw the copy away.
    Clean,
    Back,
}

/// What this start means. `twin`: the last counted start is still running (somebody opened RMI
/// twice), `copy`: this process is the copy in `previous`.
fn next(b: &mut Boot, me: &str, twin: bool, copy: bool) -> Next {
    let Some(kept) = &b.kept else {
        return Next::Go;
    };
    if copy || twin {
        return Next::Go;
    }
    if kept == me {
        // put back, or the installer never finished
        (b.kept, b.starts) = (None, 0);
        return Next::Clean;
    }
    if b.starts < TRIES {
        b.starts += 1;
        b.pid = std::process::id();
        return Next::Go;
    }
    b.tell |= b.bad.as_deref() != Some(me);
    b.bad = Some(me.to_owned());
    Next::Back
}

/// What an update replaces: the exe, the .app folder, the AppImage. `None`: a system package,
/// which its own package manager looks after.
fn installed() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(windows) {
        Some(exe)
    } else if cfg!(target_os = "macos") {
        let app = |p: &&Path| p.extension().is_some_and(|e| e == "app");
        exe.ancestors().find(app).map(Path::to_path_buf)
    } else {
        std::env::var_os("APPIMAGE").map(PathBuf::from)
    }
}

fn previous(root: &Path) -> PathBuf {
    root.join("previous")
}

fn beside(home: &Path, end: &str) -> PathBuf {
    let mut s = home.as_os_str().to_owned();
    s.push(end);
    s.into()
}

fn aside(home: &Path) -> PathBuf {
    beside(home, ".broken")
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if !from.is_dir() {
        std::fs::copy(from, to)?;
        // on the disk before anything is renamed or noted down; no harm where that is refused
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .open(to)
            .and_then(|f| f.sync_all());
        return Ok(());
    }
    // an .app keeps its links, rights and signature only this way
    let ok = std::process::Command::new("/usr/bin/ditto")
        .args([from, to])
        .status()?
        .success();
    ok.then_some(())
        .ok_or_else(|| io::Error::other("ditto failed"))
}

fn remove(p: &Path) {
    let r = if p.is_dir() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    };
    if let Err(e) = r {
        if e.kind() != io::ErrorKind::NotFound {
            eprintln!("RMI: old version not removed: {e}");
        }
    }
}

/// `kept` over `home`. On any failure `home` is as it was. The slow part, the copy, is made next
/// to it first: ended in the middle of that (power off), RMI is still there.
fn swap(kept: &Path, home: &Path) -> io::Result<()> {
    let (aside, fresh) = (aside(home), beside(home, ".back"));
    remove(&aside);
    remove(&fresh);
    copy(kept, &fresh)
        // a running exe can be renamed, not overwritten
        .and_then(|()| std::fs::rename(home, &aside))
        .and_then(|()| {
            std::fs::rename(&fresh, home).inspect_err(|_| {
                let _ = std::fs::rename(&aside, home);
            })
        })
        .inspect_err(|_| remove(&fresh))
}

/// This process counted as a try.
static COUNTED: AtomicBool = AtomicBool::new(false);

fn alive(pid: u32, exe: &Path) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let mut s = System::new();
    let p = Pid::from_u32(pid);
    let what = ProcessRefreshKind::nothing().with_exe(UpdateKind::Always);
    s.refresh_processes_specifics(ProcessesToUpdate::Some(&[p]), true, what);
    s.process(p).is_some_and(|x| x.exe() == Some(exe))
}

/// The very first thing RMI does: count this start, or put the version before back and start it.
/// Then this never returns.
pub fn boot(root: &Path) {
    let mut b = read(root);
    if b.kept.is_none() {
        return;
    }
    let (Some(home), Ok(exe)) = (installed(), std::env::current_exe()) else {
        return;
    };
    let dir = previous(root);
    let was = b.clone();
    let what = next(&mut b, ME, alive(was.pid, &exe), exe.starts_with(&dir));
    if b != was {
        if let Err(e) = write(root, &b) {
            // not counted: then nothing may be put back either
            eprintln!("RMI: boot.json not saved: {e}");
            return;
        }
    }
    match what {
        Next::Go => COUNTED.store(b.starts > was.starts, Ordering::SeqCst),
        Next::Clean => {
            remove(&dir);
            remove(&aside(&home));
        }
        Next::Back => {
            let Some(kept) = home.file_name().map(|n| dir.join(n)) else {
                return;
            };
            let to = match swap(&kept, &home) {
                Ok(()) => &home,
                Err(e) => {
                    // the program folder is not ours to write: the copy itself runs
                    eprintln!("RMI: the version before could not be put back: {e}");
                    &kept
                }
            };
            // inside an .app: the same file in it that runs now
            let run = exe
                .strip_prefix(&home)
                .ok()
                .filter(|r| !r.as_os_str().is_empty())
                .map_or_else(|| to.clone(), |r| to.join(r));
            let args = std::env::args_os().skip(1);
            match std::process::Command::new(&run).args(args).spawn() {
                Ok(_) => std::process::exit(0),
                Err(e) => eprintln!("RMI: the version before did not start: {e}"),
            }
        }
    }
}

/// Before an update installs: keep the version that runs. Blocking.
pub fn keep(root: &Path) -> io::Result<()> {
    let Some(home) = installed() else {
        return Ok(());
    };
    let dir = previous(root);
    if !home.starts_with(&dir) {
        remove(&dir);
        std::fs::create_dir_all(&dir)?;
        let name = home.file_name().ok_or(io::ErrorKind::NotFound)?;
        copy(&home, &dir.join(name))?;
    }
    let b = Boot {
        kept: Some(ME.to_owned()),
        bad: read(root).bad,
        ..Default::default()
    };
    write(root, &b)
}

/// RMI closed in the normal way before it was proven: that start does not count.
pub fn left(root: &Path) {
    if COUNTED.swap(false, Ordering::SeqCst) {
        let mut b = read(root);
        b.starts = b.starts.saturating_sub(1);
        let _ = write(root, &b);
    }
}

/// The version that did not start here.
pub fn bad(root: &Path) -> Option<String> {
    read(root).bad
}

#[derive(Serialize)]
pub struct PutBack {
    /// The version that did not start.
    bad: String,
    now: &'static str,
}

/// The page is up and can ask: from here on it only has to stay up for a moment. Returns what to
/// tell the owner about the last start, if anything.
#[tauri::command]
pub async fn update_started(app: AppHandle) -> Option<PutBack> {
    let root = app.state::<crate::AppState>().paths.root.clone();
    if COUNTED.load(Ordering::SeqCst) {
        let root = root.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(PROVEN).await;
            let _ = tauri::async_runtime::spawn_blocking(move || {
                if !COUNTED.swap(false, Ordering::SeqCst) {
                    return;
                }
                let mut b = read(&root);
                (b.kept, b.starts) = (None, 0);
                if let Err(e) = write(&root, &b) {
                    return log::warn!("boot.json not saved: {e}");
                }
                remove(&previous(&root));
                log::info!("RMI {ME} starts fine");
            })
            .await;
        });
    }
    let b = read(&root);
    let bad = b.bad.filter(|v| b.tell && v != ME)?;
    Some(PutBack { bad, now: ME })
}

/// The owner read it.
#[tauri::command]
pub async fn update_back_seen(app: AppHandle) -> crate::commands::CmdResult<()> {
    crate::commands::blocking(&app, |st| {
        let mut b = read(&st.paths.root);
        b.tell = false;
        write(&st.paths.root, &b).map_err(|e| format!("Could not save that: {e}"))
    })
    .await
}

const RELEASES: &str =
    "https://api.github.com/repos/KingIcyCreamProjects/Roblox-Multi-Instance/releases?per_page=10";
const DOWNLOADS: &str =
    "https://github.com/KingIcyCreamProjects/Roblox-Multi-Instance/releases/download/";

/// The feed in tauri.conf.json.
const STABLE: &str =
    "https://github.com/KingIcyCreamProjects/Roblox-Multi-Instance/releases/latest/download/latest.json";

/// "v1.4.0" → (1, 4, 0).
fn version(tag: &str) -> Option<(u32, u32, u32)> {
    let mut n = tag.trim_start_matches('v').split('.').map(|p| p.parse());
    let v = (n.next()?.ok()?, n.next()?.ok()?, n.next()?.ok()?);
    n.next().is_none().then_some(v)
}

/// `latest.json` of the newest release in GitHub's answer, pre-releases included.
fn newest(list: &Value) -> Option<url::Url> {
    let of = |r: &Value| {
        if r["draft"] == true {
            return None;
        }
        let v = version(r["tag_name"].as_str()?)?;
        let feed = r["assets"].as_array()?.iter();
        let mut feed = feed.filter(|a| a["name"] == "latest.json");
        let u = feed.next()?["browser_download_url"].as_str()?;
        Some((v, u.starts_with(DOWNLOADS).then(|| u.parse().ok())??))
    };
    let all = list.as_array()?.iter().filter_map(of);
    all.max_by_key(|(v, _): &(_, url::Url)| *v).map(|(_, u)| u)
}

/// Where someone who gets updates first looks, the normal feed behind it. Empty when GitHub does
/// not say.
pub async fn early_feeds() -> Vec<url::Url> {
    let ask = async {
        let c = reqwest::Client::builder()
            .user_agent(concat!("Roblox-Multi-Instance/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(10))
            .build()?;
        let r = c.get(RELEASES).send().await?.error_for_status()?;
        r.json::<Value>().await
    };
    match ask.await {
        Ok(v) => newest(&v).into_iter().chain(STABLE.parse()).collect(),
        Err(e) => {
            log::info!("early updates: GitHub did not answer: {}", e.without_url());
            vec![]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(v: &str) -> Boot {
        Boot {
            kept: Some(v.into()),
            ..Default::default()
        }
    }

    #[test]
    fn two_bad_starts_and_the_third_goes_back() {
        let mut b = kept("1.4.0");
        assert_eq!(next(&mut b, "1.5.0", false, false), Next::Go);
        assert_eq!(next(&mut b, "1.5.0", false, false), Next::Go);
        assert_eq!((b.starts, b.pid), (2, std::process::id()));
        // opened twice while the first one is still coming up: no third try
        assert_eq!(next(&mut b, "1.5.0", true, false), Next::Go);
        assert_eq!(next(&mut b, "1.5.0", false, false), Next::Back);
        assert_eq!((b.bad.as_deref(), b.tell), (Some("1.5.0"), true));
        // the old one is up again: the copy can go, what was bad is remembered
        assert_eq!(next(&mut b, "1.4.0", false, false), Next::Clean);
        assert_eq!((b.kept.as_deref(), b.starts), (None, 0));
        assert_eq!(b.bad.as_deref(), Some("1.5.0"));
        assert_eq!(next(&mut b, "1.4.0", false, false), Next::Go);
    }

    #[test]
    fn the_copy_itself_never_counts_and_stays() {
        let mut b = kept("1.4.0");
        b.starts = 2;
        assert_eq!(next(&mut b, "1.5.0", false, false), Next::Back);
        b.tell = false; // read
        assert_eq!(next(&mut b, "1.4.0", false, true), Next::Go);
        // the shortcut still opens the bad one: back again, without a second message
        assert_eq!(next(&mut b, "1.5.0", false, false), Next::Back);
        assert!(!b.tell);
    }

    #[test]
    fn without_a_copy_nothing_is_counted() {
        let mut b = Boot::default();
        assert_eq!(next(&mut b, "1.5.0", false, false), Next::Go);
        assert_eq!(b, Boot::default());
    }

    #[test]
    fn swap_is_all_or_nothing() {
        let d = tempfile::tempdir().unwrap();
        let (home, old) = (d.path().join("rmi.exe"), d.path().join("old.exe"));
        std::fs::write(&home, "new").unwrap();
        assert!(swap(&old, &home).is_err(), "no copy to put back");
        assert_eq!(std::fs::read(&home).unwrap(), b"new");
        std::fs::write(&old, "old").unwrap();
        swap(&old, &home).unwrap();
        assert_eq!(std::fs::read(&home).unwrap(), b"old");
        assert_eq!(std::fs::read(aside(&home)).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 3, "no .back");
    }

    /// A power cut in the middle of the copy must leave a working RMI: `home` stays where it is
    /// until the copy is whole. (Held open like here it can't be renamed, so an earlier try would
    /// give another error.)
    #[cfg(windows)]
    #[test]
    fn swap_moves_nothing_before_the_copy_is_whole() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("rmi.exe");
        std::fs::write(&home, "new").unwrap();
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&home)
            .unwrap();
        let e = swap(&d.path().join("gone.exe"), &home).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound, "{e}");
    }

    #[test]
    fn early_takes_the_highest_version_with_a_feed() {
        let feed = |v: &str| json!([{ "name": "latest.json", "browser_download_url": format!("{DOWNLOADS}{v}/latest.json") }]);
        let l = json!([
            { "tag_name": "v1.4.1", "draft": false, "prerelease": false, "assets": feed("v1.4.1") },
            { "tag_name": "v1.10.0", "draft": false, "prerelease": true, "assets": feed("v1.10.0") },
            { "tag_name": "v1.11.0", "draft": true, "assets": feed("v1.11.0") },
            { "tag_name": "v1.12.0", "draft": false, "assets": [] },
            { "tag_name": "nightly", "draft": false, "assets": feed("nightly") },
            { "tag_name": "v9.0.0", "draft": false, "assets": [{ "name": "latest.json", "browser_download_url": "https://example.com/latest.json" }] },
        ]);
        assert_eq!(
            newest(&l).unwrap().as_str(),
            format!("{DOWNLOADS}v1.10.0/latest.json")
        );
        assert_eq!(newest(&json!({ "message": "rate limit" })), None);
    }
}
