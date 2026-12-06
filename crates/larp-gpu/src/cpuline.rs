//! Where the processor's time goes, in every build: every [`EVERY`], a line
//! of the time per frame of the submitting thread's phases (preparing a
//! submission, waiting for the card to run it, copying back what it wrote;
//! `crate::host` `submitting`) and of the processor time per frame of the
//! process's busiest threads (`GetThreadTimes`, each thread's kernel and
//! user time since the line before), by name where a thread has one, the
//! submitting thread marked. A frame of `F` ms with a thread near `F` ms
//! is that thread's limit.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// How often the line is said.
const EVERY: Duration = Duration::from_secs(30);

/// The busiest threads named in the line.
const SHOWN: usize = 8;

/// Microseconds the submitting thread spent in each phase (0 between
/// submissions, 1 preparing, 2 waiting for the card, 3 copying back).
static PHASE_US: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The thread that last changed the submitting phase.
static SUBMITTER: AtomicU32 = AtomicU32::new(0);

/// The submitting thread left phase `previous` after `us` microseconds in it.
pub(crate) fn phase_left(previous: u64, us: u64, thread: u32) {
    // The first change has no start before it (a stretch of the whole run so far).
    if us > 60_000_000 {
        return;
    }
    if let Some(total) = PHASE_US.get(previous as usize) {
        total.fetch_add(us, Relaxed);
    }
    SUBMITTER.store(thread, Relaxed);
}

/// What the line before saw: when, the frame, each phase's total, and each
/// thread's processor time (100 ns units).
struct Before {
    at: Instant,
    frame: u64,
    phases: [u64; 4],
    threads: HashMap<u32, u64>,
    pipelines: [u64; 3],
}

static BEFORE: Mutex<Option<Before>> = Mutex::new(None);

/// The process's threads and the processor time of each (100 ns units).
fn thread_times() -> HashMap<u32, u64> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetThreadTimes, OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
    let mut times = HashMap::new();
    // SAFETY: a snapshot and handles opened and closed here; out structures of ours.
    unsafe {
        let pid = GetCurrentProcessId();
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return times;
        }
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == pid {
                let handle = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, entry.th32ThreadID);
                if !handle.is_null() {
                    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
                    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
                    if GetThreadTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) != 0 {
                        let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
                        times.insert(entry.th32ThreadID, t(kernel) + t(user));
                    }
                    CloseHandle(handle);
                }
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    times
}

/// `LARP_DRIVER_BACKGROUND_CPUS=n`: the runtime's "D3D Background Thread"s
/// (the driver compiling shaders again, 6-10 processors busy at times on
/// a laptop, the frame from 33 to 45-85 ms meanwhile) are held to the
/// last `n` logical processors, so the title's threads keep the rest.
/// Without developer mode the runtime refuses to turn that work off
/// (`SetBackgroundProcessingMode`, `crate::host`). Each such thread is held
/// once, found by name every 5 s.
fn hold_driver_threads() {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcessId, OpenThread, SetThreadAffinityMask, SetThreadPriority, THREAD_PRIORITY_LOWEST,
        THREAD_QUERY_INFORMATION, THREAD_SET_INFORMATION,
    };
    static CPUS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    static HELD: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let cpus = *CPUS.get_or_init(|| {
        std::env::var("LARP_DRIVER_BACKGROUND_CPUS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0)
    });
    if cpus == 0 {
        return;
    }
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        *last = Some(Instant::now());
    }
    // SAFETY: plain queries; a snapshot and handles opened and closed here.
    unsafe {
        let mut info: SYSTEM_INFO = std::mem::zeroed();
        GetSystemInfo(&mut info);
        let all = (info.dwNumberOfProcessors as usize).min(usize::BITS as usize);
        if cpus >= all {
            return;
        }
        let mask: usize = ((1usize << cpus) - 1) << (all - cpus);
        let pid = GetCurrentProcessId();
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return;
        }
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            let id = entry.th32ThreadID;
            if entry.th32OwnerProcessID == pid
                && !held.contains(&id)
                && crate::stall::name_of(id).starts_with("D3D Background Thread")
            {
                let handle = OpenThread(THREAD_SET_INFORMATION | THREAD_QUERY_INFORMATION, 0, id);
                if !handle.is_null() {
                    if SetThreadAffinityMask(handle, mask) != 0 {
                        // Lowest priority too (`LARP_DRIVER_BACKGROUND_PRIORITY=0` keeps theirs):
                        // with every processor busy (10 of 16 in the city), the title's threads,
                        // whose frame waits on them, run first; the driver's optional
                        // re-optimizing runs in what is left.
                        if std::env::var("LARP_DRIVER_BACKGROUND_PRIORITY").map_or(true, |v| v.trim() != "0") {
                            SetThreadPriority(handle, THREAD_PRIORITY_LOWEST);
                        }
                        held.push(id);
                        if held.len() == 1 {
                            tracing::info!(
                                cpus,
                                mask = format_args!("{mask:#x}"),
                                "cpu: the driver's background threads held to the last processors at the lowest priority (LARP_DRIVER_BACKGROUND_CPUS)"
                            );
                        }
                    }
                    CloseHandle(handle);
                }
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
}

