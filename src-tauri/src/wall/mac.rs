//! macOS: ScreenCaptureKit (12.3 and newer), one stream per client. The page asks for the
//! pictures; `watch` ends a stream nobody asks for.
//!
//! The framework is opened while RMI runs, not linked: on an older macOS RMI would not start.

use super::Seen;
use crate::commands::CmdResult;
use crate::platform::macos as m;
use block2::{Block, RcBlock};
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol};
use objc2::{define_class, extern_protocol, msg_send, AnyThread, DefinedClass, Encode, Encoding};
use std::collections::HashMap;
use std::ffi::{c_void, CStr};
use std::panic::AssertUnwindSafe;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub const RATE: Option<u32> = Some(FPS as u32);
/// Pictures a second, at most.
const FPS: i32 = 15;
/// A stream without an answer (window closed, macOS ended it) or that nobody asks for.
const DEAD: Duration = Duration::from_secs(5);
const BGRA: u32 = 0x4247_5241;

#[repr(C)]
#[derive(Clone, Copy)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}
// SAFETY: the layout of CoreMedia's CMTime.
unsafe impl Encode for CMTime {
    const ENCODING: Encoding = Encoding::Struct(
        "?",
        &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING],
    );
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFTypeRef;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    fn CMSampleBufferGetImageBuffer(sb: *const c_void) -> *const c_void;
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    fn CVPixelBufferLockBaseAddress(b: *const c_void, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(b: *const c_void, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(b: *const c_void) -> *mut u8;
    fn CVPixelBufferGetBytesPerRow(b: *const c_void) -> usize;
    fn CVPixelBufferGetWidth(b: *const c_void) -> usize;
    fn CVPixelBufferGetHeight(b: *const c_void) -> usize;
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a stream brought since the page asked last.
struct Picture {
    /// BGRA, width, height
    latest: Option<(Vec<u8>, u32, u32)>,
    heard: Instant,
    asked: Instant,
}

// only its name counts: ScreenCaptureKit looks for it
extern_protocol!(
    #[allow(clippy::missing_safety_doc)]
    unsafe trait SCStreamOutput: NSObjectProtocol {}
);

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and this one has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "RmiWallOutput"]
    #[ivars = Arc<Mutex<Picture>>]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}
    unsafe impl SCStreamOutput for Output {}

    impl Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn arrived(&self, _stream: &AnyObject, sample: *const c_void, _kind: isize) {
            // SAFETY: a live sample buffer for the length of this call.
            let new = unsafe { pixels(CMSampleBufferGetImageBuffer(sample)) };
            let mut p = lock(self.ivars());
            p.heard = Instant::now();
            p.latest = new.or(p.latest.take());
        }
    }
);

impl Output {
    fn new(p: Arc<Mutex<Picture>>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(p);
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }
}

/// A copy of the picture in `b`. `None`: a frame that says "nothing new".
///
/// SAFETY: `b` is null or a live CVPixelBuffer.
unsafe fn pixels(b: *const c_void) -> Option<(Vec<u8>, u32, u32)> {
    const READ_ONLY: u64 = 1;
    if b.is_null() || CVPixelBufferLockBaseAddress(b, READ_ONLY) != 0 {
        return None;
    }
    let (at, row) = (
        CVPixelBufferGetBaseAddress(b),
        CVPixelBufferGetBytesPerRow(b),
    );
    let (w, h) = (CVPixelBufferGetWidth(b), CVPixelBufferGetHeight(b));
    let out = (!at.is_null() && row >= w * 4).then(|| {
        let mut v = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            v.extend_from_slice(std::slice::from_raw_parts(at.add(y * row), w * 4));
        }
        (v, w as u32, h as u32)
    });
    CVPixelBufferUnlockBaseAddress(b, READ_ONLY);
    out
}

/// An object that goes from one thread to another.
struct Sent(Retained<AnyObject>);
// SAFETY: only used for ScreenCaptureKit objects, which may be used from any thread.
unsafe impl Send for Sent {}

struct Stream {
    stream: Sent,
    /// The stream keeps no reference to it.
    output: Retained<Output>,
    picture: Arc<Mutex<Picture>>,
    width: u32,
    /// The window it was made for: number and size.
    of: (u32, (u32, u32)),
}
// SAFETY: as `Sent`; `Output` holds nothing but an `Arc<Mutex>`.
unsafe impl Send for Stream {}

