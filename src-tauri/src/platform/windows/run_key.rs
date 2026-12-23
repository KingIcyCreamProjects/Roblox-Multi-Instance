//! Programs that start at sign-in (HKCU `Run`).

use super::*;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyValueW, RegEnumValueW, RegOpenKeyExW, HKEY_CURRENT_USER, KEY_READ,
    REG_EXPAND_SZ, REG_SZ,
};

/// Names of the values in HKCU `key` whose command `wanted` picks.
pub fn run_entries(key: &str, wanted: &dyn Fn(&str) -> bool) -> Vec<String> {
    let path = wide(key);
    let mut out = vec![];
    // SAFETY: NUL-terminated key; each buffer goes with its own size, in the unit the call
    // wants; the key is closed once.
    unsafe {
        let mut k = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return out;
        }
        for i in 0.. {
            let (mut name, mut data) = ([0u16; 256], [0u16; 2048]);
            let mut n = name.len() as u32;
            let mut bytes = std::mem::size_of_val(&data) as u32;
            let mut kind = 0;
            let r = RegEnumValueW(
                k,
                i,
                name.as_mut_ptr(),
                &mut n,
                std::ptr::null(),
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut bytes,
            );
            match r {
                0 => {}
                234 => continue, // ERROR_MORE_DATA: longer than any command of Roblox's
                _ => break,
            }
            let len = data.iter().position(|&c| c == 0).unwrap_or(data.len());
            let text = matches!(kind, REG_SZ | REG_EXPAND_SZ);
            if text && wanted(&String::from_utf16_lossy(&data[..len])) {
                out.push(String::from_utf16_lossy(&name[..n as usize]));
            }
        }
        RegCloseKey(k);
    }
    out
}

pub fn remove_run_entry(key: &str, name: &str) -> io::Result<()> {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: NUL-terminated wide strings.
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } {
        0 | 2 => Ok(()), // 2: already gone
        e => Err(io::Error::from_raw_os_error(e as i32)),
    }
}

#[cfg(test)]
pub fn set_run_entry(key: &str, name: &str, command: &str) {
    use windows_sys::Win32::System::Registry::RegSetKeyValueW;
    let (key, name, data) = (wide(key), wide(name), wide(command));
    // SAFETY: NUL-terminated wide strings; the size counts `data` with its NUL.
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
    assert_eq!(r, 0);
}

#[cfg(test)]
pub fn remove_test_key(key: &str) {
    use windows_sys::Win32::System::Registry::RegDeleteKeyW;
    assert!(key.contains("RMI test"));
    let key = wide(key);
    // SAFETY: NUL-terminated wide string.
    unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, key.as_ptr()) };
}
