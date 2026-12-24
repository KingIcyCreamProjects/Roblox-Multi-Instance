//! Linux: windows that run through X11 (Sober on XWayland too) are read with the Composite
//! extension, also when other windows cover them. A window that runs on Wayland itself shows to
//! nobody: the page says so. Compile-checked only.

use super::Seen;
use crate::commands::CmdResult;
use crate::platform::linux as l;
use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};
use x11rb::connection::Connection;
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, EventMask,
    ImageFormat, MapState, StackMode, Window,
};
use x11rb::rust_connection::RustConnection;

/// Every picture is the whole window, copied: not too many of them.
pub const RATE: Option<u32> = Some(6);

type Res<T> = Result<T, ReplyOrIdError>;

struct Screen {
    x: RustConnection,
    root: Window,
    /// `_NET_CLIENT_LIST_STACKING`, `_NET_ACTIVE_WINDOW`
    list: Atom,
    active: Atom,
    /// The clients' windows as `clients` saw them last: (client, window).
    seen: Vec<(u32, Window)>,
    redirected: HashSet<Window>,
}

static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);

impl Screen {
    fn open() -> Option<Self> {
        let (x, at) = x11rb::connect(None).ok()?;
        let root = x.setup().roots.get(at)?.root;
        let r = (|| -> Res<_> {
            x.composite_query_version(0, 4)?.reply()?;
            x.res_query_version(1, 2)?.reply()?;
            let list = x.intern_atom(false, b"_NET_CLIENT_LIST_STACKING")?;
            let active = x.intern_atom(false, b"_NET_ACTIVE_WINDOW")?;
            Ok((list.reply()?.atom, active.reply()?.atom))
        })();
        let (list, active) = r
            .map_err(|e| log::warn!("wall: X11 cannot show windows: {e}"))
            .ok()?;
        Some(Self {
            x,
            root,
            list,
            active,
            seen: vec![],
            redirected: HashSet::new(),
        })
    }

    /// The apps' windows with the process each belongs to, the front one first.
    fn windows(&self) -> Res<Vec<(Window, u32)>> {
        let all = self
            .x
            .get_property(false, self.root, self.list, AtomEnum::WINDOW, 0, 4096)?
            .reply()?;
        let all: Vec<Window> = all.value32().map(Iterator::collect).unwrap_or_default();
        let mut out = vec![];
        for w in all.into_iter().rev() {
            // the pid the X server knows: a program in a sandbox reports one of its own count
            let spec = ClientIdSpec {
                client: w,
                mask: ClientIdMask::LOCAL_CLIENT_PID,
            };
            let ids = self.x.res_query_client_ids(&[spec])?.reply();
            let pid = ids.ok().and_then(|r| r.ids.first()?.value.first().copied());
            out.extend(pid.map(|p| (w, p)));
        }
        Ok(out)
    }

    fn visible(&self, w: Window) -> Res<bool> {
        let a = self.x.get_window_attributes(w)?.reply()?;
        Ok(a.map_state == MapState::VIEWABLE)
    }

    fn size(&self, w: Window) -> Res<(u16, u16)> {
        let g = self.x.get_geometry(w)?.reply()?;
        Ok((g.width, g.height))
    }

    /// What `w` shows, as BGRA.
    fn picture(&mut self, w: Window) -> Res<Option<(Vec<u8>, u32, u32)>> {
        if !self.visible(w)? {
            return Ok(None);
        }
        let (cw, ch) = self.size(w)?;
        // Once: the server keeps a note of every ask until this connection ends.
        if self.redirected.insert(w) {
            self.x
                .composite_redirect_window(w, Redirect::AUTOMATIC)?
                .ignore_error();
        }
        let id = self.x.generate_id()?;
        if let Err(e) = self.x.composite_name_window_pixmap(w, id)?.check() {
            self.redirected.remove(&w); // it closed; a later one may get its number
            return Err(e.into());
        }
        // ponytail: the whole window goes over the socket; scale it with XRender if that is slow
        let image = self
            .x
            .get_image(ImageFormat::Z_PIXMAP, id, 0, 0, cw, ch, !0)?
            .reply();
        self.x.free_pixmap(id)?;
        let image = image?;
        let whole = image.data.len() == usize::from(cw) * usize::from(ch) * 4;
        Ok((whole && image.depth >= 24).then_some((image.data, cw.into(), ch.into())))
    }

