use super::{Capabilities, Gpu, Guard, Platform, RobloxInstall};
use std::{
    collections::{HashMap, HashSet},
    io,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, LazyLock, Mutex, PoisonError,
    },
};
use windows_sys::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessCommandLineInformation, ProcessVmCounters,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND,
        ERROR_INVALID_PARAMETER, FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT,
        RECT, UNICODE_STRING, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
    },
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
        Gdi::{
            BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
            MonitorFromRect, SelectObject, SetBkMode, SetTextColor, DT_CENTER, DT_SINGLELINE,
            DT_VCENTER, FW_BOLD, MONITOR_DEFAULTTONULL, PAINTSTRUCT, TRANSPARENT,
        },
    },
    System::{
        Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
        Memory::{MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, FILE_MAP_WRITE},
        Registry::{RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_REG_SZ},
        SystemInformation::GetTickCount64,
        Threading::{
            CreateEventW, CreateMutexW, GetProcessTimes, OpenEventW, OpenMutexW, OpenProcess,
            QueryFullProcessImageNameW, ReleaseMutex, ResetEvent, SetEvent, TerminateProcess,
            WaitForSingleObject, CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, DETACHED_PROCESS,
            EVENT_MODIFY_STATE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, SYNCHRONIZATION_SYNCHRONIZE,
        },
    },
    UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows,
            GetClassNameW, GetClientRect, GetForegroundWindow, GetMessageW, GetWindow,
            GetWindowPlacement, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
            IsHungAppWindow, IsIconic, IsWindow, IsWindowVisible, IsZoomed, PostMessageW,
            RegisterClassW, SendMessageTimeoutW, SetLayeredWindowAttributes, SetTimer,
            SetWindowPlacement, SetWindowPos, ShowWindow, ShowWindowAsync, SystemParametersInfoW,
            GW_OWNER, HWND_TOP, LWA_ALPHA, MSG, SMTO_ABORTIFHUNG, SPI_GETWORKAREA, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_MINIMIZE, SW_SHOWMINNOACTIVE,
            SW_SHOWNOACTIVATE, WINDOWPLACEMENT, WM_CLOSE, WM_PAINT, WM_SETTEXT, WM_TIMER,
            WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
};

mod client;
mod gpu;
mod run_key;
pub use nudge::touched;
pub use run_key::*;

/// Anti-AFK focus swap (see `Platform::nudge`).
mod nudge {
    use std::{thread::sleep, time::Duration};
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        ClientToScreen, GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN,
        MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEINPUT, MOUSE_EVENT_FLAGS, VK_LBUTTON,
        VK_RBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowRect,
        GetWindowThreadProcessId, IsIconic, IsWindow, SetCursorPos, SetForegroundWindow,
        ShowWindow, ShowWindowAsync, WindowFromPoint, GA_ROOT, SW_MINIMIZE, SW_SHOWMINNOACTIVE,
        SW_SHOWNOACTIVATE,
    };

    /// Chat button in Roblox's top bar, client px at 96 DPI (scales with the window's DPI).
    const CHAT: (i32, i32) = (138, 33);

    use std::ptr::null_mut;
    use std::sync::atomic::{
        AtomicBool, AtomicU64,
        Ordering::{AcqRel, Acquire, Relaxed, Release},
    };
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::SystemInformation::GetTickCount64;
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK,
        KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL,
        WH_MOUSE_LL, WM_MOUSEMOVE, WM_TIMER,
    };

    static LAST: AtomicU64 = AtomicU64::new(0);
    /// Last real key or mouse button/wheel (not moves: our own SetCursorPos may show up as
    /// one). `run` stops when the user comes back mid-run.
    static PRESS: AtomicU64 = AtomicU64::new(0);
    /// The hook thread is up (it exits once anti-AFK stops asking).
    static RUNNING: AtomicBool = AtomicBool::new(false);
    /// Last `idle_ms` call (anti-AFK asks every 2 s while it is on).
    static ASKED: AtomicU64 = AtomicU64::new(0);

    /// Anti-AFK stopped asking (turned off): the system-wide hooks should go.
    pub(super) fn hooks_unwanted(now: u64, asked: u64) -> bool {
        now.saturating_sub(asked) > 30_000
    }

    unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code >= 0 && (*(l as *const KBDLLHOOKSTRUCT)).flags & LLKHF_INJECTED == 0 {
            let t = GetTickCount64();
            LAST.store(t, Relaxed);
            PRESS.store(t, Relaxed);
        }
        CallNextHookEx(std::ptr::null_mut(), code, w, l)
    }

    unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code >= 0 && (*(l as *const MSLLHOOKSTRUCT)).flags & LLMHF_INJECTED == 0 {
            let t = GetTickCount64();
            LAST.store(t, Relaxed);
            if w as u32 != WM_MOUSEMOVE {
                PRESS.store(t, Relaxed);
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, w, l)
    }

    /// Input the hooks do not count, but that is a person all the same: somebody works on this
    /// computer from another one.
    pub fn touched() {
        // SAFETY: plain call.
        let t = unsafe { GetTickCount64() };
        LAST.store(t, Relaxed);
        PRESS.store(t, Relaxed);
    }

    /// Waits `ms`; false at once when the user is back (a real key or click since `t0`): until
    /// they have their window again, everything they type goes to Roblox.
    pub(super) fn nap(ms: u64, t0: u64) -> bool {
        for _ in 0..ms.div_ceil(10) {
            if PRESS.load(Relaxed) > t0 {
                return false;
            }
            sleep(Duration::from_millis(10));
        }
        PRESS.load(Relaxed) <= t0
    }

    /// Both hooks are installed (optimistic until the hook thread says otherwise).
    static HOOKED: AtomicBool = AtomicBool::new(true);

    /// Since the user last touched a real keyboard or mouse. Low-level hooks, because
    /// GetLastInputInfo is also reset by injected input (other tools, our own clicks) and by
    /// some devices, so it can read 0 forever. Only timestamps are kept, never keys.
    /// `None` (anti-AFK paused) when a hook could not be installed.
    pub(super) fn cursor_near(cur: (i32, i32), target: (i32, i32), max_px: i32) -> bool {
        (cur.0 - target.0).abs() <= max_px && (cur.1 - target.1).abs() <= max_px
    }

    pub fn idle_ms() -> Option<u64> {
        // SAFETY: plain call.
        let now = unsafe { GetTickCount64() };
        ASKED.store(now, Release);
        if !RUNNING.swap(true, AcqRel) {
            LAST.store(now, Release);
            HOOKED.store(true, Release);
            // SAFETY: hooks live on a thread that only pumps messages; handles unhooked once.
            std::thread::spawn(|| unsafe {
                // Every system-wide key/mouse event waits on this thread: never let a busy
                // PC starve it.
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
                let arm = || {
                    let k = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), null_mut(), 0);
                    let m = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), null_mut(), 0);
                    HOOKED.store(!k.is_null() && !m.is_null(), Release);
                    [k, m]
                };
                let unhook = |hooks: &mut [HHOOK; 2]| {
                    for h in hooks.iter_mut() {
                        if !h.is_null() {
                            UnhookWindowsHookEx(*h);
                            *h = null_mut();
                        }
                    }
                };
                let mut hooks = arm();
                // Windows silently drops an LL hook whose callback ran too long (pegged
                // CPU): re-install both every minute, or remove them once anti-AFK is off.
                SetTimer(null_mut(), 0, 60_000, None);
                let mut m: MSG = std::mem::zeroed();
                while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                    if m.message == WM_TIMER {
                        unhook(&mut hooks);
                        if hooks_unwanted(GetTickCount64(), ASKED.load(Acquire)) {
                            break;
                        }
                        hooks = arm();
                    }
                }
                // Always clear HOOKED/RUNNING even if GetMessageW exits unexpectedly.
                unhook(&mut hooks);
                HOOKED.store(false, Release);
                RUNNING.store(false, Release);
            });
        }
        // SAFETY: plain calls.
        let (now, held) = unsafe {
            let down = |k: u16| GetAsyncKeyState(i32::from(k)) < 0;
            (GetTickCount64(), down(VK_LBUTTON) || down(VK_RBUTTON))
        };
        HOOKED
            .load(Acquire)
            .then(|| idle(now, LAST.load(Acquire), held))
    }

    /// A held mouse button sends nothing while it is held, yet the user is there: Roblox's
    /// press and hold check broke off when anti-AFK took the focus.
    pub(super) fn idle(now: u64, last: u64, held: bool) -> u64 {
        if held {
            0
        } else {
            now.saturating_sub(last)
        }
    }

    unsafe fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32) {
        let i = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        SendInput(1, &i, std::mem::size_of::<INPUT>() as i32);
    }

    /// Click `w`'s chat button twice (open, close: chat ends as it was). Roblox only sees a
    /// click after the cursor moves onto the button, so it slides in over 3 px first. Stops
    /// before a click once the user is back (a real key or click since `t0`), so their input
    /// goes back to their own window at once (Roblox's chat may be left open).
    unsafe fn click_chat(w: HWND, t0: u64) -> bool {
        let dpi = GetDpiForWindow(w).max(96) as i32;
        let mut p = POINT {
            x: CHAT.0 * dpi / 96,
            y: CHAT.1 * dpi / 96,
        };
        if ClientToScreen(w, &mut p) == 0 || GetAncestor(WindowFromPoint(p), GA_ROOT) != w {
            return false; // something covers the button: never click another window
        }
        SetCursorPos(p.x - 3, p.y);
        for _ in 0..3 {
            if !nap(30, t0) || GetForegroundWindow() != w {
                return false;
            }
            mouse(MOUSEEVENTF_MOVE, 1);
        }
        let mut cur: POINT = std::mem::zeroed();
        if GetCursorPos(&mut cur) == 0
            || !cursor_near((cur.x, cur.y), (p.x, p.y), 16)
            || GetForegroundWindow() != w
            || GetAncestor(WindowFromPoint(p), GA_ROOT) != w
        {
            return false;
        }
        // Snap back onto the exact button pixel (Enhance Pointer Precision can overshoot dx=1).
        SetCursorPos(p.x, p.y);
        for ms in [120, 300] {
            if !nap(ms, t0)
                || GetForegroundWindow() != w
                || GetCursorPos(&mut cur) == 0
                || !cursor_near((cur.x, cur.y), (p.x, p.y), 4)
                || GetAncestor(WindowFromPoint(cur), GA_ROOT) != w
            {
                return false;
            }
            mouse(MOUSEEVENTF_LEFTDOWN, 0);
            sleep(Duration::from_millis(50));
            mouse(MOUSEEVENTF_LEFTUP, 0);
        }
        sleep(Duration::from_millis(30));
        true
    }

    /// Foreground `w`, borrowing the current foreground thread's input state so Windows
    /// lets a background process do it.
    unsafe fn focus(w: HWND) -> bool {
        let fg = GetForegroundWindow();
        if fg != w {
            let me = GetCurrentThreadId();
            let other = GetWindowThreadProcessId(fg, std::ptr::null_mut());
            let attached = other != 0 && other != me && AttachThreadInput(me, other, 1) != 0;
            SetForegroundWindow(w);
            if attached {
                AttachThreadInput(me, other, 0);
            }
            sleep(Duration::from_millis(60)); // a frame for Roblox to see the focus
        }
        GetForegroundWindow() == w
    }

    /// A non-Roblox app covering its whole monitor (game, video): don't pull it out.
    pub(super) unsafe fn fullscreen_app(w: HWND) -> bool {
        let mut class = [0u16; 32];
        let n = GetClassNameW(w, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
        if w.is_null() || matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return false; // desktop / taskbar
        }
        let mut r: RECT = std::mem::zeroed();
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetWindowRect(w, &mut r) != 0
            && GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) != 0
            && r.left <= mi.rcMonitor.left
            && r.top <= mi.rcMonitor.top
            && r.right >= mi.rcMonitor.right
            && r.bottom >= mi.rcMonitor.bottom
    }

    /// See `Platform::fullscreen_front`.
    pub fn fullscreen_front() -> bool {
        // SAFETY: plain query.
        let w = unsafe { GetForegroundWindow() };
        // `fullscreen` also rules out a maximized captioned window, which covers its monitor
        // when the taskbar auto-hides or sits on another screen.
        !super::is_game_window(w) && super::fullscreen(w as isize)
    }

    /// `wins`: `(pid, window)`. `t0`: when the round began. See `Platform::nudge`.
    pub unsafe fn run(wins: &[(u32, HWND)], t0: u64) -> (Vec<u32>, bool) {
        let prev = GetForegroundWindow();
        if wins.is_empty() {
            return (vec![], false);
        }
        if fullscreen_front() {
            return (vec![], true);
        }
        let mut cur: POINT = std::mem::zeroed();
        let had_cur = GetCursorPos(&mut cur) != 0;
        let mut done = vec![];
        for &(pid, w) in wins {
            // The user is back (key, click): stop; cursor and focus still go back below.
            if PRESS.load(Relaxed) > t0 {
                break;
            }
            let min = IsIconic(w) != 0;
            if min {
                ShowWindow(w, SW_SHOWNOACTIVATE);
            }
            if focus(w) && click_chat(w, t0) {
                done.push(pid);
            }
            if min {
                let flag = if GetForegroundWindow() == w {
                    SW_MINIMIZE
                } else {
                    SW_SHOWMINNOACTIVE
                };
                ShowWindowAsync(w, flag);
            }
        }
        if had_cur {
            SetCursorPos(cur.x, cur.y);
        }
        if IsWindow(prev) != 0 {
            focus(prev);
        }
        let left = PRESS.load(Relaxed) > t0 && done.len() < wins.len();
        (done, left)
    }
}

