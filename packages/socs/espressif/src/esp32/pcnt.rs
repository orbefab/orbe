//! The pulse counter (PCNT): 8 units, each a signed 16-bit counter that two channels move.
//!
//! A channel looks at the edges of its signal, and `POS_MODE` and `NEG_MODE` say what a rise and
//! a fall do to the counter: up, down or nothing. `HCTRL_MODE` and `LCTRL_MODE` say what the level
//! of its control input makes of that: as it is, the other way round or nothing. The counter
//! goes back to 0 as it reaches `CNT_H_LIM` or `CNT_L_LIM`. The limits and the thresholds take
//! effect as the counter is cleared, as `pcnt_new_unit` of IDF's driver says of this block.
//!
//! With `FILTER_EN` a pulse shorter than `FILTER_THRES` APB clocks on any of the four inputs is
//! dropped, so a longer one counts that much later. Reaching a limit, either threshold or 0 raises
//! the unit's interrupt while its bit in `CONF0` is set, and the unit's status then tells what the
//! last interrupt was for, as the manual words it. A step to a limit raises the limit's alone.
//!
//! ESP32 TRM v5.9, chapter 23, and IDF v5.5.5, `components/soc/esp32/register/soc/pcnt_reg.h` and
//! `pcnt_struct.h`, and `components/esp_driver_pcnt/src/pulse_cnt.c`.

use super::blocks::Refused;
use crate::s3::Tick;

pub(crate) const BASE: u32 = 0x3ff5_7000;
const PART: &str = "the pulse counter (PCNT)";
const UNITS: usize = 8;

const CONF: std::ops::Range<u32> = 0x00..0x60;
const COUNT: u32 = 0x60;
const INT_RAW: u32 = 0x80;
const INT_ST: u32 = 0x84;
const INT_ENA: u32 = 0x88;
const INT_CLR: u32 = 0x8c;
const STATUS: u32 = 0x90;
const CTRL: u32 = 0xb0;
const DATE: u32 = 0xfc;
const DATE_VALUE: u32 = 0x1412_2600;

/// `CONF0`: a filter of 16 clocks, and the zero and limit events on.
const CONF0_RESET: u32 = 0x3c10;
const FILTER_THRES: u32 = 0x3ff;
const FILTER_EN: u32 = 1 << 10;
/// The first of a channel's four modes: `NEG_MODE`, then `POS_MODE`, `HCTRL_MODE` and
/// `LCTRL_MODE`, 2 bits each.
const MODES: [u32; 2] = [16, 24];
/// Every unit held at 0.
const CTRL_RESET: u32 = 0x5555;
/// The bits of `CTRL`: two for each unit, and `PCNT_CLK_EN`.
const CTRL_BITS: u32 = 0x1_ffff;

/// The events, as a unit's status holds them.
const THRES1: u32 = 1 << 2;
const THRES0: u32 = 1 << 3;
const L_LIM: u32 = 1 << 4;
const H_LIM: u32 = 1 << 5;
const ZERO: u32 = 1 << 6;
/// Each event's bit in `CONF0`.
const EVENTS: [(u32, u32); 5] = [
    (1 << 11, ZERO),
    (1 << 12, H_LIM),
    (1 << 13, L_LIM),
    (1 << 14, THRES0),
    (1 << 15, THRES1),
];

/// `PCNT_SIG_CH0_INn_IDX`. `SIG_CH1`, `CTRL_CH0` and `CTRL_CH1` follow it, which is the order of
/// a unit's inputs here. `components/soc/esp32/include/soc/gpio_sig_map.h`.
const fn signal(unit: usize) -> usize {
    if unit < 5 {
        39 + 4 * unit
    } else {
        51 + 4 * unit
    }
}

/// One input behind its filter.
#[derive(Clone, Copy, Debug, Default)]
struct Input {
    level: bool,
    /// The level the counter sees, and when it sees the other one.
    seen: bool,
    turns: Option<Tick>,
}

#[derive(Clone, Copy, Debug)]
struct Unit {
    conf: [u32; 3],
    /// `CONF1` and `CONF2` as the last clear took them.
    marks: [u32; 2],
    count: i16,
    status: u32,
    inputs: [Input; 4],
}

impl Unit {
    fn mode(&self, channel: usize, mode: u32) -> u32 {
        self.conf[0] >> (MODES[channel] + 2 * mode) & 0x3
    }

    /// Whether an edge on `channel` can move the counter.
    fn follows(&self, channel: usize) -> bool {
        [0, 1]
            .iter()
            .any(|&edge| matches!(self.mode(channel, edge), 1 | 2))
    }

