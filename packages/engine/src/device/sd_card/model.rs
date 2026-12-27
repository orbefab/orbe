//! An SD memory card in SPI mode, as a device. The bus gives it bytes and asks for the byte it
//! shifts out beside each one. It decodes the commands, keeps the blocks and is busy after a write
//! or an erase.
//!
//! "SD" is the SD Physical Layer Simplified Specification, version 3.01. It is a high capacity
//! card (SDHC), addressed in blocks of 512 bytes.
//!
//! - It starts in SD mode, where it answers nothing on SPI, until a `CMD0` with `CS` low (SD 7.2.1).
//! - A block counts as written once the card is no longer busy with it. A card that loses its
//!   supply or is pulled before that keeps what the block held.
//! - The specification has no way for a card to be full. The file system on it is.

use std::collections::BTreeMap;
use std::sync::Arc;

use orbe_model::{
    Cx, Device, Draw, Drives, Error, Levels, Miso, Params, Spi, SpiPhase, SpiTarget, State, Stop,
    Time,
};

pub(crate) const WATCH_CS: usize = 0;
pub(crate) const WATCH_SCLK: usize = 1;
pub(crate) const WATCH_DI: usize = 2;

/// Index of the live input `inserted` in [`Device::INPUTS`].
const INSERTED: usize = 0;

/// The bytes of a block.
pub const BLOCK: usize = 512;
/// The blocks a step of the CSD's `C_SIZE` counts, 512 KB (SD 5.3.3).
pub const CAPACITY_STEP: u32 = 1024;
/// The blocks of 32 GB, the most a high capacity card holds (SD 3.3.2).
pub const CAPACITY_MAX: u32 = 1 << 26;

/// The operating supply of a high voltage card is 2.7 V to 3.6 V (SD 2).
pub const VDD_MIN_V: f64 = 2.7;
/// The card runs on down to here. The specification gives no such level, so the band is 10 % of
/// [`VDD_MIN_V`], as on other parts. A guess.
const VDD_RELEASE_V: f64 = 0.9 * VDD_MIN_V;

/// SD 5.3.3: a high capacity card's CSD gives `TAAC` as 1 ms.
const READ_PS: u64 = 1_000_000_000;
/// The default time to write a block. SD 4.6.2.2 and 5.3.3: the typical block program time is the
/// read access time times `R2W_FACTOR`, 4 on a high capacity card.
pub const WRITE_PS: u64 = 4 * READ_PS;
/// The longest a card may be busy after a write: 250 ms on a high capacity card, 500 ms on a
/// larger one (SD 4.6.2.2).
pub const WRITE_MAX_PS: u64 = 500 * READ_PS;
/// From the first `ACMD41` to the end of the start. SD 4.2.3 allows 1 s. This is a guess.
const START_PS: u64 = 20 * READ_PS;
/// When the start is over for a host that does not know a high capacity card. It stays idle until
/// the next `CMD0`.
const NEVER: Time = Time::from_ps(u64::MAX);

/// Ampere in standby, while it reads and while it writes, typical at 3.3 V: ADTEC industrial
/// microSD sheet V1.3, table 4. The most it allows for either is 200 mA.
const IDLE_A: f64 = 0.3e-3;
const READ_A: f64 = 65e-3;
const WRITE_A: f64 = 76e-3;

/// The bits of R1 (SD 7.3.2.1).
const IN_IDLE: u8 = 1 << 0;
const ERASE_RESET: u8 = 1 << 1;
const ILLEGAL: u8 = 1 << 2;
const BAD_CRC: u8 = 1 << 3;
const ERASE_SEQUENCE: u8 = 1 << 4;
const PARAMETER: u8 = 1 << 6;
/// The bit of R2's second byte for an address past the last block (SD 7.3.2.3).
const OUT_OF_RANGE: u8 = 1 << 7;

/// The start tokens of a block, and the one that ends a write of many (SD 7.3.3.2).
const START: u8 = 0xFE;
const START_OF_MANY: u8 = 0xFC;
const STOP_OF_MANY: u8 = 0xFD;
/// The data error token for an address past the last block (SD 7.3.3.3).
const READ_PAST_END: u8 = 0x08;
/// The data response tokens (SD 7.3.3.1), with the bits that are not theirs high.
const ACCEPTED: u8 = 0xE5;
const REJECTED_CRC: u8 = 0xEB;
const REJECTED_WRITE: u8 = 0xED;

type Block = Arc<[u8; BLOCK]>;

