//! Which graphics card the Roblox clients RMI starts render on. Windows keeps a per-exe
//! choice in `HKCU\Software\Microsoft\DirectX\UserGpuPreferences` (value name = full exe
//! path), the same value Settings > System > Display > Graphics writes, and reads it when a
//! process starts. Roblox's exe path changes with every update, so each launch writes it
//! for the exe it is about to start. `gpu-preference.json` in the data folder records the
//! values RMI wrote: RMI only ever changes or removes those, and only while Windows still
//! holds what RMI put there.

use super::{newest_version_dir, parse_handler_command, reg_handler_command, wide, PLAYER_EXE};
use crate::platform::Gpu;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const KEY: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
/// In the data folder: exe path -> the value RMI wrote for it.
const RECORD: &str = "gpu-preference.json";
/// Microsoft Basic Render Driver and other software adapters.
const MICROSOFT: u32 = 0x1414;

/// `VEN&DEV&SUBSYS` in upper-case hex: how Windows names a card in this key. Stable across
/// reboots (a LUID is not).
pub fn adapter_id(ven: u32, dev: u32, subsys: u32) -> String {
    format!("{ven:04X}&{dev:04X}&{subsys:08X}")
}

/// The value Windows Settings writes for "use this specific GPU".
pub fn pref_data(id: &str) -> String {
    format!("SpecificAdapter={id};GpuPreference=1073741824;")
}

/// Real graphics cards, in DXGI order. Blocking (loads the graphics drivers).
pub fn list() -> Vec<Gpu> {
    // SAFETY: plain COM calls; every result is an owned local.
    unsafe { adapters() }.unwrap_or_else(|e| {
        log::warn!("graphics cards not listed: {e}");
        vec![]
    })
}

unsafe fn adapters() -> windows::core::Result<Vec<Gpu>> {
    let f: IDXGIFactory1 = CreateDXGIFactory1()?;
    let mut out: Vec<Gpu> = vec![];
    for a in (0..).map_while(|i| f.EnumAdapters1(i).ok()) {
        let Ok(d) = a.GetDesc1() else {
            continue;
        };
        if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || d.VendorId == MICROSOFT {
            continue;
        }
        let id = adapter_id(d.VendorId, d.DeviceId, d.SubSysId);
        // two identical cards share an id: Windows can't tell them apart either
        if out.iter().any(|g| g.id == id) {
            continue;
        }
        let n = d.Description.iter().position(|&c| c == 0);
        let name = String::from_utf16_lossy(&d.Description[..n.unwrap_or(d.Description.len())]);
        out.push(Gpu {
            id,
            name: name.trim().to_owned(),
        });
    }
    Ok(out)
}

/// Before a launch: start the Roblox player on card `id`. "" or a card that is gone: Windows
/// decides (RMI's earlier value is removed). Blocking. Never fails the launch: logs instead.
pub fn set(data_dir: &Path, id: &str) {
    let here = || {
        // SAFETY: plain COM calls; every result is an owned local.
        unsafe { adapters() }.map(|l| l.iter().any(|g| g.id == id))
    };
    // "" loads no graphics drivers
    let listed = if id.is_empty() { Ok(false) } else { here() };
    let Ok(listed) = listed.inspect_err(|e| log::warn!("graphics cards not listed: {e}")) else {
        return; // not listed is not "gone": the choice already written stays
    };
    let exe = if id.is_empty() {
        None
    } else if !listed {
        log::warn!("graphics card {id} not found: Windows picks the card for Roblox");
        None
    } else {
        let local = dirs::data_local_dir().map(|d| d.join("Roblox").join("Versions"));
        let handler = reg_handler_command()
            .as_deref()
            .and_then(parse_handler_command);
        let exe = player_exe(handler.filter(|e| e.is_file()).as_deref(), local.as_deref());
        if exe.is_none() {
            log::warn!("Roblox player not found: graphics card not set");
            // Keep RMI's existing registry entry intact when the player is transiently absent
            // (e.g. mid-update): never wipe it with `want = None`.
            return;
        }
        exe
    };
    let data = pref_data(id);
    let want = exe
        .as_deref()
        .and_then(Path::to_str)
        .map(|e| (e, data.as_str()));
    if let Err(e) = apply(&Hkcu, &data_dir.join(RECORD), want) {
        log::warn!("graphics card for Roblox not set: {e}");
    }
}

