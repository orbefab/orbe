//! Prototype only: the closest each rating's held reading came to its limit in a run.
//!
//! A reading is held while it stays within HOLD_SHARE of its scale for at least HOLD_PS. Edges,
//! ripple and a supply's ramp through its minimum are not held, so they do not count. Only the
//! safe side counts: a reading past its limit already warns. `orbe-run` writes the table to the
//! file `ORBE_NEAR_OUT` names.
#![allow(clippy::all, clippy::pedantic, clippy::disallowed_types, clippy::disallowed_methods)]
use std::cell::RefCell;
use std::collections::BTreeMap;

const HOLD_SHARE: f64 = 0.005;
const HOLD_PS: u64 = 1_000_000_000;

#[derive(Clone, Debug)]
struct Track {
    scale: f64,
    supply: f64,
    anchor: f64,
    since: u64,
    span_min: f64,
    span_supply: f64,
    best: f64,
    best_supply: f64,
    held_ps: u64,
}

/// Whether `ORBE_NEAR_OUT` is set, so a run that does not ask pays nothing.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("ORBE_NEAR_OUT").is_some())
}

thread_local! {
    static TRACKS: RefCell<BTreeMap<String, Track>> = RefCell::new(BTreeMap::new());
}

/// One sample at `at_ps`: `reading` against a limit `margin` away on the safe side, the limit's
/// size `scale` and the part's supply, NaN when it has none.
pub(crate) fn record(key: &str, at_ps: u64, reading: f64, margin: f64, scale: f64, supply: f64) {
    if !margin.is_finite() || !reading.is_finite() {
        return;
    }
    TRACKS.with_borrow_mut(|tracks| {
        let t = tracks.entry(key.to_owned()).or_insert(Track {
            scale,
            supply,
            anchor: reading,
            since: at_ps,
            span_min: f64::INFINITY,
            span_supply: f64::NAN,
            best: f64::INFINITY,
            best_supply: f64::NAN,
            held_ps: 0,
        });
        let band = HOLD_SHARE * scale.abs().max(if supply.is_finite() { supply.abs() } else { 0.0 }).max(1e-12);
        if (reading - t.anchor).abs() > band {
            t.anchor = reading;
            t.since = at_ps;
            t.span_min = f64::INFINITY;
        }
        if margin < t.span_min {
            t.span_min = margin;
            t.span_supply = supply;
        }
        if at_ps.saturating_sub(t.since) >= HOLD_PS {
            t.held_ps = t.held_ps.max(at_ps - t.since);
            if t.span_min < t.best {
                t.best = t.span_min;
                t.best_supply = t.span_supply;
            }
        }
        t.scale = scale;
    });
}

/// The table, one JSON object a line, and clears it.
pub fn take_json() -> String {
    TRACKS.with_borrow_mut(|tracks| {
        let mut out = String::new();
        for (key, t) in std::mem::take(tracks) {
            let held = t.best.is_finite();
            out += &serde_json::json!({
                "key": key,
                "scale": t.scale,
                "held": held,
                "margin": if held { t.best } else { f64::NAN },
                "share_of_limit": if held { t.best / t.scale.abs() } else { f64::NAN },
                "supply": t.best_supply,
                "share_of_supply": if held { t.best / t.best_supply.abs() } else { f64::NAN },
            })
            .to_string();
            out.push('\n');
        }
        out
    })
}
