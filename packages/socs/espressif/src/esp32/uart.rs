//! UART0, UART1 and UART2.
//!
//! Each shifts bytes out of its TX FIFO onto TXD and samples RXD into its RX FIFO, 128 bytes
//! each. A bit lasts `CLKDIV` plus `CLKDIV_FRAG` sixteenths of source clocks, and each bit edge
//! falls on the last source clock before its exact time. The source is the APB clock, or the
//! 1 MHz `REF_TICK`, which IDF uses to keep a baud rate through a change of the CPU clock. A
//! clock change during a byte stretches the rest of it, as it does on the chip.
//!
//! A new divider during a byte sets the length of its bits from then on. No source says what it
//! does to the bit under way. The model takes that bit's count of source clocks to end at the new
//! length, or at the next clock if it is past it.
//!
//! A start bit begins at the FIFO write while the line is idle, and at the end of the last stop
//! bit otherwise. After the FIFO runs dry the next byte waits `TX_IDLE_NUM` bits. The receiver
//! starts a byte on a fall of RXD and samples the middle of each bit. A byte enters the FIFO at
//! the middle of its stop bit. Once `RX_TOUT_THRHD` passes with no start bit after a byte, the
//! timeout is raised: 8 bits for each unit on the APB clock, and an eighth of a bit on
//! `REF_TICK`, as `uart_ll_set_rx_tout` takes them.
//!
//! `TXFIFO_EMPTY` stands while the TX FIFO holds no more than `TXFIFO_EMPTY_THRHD` bytes. The
//! manual says fewer, but Arduino runs with a threshold of 0 and waits for this interrupt in each
//! print of over 128 bytes, and Espressif's QEMU compares the same way.
//!
//! IDF holds each transmitter with `UART_FORCE_XOFF` around a light sleep. The byte on its way out
//! ends, and the next waits for `UART_FORCE_XON`.
//!
//! A byte is logged once a pad drove it from its start bit to its stop bit. `Serial1.end()` takes
//! the pad from TXD first (Arduino-ESP32 3.3.12, `_uartDetachPins`), so the byte under way is cut.
//! The bytes that wait reach no pad, and the reset in the next `begin()` drops what is left of them.
//! A port with no TX pin logs none.
//!
//! The model refuses other flow control, RS-485, IrDA, a break, baud rate detection and a FIFO larger
//! than 128 bytes.
//!
//! ESP32 TRM v5.5, chapter 13, and IDF v5.5.5, `components/soc/esp32/register/soc/uart_reg.h`
//! and `components/hal/esp32/include/hal/uart_ll.h`. `hw/char/esp32_uart.c` of
//! <https://github.com/espressif/qemu>.

use std::collections::VecDeque;

use super::blocks::Refused;
use crate::s3::Tick;

pub(crate) const BASES: [u32; 3] = [0x3ff4_0000, 0x3ff5_0000, 0x3ff6_e000];
const PARTS: [&str; 3] = ["UART0", "UART1", "UART2"];

pub(crate) const FIFO: u32 = 0x00;
const INT_RAW: u32 = 0x04;
const INT_ST: u32 = 0x08;
const INT_ENA: u32 = 0x0c;
pub(crate) const INT_CLR: u32 = 0x10;
const CLKDIV: u32 = 0x14;
const AUTOBAUD: u32 = 0x18;
const STATUS: u32 = 0x1c;
const CONF0: u32 = 0x20;
const CONF1: u32 = 0x24;
const FLOW_CONF: u32 = 0x34;
const SLEEP_CONF: u32 = 0x38;
const SWFC_CONF: u32 = 0x3c;
const IDLE_CONF: u32 = 0x40;
const RS485_CONF: u32 = 0x44;
const AT_CMD_LAST: u32 = 0x54;
const MEM_CONF: u32 = 0x58;
const MEM_RX_STATUS: u32 = 0x60;
const DATE: u32 = 0x78;
const ID: u32 = 0x7c;

/// `UART_FORCE_XON` and `UART_FORCE_XOFF`.
const FORCE_XON: u32 = 1 << 2;
const FORCE_XOFF: u32 = 1 << 3;

const FULL: u32 = 1 << 0;
const EMPTY: u32 = 1 << 1;
const PARITY_ERR: u32 = 1 << 2;
const FRM_ERR: u32 = 1 << 3;
const OVF: u32 = 1 << 4;
const BRK: u32 = 1 << 7;
const TOUT: u32 = 1 << 8;
const TX_DONE: u32 = 1 << 14;
const MODELED: u32 = FULL | EMPTY | PARITY_ERR | FRM_ERR | OVF | BRK | TOUT | TX_DONE;

