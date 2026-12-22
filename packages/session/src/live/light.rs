//! An LED's brightness is its average forward current over [`BRIGHTNESS_WINDOW`].
//!
//! Arduino `analogWrite` on pins 9 and 10 is about 490 Hz, so 20 ms covers about ten cycles.
//! A shorter window aliases that PWM. Averaging over the step itself would smear a fade when
//! the step is long, and `get` has no step. The name in a reading is this span, or the time
//! since t = 0 when the session is younger. The state is that average: `lit` above the part's
//! `lit` reading, `dim` above its `dim` reading, and `off` at or below that.

use std::collections::VecDeque;

use orbe_engine::Probe;
use orbe_engine::name::{Quantity, Ref as EngineRef};
use orbe_scene::{RefMap, si_amount};

use super::quantity;
use crate::duration::Duration;
use crate::reply::{Change, Code, Error, Light};
use crate::target::one_engine;

/// How long an LED's brightness averages its current.
pub const BRIGHTNESS_WINDOW: Duration = Duration::from_ms(20);

/// The fixed absolute grid on which LED currents are sampled and state holds are timed,
/// independent of how `step` or `play` slices time.
pub(super) const SAMPLE_GRID: Duration = Duration::from_ms(1);

/// A light-state change is listed once it has held this long, about one cycle of the slowest
/// Arduino PWM, so one sample of that ripple is not listed as lit and then off. `--until` on
/// that state lists it at the slice where the condition holds.
pub(super) const LIGHT_HOLD: Duration = Duration::from_ms(2);

#[derive(Clone, Debug)]
pub(super) struct Lamp {
    pub path: String,
    pub column: EngineRef,
    /// The voltage across it, anode over cathode, where the engine reports one.
    pub volts: Option<EngineRef>,
    pub lit: f64,
    pub dim: f64,
}

/// The charge that says an LED carried forward current, in A ps: 1 uA over 1 ms, which leakage
/// never reaches and one short pulse of a scan passes.
const FORWARD: f64 = 1e3;

/// A voltage across an LED over this much, in V, is forward voltage.
const FORWARD_VOLTS: f64 = 0.1;

/// What a lamp saw since the session began, read at each sample.
#[derive(Clone, Copy, Debug, Default)]
struct Life {
    /// It carried [`FORWARD`] charge, had [`FORWARD_VOLTS`] across it, or was lit.
    forward: bool,
    /// The largest reverse voltage across it, in V.
    reverse: f64,
}

#[derive(Clone, Copy, Debug)]
struct Span {
    t_ps: u64,
    integral: f64,
    instant: f64,
}

/// The light state the session has listed, and a newer state waiting out [`LIGHT_HOLD`].
#[derive(Clone, Copy, Debug)]
struct Held {
    shown: Light,
    since: Option<(Light, u64)>,
}

/// The forward-current integral of each lamp, sampled on [`SAMPLE_GRID`], kept for one window,
/// together with each lamp's pending [`LIGHT_HOLD`] state across steps.
pub(super) struct Log {
    lamps: Vec<Lamp>,
    samples: Vec<VecDeque<Span>>,
    held: Vec<Held>,
    lives: Vec<Life>,
}

/// One lamp's brightness at one time.
#[derive(Clone, Copy, Debug)]
pub(super) struct Glow {
    pub state: Light,
    pub amperes: f64,
    pub over_ps: u64,
}

impl Log {
    pub(super) fn open(
        refs: &RefMap,
        reports: &std::collections::BTreeMap<String, Vec<Quantity>>,
        probe: &Probe,
    ) -> Log {
        let mut lamps = Vec::new();
        for (path, part) in &refs.parts {
            let Some(lit) = amperes(part, "lit") else {
                continue;
            };
            let Some(dim) = amperes(part, "dim") else {
                continue;
            };
            let Ok(engine) = one_engine(path, part, Code::NoReading) else {
                continue;
            };
            let reported = reports.get(&engine).map(Vec::as_slice).unwrap_or(&[]);
            if !reported.contains(&Quantity::I) {
                continue;
            }
            lamps.push(Lamp {
                path: path.clone(),
                column: quantity(&engine, Quantity::I),
                volts: reported
                    .contains(&Quantity::V)
                    .then(|| quantity(&engine, Quantity::V)),
                lit,
                dim,
            });
        }
        let samples = vec![VecDeque::new(); lamps.len()];
        let lives = vec![Life::default(); lamps.len()];
        let mut log = Log {
            lamps,
            samples,
            held: Vec::new(),
            lives,
        };
        log.note(probe);
        log.held = log
            .glows(probe)
            .into_iter()
            .map(|glow| Held {
                shown: glow.state,
                since: None,
            })
            .collect();
        log
    }

