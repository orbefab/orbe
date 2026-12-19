use orbe_model::{Drive, Time};

use crate::active;
use crate::diagnostic::{Diagnostic, InputLevel};
use crate::finite::Finite;
use crate::name::{Name, Ref};
use crate::near::{Approach, Limit, Near};
use crate::netlist::{Chip, Contact, Model, NetId, Netlist, PartId, Threshold};
use crate::observe::Columns;
use crate::passive::Switch;
use crate::topology::{find, unite};

/// Margin inside `VIL`/`VIH` so exact boundary voltages count as valid low/high, not indeterminate.
const BAND_MARGIN_V: f64 = 1e-6;

/// How long a driven logic input stays inside its guaranteed band, within [`BAND_HOLD_SHARE`]
/// of its supply, before it warns `chip.input_level`: 100 ns. An edge crosses the band in a few
/// nanoseconds, and a bus whose pull-up takes longer is outside its own sheet. A level a
/// firmware holds for a bit at any clock it can reach lasts longer.
pub(crate) const BAND_HOLD_PS: u64 = 100_000;

/// The share of its supply a held level stays within.
const BAND_HOLD_SHARE: f64 = 0.01;

/// A held level counts when an edge of at least this share of the supply ends it within
/// [`BAND_HOLD_PS`].
const BAND_EDGE_SHARE: f64 = 0.1;

/// A held level counts once it holds this long, 10 ms, within [`BAND_LONG_SHARE`] of its
/// supply, whatever ends it. A reset's RC creeps further than that, unless its time constant
/// is longer than about 2 s.
const BAND_LONG_PS: u64 = 10_000_000_000;

/// The share of its supply a level held for [`BAND_LONG_PS`] stays within.
const BAND_LONG_SHARE: f64 = 0.001;

/// The supply a band check starts at on a chip that rates no minimum.
const BAND_FLOOR_V: f64 = 1.0;

/// One logic input whose threshold gives where a typical part switches, so its guaranteed
/// `VIL` to `VIH` is checked.
#[derive(Clone, Debug)]
pub(crate) struct Band {
    pub(crate) pin: &'static str,
    pub(crate) net: NetId,
    pub(crate) vcc: NetId,
    pub(crate) gnd: NetId,
    /// The guaranteed `VIL` and `VIH`, then the typical falling and rising switch points, as
    /// fractions of the supply or, when `volts`, in volts over ground.
    pub(crate) low: f64,
    pub(crate) high: f64,
    pub(crate) fall: f64,
    pub(crate) rise: f64,
    pub(crate) volts: bool,
}

