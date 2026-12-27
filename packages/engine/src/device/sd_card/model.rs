//! An SD memory card in SPI mode, as a device. The bus gives it bytes and asks for the byte it
//! shifts out beside each one. It decodes the commands, keeps the blocks and is busy after a
//! write.
//!
//! "SD" is the SD Physical Layer Simplified Specification, version 3.01. It is a high capacity
//! card (SDHC), addressed in blocks of 512 bytes.

use std::collections::BTreeMap;
use std::sync::Arc;

use orbe_model::{
    Cx, Device, Draw, Drives, Error, Levels, Params, Spi, SpiPhase, SpiTarget, State, Stop, Time,
};

pub(crate) const WATCH_CS: usize = 0;
pub(crate) const WATCH_SCLK: usize = 1;
pub(crate) const WATCH_DI: usize = 2;

/// The bytes of a block.
pub const BLOCK: usize = 512;
/// The blocks a step of the CSD's `C_SIZE` counts, 512 KB (SD 5.3.3).
pub const CAPACITY_STEP: u32 = 1024;

/// SD 6.6.1, the operating supply of a high voltage card, 2.7 V to 3.6 V.
const VDD_MIN_V: f64 = 2.7;
/// The band under it the card keeps running in. The sheet gives none, so this is a guess.
const VDD_RELEASE_V: f64 = 0.9 * VDD_MIN_V;

/// SD 5.3.3: a high capacity card's CSD gives `TAAC` as 1 ms.
const READ_PS: u64 = 1_000_000_000;
/// SD 5.3.3 and 4.6.2.2: the typical block program time is the read access time times
/// `R2W_FACTOR`, 4 on a high capacity card.
const WRITE_PS: u64 = 4 * READ_PS;
/// From the first `ACMD41` to the end of the start. SD 4.2.3 allows 1 s. This is a guess.
const START_PS: u64 = 20_000_000_000;

/// Ampere in standby and while it writes, typical, from ADTEC's industrial microSD sheet, table 4,
/// at 3.3 V. The most it allows while writing is 200 mA.
const IDLE_A: f64 = 0.3e-3;
const WRITE_A: f64 = 76e-3;

const IN_IDLE: u8 = 1 << 0;
const ILLEGAL: u8 = 1 << 2;
const BAD_CRC: u8 = 1 << 3;
const PARAMETER: u8 = 1 << 6;

/// The blocks a card holds: the bytes it came with, and the blocks written since. A copy shares
/// both, so it costs two pointers.
#[derive(Clone, Debug)]
pub struct Disk {
    /// The card's first bytes. Every block past them reads 0.
    image: Arc<[u8]>,
    blocks: u32,
    written: Arc<BTreeMap<u32, Arc<[u8; BLOCK]>>>,
}

impl Disk {
    pub fn new(image: Arc<[u8]>, blocks: u32) -> Disk {
        Disk {
            image,
            blocks,
            written: Arc::default(),
        }
    }

    pub fn read(&self, block: u32) -> Arc<[u8; BLOCK]> {
        if let Some(bytes) = self.written.get(&block) {
            return Arc::clone(bytes);
        }
        let mut out = [0; BLOCK];
        let from = (block as usize * BLOCK).min(self.image.len());
        let bytes = &self.image[from..(from + BLOCK).min(self.image.len())];
        out[..bytes.len()].copy_from_slice(bytes);
        Arc::new(out)
    }

    /// Puts `bytes` at `block`, and gives what a block written before held.
    fn put(&mut self, block: u32, bytes: Option<Arc<[u8; BLOCK]>>) -> Option<Arc<[u8; BLOCK]>> {
        let written = Arc::make_mut(&mut self.written);
        match bytes {
            Some(bytes) => written.insert(block, bytes),
            None => written.remove(&block),
        }
    }

    /// Every byte up to the end of the last block the card came with or took.
    pub fn bytes(&self) -> Vec<u8> {
        let last = self
            .written
            .keys()
            .next_back()
            .map_or(0, |&k| k as usize + 1);
        let mut out = self.image.to_vec();
        out.resize(out.len().next_multiple_of(BLOCK).max(last * BLOCK), 0);
        for (&block, bytes) in self.written.iter() {
            let at = block as usize * BLOCK;
            out[at..at + BLOCK].copy_from_slice(&bytes[..]);
        }
        out
    }
}

/// SD 4.5, the CRC of a command, with the end bit.
pub(crate) fn crc7(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &byte in bytes {
        for bit in (0..8).rev() {
            let carry = (crc >> 6 ^ byte >> bit) & 1;
            crc = ((crc << 1) & 0x7F) ^ (carry * 0x09);
        }
    }
    crc << 1 | 1
}