/// Window `h` is a borderless non-shell app covering its whole monitor (a game, a video).
/// A title bar rules it out: with an auto-hide taskbar a maximized window covers it too.
pub fn fullscreen(h: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongW, GWL_STYLE, WS_CAPTION};
    // SAFETY: plain queries; a null or stale handle fails them.
    unsafe {
        GetWindowLongW(h as _, GWL_STYLE) as u32 & WS_CAPTION != WS_CAPTION
            && nudge::fullscreen_app(h as _)
    }
}

pub const ROBLOX_MUTEX: &str = "ROBLOX_singletonMutex";
pub(crate) const PLAYER_EXE: &str = "RobloxPlayerBeta.exe";
/// A client opens its web pages, such as the bot check, as a program of its own.
pub(crate) const WEB_PAGE_EXE: &str = "msedgewebview2.exe";
/// The copy of RMI that runs as the mutex holder (see `ensure_holder`).
const HOLDER_EXE: &str = "rmi-mutex-holder.exe";
/// Window class of the Roblox game window (the title can be an account name).
const GAME_CLASS_UTF16: &[u16] = &[
    b'W' as u16,
    b'I' as u16,
    b'N' as u16,
    b'D' as u16,
    b'O' as u16,
    b'W' as u16,
    b'S' as u16,
    b'C' as u16,
    b'L' as u16,
    b'I' as u16,
    b'E' as u16,
    b'N' as u16,
    b'T' as u16,
];

/// Current title of `hw` without sending a cross-process message (GetWindowTextW reads the
/// window struct directly for other processes).
fn window_text(hw: HWND) -> Option<String> {
    let mut buf = [0u16; 256];
    // SAFETY: hw is a top-level window handle; buf is valid writable memory.
    let n = unsafe { GetWindowTextW(hw, buf.as_mut_ptr(), buf.len() as i32) };
    (n > 0 && (n as usize) < buf.len() - 1).then(|| String::from_utf16_lossy(&buf[..n as usize]))
}

/// Retitle another process's window; gives up after 1 s if it hangs (WM_SETTEXT is a send).
/// False when the send timed out or failed (title not applied).
pub fn set_title(hw: HWND, title: &str) -> bool {
    let t = wide(title);
    // SAFETY: hw is a top-level window (a stale one just fails); NUL-terminated title that
    // outlives the call.
    unsafe {
        SendMessageTimeoutW(
            hw,
            WM_SETTEXT,
            0,
            t.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            1000,
            std::ptr::null_mut(),
        ) != 0
    }
}

/// Screen rect `(x, y, w, h)` overlaps at least one connected monitor.
pub fn on_a_monitor((x, y, w, h): (i32, i32, i32, i32)) -> bool {
    let r = RECT {
        left: x,
        top: y,
        right: x.saturating_add(w),
        bottom: y.saturating_add(h),
    };
    // SAFETY: plain query on a stack RECT.
    !unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONULL) }.is_null()
}

/// Visible bounds (no invisible resize border) and that border: left, top, right, bottom.
fn frame(hw: HWND) -> Option<([i32; 4], [i32; 4])> {
    let r = rect(hw)?;
    // SAFETY: zeroed RECT is a valid out param sized as passed.
    let f = unsafe {
        let mut f: RECT = std::mem::zeroed();
        (DwmGetWindowAttribute(
            hw,
            DWMWA_EXTENDED_FRAME_BOUNDS as _,
            (&raw mut f).cast(),
            std::mem::size_of::<RECT>() as u32,
        ) >= 0)
            .then_some([f.left, f.top, f.right, f.bottom])?
    };
    Some((f, [f[0] - r[0], f[1] - r[1], r[2] - f[2], r[3] - f[3]]))
}

/// Visible bounds of a window on the screen: left, top, right, bottom.
pub fn visible_frame(hw: HWND) -> Option<[i32; 4]> {
    frame(hw).map(|f| f.0)
}

/// Tiles the Roblox game windows on `work` (None: the primary monitor's work area) per
/// `layout`, in `order` ((tracker id, title), wanted order; clients we didn't launch go
/// last; accounts ranked `keep` or later are left alone) and titles each window. `main`:
/// index into `order` of the focus account. Returns windows handled.
pub fn arrange_grid(
    order: &[(String, String)],
    keep: usize,
    work: Option<crate::accounts::Rect>,
    layout: &crate::grid::Layout,
    main: Option<usize>,
) -> Result<usize, String> {
    let work = match work {
        Some(w) => w,
        None => unsafe {
            let mut r: RECT = std::mem::zeroed();
            // SAFETY: SPI_GETWORKAREA writes one RECT.
            if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut r).cast(), 0) == 0 {
                return Err(format!(
                    "Could not get the primary monitor work area: {}",
                    io::Error::last_os_error()
                ));
            }
            crate::accounts::Rect {
                x: r.left,
                y: r.top,
                w: r.right - r.left,
                h: r.bottom - r.top,
            }
        },
    };
    let wins = ordered_windows(order, keep);
    let main = main
        .and_then(|m| wins.iter().position(|w| w.0 == m))
        .unwrap_or(0);
    let plan = crate::grid::plan(wins.len(), work, layout, main);
    let mut failed = 0;
    for (&(rank, _, hw), t) in wins.iter().zip(&plan) {
        if let Some((_, name)) = order.get(rank) {
            if window_text(hw).as_deref() != Some(name.as_str()) {
                set_title(hw, name);
            }
        }
        if t.minimize {
            // SAFETY: ShowWindowAsync tolerates stale handles and never blocks on hung windows.
            unsafe { ShowWindowAsync(hw, SW_MINIMIZE) };
            continue;
        }
        let c = t.cell;
        // SAFETY: hw is a live top-level window from EnumWindows (a stale one just fails).
        let placed = unsafe {
            if IsIconic(hw) != 0 || IsZoomed(hw) != 0 {
                ShowWindow(hw, SW_SHOWNOACTIVATE); // SW_RESTORE would activate it
            }
            // Ask for the target's size; Roblox may grow it to its minimum, so place it by
            // the size it actually took.
            let (w, h) = t.size();
            let ask = |b: [i32; 4]| {
                SetWindowPos(
                    hw,
                    std::ptr::null_mut(),
                    c.x - b[0],
                    c.y - b[1],
                    w + b[0] + b[2],
                    h + b[1] + b[3],
                    SWP_NOZORDER | SWP_NOACTIVATE,
                ) != 0
            };
            ask(frame(hw).map_or([0; 4], |f| f.1))
                // A move onto a monitor with another DPI rescales the window (and its
                // border): size a big one again, now that it is on the target monitor.
                && (t.small
                    || frame(hw).is_none_or(|(f, b)| (f[2] - f[0], f[3] - f[1]) == (w, h) || ask(b)))
                && frame(hw).is_some_and(|(f, b)| {
                    let (x, y) = t.pos(work, (f[2] - f[0], f[3] - f[1]));
                    SetWindowPos(
                        hw,
                        std::ptr::null_mut(),
                        x - b[0],
                        y - b[1],
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    ) != 0
                })
        };
        failed += usize::from(!placed);
    }
    // Stack front to back by the plan's z (grids: middle column over its neighbors, lower
    // rows over upper ones). Each goes right under the previous (relative moves aren't
    // blocked by focus rules).
    let mut z: Vec<usize> = (0..wins.len()).filter(|&i| !plan[i].minimize).collect();
    z.sort_by_key(|&i| std::cmp::Reverse(plan[i].z));
    let mut above = HWND_TOP;
    for i in z {
        let hw = wins[i].2;
        // SAFETY: live top-level windows; only the z-order changes.
        unsafe {
            SetWindowPos(
                hw,
                above,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        above = hw;
    }
    if failed > 0 {
        return Err(format!(
            "Could not arrange {failed} of {} Roblox windows.",
            wins.len()
        ));
    }
    Ok(wins.len())
}

/// Roblox game windows in slot order (see `grid::slots`), ranked by `order`. Skipped: hung
/// windows (moving them would block) and accounts ranked `keep` or later (not picked).
pub fn ordered_windows(order: &[(String, String)], keep: usize) -> Vec<(usize, u32, HWND)> {
    let mut rank_by_tracker: HashMap<&str, usize> = HashMap::with_capacity(order.len());
    for (i, (t, _)) in order.iter().enumerate() {
        rank_by_tracker.entry(t.as_str()).or_insert(i);
    }
    crate::grid::slots(
        game_windows(&process_ids(PLAYER_EXE).unwrap_or_default())
            .into_iter()
            // SAFETY: hw from EnumWindows; a stale one reads as not hung.
            .filter(|&(_, hw)| unsafe { IsHungAppWindow(hw) } == 0)
            .map(|(pid, hw)| {
                let rank = cmdline(pid)
                    .and_then(|c| crate::watcher::tracker_from_cmdline(&c))
                    .and_then(|tr| rank_by_tracker.get(tr.as_str()).copied())
                    .unwrap_or(usize::MAX);
                (rank, pid, hw)
            })
            .filter(|w| w.0 < keep || w.0 == usize::MAX)
            .collect(),
    )
}

/// Shows a big slot number (1..N, same order as `arrange_grid`) centered on each visible
/// Roblox window for ~3 s: layered, topmost, click-through, never activated, so focus and
/// the cursor stay put. Returns windows marked.
pub fn identify(order: &[(String, String)], keep: usize) -> usize {
    let badges: Vec<(usize, [i32; 4])> = ordered_windows(order, keep)
        .iter()
        .enumerate()
        // SAFETY: hw from EnumWindows; a stale one just reads as not iconic / no frame.
        .filter(|(_, w)| unsafe { IsIconic(w.2) } == 0)
        .filter_map(|(i, w)| Some((i + 1, frame(w.2)?.0)))
        .collect();
    let n = badges.len();
    if n > 0 {
        std::thread::spawn(move || show_badges(&badges));
    }
    n
}

fn show_badges(badges: &[(usize, [i32; 4])]) {
    let class = wide("RmiIdentifyBadge");
    // SAFETY: plain Win32 window lifecycle on this thread; every pointer passed outlives
    // its call; the windows are destroyed before the thread ends.
    unsafe {
        let brush = CreateSolidBrush(0x0030_2018);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(badge_proc),
            lpszClassName: class.as_ptr(),
            hbrBackground: brush,
            ..std::mem::zeroed()
        };
        // Already registered by an earlier call: keep that one.
        if RegisterClassW(&wc) == 0 {
            DeleteObject(brush);
        }
        let wins: Vec<HWND> = badges
            .iter()
            .map(|&(num, f)| {
                let side = ((f[2] - f[0]).min(f[3] - f[1]) / 3).max(80);
                let hw = CreateWindowExW(
                    WS_EX_LAYERED
                        | WS_EX_TRANSPARENT
                        | WS_EX_TOPMOST
                        | WS_EX_NOACTIVATE
                        | WS_EX_TOOLWINDOW,
                    class.as_ptr(),
                    wide(&num.to_string()).as_ptr(),
                    WS_POPUP,
                    (f[0] + f[2] - side) / 2,
                    (f[1] + f[3] - side) / 2,
                    side,
                    side,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                );
                SetLayeredWindowAttributes(hw, 0, 225, LWA_ALPHA);
                ShowWindow(hw, SW_SHOWNOACTIVATE);
                hw
            })
            .collect();
        // Thread timer (no window): its WM_TIMER ends the loop.
        SetTimer(std::ptr::null_mut(), 0, 3000, None);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0
            && !(m.message == WM_TIMER && m.hwnd.is_null())
        {
            DispatchMessageW(&m);
        }
        for hw in wins {
            DestroyWindow(hw);
        }
    }
}

