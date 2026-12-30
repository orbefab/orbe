//! The I2C and SPI controllers, whose pads another device answers on.
//!
//! What a device puts on a pad may depend on the level the chip last put there. So no step of
//! these comes after a change of a pad the run has yet to tell of, though the cores may stand a
//! few cycles past it by then.

use std::collections::VecDeque;
use std::sync::Arc;

use super::blocks::Refused;
use super::i2c::{self, I2c};
use super::matrix;
use super::memory::Memory;
use super::outputs::NEVER;
use super::pins::Pins;
use super::records::Record;
use super::spi::{self, Around, Spi, SpiPads};
use crate::s3::Tick;
use crate::s3::i2c::Armed;

/// Each part's bit in `DPORT_PERIP_CLK_EN_REG`, with its base.
pub(crate) const CLOCKS: [(u32, u32); 4] = [
    (7, i2c::BASES[0]),
    (18, i2c::BASES[1]),
    (6, spi::BASES[0]),
    (16, spi::BASES[1]),
];

/// The bit of the part at `base`.
pub(crate) fn clock(base: u32) -> Option<u32> {
    let found = CLOCKS.iter().find(|clock| clock.1 == base);
    found.map(|clock| clock.0)
}

/// The peripheral inputs these follow, one bit for each signal.
pub(crate) const INPUTS: u128 =
    0b11 << i2c::SIGNALS[0][0] | 0b11 << i2c::SIGNALS[1][0] | 1 << spi::MISO[0] | 1 << spi::MISO[1];

/// One of the controllers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    I2c(usize),
    Spi(usize),
}

impl Part {
    fn at(base: u32) -> Part {
        let index = |bases: [u32; 2]| bases.iter().position(|&at| at == base);
        match index(i2c::BASES) {
            Some(index) => Part::I2c(index),
            None => Part::Spi(index(spi::BASES).expect("a base of `CLOCKS`")),
        }
    }
}

/// What a store to a controller reaches beside it.
pub(crate) struct Reach<'a> {
    pub(crate) pins: &'a mut Pins,
    pub(crate) memory: &'a Memory,
    /// Whether the DMA feeds SPI2 and SPI3.
    pub(crate) dma: [bool; 2],
}

/// The pads of SPI controller `index`, or `None` where its lines are inverted or on several pads.
fn lines(pins: &Pins, index: usize) -> Option<SpiPads> {
    let [sck, mosi, cs @ ..] = spi::OUTPUTS[index];
    Some(SpiPads {
        sck: pins.plain_output(sck)?,
        mosi: pins.plain_output(mosi)?,
        miso: pins.plain_input(spi::MISO[index])?,
        cs: [
            pins.plain_output(cs[0])?,
            pins.plain_output(cs[1])?,
            pins.plain_output(cs[2])?,
        ],
    })
}

/// Puts `record` in `told`, by its end.
pub(crate) fn keep(told: &mut VecDeque<Record>, record: Record) {
    let after = told.partition_point(|kept| kept.end() <= record.end());
    told.insert(after, record);
}

#[derive(Clone, Debug)]
pub(crate) struct Buses {
    i2c: [I2c; 2],
    spi: [Spi; 2],
    /// The controllers a pad gives a level to, one bit each, I2C's first.
    listening: u8,
    /// The pads whose net clocks a part that takes SPI as whole bytes, and those that hold such a
    /// part's CS or reset. Then those of the first whose part answers on MISO.
    pub(crate) whole: [u64; 3],
    /// The buses whose targets take their events whole.
    pub(crate) armed: Option<Arc<Armed>>,
    /// What was sent whole that the run has yet to tell of, by its end.
    pub(crate) told: VecDeque<Record>,
    /// The tick of the next step.
    pub(crate) next: Tick,
    /// The interrupt lines, each at the bit of its source. The cores read them far more often than
    /// they change.
    pub(crate) lines: u128,
    /// The tick of the last step or level.
    at: Tick,
    i2c_used: crate::UsedI2c,
}

impl Buses {
    /// The parts with an APB clock of `clock` ticks.
    pub(crate) fn new(clock: u64) -> Buses {
        Buses {
            i2c: [0, 1].map(|index| I2c::new(index, clock)),
            spi: [0, 1].map(|index| Spi::new(index, clock)),
            listening: 0,
            whole: [0; 3],
            armed: None,
            told: VecDeque::new(),
            next: NEVER,
            lines: 0,
            at: Tick(0),
            i2c_used: crate::UsedI2c::default(),
        }
    }

    pub(crate) fn i2c_used(&self) -> &[(u8, u8)] {
        self.i2c_used.slice()
    }

    fn plan(&mut self) {
        let [i2c, spi] = [
            self.i2c[0].next().min(self.i2c[1].next()),
            self.spi[0].next().min(self.spi[1].next()),
        ];
        self.next = i2c.min(spi);
        let i2c = self.i2c.iter().map(I2c::interrupt).zip(matrix::I2C..);
        let spi = self.spi.iter().map(Spi::interrupt).zip(matrix::SPI..);
        let lines = i2c.chain(spi);
        self.lines = lines.fold(0, |lines, (line, source)| {
            lines | u128::from(line) << source
        });
    }

