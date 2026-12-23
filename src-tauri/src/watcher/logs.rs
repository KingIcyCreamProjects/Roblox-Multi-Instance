//! Old Roblox logs: a client writes up to some hundred MB a day and Roblox rarely cleans up
//! after itself. Logs of closed clients go after a few days, crash handler logs with them.
//! Studio's never, and nothing RMI reads is touched: it reads only what a running client writes.

use super::win;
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

/// Player logs in `dirs` last written before `before`, with their size. The file is asked, not
/// its folder: Windows shows a stale time there for a file that is still open.
fn old_logs(dirs: &[PathBuf], before: SystemTime) -> Vec<(PathBuf, u64)> {
    let files = dirs.iter().filter_map(|d| std::fs::read_dir(d).ok());
    files
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_client_log))
        .filter_map(|e| {
            let m = std::fs::metadata(e.path()).ok()?;
            (m.is_file() && m.modified().ok()? < before).then(|| (e.path(), m.len()))
        })
        .collect()
}

/// The oldest time a log may be left alone from: `KEEP` ago, or the start of the oldest running
/// client (secs), whichever is earlier. A client's log is written after its start.
fn limit(now: SystemTime, oldest_client: Option<i64>) -> SystemTime {
    let keep = now - KEEP;
    let started = oldest_client.map(|s| UNIX_EPOCH + Duration::from_secs(s.max(0) as u64));
    started.map_or(keep, |s| s.min(keep))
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
    let oldest = running.iter().map(|c| c.1).min();
    delete(old_logs(&win::log_dirs(), limit(SystemTime::now(), oldest)));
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
        let old = |oldest: Option<u32>| {
            let secs = |days| {
                (now - day * days)
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_secs()
            };
            let files = old_logs(&dirs, limit(now, oldest.map(|d| secs(d) as i64)));
            let mut names: Vec<String> = files
                .iter()
                .map(|f| f.0.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let a = "0.7_2026_Player_A_CrashHandler_last.log";
        let a2 = "0.7_2026_Player_A_last.log";
        assert_eq!(old(None), [a, a2, "0.7_2026_Player_B_last.log"]);
        assert_eq!(old(Some(1)).len(), 3);
        // a client runs for a week: B may be its log, silent for five days
        assert_eq!(old(Some(7)), [a, a2]);
        delete(old_logs(&dirs, limit(now, None)));
        assert!(old(None).is_empty());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 3);
    }
}