const TICK_REF_ALWAYS_ON: u32 = 1 << 27;
const ERR_WR_MASK: u32 = 1 << 26;
const TXD_INV: u32 = 1 << 22;
const RXD_INV: u32 = 1 << 19;
const TXFIFO_RST: u32 = 1 << 18;
const RXFIFO_RST: u32 = 1 << 17;
const IRDA_EN: u32 = 1 << 16;
const TX_FLOW_EN: u32 = 1 << 15;
const LOOPBACK: u32 = 1 << 14;
const TXD_BRK: u32 = 1 << 8;
const PARITY_EN: u32 = 1 << 1;
const PARITY_ODD: u32 = 1 << 0;
const RX_FLOW_EN: u32 = 1 << 23;
const RX_TOUT_EN: u32 = 1 << 31;
/// `UART_DL1_EN`, a stop bit more.
const DL1_EN: u32 = 1 << 2;
/// `UART_GLITCH_FILT`, which only baud rate detection uses, and its reset value.
const GLITCH_FILT: u32 = 0xff00;
const AUTOBAUD_RESET: u32 = 0x1000;
/// `UART_MEM_CONF_REG` at reset, which gives each FIFO 128 bytes.
const MEM_CONF_RESET: u32 = 0x88;
/// `UART_TX_SIZE` and `UART_RX_SIZE`.
const SIZES: u32 = 0x7f8;
const MEM_PD: u32 = 1 << 0;
/// Where the three high bits of the thresholds for `RXFIFO_FULL`, `TXFIFO_EMPTY` and
/// `RXFIFO_TOUT` lie in `UART_MEM_CONF_REG`, over the seven that lie in `UART_CONF1_REG`.
const FULL_HIGH: u32 = 25;
const EMPTY_HIGH: u32 = 28;
const TOUT_HIGH: u32 = 18;

const DEPTH: usize = 128;

/// The source clocks of the UARTs, in ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Clocks {
    pub(crate) apb: u64,
    pub(crate) ref_tick: u64,
}

/// A byte's place in time: where its start bit began, and how long its bits are.
#[derive(Clone, Copy, Debug)]
struct Frame {
    /// The tick its start bit began, or would have on the clock it now runs on.
    origin: i64,
    /// Ticks per source clock.
    clock: u64,
    /// Sixteenths of source clocks per bit.
    bit: u64,
}

impl Frame {
    /// The tick `halves` half bits after the start.
    fn at(&self, halves: u64) -> Tick {
        let clocks = self.bit * halves / 32;
        Tick((self.origin + (clocks * self.clock) as i64).max(0) as u64)
    }

    fn reclock(&mut self, now: Tick, clock: u64) {
        let clocks = (now.0 as i64 - self.origin) / self.clock as i64;
        self.origin = now.0 as i64 - clocks * clock as i64;
        self.clock = clock;
    }

    /// Gives the bits from the one under way at `now` on the length `bit`. What comes `next` half
    /// bits after the start comes no earlier than the next source clock.
    fn redivide(&mut self, now: Tick, bit: u64, next: u64) {
        let clocks = (now.0 as i64 - self.origin) / self.clock as i64;
        let start = |length: u64, bits: u64| (length * bits / 16) as i64;
        let begun = |&bits: &u64| start(self.bit, bits) <= clocks;
        let bits = (0..=next / 2).rev().find(begun).unwrap_or(0);
        let gone = start(bit, bits) + clocks - start(self.bit, bits);
        let gone = gone.min((bit * next / 32) as i64 - 1);
        self.origin += (clocks - gone) * self.clock as i64;
        self.bit = bit;
    }
}

/// A byte sent, from the tick its start bit began to the end of its stop bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sent {
    pub start: Tick,
    pub end: Tick,
    pub byte: u8,
}

/// A byte on its way out.
#[derive(Clone, Copy, Debug)]
struct Sending {
    start: Tick,
    frame: Frame,
    byte: u8,
    /// Its levels from the start bit to the first stop bit, the first in bit 0.
    levels: u16,
    bits: u8,
    /// The next bit to put on the line.
    next: u8,
    /// Half bits from the start to the end of the stop bits.
    halves: u64,
    /// No pad drove TXD at some moment from the start bit to the stop bit, so no line carried the
    /// whole byte, and it is not logged.
    cut: bool,
}

impl Sending {
    /// The half bits from the start to its next bit, or to the end of the stop bits.
    fn next_halves(&self) -> u64 {
        if self.next < self.bits {
            2 * u64::from(self.next)
        } else {
            self.halves
        }
    }
}

/// A byte on its way in.
#[derive(Clone, Copy, Debug)]
struct Taking {
    frame: Frame,
    /// The bits sampled so far, the start bit in bit 0.
    levels: u16,
    next: u8,
    /// The timeout its start bit stopped, which a fall that is no start bit gives back.
    times_out: Option<Tick>,
}

