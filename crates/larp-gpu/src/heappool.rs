//! Ice Grammy's laptop: a few long-lived helper threads for the heap pass's look
//! at the buffer views shaders pick by index (`draw::State::heap_buffers`).
//!
//! In the city the pass looked at 1,000-1,700 views a frame, one by one on
//! the recording thread that ran it, for 15-30 ms of a 55 ms frame. Each look
//! (make the host slot from the title's record, find the view's host copy)
//! stands alone, so the views are split among the helpers and the recording
//! thread, which waits for all of them.
//!
//! `LARP_HEAP_PASS_THREADS`: helpers besides the recording thread (default 3;
//! 0 = off, the views looked at one by one as before).

#![cfg_attr(feature = "diagnostics", allow(dead_code))]

use std::sync::mpsc::{Receiver, Sender, channel};
use std::cell::Cell;
use std::sync::{Mutex, OnceLock};

thread_local! {
    /// This thread is looking at its share with the skip on.
    static NO_WAIT: Cell<bool> = const { Cell::new(false) };
    /// The last look found a slot's lock held and left it.
    static LEFT: Cell<bool> = const { Cell::new(false) };
}

/// `LARP_LOCK_SKIP=1` (or `LARP_AB=skip`): a look that finds its slot's lock
/// held by another thread goes on with the rest of its share and comes back
/// to it at the end, instead of waiting (the hitch line's lock waits).
pub(crate) fn skip_on() -> bool {
    if let Some(on) = larp_core::ab::on("skip") {
        return on;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_LOCK_SKIP").is_ok_and(|v| v.trim() == "1"))
}

/// For `descriptor::host`'s making of a slot: whether it may leave the slot
/// if its lock is held. Taken once: only the first making of a look may.
pub(crate) fn take_no_wait() -> bool {
    NO_WAIT.with(|n| n.replace(false))
}

/// For `descriptor::host`: the look left its slot; done again at the end.
pub(crate) fn mark_left() {
    LEFT.with(|l| l.set(true));
}

/// One share: with the skip on, the looks whose lock was held are done
/// again at the end, waiting then.
fn share<T, R>(part: &[T], look: fn(&T, usize) -> R, ctx: usize) -> Vec<R> {
    if !skip_on() {
        return part.iter().map(|t| look(t, ctx)).collect();
    }
    skipping(part, look, ctx)
}

fn skipping<T, R>(part: &[T], look: fn(&T, usize) -> R, ctx: usize) -> Vec<R> {
    let mut out: Vec<Option<R>> = Vec::with_capacity(part.len());
    let mut later = Vec::new();
    for (i, t) in part.iter().enumerate() {
        LEFT.with(|l| l.set(false));
        NO_WAIT.with(|n| n.set(true));
        let r = look(t, ctx);
        NO_WAIT.with(|n| n.set(false));
        if LEFT.with(Cell::get) {
            later.push(i);
            out.push(None);
        } else {
            out.push(Some(r));
        }
    }
    LEFT.with(|l| l.set(false));
    crate::hitch::HEAP_PARTS[10].fetch_add(later.len() as u64, std::sync::atomic::Ordering::Relaxed);
    for i in later {
        out[i] = Some(look(&part[i], ctx));
    }
    out.into_iter().map(|r| r.expect("every look done")).collect()
}

type Job = Box<dyn FnOnce() + Send + 'static>;

struct Pool {
    workers: Vec<Mutex<Sender<Job>>>,
}

/// `LARP_HEAP_PASS_AB=1`: helpers on for 30 s, off for 30 s, in turn, to
/// compare both in one run (the log's heap pass line says which).
pub(crate) fn on_now() -> bool {
    if let Some(on) = larp_core::ab::on("helpers") {
        MODE.store(if on { 1 } else { 2 }, std::sync::atomic::Ordering::Relaxed);
        return on;
    }
    static AB: OnceLock<bool> = OnceLock::new();
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    if !*AB.get_or_init(|| std::env::var("LARP_HEAP_PASS_AB").is_ok_and(|v| v.trim() == "1")) {
        return true;
    }
    let on = (START.get_or_init(std::time::Instant::now).elapsed().as_secs() / 30) % 2 == 0;
    MODE.store(if on { 1 } else { 2 }, std::sync::atomic::Ordering::Relaxed);
    on
}

/// Ice Grammy's laptop: `LARP_CACHES_AB=1`: the opt-in lookup caches
/// (`LARP_COPY_MEMO`, `LARP_TEXTURE_AT_CACHE`) on for 30 s, off for 30 s, in
/// turn, to compare both in one run (the heap pass line says which). `None`
/// without it: each cache then goes by its own switch. Both caches check what
/// they hold before using it, so turning them on and off mid-run is safe.
pub(crate) fn caches_ab() -> Option<bool> {
    if let Some(on) = larp_core::ab::on("caches") {
        CACHES_MODE.store(if on { 1 } else { 2 }, std::sync::atomic::Ordering::Relaxed);
        return Some(on);
    }
    static AB: OnceLock<bool> = OnceLock::new();
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    if !*AB.get_or_init(|| {
        let on = std::env::var("LARP_CACHES_AB").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("LARP_CACHES_AB=1: lookup caches (copy memo, texture_at) on and off every 30 s");
        }
        on
    }) {
        return None;
    }
    let on = (START.get_or_init(std::time::Instant::now).elapsed().as_secs() / 30) % 2 == 0;
    CACHES_MODE.store(if on { 1 } else { 2 }, std::sync::atomic::Ordering::Relaxed);
    Some(on)
}