/// `LARP_MAIN_CORES=n` (0, the default: off; 1 or 2): the busiest of the
/// title's threads (the frame's limit: its main thread, 58-73 ms of a
/// 60 ms frame on a laptop with 9.6 of 16 processors busy) and, with 2, the
/// submitting thread each get a core of their own, both its hardware
/// threads: the process's other threads default to the remaining
/// processors (`SetProcessDefaultCpuSets`), so nothing shares that core's
/// execution units with them. Thread placement binds nothing on a host
/// whose cores are alike (`larp_hle` `placement`), so the scheduler put any
/// of the other busy threads on the other hardware thread of the main
/// thread's core. The cores taken are the first ones after core 0 (the
/// system's interrupts) that hold none of the driver's background
/// processors (`LARP_DRIVER_BACKGROUND_CPUS`). Looked at with each line:
/// a thread is moved only when another one is clearly busier.
fn main_cores() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("LARP_MAIN_CORES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0usize).min(2))
}

/// The CPU sets of the cores [`main_cores`] takes, one list for each, and
/// those of every other processor; `None` where the host does not say.
fn core_sets(n: usize) -> Option<(Vec<Vec<u32>>, Vec<u32>)> {
    use windows_sys::Win32::System::SystemInformation::{CpuSetInformation, GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // (id, group, logical processor, core)
    let mut sets: Vec<(u32, u16, u8, u8)> = Vec::new();
    // SAFETY: a buffer of ours of the length the system asks for; entries read within it.
    unsafe {
        let mut len = 0u32;
        GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut len, GetCurrentProcess(), 0);
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        if GetSystemCpuSetInformation(buf.as_mut_ptr().cast(), len, &mut len, GetCurrentProcess(), 0) == 0 {
            return None;
        }
        let base = buf.as_ptr().cast::<u8>();
        let mut at = 0usize;
        while at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= len as usize {
            let e = &*base.add(at).cast::<SYSTEM_CPU_SET_INFORMATION>();
            if e.Size == 0 {
                break;
            }
            if e.Type == CpuSetInformation {
                let c = e.Anonymous.CpuSet;
                sets.push((c.Id, c.Group, c.LogicalProcessorIndex, c.CoreIndex));
            }
            at += e.Size as usize;
        }
    }
    if sets.is_empty() || sets.iter().any(|s| s.1 != 0) {
        return None;
    }
    let logical = sets.len();
    let driver = std::env::var("LARP_DRIVER_BACKGROUND_CPUS").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
    let driver_first = logical.saturating_sub(driver);
    let mut cores: Vec<u8> = sets.iter().map(|s| s.3).collect();
    cores.sort_unstable();
    cores.dedup();
    let core_of_0 = sets.iter().find(|s| s.2 == 0).map(|s| s.3);
    let taken: Vec<u8> = cores
        .into_iter()
        .filter(|&c| Some(c) != core_of_0)
        .filter(|&c| sets.iter().filter(|s| s.3 == c).all(|s| (s.2 as usize) < driver_first))
        .take(n)
        .collect();
    // Leave at least half the processors to everything else.
    if taken.len() < n || logical < 8 {
        return None;
    }
    let of = |c: u8| sets.iter().filter(|s| s.3 == c).map(|s| s.0).collect::<Vec<_>>();
    let rest = sets.iter().filter(|s| !taken.contains(&s.3)).map(|s| s.0).collect();
    Some((taken.into_iter().map(of).collect(), rest))
}