impl Drop for Stream {
    fn drop(&mut self) {
        // a picture may be on its way into the output on another thread: both stay until macOS
        // says that it is done
        let hold = (self.stream.0.clone(), self.output.clone());
        let done = RcBlock::new(move |_err: *mut AnyObject| {
            let _still_there = &hold;
        });
        // SAFETY: a live SCStream; ending one that already ended is only an error for the handler.
        unsafe { msg_send![&*self.stream.0, stopCaptureWithCompletionHandler: &*done] }
    }
}

#[derive(Default)]
struct Wall {
    /// By the client's pid.
    streams: HashMap<u32, Stream>,
    /// `watch` runs.
    watched: bool,
}

static WALL: LazyLock<Mutex<Wall>> = LazyLock::new(Default::default);

/// Ends the streams nobody asks for: a page that is hidden or gone may not say so, and macOS
/// shows its recording sign as long as one runs. Not from `arrived`: a window that is minimized or
/// stands still brings nothing. Its thread ends with the last stream.
fn watch() {
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(1));
        let mut wall = lock(&WALL);
        let unasked = |s: &Stream| lock(&s.picture).asked.elapsed() > DEAD;
        let old: Vec<_> = wall.streams.extract_if(|_, s| unasked(s)).collect();
        wall.watched = !wall.streams.is_empty();
        let more = wall.watched;
        drop(wall);
        drop(old); // out of the lock: ending a stream may wait for its queue
        if !more {
            return;
        }
    });
}

/// A class of ScreenCaptureKit. `None`: this macOS is older.
fn class(name: &CStr) -> Option<&'static AnyClass> {
    static OPEN: std::sync::Once = std::sync::Once::new();
    let path = c"/System/Library/Frameworks/ScreenCaptureKit.framework/ScreenCaptureKit";
    // SAFETY: a framework of the system; stays open.
    OPEN.call_once(|| unsafe {
        libc::dlopen(path.as_ptr(), libc::RTLD_LAZY);
    });
    AnyClass::get(name)
}

/// Every window at the last look, by its number.
static KNOWN: Mutex<Vec<(u32, Sent)>> = Mutex::new(vec![]);

/// ScreenCaptureKit's name for window `id`. macOS takes its time for the list, so one list serves
/// every window on it: ids are never used twice.
fn shareable(id: u32) -> Option<Retained<AnyObject>> {
    let mut known = lock(&KNOWN);
    if !known.iter().any(|w| w.0 == id) {
        *known = every_window()?;
    }
    let w = known.iter().find(|w| w.0 == id);
    w.map(|w| w.1 .0.clone())
}

fn every_window() -> Option<Vec<(u32, Sent)>> {
    let (tx, rx) = mpsc::channel();
    let done = RcBlock::new(move |content: *mut AnyObject, _err: *mut AnyObject| {
        // SAFETY: SCShareableContent or nil; its windows are an NSArray of SCWindow.
        let all = unsafe {
            content.as_ref().map(|c| {
                let all: Retained<AnyObject> = msg_send![c, windows];
                let n: usize = msg_send![&*all, count];
                (0..n)
                    .map(|i| {
                        let w: Retained<AnyObject> = msg_send![&*all, objectAtIndex: i];
                        (msg_send![&*w, windowID], Sent(w))
                    })
                    .collect::<Vec<(u32, Sent)>>()
            })
        };
        let _ = tx.send(all);
    });
    let c = class(c"SCShareableContent")?;
    // SAFETY: the signature Apple documents; the block is copied.
    unsafe {
        let _: () = msg_send![
            c,
            getShareableContentExcludingDesktopWindows: true,
            onScreenWindowsOnly: false,
            completionHandler: &*done,
        ];
    }
    rx.recv_timeout(Duration::from_secs(3)).ok()?
}