/// For the log: 0 no caches A/B, 1 caches on, 2 off (the last asked).
pub(crate) static CACHES_MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// For the log: 0 no A/B, 1 helpers on, 2 off (the last pass's).
pub(crate) static MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The helpers' count, read once.
pub(crate) fn helpers() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| {
        let n = std::env::var("LARP_HEAP_PASS_THREADS")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(3)
            .min(8);
        tracing::info!(helpers = n, "heap pass: buffer views looked at by the recording thread and helpers (LARP_HEAP_PASS_THREADS)");
        n
    })
}

fn pool() -> Option<&'static Pool> {
    static POOL: OnceLock<Option<Pool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let n = helpers();
        if n == 0 {
            return None;
        }
        let mut workers = Vec::with_capacity(n);
        for k in 0..n {
            let (tx, rx): (Sender<Job>, Receiver<Job>) = channel();
            std::thread::Builder::new()
                .name(format!("larp-heap-pass-{k}"))
                .spawn(move || {
                    while let Ok(job) = rx.recv() {
                        job();
                    }
                })
                .ok()?;
            workers.push(Mutex::new(tx));
        }
        Some(Pool { workers })
    })
    .as_ref()
}

/// Runs `look` over `items` split in parts, one part on this thread and the
/// others on the helpers, and gives the results in the order of `items`.
/// `None` without helpers (or if a helper is gone): the caller looks itself.
///
/// `look` must not hold borrows: what it needs it carries in (the views'
/// heap as an address the pass keeps alive until this returns).
pub(crate) fn map<T, R>(items: &[T], look: fn(&T, usize) -> R, ctx: usize) -> Option<Vec<R>>
where
    T: Clone + Send + 'static,
    R: Send + 'static,
{
    let pool = pool()?;
    let parts = pool.workers.len() + 1;
    let size = items.len().div_ceil(parts).max(1);
    let chunks: Vec<&[T]> = items.chunks(size).collect();
    let (done_tx, done_rx) = channel::<(usize, Vec<R>)>();
    let mut sent = 0;
    for (k, chunk) in chunks.iter().enumerate().skip(1) {
        let worker = &pool.workers[(k - 1) % pool.workers.len()];
        let part: Vec<T> = chunk.to_vec();
        let tx = done_tx.clone();
        let job: Job = Box::new(move || {
            let out: Vec<R> = share(&part, look, ctx);
            let _ = tx.send((k, out));
        });
        if worker.lock().unwrap_or_else(|e| e.into_inner()).send(job).is_err() {
            // A helper is gone: the parts sent are waited for below, the
            // rest looked at here.
            break;
        }
        sent += 1;
    }
    drop(done_tx);
    let mut results: Vec<Option<Vec<R>>> = (0..chunks.len()).map(|_| None).collect();
    results[0] = Some(share(chunks[0], look, ctx));
    for _ in 0..sent {
        let (k, out) = done_rx.recv().ok()?;
        results[k] = Some(out);
    }
    let mut all = Vec::with_capacity(items.len());
    for (k, r) in results.into_iter().enumerate() {
        match r {
            Some(r) => all.extend(r),
            None => all.extend(chunks[k].iter().map(|t| look(t, ctx))),
        }
    }
    Some(all)
}

#[cfg(test)]
mod skip_tests {
    use super::*;

    // Item 2 finds its lock held the first time: it is left, the rest go on,
    // and it is looked at again at the end; the results keep their order.
    #[test]
    fn a_left_look_is_done_again_at_the_end() {
        thread_local! { static TRIES: Cell<u32> = const { Cell::new(0) }; }
        fn look(&i: &u32, _: usize) -> (u32, bool) {
            let may_leave = take_no_wait();
            // A second making inside the same look may not leave.
            assert!(!take_no_wait());
            if i == 2 && TRIES.with(|t| t.replace(t.get() + 1)) == 0 {
                assert!(may_leave);
                mark_left();
            }
            (i, may_leave)
        }
        let out = skipping(&[1, 2, 3], look, 0);
        assert_eq!(out, [(1, true), (2, false), (3, true)]);
        assert_eq!(TRIES.with(Cell::get), 2);
        assert!(!take_no_wait());
    }
}
