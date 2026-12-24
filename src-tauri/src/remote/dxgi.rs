//! Windows screen capture with DXGI Desktop Duplication: the GPU hands over the desktop
//! picture only when it changed; one copy into a CPU-readable texture per new frame. Kept
//! per capture thread (COM objects are not `Send`) and dropped with it. `None` means "use
//! xcap": no duplication here (RDP, secure desktop, rotated output) or it was just lost.

use image::RgbaImage;
use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{Interface, Result};
use windows::Win32::Foundation::{E_FAIL, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_FLAG, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
    DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

/// After a failed open xcap is used this long before DXGI is tried again, doubling per
/// failure up to `RETRY_MAX` (a session taking over waits briefly for the old one's
/// duplication to go).
const RETRY: Duration = Duration::from_millis(250);
const RETRY_MAX: Duration = Duration::from_secs(5);

struct Dup {
    /// Output's top-left in virtual-desktop pixels (what xcap's `x()`/`y()` report).
    at: (i32, i32),
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    stage: Option<ID3D11Texture2D>,
    img: Option<Arc<RgbaImage>>,
    /// The picture before `img`, written over once nobody holds it any more.
    spare: Option<Arc<RgbaImage>>,
    /// True when `unchanged()` already acquired and swizzled a new frame so the immediate
    /// `grab()` can return `img` with zero second AcquireNextFrame / copy / compare.
    fresh: bool,
}

/// A monitor (top-left) where DXGI last failed to open: when, and the wait before the next
/// try.
type Failed = ((i32, i32), Instant, Duration);

thread_local! {
    static DUPS: RefCell<Vec<Dup>> = const { RefCell::new(Vec::new()) };
    static FAILED: RefCell<Vec<Failed>> = const { RefCell::new(Vec::new()) };
}

/// The monitor whose top-left is `at`, physical pixels; returns `(image, proved_changed)`.
/// If `unchanged()` already acquired a new frame, returns it directly with zero second copy.
pub fn grab(at: (i32, i32)) -> Option<(Arc<RgbaImage>, bool)> {
    DUPS.with_borrow_mut(|dups| {
        let i = match dups.iter().position(|d| d.at == at) {
            Some(i) => i,
            None => {
                let failed = FAILED.with_borrow(|f| f.iter().find(|f| f.0 == at).copied());
                if failed.is_some_and(|(_, t, wait)| t.elapsed() < wait) {
                    return None;
                }
                match open(at) {
                    Ok(d) => {
                        FAILED.with_borrow_mut(|f| f.retain(|f| f.0 != at));
                        dups.push(d);
                        dups.len() - 1
                    }
                    Err(e) => {
                        log::debug!("remote: DXGI capture unavailable, using GDI: {e}");
                        let wait = failed.map_or(RETRY, |f| (f.2 * 2).min(RETRY_MAX));
                        FAILED.with_borrow_mut(|f| {
                            f.retain(|f| f.0 != at);
                            f.push((at, Instant::now(), wait));
                        });
                        return None;
                    }
                }
            }
        };
        if dups[i].fresh {
            dups[i].fresh = false;
            return dups[i].img.clone().map(|img| (img, true));
        }
        let changed = next(dups, i).ok()?;
        dups[i].fresh = false;
        dups[i].img.clone().map(|img| (img, changed))
    })
}

/// Nothing new on the open duplication at `at` since the last `grab`/`unchanged` (also
/// when only the pointer moved): the caller can reuse its last picture without a copy.
/// False when there is no duplication there (xcap in use).
pub fn unchanged(at: (i32, i32)) -> bool {
    DUPS.with_borrow_mut(|dups| {
        let Some(i) = dups.iter().position(|d| d.at == at) else {
            return false;
        };
        if dups[i].fresh {
            return false;
        }
        dups[i].img.is_some() && matches!(next(dups, i), Ok(false))
    })
}

/// Drop duplications for disconnected/repositioned monitors so their D3D11 devices and
/// staging textures are released immediately.
pub fn prune(keep: &[(i32, i32)]) {
    DUPS.with_borrow_mut(|dups| dups.retain(|d| keep.contains(&d.at)));
    FAILED.with_borrow_mut(|f| f.retain(|e| keep.contains(&e.0)));
}

/// `dups[i]` takes in the newest picture (true if there was one); access lost (mode
/// change, desktop switch), device removed, ...: dropped, reopened by the next `grab`.
fn next(dups: &mut Vec<Dup>, i: usize) -> Result<bool> {
    dups[i].frame().inspect_err(|e| {
        log::debug!("remote: DXGI capture lost: {e}");
        dups.swap_remove(i);
    })
}

#[cfg(test)]
pub fn reset() {
    DUPS.with_borrow_mut(Vec::clear);
    FAILED.with_borrow_mut(Vec::clear);
}

fn open(at: (i32, i32)) -> Result<Dup> {
    // SAFETY: plain COM calls; every out pointer is a live local.
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1()?;
        for a in (0..).map_while(|i| f.EnumAdapters1(i).ok()) {
            for o in (0..).map_while(|i| a.EnumOutputs(i).ok()) {
                let d = o.GetDesc()?;
                if (d.DesktopCoordinates.left, d.DesktopCoordinates.top) != at {
                    continue;
                }
                // ponytail: rotated outputs come unrotated from DXGI; xcap handles them
                if d.Rotation != DXGI_MODE_ROTATION_IDENTITY
                    && d.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED
                {
                    return Err(E_FAIL.into());
                }
                let (mut dev, mut ctx) = (None, None);
                D3D11CreateDevice(
                    &a,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_FLAG::default(),
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut dev),
                    None,
                    Some(&mut ctx),
                )?;
                let dev = dev.ok_or(E_FAIL)?;
                let dup = o.cast::<IDXGIOutput1>()?.DuplicateOutput(&dev)?;
                return Ok(Dup {
                    at,
                    dev,
                    ctx: ctx.ok_or(E_FAIL)?,
                    dup,
                    stage: None,
                    img: None,
                    spare: None,
                    fresh: false,
                });
            }
        }
        Err(DXGI_ERROR_NOT_FOUND.into())
    }
}

