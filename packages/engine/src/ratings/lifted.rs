//! Whether only pull-up resistors lift a module's own supply past its maximum.
//!
//! A module's regulator holds its rail up and takes no current back. A bus line pulled up to a
//! higher supply, as a 5 V board's own pull-ups do, sends a little current through the module's
//! pull-ups into that rail, and a module that draws less than that climbs. What feeds the rail
//! says so, not how much: a source or a pin that drives high on the same line is a fault.

use super::*;
use crate::topology::{Feeds, Step};

/// Volt. A net this close under the rail may still push into it, as one on an unloaded rail does.
const SAME_V: f64 = 1e-3;

/// A rail over what its regulator sets by this factor is lifted by something else.
const RAISED: f64 = 1.02;

/// A module's own rail, from the regulator inside it, and what lifts it.
#[derive(Clone)]
pub(super) struct Lifted {
    rail: usize,
    gnd: usize,
    /// Volt over `gnd`, above which the rail is lifted.
    raised: f64,
    lines: Arc<Lines>,
    /// The windows of the rail and of the pins that follow it, by index, each with whether it was
    /// once outside for another reason.
    windows: Vec<(usize, bool)>,
    now: bool,
    /// Whether a pull-up fed the rail in its present spell or its last one, and whether anything
    /// else did.
    fed: [bool; 2],
}

/// What may feed each net around a module, by its columns.
struct Lines {
    supplies: Vec<usize>,
    /// From one net to another, with what is between them.
    steps: Vec<(usize, usize, Step)>,
    /// Each chip output's net and its supply's, with its chip, its gate and its index there.
    outputs: Vec<(usize, usize, usize, Option<usize>, usize)>,
}

/// The rails of `netlist` that a window of `windows` is on.
pub(super) fn rails(
    netlist: &Netlist,
    actives: &[active::Chip],
    gates: &[Option<usize>],
    columns: &Columns,
    windows: &[Window],
) -> Vec<Lifted> {
    let net = |id| columns.net(id);
    let chips = actives.iter().zip(gates).enumerate();
    let outputs = chips.flat_map(|(chip, (active, &gate))| {
        let outputs = active.outputs.iter().enumerate();
        outputs.map(move |(k, out)| (net(out.pin), net(out.vcc), chip, gate, k))
    });
    let outputs: Vec<_> = outputs.collect();
    let powered = actives.iter().flat_map(|active| &active.outputs);
    let powered: BTreeSet<NetId> = powered.map(|out| out.vcc).collect();
    let mut rails = Vec::new();
    for (_, part) in netlist.parts() {
        let Model::LinearRegulator(reg) = &part.model else {
            continue;
        };
        let module = scene_part(&part.name);
        let Feeds { supplies, steps } = crate::topology::feeds(netlist, module, &powered);
        let lines = Arc::new(Lines {
            supplies: supplies.into_iter().map(net).collect(),
            steps: (steps.into_iter())
                .map(|(from, to, step)| (net(from), net(to), step))
                .collect(),
            outputs: outputs.clone(),
        });
        let others = netlist.parts().map(|(_, other)| other);
        let outside: BTreeSet<usize> = others
            .filter(|other| scene_part(&other.name) != module)
            .flat_map(|other| other.model.pins().iter().map(|&id| net(id)))
            .collect();
        let [_, rail, gnd] = reg.pins.map(net);
        let set = reg.output_voltage.si.get();
        let on_rail = |(_, window): &(usize, &Window)| {
            matches!(&window.pin, Ref::Pin(part, _) if scene_part(part) == module)
                && matches!(window.role, Role::Rated)
                && match window.above {
                    Some(Ceiling::Fixed(max)) => max > set,
                    above => above.is_some(),
                }
                && (window.column == rail || lines.follows(window.column, rail, &outside))
        };
        let on_rail = windows.iter().enumerate().filter(on_rail);
        let windows: Vec<_> = on_rail.map(|(k, _)| (k, false)).collect();
        if !windows.is_empty() {
            rails.push(Lifted {
                rail,
                gnd,
                raised: set * RAISED,
                lines,
                windows,
                now: false,
                fed: [false; 2],
            });
        }
    }
    rails
}

