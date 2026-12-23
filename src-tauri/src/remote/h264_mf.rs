//! Windows: Media Foundation H.264 encoder MFTs. Hardware first (one path for NVIDIA NVENC,
//! AMD AMF and Intel Quick Sync, whichever GPUs are in the machine; NVIDIA, then AMD, then
//! Intel), then Microsoft's software MFT that ships with Windows. Hardware MFTs are
//! asynchronous (they ask for input and announce output through events); the software one is
//! synchronous. Low latency, CBR, no B-frames, no periodic keyframes, live bitrate changes.
//!
//! ponytail: frames reach the encoder as CPU NV12 (converted here from the captured RGBA).
//! Zero copy (the DXGI duplication texture through an `IMFDXGIDeviceManager` and a D3D11 video
//! processor for BGRA to NV12) is the upgrade if conversion and upload show up in `enc`.

use image::RgbaImage;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr::null_mut;
use std::sync::{Condvar, LazyLock, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use windows::core::{Interface, GUID, PWSTR};
use windows::Win32::Foundation::VARIANT_TRUE;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};
use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_UI4};

type R<T> = windows::core::Result<T>;

/// COM on this thread and Media Foundation in the process (both kept for the process's life).
fn init() -> bool {
    // SAFETY: plain initialisation calls; an already initialised thread just says so
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    static STARTED: OnceLock<bool> = OnceLock::new();
    // SAFETY: as above; never shut down (sessions come and go)
    *STARTED.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.is_ok())
}