unsafe extern "system" fn badge_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != WM_PAINT {
        // SAFETY: default handling for our own window.
        return unsafe { DefWindowProcW(hw, msg, wp, lp) };
    }
    // SAFETY: standard BeginPaint/EndPaint pair; buffers sized as passed; the font is
    // deselected before it's deleted.
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hw, &mut ps);
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(hw, &mut r);
        let mut t = [0u16; 8];
        let n = GetWindowTextW(hw, t.as_mut_ptr(), t.len() as i32);
        let face = wide("Segoe UI");
        let font = CreateFontW(
            r.bottom * 3 / 4,
            0,
            0,
            0,
            FW_BOLD as _,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            face.as_ptr(),
        );
        let old = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as _);
        SetTextColor(dc, 0x00FF_FFFF);
        DrawTextW(
            dc,
            t.as_mut_ptr(),
            n,
            &mut r,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(dc, old);
        DeleteObject(font);
        EndPaint(hw, &ps);
    }
    0
}

/// True when `hw` is a Roblox game window (not a popup or launcher dialog).
/// Compares UTF-16 directly with zero heap allocation.
pub fn is_game_window(hw: HWND) -> bool {
    let mut b = [0u16; 32];
    // SAFETY: buffer length passed matches the buffer.
    let n = unsafe { GetClassNameW(hw, b.as_mut_ptr(), b.len() as i32) };
    n > 0 && &b[..n as usize] == GAME_CLASS_UTF16
}

/// Game windows (not the launcher splash) of `pids`: (pid, hwnd).
pub fn game_windows(pids: &[u32]) -> Vec<(u32, HWND)> {
    let mut w = windows_of(pids);
    w.retain(|&(_, hw)| is_game_window(hw));
    w
}

pub struct Windows;

impl Platform for Windows {
    fn capabilities(&self) -> Capabilities {
        let launch = self.roblox_install().is_some();
        Capabilities {
            os: "windows",
            watcher: true,
            launch,
            launch_reason: (!launch).then(|| "Install Roblox to launch.".into()),
            multi_instance: true,
            cookie_lock: true,
            window_rect: true,
            client_helpers: true,
            fullscreen_wait: true,
            audio: true,
        }
    }

    fn roblox_install(&self) -> Option<RobloxInstall> {
        // Versions fallback only when the handler is missing/unparsable/points nowhere, so a
        // bootstrapper never comes with a stale vanilla version_dir.
        let (version_dir, bootstrapper) = match reg_handler_command()
            .as_deref()
            .and_then(parse_handler_command)
            .filter(|exe| exe.is_file())
        {
            Some(exe) => classify(&exe),
            None => (
                dirs::data_local_dir()
                    .and_then(|d| newest_version_dir(&d.join("Roblox").join("Versions"))),
                None,
            ),
        };
        (version_dir.is_some() || bootstrapper.is_some()).then_some(RobloxInstall {
            version_dir,
            bootstrapper,
        })
    }

    /// Blocking (ShellExecute can stall on a slow handler) and initialises COM (STA) on the
    /// calling thread: call from `spawn_blocking`, never the UI thread.
    fn open_uri(&self, uri: &str) -> io::Result<()> {
        // The URI carries the auth ticket: wipe our UTF-16 copy afterwards.
        let (op, file) = (wide("open"), zeroize::Zeroizing::new(wide(uri)));
        // SAFETY: COM init paired with CoUninitialize on success; valid NUL-terminated wide
        // strings that outlive the call.
        let r = unsafe {
            let com = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as _);
            let r = ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWMINNOACTIVE,
            );
            // S_OK / S_FALSE both need a matching uninit; RPC_E_CHANGED_MODE (< 0) does not.
            if com >= 0 {
                CoUninitialize();
            }
            r
        };
        // > 32 = success; 2 (ERROR_FILE_NOT_FOUND) / 31 (SE_ERR_NOASSOC) = no handler.
        match r as isize {
            n if n > 32 => Ok(()),
            2 | 31 => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Roblox is not installed (no roblox-player handler)",
            )),
            n => Err(io::Error::other(format!("ShellExecuteW failed ({n})"))),
        }
    }

    fn open_client(&self, uri: &str, web: &Path) -> io::Result<()> {
        client::open(uri, web).or_else(|e| {
            // Nothing started: the usual way still works, with Roblox's shared web folder.
            log::warn!("client not started with its own web folder: {e}");
            self.open_uri(uri)
        })
    }

    fn show_client(&self, pid: u32, tracker_id: &str) -> bool {
        client::show(pid, Some(tracker_id))
    }

    fn roblox_running(&self) -> Option<bool> {
        process_ids(PLAYER_EXE).map(|p| !p.is_empty())
    }

    fn close_tracked(&self, tracker_id: &str) -> io::Result<usize> {
        let mut n = 0;
        // Unknown is not "nothing to close": a caller must not report the client closed.
        let pids = process_ids(PLAYER_EXE).ok_or_else(|| io::Error::other(super::UNREADABLE))?;
        for pid in pids {
            match close_verified(pid, None, Some(tracker_id), true) {
                Ok(true) => n += 1,
                Ok(false) => log::warn!("Roblox pid {pid} survived the close"),
                // "Not ours" (another tracker id, pid reused, not the player).
                Err(e) => log::debug!("close pid {pid}: {e}"),
            }
        }
        Ok(n)
    }

    fn close_pid(&self, pid: u32, tracker_id: &str) -> io::Result<bool> {
        close_verified(pid, None, Some(tracker_id), true).map_err(io::Error::other)
    }

    fn tracked_pids(&self, tracker_id: &str) -> Option<Vec<u32>> {
        let all = tracked_clients(&[tracker_id.to_owned()])?;
        Some(all.into_iter().map(|(p, _)| p).collect())
    }

    fn tracked_clients(&self, trackers: &[String]) -> Option<Vec<(u32, String)>> {
        tracked_clients(trackers)
    }

    fn minimize(&self, clients: &[(u32, String)]) -> usize {
        let mut n = 0;
        for (pid, t) in clients {
            // SAFETY: the handle is checked and closed once; holding it open while we
            // minimize keeps the pid from being reused by another process.
            unsafe {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, *pid);
                if h.is_null() {
                    continue;
                }
                if cmdline_of(h).is_some_and(|c| has_tracker(&c, t)) && image_is_player(h) {
                    for (_, w) in windows_of(&[*pid]) {
                        // w is a live top-level window from EnumWindows; ShowWindowAsync
                        // tolerates a window that closed meanwhile and never blocks on a
                        // hung one.
                        ShowWindowAsync(w, SW_MINIMIZE);
                        n += 1;
                    }
                }
                CloseHandle(h);
            }
        }
        n
    }

    fn fullscreen_front(&self) -> bool {
        nudge::fullscreen_front()
    }

    fn idle_ms(&self) -> Option<u64> {
        nudge::idle_ms()
    }

    fn nudge(&self, skip: &[u32]) -> (Vec<u32>, bool) {
        // From here on a key means the user is back, also while the wall makes room.
        // SAFETY: plain call.
        let t0 = unsafe { GetTickCount64() };
        // Hung windows skipped (as Grid Arrange does): a sync ShowWindow on one would block
        // the anti-AFK thread for every client.
        let wins: Vec<(u32, HWND)> = game_windows(&process_ids(PLAYER_EXE).unwrap_or_default())
            .into_iter()
            // SAFETY: plain query on a window handle from EnumWindows.
            .filter(|&(pid, w)| !skip.contains(&pid) && unsafe { IsHungAppWindow(w) } == 0)
            .collect();
        // Quiet AFK gives them their power for this, not their sound; the wall their own place
        crate::quiet::nudging(true);
        crate::wall::aside(true);
        // SAFETY: handles from EnumWindows / GetForegroundWindow; every call tolerates a
        // window that closed meanwhile.
        let r = unsafe { nudge::run(&wins, t0) };
        crate::wall::aside(false);
        crate::quiet::nudging(false);
        r
    }

    fn setup_window(
        &self,
        tracker_id: &str,
        name: &str,
        rect: Option<(i32, i32, i32, i32)>,
        skip: &[u32],
        minimize: bool,
    ) -> io::Result<()> {
        // A newer poll for the same tracker (quick relaunch) supersedes this one.
        static POLLS: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(Default::default);
        let poll = |bump: bool| {
            let mut g = POLLS.lock().unwrap_or_else(PoisonError::into_inner);
            let n = g.entry(tracker_id.to_owned()).or_default();
            *n += u64::from(bump);
            *n
        };
        let me = poll(true);
        let t0 = std::time::Instant::now();
        while t0.elapsed() < setup_deadline(minimize) {
            if poll(false) != me {
                return Err(io::Error::other("superseded by a newer launch"));
            }
            // Windows first, then command lines of their pids only: no process snapshot.
            let found = all_game_windows().into_iter().find(|&(p, _)| {
                !skip.contains(&p) && cmdline(p).is_some_and(|c| has_tracker(&c, tracker_id))
            });
            if let Some((pid, hw)) = found {
                // A busy window (still loading) can time the send out: try again.
                if !set_title(hw, name) {
                    std::thread::sleep(poll_interval(t0.elapsed()));
                    continue;
                }
                // A saved rect on a monitor that is gone would open the window off-screen.
                let rect = rect.filter(|&r| on_a_monitor(r));
                // SAFETY: hw is a live top-level window from EnumWindows.
                let ok = unsafe {
                    rect.is_none_or(|(x, y, w, h)| {
                        if IsIconic(hw) != 0 && minimize {
                            // Update the restore rect without un-minimizing and flashing on screen.
                            let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
                            wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
                            if GetWindowPlacement(hw, &mut wp) != 0 {
                                wp.rcNormalPosition = RECT {
                                    left: x,
                                    top: y,
                                    right: x.saturating_add(w),
                                    bottom: y.saturating_add(h),
                                };
                                SetWindowPlacement(hw, &wp) != 0
                            } else {
                                false
                            }
                        } else {
                            // SetWindowPos on a minimized window moves its icon, not the rect it
                            // restores to: restore first when the launch wants a visible window.
                            if IsIconic(hw) != 0 {
                                ShowWindow(hw, SW_SHOWNOACTIVATE);
                            }
                            put(hw, (x, y, w, h))
                        }
                    })
                };
                if minimize {
                    // Roblox re-shows its window while loading: keep it minimized for a while,
                    // unless a newer launch took over or the window closed.
                    let shown = std::time::Instant::now();
                    while shown.elapsed() < REMINIMIZE_FOR && poll(false) == me {
                        // SAFETY: plain queries on hw; ShowWindowAsync never blocks on a hung
                        // window and tolerates one that closed meanwhile.
                        unsafe {
                            if IsWindow(hw) == 0 {
                                break;
                            }
                            if IsIconic(hw) == 0 {
                                // Up at its bot check: the person answers it.
                                if shows_web_page(pid) {
                                    break;
                                }
                                // Already foreground: SW_MINIMIZE hands activation to the
                                // next window; SW_SHOWMINNOACTIVE would keep it.
                                let fg = GetForegroundWindow() == hw;
                                ShowWindowAsync(
                                    hw,
                                    if fg { SW_MINIMIZE } else { SW_SHOWMINNOACTIVE },
                                );
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(200));
                    }
                } else {
                    // open_uri hands Roblox SW_SHOWMINNOACTIVE: undo it if Roblox honoured it.
                    // SAFETY: plain query on hw; ShowWindowAsync never blocks on a hung window.
                    unsafe {
                        if IsIconic(hw) != 0 {
                            ShowWindowAsync(hw, SW_SHOWNOACTIVATE);
                        }
                    }
                }
                return if !ok {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                };
            }
            std::thread::sleep(poll_interval(t0.elapsed()));
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    fn close_idle_trays(&self) {
        close_trays(&|_| true);
    }

    fn hold_multi(&self) -> io::Result<Guard> {
        let r = match ensure_holder() {
            Ok(()) => return Ok(Box::new(HolderGuard::new())),
            Err(e) if !in_process_fallback(e.kind()) => Err(e),
            Err(e) => {
                // Fallback: released when RMI exits, which closes waiting Roblox clients.
                log::warn!("mutex holder process failed ({e}); holding the mutex in-process");
                MultiInstance::acquire(ROBLOX_MUTEX).map(|m| Box::new(m) as Guard)
            }
        };
        r.map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => {
                io::Error::new(io::ErrorKind::AlreadyExists, "Roblox is already running")
            }
            _ => e,
        })
    }

    fn hold_cookie_lock(&self) -> io::Result<Guard> {
        let p = dirs::data_local_dir()
            .ok_or_else(|| io::Error::other("no LOCALAPPDATA"))?
            .join(r"Roblox\LocalStorage\RobloxCookies.dat");
        let f = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(p)?;
        Ok(Box::new(f))
    }

    fn gpus(&self) -> Vec<Gpu> {
        gpu::list()
    }

    fn set_gpu(&self, data_dir: &Path, id: &str) {
        gpu::set(data_dir, id);
    }
}