/// The buffer for the next picture, left in `img`: `img`'s own if nobody else holds it, else
/// the `spare` one (the capture loop keeps the newest picture to compare with, so two take
/// turns), else a new one while the encoder still has both. Never a copy of the pixels.
fn free_buf<'a>(
    img: &'a mut Arc<RgbaImage>,
    spare: &mut Option<Arc<RgbaImage>>,
    w: u32,
    h: u32,
) -> &'a mut RgbaImage {
    if Arc::get_mut(img).is_none() {
        let next = spare
            .take()
            .filter(|s| Arc::strong_count(s) == 1 && s.dimensions() == (w, h))
            .unwrap_or_else(|| Arc::new(RgbaImage::new(w, h)));
        *spare = Some(std::mem::replace(img, next));
    }
    Arc::get_mut(img).expect("only holder")
}

impl Dup {
    /// Copies the newest picture into `img`; false if none came in (or only the pointer
    /// moved). Releases the DXGI frame immediately after GPU CopyResource (before CPU Map/swizzle).
    fn frame(&mut self) -> Result<bool> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res = None;
        // no wait once there is a picture: the capture loop paces itself
        let wait = if self.img.is_some() { 0 } else { 100 };
        // SAFETY: out pointers are live locals.
        match unsafe { self.dup.AcquireNextFrame(wait, &mut info, &mut res) } {
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
            r => r?,
        }
        let staged = self.stage_copy(&info, res);
        // SAFETY: a frame is held (acquired above); drop GPU texture before ReleaseFrame.
        unsafe { self.dup.ReleaseFrame() }?;
        let Some((w, h)) = staged? else {
            return Ok(false);
        };
        self.swizzle_stage(w, h)?;
        self.fresh = true;
        Ok(true)
    }

    fn stage_copy(
        &mut self,
        info: &DXGI_OUTDUPL_FRAME_INFO,
        res: Option<IDXGIResource>,
    ) -> Result<Option<(u32, u32)>> {
        if info.LastPresentTime == 0 && self.img.is_some() {
            return Ok(None); // only the pointer moved
        }
        let tex: ID3D11Texture2D = res.ok_or(E_FAIL)?.cast()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: writes one desc.
        unsafe { tex.GetDesc(&mut desc) };
        let (w, h) = (desc.Width, desc.Height);
        if w == 0 || h == 0 {
            return Err(E_FAIL.into());
        }
        if self.stage.is_none() || self.img.as_ref().is_none_or(|i| i.dimensions() != (w, h)) {
            let sd = D3D11_TEXTURE2D_DESC {
                MipLevels: 1,
                ArraySize: 1,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..desc
            };
            let mut t = None;
            // SAFETY: desc and out pointer are live locals.
            unsafe { self.dev.CreateTexture2D(&sd, None, Some(&mut t)) }?;
            self.stage = Some(t.ok_or(E_FAIL)?);
            self.img = Some(Arc::new(RgbaImage::new(w, h)));
            self.spare = None;
        }
        let Some(stage) = &self.stage else {
            return Err(E_FAIL.into());
        };
        // SAFETY: same-size textures; `tex` drops when this fn returns before `ReleaseFrame`.
        unsafe {
            self.ctx.CopyResource(stage, &tex);
        }
        Ok(Some((w, h)))
    }

    fn swizzle_stage(&mut self, w: u32, h: u32) -> Result<()> {
        let (Some(stage), Some(img_arc)) = (&self.stage, &mut self.img) else {
            return Err(E_FAIL.into());
        };
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: staging texture owned by `self`; unmapped before returning.
        unsafe {
            self.ctx.Map(stage, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        }
        let (pitch, row) = (m.RowPitch as usize, w as usize * 4);
        if m.pData.is_null() || pitch < row {
            // SAFETY: mapped above.
            unsafe { self.ctx.Unmap(stage, 0) };
            return Err(E_FAIL.into());
        }
        let img = free_buf(img_arc, &mut self.spare, w, h);
        // SAFETY: a mapped BGRA texture: `h` rows `pitch` bytes apart, `row` bytes each.
        let src = unsafe {
            std::slice::from_raw_parts(m.pData as *const u8, pitch * (h as usize - 1) + row)
        };
        for (d, s) in img.chunks_exact_mut(row).zip(src.chunks(pitch)) {
            for (d, s) in d
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(s[..row].as_chunks::<4>().0)
            {
                *d = rgba(*s);
            }
        }
        // SAFETY: mapped above.
        unsafe { self.ctx.Unmap(stage, 0) };
        Ok(())
    }
}

