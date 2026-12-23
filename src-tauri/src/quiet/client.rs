//! One Roblox client while it is quiet: a small share of the processor, which also means few
//! frames for the graphics card, and no sound. Only the system's own switches: nothing goes
//! into the client, and Roblox's settings file stays as it is.

use std::mem::{size_of, zeroed};
use std::time::Instant;
use windows::core::Interface;
use windows::Win32::Media::Audio::{
    eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume,
    MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows_sys::Win32::Foundation::{
    CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, FILETIME, HANDLE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JobObjectCpuRateControlInformation,
    JobObjectExtendedLimitInformation, OpenJobObjectW, SetInformationJobObject,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
    JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
};
use windows_sys::Win32::System::Threading::{
    GetActiveProcessorCount, GetCurrentProcess, GetProcessTimes, OpenProcess,
    ProcessPowerThrottling, SetProcessInformation, WaitForSingleObject, ALL_PROCESSOR_GROUPS,
    PROCESS_DUP_HANDLE, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SET_QUOTA,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

/// `JOB_OBJECT_SET_ATTRIBUTES`.
const JOB_SET: u32 = 0x0002;

/// Closes a handle once.
pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: an owned handle, closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
}

pub struct Client {
    /// Kept open, so Windows never gives this pid to another program meanwhile.
    process: Handle,
    /// The job that holds the processor cap. Null: no cap here.
    job: Handle,
    pub quiet: bool,
    /// RMI silenced it (and not the person in Windows' mixer).
    pub muted: bool,
    /// Its sound was looked at once.
    pub heard: bool,
    /// Processor seconds so far, and when that was read.
    spent: (f64, Instant),
    /// Cores in use between the last two looks. `None`: seen only once.
    cores: Option<f64>,
}

/// Processor cores a quiet client may use, from what it used at full.
// ponytail: a fixed share; a setting only if a game turns out to need more
fn share(cores: f64) -> f64 {
    (cores * 0.4).clamp(0.2, 1.0)
}

/// `CpuRate` counts in 1/100 % of all processors together.
fn rate(cores: f64, processors: u32) -> u32 {
    (cores / f64::from(processors.max(1)) * 10_000.0).clamp(1.0, 10_000.0) as u32
}

fn job_name(pid: u32) -> Vec<u16> {
    format!("Local\\RMI_quiet_{pid}\0").encode_utf16().collect()
}

/// The programs in `job` share no more than `cores`; `None`: as much as they want.
fn cap(job: HANDLE, cores: Option<f64>) -> bool {
    // SAFETY: a job handle; the struct is plain data, sized as passed.
    unsafe {
        let mut i: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION = zeroed();
        if let Some(c) = cores {
            i.ControlFlags =
                JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP;
            i.Anonymous.CpuRate = rate(c, GetActiveProcessorCount(ALL_PROCESSOR_GROUPS));
        }
        SetInformationJobObject(
            job,
            JobObjectCpuRateControlInformation,
            (&raw const i).cast(),
            size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32,
        ) != 0
    }
}

/// EcoQoS: slow, cool cores for this process. Off: Windows decides again.
fn eco(process: HANDLE, on: bool) {
    let s = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED * u32::from(on),
        StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED * u32::from(on),
    };
    // SAFETY: a process handle with SET_INFORMATION; struct sized as passed.
    unsafe {
        SetProcessInformation(
            process,
            ProcessPowerThrottling,
            (&raw const s).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    };
}

impl Client {
    /// `keeper`: a process that outlives RMI. It gets a copy of the job's handle, so the job
    /// can still be found, and the cap taken off, when RMI died. Without one there is no cap.
    pub fn open(pid: u32, keeper: Option<u32>) -> Option<Self> {
        let rights = PROCESS_QUERY_LIMITED_INFORMATION
            | PROCESS_SET_INFORMATION
            | PROCESS_SET_QUOTA
            | PROCESS_TERMINATE
            | PROCESS_SYNCHRONIZE;
        // SAFETY: plain call; the handle is checked and owned.
        let process = Handle(unsafe { OpenProcess(rights, 0, pid) });
        if process.0.is_null() {
            return None;
        }
        let job = keeper
            .and_then(|k| job_for(process.0, pid, k))
            .unwrap_or(Handle(std::ptr::null_mut()));
        let spent = (spent(process.0)?, Instant::now());
        Some(Self {
            process,
            job,
            quiet: false,
            muted: false,
            heard: false,
            spent,
            cores: None,
        })
    }

    pub fn ended(&self) -> bool {
        // SAFETY: a live handle with SYNCHRONIZE.
        unsafe { WaitForSingleObject(self.process.0, 0) == WAIT_OBJECT_0 }
    }

    /// Notes what it uses while nothing holds it back.
    pub fn look(&mut self) {
        let (Some(now), at) = (spent(self.process.0), Instant::now()) else {
            return;
        };
        let secs = (at - self.spent.1).as_secs_f64();
        if !self.quiet && secs > 0.5 {
            self.cores = Some((now - self.spent.0) / secs);
        }
        self.spent = (now, at);
    }

    /// Quiet, once it is known how much it needs.
    pub fn hush(&mut self) {
        let Some(cores) = self.cores.filter(|_| !self.quiet) else {
            return;
        };
        eco(self.process.0, true);
        if !self.job.0.is_null() && !cap(self.job.0, Some(share(cores))) {
            log::warn!(
                "quiet: no processor cap: {}",
                std::io::Error::last_os_error()
            );
        }
        self.quiet = true;
    }

    /// The plain cap stops a client for up to 0.4 s at a time, which looks broken on the wall.
    /// There it runs in short beats instead. `None`: the plain cap.
    pub fn beat(&self, run: Option<bool>) {
        if self.quiet && !self.job.0.is_null() {
            let plain = self.cores.map_or(1.0, share);
            let cores = run.map_or(Some(plain), |run| (!run).then_some(0.001));
            cap(self.job.0, cores);
        }
    }

    /// Back at full.
    pub fn wake(&mut self) {
        if self.quiet {
            if !self.job.0.is_null() {
                cap(self.job.0, None);
            }
            eco(self.process.0, false);
            self.quiet = false;
            // measured again from here
            self.look();
            self.cores = None;
        }
    }
}

/// The client's job, made or found again. Programs the client starts (its web pages) stay out.
fn job_for(process: HANDLE, pid: u32, keeper: u32) -> Option<Handle> {
    let fail = |what: &str| {
        log::warn!("quiet: {what}: {}", std::io::Error::last_os_error());
        None
    };
    // SAFETY: NUL-terminated name; every handle is checked and closed once; structs sized as
    // passed.
    unsafe {
        let job = Handle(CreateJobObjectW(std::ptr::null(), job_name(pid).as_ptr()));
        if job.0.is_null() {
            return fail("no job");
        }
        let mut inside = 0;
        if IsProcessInJob(process, job.0, &mut inside) != 0 && inside != 0 {
            // from before RMI crashed: full power until it is quiet again
            cap(job.0, None);
            eco(process, false);
            return Some(job);
        }
        let keeper = Handle(OpenProcess(PROCESS_DUP_HANDLE, 0, keeper));
        let mut copy = std::ptr::null_mut();
        if keeper.0.is_null()
            || DuplicateHandle(
                GetCurrentProcess(),
                job.0,
                keeper.0,
                &mut copy,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            ) == 0
        {
            return fail("nobody to keep the job");
        }
        let mut l: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        l.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const l).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if AssignProcessToJobObject(job.0, process) == 0 {
            return fail("the client takes no cap");
        }
        Some(job)
    }
}

