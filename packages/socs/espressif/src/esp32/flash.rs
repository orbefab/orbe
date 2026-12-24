//! The flash: SPI1, through which code sends it commands, SPI0, whose settings the caches read
//! it by, and each CPU's map of it.
//!
//! The flash's bytes and the chip that answers commands are the S3's, `s3/flash.rs` and
//! `s3/spi1.rs`. This chip answers as the bench board's 4 MB GigaDevice GD25Q32, JEDEC ID
//! `c8 40 16`, whose ID's last byte follows the image's size. Its SFDP table holds the
//! manufacturer's ID at `0x10`, the one byte the bootloader reads there. Program and erase take
//! the typical times `s3/spi1.rs` gives.
//!
//! The flash has no reset line, so a program or an erase goes on through a reset of the chip, and
//! through `CHIP_PU` low while the supply holds. Losing its supply ends it.
//! Until it ends, the flash answers only a status read to the ROM and the bootloader that then
//! start, and ignores every other command. A read finds its data lines high, as their pull-ups
//! hold them. A command to a busy flash with no reset in between ends the run. The bytes change
//! at the command that starts a program or an erase, so [`Flash::image`] never holds a half
//! erased sector: a supply that fails in the middle of one is not modeled.
//!
//! Classic SPI1 differs from the S3's in where its registers lie and in the address phase: an
//! address of `n` bits sits in the top `n` bits of `SPI_ADDR_REG`, with any mode bits of a fast
//! read after the 24 address bits. The fixed commands take 24 bits in the low end, and the
//! length of a read or a page program above them. A command runs at the store that starts it.
//!
//! Each CPU has its own map of 64 KB pages, 64 for data at `0x3f40_0000` and the rest for code
//! from `0x4000_0000` on. Bit 8 of an entry marks it as invalid. An access through an invalid
//! entry, or while the CPU's cache is off, ends the run, where the chip panics.
//!
//! IDF v5.5.5, `components/soc/esp32/register/soc/spi_reg.h`,
//! `components/soc/esp32/include/soc/ext_mem_defs.h`,
//! `components/hal/esp32/include/hal/spi_flash_ll.h`, and ESP32 TRM v5.5, chapters 3 and 7.

use std::ops::Range;
use std::sync::Arc;

use super::blocks::Refused;
use crate::s3::flash::Flash as Bytes;
use crate::s3::spi1::Spi1 as Chip;
use crate::s3::{CoreId, FlashRefusal, Tick};

pub(crate) const SPI1: u32 = 0x3ff4_2000;
pub(crate) const SPI0: u32 = 0x3ff4_3000;

const CMD: u32 = 0x00;
const ADDR: u32 = 0x04;
const CTRL: u32 = 0x08;
/// `SPI_CTRL_REG`'s read modes: `SPI_FREAD_QIO` and `SPI_FREAD_QUAD`, which take the data on four
/// lines, and `SPI_FREAD_DIO` and `SPI_FREAD_DUAL`, which take it on two.
const FOUR_LINES: u32 = 1 << 24 | 1 << 20;
const TWO_LINES: u32 = 1 << 23 | 1 << 14;
const RD_STATUS: u32 = 0x10;
const CTRL2: u32 = 0x14;
const CLOCK: u32 = 0x18;
const USER: u32 = 0x1c;
const USER1: u32 = 0x20;
const USER2: u32 = 0x24;
const MOSI_DLEN: u32 = 0x28;
const MISO_DLEN: u32 = 0x2c;
const PIN: u32 = 0x34;
const CACHE_FCTRL: u32 = 0x50;
const W0: u32 = 0x80;
/// The controller's state machine, idle since every command is done at its store.
const EXT2: u32 = 0xf8;
pub(crate) const EXT3: u32 = 0xfc;

/// The registers the model keeps, with what they hold at reset. The rest of the block is the
/// SPI slave, PSRAM and DMA.
const KEPT: [(u32, u32); 12] = [
    (ADDR, 0),
    (CTRL, 0x0020_a400),
    (RD_STATUS, 0),
    (CTRL2, 0x11),
    (CLOCK, 0x8000_3043),
    (USER, 0x8000_0040),
    (USER1, 0x5c00_0007),
    (USER2, 0x7000_0000),
    (MOSI_DLEN, 0),
    (MISO_DLEN, 0),
    (PIN, 0x6),
    (EXT3, 0),
];