    /// The next fixed [`SAMPLE_GRID`] tick strictly after `t_ps`.
    pub(super) fn next_sample_after(t_ps: u64) -> Option<u64> {
        let step = SAMPLE_GRID.as_ps();
        (t_ps / step).checked_add(1)?.checked_mul(step)
    }

    pub(super) fn lamps(&self) -> &[Lamp] {
        &self.lamps
    }

    /// What lamp `index` saw since the session began.
    pub(super) fn life(&self, index: usize) -> crate::verdict::LedSeen {
        crate::verdict::LedSeen {
            name: self.lamps[index].path.clone(),
            forward: self.lives[index].forward,
            reverse: self.lives[index].reverse,
        }
    }

    /// Whether `column` is the voltage of a lamp that has only ever seen reverse voltage.
    pub(super) fn backwards(&self, column: &EngineRef) -> bool {
        (self.lamps.iter().zip(&self.lives))
            .any(|(lamp, life)| lamp.volts.as_ref() == Some(column) && !life.forward)
    }

    pub(super) fn position(&self, path: &str) -> Option<usize> {
        self.lamps.iter().position(|lamp| lamp.path == path)
    }

    /// The lamp `path` asks to read, or why the part file states no brightness.
    pub(super) fn require(&self, refs: &RefMap, path: &str) -> Result<usize, Error> {
        if let Some(index) = self.position(path) {
            return Ok(index);
        }
        let part = &refs.parts[path];
        for name in ["lit", "dim"] {
            let Some(reading) = part.readings.get(name) else {
                return Err(missing(path, &part.ty, name));
            };
            let Some(above) = &reading.above else {
                return Err(missing(path, &part.ty, name));
            };
            if reading.of != "i" || above.unit != "A" {
                return Err(Error::new(
                    Code::NoReading,
                    format!(
                        "`{path}`'s `{name}` reading must be `i` in A, not {} in {}",
                        reading.of, above.unit
                    ),
                    format!("fix readings.{name} in {}", part.ty),
                ));
            }
        }
        one_engine(path, part, Code::NoReading)?;
        Err(Error::new(
            Code::NoReading,
            format!("the engine reports no `{path}.i`"),
            format!("`{}` has no forward current to average", part.ty),
        ))
    }

    /// Records each lamp on the fixed [`SAMPLE_GRID`] and returns any light-state change whose
    /// [`LIGHT_HOLD`] completes at this sample.
    pub(super) fn sample(&mut self, probe: &Probe) -> Vec<Change> {
        let now = probe.at().as_ps();
        debug_assert_eq!(now % SAMPLE_GRID.as_ps(), 0, "light sample off grid: {now}");
        self.note(probe);
        let mut found = Vec::new();
        for index in 0..self.lamps.len() {
            let glow = self.glow(index, probe);
            let track = &mut self.held[index];
            if glow.state == track.shown {
                track.since = None;
                continue;
            }
            let since = match track.since {
                Some((state, since)) if state == glow.state => since,
                _ => {
                    track.since = Some((glow.state, now));
                    now
                }
            };
            if now.saturating_sub(since) >= LIGHT_HOLD.as_ps() {
                found.push(Change::Led {
                    by_ps: now,
                    part: self.lamps[index].path.clone(),
                    state: glow.state,
                    brightness: glow.amperes,
                    over_ps: glow.over_ps,
                });
                track.shown = glow.state;
                track.since = None;
            }
        }
        found
    }

    /// Lists `want` on lamp `index` at `probe`'s time when `--until` just met that state before
    /// [`LIGHT_HOLD`] elapsed, and records it as shown so the hold does not list it again.
    pub(super) fn list_asked(
        &mut self,
        index: usize,
        want: Light,
        probe: &Probe,
    ) -> Option<Change> {
        let glow = self.glow(index, probe);
        let track = &mut self.held[index];
        if glow.state != want || track.shown == want {
            return None;
        }
        track.shown = want;
        track.since = None;
        Some(Change::Led {
            by_ps: probe.at().as_ps(),
            part: self.lamps[index].path.clone(),
            state: glow.state,
            brightness: glow.amperes,
            over_ps: glow.over_ps,
        })
    }