    /// Follows a change of the APB clock.
    pub(crate) fn reclock(&mut self, now: Tick, clock: u64) -> Result<(), Refused> {
        self.i2c.iter_mut().for_each(|i2c| i2c.reclock(now, clock));
        for spi in &mut self.spi {
            spi.reclock(clock)?;
        }
        self.plan();
        Ok(())
    }

    /// Looks again at which inputs a pad gives a level to, and takes every level. `nets` has the
    /// pads with a net, `heard` those whose every change a part of the chip sees, and `others`
    /// those of them that a part other than these sees.
    pub(crate) fn watch(&mut self, pins: &mut Pins, nets: u64, heard: u64, others: u64, now: Tick) {
        self.at = self.at.max(now);
        for (i2c, [scl, sda]) in self.i2c.iter_mut().zip(i2c::SIGNALS) {
            let armed = self.armed.as_ref();
            let pads = pins.open_drain(scl).zip(pins.open_drain(sda));
            let pads = pads.filter(|pads| {
                let armed = armed.is_some_and(|armed| armed.pads.contains(pads));
                armed && others & (1 << pads.0 | 1 << pads.1) == 0
            });
            i2c.tell(pads, armed.map(|armed| armed.hold));
        }
        for (index, spi) in self.spi.iter_mut().enumerate() {
            let signals = spi::OUTPUTS[index];
            let reaches = |pads| signals.iter().any(|&line| pins.route(line) & pads != 0);
            let whole = pins.route(signals[0]) & self.whole[0] != 0 && !reaches(heard);
            let whole = whole.then(|| lines(pins, index)).flatten();
            let asks = pins.route(signals[0]) & self.whole[2] != 0;
            spi.watch(self.at, reaches(nets | heard), whole, asks);
        }
        self.gather();
        self.listening = 0b1111;
        self.hear(pins, now);
        let i2c = i2c::SIGNALS.map(|signals| signals.iter().any(|&line| pins.gives(line)));
        let spi = spi::MISO.map(|signal| pins.gives(signal));
        let given = i2c.into_iter().chain(spi).enumerate();
        self.listening = given.fold(0, |bits, (n, given)| bits | u8::from(given) << n);
        self.show(pins);
        self.plan();
    }

    /// Whether an I2C controller runs a list or holds its bus.
    pub(crate) fn in_transfer(&self) -> bool {
        self.i2c.iter().any(I2c::runs)
    }

    /// Tells the bytes the SPI controllers sent whole by `now`, before `pad` moves then.
    pub(crate) fn tell(&mut self, now: Tick, pad: usize) {
        for spi in &mut self.spi {
            spi.tell(now, self.whole[1] >> pad & 1 != 0);
        }
        self.gather();
    }

    fn gather(&mut self) {
        for spi in &mut self.spi {
            for transfer in spi.take_told() {
                keep(&mut self.told, Record::Spi(transfer));
            }
        }
        for wire in self.i2c.iter_mut().filter_map(I2c::wire_mut) {
            for events in wire.take_made() {
                keep(&mut self.told, Record::I2c(events));
            }
        }
    }

