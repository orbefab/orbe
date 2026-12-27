//! Pin mux. Every driver of a pin level is a [`DriveSource`].
//!
//! `PORTx` with `DDRx` is the base source. A timer `OCnx` is
//! [`DriveSource::Compare`]. USART `TXD` is [`DriveSource::UsartTx`], MSPIM
//! `XCK` is [`DriveSource::UsartXck`], and SPI is [`DriveSource::Spi`].
//! TWI is not a [`DriveSource`]: while `TWEN` is set, `SDA` and `SCL` follow
//! Table 14-7 through [`PinMux::set_twi_override`], open drain: low while the TWI pulls
//! them, an input otherwise. Override slots are keyed by source, not by timer index.
//!
//! An input's electrical level is the host drive, or high when the pull-up is
//! on (`PORTx` = 1, `DDRx` = 0, `MCUCR.PUD` = 0, DS40002061B Table 14-1), or
//! [`Level::Released`] when the pin floats. A floating pin reads as 0. That
//! read is undefined on the die.
//!
//! `PINx` is that level after the synchronizer. Figure 14-3 delays an external
//! change by ½ to 1½ system clocks, and Figure 14-4 delays a software write by
//! one clock, so the instruction after the write still reads the old value.
//! A change applied at cycle `T` is first visible to a read whose instruction
//! starts at `T + 2`. [`PIN_SYNC_DELAY`] is that count.
//!
//! Input edges are queued here. The bus delivers each one to every device.
//! External interrupt, pin change, input capture, and `T0`/`T1` read them.
//! ADC auto-trigger is a flag event on the bus.

use std::cell::Cell;

use crate::Port;
use crate::periph::Ctx;
use crate::{Level, PinDrive};

/// Cycles from a pad change until `PINx` and the on-chip edge sample see it.
///
/// DS40002061B §14.2.4. `T + 2` is the first instruction boundary past both
/// the 1½-clock maximum and the one-clock software delay plus the following
/// instruction.
pub(crate) const PIN_SYNC_DELAY: u64 = 2;

/// One driver of a pin level, other than the port register itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DriveSource {
    Compare {
        timer: u8,
        unit: u8,
    },
    /// USART `TXD`. While this source is connected the pin is an output,
    /// whatever `DDR` says (DS40002061B Table 14-11, `DDOE = TXEN`, `DDOV = 1`).
    UsartTx {
        pin: u8,
    },
    /// USART `XCK` in MSPIM. `DDR` still gates the pin (§21.3).
    UsartXck {
        pin: u8,
    },
    /// SPI `MOSI`, `SCK`, or slave `MISO`. `DDR` still gates the pin.
    /// Table 19-1 forces the other direction with [`PinMux::set_force_input`].
    Spi {
        pin: u8,
    },
}

/// A pad change. `at` is the cycle the level took effect, before the synchronizer. When `inside`,
/// it came after that cycle's start, so what the chip sampled on the cycle read the old level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PadEdge {
    pub pin: u8,
    /// What the digital input reads, low while `DIDRn` turns it off.
    pub level: Level,
    /// The digital input changed. Clear when only `pad` did.
    pub digital: bool,
    /// The pad's own level, which the TWI reads (`AIO`, Table 14-7).
    pub pad: Level,
    pub at: u64,
    pub inside: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Drive {
    source: DriveSource,
    level: Level,
}

/// Levels waiting out Figure 14-3. Delay is 2, and one change per cycle, so
/// two entries cover the window. Four leaves room for a same-cycle replace.
const PENDING_CAP: usize = 4;

#[derive(Debug, Clone, Copy)]
struct Wire {
    pad: Level,
    /// Last level whose synchronizer delay has elapsed.
    shown: Level,
    pending: [Level; PENDING_CAP],
    pending_at: [u64; PENDING_CAP],
    pending_len: u8,
    host: Level,
}

impl Wire {
    const fn released() -> Self {
        Self {
            pad: Level::Released,
            shown: Level::Released,
            pending: [Level::Released; PENDING_CAP],
            pending_at: [0; PENDING_CAP],
            pending_len: 0,
            host: Level::Released,
        }
    }