    /// What an edge to `level` on `channel` does to the counter.
    fn edge(&self, channel: usize, level: bool) -> i16 {
        let step = match self.mode(channel, u32::from(level)) {
            1 => 1,
            2 => -1,
            _ => 0,
        };
        let control = self.inputs[2 + channel].seen;
        match self.mode(channel, 3 - u32::from(control)) {
            0 => step,
            1 => -step,
            _ => 0,
        }
    }

    /// The two thresholds (0) or the high limit and the low one (1).
    fn marks(&self, of: usize) -> [i16; 2] {
        [self.marks[of] as i16, (self.marks[of] >> 16) as i16]
    }

    /// Moves the counter by `step`, and returns the events that raise the interrupt.
    fn moves(&mut self, step: i16) -> u32 {
        let from = i32::from(self.count);
        // Past an end of the counter's 16 bits lies a limit, whatever the step.
        let to = from + i32::from(step);
        let [thres0, thres1] = self.marks(0).map(i32::from);
        let [high, low] = self.marks(1).map(i32::from);
        let mut events = if to == thres0 { THRES0 } else { 0 };
        events |= if to == thres1 { THRES1 } else { 0 };
        self.count = if step > 0 && to >= high {
            events |= H_LIM;
            0
        } else if step < 0 && to <= low {
            events |= L_LIM;
            0
        } else {
            events |= if to == 0 { ZERO } else { 0 };
            to as i16
        };
        let mode = match self.count {
            0 => u32::from(from < 0),
            count if count < 0 => 2,
            _ => 3,
        };
        let on = EVENTS.iter().filter(|event| self.conf[0] & event.0 != 0);
        let events = events & on.fold(0, |on, event| on | event.1);
        let last = if events != 0 {
            events
        } else {
            self.status & !0x3
        };
        self.status = last | mode;
        events
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Pcnt {
    /// The ticks of an APB clock.
    apb: u64,
    units: [Unit; UNITS],
    raw: u32,
    int_ena: u32,
    ctrl: u32,
}

impl Pcnt {
    pub(crate) fn new(apb: u64) -> Pcnt {
        let unit = Unit {
            conf: [CONF0_RESET, 0, 0],
            marks: [0; 2],
            count: 0,
            status: 0,
            inputs: [Input::default(); 4],
        };
        Pcnt {
            apb,
            units: [unit; UNITS],
            raw: 0,
            int_ena: 0,
            ctrl: CTRL_RESET,
        }
    }

    /// Follows a change of the APB clock.
    pub(crate) fn reclock(&mut self, apb: u64) -> Result<(), Refused> {
        if apb != self.apb && self.next().is_some() {
            let what = "a change of the clock while its filter holds an edge back";
            return Err(Refused::Setting(PART, what));
        }
        self.apb = apb;
        Ok(())
    }

    /// The peripheral inputs whose edges and levels count, one bit for each signal.
    pub(crate) fn listening(&self) -> u128 {
        let mut signals = 0;
        for (index, unit) in self.units.iter().enumerate() {
            for channel in [0, 1] {
                let inputs = u128::from(unit.follows(channel)) * 0b101;
                signals |= inputs << (signal(index) + channel);
            }
        }
        signals
    }

    pub(crate) fn interrupt(&self) -> bool {
        self.raw & self.int_ena != 0
    }

    /// Whether unit `index` is neither held at 0 nor paused.
    fn runs(&self, index: usize) -> bool {
        self.ctrl >> (2 * index) & 0x3 == 0
    }

    /// Whether an edge would move a counter now.
    pub(crate) fn counts(&self) -> bool {
        let mut units = self.units.iter().enumerate();
        units.any(|(index, unit)| self.runs(index) && (unit.follows(0) || unit.follows(1)))
    }

    /// The next tick at which an edge comes through a filter.
    pub(crate) fn next(&self) -> Option<Tick> {
        let inputs = self.units.iter().flat_map(|unit| &unit.inputs);
        inputs.filter_map(|input| input.turns).min()
    }

    /// Lets every edge through that is due by `now`.
    pub(crate) fn settle(&mut self, now: Tick) {
        while let Some(at) = self.next().filter(|&at| at <= now) {
            for index in 0..UNITS {
                self.step(index, at);
            }
        }
    }

    /// Lets the edges of unit `index` through that are due at `at`, the control inputs' first.
    fn step(&mut self, index: usize, at: Tick) {
        let unit = &mut self.units[index];
        let mut turned = [false; 4];
        for (input, turned) in unit.inputs.iter_mut().zip(&mut turned) {
            if input.turns.is_some_and(|turns| turns <= at) {
                (input.seen, input.turns) = (input.level, None);
                *turned = true;
            }
        }
        let edges = [0, 1].map(|channel| match turned[channel] {
            true => unit.edge(channel, unit.inputs[channel].seen),
            false => 0,
        });
        let step = edges[0] + edges[1];
        if step != 0 && self.runs(index) && self.units[index].moves(step) != 0 {
            self.raw |= 1 << index;
        }
    }

    /// Takes the levels of the inputs of `signals` at `at`.
    pub(crate) fn note(&mut self, at: Tick, signals: u128, levels: u128) {
        for index in 0..UNITS {
            if signals >> signal(index) & 0xf == 0 {
                continue;
            }
            let unit = &mut self.units[index];
            let filter = match unit.conf[0] & FILTER_EN {
                0 => 0,
                _ => u64::from(unit.conf[0] & FILTER_THRES) * self.apb,
            };
            for (slot, input) in unit.inputs.iter_mut().enumerate() {
                let bit = signal(index) + slot;
                let level = levels >> bit & 1 != 0;
                if signals >> bit & 1 != 0 && level != input.level {
                    input.level = level;
                    input.turns = (level != input.seen).then_some(Tick(at.0 + filter));
                }
            }
        }
        self.settle(at);
    }

    /// The register at `offset`, once settled.
    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        let index = |first: u32| (offset - first) as usize / 4;
        Some(match offset {
            _ if CONF.contains(&offset) => self.units[index(0) / 3].conf[index(0) % 3],
            COUNT..INT_RAW => u32::from(self.units[index(COUNT)].count as u16),
            INT_RAW => self.raw,
            INT_ST => self.raw & self.int_ena,
            INT_ENA => self.int_ena,
            INT_CLR => 0,
            STATUS..CTRL => self.units[index(STATUS)].status,
            CTRL => self.ctrl,
            DATE => DATE_VALUE,
            _ => return None,
        })
    }

    /// A store, once settled. `level` gives the level of a peripheral input.
    pub(crate) fn write(
        &mut self,
        offset: u32,
        value: u32,
        level: impl Fn(u8) -> bool,
    ) -> Option<Result<(), Refused>> {
        let before = self.listening();
        match offset {
            _ if CONF.contains(&offset) => {
                let at = offset as usize / 4;
                self.units[at / 3].conf[at % 3] = value;
            }
            INT_ENA => self.int_ena = value & 0xff,
            INT_CLR => self.raw &= !value,
            CTRL => self.ctrl = value & CTRL_BITS,
            _ => return None,
        }
        let new = self.listening() & !before;
        for (index, unit) in self.units.iter_mut().enumerate() {
            for (slot, input) in unit.inputs.iter_mut().enumerate() {
                let bit = signal(index) + slot;
                if new >> bit & 1 != 0 {
                    let level = level(bit as u8);
                    (input.level, input.seen, input.turns) = (level, level, None);
                }
            }
            if self.ctrl >> (2 * index) & 1 != 0 {
                unit.count = 0;
                unit.marks = [unit.conf[1], unit.conf[2]];
            }
        }
        for (index, unit) in self.units.iter().enumerate() {
            let [high, low] = unit.marks(1);
            let counts = self.runs(index) && (unit.follows(0) || unit.follows(1));
            if counts && (high <= 0 || low >= 0) {
                let what = "a limit that is not on its own side of 0";
                return Some(Err(Refused::Setting(PART, what)));
            }
        }
        Some(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APB: u64 = 6;
    /// Unit 6's signal on channel 1 and its control input.
    const SIGNAL: usize = signal(6) + 1;
    const CONTROL: usize = signal(6) + 3;
    const CONF6: u32 = 12 * 6;

    fn store(pcnt: &mut Pcnt, offset: u32, value: u32) {
        pcnt.write(offset, value, |_| false).unwrap().unwrap();
    }

    fn load(pcnt: &Pcnt, offset: u32) -> u32 {
        pcnt.read(offset).unwrap()
    }

    /// Unit 6 with `modes` for its channel 1, all events on, the thresholds 2 and -1, and the
    /// limits 4 and -3.
    fn unit(modes: u32, filter: u32) -> Pcnt {
        let mut pcnt = Pcnt::new(APB);
        store(&mut pcnt, CONF6, modes << MODES[1] | 0x1f << 11 | filter);
        store(&mut pcnt, CONF6 + 4, 0xffff_0002);
        store(&mut pcnt, CONF6 + 8, 0xfffd_0004);
        store(&mut pcnt, INT_ENA, 0xff);
        store(&mut pcnt, CTRL, 0);
        pcnt
    }

    fn level(pcnt: &mut Pcnt, at: u64, signal: usize, high: bool) {
        pcnt.settle(Tick(at));
        pcnt.note(Tick(at), 1 << signal, u128::from(high) << signal);
    }

    fn count(pcnt: &Pcnt) -> i16 {
        load(pcnt, COUNT + 4 * 6) as i16
    }

    #[test]
    fn each_mark_interrupts_and_the_limits_start_over() {
        // Both edges count up, and down while the control input is high.
        let mut pcnt = unit(0b00_01_01_01, 0);
        assert_eq!(pcnt.listening(), 1 << SIGNAL | 1 << CONTROL);
        let mut at = 0;
        let mut edge = |pcnt: &mut Pcnt| {
            store(pcnt, INT_CLR, 0xff);
            at += 1;
            level(pcnt, at, SIGNAL, at % 2 == 1);
            let status = load(pcnt, STATUS + 4 * 6);
            (
                count(pcnt),
                pcnt.interrupt().then_some(status & !0x3),
                status & 0x3,
            )
        };
        let up = [
            (1, None, 3),
            (2, Some(THRES0), 3),
            (3, None, 3),
            (0, Some(H_LIM), 0),
            (1, None, 3),
        ];
        assert_eq!(up, [0; 5].map(|_| edge(&mut pcnt)));
        level(&mut pcnt, 5, CONTROL, true);
        let down = [
            (0, Some(ZERO), 0),
            (-1, Some(THRES1), 2),
            (-2, None, 2),
            (0, Some(L_LIM), 1),
        ];
        assert_eq!(down, [0; 4].map(|_| edge(&mut pcnt)));
        assert_eq!(load(&pcnt, INT_RAW), 1 << 6);
    }

    #[test]
    fn a_step_of_2_past_either_end_of_16_bits_meets_the_limit() {
        for (high, low) in [(i16::MAX, i16::MIN), (i16::MAX, -i16::MAX)] {
            let mut unit = unit(0, 0).units[6];
            unit.marks[1] = u32::from(low as u16) << 16 | u32::from(high as u16);
            for (from, step, event) in [
                (high - 1, 2, H_LIM),
                (high - 2, 2, H_LIM),
                (low + 1, -2, L_LIM),
                (low + 2, -2, L_LIM),
            ] {
                unit.count = from;
                assert_eq!(unit.moves(step), event, "{from} and {step}");
                assert_eq!(unit.count, 0);
            }
            (unit.count, unit.status) = (high - 3, 0);
            assert_eq!((unit.moves(2), unit.count), (0, high - 1));
        }
    }

    #[test]
    fn a_pause_and_a_reset_drop_edges_and_new_marks_wait_for_a_clear() {
        let mut pcnt = unit(0b00_00_01_00, 0);
        level(&mut pcnt, 1, SIGNAL, true);
        store(&mut pcnt, CONF6 + 8, 0xfffd_0002);
        store(&mut pcnt, CTRL, 2 << 12);
        level(&mut pcnt, 2, SIGNAL, false);
        level(&mut pcnt, 3, SIGNAL, true);
        assert_eq!(count(&pcnt), 1);
        store(&mut pcnt, CTRL, 0);
        level(&mut pcnt, 4, SIGNAL, false);
        level(&mut pcnt, 5, SIGNAL, true);
        assert_eq!(count(&pcnt), 2, "the old limit of 4 holds");
        store(&mut pcnt, CTRL, 1 << 12);
        assert_eq!(count(&pcnt), 0);
        store(&mut pcnt, CTRL, 0);
        for at in 6..10 {
            level(&mut pcnt, at, SIGNAL, at % 2 == 1);
        }
        assert_eq!(count(&pcnt), 0, "the new one starts over at 2");
    }

    #[test]
    fn the_filter_drops_short_pulses_and_holds_long_ones_back() {
        let mut pcnt = unit(0b00_00_01_01, FILTER_EN | 100);
        level(&mut pcnt, 1_000, SIGNAL, true);
        level(&mut pcnt, 1_000 + 100 * APB - 1, SIGNAL, false);
        assert_eq!(pcnt.next(), None);
        level(&mut pcnt, 5_000, SIGNAL, true);
        assert_eq!(pcnt.next(), Some(Tick(5_000 + 100 * APB)));
        assert!(pcnt.reclock(12).is_err());
        level(&mut pcnt, 5_000 + 100 * APB, SIGNAL, false);
        assert_eq!(count(&pcnt), 1);
        pcnt.settle(Tick(9_000));
        assert_eq!(count(&pcnt), 2);
    }

    #[test]
    fn a_limit_on_the_wrong_side_of_0_is_refused() {
        let mut pcnt = Pcnt::new(APB);
        store(&mut pcnt, CONF6, 1 << MODES[1]);
        store(&mut pcnt, CONF6 + 8, 0x0004_0004);
        let refused = pcnt.write(CTRL, 0, |_| false).unwrap().unwrap_err();
        assert!(refused.to_string().contains("side of 0"));
    }
}