#[derive(Clone, Debug)]
pub(crate) struct Uart {
    index: usize,
    clocks: Clocks,
    clkdiv: u32,
    conf0: u32,
    conf1: u32,
    autobaud: u32,
    mem_conf: u32,
    idle_conf: u32,
    rs485_conf: u32,
    flow_conf: u32,
    /// `UART_FORCE_XOFF` holds the bytes in the TX FIFO, until `UART_FORCE_XON`.
    stopped: bool,
    /// The registers from `SLEEP_CONF` to `AT_CMD_CHAR` that only hold a value.
    held: [u32; 8],
    enabled: u32,
    raw: u32,
    tx: VecDeque<u8>,
    rx: VecDeque<u8>,
    /// Where the next byte enters and leaves the RX FIFO.
    rx_pointers: [usize; 2],
    sending: Option<Sending>,
    /// TXD, before its inversion.
    wire: bool,
    /// A pad drives TXD.
    on_pad: bool,
    /// Until when the line rests before the next byte.
    rests: Tick,
    taking: Option<Taking>,
    /// RXD, after its inversion.
    line: bool,
    times_out: Option<Tick>,
    /// Each byte sent, until the host takes it.
    sent: VecDeque<Sent>,
}

impl Uart {
    pub(crate) fn new(index: usize, clocks: Clocks) -> Uart {
        Uart {
            index,
            clocks,
            clkdiv: 0x2b6,
            conf0: 0x0800_001c,
            conf1: 0x6060,
            autobaud: AUTOBAUD_RESET,
            mem_conf: MEM_CONF_RESET,
            idle_conf: 0x00a4_0100,
            rs485_conf: 0,
            flow_conf: 0,
            stopped: false,
            held: [0xf0, 0, 0, 0, 0, 0, 0, 0],
            enabled: 0,
            raw: 0,
            tx: VecDeque::new(),
            rx: VecDeque::new(),
            rx_pointers: [0; 2],
            sending: None,
            wire: true,
            on_pad: true,
            rests: Tick(0),
            taking: None,
            line: true,
            times_out: None,
            sent: VecDeque::new(),
        }
    }

    /// Resets the registers and the FIFOs, and keeps the log of what it has sent.
    pub(crate) fn reset(&mut self) {
        let sent = std::mem::take(&mut self.sent);
        *self = Uart::new(self.index, self.clocks);
        self.sent = sent;
    }

    /// The level TXD drives.
    pub(crate) fn txd(&self) -> bool {
        self.wire ^ (self.conf0 & TXD_INV != 0)
    }

    /// Whether its interrupt line is high.
    pub(crate) fn interrupts(&self) -> bool {
        self.enabled != 0 && self.pending() & self.enabled != 0
    }

    /// Every byte sent that the host has not taken, by the end of its stop bits.
    pub(crate) fn take_sent(&mut self) -> Vec<(Tick, u8)> {
        let sent = self.sent.drain(..);
        sent.map(|sent| (sent.end, sent.byte)).collect()
    }

    /// The next byte sent by `through` that the host has not taken.
    pub(crate) fn next_sent(&mut self, through: Tick) -> Option<Sent> {
        self.sent.pop_front_if(|sent| sent.end <= through)
    }

    fn source(&self) -> u64 {
        if self.conf0 & TICK_REF_ALWAYS_ON != 0 {
            self.clocks.apb
        } else {
            self.clocks.ref_tick
        }
    }

    /// Changes the source clocks at `now`, and what the UART was timing with them.
    pub(crate) fn reclock(&mut self, now: Tick, clocks: Clocks) {
        let before = self.source();
        self.clocks = clocks;
        let clock = self.source();
        if clock == before {
            return;
        }
        if let Some(sending) = &mut self.sending {
            sending.frame.reclock(now, clock);
        }
        let waited = self.taking.as_mut().and_then(|taking| {
            taking.frame.reclock(now, clock);
            taking.times_out.as_mut()
        });
        for at in (self.times_out.iter_mut().chain(waited)).chain([&mut self.rests]) {
            at.0 = now.0 + at.0.saturating_sub(now.0) * clock / before;
        }
    }

    /// Leaves out `delta` ticks for which its clock stood.
    pub(crate) fn pause(&mut self, delta: u64) {
        if let Some(sending) = &mut self.sending {
            sending.frame.origin += delta as i64;
        }
        let waited = self.taking.as_mut().and_then(|taking| {
            taking.frame.origin += delta as i64;
            taking.times_out.as_mut()
        });
        for at in (self.times_out.iter_mut().chain(waited)).chain([&mut self.rests]) {
            at.0 += delta;
        }
    }

    /// Whether a byte is on its way out.
    pub(crate) fn sends(&self) -> bool {
        self.sending.is_some()
    }

    fn frame(&self, start: Tick) -> Frame {
        Frame {
            origin: start.0 as i64,
            clock: self.source(),
            bit: u64::from(self.clkdiv & 0xf_ffff) * 16 + u64::from(self.clkdiv >> 20 & 0xf),
        }
    }

    fn data_bits(&self) -> u8 {
        5 + (self.conf0 >> 2 & 0x3) as u8
    }

    /// The start, data, parity and first stop bits of `byte`, and how many they are.
    fn levels(&self, byte: u8) -> (u16, u8) {
        let data = self.data_bits();
        let byte = byte & (0xff >> (8 - data));
        let mut levels = u16::from(byte) << 1;
        let mut bits = 1 + data;
        if self.conf0 & PARITY_EN != 0 {
            let odd = self.conf0 & PARITY_ODD != 0;
            let parity = (byte.count_ones() % 2 == 1) ^ odd;
            levels |= u16::from(parity) << bits;
            bits += 1;
        }
        (levels | 1 << bits, bits + 1)
    }