/// How long setup_window waits for the window. Minimized launches may sit behind a slow
/// bootstrapper update, and nothing else would minimize the window later.
fn setup_deadline(minimize: bool) -> std::time::Duration {
    std::time::Duration::from_secs(if minimize { 180 } else { 45 })
}

/// After the window first appears, re-minimize any re-show for this long.
const REMINIMIZE_FOR: std::time::Duration = std::time::Duration::from_secs(15);

/// Window-poll cadence: fast at first (catch the window before it paints), then relaxed.
fn poll_interval(elapsed: std::time::Duration) -> std::time::Duration {
    std::time::Duration::from_millis(if elapsed < std::time::Duration::from_secs(10) {
        100
    } else {
        500
    })
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain([0]).collect()
}

/// Hidden arg: `--hold-roblox-mutex=<RMI exe file name>` runs `run_holder`, not the app.
pub const HOLDER_ARG: &str = "--hold-roblox-mutex";
/// Named event the holder process waits on; while it exists, a holder is up.
const HOLDER_STOP: &str = "RMI_roblox_mutex_holder_stop";

/// The RMI exe name from `--hold-roblox-mutex=<name>`, if this is a holder process.
pub fn holder_arg(mut args: impl Iterator<Item = String>) -> Option<String> {
    args.find_map(|a| {
        a.strip_prefix(HOLDER_ARG)?
            .strip_prefix('=')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    })
}

/// The holder may let go once nothing can be hurt by the release: Roblox clients waiting on
/// the mutex close themselves when it is released, and a running RMI wants it held.
fn holder_done(roblox_clients: usize, rmi_processes: usize) -> bool {
    roblox_clients == 0 && rmi_processes == 0
}

/// Checks in a row that found nothing left (the holder lets go at two). A process list that
/// does not show the holder itself is not believed: a failed snapshot reads as "nothing
/// runs", and letting go then makes Roblox close every client but one.
fn holder_idle(idle: u32, seen_self: bool, roblox_clients: usize, rmi_processes: usize) -> u32 {
    if seen_self && holder_done(roblox_clients, rmi_processes) {
        idle + 1
    } else {
        0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum StopState {
    Live,
    Gone,
    Unknown,
}

/// Checks whether the holder's stop event exists and is still unsignaled (not a dying holder).
unsafe fn holder_stop_state() -> StopState {
    let h = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(HOLDER_STOP).as_ptr());
    if h.is_null() {
        return if GetLastError() == ERROR_FILE_NOT_FOUND {
            StopState::Gone
        } else {
            StopState::Unknown
        };
    }
    let live = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
    CloseHandle(h);
    if live {
        StopState::Live
    } else {
        StopState::Gone
    }
}

/// Brings any client to the front, also one RMI did not start. False: no window.
pub fn front(pid: u32) -> bool {
    client::show(pid, None)
}

/// The running holder process. It outlives RMI.
pub fn holder_pid() -> Option<u32> {
    process_ids(HOLDER_EXE)?.first().copied()
}

/// Body of the holder process: owns `ROBLOX_singletonMutex` outside RMI, so closing or
/// crashing RMI (or updating it) never releases it. Prints `ok` / `busy` for the spawner.
/// Exits once no Roblox client and no `main_exe` remain (polled every 15 s), or when RMI
/// sets the stop event (multi-instance turned off).
pub fn run_holder(main_exe: &str) -> i32 {
    use std::io::Write;
    let say = |s: &str| {
        let _ = writeln!(io::stdout(), "{s}");
    };
    let me = std::process::id();
    // SAFETY: valid NUL-terminated names; GetLastError read right after each create; the
    // handles live until process exit (which releases and closes them anyway).
    unsafe {
        // Acquire ROBLOX_MUTEX first so HOLDER_STOP never advertises a holder that doesn't
        // actually own the mutex.
        let m = CreateMutexW(std::ptr::null(), 1, wide(ROBLOX_MUTEX).as_ptr());
        if m.is_null() {
            say("busy");
            return 2;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(m);
            if matches!(holder_stop_state(), StopState::Live) {
                say("ok"); // another live holder owns it
                return 0;
            }
            say("busy");
            return 2;
        }
        let stop = CreateEventW(std::ptr::null(), 1, 0, wide(HOLDER_STOP).as_ptr());
        if stop.is_null() {
            ReleaseMutex(m);
            CloseHandle(m);
            return 1;
        }
        // If a dying holder already released ROBLOX_MUTEX while its signaled HOLDER_STOP
        // handle was still closing, reset the event so our own wait loop does not exit at once.
        if GetLastError() == ERROR_ALREADY_EXISTS {
            ResetEvent(stop);
        }
        say("ok");
        // One process snapshot per check, all night: slow polls (the stop event is instant).
        let mut idle = 0;
        while WaitForSingleObject(stop, 15_000) == WAIT_TIMEOUT {
            let all = processes().unwrap_or_default();
            let count = |exe: &str| {
                let named = all.iter().filter(|(_, n)| n.eq_ignore_ascii_case(exe));
                named.filter(|(p, _)| *p != me).count()
            };
            let seen_self = all.iter().any(|(p, _)| *p == me);
            if seen_self && count(main_exe) == 0 {
                // RMI crashed: nobody else would give its quiet clients their processor back
                for (p, n) in &all {
                    if n.eq_ignore_ascii_case(PLAYER_EXE) {
                        crate::quiet::release(*p);
                    }
                }
                // nor bring back the ones that stood past the edge of the screen for the wall
                crate::wall::bring_back();
            }
            idle = holder_idle(idle, seen_self, count(PLAYER_EXE), count(main_exe));
            if idle >= 2 {
                break;
            }
        }
        ReleaseMutex(m);
    }
    0
}

/// Hold the mutex inside RMI after `ensure_holder` failed this way? Never when someone else
/// has it (`AlreadyExists`) or a holder is still starting (`TimedOut`): the in-process hold
/// is released when RMI exits (an update restart too), which closes waiting clients, and a
/// late holder is picked up on the next sync.
fn in_process_fallback(kind: io::ErrorKind) -> bool {
    !matches!(kind, io::ErrorKind::AlreadyExists | io::ErrorKind::TimedOut)
}

/// After a holder that did not answer: no second one spawned for this long (the first may
/// still come up and take the mutex).
const HOLDER_PENDING: std::time::Duration = std::time::Duration::from_secs(60);

/// `copy` already is `src`: same size and time (a Windows file copy keeps the time), so the
/// 20 MB are not written, and scanned by the virus scanner, on every start.
fn same_file(src: &Path, copy: &Path) -> bool {
    let id = |p: &Path| {
        let m = std::fs::metadata(p).ok()?;
        Some((m.len(), m.modified().ok()?))
    };
    id(src).is_some_and(|s| id(copy) == Some(s))
}

/// Make sure a holder process owns the Roblox mutex, spawning one if none runs.
/// `AlreadyExists` = someone else (a Roblox client) has it. `TimedOut` = a holder was
/// started but has not answered yet.
fn ensure_holder() -> io::Result<()> {
    static PENDING: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    use std::io::BufRead;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    // SAFETY: valid NUL-terminated names; handles closed once.
    unsafe {
        if matches!(holder_stop_state(), StopState::Live) {
            return Ok(());
        }
        // Cheap check before spawning (roblox_status polls this while Roblox has it).
        let m = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(ROBLOX_MUTEX).as_ptr());
        if !m.is_null() {
            CloseHandle(m);
            return Err(io::ErrorKind::AlreadyExists.into());
        }
    }
    let since = *PENDING.lock().unwrap_or_else(PoisonError::into_inner);
    if since.is_some_and(|t| t.elapsed() < HOLDER_PENDING) {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let cur = std::env::current_exe()?;
    let main = cur
        .file_name()
        .ok_or_else(|| io::Error::other("no exe name"))?
        .to_string_lossy()
        .into_owned();
    // Run a copy: the updater replaces (and may kill by name) RMI's exe while the holder runs.
    // Next to RMI, not in %TEMP%: an exe copied to TEMP and run hidden is what Defender's
    // heuristics flag, and the install folder is the one users exclude.
    let copy = cur.with_file_name(HOLDER_EXE);
    let made = if same_file(&cur, &copy) {
        Ok(0)
    } else {
        std::fs::copy(&cur, &copy)
    };
    let exe = match made {
        Ok(_) => copy,
        Err(e) => {
            log::warn!("holder copy failed ({e}); running RMI's own exe as the holder");
            cur
        }
    };
    let mut cmd = Command::new(&exe);
    cmd.arg(format!("{HOLDER_ARG}={main}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let base = DETACHED_PROCESS | CREATE_NO_WINDOW;
    // Breakaway so a kill-on-close job around RMI doesn't take the holder down; not every
    // job allows it.
    let mut child = cmd
        .creation_flags(base | CREATE_BREAKAWAY_FROM_JOB)
        .spawn()
        .or_else(|_| cmd.creation_flags(base).spawn())?;
    // Bounded wait for its first line (a scan of the fresh copy can stall it): a timed-out
    // holder is left running; one that does take the mutex is found on the next sync.
    let (tx, rx) = mpsc::channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = tx.send(io::BufReader::new(out).read_line(&mut line).map(|_| line));
        });
    }
    let line = match rx.recv_timeout(std::time::Duration::from_secs(15)) {
        Ok(r) => r?,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            *PENDING.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(std::time::Instant::now());
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "mutex holder process did not answer",
            ));
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => String::new(),
    };
    match line.trim() {
        "ok" => {
            log::info!("mutex holder process {} started", child.id());
            Ok(())
        }
        "busy" => Err(io::ErrorKind::AlreadyExists.into()),
        _ => Err(io::Error::other("mutex holder process exited")),
    }
}