    /// No level waits out the synchronizer past `cycle`, so [`Self::visible`] is the same from
    /// `cycle` on.
    fn settled(&self, cycle: u64) -> bool {
        self.pending_at[..usize::from(self.pending_len)]
            .iter()
            .all(|&at| at <= cycle)
    }

    /// `PINx` at `cycle`. A level is visible only once its own `T + 2` has
    /// arrived. A later change does not publish the earlier one early, and
    /// does not replace it before that deadline.
    fn visible(&self, cycle: u64) -> Level {
        let mut shown = self.shown;
        for index in 0..usize::from(self.pending_len) {
            if self.pending_at[index] <= cycle {
                shown = self.pending[index];
            } else {
                break;
            }
        }
        shown
    }

    fn settle(&mut self, cycle: u64) {
        let mut keep = 0u8;
        for index in 0..usize::from(self.pending_len) {
            if self.pending_at[index] <= cycle {
                self.shown = self.pending[index];
            } else {
                let dest = usize::from(keep);
                self.pending[dest] = self.pending[index];
                self.pending_at[dest] = self.pending_at[index];
                keep += 1;
            }
        }
        self.pending_len = keep;
    }

    /// Record a new electrical level at `at`. Two changes in the same cycle
    /// share one sample: the last level is the one the synchronizer will show.
    fn latch(&mut self, level: Level, at: u64) -> bool {
        if self.pad == level {
            return false;
        }
        self.pad = level;
        self.settle(at);
        let visible_at = at.saturating_add(PIN_SYNC_DELAY);
        if self.pending_len > 0 {
            let last = usize::from(self.pending_len) - 1;
            if self.pending_at[last] == visible_at {
                self.pending[last] = level;
                return true;
            }
        }
        if usize::from(self.pending_len) >= PENDING_CAP {
            self.shown = self.pending[0];
            for index in 1..PENDING_CAP {
                self.pending[index - 1] = self.pending[index];
                self.pending_at[index - 1] = self.pending_at[index];
            }
            self.pending_len -= 1;
        }
        let index = usize::from(self.pending_len);
        self.pending[index] = level;
        self.pending_at[index] = visible_at;
        self.pending_len += 1;
        true
    }

    fn plant_level(&mut self, level: Level) {
        self.pad = level;
        self.shown = level;
        self.pending_len = 0;
    }
}

#[derive(Debug, Clone, Copy)]
struct PortState {
    ddr: u8,
    port: u8,
    /// Clear means `reported` and the pads match the registers and every override.
    /// A change to a pin's inputs reconciles this port or sets this. `plant` sets it.
    /// `set_reset_pin` writes the wire and `reported` together, so the port stays clear.
    /// A store of the same DDR and PORT skips pin work while this is clear.
    stale: bool,
    /// Last level and drive handed to the host. Starts released and off, so reset emits
    /// nothing.
    reported: [(Level, PinDrive); 8],
    wires: [Wire; 8],
    over: [[Option<Drive>; 4]; 8],
    /// Bit set: the USART receiver forces this pin to an input (`RXEN`).
    force_in: u8,
    /// `DIDR0` / `DIDR1`. The digital input buffer is off; `PINx` reads 0.
    buf_off: u8,
    /// `TWEN`. These bits ignore `DDR` and peripheral overrides (Table 14-7).
    twi: u8,
    /// The TWI pulls these `twi` bits low, `SDA_OUT` and `SCL_OUT` clear.
    twi_low: u8,
}

impl PortState {
    const fn new() -> Self {
        Self {
            ddr: 0,
            port: 0,
            stale: false,
            reported: [(Level::Released, PinDrive::Off); 8],
            wires: [Wire::released(); 8],
            over: [[None; 4]; 8],
            force_in: 0,
            buf_off: 0,
            twi: 0,
            twi_low: 0,
        }
    }
}

const EDGE_CAP: usize = 40;

