//! A minimized window has no picture. While the wall is open such a client is open again, but
//! past the edge of every monitor, so nothing shows on the desktop; after that it is minimized
//! as before. Its own place comes back with it.

use std::mem::{size_of, zeroed};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};
use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, GetWindowPlacement, IsHungAppWindow, IsIconic, SetWindowPlacement,
    SetWindowPos, SM_CXVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_ASYNCWINDOWPOS,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWMAXIMIZED, SW_SHOWMINNOACTIVE,
    SW_SHOWNOACTIVATE, SW_SHOWNORMAL, WINDOWPLACEMENT, WPF_ASYNCWINDOWPLACEMENT,
    WPF_RESTORETOMAXIMIZED,
};

/// Longer than a client needs to move, also a quiet one. Windows says after 5 s that it hangs.
const MOVING: Duration = Duration::from_secs(6);

/// A client that stands past the edge, and where it belongs.
pub struct Parked {
    pub hw: HWND,
    home: WINDOWPLACEMENT,
    /// `edge` when it was sent there.
    edge: (i32, i32),
    sent: Instant,
    there: bool,
}

/// No flight from the taskbar and back for this window.
fn still(hw: HWND, on: bool) {
    let on = i32::from(on);
    // SAFETY: a BOOL, sized as passed; a stale window fails it.
    unsafe {
        DwmSetWindowAttribute(
            hw,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            (&raw const on).cast(),
            size_of::<i32>() as u32,
        )
    };
}

/// True: on no monitor at all, and not because it is minimized.
pub fn past_the_edge(hw: HWND) -> bool {
    // SAFETY: plain queries.
    unsafe { IsIconic(hw) == 0 && MonitorFromWindow(hw, MONITOR_DEFAULTTONULL).is_null() }
}

/// Top right of all monitors together.
fn edge() -> (i32, i32) {
    // SAFETY: plain queries.
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN);
        (x, GetSystemMetrics(SM_YVIRTUALSCREEN))
    }
}

/// Open, not in front, past the right edge of every monitor. False: it does not let RMI move it.
/// Only asks for it: a client that is busy or quiet must not hold up the others.
fn send_away(hw: HWND, home: &WINDOWPLACEMENT) -> bool {
    let (r, (x, y)) = (home.rcNormalPosition, edge());
    // SAFETY: a placement on the stack; a stale window fails the calls.
    unsafe {
        let away = WINDOWPLACEMENT {
            showCmd: SW_SHOWNOACTIVATE as u32,
            flags: WPF_ASYNCWINDOWPLACEMENT,
            // Windows moves a window that would land on no monitor back onto one: one pixel is
            // left over, and gone with the next call
            rcNormalPosition: RECT {
                left: x - 1,
                top: y,
                right: x - 1 + (r.right - r.left),
                bottom: y + (r.bottom - r.top),
            },
            ..*home
        };
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        SetWindowPlacement(hw, &away) != 0
            && SetWindowPos(hw, std::ptr::null_mut(), x + 64, y, 0, 0, flags) != 0
    }
}

impl Parked {
    /// `None`: `hw` is not minimized, or does not let RMI move it.
    pub fn new(hw: HWND) -> Option<Self> {
        // SAFETY: zeroed placement with its length set; every call tolerates a stale window.
        let home = unsafe {
            let mut home: WINDOWPLACEMENT = zeroed();
            home.length = size_of::<WINDOWPLACEMENT>() as u32;
            (IsIconic(hw) != 0 && GetWindowPlacement(hw, &mut home) != 0).then_some(home)?
        };
        still(hw, true);
        if send_away(hw, &home) {
            return Some(Self {
                hw,
                home,
                edge: edge(),
                sent: Instant::now(),
                there: false,
            });
        }
        still(hw, false);
        None
    }

    /// It did what `send_away` asked for. Before that nothing else may be asked of it: Windows
    /// looks at the window at once but moves it later, and its own place would get lost.
    pub fn settled(&mut self) -> bool {
        // SAFETY: plain query, false for a window that is gone.
        let answers = || unsafe { IsHungAppWindow(self.hw) == 0 };
        self.there |= past_the_edge(self.hw) || (self.sent.elapsed() > MOVING && answers());
        self.there
    }

    /// Not somebody's doing that it is where it is: minimized, out there, or on a monitor that
    /// was plugged in, woke up or got bigger meanwhile.
    fn ours(&self) -> bool {
        // SAFETY: plain query.
        let min = unsafe { IsIconic(self.hw) != 0 };
        min || past_the_edge(self.hw) || edge() != self.edge
    }