/// The exe a launch starts and that renders: the protocol handler when it is the player
/// itself (vanilla, or a player under another `Versions` folder), else the newest player in
/// the handler's own `Versions` folder (Bloxstrap, Fishstrap), else (no handler) the newest
/// vanilla one, the same fallback `roblox_install` uses.
fn player_exe(handler: Option<&Path>, local_versions: Option<&Path>) -> Option<PathBuf> {
    let newest = |v: &Path| newest_version_dir(v).map(|d| d.join(PLAYER_EXE));
    match handler {
        Some(h)
            if h.file_name()
                .is_some_and(|f| f.eq_ignore_ascii_case(PLAYER_EXE)) =>
        {
            Some(h.to_path_buf())
        }
        Some(h) => newest(&h.parent()?.join("Versions")).or_else(|| newest(local_versions?)),
        None => newest(local_versions?),
    }
}

/// One `UserGpuPreferences` value per exe path.
pub trait Reg {
    fn get(&self, name: &str) -> Option<String>;
    fn set(&self, name: &str, data: &str) -> io::Result<()>;
    fn del(&self, name: &str) -> io::Result<()>;
}

pub struct Hkcu;

impl Reg for Hkcu {
    fn get(&self, name: &str) -> Option<String> {
        let (key, name) = (wide(KEY), wide(name));
        let mut buf = [0u16; 256];
        let mut size = std::mem::size_of_val(&buf) as u32;
        // SAFETY: buffer and size describe the same array; key and name are NUL-terminated.
        // A longer value fails (ERROR_MORE_DATA): never one RMI wrote.
        let r = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        (r == 0).then(|| String::from_utf16_lossy(&buf[..len]))
    }

    fn set(&self, name: &str, data: &str) -> io::Result<()> {
        let (key, name, data) = (wide(KEY), wide(name), wide(data));
        // SAFETY: NUL-terminated wide strings; cbData counts `data` with its NUL.
        let r = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        };
        match r {
            0 => Ok(()),
            e => Err(io::Error::from_raw_os_error(e as i32)),
        }
    }

    fn del(&self, name: &str) -> io::Result<()> {
        let (key, name) = (wide(KEY), wide(name));
        // SAFETY: NUL-terminated wide strings.
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } {
            0 | 2 => Ok(()), // 2: already gone
            e => Err(io::Error::from_raw_os_error(e as i32)),
        }
    }
}