    /// The pads of each bus a controller tells by its events now.
    pub(crate) fn driven(&self) -> impl Iterator<Item = (u8, u8)> + '_ {
        let wires = self.i2c.iter().filter_map(I2c::wire);
        wires.map(|wire| wire.pads)
    }

    /// The targets answer the last record of `part` with `answer`.
    pub(crate) fn answered(&mut self, part: Part, answer: &[u8]) {
        match part {
            Part::I2c(index) => {
                if let Some(wire) = self.i2c[index].wire_mut() {
                    wire.answered(answer[0]);
                }
            }
            Part::Spi(index) => self.spi[index].answered(answer),
        }
        self.plan();
    }

    /// The pads whose level at `now` only a transfer told whole knows, and those of them that are
    /// high.
    pub(crate) fn hidden(&self, pins: &Pins, now: Tick) -> [u64; 2] {
        let spi = self.spi.iter().zip(spi::OUTPUTS);
        let lines =
            spi.filter_map(|(spi, signals)| Some(signals.into_iter().zip(spi.hidden(now)?)));
        let i2c = self.i2c.iter().zip(i2c::SIGNALS);
        let wires = i2c.filter_map(|(i2c, signals)| Some((i2c.wire()?, signals)));
        let wires = wires.map(|(wire, signals)| signals.into_iter().zip(wire.lines()));
        (lines.flatten())
            .chain(wires.flatten())
            .fold([0; 2], |[hidden, high], (signal, level)| {
                let [pads, up] = pins.shown(signal, level);
                [hidden | pads, high | up]
            })
    }

    /// Takes the levels of the inputs at `now`.
    pub(crate) fn hear(&mut self, pins: &Pins, now: Tick) {
        if self.listening == 0 {
            return;
        }
        self.at = self.at.max(now);
        for (index, i2c) in self.i2c.iter_mut().enumerate() {
            if self.listening >> index & 1 != 0 {
                let levels = i2c::SIGNALS[index].map(|signal| pins.input_signal(signal));
                i2c.note(self.at, levels);
            }
        }
        for (index, spi) in self.spi.iter_mut().enumerate() {
            if self.listening >> (2 + index) & 1 != 0 {
                spi.note(self.at, pins.input_signal(spi.reads()));
            }
        }
        self.gather();
        self.plan();
    }

    /// Puts the levels of the outputs on their pads.
    pub(crate) fn show(&self, pins: &mut Pins) {
        for (i2c, signals) in self.i2c.iter().zip(i2c::SIGNALS) {
            for (signal, level) in signals.into_iter().zip(i2c.out()) {
                pins.set_signal(signal, level);
            }
        }
        for (spi, signals) in self.spi.iter().zip(spi::OUTPUTS) {
            for (signal, level) in signals.into_iter().zip(spi.out()) {
                pins.set_signal(signal, level);
            }
        }
    }

    /// Runs the step due at [`Buses::next`].
    pub(crate) fn step(&mut self, pins: &mut Pins, memory: &mut Memory) {
        self.at = self.next;
        for i2c in &mut self.i2c {
            if i2c.next() <= self.at {
                i2c.step(self.at);
            }
        }
        for spi in &mut self.spi {
            if spi.next() <= self.at {
                spi.step(self.at, memory);
            }
        }
        self.gather();
        self.show(pins);
        self.plan();
    }

    /// The next tick at which a pad of `nets` may change, or an I2C bus have an event to tell.
    pub(crate) fn next_change(&self, pins: &Pins, nets: u64) -> Tick {
        let reaches = |signals: &[u8]| signals.iter().any(|&line| pins.route(line) & nets != 0);
        let i2c = self.i2c.iter().zip(i2c::SIGNALS);
        let i2c = i2c.filter(|(_, signals)| reaches(signals));
        let spi = self.spi.iter().zip(spi::OUTPUTS);
        let spi = spi.filter(|(_, signals)| reaches(signals));
        let next = i2c.map(|(i2c, _)| match i2c.wire() {
            Some(_) => i2c.tells(),
            None => i2c.next(),
        });
        let next = next.chain(spi.map(|(spi, _)| spi.next()));
        next.min().unwrap_or(NEVER)
    }

    /// The register at `offset` of the part at `base`.
    pub(crate) fn read(&mut self, base: u32, offset: u32) -> Option<u32> {
        match Part::at(base) {
            Part::I2c(index) => {
                let read = self.i2c[index].read(offset);
                self.plan();
                read
            }
            Part::Spi(index) => self.spi[index].read(offset),
        }
    }

    /// A store at `offset` of the part at `base`.
    pub(crate) fn write(
        &mut self,
        now: Tick,
        base: u32,
        offset: u32,
        value: u32,
        reach: &mut Reach<'_>,
    ) -> Option<Result<(), Refused>> {
        let stored = match Part::at(base) {
            Part::I2c(index) => {
                let was = self.i2c[index].runs();
                let stored = self.i2c[index].write(now, offset, value);
                if !was && self.i2c[index].runs() {
                    let [scl, sda] = i2c::SIGNALS[index];
                    if let Some(pair) = reach.pins.open_drain(scl).zip(reach.pins.open_drain(sda)) {
                        self.i2c_used.push(pair);
                    }
                }
                stored
            }
            Part::Spi(index) => {
                let input = self.spi[index].reads();
                if offset == spi::CMD && input != spi::MISO[index] {
                    self.spi[index].note(now, reach.pins.input_signal(input));
                }
                let around = Around {
                    memory: reach.memory,
                    matrix: reach.pins.through_matrix(input),
                    dma: reach.dma[index],
                };
                self.spi[index].write(now, offset, value, &around)
            }
        };
        self.show(reach.pins);
        self.plan();
        stored
    }

    /// Resets the part at `base` at `now`.
    pub(crate) fn reset(&mut self, now: Tick, base: u32) {
        match Part::at(base) {
            Part::I2c(index) => self.i2c[index].reset(now),
            Part::Spi(index) => {
                self.spi[index].tell(now, true);
                self.spi[index].reset();
            }
        }
        self.gather();
        self.plan();
    }

    /// Resets the DMA of the SPI controllers.
    pub(crate) fn reset_dma(&mut self) {
        self.spi.iter_mut().for_each(Spi::reset_dma);
    }

    /// Whether the part at `base` is in the middle of a transfer.
    pub(crate) fn runs(&self, base: u32) -> bool {
        match Part::at(base) {
            Part::I2c(index) => self.i2c[index].runs(),
            Part::Spi(index) => self.spi[index].runs(),
        }
    }
}
