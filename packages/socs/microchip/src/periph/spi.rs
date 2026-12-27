//! SPI, DS40002061B §19.
//!
//! §19.2: writing `SPDR` starts the SPI clock generator, and the generator
//! stops after one byte, setting `SPIF`. It is not the USART's free-running
//! divider. Figure 19-1 selects `/2` through `/128`. Table 19-5 is that
//! period in CPU cycles (`SPI2X` and `SPR1:0`). The figures show a square
//! wave, and every Table 19-5 divisor is even, so each half is `N/2` cycles.
//!
//! The generator starts at the store's retire cycle. §19.2 does not give a
//! cycle offset for the first edge. The figures are a square wave and every
//! Table 19-5 divisor is even, so the model puts that edge half a period
//! later, puts the first MOSI bit on the pin at the write when `CPHA` is 0,
//! and sets `SPIF` at `start + 8N`. Figure 19-3 (`CPHA` = 0) has the first
//! bit on the wire before the sample edge, and the later bits change on the
//! trailing edge. Figure 19-4 (`CPHA` = 1) changes the first bit on the
//! leading edge and samples on the trailing edge. `SPIF` leaves SCK at `CPOL`.
//! §19.5.1 puts SCK at that idle level when `CPOL` or `SPE` is written,
//! at that store's retire cycle, not at the next `SPDR` write. The same
//! cycle releases SCK and MOSI when `SPE` clears and applies Table 19-1's
//! forced inputs.
//!
//! A slave `SPDR` write is not deferred to that retire. With `CPHA` 0 and
//! `SS` still low, Figure 19-3 already has the next bit on MISO, and the
//! write replaces bit 0 at the store's first cycle. `OUT` is one cycle and
//! `STS` is two. The bus delivers a host SCK edge at or before the retire
//! before `stamp()`, so an edge on the second cycle of an `STS`, or on the
//! retire cycle of either store, would sample the previous level if the bit
//! waited for the retire.
//!
//! Transmit is single-buffered (§19.2). The shifter ends a byte holding what
//! it shifted in, so a slave's next byte, with no new `SPDR` write, sends
//! the byte it just received. A write replaces that byte. Receive keeps the
//! last completed byte until `SPDR` is read; a second completion before that
//! read replaces it.
//! `SPIF` clears on the vector or by reading `SPSR` while it is set and then
//! accessing `SPDR`. `WCOL` clears by the same access sequence (§19.5.2).
//!
//! A host that knows every part on `SCK` and `MOSI` takes each byte as a target reads it arms a
//! [`Hold`]. A master byte then shifts with `SCK` and `MOSI` held where they are, its `SPIF`,
//! `WCOL` and `MISO` samples on the cycles the edges would have had, and goes to the host as a
//! [`HeldByte`] at `SPIF`. It holds only in mode 0 or 3, which sample on the rising edge as the
//! targets do, while no interrupt watches `SCK` or `MOSI`, while the host does not ask for the
//! edges, and while at most one of the host's chip-select pins is driven low. Any other byte
//! goes on the edges.
//!
//! On a bus of shift registers with latches, as a MAX7219 chain is, `MOSI` takes each held
//! byte's last bit at its `SPIF`, where its edges leave it, and the timeline shows it from its
//! next stop, since no target reads `MOSI` without a clock. When the host says a load on
//! `SCK` or `MOSI` draws from the chip's supply, such as a board's LED, each held byte also
//! says from its start to its `SPIF` how much more of that time each line would spend high on
//! its edges than at the level it holds, so the host can draw what the load would.
//!
//! A master reads `MISO` from its pad, which Table 19-1 makes an input while `MSTR` is set,
//! at the edge Table 19-3 and Figures 19-3 and 19-4 sample on: the leading edge with `CPHA`
//! 0 and the trailing edge with `CPHA` 1, whatever `CPOL` is. A host drives that pad from a
//! cycle the core may already have run past, by up to an instruction. Each sample keeps its
//! cycle, so a pad change from a cycle at or before a sample of the byte under way, or of the
//! byte just finished, replaces that sample's bit.

use std::collections::VecDeque;

use crate::Level;
use crate::PinDrive;
use crate::Port;
use crate::bus::Epochs;
use crate::chip::SpiCfg;
use crate::mux::{DriveSource, PadEdge, PinMux};
use crate::periph::{Ctx, Gate, Touch};

use crate::regs::{SPCR as REG_SPCR, SPDR as REG_SPDR, SPSR as REG_SPSR};

const SPIE: u8 = 1 << 7;
const SPE: u8 = 1 << 6;
const DORD: u8 = 1 << 5;
const MSTR: u8 = 1 << 4;
const CPOL: u8 = 1 << 3;
const CPHA: u8 = 1 << 2;

const SPIF: u8 = 1 << 7;
const WCOL: u8 = 1 << 6;
const SPI2X: u8 = 1 << 0;

/// Table 19-5. SCK period in CPU cycles.
pub(crate) fn sck_period(spcr: u8, spsr: u8) -> u64 {
    match (spsr & SPI2X, spcr & 0x03) {
        (0, 0) => 4,
        (0, 1) => 16,
        (0, 2) => 64,
        (0, 3) => 128,
        (SPI2X, 0) => 2,
        (SPI2X, 1) => 8,
        (SPI2X, 2) => 32,
        _ => 64,
    }
}