    /// The stop bits' length in half bits.
    fn stop_halves(&self) -> u64 {
        let stop = u64::from(self.conf0 >> 4 & 0x3).max(1) + 1;
        stop + if self.rs485_conf & DL1_EN != 0 { 2 } else { 0 }
    }

    /// Starts the next byte at `at` if one waits and the line is free.
    fn start(&mut self, at: Tick) {
        if self.sending.is_some() || self.stopped || at < self.rests {
            return;
        }
        let Some(byte) = self.tx.pop_front() else {
            return;
        };
        let (levels, bits) = self.levels(byte);
        self.wire = false;
        self.sending = Some(Sending {
            start: at,
            frame: self.frame(at),
            byte,
            levels,
            bits,
            next: 1,
            halves: 2 * u64::from(bits - 1) + self.stop_halves(),
            cut: !self.on_pad,
        });
    }

    /// Takes whether a pad drives TXD from `now` on. A byte that loses it before its stop bit is cut.
    pub(crate) fn carry(&mut self, now: Tick, on_pad: bool) {
        self.on_pad = on_pad;
        if let Some(sending) = &mut self.sending
            && now < sending.frame.at(2 * u64::from(sending.bits - 1))
        {
            sending.cut |= !on_pad;
        }
    }

    /// Takes a new divider at `now`, for the bytes under way too.
    fn divide(&mut self, now: Tick, clkdiv: u32) {
        if clkdiv == self.clkdiv {
            return;
        }
        self.clkdiv = clkdiv;
        let bit = self.frame(now).bit;
        if let Some(sending) = &mut self.sending {
            let next = sending.next_halves();
            sending.frame.redivide(now, bit, next);
        }
        if let Some(taking) = &mut self.taking {
            let next = 2 * u64::from(taking.next) + 1;
            taking.frame.redivide(now, bit, next);
        }
    }

    /// The next tick at which TXD may change.
    pub(crate) fn next_edge(&self) -> Option<Tick> {
        match &self.sending {
            Some(sending) => Some(sending.frame.at(sending.next_halves())),
            None => (!self.tx.is_empty() && !self.stopped).then_some(self.rests),
        }
    }

    /// The tick at which the byte on its way out ends.
    pub(crate) fn sent_at(&self) -> Option<Tick> {
        let sending = self.sending.as_ref();
        sending.map(|sending| sending.frame.at(sending.halves))
    }

    /// The tick of its next own step: a bit sent or sampled, or the timeout.
    pub(crate) fn next_event(&self) -> Option<Tick> {
        let sample = self
            .taking
            .as_ref()
            .map(|taking| taking.frame.at(2 * u64::from(taking.next) + 1));
        [self.next_edge(), sample, self.times_out]
            .into_iter()
            .flatten()
            .min()
    }

    /// Runs its own steps due at `at`, which [`Uart::next_event`] gave, and returns whether a byte
    /// it sent ended there. A sample reads the line as it stood before `at`.
    pub(crate) fn step(&mut self, at: Tick) -> bool {
        self.sample(at);
        if self.times_out.is_some_and(|out| out <= at) {
            self.times_out = None;
            self.raw |= TOUT;
        }
        if self.next_edge().is_none_or(|edge| edge > at) {
            return false;
        }
        match &mut self.sending {
            Some(sending) if sending.next < sending.bits => {
                self.wire = sending.levels >> sending.next & 1 != 0;
                sending.next += 1;
            }
            Some(sending) => {
                if !sending.cut {
                    self.sent.push_back(Sent {
                        start: sending.start,
                        end: at,
                        byte: sending.byte,
                    });
                }
                self.sending = None;
                if self.tx.is_empty() {
                    self.raw |= TX_DONE;
                    let idle = u64::from(self.idle_conf >> 10 & 0x3ff);
                    self.rests = self.frame(at).at(2 * idle);
                }
                self.start(at);
                return true;
            }
            None => self.start(at),
        }
        false
    }

    /// Takes RXD's level from `at` on.
    pub(crate) fn note(&mut self, at: Tick, rxd: bool) {
        let level = if self.conf0 & LOOPBACK != 0 {
            self.wire
        } else {
            rxd
        };
        let level = level ^ (self.conf0 & RXD_INV != 0);
        if self.line && !level && self.taking.is_none() {
            self.taking = Some(Taking {
                frame: self.frame(at),
                levels: 0,
                next: 0,
                times_out: self.times_out.take(),
            });
        }
        self.line = level;
    }