/// A BGRA pixel as opaque RGBA. As one number: the compiler makes that three times as fast as
/// byte by byte, and this runs for every pixel of every frame.
fn rgba(bgra: [u8; 4]) -> [u8; 4] {
    let v = u32::from_le_bytes(bgra);
    ((v & 0x00ff_00ff).rotate_left(16) | (v & 0x0000_ff00) | 0xff00_0000).to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn red_and_blue_change_places() {
        assert_eq!(rgba([1, 2, 3, 4]), [3, 2, 1, 255]);
    }

    #[test]
    fn two_buffers_take_turns_and_a_held_one_is_never_written() {
        let mut img = Arc::new(RgbaImage::new(2, 2));
        let mut spare = None;
        let first = Arc::as_ptr(&img);
        // the capture loop holds the newest picture: a second buffer
        let held = img.clone();
        free_buf(&mut img, &mut spare, 2, 2).fill(7);
        assert!(held.iter().all(|&b| b == 0));
        let second = Arc::as_ptr(&img);
        assert_ne!(first, second);
        // it moved on to the second: the first is free again
        drop(held);
        let newest = img.clone();
        free_buf(&mut img, &mut spare, 2, 2).fill(8);
        assert_eq!(Arc::as_ptr(&img), first);
        assert!(newest.iter().all(|&b| b == 7));
        // the encoder still has the older one: a third, neither is touched
        let encoding = img.clone();
        free_buf(&mut img, &mut spare, 2, 2).fill(9);
        assert!(newest.iter().all(|&b| b == 7) && encoding.iter().all(|&b| b == 8));
        // nobody holds it: written in place
        drop((newest, encoding));
        let same = Arc::as_ptr(&img);
        free_buf(&mut img, &mut spare, 2, 2);
        assert_eq!(Arc::as_ptr(&img), same);
    }
}