/// `SPI_CMD_REG`'s bits that start a command.
const STARTS: u32 = 0xffff_0000;
const READ: u32 = 1 << 31;
const WREN: u32 = 1 << 30;
const WRDI: u32 = 1 << 29;
const RDID: u32 = 1 << 28;
const RDSR: u32 = 1 << 27;
const WRSR: u32 = 1 << 26;
const PP: u32 = 1 << 25;
const SE: u32 = 1 << 24;
const BE: u32 = 1 << 23;
const CE: u32 = 1 << 22;
const DP: u32 = 1 << 21;
const RES: u32 = 1 << 20;
const HPM: u32 = 1 << 19;
const USR: u32 = 1 << 18;

const USR_COMMAND: u32 = 1 << 31;
const USR_ADDR: u32 = 1 << 30;
const USR_DUMMY: u32 = 1 << 29;
const USR_MISO: u32 = 1 << 28;
const USR_MOSI: u32 = 1 << 27;
const MOSI_HIGHPART: u32 = 1 << 25;
const MISO_HIGHPART: u32 = 1 << 24;
/// `SPI_WR_BYTE_ORDER` and `SPI_RD_BYTE_ORDER`.
const BYTE_ORDER: u32 = 0x3 << 10;
/// `SPI_WR_BIT_ORDER` and `SPI_RD_BIT_ORDER`.
const BIT_ORDER: u32 = 0x3 << 25;
const CS0_DIS: u32 = 1 << 0;

const BUFFER: usize = 64;

/// GigaDevice's JEDEC ID.
const JEDEC_MAKER: u8 = 0xc8;

/// The window each map's data pages show at.
pub(crate) const DATA: Range<u32> = 0x3f40_0000..0x3f80_0000;
/// The window its code pages show at, past the internal memories.
pub(crate) const CODE: Range<u32> = 0x400d_0000..0x4040_0000;
/// Where PSRAM would show.
pub(crate) const PSRAM: Range<u32> = 0x3f80_0000..0x3fc0_0000;
/// The two maps' tables, the PRO CPU's first.
pub(crate) const TABLES: Range<u32> = 0x3ff1_0000..0x3ff1_4000;
const TABLE_LEN: usize = 2048;
const INVALID: u32 = 1 << 8;

/// Which entry of a map `addr`, in either window, goes through.
fn entry(addr: u32) -> usize {
    (if addr < DATA.end {
        (addr - DATA.start) >> 16
    } else {
        64 + ((addr - 0x4000_0000) >> 16)
    }) as usize
}

#[derive(Clone, Debug)]
pub(crate) struct Flash {
    bytes: Bytes,
    len: usize,
    chip: Chip,
    /// SPI1's registers, then SPI0's, in [`KEPT`]'s order.
    regs: [[u32; KEPT.len()]; 2],
    /// SPI0's `SPI_CACHE_FCTRL_REG`.
    cache_fctrl: u32,
    buffer: [u8; BUFFER],
    maps: Vec<u32>,
    /// A reset came while the flash was busy, and it may still be.
    cut: bool,
}

impl Flash {
    /// `image` as the whole flash.
    pub(crate) fn new(image: Arc<[u8]>) -> Result<Flash, String> {
        let len = image.len();
        if !len.is_power_of_two() || !(1 << 20..=1 << 24).contains(&len) {
            return Err(format!(
                "the flash image is {len} bytes, not 1, 2, 4, 8 or 16 MB"
            ));
        }
        let mut bytes = Bytes::new(image);
        // The S3's map as an identity, so a word reads by its place in the flash.
        bytes.map(0, 0, len as u32);
        Ok(Flash {
            bytes,
            len,
            chip: Chip::default(),
            regs: [KEPT.map(|(_, reset)| reset); 2],
            cache_fctrl: 0,
            buffer: [0; BUFFER],
            maps: vec![0; 2 * TABLE_LEN],
            cut: false,
        })
    }

    /// Notes that the code that knew what the flash is doing at `now` starts over.
    pub(crate) fn restart(&mut self, now: Tick) {
        self.cut = self.is_busy(now);
    }

    /// Resets the controllers at `now`. The flash chip has no reset line, so it keeps its state,
    /// and the maps keep their entries, which the ROM writes at each start.
    pub(crate) fn reset(&mut self, now: Tick) {
        self.restart(now);
        self.regs = [KEPT.map(|(_, reset)| reset); 2];
        self.cache_fctrl = 0;
        self.buffer = [0; BUFFER];
    }

    /// The flash's bytes as they now are.
    pub(crate) fn image(&self) -> Vec<u8> {
        self.bytes.read(0, self.len).expect("the whole flash")
    }

