//! Whether every rating of a circuit that [`super`] lists stays clear of its limit, whatever the
//! loads and the lows of the bus do.
//!
//! The limits come from [`Ratings::bounds`], so from the parts' own data, and every rating the run
//! checks is among them. Each must be answered here. A limit on a part, a pin or a net this module
//! has no reading for counts as near, so a new one keeps the bus on its edges until it has one.

use std::collections::BTreeMap;

use super::{Pull, Rails, Role, most_drawn, series, strongest_pull_up};
use crate::name::{Quantity, Ref};
use crate::netlist::{Average, Basis, Chip as ChipModel, Model, NetId, PartId, RatingKind};
use crate::observe::Columns;
use crate::ratings::{Bound, Ceiling, Ratings, Timing};

/// The share of a current or power limit the most a part reads may reach. The rest is over what
/// rounding both to 3 digits and what [`Rails::span`] leaves out make.
const MOST_SHARE: f64 = 0.98;

/// Volt, more than what [`Rails::span`] leaves out, such as what the chip's pins leak.
const SLACK: f64 = 1e-3;

/// Volt, more than what rounding a supply and its limit to 3 digits leaves between them.
const OVER: f64 = 0.1;

/// The bus: its lines, and what each hangs from with the chips' own pull-ups off and on.
pub(in crate::mcu) struct Bus<'a> {
    pub(in crate::mcu) lines: [NetId; 2],
    pub(in crate::mcu) hangs: &'a [[Vec<Pull>; 2]],
}