    fn sample(&mut self, at: Tick) {
        let Some(taking) = &mut self.taking else {
            return;
        };
        if taking.frame.at(2 * u64::from(taking.next) + 1) > at {
            return;
        }
        taking.levels |= u16::from(self.line) << taking.next;
        taking.next += 1;
        let taking = *taking;
        if taking.levels & 1 != 0 {
            // The fall was shorter than half a bit.
            self.taking = None;
            self.times_out = taking.times_out.filter(|_| !self.rx.is_empty());
            return;
        }
        let data = self.data_bits();
        let byte = (taking.levels >> 1) as u8 & (0xff >> (8 - data));
        let (sent, bits) = self.levels(byte);
        if taking.next < bits {
            return;
        }
        self.taking = None;
        let parity = 1 << (1 + data);
        let has_parity = self.conf0 & PARITY_EN != 0;
        let bad_parity = has_parity && (sent ^ taking.levels) & parity != 0;
        let bad_stop = !self.line;
        self.raw |= if bad_parity { PARITY_ERR } else { 0 };
        self.raw |= if bad_stop { FRM_ERR } else { 0 };
        self.raw |= if taking.levels == 0 { BRK } else { 0 };
        if self.conf0 & ERR_WR_MASK == 0 || !(bad_parity || bad_stop) {
            self.take(byte);
        }
        self.arm(taking.frame.at(2 * u64::from(bits)));
    }

    fn take(&mut self, byte: u8) {
        if self.conf0 & RXFIFO_RST != 0 {
            return;
        }
        if self.rx.len() >= DEPTH {
            self.raw |= OVF;
            return;
        }
        self.rx.push_back(byte);
        self.rx_pointers[0] = (self.rx_pointers[0] + 1) % DEPTH;
    }

    /// Arms the timeout from the end of a byte.
    fn arm(&mut self, from: Tick) {
        let units = self.threshold(24, TOUT_HIGH) as u64;
        let halves = if self.conf0 & TICK_REF_ALWAYS_ON != 0 {
            16 * units
        } else {
            units / 4
        };
        let armed = self.conf1 & RX_TOUT_EN != 0 && !self.rx.is_empty();
        self.times_out = armed.then(|| self.frame(from).at(halves));
    }

    /// The threshold with its low bits at `low` in `UART_CONF1_REG` and its high ones at `high` in
    /// `UART_MEM_CONF_REG`.
    fn threshold(&self, low: u32, high: u32) -> usize {
        ((self.mem_conf >> high & 0x7) << 7 | self.conf1 >> low & 0x7f) as usize
    }

    fn pending(&self) -> u32 {
        let full = self.rx.len() > self.threshold(0, FULL_HIGH);
        let empty = self.tx.len() <= self.threshold(8, EMPTY_HIGH);
        self.raw | if full { FULL } else { 0 } | if empty { EMPTY } else { 0 }
    }

    /// Takes a byte from the RX FIFO, as a read of its register does. An empty one gives 0.
    fn pop(&mut self) -> u8 {
        let Some(byte) = self.rx.pop_front() else {
            return 0;
        };
        self.rx_pointers[1] = (self.rx_pointers[1] + 1) % DEPTH;
        byte
    }

    fn held(offset: u32) -> Option<usize> {
        let at = match offset {
            SLEEP_CONF..=SWFC_CONF => (offset - SLEEP_CONF) / 4,
            0x48..=AT_CMD_LAST => 2 + (offset - 0x48) / 4,
            _ => return None,
        };
        Some(at as usize)
    }