/// SD 4.5, the CRC of a block.
pub(crate) fn crc16(bytes: &[u8]) -> [u8; 2] {
    let crc = bytes.iter().fold(0u16, |crc, &byte| {
        (0..8).fold(crc ^ u16::from(byte) << 8, |crc, _| {
            (crc << 1) ^ ((crc >> 15) * 0x1021)
        })
    });
    crc.to_be_bytes()
}

/// The bytes of an answer that are not a block's. The longest is a CSD: a gap, R1, a gap, the
/// token, 16 bytes and their CRC.
#[derive(Clone, Copy, Debug, Default)]
struct Reply {
    bytes: [u8; 24],
    len: u8,
    at: u8,
}

impl Reply {
    fn of(parts: &[&[u8]]) -> Reply {
        let mut reply = Reply::default();
        for &byte in parts.iter().copied().flatten() {
            reply.bytes[usize::from(reply.len)] = byte;
            reply.len += 1;
        }
        reply
    }

    fn next(&mut self) -> Option<u8> {
        (self.at < self.len).then(|| {
            self.at += 1;
            self.bytes[usize::from(self.at - 1)]
        })
    }
}

/// A block on its way out, after `ready`: its token, its bytes, then its CRC.
#[derive(Clone, Debug)]
struct Sending {
    block: u32,
    bytes: Arc<[u8; BLOCK]>,
    ready: Time,
    at: usize,
    many: bool,
}

/// Blocks on their way in, to `block` next.
#[derive(Clone, Copy, Debug)]
struct Writing {
    block: u32,
    many: bool,
}

/// What a block held before the write under way.
type Undo = (u32, Option<Arc<[u8; BLOCK]>>);

#[derive(Clone, Debug)]
pub struct SdCard {
    disk: Disk,
    /// The time it reached.
    now: Time,
    selected: bool,
    /// The bytes of the transaction under way it has taken, and the byte it shifts out beside
    /// the next one, once the host asked for it.
    taken: usize,
    out: Option<u8>,
    command: [u8; 6],
    command_len: usize,
    /// It is in the idle state, before the start `ACMD41` asks for is over.
    idle: bool,
    started: Option<Time>,
    /// The last command was `CMD55`.
    app: bool,
    checks_crc: bool,
    reply: Reply,
    sending: Option<Sending>,
    writing: Option<Writing>,
    /// The block coming in with its token and CRC, and how much of it came.
    block: [u8; 1 + BLOCK + 2],
    block_len: usize,
    busy: Option<Time>,
    undo: Option<Undo>,
    commands: u32,
}

impl SdCard {
    pub fn with_disk(disk: Disk) -> SdCard {
        SdCard {
            disk,
            now: Time::from_ps(0),
            selected: false,
            taken: 0,
            out: None,
            command: [0; 6],
            command_len: 0,
            idle: true,
            started: None,
            app: false,
            checks_crc: false,
            reply: Reply::default(),
            sending: None,
            writing: None,
            block: [0; 1 + BLOCK + 2],
            block_len: 0,
            busy: None,
            undo: None,
            commands: 0,
        }
    }

    pub fn disk(&self) -> &Disk {
        &self.disk
    }

    fn is_busy(&self, at: Time) -> bool {
        self.busy.is_some_and(|until| at < until)
    }

    /// The byte it shifts out from `at`.
    fn shift_out(&mut self, at: Time) -> u8 {
        if let Some(byte) = self.reply.next() {
            return byte;
        }
        if self.is_busy(at) {
            return 0;
        }
        let Some(sending) = &mut self.sending else {
            return 0xFF;
        };
        if at < sending.ready {
            return 0xFF;
        }
        let byte = match sending.at {
            0 => 0xFE,
            k if k <= BLOCK => sending.bytes[k - 1],
            k => crc16(&sending.bytes[..])[k - 1 - BLOCK],
        };
        sending.at += 1;
        if sending.at == 1 + BLOCK + 2 {
            let next = sending.block + 1;
            self.sending = (sending.many && next < self.disk.blocks).then(|| Sending {
                block: next,
                bytes: self.disk.read(next),
                ready: Time::from_ps(at.as_ps() + 1),
                at: 0,
                many: true,
            });
        }
        byte
    }