    /// Whether a program or an erase is still under way at `now`.
    #[inline]
    pub(crate) fn is_busy(&self, now: Tick) -> bool {
        self.chip.is_busy(now)
    }

    /// When the program or erase under way at `now` ends.
    pub(crate) fn busy_until(&self, now: Tick) -> Option<Tick> {
        self.chip.busy_until(now)
    }

    /// Puts the flash in the middle of what it was asked before the chip started, through `until`.
    pub(crate) fn hold_busy(&mut self, until: Tick) {
        self.chip.hold_busy(until);
        self.cut = true;
    }

    /// Whether the flash is still busy with what it did when the chip reset, so it ignores all
    /// but a status read.
    pub(crate) fn is_deaf(&self, now: Tick) -> bool {
        self.cut && self.is_busy(now)
    }

    /// The word at `addr`, a multiple of 4 in either window, as `core` sees it, or `None`
    /// through an invalid entry or past the flash's end.
    #[inline]
    pub(crate) fn word(&self, core: CoreId, addr: u32) -> Option<u32> {
        let page = self.maps[core as usize * TABLE_LEN + entry(addr)];
        if page & INVALID != 0 {
            return None;
        }
        self.bytes.word((page & 0xff) << 16 | (addr & 0xffff))
    }

    pub(crate) fn read_map(&self, addr: u32) -> u32 {
        self.maps[((addr - TABLES.start) / 4) as usize]
    }

    pub(crate) fn write_map(&mut self, addr: u32, value: u32) {
        self.maps[((addr - TABLES.start) / 4) as usize] = value;
    }

    fn reg(&self, offset: u32) -> u32 {
        self.regs[0][slot(offset).expect("a kept register")]
    }

    pub(crate) fn read_spi1(&self, offset: u32) -> Option<u32> {
        match offset {
            CMD | EXT2 => Some(0),
            W0..0xc0 => {
                let at = (offset - W0) as usize;
                let word = self.buffer[at..at + 4].try_into().expect("four bytes");
                Some(u32::from_le_bytes(word))
            }
            _ => slot(offset).map(|slot| self.regs[0][slot]),
        }
    }

    pub(crate) fn read_spi0(&self, offset: u32) -> Option<u32> {
        match offset {
            CMD | EXT2 => Some(0),
            CACHE_FCTRL => Some(self.cache_fctrl),
            _ => slot(offset).map(|slot| self.regs[1][slot]),
        }
    }

    /// How many data lines SPI0 reads the flash on.
    pub(crate) fn lines(&self) -> u8 {
        match self.regs[1][slot(CTRL).expect("a kept register")] {
            ctrl if ctrl & FOUR_LINES != 0 => 4,
            ctrl if ctrl & TWO_LINES != 0 => 2,
            _ => 1,
        }
    }

    pub(crate) fn write_spi0(
        &mut self,
        offset: u32,
        value: u32,
    ) -> Option<Result<(), FlashRefusal>> {
        match offset {
            CMD if value & STARTS != 0 => return Some(Err(FlashRefusal::Spi0)),
            CMD | EXT2 => {}
            CACHE_FCTRL => self.cache_fctrl = value,
            _ => self.regs[1][slot(offset)?] = value,
        }
        Some(Ok(()))
    }