fn bit_high(byte: u8, index: u8, lsb: bool) -> bool {
    let shift = if lsb { index } else { 7 - index };
    (byte >> shift) & 1 == 1
}

fn deposit(acc: u8, index: u8, lsb: bool, high: bool) -> u8 {
    if !high {
        return acc;
    }
    let shift = if lsb { index } else { 7 - index };
    acc | (1 << shift)
}

#[derive(Clone, Copy, Debug)]
struct Wire {
    port: Port,
    bit: u8,
    id: u8,
}

impl Wire {
    fn new(port: Port, bit: u8) -> Self {
        Self {
            port,
            bit,
            id: port.pin_id(bit) as u8,
        }
    }
}

/// A byte a master shifted with `SCK` and `MOSI` held, as a target that shifts in the most
/// significant bit first reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldByte {
    /// The byte written to `SPDR`, its bits reversed when `DORD` sent the least significant
    /// first.
    pub byte: u8,
    /// The id of the chip-select pin driven low when it started, or `None` when none was.
    pub cs: Option<u32>,
    /// The oscillator cycle the `SPDR` store retired at, where the byte started.
    pub start: u64,
    /// The oscillator cycle `SPIF` set at.
    pub end: u64,
}

impl HeldByte {
    /// Whether its chip select is one of the pins `reads` has a bit for.
    pub(crate) fn reads(&self, reads: u64) -> bool {
        self.cs.is_some_and(|cs| reads >> cs & 1 != 0)
    }
}

/// The bus a host told the master it may hold its pins on, and the bytes it held.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Hold {
    /// The id of each pin whose low selects a target on the bus.
    cs: Vec<u32>,
    /// The targets shift on every clock whatever their `CS` reads, and a `CS` pin is a latch
    /// whose rise takes what they hold, as a MAX7219's `LOAD` is.
    latches: bool,
    /// A bit for the id of each chip-select pin whose target answers on `MISO`. The host takes
    /// each byte held under one at its `SPIF`, and hands back what the target shifted out.
    pub(crate) reads: u64,
    /// The byte under way is held: the chip-select pin driven low at its start, and the
    /// oscillator cycle it started at.
    current: Option<(Option<u32>, u64)>,
    /// The held bytes the host has not taken, oldest first.
    done: VecDeque<HeldByte>,
    /// `SCK` and `MOSI` each feed a load that draws from the chip's supply at one level, such
    /// as a board's LED, so the host asks how much more of each held byte the line would spend
    /// high on its edges than at the level it holds.
    draws: [bool; 2],
    /// Those shares from an oscillator cycle on, oldest first, which the host has not taken.
    shares: VecDeque<(u64, [f64; 2])>,
    /// The last share in `shares` is not zero.
    drawing: bool,
}

impl Hold {
    /// A hold on a bus whose targets are selected by the pins with ids `cs`.
    pub(crate) fn new(cs: &[u32]) -> Hold {
        Hold {
            cs: cs.to_vec(),
            ..Hold::default()
        }
    }

    /// The chip-select pin driven low, or `None` when none is, and `Err` when more than one is.
    fn selected(&self, mux: &PinMux) -> Result<Option<u32>, ()> {
        let mut low = self.cs.iter().copied().filter(|&pin| {
            Port::from_pin(pin).is_some_and(|(port, bit)| mux.pin_drive(port, bit) == PinDrive::Low)
        });
        let cs = low.next();
        if cs.is_some() && low.next().is_some() {
            return Err(());
        }
        Ok(cs)
    }

    /// A hold on a bus of shift registers, whose latches are the pins with ids `latch`. `draws`
    /// says whether `SCK` and `MOSI` each feed a load that draws from the chip's supply at one
    /// level, whose share of each held byte the host then takes with [`Spi::take_share`].
    pub(crate) fn latching(latch: &[u32], draws: [bool; 2]) -> Hold {
        Hold {
            latches: true,
            draws,
            ..Hold::new(latch)
        }
    }

    /// From oscillator cycle `at`, each line's `shares`, kept only on a line with a load.
    fn share(&mut self, at: u64, shares: [f64; 2]) {
        let shares = [0, 1].map(|line| if self.draws[line] { shares[line] } else { 0.0 });
        let drawing = shares != [0.0; 2];
        if drawing || self.drawing {
            self.shares.push_back((at, shares));
        }
        self.drawing = drawing;
    }

    /// Whether its targets shift whatever their `CS` reads, with a latch on each `CS`.
    pub(crate) fn latches(&self) -> bool {
        self.latches
    }

    /// From a reset at oscillator cycle `at`, which drops the byte under way.
    pub(crate) fn after_reset(mut self: Box<Hold>, at: u64) -> Box<Hold> {
        self.drop_current(at);
        self
    }