    /// Sends it away again if it was minimized meanwhile, or a monitor came to where it stood.
    /// False: somebody moved it onto a monitor, where it stays.
    pub fn stay(&mut self) -> bool {
        let ours = self.ours();
        self.edge = edge();
        if past_the_edge(self.hw) {
            return true;
        }
        (self.sent, self.there) = (Instant::now(), false);
        ours && send_away(self.hw, &self.home)
    }

    /// Back where it was: minimized, or open in its own place.
    pub fn back(self, open: bool) {
        // SAFETY: plain query.
        let hung = unsafe { IsHungAppWindow(self.hw) != 0 };
        if self.ours() {
            let full = self.home.flags & WPF_RESTORETOMAXIMIZED != 0;
            let show = match open {
                true if full => SW_SHOWMAXIMIZED,
                true => SW_SHOWNORMAL,
                false => SW_SHOWMINNOACTIVE,
            };
            let home = WINDOWPLACEMENT {
                showCmd: show as u32,
                // waits for the window, unless that would take forever
                flags: self.home.flags | if hung { WPF_ASYNCWINDOWPLACEMENT } else { 0 },
                ..self.home
            };
            // SAFETY: the placement it had.
            unsafe { SetWindowPlacement(self.hw, &home) };
        }
        still(self.hw, false);
    }
}

/// RMI crashed with the wall open: a client still past the edge is minimized, with a place on the
/// main monitor to come back to.
pub fn rescue(hw: HWND) {
    if !past_the_edge(hw) {
        return;
    }
    // SAFETY: zeroed placement with its length set; a stale window fails both calls.
    unsafe {
        let mut p: WINDOWPLACEMENT = zeroed();
        p.length = size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(hw, &mut p) == 0 {
            return;
        }
        let r = &mut p.rcNormalPosition;
        (r.right, r.bottom) = (100 + r.right - r.left, 100 + r.bottom - r.top);
        (r.left, r.top) = (100, 100);
        p.showCmd = SW_SHOWMINNOACTIVE as u32;
        p.flags = WPF_ASYNCWINDOWPLACEMENT;
        SetWindowPlacement(hw, &p);
    }
    still(hw, false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging as ws;

    /// A minimized window with nothing in it: no picture, not in the taskbar, never in front.
    fn minimized() -> HWND {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let style = ws::WS_EX_LAYERED | ws::WS_EX_TOOLWINDOW | ws::WS_EX_NOACTIVATE;
        let (null, name) = (std::ptr::null_mut(), std::ptr::null());
        // SAFETY: a window of this thread, closed by the test.
        unsafe {
            let hw = ws::CreateWindowExW(
                style,
                class.as_ptr(),
                name,
                ws::WS_POPUP,
                40,
                50,
                90,
                70,
                null,
                null,
                null,
                name.cast(),
            );
            ws::ShowWindow(hw, ws::SW_SHOWMINNOACTIVE);
            hw
        }
    }

    fn place(hw: HWND) -> (bool, i32, i32) {
        // SAFETY: zeroed placement with its length set.
        unsafe {
            let mut p: WINDOWPLACEMENT = zeroed();
            p.length = size_of::<WINDOWPLACEMENT>() as u32;
            GetWindowPlacement(hw, &mut p);
            let r = p.rcNormalPosition;
            (IsIconic(hw) != 0, r.left, r.top)
        }
    }

    fn onto_a_monitor(hw: HWND) {
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        // SAFETY: a window of this thread.
        unsafe { SetWindowPos(hw, std::ptr::null_mut(), 10, 10, 0, 0, flags) };
        assert!(!past_the_edge(hw));
    }

    #[test]
    fn a_new_monitor_does_not_keep_a_parked_client() {
        let hw = minimized();
        let home = place(hw);
        assert!(home.0);
        let mut p = Parked::new(hw).expect("parked");
        assert!(past_the_edge(hw) && p.settled() && p.stay());
        // a monitor is there now where it stood: past the new edge, and home from there
        p.edge.0 -= 1920;
        onto_a_monitor(hw);
        assert!(p.stay() && past_the_edge(hw));
        p.edge.0 -= 1920;
        onto_a_monitor(hw);
        p.back(false);
        assert_eq!(place(hw), home, "minimized, in its own place");
        // moved by the person: left alone
        let mut p = Parked::new(hw).expect("parked");
        onto_a_monitor(hw);
        assert!(!p.stay());
        p.back(false);
        assert!(!place(hw).0);
        rescue(hw);
        assert!(!place(hw).0, "on a monitor: nothing to bring back");
        // RMI died with it out there
        // SAFETY: a window of this thread.
        unsafe { ws::ShowWindow(hw, SW_SHOWMINNOACTIVE) };
        let _ = Parked::new(hw).expect("parked");
        rescue(hw);
        assert_eq!(place(hw), (true, 100, 100));
        // SAFETY: closed once.
        unsafe { ws::DestroyWindow(hw) };
    }
}