/// Gives the title's busiest thread (and, with 2, the submitting thread)
/// a core of its own ([`main_cores`]); `busy`: each thread's processor time
/// since the line before, busiest first; `frame_ms`: the frames' time
/// since then. The busiest thread is chosen again only while frames take
/// longer than [`SLOW_FRAME_MS`]: at a menu or a pause, frames at the
/// title's 30 fps, another thread was busier by 2 ms and took the core,
/// and the main thread was without it for up to a line into play again.
fn place_main(busy: &[(u32, u64)], submitter: u32, frame_ms: f64) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenThread, SetProcessDefaultCpuSets, SetThreadSelectedCpuSets, THREAD_QUERY_LIMITED_INFORMATION,
        THREAD_SET_LIMITED_INFORMATION,
    };
    let n = main_cores();
    if n == 0 {
        return;
    }
    static SETS: std::sync::OnceLock<Option<(Vec<Vec<u32>>, Vec<u32>)>> = std::sync::OnceLock::new();
    let Some((cores, rest)) = SETS.get_or_init(|| {
        let sets = core_sets(n);
        match &sets {
            // SAFETY: a list of ours of CPU set ids the system gave.
            Some((_, rest)) if unsafe { SetProcessDefaultCpuSets(GetCurrentProcess(), rest.as_ptr(), rest.len() as u32) } != 0 => {
                tracing::info!(cores = n, "cpu: the process's threads default to the processors outside the cores kept for the frame's threads (LARP_MAIN_CORES)");
                sets
            }
            _ => {
                tracing::warn!("cpu: no core could be kept for the frame's threads (LARP_MAIN_CORES); nothing is placed");
                None
            }
        }
    }) else {
        return;
    };
    let _ = rest;
    // The thread on each kept core, and its time when it was put there.
    static ON: Mutex<[u32; 2]> = Mutex::new([0; 2]);
    let mut on = ON.lock().unwrap_or_else(|e| e.into_inner());
    let time = |id: u32| busy.iter().find(|b| b.0 == id).map_or(0, |b| b.1);
    // The title's busiest thread: no name of its own, not the submitter.
    let hot = busy.iter().find(|&&(id, _)| id != submitter && crate::stall::name_of(id).is_empty()).map(|b| b.0);
    let mut wanted = *on;
    if let Some(hot) = hot
        && hot != on[0]
        && (on[0] == 0 || frame_ms > SLOW_FRAME_MS)
        && (on[0] == 0 || time(hot) > time(on[0]) + time(on[0]) / 4)
    {
        wanted[0] = hot;
    }
    if n > 1 && submitter != 0 && submitter != wanted[0] {
        wanted[1] = submitter;
    }
    for k in 0..n.min(cores.len()) {
        if wanted[k] == on[k] {
            continue;
        }
        // SAFETY: handles opened and closed here; lists of ours.
        unsafe {
            if on[k] != 0 {
                let old = OpenThread(THREAD_SET_LIMITED_INFORMATION | THREAD_QUERY_LIMITED_INFORMATION, 0, on[k]);
                if !old.is_null() {
                    SetThreadSelectedCpuSets(old, std::ptr::null(), 0);
                    CloseHandle(old);
                }
            }
            let new = OpenThread(THREAD_SET_LIMITED_INFORMATION | THREAD_QUERY_LIMITED_INFORMATION, 0, wanted[k]);
            if !new.is_null() {
                if SetThreadSelectedCpuSets(new, cores[k].as_ptr(), cores[k].len() as u32) != 0 {
                    tracing::info!(
                        thread = wanted[k],
                        which = if k == 0 { "the title's busiest" } else { "the submitting one" },
                        sets = ?cores[k],
                        "cpu: a thread has a core of its own (LARP_MAIN_CORES)"
                    );
                    on[k] = wanted[k];
                }
                CloseHandle(new);
            }
        }
    }
}

