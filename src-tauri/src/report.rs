//! "Send a problem": what a bug report needs and nothing about anyone. RMI only makes the text; the
//! page shows it, and the owner posts it on GitHub themself.

use crate::commands::{guard, CmdResult};
use crate::{settings, AppState};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;
use tauri::AppHandle;

/// Warnings and errors shown, newest last.
const LINES: usize = 40;
const LINE_MAX: usize = 300;
const CRASH_MAX: usize = 1200;
const TAIL: u64 = 256 * 1024;

#[derive(Serialize)]
pub struct Report {
    /// Version, system, changed switches, the last crash.
    info: Vec<String>,
    /// The last warnings and errors. Left out while locked: RMI cannot take names out of them then.
    log: Vec<String>,
    locked: bool,
}

/// What is taken out whatever it is, with what stands there instead. In order.
static SHAPES: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        // a link keeps its site: the rest can hold a private server code
        (r"(?i)\b(https?|wss?)://([^\s/?#@]+)[^\s]*", "$1://$2/..."),
        (r"(?i)[\w.+-]+@[\w-]+\.[\w.-]+", "[email]"),
        (r"(?i)\b[\w-]+(?:\.[\w-]+)*\.ts\.net\b", "[address]"),
        (
            r"\b(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)\b",
            "[address]",
        ),
        (
            r"(?i)\b(?:[0-9a-f]{1,4}:){3,7}(?::?[0-9a-f]{1,4})+\b",
            "[address]",
        ),
        // folders up to their last part: names like to hide in them
        (
            r#"(?i)(?:\b[a-z]:|~|\\\\\?|/(?:Users|home|Volumes|mnt|media))[\\/](?:[^\r\n"':;,|<>]*[\\/])?[^\s"',;]*"#,
            "[folder]",
        ),
        (
            r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b",
            "[id]",
        ),
        (r"[A-Za-z0-9_+=-]{32,}", "[id]"),
        (r"\d{6,}", "[id]"),
    ]
    .into_iter()
    .map(|(r, to)| (Regex::new(r).expect("fixed"), to))
    .collect()
});

/// Any of `names`, whole words only, any case.
fn names_re(names: &[String]) -> Option<Regex> {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut all: Vec<&str> = names.iter().map(|n| n.trim()).collect();
    all.retain(|n| !n.is_empty());
    all.sort_by_key(|n| std::cmp::Reverse(n.len())); // "Bob Smith" before "Bob"
    let parts: Vec<String> = all
        .iter()
        .map(|n| {
            let a = if word(n.chars().next()) { r"\b" } else { "" };
            let b = if word(n.chars().last()) { r"\b" } else { "" };
            format!("{a}{}{b}", regex::escape(n))
        })
        .collect();
    (!parts.is_empty())
        .then(|| {
            regex::RegexBuilder::new(&format!("(?i){}", parts.join("|")))
                .size_limit(50 << 20)
                .build()
                .ok()
        })
        .flatten()
}

/// Cookies, tokens and the saved secrets first, by the same rules as the log.
fn scrub(text: &str, names: Option<&Regex>) -> String {
    strip(crate::logging::redact(text), names)
}

fn strip(mut s: String, names: Option<&Regex>) -> String {
    if let Some(r) = names {
        s = r.replace_all(&s, "[name]").into_owned();
    }
    for (r, to) in SHAPES.iter() {
        s = r.replace_all(&s, *to).into_owned();
    }
    s
}

