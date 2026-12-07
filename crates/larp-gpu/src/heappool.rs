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
use std::sync::{Mutex, OnceLock};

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
            let out: Vec<R> = part.iter().map(|t| look(t, ctx)).collect();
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
    results[0] = Some(chunks[0].iter().map(|t| look(t, ctx)).collect());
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