#[derive(Debug, Clone)]
pub(crate) struct PinMux {
    ports: [PortState; 3],
    /// `MCUCR.PUD`. Set disables every pull-up.
    pud: bool,
    edges: [PadEdge; EDGE_CAP],
    edge_len: u8,
    /// `RSTDISBL` is unprogrammed, so `PC6` is `RESET`: an input with its own pull-up that
    /// `DDRC6`, `PORTC6`, and `PUD` do not move, and `PINC6` reads 0 (Table 14-7, §14.3.2).
    reset_pin: bool,
    /// By pin id, the oscillator cycle the firmware first read the pin at since its drive last
    /// turned off, or `u64::MAX`. A load reads through `&self`, so the record sits in a `Cell`.
    off_reads: Cell<[u64; crate::PIN_COUNT]>,
    /// One bit per I/O index where a port's `PINx` sits, which the bus sets.
    pinx: [u64; 4],
    /// The bits of `pinx` the firmware has not loaded since a drive last turned off. A load
    /// reads through `&self`, so the set sits in a `Cell`.
    unread: Cell<[u64; 4]>,
    /// The pins whose reads the host asks for, one bit per pin id.
    pub(crate) asked: u64,
    /// The pins an enabled `INTn` or pin-change interrupt watches, one bit per pin id.
    watched: u64,
}

const RESET_PORT: Port = Port::C;
const RESET_BIT: u8 = 6;

impl PinMux {
    pub(crate) fn new() -> Self {
        let mut mux = Self {
            ports: [PortState::new(); 3],
            pud: false,
            edges: [PadEdge {
                pin: 0,
                level: Level::Released,
                digital: false,
                pad: Level::Released,
                at: 0,
                inside: false,
            }; EDGE_CAP],
            edge_len: 0,
            reset_pin: false,
            off_reads: Cell::new([u64::MAX; crate::PIN_COUNT]),
            pinx: [0; 4],
            unread: Cell::new([0; 4]),
            asked: u64::MAX,
            watched: 0,
        };
        mux.set_reset_pin(true);
        mux
    }

    /// Whether `PC6` is `RESET`, from the fuses. The pin takes its new state silently, as
    /// at power-on.
    pub(crate) fn set_reset_pin(&mut self, on: bool) {
        self.reset_pin = on;
        let level = self.electrical(RESET_PORT, RESET_BIT);
        let drive = self.drive_of(RESET_PORT, RESET_BIT);
        let digital = self.digital(RESET_PORT, RESET_BIT, level);
        let state = &mut self.ports[RESET_PORT.index()];
        state.wires[usize::from(RESET_BIT)].plant_level(digital);
        state.reported[usize::from(RESET_BIT)] = (level, drive);
    }

    /// The level the host drives on each pin, [`Level::Released`] where it drives none.
    pub(crate) fn host_levels(&self) -> [Level; crate::PIN_COUNT] {
        std::array::from_fn(|id| {
            Port::from_pin(id as u32).map_or(Level::Released, |(port, bit)| {
                self.ports[port.index()].wires[usize::from(bit)].host
            })
        })
    }

    pub(crate) fn is_reset_pin(&self, pin: u32) -> bool {
        self.reset_pin && pin == RESET_PORT.pin_id(RESET_BIT)
    }

    pub(crate) fn has_pending_edges(&self) -> bool {
        self.edge_len != 0
    }

    pub(crate) fn take_edges(&mut self) -> Vec<PadEdge> {
        let n = usize::from(self.edge_len);
        self.edge_len = 0;
        self.edges[..n].to_vec()
    }

    pub(crate) fn ddr_port(&self, port: Port) -> (u8, u8) {
        let state = &self.ports[port.index()];
        (state.ddr, state.port)
    }

    /// [`Self::pin_bits`] is the same at `cycle` and every later cycle, until the next pad change.
    pub(crate) fn settled(&self, port: Port, cycle: u64) -> bool {
        self.ports[port.index()]
            .wires
            .iter()
            .all(|wire| wire.settled(cycle))
    }

    /// `PINx` after the synchronizer, at `cycle`.
    pub(crate) fn pin_bits(&self, port: Port, cycle: u64) -> u8 {
        let state = &self.ports[port.index()];
        let mut bits = 0u8;
        for bit in 0..8u8 {
            if state.buf_off & (1 << bit) != 0 {
                continue;
            }
            if state.wires[usize::from(bit)].visible(cycle) == Level::High {
                bits |= 1 << bit;
            }
        }
        bits
    }