/// Everything RMI knows a person or a machine by, and how many accounts there are (`None`:
/// locked). From one look at the vault: with two, an unlock in between would show the log with
/// every name in it.
fn names(st: &AppState) -> (Vec<String>, Option<usize>) {
    let mut out: Vec<String> = ["USERNAME", "USER", "COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .collect();
    if let Some(home) = dirs::home_dir().as_deref().and_then(Path::file_name) {
        out.push(home.to_string_lossy().into_owned());
    }
    {
        let s = st.settings.lock().unwrap_or_else(|e| e.into_inner());
        for p in [
            "/friend/username",
            "/friend/ownerUsername",
            "/remote/deviceName",
        ] {
            out.extend(s.pointer(p).and_then(Value::as_str).map(Into::into));
        }
        let presets = s.get("presets").and_then(Value::as_array);
        let named = presets.into_iter().flatten().filter_map(|p| p.get("name"));
        out.extend(named.filter_map(Value::as_str).map(Into::into));
        let login = s.pointer("/startup/accounts").and_then(Value::as_str);
        out.extend(login.unwrap_or_default().split(',').map(Into::into));
    }
    let accounts = guard(&st.vault).as_ref().map(|v| {
        let p = v.payload();
        for a in &p.accounts {
            out.extend([
                a.username.clone(),
                a.display_name.clone(),
                a.alias.clone().unwrap_or_default(),
                a.id.clone(),
                a.group.clone(),
            ]);
        }
        out.extend(p.groups.iter().cloned());
        p.accounts.len()
    });
    if accounts.is_some() {
        // "Could not reach <computer>." and the like
        out.extend(crate::remote::viewer::peer_names(st));
    }
    // "friend" is the name everybody starts with, and a word RMI's own lines are full of
    out.retain(|n| n != "friend");
    (out, accounts)
}

/// Switches and numbers that are not as they come, as "launch.delayMs: 1000". No free text: it
/// could be anything.
fn changed(s: &Value) -> Vec<String> {
    fn walk(def: &Value, now: &Value, path: &str, out: &mut Vec<String>) {
        if let (Value::Object(d), Value::Object(n)) = (def, now) {
            for (k, dv) in d {
                let p = format!("{path}.{k}");
                if let Some(nv) = n.get(k) {
                    walk(dv, nv, p.trim_start_matches('.'), out);
                }
            }
            return;
        }
        let plain =
            matches!(now, Value::Bool(_) | Value::Number(_)) || settings::is_choice(path, now);
        if def != now && plain && !path.starts_with("onboarding") {
            let v = now
                .as_str()
                .map_or_else(|| now.to_string(), ToOwned::to_owned);
            out.push(format!("{path}: {v}"));
        }
    }
    let mut out = vec![];
    walk(&settings::defaults(), s, "", &mut out);
    out
}

/// The end of a log file, from its first whole line on.
fn tail(path: &Path) -> String {
    let read = || -> std::io::Result<String> {
        let mut f = std::fs::File::open(path)?;
        let len = f.metadata()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(TAIL)))?;
        let mut b = vec![];
        f.take(TAIL).read_to_end(&mut b)?;
        let s = String::from_utf8_lossy(&b).into_owned();
        Ok(if len > TAIL {
            s.split_once('\n').map_or(String::new(), |x| x.1.to_owned())
        } else {
            s
        })
    };
    read().unwrap_or_default()
}

/// The last entry of crash.log. One entry can have several lines; each starts with its time.
fn last_crash(log: &str) -> Option<&str> {
    let at = log.rfind(" panic: ")?;
    let start = log[..at].rfind('\n').map_or(0, |i| i + 1);
    Some(log[start..].trim_end())
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    s.chars().take(max).chain("...".chars()).collect()
}

fn troubles(log: &str) -> Vec<&str> {
    let bad = |l: &&str| l.contains(" [WARN] ") || l.contains(" [ERROR] ");
    let mut l: Vec<&str> = log.lines().rev().filter(bad).take(LINES).collect();
    l.reverse();
    l
}

fn system() -> String {
    use sysinfo::System;
    let v = |s: Option<String>| s.unwrap_or_default();
    let name = v(System::long_os_version());
    let kernel = v(System::kernel_version());
    format!("System: {name} ({kernel}), {}", std::env::consts::ARCH)
}