    /// Writes an SPI1 register, and runs the command a store to `SPI_CMD_REG` starts. Returns
    /// whether the flash's bytes changed.
    pub(crate) fn write_spi1(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
    ) -> Option<Result<bool, FlashRefusal>> {
        match offset {
            CMD if value & STARTS != 0 => return Some(self.run(now, value & STARTS)),
            CMD | EXT2 => {}
            W0..0xc0 => {
                let at = (offset - W0) as usize;
                self.buffer[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            _ => self.regs[0][slot(offset)?] = value,
        }
        Some(Ok(false))
    }

    fn run(&mut self, now: Tick, start: u32) -> Result<bool, FlashRefusal> {
        let register = self.reg(ADDR);
        let (at, len) = (register & 0xff_ffff, (register >> 24) as usize);
        let addr = Some((24, at));
        match start {
            USR => self.user(now),
            READ => self.send(now, 0x03, 0, addr, 0, 0..0, 0..len),
            WREN => self.send(now, 0x06, 0, None, 0, 0..0, 0..0),
            WRDI => self.send(now, 0x04, 0, None, 0, 0..0, 0..0),
            RDID => self.send(now, 0x9f, 0, None, 0, 0..0, 0..3),
            RDSR => {
                let (status, _) = self.ask(now, 0x05, 0, None, 0, &[], 1)?;
                self.regs[0][slot(RD_STATUS).expect("kept")] = status[0].into();
                Ok(false)
            }
            WRSR | DP | RES | HPM if self.is_deaf(now) => Ok(false),
            WRSR => Err(FlashRefusal::StatusWrite(0x01)),
            PP => self.send(now, 0x02, 0, addr, 0, 0..len, 0..0),
            SE => self.send(now, 0x20, 0, addr, 0, 0..0, 0..0),
            BE => self.send(now, 0xd8, 0, addr, 0, 0..0, 0..0),
            CE => self.send(now, 0xc7, 0, None, 0, 0..0, 0..0),
            DP => Err(FlashRefusal::Command(0xb9)),
            // The ROM wakes a flash that may sleep since before a reset. The model never puts it
            // to sleep, and `SPI_RD_STATUS_REG` does not show the ID the command also reads.
            RES if self.is_busy(now) => Err(FlashRefusal::Busy(Some(0xab))),
            RES => Ok(false),
            HPM => Err(FlashRefusal::Command(0xa3)),
            _ => Err(FlashRefusal::StartBits),
        }
    }

    /// Runs the user command the registers describe.
    fn user(&mut self, now: Tick) -> Result<bool, FlashRefusal> {
        let (user, user1, user2) = (self.reg(USER), self.reg(USER1), self.reg(USER2));
        if user & USR_COMMAND == 0 {
            return Err(FlashRefusal::NoCommandPhase);
        }
        let command = user2 as u8;
        if user2 >> 28 != 7 || user & BYTE_ORDER != 0 || self.reg(CTRL) & BIT_ORDER != 0 {
            return Err(FlashRefusal::Mode(command));
        }
        if self.reg(PIN) & CS0_DIS != 0 {
            return Err(FlashRefusal::Cs(command));
        }
        let addr = if user & USR_ADDR != 0 {
            let bits = (user1 >> 26) + 1;
            if !(24..=32).contains(&bits) {
                return Err(FlashRefusal::AddressBits(command));
            }
            Some((24, self.reg(ADDR) >> 8))
        } else {
            None
        };
        let dummy = if user & USR_DUMMY != 0 {
            (user1 & 0xff) + 1
        } else {
            0
        };
        let phase = |on: u32, length: u32, high: u32| {
            if user & on == 0 {
                return Ok(0..0);
            }
            let bits = (self.reg(length) & 0xff_ffff) as usize + 1;
            let start = if user & high != 0 { BUFFER / 2 } else { 0 };
            let end = start + bits.div_ceil(8);
            if end > BUFFER || !bits.is_multiple_of(8) {
                return Err(FlashRefusal::Length(command));
            }
            Ok(start..end)
        };
        let mosi = phase(USR_MOSI, MOSI_DLEN, MOSI_HIGHPART)?;
        let miso = phase(USR_MISO, MISO_DLEN, MISO_HIGHPART)?;
        self.send(now, command, user, addr, dummy, mosi, miso)
    }

    /// Sends one command with the buffer's `mosi` bytes, and puts its answer at `miso`.
    #[allow(clippy::too_many_arguments)]
    fn send(
        &mut self,
        now: Tick,
        command: u8,
        user: u32,
        addr: Option<(u32, u32)>,
        dummy: u32,
        mosi: Range<usize>,
        miso: Range<usize>,
    ) -> Result<bool, FlashRefusal> {
        let buffer = self.buffer;
        let (Some(sent), true) = (buffer.get(mosi), miso.end <= BUFFER) else {
            return Err(FlashRefusal::Length(command));
        };
        let (answer, changed) = self.ask(now, command, user, addr, dummy, sent, miso.len())?;
        self.buffer[miso.start..][..answer.len()].copy_from_slice(&answer);
        Ok(changed)
    }

    /// What the chip answers to one command, and whether its bytes changed.
    #[allow(clippy::too_many_arguments)]
    fn ask(
        &mut self,
        now: Tick,
        command: u8,
        user: u32,
        addr: Option<(u32, u32)>,
        dummy: u32,
        mosi: &[u8],
        miso: usize,
    ) -> Result<(Vec<u8>, bool), FlashRefusal> {
        self.chip.settle(now);
        self.cut &= self.is_busy(now);
        match command {
            0x05 | 0x35 | 0x15 => {}
            _ if self.is_deaf(now) => return Ok((vec![0xff; miso], false)),
            _ => {}
        }
        match command {
            0x9f | 0x5a if self.chip.is_busy(now) => Err(FlashRefusal::Busy(Some(command))),
            0x9f => {
                let id = [JEDEC_MAKER, 0x40, self.len.trailing_zeros() as u8];
                Ok((id.into_iter().cycle().take(miso).collect(), false))
            }
            0x5a if addr == Some((24, 0x10)) && miso == 1 => Ok((vec![JEDEC_MAKER], false)),
            // Status register 1 holds no protection bit here, so a write of zero only ends the
            // write enable. IDF's bootloader sends one when a reset came between `WREN` and the
            // write: `bootloader_flash_unlock_default`, `bootloader_flash.c`.
            0x01 if mosi == [0] && !self.chip.is_busy(now) => {
                self.chip
                    .transact(now, 0x04, user, None, 0, &[], 0, Some(&mut self.bytes))
            }
            _ => {
                let flash = Some(&mut self.bytes);
                self.chip
                    .transact(now, command, user, addr, dummy, mosi, miso, flash)
            }
        }
    }
}

fn slot(offset: u32) -> Option<usize> {
    KEPT.iter().position(|&(at, _)| at == offset)
}

/// The refusal of an access to where PSRAM would be.
pub(crate) const NO_PSRAM: Refused =
    Refused::Setting("the external RAM (PSRAM)", "an access to it");

/// What IDF first stores to SPI0's `SPI_EXT3_REG` as it sets the PSRAM up, where the ROM stores 3.
/// `esp_psram_impl_enable`, `components/esp_psram/esp32/esp_psram_impl_quad.c`.
pub(crate) const PSRAM_EXT3: u32 = 1;
pub(crate) const PSRAM_START: Refused = Refused::Setting("the external RAM (PSRAM)", "its setup");

#[cfg(test)]
mod tests {
    use super::*;
    use crate::s3::spi1::T_SE;

    fn flash() -> Flash {
        let image: Vec<u8> = (0..1 << 22).map(|at: u32| (at >> 8) as u8).collect();
        Flash::new(image.into()).unwrap()
    }

    /// Sends a user command with a 24-bit address and reads `len` bytes.
    fn user(flash: &mut Flash, command: u8, addr: Option<u32>, bits: u32, len: u32) -> Vec<u8> {
        let mut user = USR_COMMAND;
        if let Some(addr) = addr {
            user |= USR_ADDR;
            flash.write_spi1(Tick(0), ADDR, addr << 8);
            flash.write_spi1(Tick(0), USER1, (bits - 1) << 26);
        }
        if len > 0 {
            user |= USR_MISO;
            flash.write_spi1(Tick(0), MISO_DLEN, 8 * len - 1);
        }
        flash.write_spi1(Tick(0), USER, user);
        flash.write_spi1(Tick(0), USER2, 7 << 28 | u32::from(command));
        let ran = flash.write_spi1(Tick(0), CMD, USR);
        assert_eq!(ran, Some(Ok(false)));
        flash.buffer[..len as usize].to_vec()
    }

    #[test]
    fn a_read_takes_its_address_from_the_top_of_the_register() {
        let mut flash = flash();
        assert_eq!(user(&mut flash, 0x03, Some(0x1234), 24, 2), [0x12, 0x12]);
        assert_eq!(
            user(&mut flash, 0xbb, Some(0x12ff), 28, 2),
            [0x12, 0x13],
            "mode bits after the address"
        );
        assert_eq!(user(&mut flash, 0x9f, None, 24, 3), [0xc8, 0x40, 0x16]);
        assert_eq!(user(&mut flash, 0x5a, Some(0x10), 24, 1), [0xc8]);
    }

    #[test]
    fn the_fixed_commands_erase_then_program_once_write_is_enabled() {
        let mut flash = flash();
        let mut at = Tick(0);
        let mut run = |flash: &mut Flash, wait: u64, addr: u32, command: u32| {
            at.0 += wait;
            flash.write_spi1(at, ADDR, addr);
            flash.write_spi1(at, CMD, command).unwrap()
        };
        assert_eq!(run(&mut flash, 0, 0x1000, SE), Ok(false), "no WREN");
        assert_eq!(run(&mut flash, 0, 0, WREN), Ok(false));
        assert_eq!(run(&mut flash, 0, 0x1000, SE), Ok(true));
        assert_eq!(run(&mut flash, 0, 0, RDSR), Ok(false));
        assert_eq!(flash.read_spi1(RD_STATUS), Some(0x3), "WIP and WEL");
        assert_eq!(
            run(&mut flash, 0, 0, WREN),
            Err(FlashRefusal::Busy(Some(0x06)))
        );
        assert_eq!(run(&mut flash, T_SE, 0, WREN), Ok(false));
        flash.write_spi1(Tick(0), W0, 0x0403_0201);
        assert_eq!(run(&mut flash, 0, 4 << 24 | 0x1000, PP), Ok(true));
        assert_eq!(flash.image()[0x1000..0x1006], [1, 2, 3, 4, 0xff, 0xff]);
        assert_eq!(
            run(&mut flash, T_SE, 0, WRSR),
            Err(FlashRefusal::StatusWrite(0x01))
        );
    }

    #[test]
    fn a_flash_busy_since_before_a_reset_ignores_all_but_a_status_read() {
        let mut flash = flash();
        let at = |ms: u64| Tick(ms * T_SE / 40);
        flash.write_spi1(at(0), CMD, WREN);
        flash.write_spi1(at(0), ADDR, 0x1000);
        assert_eq!(flash.write_spi1(at(0), CMD, SE), Some(Ok(true)));
        let mut busy = flash.clone();
        let refused = Some(Err(FlashRefusal::Busy(Some(0xab))));
        assert_eq!(busy.write_spi1(at(5), CMD, RES), refused);

        flash.reset(at(5));
        for command in [RES, WREN, WRSR, SE, CE, RDID] {
            assert_eq!(flash.write_spi1(at(6), CMD, command), Some(Ok(false)));
        }
        assert_eq!(flash.buffer[..3], [0xff; 3], "no ID");
        flash.write_spi1(at(6), ADDR, 4 << 24 | 0x2000);
        assert_eq!(flash.write_spi1(at(6), CMD, READ), Some(Ok(false)));
        assert_eq!(flash.buffer[..4], [0xff; 4], "no bytes");
        flash.write_spi1(at(39), CMD, RDSR);
        assert_eq!(flash.read_spi1(RD_STATUS), Some(0x3), "still busy");

        flash.write_spi1(at(40), CMD, READ);
        assert_eq!(flash.buffer[..4], [0x20; 4], "it reads again");
        assert_eq!(flash.image()[0x1000..0x2000], [0xff; 0x1000]);
        // The next erase has seen no reset, so a command to it ends the run again.
        flash.write_spi1(at(40), CMD, WREN);
        assert_eq!(flash.write_spi1(at(40), CMD, SE), Some(Ok(true)));
        assert_eq!(flash.write_spi1(at(41), CMD, RES), refused);
    }

    #[test]
    fn a_status_write_of_zero_only_ends_the_write_enable() {
        let mut flash = flash();
        let status = |flash: &mut Flash| user(flash, 0x05, None, 0, 1)[0];
        let mut write = |value: u32| {
            flash.write_spi1(Tick(0), CMD, WREN);
            assert_eq!(status(&mut flash), 0x2, "WEL");
            flash.write_spi1(Tick(0), W0, value);
            flash.write_spi1(Tick(0), MOSI_DLEN, 7);
            flash.write_spi1(Tick(0), USER, USR_COMMAND | USR_MOSI);
            flash.write_spi1(Tick(0), USER2, 7 << 28 | 0x01);
            let ran = flash.write_spi1(Tick(0), CMD, USR);
            (ran, status(&mut flash))
        };
        assert_eq!(write(0), (Some(Ok(false)), 0));
        let locks = Some(Err(FlashRefusal::StatusWrite(0x01)));
        assert_eq!(write(0x1c), (locks, 0x2));
    }

    #[test]
    fn each_cpu_reads_through_its_own_map() {
        let mut flash = flash();
        flash.write_map(TABLES.start + 4 * (64 + 13), 0x02);
        flash.write_map(TABLES.start + 0x2000 + 4 * (64 + 13), INVALID);
        assert_eq!(flash.word(CoreId::Pro, 0x400d_0100), Some(0x0101_0101));
        assert_eq!(flash.word(CoreId::App, 0x400d_0100), None);
        flash.write_map(TABLES.start + 0x2000, 0x3f);
        assert_eq!(flash.word(CoreId::App, 0x3f40_0200), Some(0x0202_0202));
        flash.write_map(TABLES.start + 0x2000, 0x40);
        assert_eq!(flash.word(CoreId::App, 0x3f40_0200), None, "past its end");
        assert!(Flash::new(vec![0; 100].into()).is_err());
    }
}