    pub(crate) fn set_pud(&mut self, pud: bool, ctx: &mut Ctx<'_>, at: u64, emit: bool) {
        if self.pud == pud {
            return;
        }
        self.pud = pud;
        for port in [Port::B, Port::C, Port::D] {
            self.reconcile(port, ctx, None, at, emit, emit);
        }
    }

    pub(crate) fn store_gpio(
        &mut self,
        port: Port,
        ddr: u8,
        value: u8,
        ctx: &mut Ctx<'_>,
        at: u64,
    ) {
        if self.store_skips(port, ddr, value) {
            return;
        }
        {
            let state = &mut self.ports[port.index()];
            state.ddr = ddr;
            state.port = value;
        }
        self.reconcile(port, ctx, None, at, true, true);
    }

    /// A store of `ddr` and `value` to `port` changes no pin, so [`Self::store_gpio`] returns
    /// before it does anything.
    pub(crate) fn store_skips(&self, port: Port, ddr: u8, value: u8) -> bool {
        let state = &self.ports[port.index()];
        !state.stale && state.ddr == ddr && state.port == value
    }

    pub(crate) fn poke_gpio(&mut self, port: Port, ddr: u8, value: u8) {
        {
            let state = &mut self.ports[port.index()];
            state.ddr = ddr;
            state.port = value;
        }
        self.plant(port);
    }

    pub(crate) fn toggle_gpio(&mut self, port: Port, mask: u8, ctx: &mut Ctx<'_>, at: u64) {
        let state = &mut self.ports[port.index()];
        state.port ^= mask;
        self.reconcile(port, ctx, None, at, true, true);
    }

    /// `DIDR0` / `DIDR1`. While `off`, `PINx` reads 0 and devices see low
    /// (§24.9.5, §23.3.3). The output driver is unchanged.
    pub(crate) fn set_buffer_disabled(&mut self, pin: u8, off: bool, ctx: &mut Ctx<'_>, at: u64) {
        let Some((port, bit)) = Port::from_pin(u32::from(pin)) else {
            return;
        };
        let mask = 1u8 << bit;
        let was = self.ports[port.index()].buf_off & mask != 0;
        if was == off {
            return;
        }
        if off {
            self.ports[port.index()].buf_off |= mask;
        } else {
            self.ports[port.index()].buf_off &= !mask;
        }
        self.reconcile(port, ctx, None, at, false, true);
    }

    /// Drive one pin from the host. [`Level::Released`] is high-Z.
    ///
    /// A host report is not emitted for the drive itself. Clearing `DDR` later
    /// reports the level the pin settles to. An output the host also drives
    /// keeps the MCU level.
    pub(crate) fn drive(
        &mut self,
        pin: u32,
        level: Level,
        ctx: &mut Ctx<'_>,
        at: u64,
        inside: bool,
    ) {
        let Some((port, bit)) = Port::from_pin(pin) else {
            return;
        };
        self.ports[port.index()].wires[usize::from(bit)].host = level;
        let from = usize::from(self.edge_len);
        self.reconcile(port, ctx, None, at, false, true);
        for edge in &mut self.edges[from..usize::from(self.edge_len)] {
            edge.inside = inside;
        }
    }