impl Rails<'_> {
    /// Whether each rating is on one side of its limit wherever the loads and lows of `bus` take
    /// the rails. A line may be clearly over its ceiling, as [`Rails::is_clear`] says, and a chip
    /// off the bus clearly under the supply it needs, as a DevKitC's pixel is.
    pub(in crate::mcu) fn all_clear(&self, bus: &Bus) -> bool {
        let netlist = self.board.netlist;
        let columns = Columns::new(netlist);
        let nets: BTreeMap<usize, NetId> = (netlist.nets())
            .map(|(net, _)| (columns.net(net), net))
            .collect();
        let ratings = Ratings::new(netlist, self.board.actives, &[], &columns, Timing::Run);
        let bounds = ratings.bounds();
        (bounds.iter()).all(|(of, bound)| self.is_inside(bus, &nets, of, bound) == Some(true))
    }

    /// `None` where nothing here says what it reads.
    fn is_inside(
        &self,
        bus: &Bus,
        nets: &BTreeMap<usize, NetId>,
        of: &Ref,
        bound: &Bound,
    ) -> Option<bool> {
        match *bound {
            Bound::Most { kind, most, basis } => {
                Some(self.reads(bus, of, kind, basis)? <= MOST_SHARE * most)
            }
            Bound::Window {
                net,
                vcc,
                gnd,
                below,
                above,
            } => {
                let [net, vcc, gnd] = [net, vcc, gnd].map(|column| nets[&column]);
                let [low, high] = self.reach(bus, net)?;
                let [ground, lift] = self.reach(bus, gnd)?;
                if below.is_some_and(|below| low - lift < SLACK - below) {
                    return Some(false);
                }
                let line = bus.lines.iter().position(|&line| line == net);
                let hangs_from = |vcc| vcc == self.board.main() && self.hangs(net);
                match above {
                    None => Some(true),
                    Some(ceiling) if let Some(lane) = line => {
                        let mut clear = (bus.hangs[lane].iter())
                            .map(|pulls| self.is_clear(pulls, ceiling, vcc));
                        clear.try_fold(true, |all, clear| Some(all && clear?))
                    }
                    Some(Ceiling::OverSupply(margin)) if hangs_from(vcc) => Some(margin > SLACK),
                    Some(Ceiling::OverSupply(margin)) => {
                        Some(high < self.reach(bus, vcc)?[0] + margin - SLACK)
                    }
                    Some(Ceiling::Fixed(most)) => {
                        Some(high - ground < most - SLACK || low - lift > most + OVER)
                    }
                }
            }
            Bound::Supply { net, gnd, least } => {
                let [low, high] = self.reach(bus, nets[&net])?;
                let off_the_bus = match of {
                    Ref::Pin(part, _) => {
                        let model = &self
                            .board
                            .netlist
                            .part(self.board.netlist.part_id(part)?)
                            .model;
                        !model.pins().contains(&bus.lines[0])
                    }
                    _ => false,
                };
                let grounded = nets[&gnd] == NetId::GROUND;
                Some(grounded && (low > least + SLACK || (off_the_bus && high < least - SLACK)))
            }
            Bound::Drive => None,
            // Every supply is on in each of the circuits listed.
            Bound::Temperature => Some(true),
        }
    }

    /// Whether `net` is a pin of the microcontroller that only the parts on its own supply hold up,
    /// so it never stands over that.
    fn hangs(&self, net: NetId) -> bool {
        use Role::*;
        matches!(
            self.board.role(net),
            Some(Reset | Boot | D13 | D0 | Crystal | Aref | Pin | Signal(..))
        )
    }

    /// Volt, the least and the most of `net`.
    fn reach(&self, bus: &Bus, net: NetId) -> Option<[f64; 2]> {
        let main = self.spans[&self.board.main()];
        let most = self
            .spans
            .values()
            .fold(0.0, |most: f64, span| most.max(span[1]));
        Some(match self.board.role(net)? {
            Role::Ground | Role::Board | Role::Rail | Role::Strap(_) => self.span(net)?,
            Role::Supply => {
                let volts = super::steady_volts(self.board.supply)?;
                [
                    volts - (series(self.board.supply) + super::FUSE_OHMS) * self.from,
                    volts,
                ]
            }
            Role::Line => {
                let lane = bus.lines.iter().position(|&line| line == net)?;
                let level = |pulls: &Vec<Pull>| {
                    let (mut amps, mut siemens) = (0.0, 0.0);
                    for &(rail, to) in pulls {
                        amps += self.span(rail)?[1] * to;
                        siemens += to;
                    }
                    Some(amps / siemens)
                };
                let mut levels = bus.hangs[lane].iter().map(level);
                [
                    0.0,
                    levels.try_fold(0.0, |most: f64, level| Some(most.max(level?)))?,
                ]
            }
            // The USB chip's lows sit a fixed voltage under the chip's supply.
            Role::D0 | Role::Signal(..) => [(main[0] + self.board.lowest).min(0.0), main[1]],
            Role::Reset | Role::Boot | Role::D13 | Role::Crystal | Role::Aref | Role::Pin => {
                [0.0, main[1]]
            }
            Role::Led | Role::Unfed => [0.0, most],
        })
    }

    /// The most ampere or watt `of` reads.
    fn reads(&self, bus: &Bus, of: &Ref, kind: RatingKind, basis: Basis) -> Option<f64> {
        let netlist = self.board.netlist;
        let id = match of {
            Ref::Quantity(part, Quantity::I | Quantity::Iout | Quantity::P) | Ref::Pin(part, _) => {
                netlist.part_id(part)?
            }
            _ => return None,
        };
        let main = self.spans[&self.board.main()];
        let model = &netlist.part(id).model;
        if let (Model::Chip(chip), Ref::Pin(_, pin)) = (model, of) {
            return self.through_pin(bus, id, chip, pin.as_str());
        }
        let nets = model.pins();
        let role = |k: usize| self.board.role(nets[k]);
        let of_kind = |amps: f64, watts: f64| match kind {
            RatingKind::Current => amps,
            RatingKind::Power => watts,
        };
        // Across a part of two pins, either way.
        let across = |a: usize, b: usize| {
            let ([low, high], [least, most]) =
                (self.reach(bus, nets[a])?, self.reach(bus, nets[b])?);
            Some((high - least).max(most - low))
        };
        Some(match model {
            Model::LinearRegulator(reg) => {
                let [input, output, _] = reg.pins;
                // One the board isn't fed through gives nothing.
                let amps = match self.board.role(input)? {
                    Role::Unfed => 0.0,
                    _ => self.amps.get(&output).copied().unwrap_or(0.0),
                };
                let into = amps * (1.0 + reg.ground_current_ratio.si.get())
                    + reg.quiescent_current.si.get();
                let [least, _] = self.span(output)?;
                of_kind(amps, self.reach(bus, input)?[1] * into - least * amps)
            }
            Model::VoltageSource(source) => match role(0)? {
                Role::Supply if kind == RatingKind::Current => self.from,
                Role::Signal(ohms, _) if kind == RatingKind::Current => main[1] / ohms,
                _ if kind == RatingKind::Current => main[1] / series(source),
                _ => return None,
            },
            Model::Resistor(r) => {
                let ohms = r.resistance.fixed()?.si.get();
                match (role(0)?, role(1)?) {
                    (Role::Supply | Role::Board, Role::Supply | Role::Board) => {
                        of_kind(self.from, self.from * self.from * ohms)
                    }
                    _ => {
                        let volts = across(0, 1)?;
                        of_kind(volts / ohms, volts * volts / ohms)
                    }
                }
            }
            Model::Potentiometer(pot) => {
                let volts = across(0, 2)?;
                let ohms = pot.resistance.si.get();
                of_kind(volts / ohms, volts * volts / ohms)
            }
            Model::Led(led) => {
                // Its resistor, from what may stand highest.
                let mut resistors = netlist.parts().filter_map(|(_, part)| match &part.model {
                    Model::Resistor(r) if r.pins.contains(&nets[0]) => Some(r),
                    _ => None,
                });
                let r = resistors.next()?;
                let from = r.pins[usize::from(r.pins[0] == nets[0])];
                let (volts, ohms) = (self.reach(bus, from)?[1], r.resistance.fixed()?.si.get());
                // It drops at least what it does at the least current it can carry.
                let least = ((volts - led.drop_at(volts / ohms)) / ohms).max(0.0);
                let amps = (volts - led.drop_at(least)) / ohms;
                of_kind(amps, amps * led.drop_at(amps))
            }
            Model::Diode(diode) => match (role(0)?, role(1)?) {
                (Role::Supply, _) => of_kind(self.from, self.from * diode.drop_at(self.from)),
                (Role::Unfed, _) => 0.0,
                // It holds up a pin from the chip's supply.
                (Role::Board, _) => {
                    let amps = main[1] / diode.series_resistance.si.get();
                    of_kind(amps, main[1] * amps)
                }
                // From a pin a capacitor holds while the supply under it falls.
                (_, Role::Board) => {
                    let volts = main[1] - main[0];
                    let law = |amps: f64| diode.drop_at(amps) < volts;
                    let amps = (0..60)
                        .map(|k| libm::exp2(-f64::from(k)))
                        .find(|&amps| law(amps));
                    let amps = 2.0 * amps.unwrap_or(0.0);
                    of_kind(amps, amps * volts)
                }
                _ => return None,
            },
            // A button takes what holds its net up, and what a capacitor there holds.
            Model::Switch(switch) => {
                let net = nets[usize::from(nets[0] == NetId::GROUND)];
                let on = switch.on_resistance.si.get();
                let (mut held, mut farads) = (0.0, 0.0);
                for (_, part) in netlist.parts() {
                    match &part.model {
                        Model::Resistor(r) if r.pins.contains(&net) => {
                            held += main[1] / r.resistance.fixed()?.si.get();
                        }
                        Model::Diode(d) if d.pins[1] == net => {
                            held += main[1] / d.series_resistance.si.get();
                        }
                        Model::Capacitor(c) if c.pins.contains(&net) => {
                            farads += c.capacitance.si.get();
                        }
                        _ => {}
                    }
                }
                let amps = match basis {
                    _ if farads == 0.0 => held,
                    Basis::Peak => held + main[1] / on,
                    Basis::Sustained { tau_ps, average } => {
                        let tau = tau_ps as f64 * 1e-12;
                        held + match average {
                            Average::Mean => main[1] * farads / tau,
                            Average::Rms => main[1] * libm::sqrt(farads / (2.0 * on * tau)),
                        }
                    }
                };
                of_kind(amps, amps * amps * on)
            }
            _ => return None,
        })
    }

    /// The most ampere through `pin` of the chip `id`: what holds the net of a signal up, or all the
    /// chip draws through a supply or ground.
    fn through_pin(&self, bus: &Bus, id: PartId, chip: &ChipModel, pin: &str) -> Option<f64> {
        let board = &self.board;
        let model = &board.netlist.part(id).model;
        let main = self.spans[&board.main()][1];
        let on = |net: NetId| -> Option<f64> {
            if let Some(lane) = bus.lines.iter().position(|&line| line == net) {
                let sum = |pulls: &Vec<Pull>| {
                    (pulls.iter())
                        .try_fold(0.0, |sum, &(rail, to)| Some(sum + self.span(rail)?[1] * to))
                };
                let mut sums = bus.hangs[lane].iter().map(sum);
                return sums.try_fold(0.0, |most: f64, sum| Some(most.max(sum?)));
            }
            let mut amps = 0.0;
            for (_, part) in board.netlist.parts() {
                match &part.model {
                    Model::Resistor(r) if r.pins.contains(&net) => {
                        amps += main / r.resistance.fixed()?.si.get();
                    }
                    Model::Diode(d) if d.pins[1] == net => {
                        amps += main / d.series_resistance.si.get();
                    }
                    Model::VoltageSource(source) if source.pins[0] == net => {
                        amps += main / series(source);
                    }
                    _ => {}
                }
            }
            Some(amps)
        };
        let k = model.pin_names().iter().position(|&name| name == pin)?;
        let net = model.pins()[k];
        let active = board
            .actives
            .iter()
            .find(|active| active.part == Some(id))?;
        if active.outputs.iter().any(|output| output.pin == net) {
            return on(net);
        }
        let mut amps = match chip {
            _ if Some(id) == board.master.part => {
                let own = (active.supply.iter()).flat_map(|supply| supply.conductances.iter());
                main * own.copied().fold(0.0, f64::max)
            }
            chip => most_drawn(chip)?,
        };
        for output in &active.outputs {
            amps += on(output.pin)?;
            amps += strongest_pull_up(output).map_or(0.0, |ohms| main / ohms);
        }
        Some(amps)
    }

    /// Whether a released line that hangs from `pulls` is clearly over `ceiling`, which may hang
    /// from `vcc`, or clearly not over it, whatever its rails' loads do. `None` for a rail
    /// that isn't among these, and for a close call.
    ///
    /// A line is over once both numbers are rounded to 3 digits, so between equal and one unit of
    /// the last digit apart, 10 mV at 3.6 V, a few tenths of a millivolt decide it. Records can't
    /// tell those, since the solution holds no low, and each low dips the rails that hold the line
    /// and the ceiling. So the line is clear only at more than one unit over or at none, with each
    /// rail anywhere between no load and all its loads and lows at once, as [`Rails::span`] gives
    /// it.
    fn is_clear(&self, pulls: &[Pull], ceiling: Ceiling, vcc: NetId) -> Option<bool> {
        let whole: f64 = pulls.iter().map(|(_, siemens)| siemens).sum();
        // The line over the ceiling is a sum of each rail's voltage by its share.
        let mut shares: BTreeMap<NetId, f64> = BTreeMap::new();
        for &(rail, siemens) in pulls {
            *shares.entry(rail).or_default() += siemens / whole;
        }
        let mut limit = match ceiling {
            Ceiling::Fixed(limit) => limit,
            Ceiling::OverSupply(margin) => {
                *shares.entry(vcc).or_default() -= 1.0;
                margin
            }
        };
        let (mut least, mut most) = (-limit, -limit);
        for (rail, share) in shares {
            let [low, high] = match rail {
                NetId::GROUND => [0.0; 2],
                rail => self.span(rail)?,
            };
            least += (share * low).min(share * high);
            most += (share * low).max(share * high);
        }
        if matches!(ceiling, Ceiling::OverSupply(_)) {
            limit += self.span(vcc)?[1];
        }
        let line = limit + most.max(0.0);
        let unit = libm::pow(10.0, libm::floor(libm::log10(line)) - 2.0);
        Some(least > unit + SLACK || most < -SLACK)
    }
}