/// Dropped only when `/multi/enabled` is turned off (never on exit): tell the holder to
/// release the mutex and wait briefly so a re-enable right after spawns a fresh one.
struct HolderGuard {
    dead: std::sync::atomic::AtomicBool,
}

impl HolderGuard {
    fn new() -> Self {
        Self {
            dead: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

impl super::Held for std::fs::File {}
impl super::Held for MultiInstance {
    fn in_process(&self) -> bool {
        true
    }
}

impl super::Held for HolderGuard {
    /// A holder is up while its stop event exists and is unsignaled. Unknown OS errors
    /// stay `true` so a transient failure never drops the guard and kills live clients.
    fn alive(&self) -> bool {
        if self.dead.load(Ordering::Relaxed) {
            return false;
        }
        // SAFETY: valid NUL-terminated name; handle closed once.
        match unsafe { holder_stop_state() } {
            StopState::Live | StopState::Unknown => true,
            StopState::Gone => {
                self.dead.store(true, Ordering::Relaxed);
                false
            }
        }
    }
}

impl Drop for HolderGuard {
    fn drop(&mut self) {
        // Already observed gone: never signal a fresh holder that may have come up since.
        if self.dead.load(Ordering::Relaxed) {
            return;
        }
        let name = wide(HOLDER_STOP);
        // SAFETY: valid NUL-terminated name; handles closed once.
        unsafe {
            let h = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
            if h.is_null() {
                return;
            }
            SetEvent(h);
            CloseHandle(h);
            for _ in 0..40 {
                let h = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr());
                if h.is_null() {
                    return;
                }
                CloseHandle(h);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

/// A named mutex created *and owned* by one long-lived owner thread, held for as long as
/// this value lives; drop = ReleaseMutex + CloseHandle on that same thread. Mutex ownership
/// is per-thread, so it must not live on a tokio worker that may exit (abandoned mutex).
/// Roblox's single-instance check is assumed to be existence/ownership of
/// `ROBLOX_singletonMutex`; to be verified live with two clients (M4 live test).
pub struct MultiInstance(usize);

enum Req {
    Acquire(Vec<u16>, mpsc::Sender<io::Result<usize>>),
    Release(usize, mpsc::Sender<()>),
}

/// Sends to the mutex owner thread, (re)starting it if it never started or is gone (its
/// handles went with it, so a fresh thread loses nothing).
fn owner_send(mut req: Req) -> io::Result<()> {
    static TX: Mutex<Option<mpsc::Sender<Req>>> = Mutex::new(None);
    let mut g = TX.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(tx) = g.as_ref() {
        match tx.send(req) {
            Ok(()) => return Ok(()),
            Err(mpsc::SendError(r)) => req = r,
        }
    }
    let tx = spawn_owner()?;
    let r = tx
        .send(req)
        .map_err(|_| io::Error::other("mutex owner thread gone"));
    *g = Some(tx);
    r
}

fn spawn_owner() -> io::Result<mpsc::Sender<Req>> {
    {
        let (tx, rx) = mpsc::channel::<Req>();
        let spawned = std::thread::Builder::new()
            .name("rmi-mutex-owner".into())
            .spawn(move || {
                let mut held: HashMap<usize, HANDLE> = HashMap::new();
                // Global ids: a restarted owner thread never reuses an old guard's id.
                static NEXT: AtomicUsize = AtomicUsize::new(0);
                for req in rx {
                    match req {
                        Req::Acquire(name, reply) => {
                            // SAFETY: valid NUL-terminated name; null attrs = default security;
                            // GetLastError read right after the call; handle closed once.
                            let r = unsafe {
                                let h = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
                                if h.is_null() {
                                    Err(io::Error::last_os_error())
                                } else if GetLastError() == ERROR_ALREADY_EXISTS {
                                    // Not ours (bInitialOwner ignored): don't keep it alive.
                                    CloseHandle(h);
                                    Err(io::ErrorKind::AlreadyExists.into())
                                } else {
                                    let next = NEXT.fetch_add(1, Ordering::Relaxed) + 1;
                                    held.insert(next, h);
                                    Ok(next)
                                }
                            };
                            let _ = reply.send(r);
                        }
                        Req::Release(id, reply) => {
                            if let Some(h) = held.remove(&id) {
                                // SAFETY: owned by this thread; released and closed once.
                                unsafe {
                                    ReleaseMutex(h);
                                    CloseHandle(h);
                                }
                            }
                            let _ = reply.send(());
                        }
                    }
                }
            });
        if let Err(e) = spawned {
            log::error!("could not start the mutex owner thread: {e}");
            return Err(e);
        }
        Ok(tx)
    }
}

impl MultiInstance {
    /// `AlreadyExists` if someone else (e.g. a running Roblox) already has the mutex.
    pub fn acquire(name: &str) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        owner_send(Req::Acquire(wide(name), tx))?;
        rx.recv()
            .map_err(|_| io::Error::other("mutex owner thread gone"))?
            .map(Self)
    }
}

impl Drop for MultiInstance {
    fn drop(&mut self) {
        // Synchronous so a re-acquire right after sees the mutex gone.
        let (tx, rx) = mpsc::channel();
        if owner_send(Req::Release(self.0, tx)).is_ok() {
            let _ = rx.recv();
        }
    }
}

/// Shows every running process to `see` as (pid, parent, exe file name). False: the list could
/// not be read (it can fail when the system is short on memory) or does not hold this process,
/// which is not the same as "none run".
pub(crate) fn each_process(mut see: impl FnMut(u32, u32, &[u16])) -> bool {
    let me = std::process::id();
    let mut seen_me = false;
    let mut see = |pid, parent, name: &[u16]| {
        seen_me |= pid == me;
        see(pid, parent, name);
    };
    if !basic_list(&mut see) {
        toolhelp_list(&mut see);
    }
    seen_me
}

/// The list without its threads: 0.03 ms where the full one takes 10. False: this Windows (before
/// 11 24H2) does not have it.
fn basic_list(see: &mut impl FnMut(u32, u32, &[u16])) -> bool {
    #[link(name = "ntdll")]
    extern "system" {
        fn NtQuerySystemInformation(what: i32, to: *mut u8, len: u32, need: *mut u32) -> i32;
    }
    const BASIC_PROCESSES: i32 = 252;
    const TOO_SHORT: i32 = 0xC000_0004_u32 as i32;
    /// `SYSTEM_BASICPROCESS_INFORMATION`.
    #[repr(C)]
    struct Entry {
        next: u32,
        pid: usize,
        parent: usize,
        _sequence: u64,
        name: UNICODE_STRING,
    }
    let mut buf = vec![0u64; 16 << 10];
    let mut need = 0;
    // SAFETY: the buffer is as long as said and aligned for `Entry`; the entries and their
    // names lie in it, each one's `next` leads to the one after it, 0 ends the list.
    unsafe {
        loop {
            let len = (buf.len() * 8) as u32;
            match NtQuerySystemInformation(BASIC_PROCESSES, buf.as_mut_ptr().cast(), len, &mut need)
            {
                // some room for the ones that start meanwhile
                TOO_SHORT if need > len => buf.resize(need as usize / 8 + 1024, 0),
                0 => break,
                _ => return false,
            }
        }
        let mut at: *const u8 = buf.as_ptr().cast();
        loop {
            let e = &*at.cast::<Entry>();
            let name = match e.name.Buffer.is_null() {
                true => &[][..],
                false => std::slice::from_raw_parts(e.name.Buffer, e.name.Length as usize / 2),
            };
            see(e.pid as u32, e.parent as u32, name);
            if e.next == 0 {
                return true;
            }
            at = at.add(e.next as usize);
        }
    }
}

fn toolhelp_list(see: &mut impl FnMut(u32, u32, &[u16])) {
    // SAFETY: snapshot handle checked and closed; entry sized per API contract.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let name = &e.szExeFile;
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            see(e.th32ProcessID, e.th32ParentProcessID, &name[..len]);
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
}

/// Every running process as (pid, exe file name). `None`: unknown (see `each_process`).
fn processes() -> Option<Vec<(u32, String)>> {
    let mut out = vec![];
    each_process(|pid, _, name| out.push((pid, String::from_utf16_lossy(name)))).then_some(out)
}

/// ASCII case-insensitive match of a file name, without a `String` for every process.
pub(crate) fn is_exe(name: &[u16], ascii: &str) -> bool {
    let same = |(&u, b): (&u16, u8)| u < 128 && (u as u8).eq_ignore_ascii_case(&b);
    name.len() == ascii.len() && name.iter().zip(ascii.bytes()).all(same)
}

/// `None`: unknown (see `each_process`).
pub(crate) fn process_ids(exe: &str) -> Option<Vec<u32>> {
    let mut out = vec![];
    each_process(|pid, _, name| {
        if is_exe(name, exe) {
            out.push(pid);
        }
    })
    .then_some(out)
}

/// Client `pid` has a web page open: Roblox's bot check, as far as anyone has seen.
fn shows_web_page(pid: u32) -> bool {
    let mut page = false;
    each_process(|_, parent, name| page |= parent == pid && is_exe(name, WEB_PAGE_EXE));
    page
}

/// A process's private bytes; 0 = unknown. sysinfo takes a snapshot of every process to
/// read this for a few.
pub(crate) fn private_bytes(pid: u32) -> u64 {
    // VM_COUNTERS_EX: 12 pointer-sized fields, the last one is PrivateUsage.
    let mut c = [0usize; 12];
    // SAFETY: handle checked and closed once; the buffer is as long as the size given.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return 0;
        }
        NtQueryInformationProcess(
            h,
            ProcessVmCounters,
            c.as_mut_ptr().cast(),
            std::mem::size_of_val(&c) as u32,
            std::ptr::null_mut(),
        );
        CloseHandle(h);
    }
    c[11] as u64
}

/// Another process's command line (`ProcessCommandLineInformation`, Win 8.1+).
/// Wiped on drop: a Roblox command line carries the auth ticket.
pub fn cmdline(pid: u32) -> Option<zeroize::Zeroizing<String>> {
    // SAFETY: handle checked and closed once.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let c = cmdline_of(h);
        CloseHandle(h);
        c
    }
}

const STATUS_ACCESS_DENIED: i32 = 0xC000_0022u32 as i32;
const STATUS_PROCESS_IS_TERMINATING: i32 = 0xC000_010Au32 as i32;
const STATUS_PARTIAL_COPY: i32 = 0x8000_000Du32 as i32;

/// NTSTATUS codes on a single exiting/inaccessible process that should skip that PID rather
/// than marking the entire process snapshot unreadable.
fn cmdline_skip(status: i32) -> bool {
    matches!(
        status,
        STATUS_PROCESS_IS_TERMINATING | STATUS_ACCESS_DENIED | STATUS_PARTIAL_COPY
    )
}

/// SAFETY: `h` is a process handle with QUERY_LIMITED_INFORMATION.
unsafe fn cmdline_of(h: HANDLE) -> Option<zeroize::Zeroizing<String>> {
    unsafe { cmdline_of_status(h).ok() }
}

/// SAFETY: `h` is a process handle with QUERY_LIMITED_INFORMATION.
unsafe fn cmdline_of_status(h: HANDLE) -> Result<zeroize::Zeroizing<String>, i32> {
    // SAFETY: buffer is u64-aligned for UNICODE_STRING and sized from the first call; Buffer
    // points inside our allocation, Length is in bytes.
    unsafe {
        let mut len = 0u32;
        NtQueryInformationProcess(
            h,
            ProcessCommandLineInformation,
            std::ptr::null_mut(),
            0,
            &mut len,
        );
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(2)];
        let st = NtQueryInformationProcess(
            h,
            ProcessCommandLineInformation,
            buf.as_mut_ptr().cast(),
            (buf.len() * 8) as u32,
            &mut len,
        );
        let buf = zeroize::Zeroizing::new(buf);
        if st < 0 {
            return Err(st);
        }
        let us = &*(buf.as_ptr() as *const UNICODE_STRING);
        if us.Buffer.is_null() {
            return Err(STATUS_PARTIAL_COPY);
        }
        let s = std::slice::from_raw_parts(us.Buffer, us.Length as usize / 2);
        Ok(zeroize::Zeroizing::new(String::from_utf16_lossy(s)))
    }
}

/// `cmd`'s tracker field (`browsertrackerid:` / `-b`) is exactly `t`; a digit run elsewhere
/// (`roblox-player:1`, launchtime) never matches.
pub fn has_tracker(cmd: &str, t: &str) -> bool {
    crate::watcher::tracker_from_cmdline(cmd).as_deref() == Some(t)
}

/// At most this many looks for idle trays before a launch (150 ms apart).
const TRAY_LOOKS: usize = 20;

/// Roblox's tray mode: an idle `--launch-to-tray` player with no game window takes over
/// the next roblox-player launch ("WebPlay NoReload with Tray only"), so the game runs in a
/// process without our tracker in its command line: never retitled, closed or tracked.
pub fn idle_tray(cmd: &str, game_window: bool) -> bool {
    !game_window
        && cmd.contains("--launch-to-tray")
        && crate::watcher::tracker_from_cmdline(cmd).is_none()
}

/// Close idle tray players so the launch starts a fresh, tracked client. One that already
/// hosts a game (game window up) is left alone. Looks again until none is left: a closing
/// client starts a tray on its way out, and that one took over the launch. `which`: only these.
pub fn close_trays(which: &dyn Fn(u32) -> bool) {
    for _ in 0..TRAY_LOOKS {
        let mut found = false;
        for pid in process_ids(PLAYER_EXE).unwrap_or_default() {
            let (Some(c), Some(ms)) = (cmdline(pid), start_ms(pid)) else {
                continue;
            };
            // Command line first: only a tray's windows are worth listing.
            if !which(pid) || !idle_tray(&c, false) || !game_windows(&[pid]).is_empty() {
                continue;
            }
            found = true;
            match close_verified(pid, Some(ms.div_euclid(1000)), None, false) {
                Ok(true) => log::info!("closed idle Roblox tray process {pid}"),
                Ok(false) => log::warn!("idle Roblox tray process {pid} survived the close"),
                Err(e) => log::debug!("close tray pid {pid}: {e}"),
            }
        }
        if !found {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    // After the closes, and with no tray too: an earlier one may have left it stale.
    let pids = process_ids(PLAYER_EXE).unwrap_or_default();
    let mut exes: Vec<String> = pids.into_iter().filter_map(image).collect();
    exes.sort();
    exes.dedup();
    exes.iter().for_each(|e| clear_stale_guard(e));
}

/// Roblox's SingleInstanceGuard section of a player exe: its path with `\` as `_`, + `.shm`.
fn guard_section(exe: &str) -> String {
    format!("{}.shm", exe.replace('\\', "_"))
}

/// A tray that was closed leaves its window handle in Roblox's SingleInstanceGuard section
/// (the other clients keep the section alive). The next roblox-player launch sends to that
/// dead window and crashes at start ("Invalid window handle"), every time, until all of
/// Roblox is closed. Zero a dead handle: the launch then starts as if no tray had run. A
/// live window is left alone. No section (no client of this exe running): nothing to do.
fn clear_stale_guard(exe: &str) {
    use std::sync::atomic::Ordering::SeqCst;
    // the guard holds an 8-byte handle; `hw >> 32` below needs a 64-bit usize
    const _: () = assert!(std::mem::size_of::<usize>() == 8);
    let name = wide(&guard_section(exe));
    // SAFETY: handle and view checked; the view covers the 8 bytes read and written (the
    // section is at least a page); unmapped and closed once.
    unsafe {
        let m = OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, 0, name.as_ptr());
        if m.is_null() {
            return;
        }
        let m = Handle(m);
        let v = MapViewOfFile(m.0, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, 8);
        if v.Value.is_null() {
            return;
        }
        // the view is page-aligned, so 8-byte aligned as AtomicUsize needs
        let a = std::sync::atomic::AtomicUsize::from_ptr(v.Value.cast::<usize>());
        let hw = a.load(SeqCst);
        // HWNDs are 32-bit values: high bits set means this is not a window handle, leave it
        if hw != 0 && hw >> 32 == 0 && IsWindow(hw as HWND) == 0 {
            // only if Roblox did not write a new handle meanwhile
            if a.compare_exchange(hw, 0, SeqCst, SeqCst).is_ok() {
                log::info!("cleared a closed Roblox tray's window from the single-instance guard");
            }
        }
        UnmapViewOfFile(v);
    }
}

/// Full image path of `pid`.
fn image(pid: u32) -> Option<String> {
    // SAFETY: handle checked, closed by `Handle`; buffer and its length match.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let h = Handle(h);
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        (QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut n) != 0)
            .then(|| String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// Running players of any of `trackers`: `(pid, tracker id)`. `None`: unknown, also when a
/// player opened but its command line failed with an unexpected system error. Processes that
/// cannot be opened, are terminating, or belong to another session/elevation are skipped.
fn tracked_clients(trackers: &[String]) -> Option<Vec<(u32, String)>> {
    let wanted: HashSet<&str> = trackers.iter().map(String::as_str).collect();
    let mut out = vec![];
    for p in process_ids(PLAYER_EXE)? {
        // SAFETY: handle checked, closed by `Handle`.
        let c = unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, p);
            if h.is_null() {
                continue;
            }
            let h = Handle(h);
            match cmdline_of_status(h.0) {
                Ok(c) => c,
                Err(st) if cmdline_skip(st) => continue,
                Err(_) => return None,
            }
        };
        if let Some(t) = crate::watcher::tracker_from_cmdline(&c) {
            if wanted.contains(t.as_str()) {
                out.push((p, t));
            }
        }
    }
    Some(out)
}

/// Fast single-PID check: is `pid` a `RobloxPlayerBeta.exe`?
pub fn is_player_pid(pid: u32) -> bool {
    // SAFETY: handle checked and closed by `Handle`.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let h = Handle(h);
        image_is_player(h.0)
    }
}