    /// Records each lamp's integral at the probe's time. A second record at the same time
    /// replaces the first. Samples older than the window are dropped, except the newest one
    /// at or before that, which is the anchor [`average`] subtracts.
    fn note(&mut self, probe: &Probe) {
        let now = probe.at().as_ps();
        let horizon = now.saturating_sub(BRIGHTNESS_WINDOW.as_ps());
        for ((lamp, samples), life) in (self.lamps.iter())
            .zip(self.samples.iter_mut())
            .zip(self.lives.iter_mut())
        {
            let integral = integral(probe, &lamp.column);
            let instant = probe.get(&lamp.column).expect("a checked column").get();
            // The integral only falls by leakage, so forward current that ran at any time since
            // the last sample is in it.
            life.forward |= samples
                .back()
                .is_some_and(|last| integral - last.integral > FORWARD)
                || instant > lamp.dim;
            if let Some(volts) = &lamp.volts {
                let volts = probe.get(volts).expect("a checked column").get();
                life.forward |= volts > FORWARD_VOLTS;
                life.reverse = life.reverse.max(-volts);
            }
            if let Some(last) = samples.back_mut()
                && last.t_ps == now
            {
                last.integral = integral;
                last.instant = instant;
            } else {
                samples.push_back(Span {
                    t_ps: now,
                    integral,
                    instant,
                });
            }
            while samples.len() >= 2 && samples[1].t_ps <= horizon {
                samples.pop_front();
            }
        }
    }

    pub(super) fn glow(&self, index: usize, probe: &Probe) -> Glow {
        let lamp = &self.lamps[index];
        let now = probe.at().as_ps();
        let instant = probe.get(&lamp.column).expect("a checked column").get();
        let integral_now = integral(probe, &lamp.column);
        let (amperes, over_ps) = average(&self.samples[index], now, integral_now, instant);
        Glow {
            state: Light::from_average(amperes, lamp.lit, lamp.dim),
            amperes,
            over_ps,
        }
    }

    pub(super) fn glows(&self, probe: &Probe) -> Vec<Glow> {
        (0..self.lamps.len())
            .map(|index| self.glow(index, probe))
            .collect()
    }

    /// Which of the lamps `indices`, the segments of one display, a viewer sees as part of
    /// the shown figure now. See [`seen`].
    pub(super) fn seen(&self, indices: &[usize], probe: &Probe, above: f64) -> Vec<bool> {
        let segments: Vec<Segment<'_>> = indices
            .iter()
            .map(|&index| {
                let column = &self.lamps[index].column;
                Segment {
                    samples: &self.samples[index],
                    integral: integral(probe, column),
                    instant: probe.get(column).expect("a checked column").get(),
                }
            })
            .collect();
        seen(&segments, probe.at().as_ps(), above)
    }

    /// The timeout hint when `want` is unmet at `end`. `None` when the average does not
    /// yet cover a full window, so the caller asks for a longer step.
    ///
    /// A full window states the measured average, the state that average reads, and the
    /// range `want` needs, then says to check the circuit with `snapshot`.
    pub(super) fn steady_hint(&self, index: usize, want: Light, end: Glow) -> Option<String> {
        if end.over_ps < BRIGHTNESS_WINDOW.as_ps() {
            return None;
        }
        let lamp = &self.lamps[index];
        Some(steady_sentence(&lamp.path, want, end, lamp.lit, lamp.dim))
    }
}

/// `readings.lit` or `readings.dim` when it is a current in amperes.
fn amperes(part: &orbe_scene::MapPart, name: &str) -> Option<f64> {
    let reading = part.readings.get(name)?;
    let above = reading.above.as_ref()?;
    (reading.of == "i" && above.unit == "A").then_some(above.value)
}

fn missing(path: &str, ty: &str, name: &str) -> Error {
    Error::new(
        Code::NoReading,
        format!("`{path}` states no `{name}` reading"),
        format!("{ty} has no readings.{name} with `above` in its part file"),
    )
}

fn integral(probe: &Probe, column: &EngineRef) -> f64 {
    let index = probe
        .refs()
        .iter()
        .position(|r| r == column)
        .expect("a checked column");
    probe.integrals()[index]
}