fn make(st: &AppState) -> Report {
    let (n, accounts) = names(st);
    let n = names_re(&n);
    let locked = accounts.is_none();
    let clean = |s: &str| scrub(s, n.as_ref());
    let mut info = vec![
        format!(
            "RMI {}{}",
            env!("CARGO_PKG_VERSION"),
            if st.portable { ", portable" } else { "" }
        ),
        system(),
    ];
    if let Some(n) = accounts {
        info.push(format!("Accounts: {n}"));
    }
    let set = changed(&st.settings.lock().unwrap_or_else(|e| e.into_inner()));
    if !set.is_empty() {
        info.push(format!("Changed settings: {}", set.join(", ")));
    }
    if let Some(c) = last_crash(&tail(&st.paths.logs.join("crash.log"))) {
        // locked: only where it happened, the words after that could name somebody
        let c = if locked {
            c.lines().next().unwrap_or(c)
        } else {
            c
        };
        info.push(format!("Last crash: {}", cut(&clean(c), CRASH_MAX)));
    }
    let log = if locked {
        vec![]
    } else {
        let t = tail(&st.paths.logs.join("rmi.log"));
        let l = troubles(&t).into_iter();
        l.map(|l| cut(&clean(l), LINE_MAX)).collect()
    };
    Report { info, log, locked }
}

#[tauri::command]
pub async fn problem_report(app: AppHandle) -> CmdResult<Report> {
    crate::commands::blocking(&app, |st| Ok(make(st))).await
}

/// `logs/crash.asked` holds the time of the last crash the owner was asked about. No file yet
/// (the first start with this version): what lies there is old, so it counts as asked.
fn new_crash(logs: &Path) -> bool {
    let log = tail(&logs.join("crash.log"));
    let last = last_crash(&log).map_or("", stamp);
    match std::fs::read_to_string(logs.join("crash.asked")) {
        Ok(asked) => !last.is_empty() && asked != last,
        Err(_) => {
            asked(logs);
            false
        }
    }
}

fn stamp(entry: &str) -> &str {
    entry.split_once(" panic: ").map_or("", |x| x.0)
}

fn asked(logs: &Path) {
    let log = tail(&logs.join("crash.log"));
    let last = last_crash(&log).map_or("", stamp);
    if let Err(e) = std::fs::write(logs.join("crash.asked"), last) {
        log::warn!("crash.asked not saved: {e}");
    }
}

/// RMI crashed since it last asked about one.
#[tauri::command]
pub async fn crash_pending(app: AppHandle) -> CmdResult<bool> {
    crate::commands::blocking(&app, |st| Ok(new_crash(&st.paths.logs))).await
}