/// SAFETY: `h` is a process handle with QUERY_LIMITED_INFORMATION.
unsafe fn image_is_player(h: HANDLE) -> bool {
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    // SAFETY: buffer and its length match.
    let ok = unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut n) };
    ok != 0
        && Path::new(&String::from_utf16_lossy(&buf[..n as usize]))
            .file_name()
            .is_some_and(|f| f.eq_ignore_ascii_case(PLAYER_EXE))
}

/// Visible, unowned top-level windows of `pids`: (pid, hwnd).
pub fn windows_of(pids: &[u32]) -> Vec<(u32, HWND)> {
    visible_windows(&|p| pids.contains(&p))
}

/// Game windows of any process: no process snapshot (setup_window polls this fast).
/// Filters by `is_game_window` inside `EnumWindows` with zero per-window heap allocation.
pub fn all_game_windows() -> Vec<(u32, HWND)> {
    unsafe extern "system" fn cb(hw: HWND, lp: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: lp is the &mut Vec passed below, alive for the EnumWindows call.
        unsafe {
            if IsWindowVisible(hw) != 0 && GetWindow(hw, GW_OWNER).is_null() && is_game_window(hw) {
                let mut p = 0u32;
                GetWindowThreadProcessId(hw, &mut p);
                (*(lp as *mut Vec<(u32, HWND)>)).push((p, hw));
            }
        }
        1
    }
    let mut out: Vec<(u32, HWND)> = Vec::new();
    // SAFETY: callback only touches `out` during the synchronous enumeration.
    unsafe { EnumWindows(Some(cb), &mut out as *mut _ as LPARAM) };
    out
}

/// Visible, unowned top-level windows whose pid passes `keep`: (pid, hwnd).
fn visible_windows(keep: &dyn Fn(u32) -> bool) -> Vec<(u32, HWND)> {
    type St<'a> = (&'a dyn Fn(u32) -> bool, Vec<(u32, HWND)>);
    unsafe extern "system" fn cb(hw: HWND, lp: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: lp is the &mut St passed below, alive for the EnumWindows call; hw comes
        // from EnumWindows.
        unsafe {
            let (keep, out) = &mut *(lp as *mut St);
            let mut p = 0u32;
            GetWindowThreadProcessId(hw, &mut p);
            if keep(p) && IsWindowVisible(hw) != 0 && GetWindow(hw, GW_OWNER).is_null() {
                out.push((p, hw));
            }
        }
        1
    }
    let mut st: St = (keep, vec![]);
    // SAFETY: callback only touches `st` during the synchronous enumeration.
    unsafe { EnumWindows(Some(cb), &mut st as *mut _ as LPARAM) };
    st.1
}