    /// Ends the byte under way at oscillator cycle `at` without `SPIF`, which drops it.
    fn drop_current(&mut self, at: u64) {
        if self.current.take().is_some() {
            self.share(at, [0.0; 2]);
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Spi {
    spcr: u8,
    /// `SPIF` and `WCOL`. `SPI2X` lives in [`Self::spi2x`].
    flags: u8,
    spi2x: u8,
    /// Bits of `SPIF`/`WCOL` that the next `SPDR` access clears.
    armed: u8,
    rx: u8,
    shift_out: u8,
    rx_acc: u8,
    /// The cycle a master sampled each bit of the byte under way, or of the byte it just
    /// finished, by bit index. `taken_n` bits are sampled.
    taken: [u64; 8],
    taken_n: u8,
    /// The master byte `taken` belongs to has finished, and `rx` holds it.
    taken_done: bool,
    bit: u8,
    /// Master transfer in progress.
    shifting: bool,
    /// 1 = next event is the leading edge, 2 = trailing.
    phase: u8,
    next: u64,
    half: u64,
    /// Mode latched when the generator starts, or when slave `SS` falls.
    lat_cpha: bool,
    lat_cpol: bool,
    lat_lsb: bool,
    ss_at: u64,
    sck_at: u64,
    /// Slave has `SS` low.
    selected: bool,
    /// Slave bit clock has started and the byte is not finished.
    slave_busy: bool,
    /// The pin effects of an `SPCR` store, or of a slave's `SPDR` store, wait until it retires.
    defer_pins: bool,
    ss_edge: Option<Level>,
    sck_edge: Option<Level>,
    pending_tx: Option<u8>,
    mosi_q: VecDeque<(u8, u64)>,
    ss: Wire,
    mosi: Wire,
    miso: Wire,
    sck: Wire,
    vec: u8,
    clock_on: bool,
    prr_off: bool,
    frozen_at: u64,
    /// Last level driven on `MOSI` / `SCK` / slave `MISO`. `None` is no override.
    mosi_lv: Option<bool>,
    sck_lv: Option<bool>,
    miso_lv: Option<bool>,
    /// The bus the host armed for held bytes. Boxed, since most chips never arm one.
    hold: Option<Box<Hold>>,
}

impl Spi {
    pub(crate) fn new(cfg: &SpiCfg) -> Self {
        Self {
            spcr: 0,
            flags: 0,
            spi2x: 0,
            armed: 0,
            rx: 0,
            shift_out: 0,
            rx_acc: 0,
            taken: [0; 8],
            taken_n: 0,
            taken_done: false,
            bit: 0,
            shifting: false,
            phase: 0,
            next: u64::MAX,
            half: 2,
            lat_cpha: false,
            lat_cpol: false,
            lat_lsb: false,
            ss_at: 0,
            sck_at: 0,
            selected: false,
            slave_busy: false,
            defer_pins: false,
            ss_edge: None,
            sck_edge: None,
            pending_tx: None,
            mosi_q: VecDeque::new(),
            ss: Wire::new(cfg.ss.port, cfg.ss.bit),
            mosi: Wire::new(cfg.mosi.port, cfg.mosi.bit),
            miso: Wire::new(cfg.miso.port, cfg.miso.bit),
            sck: Wire::new(cfg.sck.port, cfg.sck.bit),
            vec: cfg.vec,
            clock_on: true,
            prr_off: false,
            frozen_at: 0,
            mosi_lv: None,
            sck_lv: None,
            miso_lv: None,
            hold: None,
        }
    }

    /// Arms or replaces the bus the master holds its pins on, or disarms it.
    pub(crate) fn set_hold(&mut self, hold: Option<Box<Hold>>) {
        self.hold = hold;
    }

    /// The armed bus, which a reset carries over.
    pub(crate) fn take_hold(&mut self) -> Option<Box<Hold>> {
        self.hold.take()
    }

    /// The oldest held byte the host has not taken.
    pub(crate) fn take_held(&mut self) -> Option<HeldByte> {
        self.hold.as_deref_mut()?.done.pop_front()
    }

    /// The oldest held byte the host has not taken ended at `SPIF`, on a bus that reads.
    pub(crate) fn read_due(&self) -> bool {
        (self.hold.as_deref())
            .is_some_and(|hold| hold.done.iter().any(|byte| byte.reads(hold.reads)))
    }

    /// What the targets shifted out beside the byte that just finished, most significant bit
    /// first.
    pub(crate) fn answered(&mut self, byte: u8) {
        debug_assert!(self.taken_done, "an answer for a finished byte");
        self.rx = if self.lat_lsb {
            byte.reverse_bits()
        } else {
            byte
        };
        // No sample of `MISO` changes the byte after this.
        self.taken_n = 0;
    }

    /// The oscillator cycle the held byte under way started at, if one is.
    pub(crate) fn held_since(&self) -> Option<u64> {
        self.hold.as_deref()?.current.map(|(_, start)| start)
    }

    /// Pin `pin` changed at oscillator cycle `at`. A held byte under way that started before
    /// it with `pin` as its chip select goes on held, and reaches no target.
    pub(crate) fn tear_held(&mut self, pin: u32, at: u64) {
        if let Some(hold) = self.hold.as_deref_mut()
            && let Some((cs, start)) = &mut hold.current
            && *cs == Some(pin)
            && *start < at
        {
            *cs = None;
        }
    }

    /// Whether a latch pin of a bus of shift registers drives another level than it did when
    /// the held byte under way started. The targets would latch part of a byte on the bench,
    /// and a record carries only whole bytes.
    pub(crate) fn latch_moved(&self, mux: &PinMux) -> bool {
        self.hold.as_deref().is_some_and(|hold| {
            hold.latches
                && hold
                    .current
                    .is_some_and(|(cs, _)| hold.selected(mux) != Ok(cs))
        })
    }

    /// Whether the byte under way shifts with its pins held.
    fn holding(&self) -> bool {
        self.hold
            .as_deref()
            .is_some_and(|hold| hold.current.is_some())
    }

    /// Holds the byte starting at CPU cycle `at` when the host armed a bus, unless
    /// [`Self::unheld`] says why it cannot be held, which the bus refused at its store.
    fn choose_hold(&mut self, at: u64, mux: &PinMux, ctx: &Ctx<'_>) {
        let rising = self.lat_cpol == self.lat_cpha;
        let watched = self.sck_or_mosi_watched(mux);
        let Some(hold) = self.hold.as_deref_mut() else {
            return;
        };
        hold.current = None;
        if !rising || watched {
            return;
        }
        let Ok(cs) = hold.selected(mux) else {
            return;
        };
        let start = ctx.oscillator_cycles(at);
        hold.current = Some((cs, start));
        if hold.draws != [false; 2] {
            let shares = self.shares(mux);
            if let Some(hold) = self.hold.as_deref_mut() {
                hold.share(start, shares);
            }
        }
    }

    /// How much more of the byte starting now `SCK` and `MOSI` would each spend high on their
    /// edges than at the level they hold, over its 16 half periods from the `SPDR` store to
    /// `SPIF`. In mode 0 `SCK` is high for 8 of them and idles low, and in mode 3 the other
    /// way. `MOSI` holds its level from before the byte. With `CPHA` 0 each bit is on it for
    /// two halves from the store, and with `CPHA` 1 from the first edge, so the level from
    /// before shows for the first half and the last bit for the last. A line that is not an
    /// output draws nothing either way.
    fn shares(&self, mux: &PinMux) -> [f64; 2] {
        let drive = |wire: Wire| match mux.pin_drive(wire.port, wire.bit) {
            PinDrive::High => Some(1.0),
            PinDrive::Low => Some(0.0),
            PinDrive::PullUp | PinDrive::Off => None,
        };
        let sck = drive(self.sck).map_or(0.0, |held| 0.5 - held);
        let mosi = drive(self.mosi).map_or(0.0, |held| {
            let bit =
                |index: u8| f64::from(u8::from(bit_high(self.shift_out, index, self.lat_lsb)));
            let halves = if self.lat_cpha {
                held + (0..7).map(|k| 2.0 * bit(k)).sum::<f64>() + bit(7)
            } else {
                (0..8).map(|k| 2.0 * bit(k)).sum::<f64>()
            };
            halves / 16.0 - held
        });
        [sck, mosi]
    }

    /// Whether an interrupt watches `SCK` or `MOSI`.
    fn sck_or_mosi_watched(&self, mux: &PinMux) -> bool {
        let pins = 1u64 << self.sck.id | 1u64 << self.mosi.id;
        mux.watched() & pins != 0
    }

    /// Why the byte a store to `SPDR` just queued cannot go out as a record on the armed bus,
    /// when it starts at once and cannot. The targets of a bus framed by its `CS` take only
    /// records, so such a byte has no model there. A byte samples on the rising edge in modes 0
    /// and 3 only, an interrupt on `SCK` or `MOSI` would read edges a record does not have, and
    /// two chip selects driven low select two targets at once. The shift registers of a bus
    /// with latches watch their pins as well, so such a byte goes on its edges there, as with no
    /// records.
    pub(crate) fn unheld(&self, mux: &PinMux) -> Option<&'static str> {
        let hold = self.hold.as_deref()?;
        if hold.latches
            || self.pending_tx.is_none()
            || !self.running()
            || !self.enabled()
            || !self.master()
            || self.shifting
        {
            return None;
        }
        if self.cpol_high() != self.cpha() {
            Some("a byte in mode 1 or 2 on a bus that runs as records")
        } else if self.sck_or_mosi_watched(mux) {
            Some("an interrupt on SCK or MOSI while the bus runs as records")
        } else if hold.selected(mux).is_err() {
            Some("a byte with two chip selects low on a bus that runs as records")
        } else {
            None
        }
    }

    /// Ends the byte under way at CPU cycle `at` without `SPIF`, which drops it.
    fn drop_held(&mut self, at: u64, ctx: &Ctx<'_>) {
        if let Some(hold) = self.hold.as_deref_mut() {
            hold.drop_current(ctx.oscillator_cycles(at));
        }
    }

    /// The oldest change of the shares [`Hold::latching`] asked for that the host has not taken:
    /// from an oscillator cycle on, how much more of the time `SCK` and `MOSI` would each spend
    /// high on their edges than at the level they hold, from -1 to 1.
    pub(crate) fn take_share(&mut self) -> Option<(u64, [f64; 2])> {
        self.hold.as_deref_mut()?.shares.pop_front()
    }

    pub(crate) fn pins(&self) -> (u8, u8, u8, u8) {
        (self.ss.id, self.mosi.id, self.miso.id, self.sck.id)
    }

    fn running(&self) -> bool {
        self.clock_on && !self.prr_off
    }

    /// Whether the module drives `SCK` and `MOSI` as a master now, with `SPE` and `MSTR` set.
    /// Otherwise they are plain port pins.
    pub(crate) fn drives_pins(&self) -> bool {
        self.enabled() && self.master()
    }

    fn enabled(&self) -> bool {
        self.spcr & SPE != 0
    }

    fn master(&self) -> bool {
        self.spcr & MSTR != 0
    }

    fn cpol_high(&self) -> bool {
        self.spcr & CPOL != 0
    }

    fn cpha(&self) -> bool {
        self.spcr & CPHA != 0
    }

    fn lsb(&self) -> bool {
        self.spcr & DORD != 0
    }

    fn ss_is_output(&self, mux: &PinMux) -> bool {
        let (ddr, _) = mux.ddr_port(self.ss.port);
        ddr & (1 << self.ss.bit) != 0
    }

    pub(crate) fn set_clock_gate(&mut self, io: Option<bool>, prr: Option<bool>, cycle: u64) {
        let delta = Gate {
            clock_on: &mut self.clock_on,
            prr_off: &mut self.prr_off,
            frozen_at: &mut self.frozen_at,
        }
        .set(io, prr, cycle);
        if let Some(delta) = delta
            && self.next != u64::MAX
        {
            self.next = self.next.wrapping_add(delta);
        }
    }

    pub(crate) fn take_mosi(&mut self) -> Option<(u8, u64)> {
        self.mosi_q.pop_front()
    }

    pub(crate) fn read(&mut self, reg: u8) -> (u8, bool) {
        if !self.running() {
            return (self.peek(reg), false);
        }
        match reg {
            REG_SPSR => {
                let value = self.peek(reg);
                if value & SPIF != 0 {
                    self.armed |= SPIF;
                }
                if value & WCOL != 0 {
                    self.armed |= WCOL;
                }
                (value, false)
            }
            REG_SPDR => {
                let value = self.rx;
                self.consume_spdr();
                (value, true)
            }
            _ => (self.peek(reg), false),
        }
    }

    /// `SPIF` and `WCOL` change at the byte's event. Not `SPSR` with a flag it would arm, or
    /// `SPDR`, whose read completes the clear.
    pub(crate) fn steady(&self, reg: u8) -> bool {
        match reg {
            REG_SPCR => true,
            REG_SPSR => !self.running() || self.flags & (SPIF | WCOL) & !self.armed == 0,
            _ => false,
        }
    }

    pub(crate) fn peek(&self, reg: u8) -> u8 {
        match reg {
            REG_SPCR => self.spcr,
            REG_SPSR => self.flags | self.spi2x,
            REG_SPDR => self.rx,
            _ => 0,
        }
    }

    pub(crate) fn write(&mut self, reg: u8, value: u8, ctx: &mut Ctx<'_>, cycle: u64) -> Touch {
        if !self.running() {
            return Touch::default();
        }
        let mut touch = Touch {
            irq: true,
            schedule: true,
            ..Touch::default()
        };
        match reg {
            REG_SPCR => {
                self.spcr = value;
                if self.shifting && (!self.enabled() || !self.master()) {
                    self.shifting = false;
                    self.phase = 0;
                    self.next = u64::MAX;
                    self.drop_held(cycle, ctx);
                }
                // Pins follow the retire cycle, the same stamp `flush` gives
                // a GPIO store and `touch.stamp` gives an `SPDR` store.
                self.defer_pins = true;
                touch.stamp = true;
            }
            REG_SPSR => {
                self.spi2x = value & SPI2X;
            }
            REG_SPDR => {
                self.consume_spdr();
                if self.shifting || self.slave_busy {
                    self.flags |= WCOL;
                } else if self.enabled() && self.master() {
                    self.pending_tx = Some(value);
                    touch.stamp = true;
                } else {
                    self.shift_out = value;
                    // §19.2 / Figure 19-3. `CPHA` 0 already has the next bit
                    // on MISO, set up at the previous trailing edge. A write
                    // while `SS` stays low replaces that bit as the store
                    // retires, so the next leading edge samples it. `CPHA` 1
                    // presents the bit on the leading edge and needs nothing here.
                    if self.enabled() && self.selected && !self.lat_cpha {
                        self.miso_lv = Some(bit_high(value, 0, self.lat_lsb));
                        self.defer_pins = true;
                        touch.stamp = true;
                    }
                }
            }
            _ => {}
        }
        touch
    }

    pub(crate) fn poke(&mut self, reg: u8, value: u8, mux: &mut PinMux, cycle: u64) -> Touch {
        if !self.running() {
            return Touch::default();
        }
        let mut present = false;
        match reg {
            REG_SPCR => self.spcr = value,
            REG_SPSR => self.spi2x = value & SPI2X,
            REG_SPDR if self.shifting || self.slave_busy => {
                self.flags |= WCOL;
            }
            REG_SPDR => {
                self.shift_out = value;
                if self.enabled() && self.master() {
                    self.pending_tx = Some(value);
                } else if self.enabled() && self.selected && !self.lat_cpha {
                    present = true;
                }
            }
            _ => {}
        }
        let mut pins = VecDeque::new();
        let mut pending = Vec::new();
        let mut overflow = 0u64;
        let mut ctx = Ctx::new(
            &mut pins,
            &mut pending,
            &mut overflow,
            // Nothing on this path stamps a USART frame, so these divisions are never read.
            &Epochs::START,
        );
        if present {
            self.present_slave_bit(0, cycle, mux, &mut ctx);
        }
        self.consider_ss(mux, &mut ctx, cycle);
        self.refresh(mux, &mut ctx, cycle);
        if self.pending_tx.is_some() {
            self.stamp(cycle, mux, &mut ctx);
        }
        Touch {
            irq: true,
            schedule: true,
            ..Touch::default()
        }
    }

    /// The store has retired. §19.2 starts the generator here, and an `SPCR` write or a slave's
    /// `SPDR` write drives its pins here.
    pub(crate) fn stamp(&mut self, cycle: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        if self.defer_pins {
            self.defer_pins = false;
            self.consider_ss(mux, ctx, cycle);
            self.refresh(mux, ctx, cycle);
        }
        let Some(byte) = self.pending_tx.take() else {
            return;
        };
        if !self.running() || !self.enabled() || !self.master() || self.shifting {
            self.shift_out = byte;
            return;
        }
        self.begin_master(byte, cycle, mux, ctx);
    }

    pub(crate) fn irq_bits(&self) -> u64 {
        if self.flags & SPIF != 0 && self.spcr & SPIE != 0 {
            1u64 << self.vec
        } else {
            0
        }
    }

    pub(crate) fn ack(&mut self, vector: u8) {
        if vector == self.vec {
            self.flags &= !SPIF;
            self.armed &= !SPIF;
        }
    }

    pub(crate) fn next_event(&self) -> u64 {
        if self.running() { self.next } else { u64::MAX }
    }

    pub(crate) fn fire(&mut self, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        if self.next != at || !self.shifting {
            return;
        }
        let leading = self.phase == 1;
        if leading {
            if self.lat_cpha {
                self.present_master_bit(self.bit, at, mux, ctx);
            } else {
                self.sample_master_bit(at, mux);
            }
            self.drive_sck(!self.lat_cpol, at, mux, ctx);
            self.phase = 2;
            self.next = at + self.half;
        } else if self.lat_cpha {
            self.sample_master_bit(at, mux);
            self.drive_sck(self.lat_cpol, at, mux, ctx);
            self.advance_master_bit(at, mux, ctx);
        } else {
            self.bit += 1;
            if self.bit < 8 {
                self.present_master_bit(self.bit, at, mux, ctx);
            }
            self.drive_sck(self.lat_cpol, at, mux, ctx);
            if self.bit == 8 {
                self.finish_master(at, mux, ctx);
            } else {
                self.phase = 1;
                self.next = at + self.half;
            }
        }
    }

    pub(crate) fn on_pad(&mut self, edge: PadEdge) -> Touch {
        let PadEdge {
            pin,
            level,
            at,
            inside,
            ..
        } = edge;
        if !self.running() || !self.enabled() {
            return Touch::default();
        }
        if pin == self.ss.id {
            self.ss_edge = Some(level);
            self.ss_at = at;
            return Touch {
                schedule: true,
                irq: true,
                ..Touch::default()
            };
        }
        if pin == self.sck.id && !self.master() {
            self.sck_edge = Some(level);
            self.sck_at = at;
            return Touch {
                schedule: true,
                irq: true,
                ..Touch::default()
            };
        }
        if pin == self.miso.id && self.master() {
            self.resample(level == Level::High, at + u64::from(inside));
        }
        Touch::default()
    }

    /// A master's `MISO` pad is at `high` by the start of cycle `at`. Each bit of the byte under
    /// way, or of the byte just finished, sampled at or after `at` takes that level. The host
    /// lands a pad from the cycle it reached, which the core can have run past by an
    /// instruction, and no instruction has read the finished byte from `SPDR` in that time. A
    /// change inside a cycle counts from the next one, since the sample on that cycle's start
    /// came before it.
    fn resample(&mut self, high: bool, at: u64) {
        for index in 0..self.taken_n {
            if self.taken[usize::from(index)] < at {
                continue;
            }
            let shift = if self.lat_lsb { index } else { 7 - index };
            let byte = if high {
                self.rx_acc | 1 << shift
            } else {
                self.rx_acc & !(1 << shift)
            };
            self.rx_acc = byte;
            if self.taken_done {
                self.rx = byte;
            }
        }
    }

    pub(crate) fn after_pad(&mut self, mux: &mut PinMux, ctx: &mut Ctx<'_>, _at: u64) -> Touch {
        let ss = self.ss_edge.take();
        let sck = self.sck_edge.take();
        if ss.is_none() && sck.is_none() {
            return Touch::default();
        }
        if let Some(level) = ss {
            self.on_ss(level, mux, ctx, self.ss_at);
        }
        if let Some(level) = sck {
            self.on_sck(level, mux, ctx, self.sck_at);
        }
        Touch {
            irq: true,
            schedule: true,
            ..Touch::default()
        }
    }

    fn consume_spdr(&mut self) {
        if self.armed & SPIF != 0 {
            self.flags &= !SPIF;
        }
        if self.armed & WCOL != 0 {
            self.flags &= !WCOL;
        }
        self.armed = 0;
    }

    fn begin_master(&mut self, byte: u8, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        let period = sck_period(self.spcr, self.spi2x);
        self.half = period / 2;
        self.shift_out = byte;
        self.rx_acc = 0;
        self.taken_n = 0;
        self.taken_done = false;
        self.bit = 0;
        self.shifting = true;
        self.phase = 1;
        self.latch_mode();
        self.choose_hold(at, mux, ctx);
        if !self.lat_cpha {
            self.present_master_bit(0, at, mux, ctx);
        }
        self.drive_sck(self.lat_cpol, at, mux, ctx);
        self.next = at + self.half;
    }

    fn latch_mode(&mut self) {
        self.lat_cpha = self.cpha();
        self.lat_cpol = self.cpol_high();
        self.lat_lsb = self.lsb();
    }

    fn advance_master_bit(&mut self, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        self.bit += 1;
        if self.bit == 8 {
            self.finish_master(at, mux, ctx);
            return;
        }
        self.phase = 1;
        self.next = at + self.half;
    }

    /// Puts bit `index` on `MOSI`, unless the byte is held. `MISO` is an input in master mode
    /// (Table 19-1), so the master drives nothing on it.
    fn present_master_bit(&mut self, index: u8, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        if self.holding() {
            return;
        }
        let high = bit_high(self.shift_out, index, self.lat_lsb);
        self.mosi_lv = Some(high);
        self.drive_wire(self.mosi, high, at, mux, ctx);
    }

    /// Samples the `MISO` pad into the bit under way, and keeps the cycle for [`Self::resample`].
    fn sample_master_bit(&mut self, at: u64, mux: &PinMux) {
        if self.sample_pad(mux) {
            self.rx_acc = deposit(self.rx_acc, self.bit, self.lat_lsb, true);
        }
        if let Some(slot) = self.taken.get_mut(usize::from(self.bit)) {
            *slot = at;
            self.taken_n = self.bit + 1;
        }
    }

    /// Ends the master byte at `SPIF`. A held byte goes to the host. On a bus of shift
    /// registers `MOSI` then shows the byte's last bit, where its edges leave it, so a store
    /// that later hands the pin back to its port bit moves it as on the bench.
    fn finish_master(&mut self, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        self.shifting = false;
        self.phase = 0;
        self.next = u64::MAX;
        self.taken_done = true;
        self.rx = self.rx_acc;
        self.flags |= SPIF;
        self.mosi_q.push_back((self.shift_out, at));
        let Some(hold) = self.hold.as_deref_mut() else {
            return;
        };
        let Some((cs, start)) = hold.current.take() else {
            return;
        };
        let byte = if self.lat_lsb {
            self.shift_out.reverse_bits()
        } else {
            self.shift_out
        };
        let end = ctx.oscillator_cycles(at);
        hold.done.push_back(HeldByte {
            byte,
            cs,
            start,
            end,
        });
        hold.share(end, [0.0; 2]);
        if hold.latches {
            let last = bit_high(self.shift_out, 7, self.lat_lsb);
            self.mosi_lv = Some(last);
            self.drive_wire(self.mosi, last, at, mux, ctx);
        }
    }

    fn sample_pad(&self, mux: &PinMux) -> bool {
        mux.pad_high(self.miso.port, self.miso.bit)
    }

    fn consider_ss(&mut self, mux: &mut PinMux, ctx: &mut Ctx<'_>, at: u64) {
        if self.enabled()
            && self.master()
            && !self.ss_is_output(mux)
            && self.ss_level(mux) == Level::Low
        {
            self.become_slave(mux, ctx, at);
        }
    }

    fn ss_level(&self, mux: &PinMux) -> Level {
        mux.pad_level(self.ss.port, self.ss.bit)
    }

    fn on_ss(&mut self, level: Level, mux: &mut PinMux, ctx: &mut Ctx<'_>, at: u64) {
        if self.master() {
            if level == Level::Low && !self.ss_is_output(mux) {
                self.become_slave(mux, ctx, at);
            }
            return;
        }
        if !self.enabled() {
            return;
        }
        if level == Level::Low {
            self.selected = true;
            self.slave_busy = false;
            self.bit = 0;
            self.rx_acc = 0;
            self.latch_mode();
            self.refresh(mux, ctx, at);
            if !self.lat_cpha {
                self.present_slave_bit(0, at, mux, ctx);
            }
        } else if level == Level::High {
            self.selected = false;
            self.slave_busy = false;
            self.bit = 0;
            self.rx_acc = 0;
            self.miso_lv = None;
            self.refresh(mux, ctx, at);
        }
    }

    fn become_slave(&mut self, mux: &mut PinMux, ctx: &mut Ctx<'_>, at: u64) {
        self.drop_held(at, ctx);
        self.spcr &= !MSTR;
        self.flags |= SPIF;
        self.shifting = false;
        self.phase = 0;
        self.next = u64::MAX;
        self.selected = true;
        self.slave_busy = false;
        self.bit = 0;
        self.rx_acc = 0;
        self.mosi_lv = None;
        self.sck_lv = None;
        self.latch_mode();
        self.refresh(mux, ctx, at);
        if !self.lat_cpha {
            self.present_slave_bit(0, at, mux, ctx);
        }
    }

    fn on_sck(&mut self, level: Level, mux: &mut PinMux, ctx: &mut Ctx<'_>, at: u64) {
        if self.master() || !self.selected || !self.enabled() {
            return;
        }
        let high = level == Level::High;
        let leading = high != self.lat_cpol;
        let sample = self.lat_cpha != leading;
        self.slave_busy = true;
        if sample {
            let mosi_high = mux.pad_high(self.mosi.port, self.mosi.bit);
            self.rx_acc = deposit(self.rx_acc, self.bit, self.lat_lsb, mosi_high);
            if !leading {
                self.finish_slave_bit(at, mux, ctx);
            }
        } else if leading {
            self.present_slave_bit(self.bit, at, mux, ctx);
        } else {
            self.finish_slave_bit(at, mux, ctx);
        }
    }

    fn finish_slave_bit(&mut self, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        self.bit += 1;
        if self.bit == 8 {
            // §19.2: transmit is single-buffered. The shifter ends the byte
            // holding what it shifted in, and that is what the next byte
            // sends unless `SPDR` is written again.
            self.rx = self.rx_acc;
            self.shift_out = self.rx_acc;
            self.flags |= SPIF;
            self.bit = 0;
            self.rx_acc = 0;
            self.slave_busy = false;
            if self.selected && !self.lat_cpha {
                self.present_slave_bit(0, at, mux, ctx);
            }
        } else if !self.lat_cpha {
            self.present_slave_bit(self.bit, at, mux, ctx);
        }
    }

    fn present_slave_bit(&mut self, index: u8, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        let high = bit_high(self.shift_out, index, self.lat_lsb);
        self.miso_lv = Some(high);
        self.drive_wire(self.miso, high, at, mux, ctx);
    }

    /// Drives `SCK` to `high`, unless the byte is held.
    fn drive_sck(&mut self, high: bool, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        if self.holding() {
            return;
        }
        self.sck_lv = Some(high);
        self.drive_wire(self.sck, high, at, mux, ctx);
    }

    fn drive_wire(&mut self, wire: Wire, high: bool, at: u64, mux: &mut PinMux, ctx: &mut Ctx<'_>) {
        let level = if high { Level::High } else { Level::Low };
        mux.set_override(
            DriveSource::Spi { pin: wire.id },
            wire.port,
            wire.bit,
            Some(level),
            ctx,
            Some(at),
            at,
        );
    }

    fn refresh(&mut self, mux: &mut PinMux, ctx: &mut Ctx<'_>, at: u64) {
        let spe = self.enabled();
        let master = self.master();
        let miso_force = spe && (master || !self.selected);
        let slave_in = spe && !master;
        self.force(mux, ctx, self.miso, miso_force, at);
        self.force(mux, ctx, self.mosi, slave_in, at);
        self.force(mux, ctx, self.sck, slave_in, at);
        self.force(mux, ctx, self.ss, slave_in, at);
        if spe && master {
            // §19.5.1 CPOL. "When this bit is written to one, SCK is high when
            // idle." Enabling the master, or changing CPOL while no byte is
            // shifting, drives that level at the store's retire cycle.
            if !self.shifting {
                self.sck_lv = Some(self.cpol_high());
            }
            if let Some(high) = self.sck_lv {
                self.drive_wire(self.sck, high, at, mux, ctx);
            }
            if let Some(high) = self.mosi_lv {
                self.drive_wire(self.mosi, high, at, mux, ctx);
            }
        } else {
            self.clear_override(mux, ctx, self.sck, at);
            self.clear_override(mux, ctx, self.mosi, at);
            self.sck_lv = None;
            self.mosi_lv = None;
        }
        if spe && !master && self.selected {
            if let Some(high) = self.miso_lv {
                self.drive_wire(self.miso, high, at, mux, ctx);
            }
        } else if !master {
            self.clear_override(mux, ctx, self.miso, at);
            self.miso_lv = None;
        }
    }

    fn force(&self, mux: &mut PinMux, ctx: &mut Ctx<'_>, wire: Wire, force: bool, at: u64) {
        mux.set_force_input(wire.port, wire.bit, force, ctx, Some(at), at);
    }

    fn clear_override(&self, mux: &mut PinMux, ctx: &mut Ctx<'_>, wire: Wire, at: u64) {
        mux.set_override(
            DriveSource::Spi { pin: wire.id },
            wire.port,
            wire.bit,
            None,
            ctx,
            Some(at),
            at,
        );
    }
}