/// The average over the exact [`BRIGHTNESS_WINDOW`] ending at `now`, or since the oldest stored
/// sample when the session is younger. When `now` minus the window falls between two stored
/// samples, the integral at the window's start is linearly interpolated between them. At one
/// instant, `dt` is 0 and the average is `instant`.
fn average(samples: &VecDeque<Span>, now: u64, integral_now: f64, instant: f64) -> (f64, u64) {
    let Some(first) = samples.front() else {
        return (instant, 0);
    };
    let horizon = now.saturating_sub(BRIGHTNESS_WINDOW.as_ps());
    if horizon <= first.t_ps {
        let dt = now.saturating_sub(first.t_ps);
        if dt == 0 {
            return (instant, 0);
        }
        return ((integral_now - first.integral) / dt as f64, dt);
    }
    let right = samples.partition_point(|span| span.t_ps <= horizon);
    let left = samples[right - 1];
    let integral_start = if left.t_ps == horizon {
        left.integral
    } else if let Some(next) = samples.get(right) {
        let frac = (horizon - left.t_ps) as f64 / (next.t_ps - left.t_ps) as f64;
        left.integral + frac * (next.integral - left.integral)
    } else if now > left.t_ps {
        let frac = (horizon - left.t_ps) as f64 / (now - left.t_ps) as f64;
        left.integral + frac * (integral_now - left.integral)
    } else {
        return (instant, 0);
    };
    let dt = now.saturating_sub(horizon);
    if dt == 0 {
        return (instant, 0);
    }
    ((integral_now - integral_start) / dt as f64, dt)
}

/// One segment's log and its integral and current now.
struct Segment<'a> {
    samples: &'a VecDeque<Span>,
    integral: f64,
    instant: f64,
}

/// Which segments a viewer sees now, each `true` when it is part of the shown figure.
///
/// Each sample in the last [`BRIGHTNESS_WINDOW`], and now, has a pattern: the segments whose
/// current is above `above` at that instant. PWM and multiplexing switch between patterns
/// that recur, so the window holds each of them again and again. A pattern that is not
/// earlier in the window is new drive, and the figure starts there: at the window's start
/// when nothing changed, or at the sample that first showed the new pattern. A segment is
/// seen when it is in any pattern from that start on, or when its average current since then
/// is above `above`, which catches a short pulse that falls between samples.
///
/// So a static change shows at the next sample, 1 ms apart while a step runs, and a segment
/// that went dark before it never counts. Drive that repeats at 100 Hz or faster repeats
/// within the window, so its figure holds through each dark part of its cycle.
fn seen(segments: &[Segment<'_>], now: u64, above: f64) -> Vec<bool> {
    let horizon = now.saturating_sub(BRIGHTNESS_WINDOW.as_ps());
    let Some(first) = segments.first() else {
        return Vec::new();
    };
    // Every lamp is noted at the same times, so the k-th sample is one time for all of them.
    let skip = first.samples.partition_point(|span| span.t_ps < horizon);
    let logged = first
        .samples
        .iter()
        .skip(skip)
        .take_while(|span| span.t_ps < now)
        .count();
    let at = |k: usize, segment: &Segment<'_>| -> (u64, f64, f64) {
        if k < logged {
            let span = segment.samples[skip + k];
            (span.t_ps, span.integral, span.instant)
        } else {
            (now, segment.integral, segment.instant)
        }
    };
    let patterns: Vec<Vec<bool>> = (0..=logged)
        .map(|k| {
            segments
                .iter()
                .map(|segment| at(k, segment).2 > above)
                .collect()
        })
        .collect();
    let start = (0..patterns.len())
        .rev()
        .find(|&k| !patterns[..k].contains(&patterns[k]))
        .expect("the first pattern is new");
    segments
        .iter()
        .enumerate()
        .map(|(n, segment)| {
            if patterns[start..].iter().any(|pattern| pattern[n]) {
                return true;
            }
            let (t, integral, _) = at(start, segment);
            let dt = now.saturating_sub(t);
            dt > 0 && (segment.integral - integral) / dt as f64 > above
        })
        .collect()
}