/// The blocks a card holds: the bytes it came with, and the blocks written since. A copy shares
/// both.
#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    /// The card's first bytes. Every block past them reads 0.
    image: Arc<[u8]>,
    blocks: u32,
    written: Arc<BTreeMap<u32, Block>>,
}

impl Disk {
    pub fn new(image: Arc<[u8]>, blocks: u32) -> Disk {
        Disk {
            image,
            blocks,
            written: Arc::default(),
        }
    }

    pub fn blocks(&self) -> u32 {
        self.blocks
    }

    pub fn is_written(&self) -> bool {
        !self.written.is_empty()
    }

    pub fn read(&self, block: u32) -> Block {
        if let Some(bytes) = self.written.get(&block) {
            return Arc::clone(bytes);
        }
        let mut out = [0; BLOCK];
        let rest = self.image.get(block as usize * BLOCK..).unwrap_or(&[]);
        let held = rest.len().min(BLOCK);
        out[..held].copy_from_slice(&rest[..held]);
        Arc::new(out)
    }

    fn apply(&mut self, change: Change) {
        match change {
            Change::None => {}
            Change::Write(block, bytes) => {
                Arc::make_mut(&mut self.written).insert(block, bytes);
            }
            // An erased block reads 0. SD 4.3.5 leaves it to the card whether it reads 0 or 1.
            Change::Erase(first, last) => {
                let written = Arc::make_mut(&mut self.written);
                written.retain(|block, _| !(first..=last).contains(block));
                let zero = Arc::new([0; BLOCK]);
                let held = self.image.len().div_ceil(BLOCK) as u32;
                written.extend((first..held.min(last + 1)).map(|block| (block, Arc::clone(&zero))));
            }
        }
    }

    /// Each block written since, in order: its number, 4 bytes little-endian, then its bytes.
    pub fn changes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.written.len() * (4 + BLOCK));
        for (block, bytes) in self.written.iter() {
            out.extend(block.to_le_bytes());
            out.extend(&bytes[..]);
        }
        out
    }
}

/// What the card holds once it is no longer busy.
#[derive(Clone, Debug)]
enum Change {
    /// The same. It ends a write of many.
    None,
    Write(u32, Block),
    /// The first and the last block.
    Erase(u32, u32),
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

/// The bytes of an answer that are not a block's. The longest is a register: a gap, R1, a gap, the
/// token, 16 bytes and their CRC.
#[derive(Clone, Copy, Debug, Default)]
struct Reply {
    bytes: [u8; 22],
    len: usize,
    at: usize,
}

impl Reply {
    fn of(parts: &[&[u8]]) -> Reply {
        let mut reply = Reply::default();
        for &byte in parts.iter().copied().flatten() {
            reply.bytes[reply.len] = byte;
            reply.len += 1;
        }
        reply
    }

    fn next(&mut self) -> Option<u8> {
        (self.at < self.len).then(|| {
            self.at += 1;
            self.bytes[self.at - 1]
        })
    }
}

/// A block on its way out from `ready`: its token, its bytes, then its CRC.
#[derive(Clone, Debug)]
struct Sending {
    block: u32,
    bytes: Block,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// In SD mode, as it powers up.
    Sd,
    /// In the idle state. The first `ACMD41` gives the time its start is over, or [`NEVER`].
    Idle(Option<Time>),
    Ready,
}

#[derive(Clone, Debug)]
pub struct SdCard {
    disk: Disk,
    /// How long it is busy with a block.
    write_ps: u64,
    /// The part drives `DO` low where the card itself drives nothing.
    held_low: bool,
    /// The time it reached.
    now: Time,
    inserted: bool,
    phase: Phase,
    /// A `CMD8` came since the last `CMD0`.
    checked: bool,
    /// The bytes of the transaction under way it has taken, and the byte it shifts out beside
    /// the next one, once the host asked for it.
    taken: usize,
    out: Option<u8>,
    command: [u8; 6],
    command_len: usize,
    /// The last command was `CMD55`.
    app: bool,
    checks_crc: bool,
    /// The first and last block `CMD32` and `CMD33` gave.
    erase: [Option<u32>; 2],
    /// R2's second byte, which `CMD13` reads and clears.
    status: u8,
    reply: Reply,
    sending: Option<Sending>,
    writing: Option<Writing>,
    /// The block coming in with its CRC, and how much of it came once its token did.
    block: [u8; BLOCK + 2],
    block_len: Option<usize>,
    /// The time a write or an erase ends, and what it changes there.
    busy: Option<(Time, Change)>,
}

impl SdCard {
    /// A card in its socket at power-on.
    pub fn holding(disk: Disk, write_ps: u64) -> SdCard {
        SdCard {
            disk,
            write_ps,
            held_low: false,
            now: Time::ZERO,
            inserted: true,
            phase: Phase::Sd,
            checked: false,
            taken: 0,
            out: None,
            command: [0; 6],
            command_len: 0,
            app: false,
            checks_crc: false,
            erase: [None; 2],
            status: 0,
            reply: Reply::default(),
            sending: None,
            writing: None,
            block: [0; BLOCK + 2],
            block_len: None,
            busy: None,
        }
    }

