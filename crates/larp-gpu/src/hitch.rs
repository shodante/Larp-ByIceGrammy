//! Ice Grammy's laptop: a record of each frame that took far longer than usual,
//! with what the process did in that time, so a hitch can be told apart by
//! its cause: the processor busy (heap pass, drawing), the processor idle
//! (waiting: the card, the disk, a lock), memory faults, or disk reads.
//!
//! One line a hitch, at info level, "hitch: ...", at most 40 in 10 seconds
//! (the rest are counted). `LARP_HITCH_LOG=0` turns it off.

use std::time::{Duration, Instant};

/// Microseconds the title's file-reading workers have spent on requests
/// (read, inflate, decode), added by `larp-hle`'s dstorage.
pub static STREAM_BUSY_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Counters the meter keeps (cumulative or reset every second: a counter
/// found lower than before is taken as reset).
#[derive(Clone, Copy, Default)]
pub(crate) struct Extras {
    pub heap_us: u64,
    pub wait_us: u64,
    pub prep_us: u64,
    pub draws: u64,
}

/// The heap pass's parts, added up by `draw`: microseconds finding the slots,
/// looking at them, building spans, refreshing copies; then passes that
/// looked at every slot, and views looked at; then, inside the looks (all
/// threads added up), microseconds making the host slot and finding the
/// host copy; then (Ice Grammy) microseconds waiting for a slot's lock another
/// thread held, and how many such waits.
pub static HEAP_PARTS: [std::sync::atomic::AtomicU64; 11] = [const { std::sync::atomic::AtomicU64::new(0) }; 11];

fn heap_parts() -> [u64; 11] {
    std::array::from_fn(|i| HEAP_PARTS[i].load(std::sync::atomic::Ordering::Relaxed))
}

fn stream_us() -> u64 {
    STREAM_BUSY_US.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Copy, Default)]
struct Snap {
    cpu_us: u64,
    kernel_us: u64,
    faults: u32,
    read_bytes: u64,
    stream_us: u64,
    parts: [u64; 11],
    extras: Extras,
}

fn micros(t: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) / 10
}

impl Snap {
    fn take(extras: Extras) -> Snap {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessIoCounters, GetProcessTimes, IO_COUNTERS};
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        let mut memory = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
        // SAFETY: zeroed plain structures, sized, filled for our own process.
        let mut io: IO_COUNTERS = unsafe { std::mem::zeroed() };
        unsafe {
            let me = GetCurrentProcess();
            GetProcessTimes(me, &mut created, &mut exited, &mut kernel, &mut user);
            K32GetProcessMemoryInfo(me, &mut memory, memory.cb);
            GetProcessIoCounters(me, &mut io);
        }
        Snap {
            cpu_us: micros(user) + micros(kernel),
            kernel_us: micros(kernel),
            faults: memory.PageFaultCount,
            read_bytes: io.ReadTransferCount,
            stream_us: stream_us(),
            parts: heap_parts(),
            extras,
        }
    }
}

/// What a counter gained since `before`, taking a lower value as a reset.
fn gained(now: u64, before: u64) -> u64 {
    if now >= before { now - before } else { now }
}

pub(crate) struct Recorder {
    on: bool,
    recent: [u32; 64],
    filled: usize,
    next: usize,
    last: Option<Snap>,
    window: Instant,
    said: u32,
    held_back: u32,
}

impl Recorder {
    pub(crate) fn new() -> Recorder {
        let on = std::env::var("LARP_HITCH_LOG").map_or(true, |v| v.trim() != "0");
        if on {
            tracing::info!("hitch log: one line for each frame much longer than usual (LARP_HITCH_LOG=0 turns it off)");
        }
        Recorder { on, recent: [0; 64], filled: 0, next: 0, last: None, window: Instant::now(), said: 0, held_back: 0 }
    }

    /// A frame presented `interval_us` after the one before.
    pub(crate) fn frame(&mut self, interval_us: Option<u32>, extras: Extras) {
        if !self.on {
            return;
        }
        let snap = Snap::take(extras);
        let before = self.last.replace(snap);
        let (Some(interval), Some(before)) = (interval_us, before) else {
            return;
        };
        if self.filled >= 32 {
            let mut sorted = self.recent;
            let sorted = &mut sorted[..self.filled];
            sorted.sort_unstable();
            let usual = sorted[sorted.len() / 2];
            let limit = (usual + usual / 2 + usual / 10).max(usual + 25_000);
            if interval > limit {
                self.say(interval, usual, &before, &snap);
            }
        }
        self.recent[self.next] = interval;
        self.next = (self.next + 1) % self.recent.len();
        self.filled = (self.filled + 1).min(self.recent.len());
    }

    fn say(&mut self, interval: u32, usual: u32, before: &Snap, now: &Snap) {
        if self.window.elapsed() >= Duration::from_secs(10) {
            if self.held_back > 0 {
                tracing::info!("hitch: {} more in the last 10 s, not said", self.held_back);
            }
            (self.window, self.said, self.held_back) = (Instant::now(), 0, 0);
        }
        if self.said >= 40 {
            self.held_back += 1;
            return;
        }
        self.said += 1;
        let ms = |us: u64| us as f64 / 1e3;
        let wall = f64::from(interval) / 1e3;
        let cpu = ms(gained(now.cpu_us, before.cpu_us));
        tracing::info!(
            "hitch: frame took {wall:.0} ms (usual {:.0}); the process used {cpu:.0} ms of processor ({:.1} cores; {:.0} ms of it in the system), \
             {} page faults, {:.1} MB read from disk, file workers busy {:.0} ms; submitting thread: preparing {:.0} ms, waiting for the card {:.0} ms; heap pass {:.0} ms; {} draws; heap pass parts: finding {:.0} ms, looking {:.0} ms, spans {:.0} ms, refreshing {:.0} ms, {} full passes, {} views (inside the looks: host slots {:.0} ms, finding copies {:.0} ms; lock waits {:.0} ms in {}; left for later {})",
            f64::from(usual) / 1e3,
            cpu / wall,
            ms(gained(now.kernel_us, before.kernel_us)),
            now.faults.wrapping_sub(before.faults),
            gained(now.read_bytes, before.read_bytes) as f64 / 1e6,
            ms(gained(now.stream_us, before.stream_us)),
            ms(gained(now.extras.prep_us, before.extras.prep_us)),
            ms(gained(now.extras.wait_us, before.extras.wait_us)),
            ms(gained(now.extras.heap_us, before.extras.heap_us)),
            gained(now.extras.draws, before.extras.draws),
            ms(gained(now.parts[0], before.parts[0])),
            ms(gained(now.parts[1], before.parts[1])),
            ms(gained(now.parts[2], before.parts[2])),
            ms(gained(now.parts[3], before.parts[3])),
            gained(now.parts[4], before.parts[4]),
            gained(now.parts[5], before.parts[5]),
            ms(gained(now.parts[6], before.parts[6])),
            ms(gained(now.parts[7], before.parts[7])),
            ms(gained(now.parts[8], before.parts[8])),
            gained(now.parts[9], before.parts[9]),
            gained(now.parts[10], before.parts[10]),
        );
    }
}
