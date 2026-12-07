//! Ice Grammy's laptop: `LARP_AB=a,b,...` turns each named switch on and off by
//! itself within one run, to measure what each one does in the same play.
//!
//! The n-th name (from 0) is on for `30 << n` seconds, then off as long, in
//! turn: the first every 30 s, the second every 60 s, the third every 120 s.
//! So every combination comes up in each cycle and, for each switch, the
//! windows with it on and off hold the others on about half the time each:
//! comparing the frame rate of its on and off windows tells its own effect.
//! The log's heap pass line says the state of each (`ab: name ON, ...`).
//!
//! Switches that can change mid-run (each checks what it holds before using
//! it): `caches` (the opt-in lookup caches), `helpers` (the heap pass's
//! helper threads), `ram` (hits of the dstorage RAM cache; it keeps filling
//! while off), `prewarm` (the listed pipelines' pause while the title's
//! frames are slow) and `skip` (heap pass helpers leave a slot whose lock
//! is held for the end of their share instead of waiting).

use std::sync::OnceLock;
use std::time::Instant;

/// The switches `LARP_AB` may name.
pub const KNOWN: &[&str] = &["caches", "helpers", "ram", "prewarm", "skip"];

struct Ab {
    start: Instant,
    names: Vec<String>,
}

fn ab() -> &'static Ab {
    static AB: OnceLock<Ab> = OnceLock::new();
    AB.get_or_init(|| {
        let names = parse(std::env::var("LARP_AB").ok().as_deref());
        for (i, n) in names.iter().enumerate() {
            if KNOWN.contains(&n.as_str()) {
                tracing::info!(switch = %n, seconds = 30u64 << i, "LARP_AB: on and off in turn");
            } else {
                tracing::warn!(switch = %n, known = ?KNOWN, "LARP_AB: not a switch that can change mid-run; left as it is");
            }
        }
        Ab { start: Instant::now(), names }
    })
}

/// The names in `LARP_AB`: comma-separated, trimmed, lower case, at most 6
/// (the sixth turns every 16 minutes), each once.
fn parse(value: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for n in value.unwrap_or("").split(',').map(|n| n.trim().to_ascii_lowercase()) {
        if !n.is_empty() && !names.contains(&n) && names.len() < 6 {
            names.push(n);
        }
    }
    names
}

/// Whether the switch is on now; `None` when `LARP_AB` does not name it (it
/// then goes by its own setting).
pub fn on(name: &str) -> Option<bool> {
    let ab = ab();
    let i = ab.names.iter().position(|n| n == name)?;
    Some(phase(ab.start.elapsed().as_secs(), i))
}

/// On during the first `30 << i` seconds of each `60 << i`.
fn phase(seconds: u64, i: usize) -> bool {
    (seconds / (30u64 << i)) % 2 == 0
}

/// For the log: `ab: caches ON, ram OFF`, or `None` without `LARP_AB`.
pub fn line() -> Option<String> {
    let ab = ab();
    if ab.names.is_empty() {
        return None;
    }
    let s = ab.start.elapsed().as_secs();
    let parts: Vec<String> = ab
        .names
        .iter()
        .enumerate()
        .filter(|(_, n)| KNOWN.contains(&n.as_str()))
        .map(|(i, n)| format!("{n} {}", if phase(s, i) { "ON" } else { "OFF" }))
        .collect();
    Some(format!("ab: {}", parts.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_trims_dedups_and_caps() {
        assert_eq!(parse(Some(" Caches, ram ,caches,,prewarm")), ["caches", "ram", "prewarm"]);
        assert!(parse(None).is_empty());
        assert_eq!(parse(Some("a,b,c,d,e,f,g")).len(), 6);
    }

    #[test]
    fn each_switch_turns_at_its_own_period() {
        // The first switch: on 0-29 s, off 30-59 s.
        assert!(phase(0, 0) && phase(29, 0) && !phase(30, 0) && !phase(59, 0) && phase(60, 0));
        // The second: on 0-59 s, off 60-119 s.
        assert!(phase(59, 1) && !phase(60, 1) && phase(120, 1));
        // Over one full cycle of three switches every combination comes up.
        let mut seen = std::collections::HashSet::new();
        for s in (0..240).step_by(30) {
            seen.insert((phase(s, 0), phase(s, 1), phase(s, 2)));
        }
        assert_eq!(seen.len(), 8);
    }
}