/// RMI is gone without a goodbye: take its cap off this client. False: there was none.
pub fn release(pid: u32) -> bool {
    // SAFETY: NUL-terminated name; handles checked and closed by `Handle`.
    unsafe {
        let job = Handle(OpenJobObjectW(JOB_SET, 0, job_name(pid).as_ptr()));
        if job.0.is_null() {
            return false;
        }
        cap(job.0, None);
        let p = Handle(OpenProcess(PROCESS_SET_INFORMATION, 0, pid));
        if !p.0.is_null() {
            eco(p.0, false);
        }
        true
    }
}

/// Processor seconds of a process since its start.
fn spent(process: HANDLE) -> Option<f64> {
    // SAFETY: zeroed FILETIMEs are valid out params.
    unsafe {
        let [mut c, mut e, mut k, mut u]: [FILETIME; 4] = zeroed();
        let secs = |f: &FILETIME| {
            ((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) as f64 / 1e7
        };
        (GetProcessTimes(process, &mut c, &mut e, &mut k, &mut u) != 0).then(|| secs(&k) + secs(&u))
    }
}

/// Every program's sound on every speaker, as (pid, volume). Needs COM on this thread.
pub fn sounds() -> windows::core::Result<Vec<(u32, ISimpleAudioVolume)>> {
    let mut out = vec![];
    // SAFETY: plain COM calls on interfaces owned here.
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let speakers = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..speakers.GetCount()? {
            // one that was just unplugged is skipped
            let list = speakers
                .Item(i)
                .and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
                .and_then(|m| m.GetSessionEnumerator());
            let Ok(list) = list else { continue };
            for j in 0..list.GetCount()? {
                let Ok(s) = list.GetSession(j) else { continue };
                if let Ok(pid) = s
                    .cast::<IAudioSessionControl2>()
                    .and_then(|s| s.GetProcessId())
                {
                    out.push((pid, s.cast()?));
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_client_keeps_part_of_what_it_used() {
        assert_eq!(share(0.0), 0.2, "never starved");
        assert!((share(2.0) - 0.8).abs() < 1e-9);
        assert_eq!(share(9.0), 1.0, "one that was still loading");
        assert_eq!(rate(0.32, 32), 100, "1 % of 32 processors");
        assert_eq!(rate(1.0, 2), 5000);
        assert_eq!(rate(4.0, 2), 10_000);
        assert_eq!(rate(0.0, 64), 1);
    }
}