pub fn title(hw: HWND) -> String {
    let mut b = [0u16; 256];
    // SAFETY: buffer length passed matches the buffer.
    let n = unsafe { GetWindowTextW(hw, b.as_mut_ptr(), b.len() as i32) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

/// left, top, right, bottom; `None` while minimized (that rect is the off-screen
/// -32000 icon) or if the window is gone.
pub fn rect(hw: HWND) -> Option<[i32; 4]> {
    // SAFETY: zeroed RECT is a valid out param; a stale hwnd just fails.
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        (IsIconic(hw) == 0 && GetWindowRect(hw, &mut r) != 0)
            .then_some([r.left, r.top, r.right, r.bottom])
    }
}

/// Moves and sizes a window. On a move onto a monitor with another scaling it changes its own
/// size, so it is asked again now that it is there.
fn put(hw: HWND, (x, y, w, h): (i32, i32, i32, i32)) -> bool {
    let ask = || {
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        // SAFETY: a stale handle only fails the call.
        unsafe { SetWindowPos(hw, std::ptr::null_mut(), x, y, w, h, flags) != 0 }
    };
    let want = [x, y, x.saturating_add(w), y.saturating_add(h)];
    ask() && (rect(hw) == Some(want) || ask())
}

/// Closes the process handle once.
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: handle came from OpenProcess and is closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// Process creation time, unix ms. SAFETY: `h` has QUERY_LIMITED_INFORMATION.
unsafe fn start_unix_ms(h: HANDLE) -> Option<i64> {
    // SAFETY: zeroed FILETIMEs are valid out params for a valid handle.
    unsafe {
        let (mut c, mut e, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) =
            std::mem::zeroed();
        if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) == 0 {
            return None;
        }
        let ft = (u64::from(c.dwHighDateTime) << 32) | u64::from(c.dwLowDateTime);
        Some((ft / 10_000) as i64 - 11_644_473_600_000)
    }
}

/// SAFETY: `h` is a process handle with QUERY_LIMITED_INFORMATION.
unsafe fn start_unix(h: HANDLE) -> Option<i64> {
    // SAFETY: same contract.
    unsafe { start_unix_ms(h) }.map(|ms| ms.div_euclid(1000))
}

/// Precise creation time (unix ms) of `pid`.
pub fn start_ms(pid: u32) -> Option<i64> {
    // SAFETY: handle checked, then owned and closed once by `Handle`.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let h = Handle(h);
        start_unix_ms(h.0)
    }
}

/// Did `pid` end? Costs next to nothing, a process list up to 15 ms. One Windows will not let RMI ask
/// counts as running.
pub fn ended(pid: u32) -> bool {
    // SAFETY: handle checked, then owned and closed once by `Handle`.
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return GetLastError() == ERROR_INVALID_PARAMETER;
        }
        let h = Handle(h);
        WaitForSingleObject(h.0, 0) == WAIT_OBJECT_0
    }
}

/// Close one RobloxPlayerBeta.exe, verified on the same handle so a reused pid is never
/// touched: image name, plus start time (unix secs, +-2 s) and/or tracker id in the
/// command line when given. `ask`: WM_CLOSE its windows (owner re-checked) and wait 1 s first;
/// a client that lost its server has nothing to finish, and asked it leaves a tray process
/// behind. Then TerminateProcess. `Ok(true)` = the process is gone; `Ok(false)` = verified but it
/// survived (logged); `Err` = not verified (not ours).
pub fn close_verified(
    pid: u32,
    started: Option<i64>,
    tracker: Option<&str>,
    ask: bool,
) -> Result<bool, String> {
    // SAFETY: handle checked, then owned by `Handle`; every call below gets that handle
    // with the rights it was opened with; stale hwnds just fail.
    unsafe {
        let h = OpenProcess(
            PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        );
        if h.is_null() {
            return Err(format!(
                "open process {pid}: {}",
                io::Error::last_os_error()
            ));
        }
        let h = Handle(h);
        if !image_is_player(h.0) {
            return Err(format!("pid {pid} is not {PLAYER_EXE}"));
        }
        if let Some(s) = started {
            if start_unix(h.0).is_none_or(|t| (t - s).abs() > 2) {
                return Err(format!("pid {pid} start time changed (pid reused)"));
            }
        }
        if let Some(t) = tracker {
            if !cmdline_of(h.0).is_some_and(|c| has_tracker(&c, t)) {
                return Err(format!("pid {pid} is not tracker {t}"));
            }
        }
        let mut asked = false;
        for (_, hw) in if ask { windows_of(&[pid]) } else { vec![] } {
            let mut owner = 0u32;
            GetWindowThreadProcessId(hw, &mut owner);
            if owner == pid {
                asked |= PostMessageW(hw, WM_CLOSE, 0, 0) != 0;
            }
        }
        // No window to ask (a tray, a client still starting): nothing to wait for.
        if WaitForSingleObject(h.0, if asked { 1000 } else { 0 }) == WAIT_OBJECT_0 {
            return Ok(true);
        }
        if TerminateProcess(h.0, 1) == 0 {
            // It may have exited between the wait and the terminate.
            let e = io::Error::last_os_error();
            let gone = WaitForSingleObject(h.0, 0) == WAIT_OBJECT_0;
            if !gone {
                log::warn!("terminate pid {pid}: {e}");
            }
            return Ok(gone);
        }
        Ok(WaitForSingleObject(h.0, 2000) == WAIT_OBJECT_0)
    }
}

fn reg_handler_command() -> Option<String> {
    if let Some(c) = client::test_handler() {
        return Some(c);
    }
    let key = wide(r"roblox-player\shell\open\command");
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: buffer and size describe the same allocation; null value name = default value.
    let r = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            key.as_ptr(),
            std::ptr::null(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if r != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Settings > Personalization > Colors > Transparency effects (missing value = on).
pub fn transparency_enabled() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("EnableTransparency");
    let mut v = 1u32;
    let mut size = 4u32;
    // SAFETY: `v`/`size` describe one DWORD; key and name are NUL-terminated.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut v as *mut u32).cast(),
            &mut size,
        )
    };
    r != 0 || v != 0
}

/// Exe path from a shell `open\command` value: `"C:\x\y.exe" %1` or `C:\x\y.exe %1`.
pub fn parse_handler_command(cmd: &str) -> Option<PathBuf> {
    let cmd = cmd.trim();
    let exe = if let Some(rest) = cmd.strip_prefix('"') {
        &rest[..rest.find('"')?]
    } else {
        let end = cmd
            .to_ascii_lowercase()
            .find(".exe")
            .map(|i| i + 4)
            .unwrap_or_else(|| cmd.find(' ').unwrap_or(cmd.len()));
        &cmd[..end]
    };
    (!exe.is_empty()).then(|| PathBuf::from(exe))
}

/// Vanilla player under `...\Roblox\Versions\version-*\` gives its folder; anything else is
/// a bootstrapper: the folder above `Versions` for a foreign player exe (e.g. "Fishstrap"),
/// else the exe stem (e.g. "Bloxstrap").
pub fn classify(exe: &Path) -> (Option<PathBuf>, Option<String>) {
    fn name(p: Option<&Path>) -> Option<std::borrow::Cow<'_, str>> {
        p.and_then(Path::file_name).map(|f| f.to_string_lossy())
    }
    let name_is = |p: Option<&Path>, n: &str| name(p).is_some_and(|f| f.eq_ignore_ascii_case(n));
    let dir = exe.parent();
    let versions = dir.and_then(Path::parent);
    let owner = versions.and_then(Path::parent);
    if name_is(Some(exe), PLAYER_EXE) && name_is(versions, "Versions") {
        if name_is(owner, "Roblox") {
            return (dir.map(Path::to_path_buf), None);
        }
        if let Some(o) = name(owner) {
            return (None, Some(o.into_owned()));
        }
    }
    let stem = exe.file_stem().map(|s| s.to_string_lossy().into_owned());
    (None, stem)
}