    /// The same, whose part drives `DO` low where the card drives nothing, with `held_low`.
    pub fn held_low(self, held_low: bool) -> SdCard {
        SdCard { held_low, ..self }
    }

    pub fn disk(&self) -> &Disk {
        &self.disk
    }

    /// It lost its supply. It keeps its blocks, and drops a write or an erase under way.
    fn power_off(&mut self) {
        *self = SdCard {
            now: self.now,
            held_low: self.held_low,
            inserted: self.inserted,
            ..SdCard::holding(self.disk.clone(), self.write_ps)
        };
    }

    fn after(at: Time, ps: u64) -> Time {
        Time::from_ps(at.as_ps() + ps)
    }

    /// The byte it shifts out from `at`.
    fn shift_out(&mut self, at: Time) -> u8 {
        if let Some(byte) = self.reply.next() {
            return byte;
        }
        if self.busy.is_some() {
            return 0;
        }
        let Some(sending) = self.sending.as_mut().filter(|sending| at >= sending.ready) else {
            return 0xFF;
        };
        let byte = match sending.at {
            0 => START,
            k if k <= BLOCK => sending.bytes[k - 1],
            k => crc16(&sending.bytes[..])[k - 1 - BLOCK],
        };
        sending.at += 1;
        if sending.at == 1 + BLOCK + 2 {
            let (next, many) = (sending.block + 1, sending.many);
            self.sending = None;
            if many && next < self.disk.blocks {
                self.send(next, Self::after(at, 1), many);
            } else if many {
                self.reply = Reply::of(&[&[0xFF, READ_PAST_END]]);
            }
        }
        byte
    }

    fn send(&mut self, block: u32, ready: Time, many: bool) {
        self.sending = Some(Sending {
            block,
            bytes: self.disk.read(block),
            ready,
            at: 0,
            many,
        });
    }

    /// Takes the byte that came in by `at`.
    fn shift_in(&mut self, cx: &mut Cx, at: Time, byte: u8) {
        if let Some(len) = self.block_len {
            self.block[len] = byte;
            self.block_len = Some(len + 1).filter(|&len| len < self.block.len());
            if self.block_len.is_none() {
                self.store(at);
            }
            return;
        }
        if self.command_len == 0 {
            // A busy card rejects every command (SD 7.2.4).
            if self.busy.is_some() {
                return;
            }
            match (byte, self.writing.map(|writing| writing.many)) {
                (START, Some(false)) | (START_OF_MANY, Some(true)) => self.block_len = Some(0),
                (STOP_OF_MANY, Some(true)) => {
                    self.writing = None;
                    self.reply = Reply::of(&[&[0xFF]]);
                    self.program(at, Change::None);
                }
                _ => {}
            }
            if byte & 0xC0 != 0x40 {
                return;
            }
        }
        self.command[self.command_len] = byte;
        self.command_len += 1;
        if self.command_len == self.command.len() {
            self.command_len = 0;
            self.run(cx, at, self.command);
        }
    }

    /// Is busy from `at`, and then makes `change`.
    fn program(&mut self, at: Time, change: Change) {
        self.busy = Some((Self::after(at, self.write_ps), change));
    }

    /// Answers the block that came in with its data response, and writes it when it is good.
    fn store(&mut self, at: Time) {
        let Some(writing) = self.writing.take() else {
            return;
        };
        let (data, crc) = self.block.split_at(BLOCK);
        let data: [u8; BLOCK] = data.try_into().expect("a block");
        let answer = if self.checks_crc && crc16(&data)[..] != *crc {
            REJECTED_CRC
        } else if writing.block >= self.disk.blocks {
            self.status |= OUT_OF_RANGE;
            REJECTED_WRITE
        } else {
            self.program(at, Change::Write(writing.block, Arc::new(data)));
            ACCEPTED
        };
        self.reply = Reply::of(&[&[answer]]);
        self.writing = writing.many.then_some(Writing {
            block: writing.block + u32::from(answer == ACCEPTED),
            many: true,
        });
    }