    /// Takes the byte that came in by `at`.
    fn shift_in(&mut self, at: Time, byte: u8) {
        if self.command_len == 0
            && let Some(writing) = self.writing
        {
            if self.block_len > 0 {
                self.block[self.block_len] = byte;
                self.block_len += 1;
                if self.block_len == self.block.len() {
                    self.block_len = 0;
                    self.store(at, writing);
                }
                return;
            }
            match byte {
                0xFE if !writing.many => self.block_len = 1,
                0xFC if writing.many => self.block_len = 1,
                0xFD if writing.many => {
                    self.writing = None;
                    self.reply = Reply::of(&[&[0xFF]]);
                    self.program(at);
                }
                _ => {}
            }
            if self.block_len > 0 || byte & 0xC0 != 0x40 {
                return;
            }
        }
        if self.command_len == 0 && byte & 0xC0 != 0x40 {
            return;
        }
        self.command[self.command_len] = byte;
        self.command_len += 1;
        if self.command_len == 6 {
            self.command_len = 0;
            if !self.is_busy(at) {
                self.run(at, self.command);
            }
        }
    }

    fn program(&mut self, at: Time) {
        self.busy = Some(Time::from_ps(at.as_ps() + WRITE_PS));
    }

    /// Ends a block with its data response (SD 7.3.3.1), and writes it when it came whole.
    fn store(&mut self, at: Time, writing: Writing) {
        let data: [u8; BLOCK] = self.block[1..=BLOCK].try_into().expect("a block");
        let crc = &self.block[1 + BLOCK..];
        let next = Writing {
            block: writing.block + 1,
            many: true,
        };
        self.writing = writing.many.then_some(next);
        if self.checks_crc && crc16(&data)[..] != *crc {
            self.reply = Reply::of(&[&[0xEB]]);
            return;
        }
        if writing.block >= self.disk.blocks {
            self.reply = Reply::of(&[&[0xED]]);
            return;
        }
        let before = self.disk.put(writing.block, Some(Arc::new(data)));
        self.undo = Some((writing.block, before));
        self.reply = Reply::of(&[&[0xE5]]);
        self.program(at);
    }

    fn run(&mut self, at: Time, command: [u8; 6]) {
        self.commands += 1;
        let index = command[0] & 0x3F;
        let argument = u32::from_be_bytes(command[1..5].try_into().expect("four bytes"));
        let app = std::mem::take(&mut self.app);
        self.sending = None;
        if self.started.is_some_and(|ready| at >= ready) {
            self.idle = false;
        }
        // SD 7.2.2: it checks CMD0 and CMD8 always, and every command once CMD59 asks.
        if (self.checks_crc || matches!(index, 0 | 8)) && crc7(&command[..5]) != command[5] {
            self.answer_r1(BAD_CRC, &[]);
            return;
        }
        let sector = argument;
        match (index, app) {
            (0, _) => {
                self.idle = true;
                self.started = None;
                self.checks_crc = false;
                self.writing = None;
                self.answer_r1(0, &[]);
            }
            (8, _) => self.answer_r1(0, &[0, 0, command[3] & 0x0F, command[4]]),
            (55, _) => {
                self.app = true;
                self.answer_r1(0, &[]);
            }
            (41, true) => {
                // SD 4.2.3: a high capacity card starts only for a host that knows them.
                if argument & 1 << 30 != 0 {
                    self.started
                        .get_or_insert(Time::from_ps(at.as_ps() + START_PS));
                }
                self.answer_r1(0, &[]);
            }
            // The voltage window, and once started that it has, with block addresses.
            (58, _) => {
                let started = if self.idle { 0 } else { 0xC0 };
                self.answer_r1(0, &[started, 0xFF, 0x80, 0]);
            }
            (59, _) => {
                self.checks_crc = argument & 1 != 0;
                self.answer_r1(0, &[]);
            }
            (_, _) if self.idle => self.answer_r1(ILLEGAL, &[]),
            (9, _) => self.answer_register(self.csd()),
            (10, _) => self.answer_register(cid()),
            (12, _) => {
                self.reply = Reply::of(&[&[0xFF, 0]]);
            }
            (13, false) => self.answer_r1(0, &[0]),
            (16, _) | (23 | 42, true) => self.answer_r1(0, &[]),
            (17 | 18 | 24 | 25, _) if sector >= self.disk.blocks => self.answer_r1(PARAMETER, &[]),
            (17 | 18, _) => {
                self.answer_r1(0, &[]);
                self.sending = Some(Sending {
                    block: sector,
                    bytes: self.disk.read(sector),
                    ready: Time::from_ps(at.as_ps() + READ_PS),
                    at: 0,
                    many: index == 18,
                });
            }
            (24 | 25, _) => {
                self.answer_r1(0, &[]);
                self.writing = Some(Writing {
                    block: sector,
                    many: index == 25,
                });
            }
            _ => self.answer_r1(ILLEGAL, &[]),
        }
    }

    /// A byte goes by before the answer, the shortest NCR (SD 7.5.1.1).
    fn answer_r1(&mut self, flags: u8, rest: &[u8]) {
        let r1 = flags | if self.idle { IN_IDLE } else { 0 };
        self.reply = Reply::of(&[&[0xFF, r1], rest]);
    }