impl Lines {
    /// Whether nothing but `rail` feeds `net`, on nets that nothing `outside` its module touches.
    fn follows(&self, net: usize, rail: usize, outside: &BTreeSet<usize>) -> bool {
        let mut seen = vec![net];
        let mut next = 0;
        while let Some(&net) = seen.get(next) {
            next += 1;
            if net == rail {
                continue;
            }
            if outside.contains(&net) || self.supplies.contains(&net) {
                return false;
            }
            for &(from, _, _) in self.steps.iter().filter(|step| step.1 == net) {
                if !seen.contains(&from) {
                    seen.push(from);
                }
            }
        }
        seen.contains(&rail)
    }

    /// Whether a pull-up feeds `rail` in `row`, and whether anything else does. The first
    /// resistor of a pull-up's size on the way from the rail is the module's own, and the second is
    /// the line's. What orbe cannot tell to be a pull-up counts as something else, so any part but
    /// a resistor on the way does, on or off, such as an open switch or a level shifter's
    /// transistor.
    fn feed(
        &self,
        rail: usize,
        row: &[Finite],
        cores: &[active::Core],
        states: &[chip::State],
    ) -> [bool; 2] {
        let lifts = |net: usize| net != rail && row[net].get() >= row[rail].get() - SAME_V;
        let drives = |net: usize, drive: Drive| {
            let mut outputs = self.outputs.iter().filter(|out| out.0 == net);
            outputs.any(|&(_, vcc, chip, gate, k)| {
                let off = gate.is_some_and(
                    |slot| matches!(&states[slot], chip::State::Supply(gate) if !gate.on),
                );
                lifts(vcc) && !off && cores[chip].drive()[k] == drive
            })
        };
        let [mut pulled, mut pushed] = [false; 2];
        // Each net on a way, and how many pull-ups the way crossed, up to two.
        let mut seen = vec![(rail, 0)];
        let mut next = 0;
        while let Some(&(net, crossed)) = seen.get(next) {
            next += 1;
            pushed |= drives(net, Drive::High);
            pulled |= drives(net, Drive::PullUp);
            if lifts(net) && self.supplies.contains(&net) {
                pulled |= crossed == 2;
                pushed |= crossed < 2;
                continue;
            }
            for &(from, _, step) in self.steps.iter().filter(|step| step.1 == net) {
                let way = (from, 2.min(crossed + usize::from(step == Step::PullUp)));
                pushed |= step == Step::Other;
                // The module's own lines count while they are low too, as one a transistor holds is.
                if (net == rail || lifts(from)) && !seen.contains(&way) {
                    seen.push(way);
                }
            }
        }
        [pulled, pushed]
    }
}

impl Lifted {
    /// Follows the rail and its windows through the sample they just took.
    pub(super) fn follow(
        &mut self,
        row: &[Finite],
        cores: &[active::Core],
        states: &[chip::State],
        windows: &[Window],
    ) {
        let was = self.now;
        self.now = row[self.rail].get() - row[self.gnd].get() > self.raised;
        if self.now {
            let fed = self.lines.feed(self.rail, row, cores, states);
            let before = if was { self.fed } else { [false; 2] };
            self.fed = [before[0] || fed[0], before[1] || fed[1]];
        }
        for (k, other) in &mut self.windows {
            let window = &windows[*k];
            *other |= window.over && !(window.volts > 0.0 && self.fed == [true, false]);
        }
    }

    /// Whether window `k` was only ever outside because pull-ups lifted the rail.
    pub(super) fn explains(&self, k: usize) -> bool {
        self.windows.contains(&(k, false))
    }
}