    fn run(&mut self, cx: &mut Cx, at: Time, command: [u8; 6]) {
        let index = command[0] & 0x3F;
        let argument = u32::from_be_bytes(command[1..5].try_into().expect("four bytes"));
        // SD 7.2.2: it checks CMD0 and CMD8 always, and every command once CMD59 asks.
        let bad_crc =
            (self.checks_crc || matches!(index, 0 | 8)) && crc7(&command[..5]) != command[5];
        if self.phase == Phase::Sd && (index != 0 || bad_crc) {
            return;
        }
        if bad_crc {
            return self.answer(BAD_CRC, &[]);
        }
        if matches!(self.phase, Phase::Idle(Some(ready)) if at >= ready) {
            self.phase = Phase::Ready;
        }
        let app = std::mem::take(&mut self.app);
        let blocks = self.disk.blocks;
        // SD 4.3.5: any command but CMD13 out of the sequence CMD32, CMD33, CMD38 resets it.
        let mut dropped = false;
        if index != 13 {
            self.sending = None;
            self.writing = None;
        }
        if !matches!(index, 13 | 32 | 33 | 38) {
            dropped = std::mem::take(&mut self.erase) != [None; 2];
        }
        match (index, app) {
            (0, _) => {
                self.phase = Phase::Idle(None);
                self.checked = false;
                self.checks_crc = false;
                self.answer(0, &[]);
            }
            (8, _) => {
                self.checked = true;
                self.answer(0, &[0, 0, command[3] & 0x0F, command[4]]);
            }
            (55, _) => {
                self.app = true;
                self.answer(0, &[]);
            }
            (41, true) => {
                // SD 4.2.3 and 7.2.1: a high capacity card starts only for a host that knows them,
                // one that sent CMD8 and sets HCS in its first ACMD41.
                if self.phase == Phase::Idle(None) {
                    let known = self.checked && argument & 1 << 30 != 0;
                    let ready = if known {
                        Self::after(at, START_PS)
                    } else {
                        NEVER
                    };
                    self.phase = Phase::Idle(Some(ready));
                }
                self.answer(0, &[]);
            }
            // The voltage window, and once started that it has, with block addresses (SD 5.1).
            (58, _) => {
                let started = if self.phase == Phase::Ready { 0xC0 } else { 0 };
                self.answer(0, &[started, 0xFF, 0x80, 0]);
            }
            (59, _) => {
                self.checks_crc = argument & 1 != 0;
                self.answer(0, &[]);
            }
            _ if self.phase != Phase::Ready => self.answer(ILLEGAL, &[]),
            (9, _) => self.answer_register(self.csd()),
            (10, _) => self.answer_register(cid()),
            (13, false) => {
                let status = std::mem::take(&mut self.status);
                self.answer(0, &[status]);
            }
            // The block length is fixed. ACMD23 erases ahead, which changes nothing a host sees,
            // and ACMD42 is about a pull-up on CS.
            (12 | 16, _) | (23 | 42, true) => self.answer(0, &[]),
            // SD 4.3.5: such an address resets the erase sequence too.
            (17 | 18 | 24 | 25 | 32 | 33, _) if argument >= blocks => {
                self.erase = [None; 2];
                self.answer(PARAMETER, &[]);
            }
            (17 | 18, _) => {
                self.answer(0, &[]);
                self.send(argument, Self::after(at, READ_PS), index == 18);
            }
            (24 | 25, _) => {
                self.answer(0, &[]);
                self.writing = Some(Writing {
                    block: argument,
                    many: index == 25,
                });
            }
            (32, _) => {
                self.erase = [Some(argument), None];
                self.answer(0, &[]);
            }
            (33 | 38, _) => match (index, std::mem::take(&mut self.erase)) {
                (33, [Some(first), _]) if first > argument => self.answer(PARAMETER, &[]),
                (33, [Some(first), _]) => {
                    self.erase = [Some(first), Some(argument)];
                    self.answer(0, &[]);
                }
                (38, [Some(first), Some(last)]) => {
                    self.answer(0, &[]);
                    // The specification gives only the longest an erase takes, 250 ms a block (SD
                    // 4.6.2.3), so it takes as long as one block's write. A guess.
                    self.program(at, Change::Erase(first, last));
                }
                _ => self.answer(ERASE_SEQUENCE, &[]),
            },
            _ => {
                // SD 7.3.1.3 lists these for SPI mode too.
                if matches!(
                    (index, app),
                    (1 | 6 | 27 | 42 | 56, false) | (13 | 22 | 51, true)
                ) {
                    cx.unmodeled("sd_command", at);
                }
                self.answer(ILLEGAL, &[]);
            }
        }
        if dropped {
            self.reply.bytes[1] |= ERASE_RESET;
        }
    }