    pub(crate) fn read(&mut self, offset: u32) -> Option<u32> {
        if let Some(at) = Self::held(offset) {
            return Some(self.held[at]);
        }
        Some(match offset {
            FIFO => self.pop().into(),
            INT_RAW => self.pending(),
            INT_ST => self.pending() & self.enabled,
            INT_ENA => self.enabled,
            INT_CLR => 0,
            FLOW_CONF => self.flow_conf,
            CLKDIV => self.clkdiv,
            AUTOBAUD => self.autobaud,
            STATUS => {
                // `UART_ST_UTX_OUT` is 0 at rest. The model gives 1 through a byte.
                let busy = u32::from(self.sending.is_some()) << 24;
                let txd = u32::from(self.wire) << 31;
                let counts = (self.tx.len() as u32) << 16 | self.rx.len() as u32;
                txd | busy | u32::from(self.line) << 15 | counts
            }
            CONF0 => self.conf0,
            CONF1 => self.conf1,
            IDLE_CONF => self.idle_conf,
            RS485_CONF => self.rs485_conf,
            MEM_CONF => self.mem_conf,
            MEM_RX_STATUS => (self.rx_pointers[0] as u32) << 13 | (self.rx_pointers[1] as u32) << 2,
            DATE => 0x1512_2500,
            ID => 0x500,
            _ => return None,
        })
    }

    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
    ) -> Option<Result<(), Refused>> {
        let refused = |what| Some(Err(Refused::Setting(PARTS[self.index], what)));
        if let Some(at) = Self::held(offset) {
            self.held[at] = value;
            return Some(Ok(()));
        }
        match offset {
            FIFO => {
                if self.clkdiv & 0xf_ffff == 0 {
                    return refused("a byte sent with a divider of 0");
                }
                if self.tx.len() < DEPTH && self.conf0 & TXFIFO_RST == 0 {
                    self.tx.push_back(value as u8);
                }
                self.start(now);
            }
            INT_ENA if value & !MODELED != 0 => {
                return refused("an interrupt on flow control, a break sent or a character");
            }
            INT_ENA => self.enabled = value,
            INT_CLR => self.raw &= !value,
            CLKDIV if value & 0xf_ffff == 0 && self.sending.is_some() => {
                return refused("a divider of 0 while a byte is on its way out");
            }
            CLKDIV => self.divide(now, value),
            AUTOBAUD if value & 1 != 0 => return refused("baud rate detection"),
            AUTOBAUD => self.autobaud = value & GLITCH_FILT,
            CONF0 => {
                let what = match value {
                    _ if value & IRDA_EN != 0 => "IrDA",
                    _ if value & TX_FLOW_EN != 0 => "hardware flow control",
                    _ if value & TXD_BRK != 0 => "a break",
                    _ => return self.write_conf0(now, value),
                };
                return refused(what);
            }
            CONF1 if value & RX_FLOW_EN != 0 => return refused("hardware flow control"),
            CONF1 => self.conf1 = value,
            FLOW_CONF if value & !(FORCE_XON | FORCE_XOFF) != 0 => {
                return refused("software flow control");
            }
            FLOW_CONF => {
                self.flow_conf = value;
                if value & FORCE_XOFF != 0 {
                    self.stopped = true;
                } else if value & FORCE_XON != 0 {
                    self.stopped = false;
                    self.start(now);
                }
            }
            IDLE_CONF => self.idle_conf = value,
            RS485_CONF if value & !DL1_EN != 0 => return refused("RS-485"),
            RS485_CONF => self.rs485_conf = value,
            MEM_CONF if (value ^ MEM_CONF_RESET) & SIZES != 0 => {
                return refused("a FIFO of other than 128 bytes");
            }
            MEM_CONF if value & MEM_PD != 0 => return refused("a FIFO with its power off"),
            MEM_CONF => self.mem_conf = value,
            _ => return None,
        }
        Some(Ok(()))
    }

    fn write_conf0(&mut self, now: Tick, value: u32) -> Option<Result<(), Refused>> {
        if value & TXFIFO_RST != 0 {
            self.tx.clear();
        }
        if value & RXFIFO_RST != 0 {
            self.rx.clear();
            self.rx_pointers = [0; 2];
        }
        self.conf0 = value;
        let clock = self.source();
        if let Some(sending) = &mut self.sending
            && sending.frame.clock != clock
        {
            sending.frame.reclock(now, clock);
        }
        if let Some(taking) = &mut self.taking
            && taking.frame.clock != clock
        {
            taking.frame.reclock(now, clock);
        }
        Some(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The APB clock at 80 MHz, on which a divider of 10 makes a bit 60 ticks.
    const CLOCKS: Clocks = Clocks {
        apb: 6,
        ref_tick: 480,
    };

    fn uart() -> Uart {
        let mut uart = Uart::new(0, CLOCKS);
        write(&mut uart, 0, CLKDIV, 10);
        write(&mut uart, 0, IDLE_CONF, 0);
        uart
    }

    fn write(uart: &mut Uart, now: u64, offset: u32, value: u32) {
        uart.write(Tick(now), offset, value).unwrap().unwrap();
    }

    /// Runs `uart` through `end` with RXD on its own TXD, and returns each change of TXD.
    fn run(uart: &mut Uart, end: u64) -> Vec<(u64, bool)> {
        let mut changes = Vec::new();
        let mut level = uart.txd();
        while let Some(at) = uart.next_event().filter(|at| at.0 <= end) {
            uart.step(at);
            uart.note(at, uart.txd());
            if uart.txd() != level {
                level = uart.txd();
                changes.push((at.0, level));
            }
        }
        changes
    }

    #[test]
    fn bytes_go_out_back_to_back_and_come_back_in() {
        let mut uart = uart();
        for byte in [0x55, 0xff] {
            write(&mut uart, 100, FIFO, byte);
        }
        uart.note(Tick(100), uart.txd());
        let changes = run(&mut uart, 5_000);
        assert_eq!(changes[..3], [(160, true), (220, false), (280, true)]);
        assert_eq!(changes[9..], [(700, false), (760, true)]);
        let sent = uart.take_sent();
        assert_eq!(sent, [(Tick(700), 0x55), (Tick(1300), 0xff)]);
        assert_eq!(uart.read(STATUS).unwrap() & 0xff, 2);
        assert_eq!(uart.read(FIFO), Some(0x55));
        assert_eq!(uart.read(FIFO), Some(0xff));
        assert_eq!(uart.read(MEM_RX_STATUS), Some(2 << 13 | 2 << 2));
        assert_ne!(uart.read(INT_RAW).unwrap() & TX_DONE, 0);
        assert_eq!(uart.read(INT_RAW).unwrap() & (FRM_ERR | PARITY_ERR), 0);
    }

    #[test]
    fn a_held_transmitter_ends_its_byte_and_goes_on_when_let_go() {
        let mut uart = uart();
        for byte in [0x55, 0xff] {
            write(&mut uart, 100, FIFO, byte);
        }
        write(&mut uart, 200, FLOW_CONF, FORCE_XOFF);
        run(&mut uart, 5_000);
        assert_eq!(uart.take_sent(), [(Tick(700), 0x55)]);
        assert!(!uart.sends());
        uart.pause(1_000);
        write(&mut uart, 6_000, FLOW_CONF, 0);
        assert!(!uart.sends(), "until UART_FORCE_XON");
        write(&mut uart, 6_000, FLOW_CONF, FORCE_XON);
        run(&mut uart, 9_000);
        assert_eq!(uart.take_sent(), [(Tick(6_600), 0xff)]);
        let refused = uart.write(Tick(9_000), FLOW_CONF, 1);
        assert!(refused.unwrap().is_err(), "the bytes that hold it");
    }

    #[test]
    fn a_fraction_spreads_over_the_bits_and_the_format_sets_the_length() {
        let mut uart = uart();
        write(&mut uart, 0, CLKDIV, 8 << 20 | 10);
        // 7 data bits, even parity and 2 stop bits: 11 bits of 10.5 clocks.
        write(
            &mut uart,
            0,
            CONF0,
            TICK_REF_ALWAYS_ON | 3 << 4 | 2 << 2 | PARITY_EN,
        );
        write(&mut uart, 0, FIFO, 0x01);
        uart.note(Tick(0), false);
        let changes = run(&mut uart, 5_000);
        let parity = [(504, true)];
        assert_eq!(changes[..3], [(60, true), (126, false), parity[0]]);
        assert_eq!(uart.take_sent(), [(Tick(115 * 6), 0x01)]);
        assert_eq!(uart.read(FIFO), Some(0x01));
        assert_eq!(uart.read(INT_RAW).unwrap() & PARITY_ERR, 0);
    }

    #[test]
    fn a_byte_times_out_after_the_bits_it_names() {
        let mut uart = uart();
        write(&mut uart, 0, CONF1, RX_TOUT_EN | 2 << 24 | 0x60);
        write(&mut uart, 0, INT_ENA, TOUT);
        write(&mut uart, 0, FIFO, 0x00);
        uart.note(Tick(0), false);
        run(&mut uart, 600 + 16 * 60 - 1);
        assert!(!uart.interrupts());
        run(&mut uart, 600 + 16 * 60);
        assert!(uart.interrupts());
        write(&mut uart, 2_000, INT_CLR, TOUT);
        assert!(!uart.interrupts());
    }

    /// A bit is 60 ticks, so the first byte's stop bit starts at 640.
    #[test]
    fn a_byte_is_logged_once_a_pad_drove_it_up_to_its_stop_bit() {
        for (off, on, logged) in [
            (639, 5_000, vec![]),
            (640, 5_000, vec![(Tick(700), 0x55)]),
            (300, 400, vec![(Tick(1300), 0xff)]),
            (0, 5_000, vec![]),
        ] {
            let mut uart = uart();
            uart.carry(Tick(0), off != 0);
            for byte in [0x55, 0xff] {
                write(&mut uart, 100, FIFO, byte);
            }
            run(&mut uart, off);
            uart.carry(Tick(off), false);
            run(&mut uart, on);
            uart.carry(Tick(on), true);
            run(&mut uart, 5_000);
            assert_eq!(uart.take_sent(), logged, "off its pad from {off} to {on}");
        }
    }

    #[test]
    fn a_fall_that_is_no_start_bit_leaves_the_timeout_as_it_was() {
        let mut uart = uart();
        write(&mut uart, 0, CONF1, RX_TOUT_EN | 2 << 24 | 0x60);
        write(&mut uart, 0, INT_ENA, TOUT);
        write(&mut uart, 0, FIFO, 0x00);
        uart.note(Tick(0), false);
        run(&mut uart, 700);
        uart.note(Tick(700), false);
        uart.note(Tick(710), true);
        run(&mut uart, 600 + 16 * 60);
        assert!(uart.interrupts());
    }

    #[test]
    fn an_empty_fifo_interrupts_at_a_threshold_of_0() {
        let mut uart = uart();
        write(&mut uart, 0, CONF1, 0x60);
        write(&mut uart, 0, INT_ENA, EMPTY);
        assert!(uart.interrupts());
        for _ in 0..3 {
            write(&mut uart, 0, FIFO, 0x55);
        }
        assert!(!uart.interrupts(), "one byte on its way and two that wait");
        run(&mut uart, 600);
        assert!(!uart.interrupts());
        run(&mut uart, 1_200);
        assert!(uart.interrupts(), "the last byte left the FIFO");
    }

    #[test]
    fn a_threshold_has_its_high_bits_in_the_memory_register() {
        let mut uart = uart();
        write(&mut uart, 0, CONF1, RX_TOUT_EN);
        write(&mut uart, 0, FIFO, 0x00);
        uart.note(Tick(0), false);
        run(&mut uart, 600);
        assert_ne!(uart.read(INT_RAW).unwrap() & FULL, 0, "a byte over 0");
        let high = 1 << FULL_HIGH | 1 << EMPTY_HIGH | 1 << TOUT_HIGH;
        write(&mut uart, 600, MEM_CONF, MEM_CONF_RESET | high);
        assert_eq!(uart.read(MEM_CONF), Some(MEM_CONF_RESET | high));
        for _ in 0..DEPTH {
            write(&mut uart, 600, FIFO, 0x00);
        }
        assert_eq!(uart.read(INT_RAW).unwrap() & (FULL | EMPTY), EMPTY);
        assert_eq!(uart.threshold(24, TOUT_HIGH), 128);
        let mut refused = |value| uart.write(Tick(600), MEM_CONF, value).unwrap().is_err();
        assert!(refused(0x90) && refused(MEM_CONF_RESET | MEM_PD));
    }

    #[test]
    fn a_fifo_held_in_reset_takes_nothing() {
        let mut uart = uart();
        let conf0 = uart.read(CONF0).unwrap();
        write(&mut uart, 0, CONF0, conf0 | RXFIFO_RST);
        write(&mut uart, 0, FIFO, 0x55);
        uart.note(Tick(0), uart.txd());
        run(&mut uart, 5_000);
        assert_eq!(uart.read(STATUS).unwrap() & 0xff, 0, "it got no byte");
        write(&mut uart, 5_000, CONF0, conf0 | TXFIFO_RST);
        write(&mut uart, 5_000, FIFO, 0x55);
        assert_eq!(uart.next_event(), None, "it sends no byte");
        write(&mut uart, 5_000, CONF0, conf0);
        write(&mut uart, 5_000, FIFO, 0x55);
        uart.note(Tick(5_000), uart.txd());
        run(&mut uart, 10_000);
        assert_eq!(uart.read(FIFO), Some(0x55));
    }

    #[test]
    fn a_line_held_low_is_a_break() {
        let mut uart = uart();
        uart.note(Tick(0), false);
        while let Some(at) = uart.next_event() {
            uart.step(at);
        }
        let raw = uart.read(INT_RAW).unwrap();
        assert_eq!(raw & (BRK | FRM_ERR), BRK | FRM_ERR);
        uart.note(Tick(2_000), true);
        uart.note(Tick(2_010), false);
        uart.note(Tick(2_020), true);
        uart.step(uart.next_event().unwrap());
        assert_eq!(uart.next_event(), None, "a glitch starts no byte");
    }

    #[test]
    fn a_slower_clock_stretches_the_rest_of_a_byte() {
        let mut uart = uart();
        write(&mut uart, 0, FIFO, 0xff);
        let slower = Clocks {
            apb: 12,
            ref_tick: 480,
        };
        uart.reclock(Tick(30), slower);
        assert_eq!(uart.next_event(), Some(Tick(90)));
        run(&mut uart, 5_000);
        assert_eq!(uart.take_sent(), [(Tick(30 + 2 * 570), 0xff)]);
    }

    #[test]
    fn a_new_divider_sets_the_bits_still_to_come() {
        // A bit of 60 ticks, then of 120 from 30 ticks into the first data bit.
        let mut slower = uart();
        write(&mut slower, 0, FIFO, 0x55);
        slower.note(Tick(0), slower.txd());
        let mut changes = run(&mut slower, 90);
        write(&mut slower, 90, CLKDIV, 20);
        changes.extend(run(&mut slower, 5_000));
        assert_eq!(changes[..3], [(60, true), (180, false), (300, true)]);
        assert_eq!(slower.take_sent(), [(Tick(180 + 8 * 120), 0x55)]);
        assert_eq!(slower.read(FIFO), Some(0x55), "the receiver follows");
        // The bit under way is past the new length of 12 ticks, so it ends at the next clock.
        let mut faster = uart();
        write(&mut faster, 0, FIFO, 0x55);
        let mut changes = run(&mut faster, 93);
        write(&mut faster, 93, CLKDIV, 2);
        changes.extend(run(&mut faster, 5_000));
        assert_eq!(changes[..3], [(60, true), (96, false), (108, true)]);
        assert_eq!(faster.take_sent(), [(Tick(96 + 8 * 12), 0x55)]);
    }

    #[test]
    fn what_it_does_not_do_is_refused_by_name() {
        let mut uart = uart();
        let mut refusal = |offset, value| {
            let refused = uart.write(Tick(0), offset, value).unwrap().unwrap_err();
            refused.to_string()
        };
        assert!(refusal(CONF0, TX_FLOW_EN).contains("hardware flow control"));
        assert!(refusal(CONF0, TXD_BRK).contains("a break"));
        assert!(refusal(RS485_CONF, 1).contains("RS-485"));
        assert!(refusal(AUTOBAUD, 1).contains("baud rate detection"));
        assert!(refusal(INT_ENA, 1 << 18).contains("a character"));
        assert_eq!(uart.read(AUTOBAUD), Some(AUTOBAUD_RESET));
        write(&mut uart, 0, AUTOBAUD, 0x0800);
        assert_eq!(uart.read(AUTOBAUD), Some(0x0800), "the filter alone");
        write(&mut uart, 0, FIFO, 0);
        assert!(uart.write(Tick(0), CLKDIV, 0).unwrap().is_err());
    }
}
