//! The pictures of the wall on Windows. Windows Graphics Capture hands over each client's window
//! as it is drawn, also when other windows cover it, and one DirectComposition layer behind RMI's
//! web page shows them where the page leaves a hole. All of it stays on the graphics card.
//!
//! Measured with six 1000x600 clients at 30 pictures a second: 2.7 % of one processor core and
//! 0.7 % of the graphics card. DWM thumbnails cost nothing, but always lie on top of the page:
//! no name on a picture, and menus open under them.

use super::Tile;
use std::mem::ManuallyDrop;
use std::time::Duration;
use windows::core::{factory, Interface, Result};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat};
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
    D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Geometry,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_LAYER_PARAMETERS1, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

/// One client's window on its way to the page.
struct Capture {
    pid: u32,
    window: HWND,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    /// The last picture. The frame owns the texture behind the bitmap.
    last: Option<(Direct3D11CaptureFrame, ID2D1Bitmap1)>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.last = None;
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

pub struct Scene {
    page: HWND,
    size: (u32, u32),
    d3d: ID3D11Device,
    device: IDirect3DDevice,
    draw: ID2D1DeviceContext,
    swap: IDXGISwapChain1,
    captures: Vec<Capture>,
    tiles: Vec<(Tile, ID2D1Geometry)>,
    /// Something else than a new picture changed.
    dirty: bool,
    // kept for as long as the layer shows
    _composer: IDCompositionDevice,
    _target: IDCompositionTarget,
    _layer: IDCompositionVisual,
}

/// Client area in pixels, at least 1x1.
fn client_size(hw: HWND) -> (u32, u32) {
    let mut r = RECT::default();
    // SAFETY: valid out param; a stale window leaves it empty.
    let _ = unsafe { GetClientRect(hw, &mut r) };
    (r.right.max(1) as u32, r.bottom.max(1) as u32)
}

fn bitmap(draw: &ID2D1DeviceContext, s: &IDXGISurface, target: bool) -> Result<ID2D1Bitmap1> {
    let (alpha, options): (_, D2D1_BITMAP_OPTIONS) = if target {
        (
            D2D1_ALPHA_MODE_PREMULTIPLIED,
            D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        )
    } else {
        (D2D1_ALPHA_MODE_IGNORE, D2D1_BITMAP_OPTIONS_NONE)
    };
    let p = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: alpha,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        ..Default::default()
    };
    // SAFETY: a live surface of the same device.
    unsafe { draw.CreateBitmapFromDxgiSurface(s, Some(&p)) }
}

/// Behind a picture that does not fill its tile.
const BLACK: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.02,
    g: 0.02,
    b: 0.025,
    a: 1.0,
};

fn area([left, top, right, bottom]: [f32; 4]) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

/// The biggest `w` x `h` shape inside the tile, in its middle.
pub fn fit(t: &Tile, w: f32, h: f32) -> [f32; 4] {
    let k = (t.w / w.max(1.0)).min(t.h / h.max(1.0));
    let (dw, dh) = (w * k, h * k);
    let (x, y) = (t.x + (t.w - dw) / 2.0, t.y + (t.h - dh) / 2.0);
    [x, y, x + dw, y + dh]
}

impl Capture {
    /// Wakes this thread for every picture, at most one per `every`.
    fn new(device: &IDirect3DDevice, pid: u32, window: HWND, every: Duration) -> Result<Self> {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: a live top-level window (a stale one is an error).
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(window)? };
        let size = item.Size()?;
        let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(device, format, 2, size)?;
        let me = std::thread::current();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            me.unpark();
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(&item)?;
        // Not on every Windows 10: there it keeps the pointer and a yellow edge.
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        let _ = session.SetMinUpdateInterval(every.into());
        session.StartCapture()?;
        Ok(Self {
            pid,
            window,
            pool,
            session,
            size,
            last: None,
        })
    }

    /// Takes the newest picture. False: nothing new.
    fn take(&mut self, device: &IDirect3DDevice, draw: &ID2D1DeviceContext) -> Result<bool> {
        let mut newest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            newest = Some(f);
        }
        let Some(f) = newest else { return Ok(false) };
        let size = f.ContentSize()?;
        let access: IDirect3DDxgiInterfaceAccess = f.Surface()?.cast()?;
        // SAFETY: the frame's own texture.
        let surface: IDXGISurface = unsafe { access.GetInterface()? };
        self.last = Some((f, bitmap(draw, &surface, false)?));
        if size != self.size {
            // the next pictures come in the new size
            self.size = size;
            let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
            self.pool.Recreate(device, format, 2, size)?;
        }
        Ok(true)
    }

    /// The game itself in the picture, without title bar and frame.
    fn inside(&self) -> D2D_RECT_F {
        let (w, h) = (self.size.Width as f32, self.size.Height as f32);
        let all = area([0.0, 0.0, w, h]);
        let Some(f) = crate::platform::windows::visible_frame(self.window.0) else {
            return all;
        };
        let mut p = POINT::default();
        // SAFETY: valid out param; a stale window fails the call.
        if !unsafe { ClientToScreen(self.window, &mut p) }.as_bool() {
            return all;
        }
        let (cw, ch) = client_size(self.window);
        let (x, y) = ((p.x - f[0]).max(0) as f32, (p.y - f[1]).max(0) as f32);
        let r = D2D_RECT_F {
            left: x,
            top: y,
            right: (x + cw as f32).min(w),
            bottom: (y + ch as f32).min(h),
        };
        if r.right - r.left < 8.0 || r.bottom - r.top < 8.0 {
            all
        } else {
            r
        }
    }
}