/// Frames longer than this (ms) are play with the processor the limit
/// ([`place_main`]); the title's own frames are 33.3 ms.
const SLOW_FRAME_MS: f64 = 36.0;

/// Once a second (the frame line's): says the line every [`EVERY`].
pub(crate) fn second() {
    hold_driver_threads();
    let mut before = BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if before.as_ref().is_some_and(|b| now.duration_since(b.at) < EVERY) {
        return;
    }
    let frame = crate::frame::current();
    let phases = PHASE_US.each_ref().map(|p| p.load(Relaxed));
    let threads = thread_times();
    let pipelines = crate::pipeline::made_counts();
    if let Some(b) = before.as_ref() {
        let frames = frame.saturating_sub(b.frame);
        if frames > 0 {
            let per = |us: u64| us as f64 / 1000.0 / frames as f64;
            let wall_ms = now.duration_since(b.at).as_secs_f64() * 1000.0;
            let submitter = SUBMITTER.load(Relaxed);
            let mut busy: Vec<(u32, u64)> = threads
                .iter()
                .map(|(&id, &t)| (id, t.saturating_sub(b.threads.get(&id).copied().unwrap_or(0))))
                .filter(|&(_, d)| d > 0)
                .collect();
            let all: u64 = busy.iter().map(|&(_, d)| d).sum();
            busy.sort_by_key(|&(_, d)| std::cmp::Reverse(d));
            let shown: Vec<String> = busy
                .iter()
                .take(SHOWN)
                .map(|&(id, d)| {
                    let name = crate::stall::name_of(id);
                    let mark = if id == submitter { " (submitting)" } else { "" };
                    let name = if name.is_empty() { "title".to_owned() } else { name };
                    format!("{name} {id}{mark} {:.1}", per(d / 10))
                })
                .collect();
            place_main(&busy, submitter, wall_ms / frames as f64);
            let submitter_cpu = busy.iter().find(|&&(id, _)| id == submitter).map_or(0.0, |&(_, d)| per(d / 10));
            tracing::info!(
                "cpu: over {:.0} s, {frames} frames of {:.1} ms: the process {:.1} ms of processor a frame ({:.1} \
                 processors busy); the submitting thread {submitter}: processor {submitter_cpu:.1} ms a frame, \
                 preparing {:.1} ms, waiting for the card {:.1} ms, copying back {:.1} ms, between submissions {:.1} \
                 ms; pipelines: {} compiled, {} from their blobs, {} made while a title thread waited; busiest                  threads, ms of processor a frame: {}",
                wall_ms / 1000.0,
                wall_ms / frames as f64,
                per(all / 10),
                all as f64 / 10_000.0 / wall_ms,
                per(phases[1].saturating_sub(b.phases[1])),
                per(phases[2].saturating_sub(b.phases[2])),
                per(phases[3].saturating_sub(b.phases[3])),
                per(phases[0].saturating_sub(b.phases[0])),
                pipelines[0].saturating_sub(b.pipelines[0]),
                pipelines[1].saturating_sub(b.pipelines[1]),
                pipelines[2].saturating_sub(b.pipelines[2]),
                shown.join(", ")
            );
        }
    }
    *before = Some(Before { at: now, frame, phases, threads, pipelines });
}
