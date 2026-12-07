//! (Ice Grammy) A RAM cache of decoded requests: the bytes a compressed request
//! from a file decoded to (zlib and/or BCPack), kept in memory so the same
//! request again is one copy, with no file read, no inflate and no BCPack
//! decode. The world streams the same chunks again as the player turns and
//! drives back and forth; their inflate was most of a core in the city.
//!
//! `LARP_DSTORAGE_RAM_MB` sets its size (0 or unset: off). The least
//! recently used entries go when it is full. Keyed as the disk store is
//! (`store::key_bytes`: file path, size, time, offset and sizes), so a
//! changed file never serves old bytes. Every 30 s it says its hits.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use super::store::{self, FileId};
use super::{BCPACK, MEMORY_SOURCE, Request, ZLIB};

type Key = [u8; 48];

/// Entries over this are not kept (one would push out too many others).
const LARGEST: usize = 16 << 20;

struct Cache {
    map: HashMap<Key, (Arc<[u8]>, u64)>,
    /// Use tick to key, oldest first.
    order: BTreeMap<u64, Key>,
    tick: u64,
    bytes: u64,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

static HITS: AtomicU64 = AtomicU64::new(0);
static HIT_BYTES: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static LAST_SAID: AtomicU64 = AtomicU64::new(0);

/// The cache's size in bytes (0: off).
fn cap() -> u64 {
    static CAP: OnceLock<u64> = OnceLock::new();
    *CAP.get_or_init(|| {
        let mb = std::env::var("LARP_DSTORAGE_RAM_MB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0)
            .min(16 << 10);
        if mb > 0 {
            tracing::info!(mb, "dstorage: decoded requests kept in RAM (LARP_DSTORAGE_RAM_MB)");
        }
        mb << 20
    })
}

/// The cache's key for a request it can serve or keep: compressed, from a
/// file it can tell apart, not too large.
pub(super) fn key(request: &Request, file: Option<&FileId>) -> Option<Key> {
    if request.options & (ZLIB | BCPACK) == 0 || request.options & MEMORY_SOURCE != 0 {
        return None;
    }
    if request.destination_size as usize > LARGEST || cap() == 0 {
        return None;
    }
    Some(store::key_bytes(file?, request))
}

/// The decoded bytes of `key`, if kept.
pub(super) fn get(key: &Key) -> Option<Arc<[u8]>> {
    // Ice Grammy: `LARP_AB=ram`: while off, no hits (the cache keeps filling).
    if larp_core::ab::on("ram") == Some(false) {
        return None;
    }
    let found = {
        let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let cache = guard.as_mut()?;
        cache.tick += 1;
        let tick = cache.tick;
        match cache.map.get_mut(key) {
            Some((bytes, used)) => {
                cache.order.remove(used);
                *used = tick;
                cache.order.insert(tick, *key);
                Some(bytes.clone())
            }
            None => None,
        }
    };
    match &found {
        Some(b) => {
            HITS.fetch_add(1, Relaxed);
            HIT_BYTES.fetch_add(b.len() as u64, Relaxed);
        }
        None => {
            MISSES.fetch_add(1, Relaxed);
        }
    }
    say_now_and_then();
    found
}

/// Keeps `bytes` as `key`'s, dropping the least recently used to fit.
pub(super) fn put(key: Key, bytes: &[u8]) {
    let cap = cap();
    if cap == 0 || bytes.len() > LARGEST {
        return;
    }
    let bytes: Arc<[u8]> = Arc::from(bytes);
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(|| Cache {
        map: HashMap::new(),
        order: BTreeMap::new(),
        tick: 0,
        bytes: 0,
    });
    if cache.map.contains_key(&key) {
        return;
    }
    cache.tick += 1;
    let tick = cache.tick;
    cache.bytes += bytes.len() as u64;
    cache.map.insert(key, (bytes, tick));
    cache.order.insert(tick, key);
    while cache.bytes > cap {
        let Some((_, old)) = cache.order.pop_first() else { break };
        if let Some((b, _)) = cache.map.remove(&old) {
            cache.bytes -= b.len() as u64;
            DROPPED.fetch_add(1, Relaxed);
        }
    }
}

/// Every 30 s: the hits and misses since the last time, and the size.
fn say_now_and_then() {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1;
    let last = LAST_SAID.load(Relaxed);
    if now < last + 30_000 || LAST_SAID.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let (hits, misses) = (HITS.swap(0, Relaxed), MISSES.swap(0, Relaxed));
    let hit_mb = HIT_BYTES.swap(0, Relaxed) as f64 / 1e6;
    let dropped = DROPPED.swap(0, Relaxed);
    let (entries, mb) = CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or((0, 0.0), |c| (c.map.len(), c.bytes as f64 / 1e6));
    let rate = if hits + misses == 0 { 0.0 } else { hits as f64 * 100.0 / (hits + misses) as f64 };
    tracing::info!(
        "dstorage RAM cache: over 30 s {hits} hits ({hit_mb:.0} MB not read nor decoded), {misses} misses, \
         {rate:.0}% hits; {dropped} dropped; holds {entries} entries, {mb:.0} MB"
    );
}