impl Band {
    /// A band for each of `pins`, empty when `threshold` gives no typical switch point, as on a
    /// card whose limits are the typical points themselves.
    pub(crate) fn of<const N: usize>(
        pins: [(&'static str, NetId); N],
        vcc: NetId,
        gnd: NetId,
        threshold: &Threshold,
        volts: bool,
    ) -> Vec<Band> {
        let Some((low, high)) = threshold.guaranteed() else {
            return Vec::new();
        };
        pins.into_iter()
            .map(|(pin, net)| Band {
                pin,
                net,
                vcc,
                gnd,
                low,
                high,
                fall: threshold.fall(),
                rise: threshold.rise(),
                volts,
            })
            .collect()
    }

    /// `[low, high, fall, rise]` in volts over ground at `supply`.
    fn volts_at(&self, supply: f64) -> [f64; 4] {
        let scale = if self.volts { 1.0 } else { supply };
        [self.low, self.high, self.fall, self.rise].map(|x| x * scale)
    }
}

/// The digital inputs a firmware reads while nothing drives them, and driven logic inputs held
/// in the band between their guaranteed `VIL` and `VIH`.
///
/// A chip's port pin leaks to its supply and its ground, so its net always has a DC path to
/// ground and `net.floating` never names it. With that leakage left out, the level of an input
/// whose pull-up is off and whose net reaches no supply is whatever the leakage and the noise
/// leave there: the firmware reads either level. Whether a pin is an input with its pull-up off,
/// and whether the firmware reads it, are known only while it runs, so each accepted step
/// checks them.
#[derive(Clone)]
pub(crate) struct Inputs {
    candidates: Vec<Candidate>,
    /// Logic inputs monitored for driven voltages held in `(VIL, VIH)`.
    bands: Vec<Watched>,
    /// The static graph's union-find: every part's DC paths, but an active chip's, which its
    /// drives stand in for, a capacitor's, and a switch's, which its contact stands in for.
    joined: Vec<usize>,
    /// Each switch's part and nets.
    switches: Vec<(PartId, [NetId; 2])>,
    found: Vec<Diagnostic>,
}

/// A level a logic input holds inside its band.
#[derive(Clone, Copy)]
struct Held {
    /// The level, over the chip's ground.
    anchor: f64,
    /// When the pin came to it, and its last sample there.
    since: Time,
    last: Time,
    /// Whether every sample since stayed within [`BAND_LONG_SHARE`] of the supply.
    still: bool,
    /// Whether something drove the pin's net when it came to the level. A pin a port leaves
    /// off, such as an MCU's during its reset, sits where leakage leaves it, and the edge that
    /// ends that hold is the port turning on.
    driven: bool,
}

/// A logic input's band check and its closest held approach to `VIL` or `VIH` from outside.
#[derive(Clone)]
struct Watched {
    pin: Ref,
    band: Band,
    vcc: usize,
    gnd: usize,
    col: usize,
    /// The supply the check runs at and above: the chip's rated minimum on `vcc`, or
    /// [`BAND_FLOOR_V`].
    floor: f64,
    /// The level the pin holds inside the band, while it holds it.
    held: Option<Held>,
    warned: bool,
    high: Approach,
    low: Approach,
}

/// An output of an active chip whose net holds another part's pin and reaches ground only
/// through a switch or an active chip.
#[derive(Clone)]
struct Candidate {
    active: usize,
    output: usize,
    pin: Ref,
    net: NetId,
}

impl Inputs {
    pub(crate) fn new(netlist: &Netlist, actives: &[active::Chip], columns: &Columns) -> Inputs {
        let mut joined: Vec<usize> = (0..netlist.nets().len()).collect();
        let mut switches = Vec::new();
        let mut bands_out = Vec::new();
        let is_active = |id: PartId| actives.iter().any(|chip| chip.part == Some(id));
        for (id, part) in netlist.parts() {
            let pins = part.model.pins();
            let unite_dc_paths = |joined: &mut [usize], model: &Model| {
                for &(left, right) in model.dc_paths() {
                    unite(joined, pins[left].index(), pins[right].index());
                }
            };
            match &part.model {
                Model::Switch(Switch { pins, .. }) => switches.push((id, *pins)),
                Model::Capacitor(_) => {}
                Model::Chip(chip) => match chip {
                    Chip::Max7219(_) => {
                        debug_assert!(is_active(id));
                    }
                    Chip::Atmega328p(_)
                    | Chip::SpiReplay(_)
                    | Chip::St7789(_)
                    | Chip::Ili9341(_)
                    | Chip::Gc9a01(_)
                    | Chip::St77916(_)
                    | Chip::Ssd1306(_)
                    | Chip::Sh1106(_)
                    | Chip::Hd44780I2c(_)
                    | Chip::Hd44780(_)
                    | Chip::Cst816(_)
                    | Chip::Dht22(_)
                    | Chip::Ds18b20(_)
                    | Chip::HcSr501(_)
                    | Chip::Bmp280(_)
                    | Chip::Bme280(_)
                    | Chip::Mpu6050(_)
                    | Chip::Hc595(_)
                    | Chip::Ahct125(_)
                    | Chip::HcSr04(_)
                    | Chip::Ws2812(_)
                    | Chip::PulsesReplay(_)
                    | Chip::Esp32s3(_)
                    | Chip::Sg90(_)
                    | Chip::QuadratureEncoder(_)
                    | Chip::DetentKnob(_) => {
                        debug_assert!(is_active(id));
                    }
                    #[cfg(any(test, feature = "test-live"))]
                    Chip::TestLive(_) => {
                        debug_assert!(is_active(id));
                    }
                    Chip::Ne555(_) => {
                        debug_assert!(!is_active(id));
                        unite_dc_paths(&mut joined, &part.model);
                    }
                },
                model => {
                    debug_assert!(!is_active(id));
                    unite_dc_paths(&mut joined, model);
                }
            }
        }
        for (_, part) in netlist.parts() {
            let Model::Chip(chip) = &part.model else {
                continue;
            };
            let bands = crate::chip::input_bands(chip);
            if bands.is_empty() {
                continue;
            }
            let mins = crate::chip::pin_ratings(chip)
                .map(|rated| rated.supply_mins)
                .unwrap_or_default();
            for band in bands {
                let floor = mins
                    .iter()
                    .filter(|min| min.net == band.vcc && min.gnd == band.gnd)
                    .map(|min| min.min)
                    .fold(BAND_FLOOR_V, f64::max);
                bands_out.push(Watched {
                    pin: Ref::Pin(part.name.clone(), Name::new(band.pin).expect("a pin name")),
                    vcc: columns.net(band.vcc),
                    gnd: columns.net(band.gnd),
                    col: columns.net(band.net),
                    floor,
                    band,
                    held: None,
                    warned: false,
                    high: Approach::default(),
                    low: Approach::default(),
                });
            }
        }
        let bands = bands_out;
        let ground = find(&mut joined, 0);
        let mut candidates = Vec::new();
        for (active, chip) in actives.iter().enumerate() {
            let Some(id) = chip.part else { continue };
            let part = netlist.part(id);
            for (output, out) in chip.outputs.iter().enumerate() {
                let net = out.pin;
                if find(&mut joined, net.index()) == ground {
                    continue;
                }
                let shared = netlist
                    .parts()
                    .any(|(other, part)| other != id && part.model.pins().contains(&net));
                if !shared {
                    continue;
                }
                let name = part
                    .model
                    .pin_names()
                    .iter()
                    .zip(part.model.pins())
                    .find(|&(_, &pin)| pin == net)
                    .map(|(&name, _)| name)
                    .expect("an output is on one of its chip's pins");
                candidates.push(Candidate {
                    active,
                    output,
                    pin: Ref::Pin(part.name.clone(), Name::new(name).expect("a pin name")),
                    net,
                });
            }
        }
        Inputs {
            candidates,
            bands,
            joined,
            switches,
            found: Vec::new(),
        }
    }

    fn build_joined(
        &self,
        at: Time,
        netlist: &Netlist,
        actives: &[active::Chip],
        cores: &[active::Core],
    ) -> Vec<usize> {
        let mut joined = self.joined.clone();
        for &(id, [a, b]) in &self.switches {
            let Model::Switch(switch) = &netlist.part(id).model else {
                unreachable!("a switch's part is a switch");
            };
            if *switch.schedule.before(at) == Contact::Closed {
                unite(&mut joined, a.index(), b.index());
            }
        }
        for (chip, core) in actives.iter().zip(cores) {
            for (n, (out, &drive)) in chip.outputs.iter().zip(core.drive()).enumerate() {
                if out.pull_down.is_some() && core.pulls_down(n) {
                    unite(&mut joined, out.pin.index(), out.gnd.index());
                }
                let rail = match drive {
                    Drive::High | Drive::PullUp => out.vcc,
                    Drive::Low => out.gnd,
                    Drive::Off => continue,
                };
                unite(&mut joined, out.pin.index(), rail.index());
            }
        }
        joined
    }

    /// Checks the accepted step at `at`, solved with the drives `cores` hold. `read(k, output)`
    /// is when active chip `k`'s firmware first read that output's pin since its drive last
    /// turned off, from a copy of its core that has run at least to `at`. While the drive is
    /// off at `at`, that stretch holds `at`, so a read at or before `at` was taken with the pin
    /// floating as it is now: a read under the pull-up, or before a pull-up came and went,
    /// does not count. A candidate warns once, at the first step where its drive is off and it
    /// does not pull down, its firmware has read it in that stretch by then, and its net reaches
    /// ground through neither a closed switch nor another output's drive or pull-down.
    ///
    /// Also checks each powered chip's driven logic inputs with a guaranteed band: an input
    /// that holds a level strictly inside `(VIL, VIH)`, within [`BAND_HOLD_SHARE`] of its
    /// supply, for at least [`BAND_HOLD_PS`], warns `chip.input_level` once per pin, when an
    /// edge of at least [`BAND_EDGE_SHARE`] of the supply ends the hold within
    /// [`BAND_HOLD_PS`], or the hold lasts [`BAND_LONG_PS`] within [`BAND_LONG_SHARE`]. `rows`
    /// gives the step's rows, which say whether a level one sample sees held there before it,
    /// and whether the edge that ended one was fast. A chip is powered at its rated minimum
    /// supply. A level counts only when something drove the pin's net as it came to it, so a
    /// port left off, such as an MCU's during its reset, does not warn. A driven input outside
    /// the band feeds its near mark.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sample(
        &mut self,
        at: Time,
        row: &[Finite],
        netlist: &Netlist,
        actives: &[active::Chip],
        cores: &[active::Core],
        read: impl Fn(usize, usize) -> Option<Time>,
        rows: &mut dyn crate::ratings::locate::StepRows,
    ) {
        let mut joined: Option<Vec<usize>> = None;
        let mut k = 0;
        while k < self.candidates.len() {
            let candidate = &self.candidates[k];
            let core = &cores[candidate.active];
            let pulled_down = actives[candidate.active].outputs[candidate.output]
                .pull_down
                .is_some()
                && core.pulls_down(candidate.output);
            let off = core.drive()[candidate.output] == Drive::Off && !pulled_down;
            let read_by_now =
                read(candidate.active, candidate.output).is_some_and(|first| first <= at);
            if !off || !read_by_now {
                k += 1;
                continue;
            }
            let joined =
                joined.get_or_insert_with(|| self.build_joined(at, netlist, actives, cores));
            let net = candidate.net.index();
            if find(joined, net) == find(joined, 0) {
                k += 1;
                continue;
            }
            let candidate = self.candidates.remove(k);
            self.found.push(Diagnostic::ChipFloatingInput {
                pin: candidate.pin,
                net: Ref::Net(netlist.net_name(candidate.net).clone()),
                at,
            });
        }
        for idx in 0..self.bands.len() {
            let watched = &self.bands[idx];
            let v_gnd = row[watched.gnd].get();
            let supply = row[watched.vcc].get() - v_gnd;
            if supply < watched.floor - BAND_MARGIN_V {
                let watched = &mut self.bands[idx];
                watched.held = None;
                watched.high.break_span();
                watched.low.break_span();
                continue;
            }
            let [low, high, fall, rise] = watched.band.volts_at(supply);
            let v = row[watched.col].get() - v_gnd;
            let inside = v > low + BAND_MARGIN_V && v < high - BAND_MARGIN_V;
            let flat = BAND_HOLD_SHARE * supply;
            let net = watched.band.net.index();
            // A level held inside the band ends here. It counts when a fast edge ends it, a
            // move of at least [`BAND_EDGE_SHARE`] of the supply within [`BAND_HOLD_PS`], as a
            // driver makes. A slow edge, such as a reset's RC on a soft power-up, creeps away.
            let mut found: Option<(f64, Time)> = None;
            if let Some(Held {
                anchor,
                since,
                last,
                driven,
                ..
            }) = self.bands[idx].held
                && (v - anchor).abs() > flat
            {
                let held = driven && last.as_ps().saturating_sub(since.as_ps()) >= BAND_HOLD_PS;
                let jump = (v - anchor).abs() >= BAND_EDGE_SHARE * supply;
                // The edge is fast when the level still held 100 ns before this sample, or had
                // already moved by the edge's share 100 ns into the step, as a port's edge does
                // where the step starts.
                let mut fast = || {
                    let (col, gnd) = (self.bands[idx].col, self.bands[idx].gnd);
                    let level = |row: &[Finite]| row[col].get() - row[gnd].get();
                    let back = Time::from_ps(at.as_ps().saturating_sub(BAND_HOLD_PS));
                    if back <= rows.start()
                        || rows
                            .row(back)
                            .is_some_and(|earlier| (level(earlier) - anchor).abs() <= flat)
                    {
                        return true;
                    }
                    let early = Time::from_ps(rows.start().as_ps() + BAND_HOLD_PS);
                    early < at
                        && rows.row(early).is_some_and(|row| {
                            (level(row) - anchor).abs() >= BAND_EDGE_SHARE * supply
                        })
                };
                if held && jump && !self.bands[idx].warned && fast() {
                    found = Some((anchor, last));
                }
                self.bands[idx].held = None;
            }
            if inside && !self.bands[idx].warned {
                let watched = &mut self.bands[idx];
                watched.high.break_span();
                watched.low.break_span();
                match &mut watched.held {
                    Some(held) => {
                        held.last = at;
                        held.still &= (v - held.anchor).abs() <= BAND_LONG_SHARE * supply;
                        if found.is_none()
                            && held.still
                            && held.driven
                            && at.as_ps().saturating_sub(held.since.as_ps()) >= BAND_LONG_PS
                        {
                            found = Some((held.anchor, at));
                        }
                    }
                    None => {
                        // A level a driver sets for one long step, such as a clock's high
                        // half, has one sample. The row a hold earlier inside the step says
                        // whether it held there.
                        let back = Time::from_ps(at.as_ps().saturating_sub(BAND_HOLD_PS));
                        let (col, gnd) = (watched.col, watched.gnd);
                        let held_back = back > rows.start()
                            && rows.row(back).is_some_and(|earlier| {
                                let earlier_v = earlier[col].get() - earlier[gnd].get();
                                (earlier_v - v).abs() <= flat
                            });
                        let since = if held_back { back } else { at };
                        let joined = joined
                            .get_or_insert_with(|| self.build_joined(at, netlist, actives, cores));
                        let driven =
                            find(joined, net) == find(joined, 0) && !port_off(net, actives, cores);
                        self.bands[idx].held = Some(Held {
                            anchor: v,
                            since,
                            last: at,
                            still: true,
                            driven,
                        });
                    }
                }
            } else if !inside {
                let margin = if v >= high { v - high } else { low - v };
                // Only a level something drives can be near. A pin a port leaves off sits
                // where leakage leaves it.
                let driven = margin > crate::near::NEAR_SHARE * supply || {
                    let joined = joined
                        .get_or_insert_with(|| self.build_joined(at, netlist, actives, cores));
                    find(joined, net) == find(joined, 0) && !port_off(net, actives, cores)
                };
                let watched = &mut self.bands[idx];
                if !driven {
                    watched.high.break_span();
                    watched.low.break_span();
                } else if v >= high {
                    watched.high.sample(at, v, high, margin, supply);
                    watched.low.break_span();
                } else {
                    watched.low.sample(at, v, low, margin, supply);
                    watched.high.break_span();
                }
            }
            if let Some((volts, when)) = found {
                let watched = &mut self.bands[idx];
                watched.warned = true;
                watched.held = None;
                self.found
                    .push(Diagnostic::ChipInputLevel(Box::new(InputLevel {
                        pin: watched.pin.clone(),
                        at: when,
                        volts,
                        low,
                        high,
                        fall,
                        rise,
                    })));
            }
        }
    }

    /// Each driven logic input that held within the near band of its guaranteed `VIL` or `VIH`
    /// from outside it, through the last sample.
    pub(crate) fn near(&self) -> Vec<Near> {
        self.bands
            .iter()
            .flat_map(|watched| {
                [
                    watched.high.near(Limit::LogicHigh, &watched.pin),
                    watched.low.near(Limit::LogicLow, &watched.pin),
                ]
            })
            .flatten()
            .collect()
    }

    /// One `chip.floating_input` per floating pin and one `chip.input_level` per logic input
    /// held in its guaranteed band, through the last sample.
    pub(crate) fn findings(&self) -> &[Diagnostic] {
        &self.found
    }
}

/// Whether `net` holds an active chip's port and every port on it is off, with no pull-down
/// on: the pin sits where the ports' leakage and the passives leave it, as an MCU's does
/// during its reset.
fn port_off(net: usize, actives: &[active::Chip], cores: &[active::Core]) -> bool {
    let mut any = false;
    for (chip, core) in actives.iter().zip(cores) {
        for (n, (out, &drive)) in chip.outputs.iter().zip(core.drive()).enumerate() {
            if out.pin.index() != net {
                continue;
            }
            any = true;
            if drive != Drive::Off || (out.pull_down.is_some() && core.pulls_down(n)) {
                return false;
            }
        }
    }
    any
}