/// Make `want` (exe, value) the only preference RMI holds: every other value in `record` that
/// Windows still holds as RMI wrote it is removed; one changed since is no longer RMI's and
/// is left alone. The record is saved before a write, so RMI never forgets a value it wrote.
pub fn apply(reg: &impl Reg, record: &Path, want: Option<(&str, &str)>) -> io::Result<()> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut rec: BTreeMap<String, String> = match std::fs::read(record) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
            log::warn!("{RECORD} unreadable, started over: {e}");
            BTreeMap::new()
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(e),
    };
    let before = rec.clone();
    rec.retain(|exe, data| {
        if reg.get(exe).as_deref() != Some(data.as_str()) {
            return false;
        }
        if want.is_some_and(|(w, _)| w.eq_ignore_ascii_case(exe)) {
            return true; // still RMI's: rewritten below if the card changed
        }
        match reg.del(exe) {
            Ok(()) => {
                log::info!("removed RMI's graphics card choice for an older Roblox");
                false
            }
            Err(e) => {
                log::warn!("graphics card choice not removed: {e}");
                true
            }
        }
    });
    let write = want.filter(|(exe, data)| reg.get(exe).as_deref() != Some(*data));
    if let Some((exe, data)) = write {
        rec.retain(|k, _| !k.eq_ignore_ascii_case(exe));
        rec.insert(exe.to_owned(), data.to_owned());
    }
    if rec != before {
        crate::settings::save(record, &serde_json::to_value(&rec)?)?;
    }
    if let Some((exe, data)) = write {
        reg.set(exe, data)?;
        log::info!("Roblox starts on the chosen graphics card ({data})");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// The registry key in memory: tests never touch the real one.
    #[derive(Default)]
    struct Fake(RefCell<HashMap<String, String>>);
    impl Reg for Fake {
        fn get(&self, name: &str) -> Option<String> {
            self.0.borrow().get(name).cloned()
        }
        fn set(&self, name: &str, data: &str) -> io::Result<()> {
            self.0.borrow_mut().insert(name.into(), data.into());
            Ok(())
        }
        fn del(&self, name: &str) -> io::Result<()> {
            self.0.borrow_mut().remove(name);
            Ok(())
        }
    }

    #[test]
    fn ids_and_value_match_what_windows_writes() {
        let id = adapter_id(0x10DE, 0x2B85, 0x2057_10DE);
        assert_eq!(id, "10DE&2B85&205710DE");
        assert_eq!(
            adapter_id(0x1002, 0x13C0, 0x8877_1043),
            "1002&13C0&88771043"
        );
        assert_eq!(
            pref_data(&id),
            "SpecificAdapter=10DE&2B85&205710DE;GpuPreference=1073741824;"
        );
    }

    #[test]
    fn writes_the_target_and_removes_only_its_own_values() {
        let d = tempfile::tempdir().unwrap();
        let rec = d.path().join(RECORD);
        let reg = Fake::default();
        let (old, new) = (
            r"C:\R\version-1\RobloxPlayerBeta.exe",
            r"C:\R\version-2\RobloxPlayerBeta.exe",
        );
        let a = pref_data("10DE&2B85&205710DE");
        let b = pref_data("10DE&21C4&C75A1462");
        reg.set("C:\\Game.exe", "GpuPreference=2;").unwrap(); // not RMI's
        apply(&reg, &rec, Some((old, &a))).unwrap();
        assert_eq!(reg.get(old), Some(a.clone()));
        // Roblox updated: the new exe gets it, the old exe's value goes
        apply(&reg, &rec, Some((new, &b))).unwrap();
        assert_eq!(reg.get(new), Some(b.clone()));
        assert_eq!(reg.get(old), None);
        // Windows decides: RMI's value goes, the game's stays
        apply(&reg, &rec, None).unwrap();
        assert_eq!(reg.get(new), None);
        assert_eq!(reg.get("C:\\Game.exe").as_deref(), Some("GpuPreference=2;"));
        assert_eq!(std::fs::read_to_string(&rec).unwrap().trim(), "{}");
    }

    #[test]
    fn a_value_changed_or_already_there_is_not_rmis() {
        let d = tempfile::tempdir().unwrap();
        let rec = d.path().join(RECORD);
        let reg = Fake::default();
        let exe = r"C:\R\version-1\RobloxPlayerBeta.exe";
        let a = pref_data("10DE&2B85&205710DE");
        apply(&reg, &rec, Some((exe, &a))).unwrap();
        reg.set(exe, "GpuPreference=1;").unwrap(); // changed in Windows Settings since
        apply(&reg, &rec, None).unwrap();
        assert_eq!(reg.get(exe).as_deref(), Some("GpuPreference=1;"));
        // the same choice made in Windows Settings first: left alone on Windows decides
        let other = r"C:\R\version-2\RobloxPlayerBeta.exe";
        reg.set(other, &a).unwrap();
        apply(&reg, &rec, Some((other, &a))).unwrap();
        apply(&reg, &rec, None).unwrap();
        assert_eq!(reg.get(other), Some(a));
    }

    #[test]
    fn player_exe_follows_the_handler() {
        let d = tempfile::tempdir().unwrap();
        let mk = |p: &Path| {
            std::fs::create_dir_all(p).unwrap();
            std::fs::write(p.join(PLAYER_EXE), b"").unwrap();
            p.join(PLAYER_EXE)
        };
        let vanilla = mk(&d.path().join(r"Roblox\Versions\version-a"));
        let blox = d.path().join(r"Bloxstrap\Bloxstrap.exe");
        let blox_player = mk(&d.path().join(r"Bloxstrap\Versions\version-b"));
        let local = d.path().join(r"Roblox\Versions");
        assert_eq!(player_exe(Some(&vanilla), None), Some(vanilla.clone()));
        assert_eq!(player_exe(Some(&blox), Some(&local)), Some(blox_player));
        assert_eq!(player_exe(None, Some(&local)), Some(vanilla));
        assert_eq!(player_exe(None, None), None);
    }
}