/// Newest (by modified time) `version-*` folder containing the player exe.
fn newest_version_dir(versions: &Path) -> Option<PathBuf> {
    std::fs::read_dir(versions)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("version-"))
        .filter(|e| e.path().join(PLAYER_EXE).is_file())
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Roblox does on a move from a 100 % to a 150 % monitor.
    #[test]
    fn a_window_that_rescales_itself_still_gets_the_saved_size() {
        use windows_sys::Win32::UI::WindowsAndMessaging as ws;
        static MOVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        unsafe extern "system" fn rescales(hw: HWND, m: u32, a: usize, b: isize) -> isize {
            if m == ws::WM_MOVE && !MOVED.swap(true, Relaxed) {
                let size = ws::SWP_NOMOVE | ws::SWP_NOZORDER | ws::SWP_NOACTIVATE;
                ws::SetWindowPos(hw, std::ptr::null_mut(), 0, 0, 600, 450, size);
            }
            ws::DefWindowProcW(hw, m, a, b)
        }
        use std::sync::atomic::Ordering::Relaxed;
        let class = wide("RMI_test_rescales");
        // SAFETY: a window of this thread that is never shown, closed at the end.
        unsafe {
            let mut c: ws::WNDCLASSW = std::mem::zeroed();
            c.lpfnWndProc = Some(rescales);
            c.lpszClassName = class.as_ptr();
            assert_ne!(ws::RegisterClassW(&c), 0);
            let null = std::ptr::null_mut;
            let (style, name) = (ws::WS_POPUP, class.as_ptr());
            let hw = ws::CreateWindowExW(
                0,
                name,
                name,
                style,
                0,
                0,
                90,
                90,
                null(),
                null(),
                null(),
                null(),
            );
            assert!(!hw.is_null());
            MOVED.store(false, Relaxed); // creating it can send one too
            assert!(put(hw, (300, 200, 400, 300)));
            assert!(MOVED.load(Relaxed), "it did rescale itself");
            assert_eq!(rect(hw), Some([300, 200, 700, 500]));
            ws::DestroyWindow(hw);
        }
    }

    #[test]
    fn private_bytes_of_this_process_and_of_none() {
        let kept = vec![1u8; 32 << 20];
        assert!(private_bytes(std::process::id()) >= kept.len() as u64);
        assert_eq!(private_bytes(0), 0, "unknown");
    }

    #[test]
    fn poll_interval_fast_then_slow() {
        use std::time::Duration as D;
        assert_eq!(poll_interval(D::from_secs(0)), D::from_millis(100));
        assert_eq!(poll_interval(D::from_millis(9_999)), D::from_millis(100));
        assert_eq!(poll_interval(D::from_secs(10)), D::from_millis(500));
    }

    #[test]
    fn a_held_mouse_button_is_not_idle() {
        assert_eq!(nudge::idle(60_000, 10_000, false), 50_000);
        assert_eq!(nudge::idle(60_000, 10_000, true), 0);
    }

    #[test]
    fn a_key_ends_the_wait_in_the_middle_of_a_nudge() {
        let t0 = u64::MAX;
        assert!(nudge::nap(20, t0), "nobody there");
        let t = std::time::Instant::now();
        touched(); // later than 0
        assert!(!nudge::nap(5_000, 0));
        assert!(t.elapsed().as_millis() < 1_000);
    }

    #[test]
    fn input_hooks_go_once_anti_afk_stops_asking() {
        assert!(!nudge::hooks_unwanted(100_000, 98_000), "asked 2 s ago");
        assert!(!nudge::hooks_unwanted(100_000, 100_500), "asked just now");
        assert!(nudge::hooks_unwanted(100_000, 60_000), "silent 40 s: off");
    }

    #[test]
    fn game_windows_scan_is_read_only_and_runs() {
        // This test process has no game window; the scan must still enumerate cleanly.
        let me = std::process::id();
        assert!(all_game_windows().iter().all(|&(p, _)| p != me));
        assert_eq!(
            String::from_utf16(GAME_CLASS_UTF16).unwrap(),
            "WINDOWSCLIENT"
        );
        let is = |n: &str| is_exe(&n.encode_utf16().collect::<Vec<_>>(), PLAYER_EXE);
        assert!(is("RobloxPlayerBeta.exe") && is("robloxplayerbeta.EXE"));
        assert!(!is("notepad.exe") && !is("RobloxPlayerBeta.exe2") && !is(""));
    }

    /// Both ways to list the processes tell the same, about a program this test started.
    #[test]
    fn the_quick_process_list_is_the_full_one() {
        use std::os::windows::process::CommandExt;
        let mut child = std::process::Command::new("findstr")
            .arg("x")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let (me, id) = (std::process::id(), child.id());
        type See<'a> = &'a mut dyn FnMut(u32, u32, &[u16]);
        let mine = |list: &dyn Fn(See)| {
            let mut out = vec![];
            list(&mut |pid, parent, name| {
                if pid == me || pid == id {
                    out.push((pid, parent, String::from_utf16_lossy(name).to_lowercase()));
                }
            });
            out.sort();
            out
        };
        let full = mine(&|mut see| toolhelp_list(&mut see));
        assert_eq!(full.len(), 2);
        assert!(full.contains(&(id, me, "findstr.exe".into())));
        let has = std::cell::Cell::new(false);
        let quick = mine(&|mut see| has.set(basic_list(&mut see)));
        assert!(!has.get() || quick == full, "{quick:?} {full:?}");
        child.kill().unwrap();
        child.wait().unwrap();
        // One that ended is gone, also while something (this `child`) holds it open.
        assert_eq!(mine(&|see| assert!(each_process(see))).len(), 1);
    }

    #[test]
    fn minimized_setup_waits_out_slow_bootstrappers() {
        use std::time::Duration as D;
        assert_eq!(setup_deadline(false), D::from_secs(45));
        assert_eq!(setup_deadline(true), D::from_secs(180));
    }

    #[test]
    fn parses_handler_commands() {
        let p = |s| parse_handler_command(s).map(|p| p.display().to_string());
        assert_eq!(
            p(r#""C:\R\Versions\version-1\RobloxPlayerBeta.exe" %1"#).as_deref(),
            Some(r"C:\R\Versions\version-1\RobloxPlayerBeta.exe")
        );
        assert_eq!(
            p(r"C:\Program Files\Bloxstrap\Bloxstrap.EXE -player %1").as_deref(),
            Some(r"C:\Program Files\Bloxstrap\Bloxstrap.EXE")
        );
        assert_eq!(p(""), None);
        assert_eq!(p(r#""unterminated"#), None);
    }

    #[test]
    fn classifies_vanilla_and_bootstrapper() {
        let v = Path::new(r"C:\U\AppData\Local\Roblox\Versions\version-abc\RobloxPlayerBeta.exe");
        assert_eq!(
            classify(v),
            (
                Some(PathBuf::from(
                    r"C:\U\AppData\Local\Roblox\Versions\version-abc"
                )),
                None
            )
        );
        let b = Path::new(r"C:\U\AppData\Local\Bloxstrap\Bloxstrap.exe");
        assert_eq!(classify(b), (None, Some("Bloxstrap".into())));
        // player exe outside Roblox\Versions = managed by someone else
        let o = Path::new(r"C:\Fishstrap\Versions\version-x\RobloxPlayerBeta.exe");
        assert_eq!(classify(o), (None, Some("Fishstrap".into())));
    }

    #[test]
    fn newest_version_dir_needs_player_exe() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("version-empty")).unwrap();
        let good = d.path().join("version-good");
        std::fs::create_dir_all(&good).unwrap();
        std::fs::write(good.join(PLAYER_EXE), "").unwrap();
        assert_eq!(newest_version_dir(d.path()), Some(good));
    }

    #[test]
    fn tracker_matches_whole_number_only() {
        let c = r#""C:\R\RobloxPlayerBeta.exe" roblox-player:1+launchtime:1700123456789012+browsertrackerid:123456789012+x"#;
        assert!(has_tracker(c, "123456789012"));
        assert!(!has_tracker(c, "23456789012"));
        assert!(!has_tracker(c, "456789"));
        assert!(
            !has_tracker(c, "1"),
            "roblox-player:1 is not the tracker field"
        );
        assert!(has_tracker("--app -b 555 -t x", "555"));
        assert!(!has_tracker(c, ""));
    }

    #[test]
    fn a_process_that_ended_is_seen_at_once() {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let pid = c.id();
        assert!(!ended(pid));
        c.kill().unwrap();
        c.wait().unwrap();
        assert!(ended(pid), "gone, though this test still holds it open");
        assert!(
            !ended(4),
            "Windows keeps this one to itself: counts as running"
        );
        assert!(ended(3), "no process has an odd id");
    }

    #[test]
    fn idle_tray_only_without_game_or_tracker() {
        let tray = r#""C:\R\RobloxPlayerBeta.exe" --launch-to-tray"#;
        assert!(idle_tray(tray, false));
        assert!(!idle_tray(tray, true), "tray hosting a game is left alone");
        let c = r#""C:\R\RobloxPlayerBeta.exe" roblox-player:1+launchtime:1+browsertrackerid:123456789012"#;
        assert!(!idle_tray(c, false), "tracked client is not a tray");
        assert!(!idle_tray(&format!("{tray} {c}"), false));
    }

    #[test]
    fn close_verified_refuses_non_player() {
        // This test binary is not RobloxPlayerBeta.exe: refused before any close.
        let me = std::process::id();
        assert!(close_verified(me, None, None, true)
            .unwrap_err()
            .contains("is not"));
        assert!(windows_of(&[me]).is_empty());
    }

    #[test]
    fn stale_guard_window_is_cleared_live_one_kept() {
        use windows_sys::Win32::System::Memory::{CreateFileMappingW, PAGE_READWRITE};
        use windows_sys::Win32::UI::WindowsAndMessaging::GetDesktopWindow;
        let exe = format!(r"C:\RMI test\{}\RobloxPlayerBeta.exe", std::process::id());
        assert!(guard_section(&exe).starts_with("C:_RMI test_"));
        assert!(guard_section(&exe).ends_with("_RobloxPlayerBeta.exe.shm"));
        clear_stale_guard(&exe); // no section: no-op
        let name = wide(&guard_section(&exe));
        // SAFETY: page-file section of one page, mapped whole; closed at the end.
        unsafe {
            let m = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                4096,
                name.as_ptr(),
            );
            assert!(!m.is_null());
            let m = Handle(m);
            let v = MapViewOfFile(m.0, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, 16);
            let p = v.Value.cast::<usize>();
            // the pid field after the handle stays
            p.add(1).write_volatile(26768);
            let live = GetDesktopWindow() as usize;
            p.write_volatile(live);
            clear_stale_guard(&exe);
            assert_eq!(p.read_volatile(), live, "a live tray window is kept");
            p.write_volatile(0x7FFF_FFF0); // no such window
            clear_stale_guard(&exe);
            assert_eq!(p.read_volatile(), 0, "a dead window is cleared");
            let odd = 0x1_0000_1234usize; // high bits set: not a window handle
            p.write_volatile(odd);
            clear_stale_guard(&exe);
            assert_eq!(p.read_volatile(), odd, "a non-handle value is left alone");
            assert_eq!(p.add(1).read_volatile(), 26768);
            UnmapViewOfFile(v);
        }
    }

    #[test]
    fn own_cmdline_readable() {
        assert!(cmdline(std::process::id()).is_some_and(|c| !c.is_empty()));
    }

    #[test]
    fn slow_or_blocked_holder_never_falls_back_in_process() {
        use io::ErrorKind::*;
        assert!(!in_process_fallback(TimedOut), "late holder: next sync");
        assert!(!in_process_fallback(AlreadyExists), "Roblox has it");
        assert!(in_process_fallback(NotFound), "holder exe could not start");
    }

    #[test]
    fn holder_arg_parses() {
        let a = |v: &[&str]| holder_arg(v.iter().map(|s| s.to_string()));
        assert_eq!(
            a(&["rmi.exe", "--hold-roblox-mutex=RMI.exe"]).as_deref(),
            Some("RMI.exe")
        );
        assert_eq!(a(&["rmi.exe"]), None);
        assert_eq!(a(&["rmi.exe", "--hold-roblox-mutex"]), None);
        assert_eq!(a(&["rmi.exe", "--hold-roblox-mutex="]), None);
        assert_eq!(a(&["rmi.exe", "--hold-roblox-mutexX=a"]), None);
    }

    #[test]
    fn saved_rect_off_every_monitor_is_rejected() {
        assert!(!on_a_monitor((-1_000_000, -1_000_000, 800, 600)));
        assert!(!on_a_monitor((i32::MAX - 10, 0, 800, 600)));
    }

    #[test]
    fn the_holder_copy_is_made_again_only_after_an_update() {
        let d = tempfile::tempdir().unwrap();
        let (exe, copy) = (d.path().join("rmi.exe"), d.path().join("holder.exe"));
        std::fs::write(&exe, "v1").unwrap();
        assert!(!same_file(&exe, &copy), "no copy yet");
        std::fs::copy(&exe, &copy).unwrap();
        assert!(same_file(&exe, &copy));
        // an update of the same size
        std::fs::write(&exe, "v2").unwrap();
        let t = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        let f = std::fs::File::options().write(true).open(&exe).unwrap();
        f.set_modified(t).unwrap();
        assert!(!same_file(&exe, &copy));
    }

    #[test]
    fn holder_exits_only_when_nothing_left() {
        assert!(holder_done(0, 0));
        assert!(!holder_done(1, 0), "a client would close itself on release");
        assert!(!holder_done(0, 1), "RMI still wants it held");
        assert!(!holder_done(3, 1));
        // Lets go only after two believed checks in a row; a process list without the holder
        // itself (a failed snapshot) never counts.
        assert_eq!(holder_idle(0, true, 0, 0), 1);
        assert_eq!(holder_idle(1, true, 0, 0), 2);
        assert_eq!(holder_idle(1, false, 0, 0), 0);
        assert_eq!(holder_idle(1, true, 1, 0), 0);
        assert!(processes().is_some_and(|all| all.iter().any(|(p, _)| *p == std::process::id())));
    }

    #[test]
    fn multi_instance_acquire_and_release() {
        let name = format!("RMI_test_mutex_{}", std::process::id());
        let a = MultiInstance::acquire(&name).unwrap();
        let e = MultiInstance::acquire(&name)
            .err()
            .expect("second acquire must fail");
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        // acquired from another thread than the drop: ownership stays on the owner thread
        std::thread::spawn(move || drop(a)).join().unwrap();
        assert!(MultiInstance::acquire(&name).is_ok(), "drop released it");
    }
}