fn start(at: &Window, width: u32) -> Option<Stream> {
    let window = shareable(at.id)?;
    let height = (width as f64 * at.size.1 as f64 / at.size.0.max(1) as f64).max(1.0);
    let now = Instant::now();
    let picture = Arc::new(Mutex::new(Picture {
        latest: None,
        heard: now,
        asked: now,
    }));
    let output = Output::new(picture.clone());
    let every = CMTime {
        value: 1,
        timescale: FPS,
        flags: 1, // valid
        epoch: 0,
    };
    // SAFETY: the signatures Apple documents, on objects made here.
    let stream = unsafe {
        let f: Allocated<AnyObject> = msg_send![class(c"SCContentFilter")?, alloc];
        let f: Option<Retained<AnyObject>> =
            msg_send![f, initWithDesktopIndependentWindow: &*window];
        let c: Retained<AnyObject> = msg_send![class(c"SCStreamConfiguration")?, new];
        let _: () = msg_send![&*c, setWidth: width as usize];
        let _: () = msg_send![&*c, setHeight: height as usize];
        let _: () = msg_send![&*c, setMinimumFrameInterval: every];
        let _: () = msg_send![&*c, setPixelFormat: BGRA];
        let _: () = msg_send![&*c, setShowsCursor: false];
        let s: Allocated<AnyObject> = msg_send![class(c"SCStream")?, alloc];
        let s: Option<Retained<AnyObject>> = msg_send![
            s,
            initWithFilter: &*f?,
            configuration: &*c,
            delegate: null::<AnyObject>(),
        ];
        let s = s?;
        let ok: bool = msg_send![
            &*s,
            addStreamOutput: &*output,
            type: 0isize, // the screen, no sound
            sampleHandlerQueue: null::<AnyObject>(),
            error: null_mut::<*mut AnyObject>(),
        ];
        if !ok {
            return None;
        }
        let none: Option<&Block<dyn Fn(*mut AnyObject)>> = None;
        let _: () = msg_send![&*s, startCaptureWithCompletionHandler: none];
        s
    };
    Some(Stream {
        stream: Sent(stream),
        output,
        picture,
        width,
        of: (at.id, at.size),
    })
}

pub fn frame(pid: u32, width: u32) -> Option<Vec<u8>> {
    // SAFETY: no arguments, reads the permission.
    if !unsafe { CGPreflightScreenCaptureAccess() } {
        return None; // starting a stream would make macOS ask
    }
    let picture = {
        let mut wall = lock(&WALL);
        let fits = |s: &Stream| s.width == width && lock(&s.picture).heard.elapsed() < DEAD;
        if !wall.streams.get(&pid).is_some_and(fits) {
            wall.streams.remove(&pid);
            let at = m::is_player(pid).then(|| windows(EVERY).into_iter().find(|w| w.pid == pid));
            let at = at??;
            // an error macOS throws would end RMI
            let new = objc2::exception::catch(AssertUnwindSafe(|| start(&at, width)));
            if let Err(e) = &new {
                log::debug!("wall: no picture: {e:?}");
            }
            wall.streams.insert(pid, new.ok()??);
            if !std::mem::replace(&mut wall.watched, true) {
                watch();
            }
        }
        wall.streams.get(&pid)?.picture.clone()
    };
    let new = {
        let mut p = lock(&picture);
        p.asked = Instant::now();
        p.latest.take()
    };
    let (px, w, h) = new?;
    super::jpeg(px, w, h, width)
}

pub fn stop() {
    // out of the lock: ending a stream may wait for its queue
    let all = std::mem::take(&mut lock(&WALL).streams);
    drop(all);
}

struct Window {
    pid: u32,
    id: u32,
    size: (u32, u32),
    on_screen: bool,
}

const EVERY: u32 = 1 << 4; // but the desktop
/// Only this list is front to back.
const ON_SCREEN: u32 = EVERY | 1;