    fn answer_register(&mut self, register: [u8; 16]) {
        self.reply = Reply::of(&[&[0xFF, 0, 0xFF, 0xFE], &register, &crc16(&register)]);
    }

    /// SD 5.3.3, the CSD of a high capacity card.
    fn csd(&self) -> [u8; 16] {
        let size = (self.disk.blocks / CAPACITY_STEP - 1).to_be_bytes();
        let mut csd = [
            0x40, 0x0E, 0x00, 0x32, 0x5B, 0x59, 0x00, size[1], size[2], size[3], 0x7F, 0x80, 0x0A,
            0x40, 0x00, 0,
        ];
        csd[15] = crc7(&csd[..15]);
        csd
    }

    /// Takes the bytes of a transaction up to `upto`.
    fn take_to(&mut self, at: Time, phases: &[SpiPhase], data: &[u8], upto: usize) {
        while self.taken < upto {
            if self.out.take().is_none() {
                self.shift_out(at);
            }
            let byte = nth(phases, data, self.taken);
            self.taken += 1;
            self.shift_in(at, byte);
        }
    }
}

/// SD 5.2, the CID.
fn cid() -> [u8; 16] {
    let mut cid = *b"\x00ORORBE \x10\0\0\0\x01\x01\x9c\0";
    cid[15] = crc7(&cid[..15]);
    cid
}

fn phase_bytes(phases: &[SpiPhase]) -> usize {
    phases.iter().map(|phase| usize::from(phase.bits) / 8).sum()
}

/// Byte `index` of a transaction: its phases' bytes, then its data, then the level the host's
/// data line rests at while it only reads.
fn nth(phases: &[SpiPhase], data: &[u8], mut index: usize) -> u8 {
    for phase in phases {
        let len = usize::from(phase.bits) / 8;
        if index < len {
            return (phase.value >> (8 * (len - 1 - index))) as u8;
        }
        index -= len;
    }
    data.get(index).copied().unwrap_or(0xFF)
}

impl State for SdCard {}

impl Device for SdCard {
    const MIN_SUPPLY_V: Option<f64> = Some(VDD_MIN_V);
    const RELEASE_SUPPLY_V: Option<f64> = Some(VDD_RELEASE_V);

    fn new(_params: &Params<'_>) -> Result<SdCard, Error> {
        Ok(SdCard::with_disk(Disk::new(
            Arc::from([]),
            16 * CAPACITY_STEP,
        )))
    }

    /// It stops where a write ends, as its draw falls there.
    fn run_until(&mut self, _cx: &mut Cx, limit: Time) -> Option<Stop> {
        if let Some(until) = self.busy
            && until > self.now
            && until <= limit
        {
            self.now = until;
            self.busy = None;
            self.undo = None;
            return Some(Stop {
                at: until,
                sample: false,
                record: false,
            });
        }
        self.now = limit;
        None
    }

    fn drive(&self) -> Drives {
        Drives::OFF
    }

    fn draw(&self) -> Draw {
        Draw {
            amps: if self.busy.is_some() { WRITE_A } else { IDLE_A },
            holds_above_v: VDD_MIN_V,
        }
    }

    /// A card that loses its supply while it writes a block keeps what the block held before.
    fn supply_released(&mut self) {
        if let Some((block, before)) = self.undo.take() {
            self.disk.put(block, before);
        }
        let now = self.now;
        *self = SdCard::with_disk(self.disk.clone());
        self.now = now;
    }

    fn input(&mut self, _cx: &mut Cx, _at: Time, levels: Levels) {
        let selected = !levels.high(WATCH_CS);
        if self.selected && !selected {
            self.command_len = 0;
            self.reply = Reply::default();
            self.sending = None;
            self.taken = 0;
            self.out = None;
        }
        self.selected = selected;
    }
}

impl SpiTarget for SdCard {
    fn transaction(&mut self, _cx: &mut Cx, at: Time, spi: &Spi) {
        let read = match spi.miso {
            orbe_model::Miso::Read(n) => n as usize,
            _ => 0,
        };
        let all = phase_bytes(&spi.phases) + spi.data.len() + read;
        self.take_to(at, &spi.phases, &spi.data, all);
        self.taken = 0;
    }

    fn answer(
        &mut self,
        _cx: &mut Cx,
        at: Time,
        phases: &[SpiPhase],
        data: &[u8],
        index: usize,
    ) -> Option<u8> {
        self.take_to(at, phases, data, phase_bytes(phases) + index);
        let byte = match self.out {
            Some(byte) => byte,
            None => self.shift_out(at),
        };
        self.out = Some(byte);
        Some(byte)
    }
}