fn attr_str(a: &IMFAttributes, key: &GUID) -> Option<String> {
    let (mut p, mut n) = (PWSTR::null(), 0u32);
    // SAFETY: the string is ours to free once copied
    unsafe {
        a.GetAllocatedString(key, &mut p, &mut n).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

/// An encoder MFT that takes NV12 and makes H.264: (activation, label for `stats`, its own name).
struct Cand {
    /// Unique in the list (two GPUs can have encoders of the same name).
    id: String,
    act: IMFActivate,
    label: String,
    name: String,
}

/// Every H.264 encoder MFT, hardware (NVIDIA, AMD, Intel, others) before software.
fn candidates() -> Vec<Cand> {
    if !init() {
        return Vec::new();
    }
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut all = Vec::new();
    for hw in [true, false] {
        let flags = MFT_ENUM_FLAG_SORTANDFILTER
            | if hw {
                MFT_ENUM_FLAG_HARDWARE
            } else {
                MFT_ENUM_FLAG_SYNCMFT
            };
        let (mut pp, mut n) = (null_mut(), 0u32);
        // SAFETY: MF fills an array of `n` activations that we take and then free
        let mut found: Vec<Cand> = unsafe {
            if MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                flags,
                Some(&input),
                Some(&output),
                &mut pp,
                &mut n,
            )
            .is_err()
                || pp.is_null()
            {
                continue;
            }
            let list = std::slice::from_raw_parts_mut(pp, n as usize);
            let found = list
                .iter_mut()
                .filter_map(Option::take)
                .map(|act| {
                    let name = attr_str(&act, &MFT_FRIENDLY_NAME_Attribute).unwrap_or_default();
                    let vendor =
                        attr_str(&act, &MFT_ENUM_HARDWARE_VENDOR_ID_Attribute).unwrap_or_default();
                    let label = match (hw, vendor.to_ascii_uppercase().as_str()) {
                        (false, _) => "software MF".to_owned(),
                        (_, "VEN_10DE") => "NVENC via MF".to_owned(),
                        (_, "VEN_1002" | "VEN_1022") => "AMD AMF via MF".to_owned(),
                        (_, "VEN_8086") => "Intel Quick Sync via MF".to_owned(),
                        _ => format!("{name} via MF"),
                    };
                    Cand {
                        id: String::new(),
                        act,
                        label,
                        name,
                    }
                })
                .collect();
            CoTaskMemFree(Some(pp as *const c_void));
            found
        };
        // the discrete NVIDIA card before an AMD or Intel iGPU (stable: MF's order otherwise)
        found.sort_by_key(|c| {
            ["NVENC", "AMD", "Intel"]
                .iter()
                .position(|v| c.label.starts_with(v))
                .unwrap_or(3)
        });
        all.extend(found);
    }
    for (i, c) in all.iter_mut().enumerate() {
        c.id = format!("{i}:{}", c.name);
    }
    all
}

pub fn encoders() -> Vec<String> {
    candidates()
        .into_iter()
        .map(|c| format!("{} ({})", c.label, c.name))
        .collect()
}

fn var_u4(v: u32) -> VARIANT {
    let mut x = VARIANT::default();
    // SAFETY: plain fields of a zeroed VARIANT
    unsafe {
        let x = &mut *x.Anonymous.Anonymous;
        x.vt = VT_UI4;
        x.Anonymous.ulVal = v;
    }
    x
}

fn var_true() -> VARIANT {
    let mut x = VARIANT::default();
    // SAFETY: plain fields of a zeroed VARIANT
    unsafe {
        let x = &mut *x.Anonymous.Anonymous;
        x.vt = VT_BOOL;
        x.Anonymous.boolVal = VARIANT_TRUE;
    }
    x
}

pub struct Enc {
    t: IMFTransform,
    act: IMFActivate,
    codec: Option<ICodecAPI>,
    /// Hardware MFTs are asynchronous: their events say when they want input or have output.
    events: Option<IMFMediaEventGenerator>,
    /// Input the async MFT asked for and has not had yet.
    need: u32,
    /// Frames in that have not come out yet.
    held: u32,
    /// Which candidate this is (`State::bad`).
    id: String,
    /// The MFT allocates its output samples (else `out_size` bytes each).
    provides: bool,
    out_size: u32,
    /// Reused output sample/buffer when `!provides` (avoids 3-12 MB COM churn every call).
    out_sample: Option<(IMFSample, IMFMediaBuffer)>,
    label: String,
    w: u32,
    h: u32,
    fps: u32,
    t0: Instant,
}

impl Drop for Enc {
    fn drop(&mut self) {
        // SAFETY: plain calls on live objects; errors do not matter any more
        unsafe {
            let _ = self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self.act.ShutdownObject();
        }
    }
}

impl Enc {
    /// The first encoder that opens, leaving out `skip` (failed this session).
    pub fn new(w: u32, h: u32, kbps: u32, fps: u32, skip: &[String]) -> Result<Enc, String> {
        let mut why = Vec::new();
        for c in candidates().iter().filter(|c| !skip.contains(&c.id)) {
            match Enc::open(c, w, h, kbps, fps) {
                Ok(e) => return Ok(e),
                Err(e) => why.push(format!("{}: {e}", c.name)),
            }
        }
        if why.is_empty() {
            why.push("none installed or all failed".into());
        }
        Err(format!("no H.264 encoder MFT started ({})", why.join("; ")))
    }

    fn open(c: &Cand, w: u32, h: u32, kbps: u32, fps: u32) -> R<Enc> {
        // SAFETY: Media Foundation calls on objects created here, on this thread
        unsafe {
            let t: IMFTransform = c.act.ActivateObject()?;
            // Construct `Enc` right after ActivateObject so any `?` below runs Drop::ShutdownObject.
            let mut e = Enc {
                codec: t.cast().ok(),
                t,
                act: c.act.clone(),
                events: None,
                need: 0,
                held: 0,
                id: c.id.clone(),
                provides: false,
                out_size: 0,
                out_sample: None,
                label: c.label.clone(),
                w,
                h,
                fps,
                t0: Instant::now(),
            };
            let attrs = e.t.GetAttributes().ok();
            let is_async = attrs
                .as_ref()
                .and_then(|a| a.GetUINT32(&MF_TRANSFORM_ASYNC).ok())
                == Some(1);
            if let Some(a) = attrs.as_ref().filter(|_| is_async) {
                a.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            }
            e.settings(kbps);
            let size = (u64::from(w) << 32) | u64::from(h);
            let rate = (u64::from(fps) << 32) | 1;
            let mut set = Err(windows::core::Error::empty());
            // baseline where the encoder has it; main has no B-frames either (count set to 0)
            for profile in [eAVEncH264VProfile_Base, eAVEncH264VProfile_Main] {
                let o = MFCreateMediaType()?;
                o.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                o.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
                o.SetUINT32(&MF_MT_AVG_BITRATE, kbps.saturating_mul(1000))?;
                o.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
                o.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
                o.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
                o.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                o.SetUINT32(&MF_MT_MPEG2_PROFILE, profile.0 as u32)?;
                set = e.t.SetOutputType(0, &o, 0);
                if set.is_ok() {
                    break;
                }
            }
            set?;
            let i = MFCreateMediaType()?;
            i.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            i.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            i.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
            i.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
            i.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
            i.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            i.SetUINT32(&MF_MT_DEFAULT_STRIDE, w)?;
            i.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            i.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            e.t.SetInputType(0, &i, 0)?;
            // some encoders only take these once the types are set
            e.settings(kbps);
            let info = e.t.GetOutputStreamInfo(0)?;
            e.provides = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
            e.out_size = info.cbSize.max(w * h * 3 / 2);
            e.t.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            e.t.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            if is_async {
                e.events = Some(e.t.cast()?);
            }
            Ok(e)
        }
    }

    /// Low latency, CBR at `kbps`, no B-frames, keyframes only when asked. Best effort: an
    /// encoder that refuses one keeps its default.
    fn settings(&self, kbps: u32) {
        let Some(c) = &self.codec else { return };
        let set: [(&GUID, VARIANT); 5] = [
            (&CODECAPI_AVLowLatencyMode, var_true()),
            (
                &CODECAPI_AVEncCommonRateControlMode,
                var_u4(eAVEncCommonRateControlMode_CBR.0 as u32),
            ),
            (
                &CODECAPI_AVEncCommonMeanBitRate,
                var_u4(kbps.saturating_mul(1000)),
            ),
            (&CODECAPI_AVEncMPVDefaultBPictureCount, var_u4(0)),
            (&CODECAPI_AVEncMPVGOPSize, var_u4(u32::MAX)),
        ];
        for (k, v) in &set {
            // SAFETY: a live ICodecAPI and VARIANTs that outlive the call
            if let Err(e) = unsafe { c.SetValue(*k, v) } {
                log::debug!("remote: {} refused a setting: {e}", self.label);
            }
        }
    }

    pub fn name(&self) -> &str {
        &self.label
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn set_kbps(&mut self, kbps: u32) -> bool {
        let Some(c) = &self.codec else { return false };
        // SAFETY: as in `settings`
        unsafe {
            c.SetValue(
                &CODECAPI_AVEncCommonMeanBitRate,
                &var_u4(kbps.saturating_mul(1000)),
            )
        }
        .is_ok()
    }

    /// The next event of an async MFT, waiting at most `wait` (`None`: none came).
    fn event(&self, wait: Duration) -> R<Option<u32>> {
        let Some(ev) = &self.events else {
            return Ok(None);
        };
        let start = Instant::now();
        let until = start + wait;
        loop {
            // SAFETY: a live event generator
            match unsafe { ev.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(e) => {
                    // SAFETY: a live event
                    let (t, st) = unsafe { (e.GetType()?, e.GetStatus()?) };
                    if t == MEError.0 as u32 || st.is_err() {
                        return Err(st.into());
                    }
                    return Ok(Some(t));
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    let now = Instant::now();
                    if now >= until {
                        return Ok(None);
                    }
                    // Hardware MFTs often deliver output in <0.5 ms; brief yield before sleeping
                    // avoids even a 1 ms sleep when the GPU finishes right away.
                    if now.saturating_duration_since(start) < Duration::from_micros(500) {
                        std::thread::yield_now();
                    } else {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// One encoded access unit, `None` when the MFT has nothing (more) right now.
    fn pull(&mut self) -> R<Option<Vec<u8>>> {
        // a format change renegotiates the output type once, then tries again
        for _ in 0..2 {
            // SAFETY: Media Foundation calls on our own objects; the sample comes back owned
            unsafe {
                let sample = if self.provides {
                    None
                } else {
                    if self.out_sample.is_none() {
                        let buf = MFCreateMemoryBuffer(self.out_size)?;
                        let s = MFCreateSample()?;
                        s.AddBuffer(&buf)?;
                        self.out_sample = Some((s, buf));
                    }
                    let (s, buf) = self.out_sample.as_ref().expect("set above");
                    buf.SetCurrentLength(0)?;
                    Some(s.clone())
                };
                let mut b = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: ManuallyDrop::new(sample),
                    dwStatus: 0,
                    pEvents: ManuallyDrop::new(None),
                }];
                let mut status = 0;
                let r = self.t.ProcessOutput(0, &mut b, &mut status);
                let [b] = b;
                let sample = ManuallyDrop::into_inner(b.pSample);
                drop(ManuallyDrop::into_inner(b.pEvents));
                match r {
                    Ok(()) => {
                        let Some(s) = sample else { return Ok(None) };
                        let buf = s.ConvertToContiguousBuffer()?;
                        let (mut p, mut len) = (null_mut(), 0u32);
                        buf.Lock(&mut p, None, Some(&mut len))?;
                        let v = if len == 0 {
                            Vec::new()
                        } else {
                            std::slice::from_raw_parts(p, len as usize).to_vec()
                        };
                        buf.Unlock()?;
                        return Ok(Some(v));
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        let ty = self.t.GetOutputAvailableType(0, 0)?;
                        self.t.SetOutputType(0, &ty, 0)?;
                        let info = self.t.GetOutputStreamInfo(0)?;
                        self.provides =
                            info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
                        self.out_size = info.cbSize.max(self.w * self.h * 3 / 2);
                        self.out_sample = None;
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(None)
    }

    /// `img` (even size, as the encoder was opened) as NV12 in a sample.
    fn sample(&self, img: &RgbaImage) -> R<IMFSample> {
        let (w, h) = (self.w as usize, self.h as usize);
        let len = w * h * 3 / 2;
        // SAFETY: the locked buffer is `len` bytes long
        unsafe {
            let buf = MFCreateMemoryBuffer(len as u32)?;
            let mut p = null_mut();
            buf.Lock(&mut p, None, None)?;
            let (y, uv) = std::slice::from_raw_parts_mut(p, len).split_at_mut(w * h);
            nv12(img, y, uv);
            buf.Unlock()?;
            buf.SetCurrentLength(len as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            // 100 ns units
            s.SetSampleTime((self.t0.elapsed().as_nanos() / 100) as i64)?;
            s.SetSampleDuration(10_000_000 / i64::from(self.fps.max(1)))?;
            Ok(s)
        }
    }

    pub fn encode(&mut self, img: &RgbaImage) -> Result<Vec<Vec<u8>>, String> {
        self.encode_mf(img).map_err(|e| e.to_string())
    }

    /// The next frame is a keyframe (`false`: this encoder cannot be told).
    pub fn force_key(&mut self) -> bool {
        // SAFETY: as in `settings`
        self.codec.as_ref().is_some_and(|c| unsafe {
            c.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &var_u4(1))
                .is_ok()
        })
    }

    /// SPS and PPS from the output type (for an encoder whose IDRs come without them).
    pub fn params(&self) -> Option<Vec<u8>> {
        // SAFETY: a blob MF owns until we free it
        unsafe {
            let ty = self.t.GetOutputCurrentType(0).ok()?;
            let n = ty.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).ok()?;
            let mut v = vec![0u8; n as usize];
            ty.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut v, None).ok()?;
            Some(v)
        }
    }

    fn encode_mf(&mut self, img: &RgbaImage) -> R<Vec<Vec<u8>>> {
        let sample = self.sample(img)?;
        let mut outs = Vec::new();
        if self.events.is_none() {
            // synchronous (software): in, then everything it has
            // SAFETY: a live MFT and sample
            unsafe { self.t.ProcessInput(0, &sample, 0)? };
            while let Some(au) = self.pull()? {
                outs.push(au);
            }
            return Ok(outs);
        }
        // asynchronous (hardware): input only when asked; output when announced. Waits are
        // short: a session ending (or taken over) never waits long on this thread
        let take = |e: &mut Self, outs: &mut Vec<Vec<u8>>| -> R<()> {
            if let Some(au) = e.pull()? {
                e.held = e.held.saturating_sub(1);
                outs.push(au);
            }
            Ok(())
        };
        while self.need == 0 {
            match self.event(Duration::from_millis(500))? {
                Some(t) if t == METransformNeedInput.0 as u32 => self.need += 1,
                Some(t) if t == METransformHaveOutput.0 as u32 => take(self, &mut outs)?,
                Some(_) => {}
                None => {
                    return Err(windows::core::Error::new(
                        MF_E_NO_EVENTS_AVAILABLE,
                        "the encoder stopped asking for input",
                    ))
                }
            }
        }
        // SAFETY: a live MFT and sample
        unsafe { self.t.ProcessInput(0, &sample, 0)? };
        self.need -= 1;
        self.held += 1;
        // in low-latency mode every frame comes out now: wait until none is held (a slow
        // frame does not leave one behind for good). An encoder that asks for more input
        // while still holding one gets a short grace; the rest comes with the next call.
        let mut until = Instant::now() + Duration::from_millis(200);
        while self.held > 0 {
            // A 1-frame-pipelined hardware MFT already emitted output and is asking for the
            // next input: return now instead of stalling 30 ms waiting for a frame that cannot
            // arrive until the next input is fed.
            if !outs.is_empty() && self.need > 0 {
                break;
            }
            match self.event(until.saturating_duration_since(Instant::now()))? {
                Some(t) if t == METransformHaveOutput.0 as u32 => take(self, &mut outs)?,
                Some(t) if t == METransformNeedInput.0 as u32 => {
                    self.need += 1;
                    if !outs.is_empty() {
                        break;
                    }
                    until = until.min(Instant::now() + Duration::from_millis(30));
                }
                Some(_) => {}
                None => break,
            }
        }
        Ok(outs)
    }
}

/// One band of RGBA -> NV12 (BT.709 limited range). `pair_start..pair_end` are row pairs.
fn nv12_band(px: &[u8], y: &mut [u8], uv: &mut [u8], w: usize, pair_start: usize, pair_end: usize) {
    let row_bytes = w * 4;
    for pair in pair_start..pair_end {
        let row = pair * 2;
        let top = &px[row * row_bytes..][..row_bytes];
        let bot = &px[(row + 1) * row_bytes..][..row_bytes];
        let (yt, yb) = y[row * w..(row + 2) * w].split_at_mut(w);
        let uvr = &mut uv[pair * w..][..w];
        for ((t2, b2), ((yt2, yb2), uv2)) in top
            .as_chunks::<8>()
            .0
            .iter()
            .zip(bot.as_chunks::<8>().0.iter())
            .zip(
                yt.as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(yb.as_chunks_mut::<2>().0.iter_mut())
                    .zip(uvr.as_chunks_mut::<2>().0.iter_mut()),
            )
        {
            let (r0, g0, b0) = (i32::from(t2[0]), i32::from(t2[1]), i32::from(t2[2]));
            let (r1, g1, b1) = (i32::from(t2[4]), i32::from(t2[5]), i32::from(t2[6]));
            let (r2, g2, b2p) = (i32::from(b2[0]), i32::from(b2[1]), i32::from(b2[2]));
            let (r3, g3, b3) = (i32::from(b2[4]), i32::from(b2[5]), i32::from(b2[6]));
            yt2[0] = (((47 * r0 + 157 * g0 + 16 * b0 + 128) >> 8) + 16) as u8;
            yt2[1] = (((47 * r1 + 157 * g1 + 16 * b1 + 128) >> 8) + 16) as u8;
            yb2[0] = (((47 * r2 + 157 * g2 + 16 * b2p + 128) >> 8) + 16) as u8;
            yb2[1] = (((47 * r3 + 157 * g3 + 16 * b3 + 128) >> 8) + 16) as u8;
            let (r, g, b) = (r0 + r1 + r2 + r3, g0 + g1 + g2 + g3, b0 + b1 + b2p + b3);
            uv2[0] = (((-26 * r - 87 * g + 112 * b + 512) >> 10) + 128).clamp(0, 255) as u8;
            uv2[1] = (((112 * r - 102 * g - 10 * b + 512) >> 10) + 128).clamp(0, 255) as u8;
        }
    }
}

struct Nv12Job {
    gen: u64,
    remaining: usize,
    px: usize,
    px_len: usize,
    y: usize,
    y_len: usize,
    uv: usize,
    uv_len: usize,
    w: usize,
    total_pairs: usize,
    pairs_per_band: usize,
}

struct Nv12Pool {
    call_lock: Mutex<()>,
    bands: usize,
    state: &'static (Mutex<Nv12Job>, Condvar, Condvar),
}

static NV12_POOL: LazyLock<Nv12Pool> = LazyLock::new(|| {
    let most = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(1, 8));
    // threads that really started, plus the caller: `nv12` waits for every one of them
    let mut bands = 1;
    let state: &'static (Mutex<Nv12Job>, Condvar, Condvar) = Box::leak(Box::new((
        Mutex::new(Nv12Job {
            gen: 0,
            remaining: 0,
            px: 0,
            px_len: 0,
            y: 0,
            y_len: 0,
            uv: 0,
            uv_len: 0,
            w: 0,
            total_pairs: 0,
            pairs_per_band: 0,
        }),
        Condvar::new(),
        Condvar::new(),
    )));
    for band in 1..most {
        let started = std::thread::Builder::new()
            .name(format!("remote-nv12-{band}"))
            .spawn(move || {
                let mut seen = 0u64;
                loop {
                    let (px, px_len, y, y_len, uv, uv_len, w, start, end) = {
                        let mut g = state.0.lock().unwrap_or_else(PoisonError::into_inner);
                        while g.gen == seen {
                            g = state.1.wait(g).unwrap_or_else(PoisonError::into_inner);
                        }
                        seen = g.gen;
                        let start = (band * g.pairs_per_band).min(g.total_pairs);
                        let end = ((band + 1) * g.pairs_per_band).min(g.total_pairs);
                        (
                            g.px, g.px_len, g.y, g.y_len, g.uv, g.uv_len, g.w, start, end,
                        )
                    };
                    if start < end {
                        // SAFETY: caller holds `call_lock` and blocks until `remaining == 0`,
                        // so backing slices outlive this work; bands touch disjoint row ranges.
                        let (px_s, y_s, uv_s) = unsafe {
                            (
                                std::slice::from_raw_parts(px as *const u8, px_len),
                                std::slice::from_raw_parts_mut(
                                    (y as *mut u8).add(start * 2 * w),
                                    (end - start) * 2 * w,
                                ),
                                std::slice::from_raw_parts_mut(
                                    (uv as *mut u8).add(start * w),
                                    (end - start) * w,
                                ),
                            )
                        };
                        let _ = (y_len, uv_len);
                        let px_band = &px_s[start * 2 * w * 4..end * 2 * w * 4];
                        nv12_band(px_band, y_s, uv_s, w, 0, end - start);
                    }
                    let mut g = state.0.lock().unwrap_or_else(PoisonError::into_inner);
                    g.remaining -= 1;
                    if g.remaining == 0 {
                        state.2.notify_one();
                    }
                }
            });
        if let Err(e) = started {
            log::warn!("remote: only {bands} video threads: {e}");
            break;
        }
        bands += 1;
    }
    Nv12Pool {
        call_lock: Mutex::new(()),
        bands,
        state,
    }
});

/// RGBA to NV12, BT.709 limited range (what decoders assume for HD without colour info), in
/// horizontal bands on a persistent worker pool (zero per-frame thread creation).
/// `img` has even width and height.
fn nv12(img: &RgbaImage, y: &mut [u8], uv: &mut [u8]) {
    let w = img.width() as usize;
    let total_pairs = img.height() as usize / 2;
    let px = img.as_raw();
    let pool = &*NV12_POOL;
    if pool.bands <= 1 || total_pairs < 64 {
        nv12_band(px, y, uv, w, 0, total_pairs);
        return;
    }
    let _call = pool
        .call_lock
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let pairs_per_band = total_pairs.div_ceil(pool.bands).max(1);
    let workers = pool.bands - 1;
    {
        let mut g = pool.state.0.lock().unwrap_or_else(PoisonError::into_inner);
        g.px = px.as_ptr() as usize;
        g.px_len = px.len();
        g.y = y.as_mut_ptr() as usize;
        g.y_len = y.len();
        g.uv = uv.as_mut_ptr() as usize;
        g.uv_len = uv.len();
        g.w = w;
        g.total_pairs = total_pairs;
        g.pairs_per_band = pairs_per_band;
        g.remaining = workers;
        g.gen += 1;
    }
    pool.state.1.notify_all();
    // Band 0 runs on the calling encoder thread while bands 1..N run on the persistent pool.
    let end0 = pairs_per_band.min(total_pairs);
    nv12_band(
        &px[..end0 * 2 * w * 4],
        &mut y[..end0 * 2 * w],
        &mut uv[..end0 * w],
        w,
        0,
        end0,
    );
    let mut g = pool.state.0.lock().unwrap_or_else(PoisonError::into_inner);
    while g.remaining > 0 {
        g = pool.state.2.wait(g).unwrap_or_else(PoisonError::into_inner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::h264::{nals, sps_info};

    /// Every encoder MFT on this machine that opens also encodes: IDR first (with SPS and
    /// PPS), deltas, an IDR on request. Each on its own, so the fallbacks (another GPU, the
    /// software MFT) are known to work too. Prints each one's SPS (reordering).
    #[test]
    #[ignore = "opens the real video encoders"]
    fn every_mft_encodes() {
        let img = |n: u32| {
            RgbaImage::from_fn(640, 360, |x, y| {
                let v = if (x / 16, y / 16) == (n, 3) { 20 } else { 128 };
                image::Rgba([v, v, v, 255])
            })
        };
        for c in candidates() {
            let mut e = match Enc::open(&c, 640, 360, 6_000, 60) {
                Ok(e) => e,
                Err(err) => {
                    println!(
                        "{} ({}): does not open here, skipped: {err}",
                        c.label, c.name
                    );
                    continue;
                }
            };
            let mut aus = Vec::new();
            for n in 0..8 {
                if n == 4 {
                    assert!(e.force_key(), "{}: no keyframe on request", c.name);
                }
                aus.extend(
                    e.encode_mf(&img(n))
                        .unwrap_or_else(|err| panic!("{}: {err}", c.name)),
                );
            }
            let idr: Vec<bool> = aus.iter().map(|a| nals(a).any(|(t, _)| t == 5)).collect();
            let sps = aus
                .iter()
                .flat_map(|a| nals(a))
                .find(|(t, _)| *t == 7)
                .map(|(_, n)| n.to_vec());
            let sps = sps.or_else(|| {
                e.params()
                    .and_then(|p| nals(&p).find(|(t, _)| *t == 7).map(|(_, n)| n.to_vec()))
            });
            println!(
                "{} ({}): {} of 8 out, IDR at {:?}; SPS: {}",
                c.label,
                c.name,
                aus.len(),
                idr.iter()
                    .enumerate()
                    .filter(|(_, k)| **k)
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>(),
                sps.as_deref().map_or("none".into(), sps_info)
            );
            assert!(aus.len() >= 6, "{}: frames held back", c.name);
            assert!(
                idr[0] && !idr[1] && idr[2..].contains(&true),
                "{}: {idr:?}",
                c.name
            );
            assert!(sps.is_some(), "{}: no SPS", c.name);
        }
    }
}