    /// Table 14-7. While `mask` bits are set, those pads are open-drain TWI
    /// pins: `DDR` and peripheral overrides do not drive them. The `low` bits of `mask` are
    /// pulled low, and the rest are inputs with the `PORTx` pull-up.
    pub(crate) fn set_twi_override(
        &mut self,
        port: Port,
        mask: u8,
        low: u8,
        ctx: &mut Ctx<'_>,
        report_at: Option<u64>,
        at: u64,
    ) {
        let state = &mut self.ports[port.index()];
        let low = low & mask;
        if state.twi == mask && state.twi_low == low {
            return;
        }
        state.twi = mask;
        state.twi_low = low;
        self.reconcile(port, ctx, report_at, at, true, true);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn set_override(
        &mut self,
        source: DriveSource,
        port: Port,
        bit: u8,
        level: Option<Level>,
        ctx: &mut Ctx<'_>,
        report_at: Option<u64>,
        at: u64,
    ) {
        let changed = {
            let Some(row) = self
                .ports
                .get_mut(port.index())
                .and_then(|state| state.over.get_mut(usize::from(bit)))
            else {
                return;
            };
            let mut found = None;
            let mut empty = None;
            for (index, slot) in row.iter().enumerate() {
                match slot {
                    Some(drive) if drive.source == source => {
                        found = Some(index);
                        break;
                    }
                    None if empty.is_none() => empty = Some(index),
                    _ => {}
                }
            }
            if let Some(level) = level {
                let drive = Drive { source, level };
                if let Some(index) = found {
                    if row[index] == Some(drive) {
                        false
                    } else {
                        row[index] = Some(drive);
                        true
                    }
                } else if let Some(index) = empty {
                    row[index] = Some(drive);
                    true
                } else {
                    false
                }
            } else if let Some(index) = found {
                row[index] = None;
                true
            } else {
                false
            }
        };
        if changed {
            self.reconcile(port, ctx, report_at, at, true, true);
        }
    }

    /// `RXEN` forces the pin to an input. The pull-up stays under `PORTx`
    /// (DS40002061B §14.3.3 and Table 14-11, `PUO = PORTD0 • PUD`).
    pub(crate) fn set_force_input(
        &mut self,
        port: Port,
        bit: u8,
        force: bool,
        ctx: &mut Ctx<'_>,
        report_at: Option<u64>,
        at: u64,
    ) {
        let mask = 1u8 << (bit & 7);
        let state = &mut self.ports[port.index()];
        let was = state.force_in & mask != 0;
        if was == force {
            return;
        }
        if force {
            state.force_in |= mask;
        } else {
            state.force_in &= !mask;
        }
        self.reconcile(port, ctx, report_at, at, true, true);
    }

    /// Electrical level now, not the synchronized `PINx` value.
    pub(crate) fn pad_high(&self, port: Port, bit: u8) -> bool {
        self.pad_level(port, bit) == Level::High
    }

    /// Electrical level now, including [`Level::Released`].
    pub(crate) fn pad_level(&self, port: Port, bit: u8) -> Level {
        self.electrical(port, bit & 7)
    }

    /// Current level and drive of every pin. A pull-up is [`Level::High`]. A floating pin
    /// is [`Level::Released`].
    pub(crate) fn levels(&self) -> [Option<(Level, PinDrive)>; crate::PIN_COUNT] {
        let mut out = [None; crate::PIN_COUNT];
        for port in [Port::B, Port::C, Port::D] {
            for bit in 0..8 {
                let id = port.pin_id(bit) as usize;
                if id < out.len() {
                    out[id] = Some((self.electrical(port, bit), self.drive_of(port, bit)));
                }
            }
        }
        out
    }

    /// The stage of `port`'s pin `bit` now, never the host's level.
    pub(crate) fn pin_drive(&self, port: Port, bit: u8) -> PinDrive {
        self.drive_of(port, bit & 7)
    }

    /// Whether a peripheral, such as the SPI master, a timer's compare output or the USART,
    /// drives pin `pin` now in place of its port bit.
    pub(crate) fn peripheral_drives(&self, pin: u32) -> bool {
        Port::from_pin(pin)
            .is_some_and(|(port, bit)| self.origin_of(port, bit) != crate::PinOrigin::Gpio)
    }

    /// The pins an enabled `INTn` or pin-change interrupt watches, one bit per pin id.
    pub(crate) fn watched(&self) -> u64 {
        self.watched
    }

    /// The pin's own stage, never the host's level.
    fn drive_of(&self, port: Port, bit: u8) -> PinDrive {
        if self.is_reset_pin(port.pin_id(bit)) {
            return PinDrive::PullUp;
        }
        let state = &self.ports[port.index()];
        let mask = 1u8 << bit;
        // `DDOV` = `SDA_OUT`: the low stage, with the `PUOV` pull-up not stamped beside it.
        if state.twi_low & mask != 0 {
            return PinDrive::Low;
        }
        let input = state.twi & mask != 0
            || state.force_in & mask != 0
            || (state.ddr & mask == 0 && !self.usart_driven(port, bit));
        if !input {
            return match self.output_level(port, bit) {
                Level::High => PinDrive::High,
                Level::Low | Level::Released => PinDrive::Low,
            };
        }
        if state.port & mask != 0 && !self.pud {
            PinDrive::PullUp
        } else {
            PinDrive::Off
        }
    }

    /// The pins whose digital input `PINx` and the edge detectors see, one bit per pin id: not
    /// a pin whose buffer `DIDRn` turns off, nor `PC6` while it is `RESET`.
    pub(crate) fn sensing(&self) -> u64 {
        let mut pins = 0u64;
        for port in [Port::B, Port::C, Port::D] {
            let on = !self.ports[port.index()].buf_off;
            pins |= u64::from(on) << port.pin_id(0);
        }
        if self.reset_pin {
            pins &= !(1 << RESET_PORT.pin_id(RESET_BIT));
        }
        pins
    }

    /// Pin id `pin`'s drive turned off at oscillator cycle `at`: no read before counts for it
    /// now, and an interrupt that watches it reads it from here.
    fn turned_off(&mut self, pin: u32, at: u64) {
        self.unread.set(self.pinx);
        let mut reads = self.off_reads.get();
        reads[pin as usize] = u64::MAX;
        self.off_reads.set(reads);
        self.note_read(self.watched & (1 << pin), at);
    }

    /// The I/O indices where a port's `PINx` sits, one bit each, all unread.
    pub(crate) fn set_pinx(&mut self, pinx: [u64; 4]) {
        self.pinx = pinx;
        self.unread.set(pinx);
    }

    /// Whether I/O `index` is a `PINx` with a pin the firmware may not have read since its drive
    /// turned off. Every load and peek asks, so this is one bit test.
    #[inline(always)]
    pub(crate) fn unread(&self, index: usize) -> bool {
        self.unread.get()[index >> 6] & (1 << (index & 63)) != 0
    }

    /// The firmware has read each pin of the `PINx` at I/O `index` that is off and asked for.
    pub(crate) fn loaded(&self, index: usize) {
        let mut unread = self.unread.get();
        unread[index >> 6] &= !(1 << (index & 63));
        self.unread.set(unread);
    }

    /// Marks each pin of `pins`, one bit per pin id, read at oscillator cycle `at` when its
    /// drive is off and its digital input on, unless it was read since its drive turned off. A
    /// pin with its pull-up on or driven reads a held level, and a pin whose input buffer is
    /// off reads 0, so neither is a read of a floating pin.
    pub(crate) fn note_read(&self, pins: u64, at: u64) {
        let mut pins = pins & self.sensing();
        while pins != 0 {
            let pin = pins.trailing_zeros() as usize;
            pins &= pins - 1;
            let read = &self.off_reads.as_array_of_cells()[pin];
            if read.get() == u64::MAX && self.is_off(pin) {
                read.set(at);
            }
        }
    }

    /// Whether each pin of `pins` the host asks for, whose drive is off and whose digital input
    /// is on, was read since its drive turned off.
    pub(crate) fn all_read(&self, pins: u64) -> bool {
        let mut pins = pins & self.asked & self.sensing();
        while pins != 0 {
            let pin = pins.trailing_zeros() as usize;
            pins &= pins - 1;
            if self.off_reads.as_array_of_cells()[pin].get() == u64::MAX && self.is_off(pin) {
                return false;
            }
        }
        true
    }

    /// Whether pin id `pin`'s drive is off.
    fn is_off(&self, pin: usize) -> bool {
        Port::from_pin(pin as u32).is_some_and(|(port, bit)| {
            self.ports[port.index()].reported[usize::from(bit)].1 == PinDrive::Off
        })
    }

    /// The pins an enabled interrupt watches from oscillator cycle `at` on. Each one whose
    /// drive is off is read there.
    pub(crate) fn set_watched(&mut self, pins: u64, at: u64) {
        self.watched = pins;
        self.note_read(pins, at);
    }

    /// The oscillator cycle the firmware first read pin id `pin` at since its drive last
    /// turned off, as far as the chip has run. A pin whose drive is not off now keeps the read
    /// of the stretch that just ended.
    pub(crate) fn off_read(&self, pin: u32) -> Option<u64> {
        let at = *self.off_reads.get().get(pin as usize)?;
        (at != u64::MAX).then_some(at)
    }

    /// Each pin's [`Self::off_read`], `u64::MAX` for none, and `u64::MAX` too for a pin whose
    /// drive is not off.
    pub(crate) fn off_reads(&self) -> [u64; crate::PIN_COUNT] {
        let mut reads = self.off_reads.get();
        for (pin, read) in reads.iter_mut().enumerate() {
            let off = self.is_off(pin);
            if !off {
                *read = u64::MAX;
            }
        }
        reads
    }

    /// After a reset, the reads of [`Self::off_reads`] from before it for each pin whose drive
    /// stayed off: the reset did not end its stretch.
    pub(crate) fn carry_off_reads(&mut self, before: [u64; crate::PIN_COUNT]) {
        let mut reads = self.off_reads.get();
        for (pin, (read, &kept)) in reads.iter_mut().zip(&before).enumerate() {
            let off = self.is_off(pin);
            if off && kept != u64::MAX {
                *read = (*read).min(kept);
            }
        }
        self.off_reads.set(reads);
    }

    /// What `PINx` and the edge detectors see of `level`.
    fn digital(&self, port: Port, bit: u8, level: Level) -> Level {
        if self.ports[port.index()].buf_off & (1 << bit) != 0 || self.is_reset_pin(port.pin_id(bit))
        {
            Level::Low
        } else {
            level
        }
    }

    /// Poke path: the registers already changed. Settle the pad so a following
    /// peek sees it, and leave `reported` alone so the next real write still
    /// emits.
    fn plant(&mut self, port: Port) {
        for bit in 0..8 {
            let level = if self.is_reset_pin(port.pin_id(bit)) {
                Level::Low
            } else {
                self.electrical(port, bit)
            };
            self.ports[port.index()].wires[usize::from(bit)].plant_level(level);
        }
        self.ports[port.index()].stale = true;
    }

    /// Digital level for the pad, and the level and drive for `reported`.
    fn target(&self, port: Port, bit: u8) -> (Level, (Level, PinDrive)) {
        let level = self.electrical(port, bit);
        (
            self.digital(port, bit, level),
            (level, self.drive_of(port, bit)),
        )
    }

    fn reconcile(
        &mut self,
        port: Port,
        ctx: &mut Ctx<'_>,
        report_at: Option<u64>,
        at: u64,
        emit: bool,
        notify: bool,
    ) {
        for bit in 0..8 {
            let (digital, now) = self.target(port, bit);
            let pin = port.pin_id(bit);
            let state = &mut self.ports[port.index()];
            let changed = state.wires[usize::from(bit)].latch(digital, at);
            let twi = state.twi & (1 << bit) != 0 && state.reported[usize::from(bit)].0 != now.0;
            if notify && (changed || twi) {
                self.push_edge(PadEdge {
                    pin: pin as u8,
                    level: digital,
                    digital: changed,
                    pad: now.0,
                    at,
                    inside: false,
                });
            }
            let reported = &mut self.ports[port.index()].reported[usize::from(bit)];
            if *reported == now {
                continue;
            }
            let was_off = reported.1 == PinDrive::Off;
            *reported = now;
            if now.1 == PinDrive::Off && !was_off {
                self.turned_off(pin, ctx.oscillator_cycles(at));
            }
            if emit {
                ctx.emit_pin(pin, now, report_at, self.origin_of(port, bit));
            }
        }
        self.ports[port.index()].stale = false;
    }

    fn push_edge(&mut self, edge: PadEdge) {
        if usize::from(self.edge_len) >= EDGE_CAP {
            return;
        }
        self.edges[usize::from(self.edge_len)] = edge;
        self.edge_len += 1;
    }

    fn usart_driven(&self, port: Port, bit: u8) -> bool {
        self.ports[port.index()].over[usize::from(bit)]
            .iter()
            .flatten()
            .any(|drive| matches!(drive.source, DriveSource::UsartTx { .. }))
    }

    fn origin_of(&self, port: Port, bit: u8) -> crate::PinOrigin {
        let (mut spi, mut timer) = (false, false);
        for drive in self.ports[port.index()].over[usize::from(bit)]
            .iter()
            .flatten()
        {
            match drive.source {
                DriveSource::UsartTx { .. } | DriveSource::UsartXck { .. } => {
                    return crate::PinOrigin::Usart;
                }
                DriveSource::Spi { .. } => spi = true,
                DriveSource::Compare { .. } => timer = true,
            }
        }
        if spi {
            crate::PinOrigin::Spi
        } else if timer {
            crate::PinOrigin::Timer
        } else {
            crate::PinOrigin::Gpio
        }
    }

    fn electrical(&self, port: Port, bit: u8) -> Level {
        let state = &self.ports[port.index()];
        let mask = 1u8 << bit;
        if self.is_reset_pin(port.pin_id(bit)) {
            return match state.wires[usize::from(bit)].host {
                Level::Released => Level::High,
                host => host,
            };
        }
        // `PUOE` = `TWEN`, `PUOV` = `PORTCn`·¬`PUD`, `PVOE` = `TWEN`, `PVOV` = 0.
        if state.twi_low & mask != 0 {
            return Level::Low;
        }
        if state.twi & mask != 0 {
            return self.input_level(port, bit);
        }
        if state.force_in & mask != 0 {
            return self.input_level(port, bit);
        }
        if state.ddr & mask != 0 || self.usart_driven(port, bit) {
            return self.output_level(port, bit);
        }
        self.input_level(port, bit)
    }

    fn input_level(&self, port: Port, bit: u8) -> Level {
        let state = &self.ports[port.index()];
        let mask = 1u8 << bit;
        match state.wires[usize::from(bit)].host {
            Level::High | Level::Low => state.wires[usize::from(bit)].host,
            Level::Released if state.port & mask != 0 && !self.pud => Level::High,
            Level::Released => Level::Released,
        }
    }

    fn output_level(&self, port: Port, bit: u8) -> Level {
        let state = &self.ports[port.index()];
        let mask = 1u8 << bit;
        let mut first = None;
        let mut second = None;
        let mut ranked: [Option<Drive>; 4] = [None; 4];
        let mut n = 0;
        for drive in state.over[usize::from(bit)].into_iter().flatten() {
            ranked[n] = Some(drive);
            n += 1;
        }
        ranked[..n].sort_by_key(|drive| rank((*drive).unwrap().source));
        for drive in ranked[..n].iter().flatten() {
            if first.is_none() {
                first = Some(drive.level);
            } else {
                second = Some(drive.level);
                break;
            }
        }
        let Some(only) = first else {
            return if state.port & mask == 0 {
                Level::Low
            } else {
                Level::High
            };
        };
        second.unwrap_or(only)
    }
}

fn rank(source: DriveSource) -> u16 {
    match source {
        DriveSource::Compare { timer, unit } => (u16::from(timer) << 8) | u16::from(unit),
        DriveSource::UsartTx { pin } => 0xE000 | u16::from(pin),
        DriveSource::UsartXck { pin } => 0xE100 | u16::from(pin),
        DriveSource::Spi { pin } => 0xF000 | u16::from(pin),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::Epochs;
    use crate::periph::Ctx;
    use std::collections::VecDeque;

    fn ctx<'a>(
        pins: &'a mut VecDeque<crate::PinReport>,
        pending: &'a mut Vec<crate::PinReport>,
        [overflow, frames]: &'a mut [u64; 2],
    ) -> Ctx<'a> {
        Ctx::new(pins, pending, overflow, frames, &Epochs::START)
    }

    #[test]
    fn a_host_edge_is_queued() {
        let mut mux = PinMux::new();
        let mut pins = VecDeque::new();
        let mut pending = Vec::new();
        let mut overflow = [0; 2];
        let mut ctx = ctx(&mut pins, &mut pending, &mut overflow);
        mux.drive(5, Level::High, &mut ctx, 3, false);
        let edges = mux.take_edges();
        assert_eq!(
            edges,
            vec![PadEdge {
                pin: 5,
                level: Level::High,
                digital: true,
                pad: Level::High,
                at: 3,
                inside: false,
            }]
        );
        assert!(pins.is_empty(), "the host drive is not a model report");
        assert_eq!(mux.pin_bits(Port::B, 3) & 0x20, 0, "same cycle reads 0");
        assert_eq!(mux.pin_bits(Port::B, 4) & 0x20, 0, "the next cycle reads 0");
        assert_ne!(
            mux.pin_bits(Port::B, 5) & 0x20,
            0,
            "visible two cycles later"
        );
    }
}