    /// Answers R1 and `rest`. A byte goes by first, a guess: this edition gives no time.
    fn answer(&mut self, flags: u8, rest: &[u8]) {
        let idle = if self.phase == Phase::Ready {
            0
        } else {
            IN_IDLE
        };
        self.reply = Reply::of(&[&[0xFF, flags | idle], rest]);
    }

    fn answer_register(&mut self, register: [u8; 16]) {
        self.reply = Reply::of(&[&[0xFF, 0, 0xFF, START], &register, &crc16(&register)]);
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
    fn take_to(&mut self, cx: &mut Cx, at: Time, phases: &[SpiPhase], data: &[u8], upto: usize) {
        while self.taken < upto {
            // The host did not read the byte beside this one. It shifted out all the same.
            if self.out.take().is_none() {
                self.shift_out(at);
            }
            let byte = nth(phases, data, self.taken);
            self.taken += 1;
            self.shift_in(cx, at, byte);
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
    const INPUTS: &'static [&'static str] = &["inserted"];
    const MIN_SUPPLY_V: Option<f64> = Some(VDD_MIN_V);
    const RELEASE_SUPPLY_V: Option<f64> = Some(VDD_RELEASE_V);

    /// The smallest card, empty.
    fn new(_params: &Params<'_>) -> Result<SdCard, Error> {
        let disk = Disk::new(Arc::from([]), CAPACITY_STEP);
        Ok(SdCard::holding(disk, WRITE_PS))
    }

    /// It stops where a write ends and 1 ps after it is pulled or put in, as its draw changes.
    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        let inserted = cx.input(INSERTED) != 0.0;
        let next = Self::after(self.now, 1);
        let at = if inserted != self.inserted && next <= limit {
            self.power_off();
            self.inserted = inserted;
            next
        } else if let Some((until, change)) = self.busy.take_if(|(until, _)| *until <= limit) {
            self.disk.apply(change);
            until
        } else {
            self.now = limit;
            return None;
        };
        self.now = at;
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        Drives::OFF
    }

    fn draw(&self) -> Draw {
        if !self.inserted {
            return Draw::NONE;
        }
        let amps = if self.busy.is_some() {
            WRITE_A
        } else if self.sending.is_some() {
            READ_A
        } else {
            IDLE_A
        };
        Draw {
            amps,
            holds_above_v: VDD_MIN_V,
        }
    }

    fn supply_released(&mut self) {
        self.power_off();
    }

    /// `CS` rising ends the command, the answer or the block under way (SD 7.1). A write or an
    /// erase the card is busy with goes on (SD 7.2.4).
    fn input(&mut self, _cx: &mut Cx, _at: Time, levels: Levels) {
        if levels.high(WATCH_CS) {
            self.command_len = 0;
            self.reply = Reply::default();
            self.sending = None;
            self.block_len = None;
            self.taken = 0;
            self.out = None;
        }
    }
}

impl SpiTarget for SdCard {
    fn transaction(&mut self, cx: &mut Cx, at: Time, spi: &Spi) {
        if !self.inserted {
            return;
        }
        let read = match spi.miso {
            Miso::Read(n) => n as usize,
            _ => 0,
        };
        let all = phase_bytes(&spi.phases) + spi.data.len() + read;
        self.take_to(cx, at, &spi.phases, &spi.data, all);
        self.taken = 0;
    }

    fn answer(
        &mut self,
        cx: &mut Cx,
        at: Time,
        phases: &[SpiPhase],
        data: &[u8],
        index: usize,
    ) -> Option<u8> {
        if !self.inserted {
            return self.held_low.then_some(0);
        }
        self.take_to(cx, at, phases, data, phase_bytes(phases) + index);
        let byte = match self.out {
            Some(byte) => byte,
            None => self.shift_out(at),
        };
        self.out = Some(byte);
        Some(byte)
    }
}