impl Scene {
    /// A layer behind the web page of window `page`. Needs WinRT on this thread.
    pub fn new(page: HWND) -> Result<Self> {
        let size = client_size(page);
        // SAFETY: plain COM calls, every interface owned by the scene.
        unsafe {
            let mut d3d = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )?;
            let d3d = d3d.ok_or_else(windows::core::Error::empty)?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let device = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            let draw = D2D1CreateDevice(&dxgi, None)?
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let swap = factory.CreateSwapChainForComposition(
                &dxgi,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: size.0,
                    Height: size.1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    ..Default::default()
                },
                None,
            )?;
            let composer: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            // false: behind the child windows, so behind the web page
            let target = composer.CreateTargetForHwnd(page, false)?;
            let layer = composer.CreateVisual()?;
            layer.SetContent(&swap)?;
            target.SetRoot(&layer)?;
            composer.Commit()?;
            Ok(Self {
                page,
                size,
                d3d,
                device,
                draw,
                swap,
                captures: vec![],
                tiles: vec![],
                dirty: true,
                _composer: composer,
                _target: target,
                _layer: layer,
            })
        }
    }

    /// Which clients to show, and where. `every`: time between two pictures of one.
    pub fn set(
        &mut self,
        tiles: Vec<Tile>,
        every: Duration,
        window_of: impl Fn(u32) -> Option<HWND>,
    ) -> Result<()> {
        self.captures
            .retain(|c| tiles.iter().any(|t| t.pid == c.pid) && window_of(c.pid) == Some(c.window));
        for c in &self.captures {
            let _ = c.session.SetMinUpdateInterval(every.into());
        }
        for t in &tiles {
            if self.captures.iter().any(|c| c.pid == t.pid) {
                continue;
            }
            let Some(w) = window_of(t.pid) else { continue };
            match Capture::new(&self.device, t.pid, w, every) {
                Ok(c) => self.captures.push(c),
                Err(e) => log::warn!("wall: no picture of client {}: {e}", t.pid),
            }
        }
        // SAFETY: plain calls on the drawing device of this scene.
        self.tiles = unsafe {
            let shapes = self.draw.GetFactory()?;
            let shaped = tiles.into_iter().map(|t| {
                let shape = shapes.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                    rect: area([t.x, t.y, t.x + t.w, t.y + t.h]),
                    radiusX: t.r,
                    radiusY: t.r,
                })?;
                Ok((t, shape.cast()?))
            });
            shaped.collect::<Result<_>>()?
        };
        self.dirty = true;
        Ok(())
    }

    /// The clients whose picture is on screen.
    pub fn shown(&self) -> Vec<u32> {
        let there = self.captures.iter().filter(|c| c.last.is_some());
        there.map(|c| c.pid).collect()
    }

    /// Puts what is new on screen. False: nothing is.
    pub fn paint(&mut self) -> Result<bool> {
        // a graphics card that went away just sends no more pictures: nothing else fails
        // SAFETY: plain query.
        unsafe { self.d3d.GetDeviceRemovedReason() }?;
        let mut new = std::mem::take(&mut self.dirty);
        let size = client_size(self.page);
        if size != self.size {
            // SAFETY: no buffer of the swap chain is held between two calls.
            unsafe {
                let same = DXGI_FORMAT_UNKNOWN;
                self.swap
                    .ResizeBuffers(0, size.0, size.1, same, DXGI_SWAP_CHAIN_FLAG(0))?;
            }
            self.size = size;
            new = true;
        }
        for c in &mut self.captures {
            new |= c.take(&self.device, &self.draw)?;
        }
        if !new {
            return Ok(false);
        }
        // SAFETY: target and bitmaps belong to this device and live until EndDraw.
        unsafe {
            let back = bitmap(&self.draw, &self.swap.GetBuffer(0)?, true)?;
            self.draw.SetTarget(&back);
            self.draw.BeginDraw();
            self.draw.Clear(None);
            let mut plain = Default::default();
            self.draw.GetTransform(&mut plain);
            for (t, shape) in &self.tiles {
                let c = self.captures.iter().find(|c| c.pid == t.pid);
                let Some((c, (_, picture))) = c.and_then(|c| Some((c, c.last.as_ref()?))) else {
                    continue;
                };
                let from = c.inside();
                let to = fit(t, from.right - from.left, from.bottom - from.top);
                // round corners, and black beside a picture of another shape
                let mut tile = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: area([t.x, t.y, t.x + t.w, t.y + t.h]),
                    geometricMask: ManuallyDrop::new(Some(shape.clone())),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: plain,
                    opacity: 1.0,
                    ..Default::default()
                };
                self.draw.PushLayer(&tile, None);
                ManuallyDrop::drop(&mut tile.geometricMask);
                self.draw.Clear(Some(&BLACK));
                let smooth = D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC;
                self.draw
                    .DrawBitmap(picture, Some(&area(to)), 1.0, smooth, Some(&from), None);
                self.draw.PopLayer();
            }
            let drawn = self.draw.EndDraw(None, None);
            self.draw.SetTarget(None);
            drawn?;
            self.swap.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        Ok(true)
    }
}