/// What a full window measured, and the range `want` needs.
fn steady_sentence(part: &str, want: Light, end: Glow, lit: f64, dim: f64) -> String {
    let need = match want {
        Light::Lit => format!("lit needs the average above {}", si_amount(lit, "A")),
        Light::Dim => format!(
            "dim needs the average above {} and at or below {}",
            si_amount(dim, "A"),
            si_amount(lit, "A")
        ),
        Light::Off => format!("off needs the average at or below {}", si_amount(dim, "A")),
    };
    let how = match end.state {
        Light::Lit => "is lit",
        Light::Dim => "glows dimly",
        Light::Off => "is off",
    };
    format!(
        "{part} carries {} averaged over the last {} and {how}. {need}. Check the circuit with snapshot.",
        amperes_text(end.amperes, lit, dim),
        crate::duration::shown(end.over_ps),
    )
}

/// Three significant figures. From 0.1 mA up this is milliamps, so 0.34 mA rather than 340 uA.
/// Trailing zeros are dropped. When that rounding would fall in another light state than the
/// exact current, more digits are kept so the printed number stays in the real state. The
/// state is a strict `>` of each threshold, the same rule as [`Light::from_average`].
fn amperes_text(amperes: f64, lit: f64, dim: f64) -> String {
    let state = Light::from_average(amperes, lit, dim);
    let abs = amperes.abs();
    let (scale, unit) = if abs == 0.0 || abs >= 1e-4 {
        (1e-3, "mA")
    } else if abs >= 1e-6 {
        (1e-6, "uA")
    } else if abs >= 1e-9 {
        (1e-9, "nA")
    } else {
        (1.0, "A")
    };
    let value = amperes / scale;
    let start = if value.abs() >= 100.0 {
        0
    } else if value.abs() >= 10.0 {
        1
    } else {
        2
    };
    for extra in 0..=16 {
        let digits = start + extra;
        let rendered = format!("{value:.digits$}");
        let text = if rendered.contains('.') {
            rendered
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string()
        } else {
            rendered
        };
        if printed_state(&text, scale, lit, dim) == Some(state) {
            return format!("{text} {unit}");
        }
    }
    format!("{value} {unit}")
}