    fn raise(&self, w: Window) -> Res<()> {
        const FROM_THE_PERSON: u32 = 2;
        let data = [FROM_THE_PERSON, x11rb::CURRENT_TIME, 0, 0, 0];
        let ask = ClientMessageEvent::new(32, w, self.active, data);
        let to = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        self.x.send_event(false, self.root, to, ask)?.check()?;
        let up = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
        self.x.configure_window(w, &up)?.check()?;
        Ok(())
    }
}

/// Runs `f` on the connection to the X server, opened when it is needed. `None`: there is none.
fn with<T>(f: impl FnOnce(&mut Screen) -> Res<T>) -> Option<T> {
    let mut g = SCREEN.lock().unwrap_or_else(PoisonError::into_inner);
    if g.is_none() {
        *g = Screen::open();
    }
    match f(g.as_mut()?) {
        Ok(v) => Some(v),
        // one window that just closed
        Err(ReplyOrIdError::X11Error(_)) => None,
        Err(e) => {
            log::warn!("wall: lost the X server: {e}");
            *g = None;
            None
        }
    }
}

/// The window of each client that has one X11 can show, the front one first: (client, window).
fn windows(s: &Screen, all: &[(u32, String)]) -> Res<Vec<(u32, Window)>> {
    let mut out: Vec<(u32, Window)> = vec![];
    for (w, pid) in s.windows()? {
        let Some(c) = l::client_of(pid, all) else {
            continue;
        };
        if out.iter().all(|o| o.0 != c) {
            out.push((c, w));
        }
    }
    Ok(out)
}

pub fn clients() -> Vec<Seen> {
    let all = l::running();
    if all.is_empty() {
        return vec![];
    }
    let wins = with(|s| {
        s.seen = windows(s, &all)?;
        let see = |&(c, w): &(u32, Window)| {
            let (w, h) = (s.size(w).ok()?, s.visible(w).ok()?);
            Some((c, w, h))
        };
        Ok(s.seen.iter().filter_map(see).collect::<Vec<_>>())
    })
    .unwrap_or_default();
    let front = wins.iter().find(|w| w.2).map(|w| w.0);
    l::one_each(&all)
        .into_iter()
        .map(|(pid, tracker)| {
            let w = wins.iter().find(|w| w.0 == pid);
            Seen {
                pid,
                tracker: (!tracker.is_empty()).then_some(tracker),
                size: w.map_or((0, 0), |w| (w.1 .0.into(), w.1 .1.into())),
                front: front == Some(pid),
                quiet: false,
                picture: false,
                blind: match w {
                    None => Some("wayland"),
                    Some(w) => (!w.2).then_some("away"),
                },
            }
        })
        .collect()
}

pub fn frame(pid: u32, width: u32) -> Option<Vec<u8>> {
    // `clients` looks for the windows once a second: not again for every picture, that reads
    // every process of the computer
    let (px, w, h) = with(|s| {
        let at = s.seen.iter().find(|w| w.0 == pid).map(|w| w.1);
        at.map_or(Ok(None), |w| s.picture(w))
    })??;
    super::jpeg(px, w, h, width)
}

/// Closing the connection also ends the redirects.
pub fn stop() {
    *SCREEN.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

pub fn note() -> Option<&'static str> {
    None
}

pub fn allow() {}

pub fn front(pid: u32) -> CmdResult<()> {
    let all = l::running();
    let at = with(|s| Ok(windows(s, &all)?.into_iter().find(|w| w.0 == pid)))
        .flatten()
        .ok_or(
            "This window runs on Wayland, where no program may bring another one to the front.",
        )?;
    with(|s| s.raise(at.1)).ok_or_else(|| super::GONE.into())
}