#[tauri::command]
pub async fn crash_asked(app: AppHandle) -> CmdResult<()> {
    crate::commands::blocking(&app, |st| {
        asked(&st.paths.logs);
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nothing_personal_gets_through() {
        let n: Vec<String> = ["Bob Smith", "bobby_99", "Farm A", "pc-of-bob", "😀"]
            .map(Into::into)
            .into();
        let n = names_re(&n);
        for (given, gone) in [
            ("launch of Bobby_99 failed", "obby"),
            ("closed BOB SMITH", "SMITH"),
            ("group Farm A is empty", "Farm"),
            ("alias 😀 set", "😀"),
            ("host pc-of-bob said no", "bob"),
            (
                "GET https://www.roblox.com/games/920587237/x?privateServerLinkCode=1234 failed",
                "9205",
            ),
            (
                "GET https://www.roblox.com/share?code=abc&type=Server",
                "abc",
            ),
            ("post https://discord.com/api/webhooks/12345/tok-en", "tok"),
            ("mail someone.else+x@mail.example.com now", "someone"),
            ("bind 100.72.3.4:7813 failed", "100.72"),
            ("bind fd7a:115c:a1e0::1234:5678 failed", "115c"),
            ("peer desk.tail1234.ts.net down", "tail1234"),
            (
                r"open C:\Users\Someone Else\Desktop\My Stuff\cookies.txt failed",
                "Stuff",
            ),
            (r#"open "D:\Games\Secret Place\a.json""#, "Secret"),
            ("open /Users/someone/Library/x failed", "someone"),
            ("open /home/someone/.config/x failed", "someone"),
            ("account 5f0c1c9e-1111-2222-3333-444455556666 gone", "5f0c"),
            ("user 1234567890 left", "1234567"),
            ("token abcdefghijklmnopqrstuvwxyz0123456789 bad", "qrst"),
        ] {
            let r = strip(given.into(), n.as_ref());
            assert!(!r.contains(gone), "{given} -> {r}");
        }
        assert!(!scrub("Cookie: .ROBLOSECURITY=_|WARNING:-DO-NOT-SHARE", None).contains("SHARE"));
    }

    #[test]
    fn paired_computers_are_names_too() {
        let d = tempfile::tempdir().unwrap();
        let paired = json!({ "paired": [{
            "hash": "ab".repeat(32), "name": "Bobs Laptop", "pairedAt": "", "ip": "100.64.0.9"
        }] });
        std::fs::write(d.path().join("remote.json"), paired.to_string()).unwrap();
        let st = crate::test_state(
            d.path(),
            crate::roblox::RobloxClient::new(crate::roblox::BaseUrls::prod()),
        );
        let line =
            "2026-12-23 21:04:05.123 [ERROR] webview: remote_send: Could not reach Bobs Laptop.\n";
        std::fs::write(st.paths.logs.join("rmi.log"), line).unwrap();
        let r = make(&st);
        assert_eq!((r.locked, r.log.len()), (false, 1));
        // not the made line: other tests save single letters as secrets
        let line = strip(line.into(), names_re(&names(&st).0).as_ref());
        assert!(
            line.trim_end().ends_with("Could not reach [name]."),
            "{line}"
        );
        *st.vault.lock().unwrap() = None;
        assert!(make(&st).log.is_empty());
    }

    #[test]
    fn what_helps_stays() {
        let keep = "2026-12-23 21:04:05.123 [WARN] rmi_lib::launch::launcher: the previous client did not close: timed out (os error 10060) at src/launch/launcher.rs:601:9";
        // not `scrub`: other tests save single letters as secrets
        assert_eq!(strip(keep.into(), None), keep);
        assert_eq!(
            strip("GET https://api.github.com/repos/x failed".into(), None),
            "GET https://api.github.com/... failed"
        );
        // a name inside another word is not that name
        let n = names_re(&["an".into()]);
        assert_eq!(
            strip("the plan can fail".into(), n.as_ref()),
            "the plan can fail"
        );
        assert!(names_re(&["".into(), " ".into()]).is_none());
    }

    #[test]
    fn settings_show_switches_and_never_text() {
        let mut s = settings::defaults();
        s["launch"]["delayMs"] = json!(1000);
        s["theme"] = json!("light");
        s["friend"]["username"] = json!("Bob");
        s["startup"]["accounts"] = json!("Bob, Eve");
        s["onboarding"]["tourDone"] = json!(true);
        s["presets"] = json!([{ "id": "x", "name": "Bob" }]);
        assert_eq!(changed(&s), ["launch.delayMs: 1000", "theme: light"]);
    }

    #[test]
    fn asks_about_a_crash_once() {
        let d = tempfile::tempdir().unwrap();
        let crash = |t: &str| {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(d.path().join("crash.log"))
                .unwrap();
            writeln!(f, "2026-12-23 {t} panic: panicked at x.rs:1:1:\nboom").unwrap();
        };
        crash("10:00:00.000");
        assert!(!new_crash(d.path()), "from before this version");
        assert!(!new_crash(d.path()));
        crash("11:00:00.000");
        assert!(new_crash(d.path()) && new_crash(d.path()), "until answered");
        asked(d.path());
        assert!(!new_crash(d.path()));
        let l = std::fs::read_to_string(d.path().join("crash.log")).unwrap();
        assert_eq!(
            last_crash(&l).unwrap(),
            "2026-12-23 11:00:00.000 panic: panicked at x.rs:1:1:\nboom"
        );
        assert_eq!(last_crash(""), None);
    }

    #[test]
    fn only_warnings_and_errors_newest_last() {
        let l: String = (0..60)
            .map(|i| {
                format!(
                    "d t [{}] x: {i}\n",
                    if i % 2 == 0 { "INFO" } else { "WARN" }
                )
            })
            .collect();
        let t = troubles(&l);
        assert_eq!((t.len(), t[t.len() - 1]), (30, "d t [WARN] x: 59"));
    }
}