/// The light state of the number `text` denotes, in the unit `scale` amperes per unit.
fn printed_state(text: &str, scale: f64, lit: f64, dim: f64) -> Option<Light> {
    let value: f64 = text.parse().ok()?;
    Some(Light::from_average(value * scale, lit, dim))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(t_ms: u64, amperes: f64) -> Span {
        let t_ps = t_ms * 1_000_000_000;
        Span {
            t_ps,
            integral: amperes * t_ps as f64,
            instant: amperes,
        }
    }

    #[test]
    fn a_step_inside_the_window_averages_to_the_sum() {
        // 80 ms at 20 mA, then 10 ms at 20 mA and 10 ms at 0. The 20 ms window is the last two
        // spans, so the earlier charge is outside the average. The last instant is 0 A.
        let ms = 1_000_000_000u64;
        let high = 0.02;
        let before_ps = 80 * ms;
        let high_ps = 10 * ms;
        let low_ps = 10 * ms;
        let before = high * before_ps as f64;
        let charge = high * high_ps as f64;
        let samples: VecDeque<Span> = [
            Span {
                t_ps: 0,
                integral: 0.0,
                instant: high,
            },
            Span {
                t_ps: before_ps,
                integral: before,
                instant: high,
            },
            Span {
                t_ps: before_ps + high_ps,
                integral: before + charge,
                instant: 0.0,
            },
        ]
        .into_iter()
        .collect();
        let now = before_ps + high_ps + low_ps;
        let (amperes, over) = average(&samples, now, before + charge, 0.0);
        let expect = charge / (high_ps + low_ps) as f64;
        assert!((amperes - expect).abs() < 1e-12, "{amperes} vs {expect}");
        assert_eq!(over, BRIGHTNESS_WINDOW.as_ps());
    }

    #[test]
    fn a_young_session_averages_since_t_0_and_an_instant_is_the_current() {
        let samples: VecDeque<Span> = [span(0, 0.0)].into_iter().collect();
        let (amperes, over) = average(&samples, 0, 0.0, 3.4e-4);
        assert_eq!((amperes, over), (3.4e-4, 0));
        let now = 4_000_000_000;
        let (amperes, over) = average(&samples, now, 3.4e-4 * now as f64, 3.4e-4);
        assert!((amperes - 3.4e-4).abs() < 1e-12, "{amperes}");
        assert_eq!(over, now);
    }

    #[test]
    fn the_first_window_uses_the_current_at_t_0() {
        let samples: VecDeque<Span> = [span(0, 3.5e-4), span(20, 3.5e-4)].into_iter().collect();
        let (amperes, over) = average(&samples, 0, 0.0, 3.5e-4);
        assert_eq!((amperes, over), (3.5e-4, 0));
        assert_eq!(Light::from_average(amperes, 0.002, 0.0001), Light::Dim);
        let now = 20_000_000_000;
        let (amperes, over) = average(&samples, now, 3.5e-4 * now as f64, 3.5e-4);
        assert_eq!(over, BRIGHTNESS_WINDOW.as_ps());
        assert_eq!(amperes, 3.5e-4);
    }

    /// Samples every 1 ms through `until_ms`. The window average at each sample is `avg_at`.
    fn series(until_ms: u64, avg_at: impl Fn(u64) -> f64) -> VecDeque<Span> {
        let mut integral = vec![0.0; until_ms as usize + 1];
        for ms in 1..=until_ms {
            let avg = avg_at(ms);
            let t_ps = ms as f64 * 1_000_000_000.0;
            if ms >= 20 {
                integral[ms as usize] = integral[ms as usize - 20] + avg * 20_000_000_000.0;
            } else {
                integral[ms as usize] = avg * t_ps;
            }
        }
        (0..=until_ms)
            .map(|ms| Span {
                t_ps: ms * 1_000_000_000,
                integral: integral[ms as usize],
                instant: avg_at(ms),
            })
            .collect()
    }

    fn flat(amperes: f64, until_ms: u64) -> VecDeque<Span> {
        series(until_ms, |_| amperes)
    }

    /// Low for `low_ms`, then high at `peak` for `high_ms`, repeating. The level on the
    /// millisecond that ends at a sample is the level before that sample.
    fn square(low_ms: u64, high_ms: u64, peak: f64, until_ms: u64) -> VecDeque<Span> {
        let period = low_ms + high_ms;
        series(until_ms, |t| {
            if t == 0 {
                return 0.0;
            }
            let from = t.saturating_sub(20);
            let mut on = 0u64;
            for k in (from + 1)..=t {
                if (k - 1) % period >= low_ms {
                    on += 1;
                }
            }
            peak * on as f64 / (t - from) as f64
        })
    }

    fn lamp_log(path: &str, samples: VecDeque<Span>) -> Log {
        Log {
            lamps: vec![Lamp {
                path: path.into(),
                column: "#led1.i".parse().expect("a current ref"),
                volts: None,
                lit: 0.002,
                dim: 0.0001,
            }],
            samples: vec![samples],
            lives: vec![Life::default()],
            held: vec![Held {
                shown: Light::Off,
                since: None,
            }],
        }
    }

    fn reading(log: &Log, ms: u64) -> Glow {
        let lamp = &log.lamps[0];
        let t_ps = ms * 1_000_000_000;
        let span = log.samples[0]
            .iter()
            .rev()
            .find(|span| span.t_ps <= t_ps)
            .expect("a sample");
        let (amperes, over_ps) = average(&log.samples[0], span.t_ps, span.integral, span.instant);
        Glow {
            state: Light::from_average(amperes, lamp.lit, lamp.dim),
            amperes,
            over_ps,
        }
    }

    fn hint(log: &Log, want: Light) -> Option<String> {
        let end_ms = log.samples[0].back().expect("a sample").t_ps / 1_000_000_000;
        log.steady_hint(0, want, reading(log, end_ms))
    }

    fn measured(part: &str, current: &str, how: &str, need: &str) -> String {
        format!(
            "{part} carries {current} averaged over the last 20ms and {how}. {need}. Check the circuit with snapshot."
        )
    }

    #[test]
    fn a_full_window_names_the_measured_average_for_lit_dim_and_off() {
        let dim = lamp_log("led1", flat(3.4156866910256e-4, 40));
        assert_eq!(
            hint(&dim, Light::Lit).unwrap(),
            measured(
                "led1",
                "0.34 mA",
                "glows dimly",
                "lit needs the average above 2 mA",
            )
        );
        let first = lamp_log("led10k", flat(3.5e-4, 20));
        assert_eq!(
            hint(&first, Light::Lit).unwrap(),
            measured(
                "led10k",
                "0.35 mA",
                "glows dimly",
                "lit needs the average above 2 mA",
            )
        );
        let lit = lamp_log("led220", flat(0.0139, 40));
        assert_eq!(
            hint(&lit, Light::Off).unwrap(),
            measured(
                "led220",
                "13.9 mA",
                "is lit",
                "off needs the average at or below 100 uA",
            )
        );
        assert_eq!(
            hint(&lit, Light::Dim).unwrap(),
            measured(
                "led220",
                "13.9 mA",
                "is lit",
                "dim needs the average above 100 uA and at or below 2 mA",
            )
        );
        let from_zero = lamp_log("led220", flat(0.0139, 30));
        assert_eq!(
            hint(&from_zero, Light::Off).unwrap(),
            hint(&lit, Light::Off).unwrap()
        );
        let off = lamp_log("led1", flat(3.76e-5, 40));
        assert_eq!(
            hint(&off, Light::Lit).unwrap(),
            measured(
                "led1",
                "37.6 uA",
                "is off",
                "lit needs the average above 2 mA",
            )
        );
    }

    #[test]
    fn a_short_window_asks_for_a_longer_step_and_a_moving_one_names_its_average() {
        let young = lamp_log("led1", flat(1e-3, 5));
        assert!(hint(&young, Light::Lit).is_none());
        let moving = lamp_log("led1", series(40, |ms| 1e-3 + 0.5e-3 * (ms as f64) / 40.0));
        assert_eq!(
            hint(&moving, Light::Lit).unwrap(),
            measured(
                "led1",
                "1.5 mA",
                "glows dimly",
                "lit needs the average above 2 mA",
            )
        );
    }

    #[test]
    fn a_pulse_between_equal_windows_names_the_end_average() {
        let peak = 3.242585439509286e-3;
        let half = measured(
            "led1",
            "1.62 mA",
            "glows dimly",
            "lit needs the average above 2 mA",
        );
        let log = lamp_log("led1", square(20, 20, peak, 50));
        assert_eq!(reading(&log, 40).state, Light::Lit);
        assert_eq!(reading(&log, 50).state, Light::Dim);
        assert_eq!(hint(&log, Light::Lit).unwrap(), half);

        let crossed = lamp_log(
            "led1",
            series(50, |ms| if ms == 40 { 2.01e-3 } else { 1.99e-3 }),
        );
        assert_eq!(reading(&crossed, 40).state, Light::Lit);
        assert_eq!(
            hint(&crossed, Light::Lit).unwrap(),
            measured(
                "led1",
                "1.99 mA",
                "glows dimly",
                "lit needs the average above 2 mA",
            )
        );
    }

    #[test]
    fn a_ten_millisecond_square_wave_names_its_average_on_a_full_window() {
        let peak = 3.242585439509286e-3;
        let named = measured(
            "led1",
            "1.62 mA",
            "glows dimly",
            "lit needs the average above 2 mA",
        );
        for until in [30, 40, 50, 60] {
            let log = lamp_log("led1", square(10, 10, peak, until));
            assert_eq!(hint(&log, Light::Lit).unwrap(), named, "until {until} ms");
        }
    }

    /// 1650 ohm is lit at 2.0001 mA. Three figures print `2 mA`, which reads as dim.
    /// 36440 ohm is dim at 100.025 uA. Three figures print `0.1 mA`, which reads as off.
    #[test]
    fn a_current_next_to_a_threshold_keeps_enough_digits_to_stay_in_its_state() {
        let lit = 0.0020001029114928505;
        let dim = 0.00010002478304662982;
        let glow = |amperes: f64| Glow {
            state: Light::from_average(amperes, 0.002, 0.0001),
            amperes,
            over_ps: BRIGHTNESS_WINDOW.as_ps(),
        };
        assert_eq!(glow(lit).state, Light::Lit);
        assert_eq!(glow(dim).state, Light::Dim);
        assert_eq!(
            steady_sentence("led1", Light::Dim, glow(lit), 0.002, 0.0001),
            measured(
                "led1",
                "2.0001 mA",
                "is lit",
                "dim needs the average above 100 uA and at or below 2 mA",
            )
        );
        assert_eq!(
            steady_sentence("led1", Light::Off, glow(dim), 0.002, 0.0001),
            measured(
                "led1",
                "0.10002 mA",
                "glows dimly",
                "off needs the average at or below 100 uA",
            )
        );
    }

    const US: u64 = 1_000_000;

    /// One segment carrying `amps(t_us)`, sampled each 1 ms up to `now_us` and read at `now_us`.
    fn segment_log(now_us: u64, amps: impl Fn(u64) -> f64) -> (VecDeque<Span>, f64, f64) {
        let mut samples = VecDeque::new();
        let mut integral = 0.0;
        for t in 0..=now_us {
            if t % 1000 == 0 {
                samples.push_back(Span {
                    t_ps: t * US,
                    integral,
                    instant: amps(t),
                });
            }
            if t < now_us {
                integral += amps(t) * US as f64;
            }
        }
        (samples, integral, amps(now_us))
    }

    fn seen_at(now_us: u64, waves: &[&dyn Fn(u64) -> f64]) -> Vec<bool> {
        let logs: Vec<_> = waves.iter().map(|wave| segment_log(now_us, wave)).collect();
        let segments: Vec<Segment<'_>> = logs
            .iter()
            .map(|(samples, integral, instant)| Segment {
                samples,
                integral: *integral,
                instant: *instant,
            })
            .collect();
        seen(&segments, now_us * US, 2e-4)
    }

    #[test]
    fn a_static_change_shows_at_the_next_sample_without_the_old_segment() {
        let old = |t: u64| if t < 400_080 { 0.01 } else { 0.0 };
        let new = |t: u64| if t < 400_080 { 0.0 } else { 0.01 };
        assert_eq!(seen_at(400_000, &[&old, &new]), [true, false]);
        for now in [401_000, 403_000, 410_000, 425_000] {
            assert_eq!(seen_at(now, &[&old, &new]), [false, true], "at {now} us");
        }
        let dark = |t: u64| if t < 400_080 { 0.01 } else { 0.0 };
        assert_eq!(seen_at(401_000, &[&dark]), [false]);
    }

    #[test]
    fn drive_lit_a_quarter_of_each_10_ms_holds_through_the_dark_part() {
        let lit = |t: u64| if t % 10_000 < 2_500 { 0.009 } else { 0.0 };
        let dark = |_: u64| 0.0;
        for now in (30_000..60_000).step_by(1_000) {
            assert_eq!(seen_at(now, &[&lit, &dark]), [true, false], "at {now} us");
        }
    }

    #[test]
    fn a_pulse_between_samples_counts_by_its_average() {
        // 0.1 ms at 10 mA in each 2 ms, never at a whole millisecond: 0.5 mA on average.
        let pulse = |t: u64| {
            if t % 2_000 >= 500 && t % 2_000 < 600 {
                0.01
            } else {
                0.0
            }
        };
        let faint = |_: u64| 1e-4;
        assert_eq!(seen_at(40_000, &[&pulse, &faint]), [true, false]);
    }

    #[test]
    fn an_off_grid_read_interpolates_the_exact_window_start() {
        // 0 mA for [0, 10 ms), then 10 mA for [10 ms, 40 ms].
        let mut samples = VecDeque::new();
        let mut integral = 0.0;
        let ms = 1_000_000_000u64;
        for m in 0..=30u64 {
            let instant = if m >= 10 { 0.01 } else { 0.0 };
            samples.push_back(Span {
                t_ps: m * ms,
                integral,
                instant,
            });
            if m >= 10 {
                integral += 0.01 * ms as f64;
            }
        }
        // Read at 30.5 ms: window is [10.5 ms, 30.5 ms], completely inside the 10 mA region.
        let now = 30 * ms + ms / 2;
        let integral_now = samples.back().unwrap().integral + 0.01 * (ms / 2) as f64;
        let (amperes, over_ps) = average(&samples, now, integral_now, 0.01);
        assert_eq!(over_ps, BRIGHTNESS_WINDOW.as_ps());
        assert!((amperes - 0.01).abs() < 1e-12, "{amperes}");

        // Read at 29.7 ms: window is [9.7 ms, 29.7 ms] = 0.3 ms at 0 mA + 19.7 ms at 10 mA.
        let before: VecDeque<Span> = samples
            .iter()
            .copied()
            .filter(|s| s.t_ps <= 29 * ms)
            .collect();
        let now = 29 * ms + 700_000_000;
        let integral_now = before.back().unwrap().integral + 0.01 * 700_000_000.0;
        let (amperes, over_ps) = average(&before, now, integral_now, 0.01);
        assert_eq!(over_ps, BRIGHTNESS_WINDOW.as_ps());
        let expected = 0.01 * 19.7 / 20.0;
        assert!(
            (amperes - expected).abs() < 1e-12,
            "{amperes} vs {expected}"
        );
    }
}