/// The biggest window of every app. Needs no permission.
fn windows(which: u32) -> Vec<Window> {
    // SAFETY: an owned CFArray of dictionaries, or null.
    let list = unsafe { CGWindowListCopyWindowInfo(which, 0) };
    if list.is_null() {
        return vec![];
    }
    // SAFETY: as above.
    let list: CFArray<CFDictionary<CFString, CFType>> =
        unsafe { CFArray::wrap_under_create_rule(list.cast()) };
    let num = |v: CFType| v.downcast::<CFNumber>()?.to_f64();
    let mut out: Vec<Window> = vec![];
    for d in list.iter() {
        let get = |k: &'static str| {
            d.find(CFString::from_static_string(k))
                .map(|v| (*v).clone())
        };
        let int = |k| get(k).and_then(num);
        if int("kCGWindowLayer") != Some(0.0) {
            continue;
        }
        let (Some(pid), Some(id)) = (int("kCGWindowOwnerPID"), int("kCGWindowNumber")) else {
            continue;
        };
        let side = |k: &'static str| {
            let b = get("kCGWindowBounds")?.downcast::<CFDictionary>()?;
            // SAFETY: a dictionary of numbers under string keys.
            let b: CFDictionary<CFString, CFType> =
                unsafe { CFDictionary::wrap_under_get_rule(b.as_concrete_TypeRef()) };
            let v = b
                .find(CFString::from_static_string(k))
                .map(|v| (*v).clone());
            v.and_then(num)
        };
        let w = Window {
            pid: pid as u32,
            id: id as u32,
            size: (
                side("Width").unwrap_or(0.0) as u32,
                side("Height").unwrap_or(0.0) as u32,
            ),
            on_screen: get("kCGWindowIsOnscreen").is_some(),
        };
        let area = |w: &Window| (w.on_screen, w.size.0 * w.size.1);
        match out.iter_mut().find(|o| o.pid == w.pid) {
            None => out.push(w),
            Some(o) if area(&w) > area(o) => *o = w,
            Some(_) => {}
        }
    }
    out
}

pub fn clients() -> Vec<Seen> {
    let all = m::trackers();
    let wins = windows(EVERY);
    // The client is gone, or its window has another size, or is another one: a stream keeps the
    // shape it began with. The page's next question starts a new one.
    let same = |s: &Stream| wins.iter().any(|w| (w.id, w.size) == s.of);
    let old: Vec<_> = lock(&WALL)
        .streams
        .extract_if(|pid, s| !all.iter().any(|p| p.0 == *pid) || !same(s))
        .collect();
    lock(&KNOWN).retain(|w| old.iter().all(|(_, s)| s.of.0 != w.0));
    drop(old);
    let is = |w: &Window| all.iter().any(|p| p.0 == w.pid);
    let front = windows(ON_SCREEN).into_iter().find(is).map(|w| w.pid);
    all.iter()
        .map(|(pid, tracker)| {
            let w = wins.iter().find(|w| w.pid == *pid);
            Seen {
                pid: *pid,
                tracker: tracker.clone(),
                size: w.map_or((0, 0), |w| w.size),
                front: front == Some(*pid),
                quiet: false,
                picture: false,
                blind: (!w.is_some_and(|w| w.on_screen)).then_some("away"),
            }
        })
        .collect()
}

pub fn note() -> Option<&'static str> {
    if class(c"SCStream").is_none() {
        return Some("old");
    }
    // SAFETY: no arguments, reads the permission.
    (!unsafe { CGPreflightScreenCaptureAccess() }).then_some("permission")
}

/// macOS asks once; after that only its own settings can change the answer.
pub fn allow() {
    static ASKED: AtomicBool = AtomicBool::new(false);
    if ASKED.swap(true, Ordering::Relaxed) {
        let pane = "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";
        if let Err(e) = std::process::Command::new("open").arg(pane).spawn() {
            log::warn!("wall: the settings did not open: {e}");
        }
    } else {
        // SAFETY: no arguments.
        unsafe { CGRequestScreenCaptureAccess() };
    }
}

pub fn front(pid: u32) -> CmdResult<()> {
    if !m::is_player(pid) {
        return Err(super::GONE.into());
    }
    if m::ax::trusted(false) {
        for w in m::ax::windows(pid).iter().filter(|w| m::ax::minimized(w)) {
            m::ax::set_minimized(w, false);
        }
    }
    const ALL_WINDOWS: usize = 1;
    // SAFETY: AppKit is part of every Tauri app; the signatures Apple documents.
    let ok = unsafe {
        let app: Option<Retained<AnyObject>> = AnyClass::get(c"NSRunningApplication")
            .and_then(|c| msg_send![c, runningApplicationWithProcessIdentifier: pid as i32]);
        app.is_some_and(|a| msg_send![&*a, activateWithOptions: ALL_WINDOWS])
    };
    if ok || m::ax::activate(pid) {
        Ok(())
    } else {
        Err(super::GONE.into())
    }
}
