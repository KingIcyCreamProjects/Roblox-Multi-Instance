//! Old Roblox logs: a client writes up to some hundred MB a day and Roblox rarely cleans up
//! after itself. Logs of closed clients go after a few days, crash handler logs with them.
//! Studio's never, and nothing RMI reads is touched: it reads only what a running client writes.

use super::{win, LOG_AFTER_MS, LOG_BEFORE_MS};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const KEEP: Duration = Duration::from_secs(3 * 86_400);
/// Not while RMI and the clients start.
const FIRST: Duration = Duration::from_secs(5 * 60);
const EVERY: Duration = Duration::from_secs(12 * 3600);

/// `<version>_<time>_Player_<id>_last.log`, or `..._Player_<id>_CrashHandler_last.log`.
fn is_client_log(name: &str) -> bool {
    name.ends_with(".log") && name.contains("_Player_")
}

/// Player logs in `dirs` last written `KEEP` ago or longer, with their size. Never one that may
/// belong to a client that runs (`starts`, secs), however long that has been silent. The file is
/// asked, not its folder: Windows shows a stale time there for a file that is still open.
fn old_logs(dirs: &[PathBuf], now: SystemTime, starts: &[i64]) -> Vec<(PathBuf, u64)> {
    let files = dirs.iter().filter_map(|d| std::fs::read_dir(d).ok());
    files
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_client_log))
        .filter_map(|e| {
            let m = std::fs::metadata(e.path()).ok()?;
            let old = m.is_file() && m.modified().ok()? < now - KEEP;
            (old && !in_use(m.created().ok(), starts)).then(|| (e.path(), m.len()))
        })
        .collect()
}

/// As `pick_log` matches them: a client's log appears right around its start.
fn in_use(created: Option<SystemTime>, starts: &[i64]) -> bool {
    let ms = |t: SystemTime| Some(t.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64);
    let Some(c) = created.and_then(ms) else {
        return !starts.is_empty(); // the disk keeps no such time
    };
    let near = |s: &i64| c >= s * 1000 - LOG_BEFORE_MS && c <= s * 1000 + LOG_AFTER_MS + 1000;
    starts.iter().any(near)
}

fn delete(files: Vec<(PathBuf, u64)>) {
    let (mut n, mut bytes) = (0, 0);
    for (f, len) in files {
        match std::fs::remove_file(&f) {
            Ok(()) => (n, bytes) = (n + 1, bytes + len),
            Err(e) => log::debug!("old Roblox log not deleted: {e}"),
        }
    }
    if n > 0 {
        log::info!("deleted {n} old Roblox logs ({} MB)", bytes >> 20);
    }
}

fn clean() {
    // Which clients run is unknown: next time.
    let Some(running) = win::running_clients() else {
        return;
    };
    let starts: Vec<i64> = running.iter().map(|c| c.1).collect();
    delete(old_logs(&win::log_dirs(), SystemTime::now(), &starts));
}

/// Twice a day while RMI runs.
pub fn spawn() {
    if cfg!(debug_assertions) {
        return; // a test copy leaves the real logs alone
    }
    tauri::async_runtime::spawn(async {
        tokio::time::sleep(FIRST).await;
        loop {
            let _ = tauri::async_runtime::spawn_blocking(clean).await;
            tokio::time::sleep(EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_client_logs_go_and_none_of_a_running_client() {
        let d = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let day = Duration::from_secs(86_400);
        let put = |name: &str, days: u32| {
            let f = std::fs::File::create(d.path().join(name)).unwrap();
            f.set_modified(now - day * days).unwrap();
        };
        put("0.7_2026_Player_A_last.log", 10);
        put("0.7_2026_Player_A_CrashHandler_last.log", 10);
        put("0.7_2026_Player_B_last.log", 5);
        put("0.7_2026_Player_C_last.log", 1);
        put("0.7_2026_Studio_D_last.log", 10);
        put("cacert.pem", 10);
        let dirs = [d.path().to_owned(), d.path().join("missing")];
        let old = |starts: &[i64]| {
            let files = old_logs(&dirs, now, starts);
            let mut names: Vec<String> = files
                .iter()
                .map(|f| f.0.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let gone = [
            "0.7_2026_Player_A_CrashHandler_last.log",
            "0.7_2026_Player_A_last.log",
            "0.7_2026_Player_B_last.log",
        ];
        assert_eq!(old(&[]), gone);
        // clients that started when these files appeared may own them all (a Mac moves that time
        // back along with the last write)
        let secs = |t: SystemTime| t.duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let appeared = |f: &str| secs(d.path().join(f).metadata().unwrap().created().unwrap());
        assert!(old(&gone.map(appeared)).is_empty());
        // one that runs for a week wrote its own back then
        assert_eq!(old(&[secs(now) - 7 * 86_400]), gone);
        delete(old_logs(&dirs, now, &[]));
        assert!(old(&[]).is_empty());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 3);
    }
}
