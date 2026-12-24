//! The wall: one page with a live picture of every running client. One click brings a client to
//! the front.
//!
//! Windows draws the pictures behind RMI's web page (`scene`); the page only says where. On macOS
//! (`mac`) and Linux (`x11`) the page asks for each picture as a small JPEG and paints it itself.

#[cfg(windows)]
mod park;
#[cfg(windows)]
mod scene;

#[cfg(windows)]
#[path = "win.rs"]
mod sys;
#[cfg(target_os = "macos")]
#[path = "mac.rs"]
mod sys;
#[cfg(target_os = "linux")]
#[path = "x11.rs"]
mod sys;

use crate::commands::{blocking, grid_order, guard, CmdResult, Gen, LOCKED};
use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

#[cfg(target_os = "macos")]
pub use sys::front;
#[cfg(windows)]
pub use sys::{aside, away, bring_back, quit, rescue, seen};

/// Where a client's picture goes, in pixels of RMI's window.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Tile {
    pub pid: u32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Radius of its corners.
    pub r: f32,
}

/// One running client, as the system shows it.
struct Seen {
    pid: u32,
    /// Browser tracker id: whose client it is.
    tracker: Option<String>,
    /// Size of its picture, 0 when it is not known yet.
    size: (u32, u32),
    front: bool,
    quiet: bool,
    picture: bool,
    /// Why it has no picture now: `away` (minimized) or `wayland`.
    blind: Option<&'static str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Client {
    pid: u32,
    account_id: Option<String>,
    width: u32,
    height: u32,
    /// In front of the other clients.
    front: bool,
    /// Quiet AFK has it on low.
    quiet: bool,
    /// Its picture is there (behind the page only).
    picture: bool,
    blind: Option<&'static str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Wall {
    clients: Vec<Client>,
    /// Pictures a second the page may ask for with `wall_frame`. `None`: they lie behind the page,
    /// which leaves holes for them.
    rate: Option<u32>,
    /// Why there are no pictures at all: `permission` (macOS) or `old`.
    note: Option<&'static str>,
}

const GONE: &str = "That window is gone.";

/// BGRA pixels as a JPEG, at most `width` wide.
#[cfg(not(windows))]
fn jpeg(mut px: Vec<u8>, w: u32, h: u32, width: u32) -> Option<Vec<u8>> {
    px.as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|p| p.swap(0, 2));
    let img = image::RgbaImage::from_raw(w, h, px)?;
    // without the two bytes the remote viewer gets in front
    let b = crate::remote::encode(&img, 0, 70, width);
    b.get(2..).filter(|b| !b.is_empty()).map(<[u8]>::to_vec)
}

/// The running clients in the order of the account list, unknown ones last.
fn sorted(seen: Vec<Seen>, ids: &[String], order: &[(String, String)]) -> Vec<Client> {
    let mut all: Vec<(usize, Client)> = seen
        .into_iter()
        .map(|s| {
            let rank = s
                .tracker
                .and_then(|t| order.iter().position(|(o, _)| *o == t))
                .unwrap_or(usize::MAX);
            let c = Client {
                pid: s.pid,
                account_id: ids.get(rank).cloned(),
                width: s.size.0,
                height: s.size.1,
                front: s.front,
                quiet: s.quiet,
                picture: s.picture,
                blind: s.blind,
            };
            (rank, c)
        })
        .collect();
    all.sort_by_key(|(rank, c)| (*rank, c.pid));
    all.into_iter().map(|(_, c)| c).collect()
}

#[tauri::command]
pub async fn wall_list(app: AppHandle) -> CmdResult<Wall> {
    blocking(&app, |st| {
        if guard(&st.vault).is_none() {
            return Err(LOCKED.into());
        }
        let (ids, order, _) = grid_order(st, &[]);
        Ok(Wall {
            clients: sorted(sys::clients(), &ids, &order),
            rate: sys::RATE,
            note: sys::note(),
        })
    })
    .await
}

/// The page is open: which pictures to show, and where. Until `wall_stop`, or a lock. Only for
/// pictures that lie behind the page.
#[tauri::command(async)]
pub fn wall_show(app: AppHandle, st: State<'_, AppState>, tiles: Vec<Tile>) -> CmdResult<()> {
    let gen = Gen::now(&st.lock_gen);
    if guard(&st.vault).is_none() {
        return Err(LOCKED.into());
    }
    #[cfg(windows)]
    sys::show(&app, tiles, gen);
    #[cfg(not(windows))]
    let _ = (app, tiles, gen);
    Ok(())
}

#[tauri::command(async)]
pub fn wall_stop() {
    sys::stop();
}

/// Brings a client to the front.
#[tauri::command]
pub async fn wall_front(app: AppHandle, pid: u32) -> CmdResult<()> {
    blocking(&app, move |st| {
        if guard(&st.vault).is_none() {
            return Err(LOCKED.into());
        }
        sys::front(pid)
    })
    .await
}

/// The newest picture of a client as JPEG, about `width` pixels wide. Empty: nothing new.
#[tauri::command]
pub async fn wall_frame(app: AppHandle, pid: u32, width: u32) -> CmdResult<tauri::ipc::Response> {
    blocking(&app, move |st| {
        if guard(&st.vault).is_none() {
            return Err(LOCKED.into());
        }
        let jpeg = sys::frame(pid, width.clamp(160, 1280));
        Ok(tauri::ipc::Response::new(jpeg.unwrap_or_default()))
    })
    .await
}

/// The person agreed to give RMI the right to see other windows (macOS).
#[tauri::command]
pub async fn wall_allow(app: AppHandle) -> CmdResult<()> {
    blocking(&app, |_| {
        sys::allow();
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clients_come_in_the_order_of_the_account_list() {
        let seen = |pid, t: &str| Seen {
            pid,
            tracker: (!t.is_empty()).then(|| t.to_owned()),
            size: (800, 600),
            front: pid == 7,
            quiet: false,
            picture: true,
            blind: None,
        };
        let ids = ["a".to_owned(), "b".to_owned()];
        let order = [("t1", "Ann"), ("t2", "Bob")].map(|(t, n)| (t.to_owned(), n.to_owned()));
        let got = sorted(
            vec![seen(9, ""), seen(7, "t2"), seen(3, "t9"), seen(8, "t1")],
            &ids,
            &order,
        );
        let got: Vec<_> = got
            .iter()
            .map(|c| (c.pid, c.account_id.as_deref(), c.front))
            .collect();
        let want = [
            (8, Some("a"), false),
            (7, Some("b"), true),
            (3, None, false),
            (9, None, false),
        ];
        assert_eq!(got, want);
    }
}
