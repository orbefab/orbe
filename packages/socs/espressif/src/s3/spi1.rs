//! SPI1, the controller through which the firmware sends commands to the flash, and the flash
//! chip behind it.
//!
//! A write of `SPI_MEM_CMD_REG` runs its one command at once and clears its bits, and a write
//! that starts more than one is refused. A user command sends the command byte, the address when
//! `SPI_MEM_USR_ADDR` is set, and MOSI bytes from `SPI_MEM_W0_REG` (or `SPI_MEM_W8_REG` when
//! `SPI_MEM_USR_MOSI_HIGHPART` is set) when `SPI_MEM_USR_MOSI` is set, and leaves MISO bytes from
//! `SPI_MEM_W0_REG` (or `SPI_MEM_W8_REG` when `SPI_MEM_USR_MISO_HIGHPART` is set) on. A user
//! command while `SPI_MEM_MISC_REG` has `CS0_DIS` set or `CS1_DIS` clear is refused. That register
//! resets to `0x2`, CS0 on and CS1 off, and the fixed commands do not look at it. Dummy cycles
//! count toward `0xab`'s 3-byte dummy phase and have no effect on other commands.
//!
//! The chip is the board's 16 MB Boya BY25Q128ES, JEDEC ID `68 40 18`, Device ID `17`, its quad
//! enable bit set. It reads, reports its JEDEC ID (`0x9f`, fixed `FLASH_RDID`), Device ID /
//! release from power-down (`0xab`, fixed `FLASH_RES`, BY25Q128ES Rev. 2.8 §7.3.7 and Table 8)
//! and three status registers, and runs page program (`0x02`, `0x32`, fixed `FLASH_PP`), 4 KB
//! sector erase (`0x20`, fixed `FLASH_SE`), 32 KB block erase (`0x52`), 64 KB block erase
//! (`0xd8`, fixed `FLASH_BE`) and chip erase (`0x60`, `0xc7`, fixed `FLASH_CE`). Program and
//! erase require `WREN` (`WEL` set) first: without `WEL`, the command is ignored and `WIP` stays
//! clear; with `WEL`, the write or erase runs and `WIP` stays set for the BY25Q128ES Rev. 2.8
//! §8.7 (`T = -40 C to 85 C`, `VCC = 2.7 to 3.6 V`) typical time (0.55 ms page program, 40 ms
//! sector erase, 0.12 s 32 KB block erase, 0.25 s 64 KB block erase, 60 s chip erase), clearing
//! both `WIP` and `WEL` when done. Page program only clears bits (1 to 0) and wraps inside its
//! 256-byte page; erase sets bytes to `0xFF`. While `WIP` is set, only status reads (`0x05`,
//! `0x35`, `0x15`, fixed `FLASH_RDSR`) are allowed; every other flash command or cache access
//! ends the run.
//!
//! A status write can lock the flash for good, so it is refused before any status bit changes,
//! with or without `WREN`. Any read, program or erase past the flash's end, any unimplemented
//! command (including deep power-down `0xb9`, software reset `0x66`/`0x99`, and suspend/resume
//! `0x75`/`0x7a`), mode or phase length, and SPI1 auto-wait-idle, suspend or interrupt enables
//! end the run.
//!
//! A 32 MB flash is the Winbond W25Q256JV-IQ, JEDEC ID `EF 40 19`, Device ID `18`, with its own
//! times. It also takes the commands that carry a 32-bit address, which IDF sends past 16 MB: the
//! reads `0x13`, `0x0c`, `0x3c`, `0x6c`, `0xbc` and `0xec`, page program `0x12` and `0x34`, and the
//! erases `0x21` and `0xdc`. A 24-bit command reaches its first 16 MB. It stays in the 3-byte
//! address mode it powers up in, and `0xb7`, `0xe9`, `0xc5` and `0xc8` end the run as any
//! command the model does not know.
//!
//! IDF v5.5.5, `components/soc/esp32s3/register/soc/spi_mem_reg.h`,
//! `components/hal/esp32s3/include/hal/spimem_flash_ll.h`,
//! `components/hal/spi_flash_hal_common.inc`, `components/hal/spi_flash_hal_iram.c`,
//! `components/spi_flash`, the Boya BY25Q128ES datasheet and the Winbond W25Q256JV datasheet,
//! Revision I.

use super::clock::Tick;
use super::flash::{self, Flash};
use super::psram::{self, Psram, Spi0Regs};

const CMD: u32 = 0x0;
const ADDR: u32 = 0x4;
const CTRL: u32 = 0x8;
const USER: u32 = 0x18;
const USER1: u32 = 0x1c;
const USER2: u32 = 0x20;
const MOSI_DLEN: u32 = 0x24;
const MISO_DLEN: u32 = 0x28;
const RD_STATUS: u32 = 0x2c;
const MISC: u32 = 0x34;
const W0: u32 = 0x58;
pub(crate) const WAITI_CTRL: u32 = 0x98;
pub(crate) const SUS_CMD: u32 = 0x9c;
pub(crate) const SUS_CTRL: u32 = 0xa0;
const DDR: u32 = 0xe0;
pub(crate) const INT_ENA: u32 = 0xf0;
const BUFFER_WORDS: usize = 16;
const SIZE: u32 = 0x400;

/// `SPI_MEM_WAITI_EN` (bit 0 of `SPI_MEM_FLASH_WAITI_CTRL_REG`).
pub(crate) const WAITI_EN: u32 = 1 << 0;
/// `SPI_MEM_FLASH_PES | SPI_MEM_FLASH_PER | SPI_MEM_PES_PER_EN` in `SPI_MEM_FLASH_SUS_CMD_REG`.
pub(crate) const SUS_CMD_UNRUN: u32 = (1 << 0) | (1 << 1) | (1 << 4);
/// `SPI_MEM_FLASH_PES_EN` (bit 0 of `SPI_MEM_FLASH_SUS_CTRL_REG`).
pub(crate) const FLASH_PES_EN: u32 = 1 << 0;

const FLASH_READ: u32 = 1 << 31;
const FLASH_WREN: u32 = 1 << 30;
const FLASH_WRDI: u32 = 1 << 29;
const FLASH_RDID: u32 = 1 << 28;
const FLASH_RDSR: u32 = 1 << 27;
const FLASH_WRSR: u32 = 1 << 26;
const FLASH_PP: u32 = 1 << 25;
const FLASH_SE: u32 = 1 << 24;
const FLASH_BE: u32 = 1 << 23;
const FLASH_CE: u32 = 1 << 22;
const FLASH_DP: u32 = 1 << 21;
const FLASH_RES: u32 = 1 << 20;
const FLASH_HPM: u32 = 1 << 19;
/// The status write `FLASH_WRSR` sends.
const WRSR: u8 = 0x01;
const USR: u32 = 1 << 18;
/// The `SPI_MEM_CMD_REG` bits that start a command, which clear when it is done. `SPI_MEM_USR`
/// and the fixed commands each start one. `SPI_MEM_FLASH_PE` marks a user command as a program
/// or an erase.
pub(crate) const STARTS: u32 = 0xffff_0000 | USR | 1 << 17;
const COMMANDS: u32 = 0xfffc_0000;

const USR_COMMAND: u32 = 1 << 31;
const USR_ADDR: u32 = 1 << 30;
const USR_DUMMY: u32 = 1 << 29;
const USR_MISO: u32 = 1 << 28;
const USR_MOSI: u32 = 1 << 27;
const MOSI_HIGHPART: u32 = 1 << 25;
const MISO_HIGHPART: u32 = 1 << 24;
const FWRITE_QIO: u32 = 1 << 15;
const FWRITE_DIO: u32 = 1 << 14;
const FWRITE_QUAD: u32 = 1 << 13;
const FWRITE_DUAL: u32 = 1 << 12;
const FWRITE_UNSUPPORTED: u32 = FWRITE_QIO | FWRITE_DIO | FWRITE_DUAL;
/// `SPI_MEM_RESANDRES` (bit 15 of `SPI_MEM_CTRL_REG`, default 1): `FLASH_RES` reads Device ID
/// into `SPI_MEM_RD_STATUS_REG`.
const CTRL_RESANDRES: u32 = 1 << 15;
/// Octal phase bits in `SPI_MEM_CTRL_REG`: `FCMD_OCT`, `FADDR_OCT`, `FDIN_OCT`, `FDOUT_OCT`.
const CTRL_OCT: u32 = (1 << 9) | (1 << 6) | (1 << 5) | (1 << 4);
/// `SPI_MEM_FMEM_DDR_EN` (bit 0 of `SPI_MEM_DDR_REG`).
const FMEM_DDR_EN: u32 = 1 << 0;
/// `SPI_MEM_FMEM_DDR_RDAT_SWP` and `SPI_MEM_FMEM_DDR_WDAT_SWP` (bits 2 and 3 of `SPI_MEM_DDR_REG`).
const FMEM_DDR_SWP: u32 = (1 << 2) | (1 << 3);
/// `SPI_MEM_MISC_REG` bit 0. Set disables the flash's chip select.
const CS0_DIS: u32 = 1;
/// `SPI_MEM_MISC_REG` bit 1. Clear selects the second chip, which this flash is not.
const CS1_DIS: u32 = 1 << 1;

/// What `RDID` reads with no flash on the bus, whose MISO line idles high.
const NO_FLASH_ID: [u8; 3] = [0xff; 3];
/// What `ABH` / `FLASH_RES` reads with no flash on the bus, whose MISO line idles high.
const NO_FLASH_DEVICE_ID: u8 = 0xff;
/// Status Register 1 bit 0: Write In Progress (BUSY).
const WIP: u8 = 1 << 0;
/// Status Register 1 bit 1: Write Enable Latch.
const WEL: u8 = 1 << 1;
/// Status Register 2 bit 1: Quad Enable.
const QE: u8 = 1 << 1;

/// Ticks per microsecond on the chip's 480 MHz tick timeline.
const TICKS_PER_US: u64 = 480;
/// BY25Q128ES datasheet (`BYTe/QA-DT-007 Rev. 2.8`), Section 8.7 AC Electrical Characteristics
/// (`T = -40 C to 85 C`, `VCC = 2.7 to 3.6 V`, p. 72) typical program and erase times, in 480 MHz
/// ticks: `tPP` = 0.55 ms, `tSE` = 40 ms, `tBE` (32 KB / 64 KB) = 0.12 s / 0.25 s, `tCE` = 60 s.
pub(crate) const T_PP: u64 = 550 * TICKS_PER_US;
pub(crate) const T_SE: u64 = 40_000 * TICKS_PER_US;
pub(crate) const T_BE_32K: u64 = 120_000 * TICKS_PER_US;
pub(crate) const T_BE_64K: u64 = 250_000 * TICKS_PER_US;
pub(crate) const T_CE: u64 = 60_000_000 * TICKS_PER_US;

/// The flash chip behind SPI1's CS0, which the flash's size picks.
struct Chip {
    /// What `RDID` reads.
    jedec: [u8; 3],
    /// The Device ID `ABH` reads.
    device: u8,
    /// Whether it takes the commands that carry a 32-bit address.
    four_byte: bool,
    /// Typical times in 480 MHz ticks.
    program: u64,
    erase_4k: u64,
    erase_32k: u64,
    erase_64k: u64,
    erase_chip: u64,
}

/// The 16 MB Boya BY25Q128ES, its datasheet's (`BYTe/QA-DT-007 Rev. 2.8`) Table 8 (p. 20) and
/// Section 8.7.
const BY25Q128ES: Chip = Chip {
    jedec: [0x68, 0x40, 0x18],
    device: 0x17,
    four_byte: false,
    program: T_PP,
    erase_4k: T_SE,
    erase_32k: T_BE_32K,
    erase_64k: T_BE_64K,
    erase_chip: T_CE,
};

/// The 32 MB Winbond W25Q256JV-IQ, its datasheet's (Revision I) Section 8.1.1 and Section 9.7.
const W25Q256JV: Chip = Chip {
    jedec: [0xef, 0x40, 0x19],
    device: 0x18,
    four_byte: true,
    program: 400 * TICKS_PER_US,
    erase_4k: 50_000 * TICKS_PER_US,
    erase_32k: 120_000 * TICKS_PER_US,
    erase_64k: 150_000 * TICKS_PER_US,
    erase_chip: 80_000_000 * TICKS_PER_US,
};

impl Chip {
    fn of(flash: &Flash) -> &'static Chip {
        if flash.passes_24_bits() {
            &W25Q256JV
        } else {
            &BY25Q128ES
        }
    }
}

/// `RDID`'s three bytes as the ROM keeps them in `g_rom_flashchip.device_id`.
pub(crate) fn rom_device_id(flash: &Flash) -> u32 {
    let [maker, kind, size] = Chip::of(flash).jedec;
    u32::from_be_bytes([0, maker, kind, size])
}

/// Result of one SPI1 register write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// Whether the offset belonged to SPI1.
    pub(crate) handled: bool,
    /// Whether the write modified flash contents, so the cores' decode tables must invalidate.
    pub(crate) mutated: bool,
}

/// Error returned by [`Spi1::write`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Spi1Error {
    /// A refused flash command (`chip.flash_command`).
    Flash(FlashRefusal),
    /// An unsupported PSRAM command or SPI1 CS1 mode (`chip.unsupported_setting`, peripheral `SPI1`).
    Psram(&'static str),
}

impl From<FlashRefusal> for Spi1Error {
    fn from(refusal: FlashRefusal) -> Self {
        Spi1Error::Flash(refusal)
    }
}

/// Why the chip refused a flash command, which ends the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashRefusal {
    /// A command the model does not know.
    Command(u8),
    /// A status write: `SPI_MEM_FLASH_WRSR`, or a user `0x01`, `0x31` or `0x11`.
    StatusWrite(u8),
    /// A user command with no command phase, or a write that sets only `SPI_MEM_FLASH_PE`.
    NoCommandPhase,
    /// One write of `SPI_MEM_CMD_REG` that starts more than one command.
    StartBits,
    /// A read, program or erase whose bytes reach past the flash's end. A chip with no flash
    /// refuses every read, program or erase.
    PastEnd(u8),
    /// A command whose address phase has a bit length the flash or SPI1 does not take.
    AddressBits(u8),
    /// A write of SPI0's `SPI_MEM_CMD_REG` that starts a command.
    Spi0,
    /// A write that would take GPIO26, a PSRAM's CS, from SPI0 and SPI1, by another IO_MUX
    /// function.
    Pads,
    /// A user command while `CS0_DIS` is set or `CS1_DIS` is clear.
    Cs(u8),
    /// A command or cache access while a program or erase is in progress (`WIP` set).
    Busy(Option<u8>),
    /// A program or erase with a data or address phase length SPI1 or the flash does not take.
    Length(u8),
    /// A command started in an octal, DDR or unsupported write width mode.
    Mode(u8),
}

#[derive(Clone, Debug)]
pub(crate) struct Spi1 {
    /// The controller's registers, by word.
    regs: Vec<u32>,
    /// The chip's three status registers (`status[0]` holds `WEL`; `WIP` is live from `busy_until`).
    status: [u8; 3],
    /// Tick at which the current program or erase finishes (`WIP` and `WEL` clear). `None` when idle.
    busy_until: Option<Tick>,
    /// The most data lines a read has used, or 0 before the first.
    lines: u8,
}

impl Default for Spi1 {
    fn default() -> Spi1 {
        let mut regs = vec![0; (SIZE / 4) as usize];
        regs[(CTRL / 4) as usize] = CTRL_RESANDRES;
        regs[(MISC / 4) as usize] = CS1_DIS;
        Spi1 {
            regs,
            status: [0, QE, 0],
            busy_until: None,
            lines: 0,
        }
    }
}

impl Spi1 {
    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        self.regs.get((offset / 4) as usize).copied()
    }

    /// The most data lines a read of the flash has used, or 0 before the first.
    pub(crate) fn lines(&self) -> u8 {
        self.lines
    }

    /// Cheap check for whether a program or erase might still be in progress.
    #[inline]
    pub(crate) fn has_busy(&self) -> bool {
        self.busy_until.is_some()
    }

    /// Whether the flash chip's `WIP` bit is set at `now`.
    #[inline]
    pub(crate) fn is_busy(&self, now: Tick) -> bool {
        self.busy_until.is_some_and(|until| now < until)
    }

    /// When the program or erase under way at `now` ends.
    pub(crate) fn busy_until(&self, now: Tick) -> Option<Tick> {
        self.busy_until.filter(|&until| now < until)
    }

    /// Puts the flash chip in the middle of a program or an erase that ends at `until`.
    pub(crate) fn hold_busy(&mut self, until: Tick) {
        self.status[0] |= WEL;
        self.busy_until = Some(until);
    }

    pub(crate) fn settle(&mut self, now: Tick) {
        if let Some(until) = self.busy_until
            && now >= until
        {
            self.busy_until = None;
            self.status[0] &= !WEL;
        }
    }

    fn sr1(&self, now: Tick) -> u8 {
        if self.is_busy(now) {
            self.status[0] | WIP
        } else {
            self.status[0]
        }
    }

    fn reg(&self, offset: u32) -> u32 {
        self.regs[(offset / 4) as usize]
    }

    fn check_oct_ddr(&self, command: u8) -> Result<(), FlashRefusal> {
        if self.reg(CTRL) & CTRL_OCT != 0 || self.reg(DDR) & FMEM_DDR_EN != 0 {
            return Err(FlashRefusal::Mode(command));
        }
        Ok(())
    }

    fn buffer_bytes(&self) -> [u8; BUFFER_WORDS * 4] {
        let mut out = [0u8; BUFFER_WORDS * 4];
        for (k, &word) in self.regs[(W0 / 4) as usize..][..BUFFER_WORDS]
            .iter()
            .enumerate()
        {
            out[4 * k..4 * k + 4].copy_from_slice(&word.to_le_bytes());
        }
        out
    }

    /// Writes a register, and runs the command a write of `SPI_MEM_CMD_REG` starts.
    #[cfg(test)]
    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
        flash: Option<&mut Flash>,
    ) -> Result<Outcome, FlashRefusal> {
        self.write_with_psram(now, offset, value, flash, None, Spi0Regs::default())
            .map_err(|err| match err {
                Spi1Error::Flash(refusal) => refusal,
                Spi1Error::Psram(_) => unreachable!("no PSRAM attached"),
            })
    }

    /// Writes a register, and runs the command a write of `SPI_MEM_CMD_REG` starts on flash (CS0)
    /// or octal PSRAM (CS1, when `psram` is `Some`).
    pub(crate) fn write_with_psram(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
        flash: Option<&mut Flash>,
        psram: Option<&mut Psram>,
        spi0: Spi0Regs,
    ) -> Result<Outcome, Spi1Error> {
        let Some(word) = self.regs.get_mut((offset / 4) as usize) else {
            return Ok(Outcome {
                handled: false,
                mutated: false,
            });
        };
        *word = value;
        let mut mutated = false;
        if offset == CMD && value & STARTS != 0 {
            self.regs[0] = value & !STARTS;
            self.settle(now);
            mutated = self.run(now, value, flash, psram, spi0)?;
        }
        Ok(Outcome {
            handled: true,
            mutated,
        })
    }

    fn run(
        &mut self,
        now: Tick,
        cmd: u32,
        flash: Option<&mut Flash>,
        psram: Option<&mut Psram>,
        spi0: Spi0Regs,
    ) -> Result<bool, Spi1Error> {
        match cmd & COMMANDS {
            0 => Err(FlashRefusal::NoCommandPhase.into()),
            USR => self.user(now, flash, psram, spi0),
            FLASH_RDSR => {
                self.regs[(RD_STATUS / 4) as usize] = u32::from(self.sr1(now));
                Ok(false)
            }
            FLASH_WRSR => Err(FlashRefusal::StatusWrite(WRSR).into()),
            FLASH_WREN => {
                if self.is_busy(now) {
                    return Err(FlashRefusal::Busy(Some(0x06)).into());
                }
                self.status[0] |= WEL;
                Ok(false)
            }
            FLASH_WRDI => {
                if self.is_busy(now) {
                    return Err(FlashRefusal::Busy(Some(0x04)).into());
                }
                self.status[0] &= !WEL;
                Ok(false)
            }
            FLASH_RDID => {
                if self.is_busy(now) {
                    return Err(FlashRefusal::Busy(Some(0x9f)).into());
                }
                let [a, b, c] = jedec_id(flash.as_deref());
                self.regs[(W0 / 4) as usize] = u32::from_le_bytes([a, b, c, 0]);
                Ok(false)
            }
            FLASH_PP => {
                if self.is_busy(now) {
                    return Err(FlashRefusal::Busy(Some(0x02)).into());
                }
                self.check_oct_ddr(0x02)?;
                let addr_reg = self.reg(ADDR);
                let addr = addr_reg & 0x00ff_ffff;
                let len = (addr_reg >> 24) as usize;
                if len == 0 || len > BUFFER_WORDS * 4 {
                    return Err(FlashRefusal::Length(0x02).into());
                }
                let buffer = self.buffer_bytes();
                Ok(self.program(now, 0x02, addr, &buffer[..len], flash)?)
            }
            FLASH_SE => {
                if self.is_busy(now) {
                    return Err(FlashRefusal::Busy(Some(0x20)).into());
                }
                self.check_oct_ddr(0x20)?;
                let addr = self.reg(ADDR) & 0x00ff_ffff;
                Ok(self.erase(now, 0x20, addr, flash::SECTOR, flash)?)
            }
            FLASH_BE => {
                if self.is_busy(now) {
                    return Err(FlashRefusal::Busy(Some(0xd8)).into());
                }
                self.check_oct_ddr(0xd8)?;
                let addr = self.reg(ADDR) & 0x00ff_ffff;
                Ok(self.erase(now, 0xd8, addr, flash::BLOCK_64K, flash)?)
            }
            FLASH_CE => {
                if self.is_busy(now) {
                    return Err(FlashRefusal::Busy(Some(0xc7)).into());
                }
                self.check_oct_ddr(0xc7)?;
                Ok(self.erase_chip(now, 0xc7, flash)?)
            }
            FLASH_RES => {
                if self.is_busy(now) {
                    return Err(FlashRefusal::Busy(Some(0xab)).into());
                }
                self.check_oct_ddr(0xab)?;
                if self.reg(CTRL) & CTRL_RESANDRES != 0 {
                    self.regs[(RD_STATUS / 4) as usize] = u32::from(device_id(flash.as_deref()));
                }
                Ok(false)
            }
            FLASH_READ => Err(FlashRefusal::Command(0x03).into()),
            FLASH_DP => Err(FlashRefusal::Command(0xb9).into()),
            FLASH_HPM => Err(FlashRefusal::Command(0xa3).into()),
            _ => Err(FlashRefusal::StartBits.into()),
        }
    }

    /// Runs the user command the registers describe.
    fn user(
        &mut self,
        now: Tick,
        flash: Option<&mut Flash>,
        psram: Option<&mut Psram>,
        spi0: Spi0Regs,
    ) -> Result<bool, Spi1Error> {
        let user = self.reg(USER);
        if user & USR_COMMAND == 0 {
            return Err(FlashRefusal::NoCommandPhase.into());
        }
        let user2 = self.reg(USER2);
        let command = user2 as u8;
        let misc = self.reg(MISC);
        let cs0_on = misc & CS0_DIS == 0;
        let cs1_on = misc & CS1_DIS == 0;
        if !cs0_on && cs1_on {
            let Some(psram) = psram else {
                return Err(FlashRefusal::Cs(command).into());
            };
            if self.is_busy(now) {
                return Err(FlashRefusal::Busy(Some(command)).into());
            }
            return self.psram_user(user, user2, psram, spi0);
        }
        if !cs0_on || cs1_on {
            return Err(FlashRefusal::Cs(command).into());
        }
        self.check_oct_ddr(command)?;
        let addr = if user & USR_ADDR != 0 {
            let bits = (self.reg(USER1) >> 26) + 1;
            if bits > 32 {
                return Err(FlashRefusal::AddressBits(command).into());
            }
            Some((bits, self.reg(ADDR) & (u32::MAX >> (32 - bits))))
        } else {
            None
        };
        let mut buffer = self.buffer_bytes();
        let mosi = if user & USR_MOSI != 0 {
            let bitlen = (self.reg(MOSI_DLEN) & 0x3ff) as usize + 1;
            if !bitlen.is_multiple_of(8) {
                return Err(FlashRefusal::Length(command).into());
            }
            let len = bitlen / 8;
            let start = if user & MOSI_HIGHPART != 0 { 32 } else { 0 };
            if start + len > buffer.len() {
                return Err(FlashRefusal::Length(command).into());
            }
            &buffer[start..start + len]
        } else {
            &[]
        };
        let dummy_cycles = if user & USR_DUMMY != 0 {
            (self.reg(USER1) & 0x3f) + 1
        } else {
            0
        };
        let miso_len = if user & USR_MISO != 0 {
            ((self.reg(MISO_DLEN) & 0x3ff) as usize + 1).div_ceil(8)
        } else {
            0
        };
        let (miso, mutated) = self.transact(
            now,
            command,
            user,
            addr,
            dummy_cycles,
            mosi,
            miso_len,
            flash,
        )?;
        if !miso.is_empty() {
            let start = if user & MISO_HIGHPART != 0 { 32 } else { 0 };
            let end = (start + miso.len()).min(buffer.len());
            buffer[start..end].copy_from_slice(&miso[..end - start]);
            for (k, word) in buffer.chunks(4).enumerate() {
                self.regs[(W0 / 4) as usize + k] =
                    u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
            }
        }
        Ok(mutated)
    }

    /// Runs an octal DDR PSRAM user command on SPI1 CS1.
    fn psram_user(
        &mut self,
        user: u32,
        user2: u32,
        psram: &mut Psram,
        spi0: Spi0Regs,
    ) -> Result<bool, Spi1Error> {
        let ctrl = self.reg(CTRL);
        let ddr = self.reg(DDR);
        if ctrl & CTRL_OCT != CTRL_OCT || ddr & FMEM_DDR_EN == 0 {
            return Err(Spi1Error::Psram("psram_mode"));
        }
        if ddr & FMEM_DDR_SWP != 0 {
            return Err(Spi1Error::Psram("psram_dtr_swap"));
        }
        let cmd_bits = (user2 >> 28) + 1;
        if cmd_bits != 16 {
            return Err(Spi1Error::Psram("psram_cmd_bits"));
        }
        let command = (user2 & 0xffff) as u16;
        if user & USR_ADDR == 0 {
            return Err(Spi1Error::Psram("psram_addr_bits"));
        }
        let addr_bits = (self.reg(USER1) >> 26) + 1;
        if addr_bits != 32 {
            return Err(Spi1Error::Psram("psram_addr_bits"));
        }
        let addr = self.reg(ADDR);
        let mut buffer = self.buffer_bytes();
        let mosi = if user & USR_MOSI != 0 {
            let bitlen = (self.reg(MOSI_DLEN) & 0x3ff) as usize + 1;
            if !bitlen.is_multiple_of(8) {
                return Err(Spi1Error::Psram("psram_length"));
            }
            let len = bitlen / 8;
            let start = if user & MOSI_HIGHPART != 0 { 32 } else { 0 };
            if start + len > buffer.len() {
                return Err(Spi1Error::Psram("psram_length"));
            }
            &buffer[start..start + len]
        } else {
            &[]
        };
        let dummy_cycles = if user & USR_DUMMY != 0 {
            (self.reg(USER1) & 0x3f) + 1
        } else {
            0
        };
        let miso_len = if user & USR_MISO != 0 {
            ((self.reg(MISO_DLEN) & 0x3ff) as usize + 1).div_ceil(8)
        } else {
            0
        };
        let miso = match command {
            psram::CMD_REG_READ => {
                if !mosi.is_empty() || miso_len == 0 {
                    return Err(Spi1Error::Psram("psram_length"));
                }
                psram
                    .read_mode_regs(addr, miso_len)
                    .map_err(Spi1Error::Psram)?
            }
            psram::CMD_REG_WRITE => {
                if mosi.is_empty() || miso_len != 0 {
                    return Err(Spi1Error::Psram("psram_length"));
                }
                psram
                    .write_mode_regs(addr, mosi)
                    .map_err(Spi1Error::Psram)?;
                Vec::new()
            }
            psram::CMD_SYNC_READ => {
                if !mosi.is_empty() || miso_len == 0 {
                    return Err(Spi1Error::Psram("psram_length"));
                }
                psram
                    .spi_read(addr, miso_len, spi0, dummy_cycles)
                    .map_err(Spi1Error::Psram)?
            }
            psram::CMD_SYNC_WRITE => {
                if mosi.is_empty() || miso_len != 0 {
                    return Err(Spi1Error::Psram("psram_length"));
                }
                psram.spi_write(addr, mosi).map_err(Spi1Error::Psram)?;
                Vec::new()
            }
            _ => return Err(Spi1Error::Psram("psram_command")),
        };
        if !miso.is_empty() {
            let start = if user & MISO_HIGHPART != 0 { 32 } else { 0 };
            let end = (start + miso.len()).min(buffer.len());
            buffer[start..end].copy_from_slice(&miso[..end - start]);
            for (k, word) in buffer.chunks(4).enumerate() {
                self.regs[(W0 / 4) as usize + k] =
                    u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
            }
        }
        Ok(false)
    }

    /// Runs `command` in user mode, returning its MISO bytes (`miso_len` of them) and whether
    /// flash contents changed.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn transact(
        &mut self,
        now: Tick,
        command: u8,
        user: u32,
        addr: Option<(u32, u32)>,
        dummy_cycles: u32,
        mosi: &[u8],
        miso_len: usize,
        flash: Option<&mut Flash>,
    ) -> Result<(Vec<u8>, bool), FlashRefusal> {
        let repeat = |byte: u8| vec![byte; miso_len];
        // Status register writes are always refused before any state change.
        if matches!(command, 0x01 | 0x31 | 0x11) {
            return Err(FlashRefusal::StatusWrite(command));
        }
        // Status register reads are allowed while WIP is set.
        match command {
            0x05 => return Ok((repeat(self.sr1(now)), false)),
            0x35 => return Ok((repeat(self.status[1]), false)),
            0x15 => return Ok((repeat(self.status[2]), false)),
            _ => {}
        }
        if self.is_busy(now) {
            return Err(FlashRefusal::Busy(Some(command)));
        }
        // The commands that carry a 32-bit address, each as its 24-bit one, on a chip that has them.
        let four_byte = flash.as_deref().is_some_and(|f| Chip::of(f).four_byte);
        let (plain, bits) = match command {
            0x13 if four_byte => (0x03, 32),
            0x0c if four_byte => (0x0b, 32),
            0x3c if four_byte => (0x3b, 32),
            0x6c if four_byte => (0x6b, 32),
            0xbc if four_byte => (0xbb, 32),
            0xec if four_byte => (0xeb, 32),
            0x12 if four_byte => (0x02, 32),
            0x34 if four_byte => (0x32, 32),
            0x21 if four_byte => (0x20, 32),
            0xdc if four_byte => (0xd8, 32),
            other => (other, 24),
        };
        match plain {
            0x9f => Ok((
                jedec_id(flash.as_deref())
                    .iter()
                    .copied()
                    .chain(std::iter::repeat(0))
                    .take(miso_len)
                    .collect(),
                false,
            )),
            0x06 => {
                self.status[0] |= WEL;
                Ok((Vec::new(), false))
            }
            0x04 => {
                self.status[0] &= !WEL;
                Ok((Vec::new(), false))
            }
            0x03 | 0x0b | 0x3b | 0x6b | 0xbb | 0xeb => {
                if bits == 32 && addr.is_none_or(|(sent, _)| sent != 32) {
                    return Err(FlashRefusal::AddressBits(command));
                }
                let start = addr.map_or(0, |(_, a)| a) as usize;
                let Some(bytes) = flash.and_then(|f| f.read(start, miso_len)) else {
                    return Err(FlashRefusal::PastEnd(command));
                };
                let lines = match plain {
                    0x6b | 0xeb => 4,
                    0x3b | 0xbb => 2,
                    _ => 1,
                };
                self.lines = self.lines.max(lines);
                Ok((bytes, false))
            }
            0x02 | 0x32 => {
                if user & FWRITE_UNSUPPORTED != 0 || (plain == 0x02 && user & FWRITE_QUAD != 0) {
                    return Err(FlashRefusal::Mode(command));
                }
                if miso_len != 0 || mosi.is_empty() {
                    return Err(FlashRefusal::Length(command));
                }
                let Some((_, address)) = addr.filter(|&(sent, _)| sent == bits) else {
                    return Err(FlashRefusal::AddressBits(command));
                };
                let mutated = self.program(now, command, address, mosi, flash)?;
                Ok((Vec::new(), mutated))
            }
            0x20 | 0x52 | 0xd8 => {
                if user & (FWRITE_UNSUPPORTED | FWRITE_QUAD) != 0 {
                    return Err(FlashRefusal::Mode(command));
                }
                if miso_len != 0 {
                    return Err(FlashRefusal::Length(command));
                }
                // The whole address with no MOSI, or ESP32-S3 IDF's PMS workaround
                // (`spi_flash_hal_common.inc`), which sends all but the low 8 bits in ADDR and
                // those as 1 byte of MOSI.
                let split = bits - 8;
                let address = match (addr, mosi) {
                    (Some((sent, address)), []) if sent == bits => address,
                    (Some((sent, high)), [low]) if sent == split => (high << 8) | u32::from(*low),
                    (Some((sent, _)), _) if sent != bits && sent != split => {
                        return Err(FlashRefusal::AddressBits(command));
                    }
                    (None, _) => return Err(FlashRefusal::AddressBits(command)),
                    _ => return Err(FlashRefusal::Length(command)),
                };
                let size = match plain {
                    0x20 => flash::SECTOR,
                    0x52 => flash::BLOCK_32K,
                    _ => flash::BLOCK_64K,
                };
                let mutated = self.erase(now, command, address, size, flash)?;
                Ok((Vec::new(), mutated))
            }
            0x60 | 0xc7 => {
                if addr.is_some() || !mosi.is_empty() || miso_len != 0 {
                    return Err(FlashRefusal::Length(command));
                }
                let mutated = self.erase_chip(now, command, flash)?;
                Ok((Vec::new(), mutated))
            }
            // Release from Deep Power-Down / Read Device ID (BY25Q128ES Rev. 2.8 §7.3.7 & Table 8):
            // either command alone (release only, Figure 29) or command + 3 dummy bytes followed
            // by continuous Device ID (0x17) bytes on SO (Figure 30).
            0xab => {
                if user & (FWRITE_UNSUPPORTED | FWRITE_QUAD) != 0 {
                    return Err(FlashRefusal::Mode(0xab));
                }
                let dummy_bits =
                    addr.map_or(0, |(bits, _)| bits) + dummy_cycles + (mosi.len() as u32) * 8;
                if miso_len == 0 {
                    if dummy_bits != 0 {
                        return Err(FlashRefusal::Length(0xab));
                    }
                    Ok((Vec::new(), false))
                } else {
                    if dummy_bits != 24 {
                        return Err(FlashRefusal::Length(0xab));
                    }
                    Ok((repeat(device_id(flash.as_deref())), false))
                }
            }
            _ => Err(FlashRefusal::Command(command)),
        }
    }

    fn program(
        &mut self,
        now: Tick,
        command: u8,
        addr: u32,
        data: &[u8],
        flash: Option<&mut Flash>,
    ) -> Result<bool, FlashRefusal> {
        let Some(flash) = flash else {
            return Err(FlashRefusal::PastEnd(command));
        };
        if !flash.can_program_page(addr as usize, data.len()) {
            return Err(FlashRefusal::PastEnd(command));
        }
        if self.status[0] & WEL == 0 {
            return Ok(false);
        }
        let mutated = flash
            .program_page(addr as usize, data)
            .ok_or(FlashRefusal::PastEnd(command))?;
        self.busy_until = Some(Tick(now.0.saturating_add(Chip::of(flash).program)));
        Ok(mutated)
    }

    fn erase(
        &mut self,
        now: Tick,
        command: u8,
        addr: u32,
        size: usize,
        flash: Option<&mut Flash>,
    ) -> Result<bool, FlashRefusal> {
        let Some(flash) = flash else {
            return Err(FlashRefusal::PastEnd(command));
        };
        if !flash.can_erase_range(addr as usize, size) {
            return Err(FlashRefusal::PastEnd(command));
        }
        if self.status[0] & WEL == 0 {
            return Ok(false);
        }
        let mutated = flash
            .erase_range(addr as usize, size)
            .ok_or(FlashRefusal::PastEnd(command))?;
        let chip = Chip::of(flash);
        let duration = match size {
            flash::SECTOR => chip.erase_4k,
            flash::BLOCK_32K => chip.erase_32k,
            _ => chip.erase_64k,
        };
        self.busy_until = Some(Tick(now.0.saturating_add(duration)));
        Ok(mutated)
    }

    fn erase_chip(
        &mut self,
        now: Tick,
        command: u8,
        flash: Option<&mut Flash>,
    ) -> Result<bool, FlashRefusal> {
        let Some(flash) = flash else {
            return Err(FlashRefusal::PastEnd(command));
        };
        if flash.is_empty() {
            return Err(FlashRefusal::PastEnd(command));
        }
        if self.status[0] & WEL == 0 {
            return Ok(false);
        }
        let mutated = flash.erase_chip().ok_or(FlashRefusal::PastEnd(command))?;
        self.busy_until = Some(Tick(now.0.saturating_add(Chip::of(flash).erase_chip)));
        Ok(mutated)
    }
}

fn jedec_id(flash: Option<&Flash>) -> [u8; 3] {
    match flash {
        Some(flash) if !flash.is_empty() => Chip::of(flash).jedec,
        _ => NO_FLASH_ID,
    }
}

fn device_id(flash: Option<&Flash>) -> u8 {
    match flash {
        Some(flash) if !flash.is_empty() => Chip::of(flash).device,
        _ => NO_FLASH_DEVICE_ID,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spi1() -> Spi1 {
        let mut spi1 = Spi1::default();
        spi1.regs[(USER1 / 4) as usize] = 23 << 26;
        spi1
    }

    fn flash(bytes: Vec<u8>) -> Flash {
        Flash::new(bytes.into())
    }

    /// Sends `command` with optional 24-bit `addr` and MISO read of `len` bytes at `now`.
    fn send_at(
        spi1: &mut Spi1,
        now: Tick,
        mut flash: Option<&mut Flash>,
        command: u8,
        addr: Option<u32>,
        len: u32,
    ) -> Result<Vec<u8>, FlashRefusal> {
        let mut user = USR_COMMAND;
        if let Some(addr) = addr {
            user |= USR_ADDR;
            spi1.write(now, ADDR, addr, flash.as_deref_mut()).unwrap();
        }
        if len > 0 {
            user |= USR_MISO;
            spi1.write(now, MISO_DLEN, 8 * len - 1, flash.as_deref_mut())
                .unwrap();
        }
        spi1.write(now, USER, user, flash.as_deref_mut()).unwrap();
        spi1.write(
            now,
            USER2,
            7 << 28 | u32::from(command),
            flash.as_deref_mut(),
        )
        .unwrap();
        let sent = spi1.write(now, CMD, USR, flash);
        assert_eq!(spi1.read(CMD), Some(0), "the command is done at once");
        sent.map(|_| {
            let buf = spi1.buffer_bytes();
            buf[..len as usize].to_vec()
        })
    }

    fn send(
        spi1: &mut Spi1,
        flash: Option<&mut Flash>,
        command: u8,
        addr: Option<u32>,
        len: u32,
    ) -> Result<Vec<u8>, FlashRefusal> {
        send_at(spi1, Tick(0), flash, command, addr, len)
    }

    fn user(spi1: &mut Spi1, command: u8, addr: Option<u32>, len: u32) -> Vec<u8> {
        let mut f = flash((0..=255).collect());
        send(spi1, Some(&mut f), command, addr, len).unwrap()
    }

    fn program_user(
        spi1: &mut Spi1,
        now: Tick,
        f: &mut Flash,
        command: u8,
        addr: u32,
        data: &[u8],
    ) -> Result<Outcome, FlashRefusal> {
        let mut words = [0u32; BUFFER_WORDS];
        for (k, chunk) in data.chunks(4).enumerate() {
            let mut b = [0u8; 4];
            b[..chunk.len()].copy_from_slice(chunk);
            words[k] = u32::from_le_bytes(b);
        }
        for (k, &w) in words.iter().enumerate() {
            spi1.write(now, W0 + 4 * k as u32, w, Some(f)).unwrap();
        }
        spi1.write(now, ADDR, addr, Some(f)).unwrap();
        spi1.write(now, USER1, 23 << 26, Some(f)).unwrap();
        spi1.write(
            now,
            MOSI_DLEN,
            (8 * data.len() as u32).saturating_sub(1),
            Some(f),
        )
        .unwrap();
        let mut u = USR_COMMAND | USR_ADDR | USR_MOSI;
        if command == 0x32 {
            u |= FWRITE_QUAD;
        }
        spi1.write(now, USER, u, Some(f)).unwrap();
        spi1.write(now, USER2, 7 << 28 | u32::from(command), Some(f))
            .unwrap();
        spi1.write(now, CMD, USR | 1 << 17, Some(f))
    }

    #[test]
    fn the_chip_reports_its_id_status_and_reads_from_an_address() {
        let mut spi1 = spi1();
        assert_eq!(user(&mut spi1, 0x9f, None, 3), [0x68, 0x40, 0x18]);
        assert_eq!(user(&mut spi1, 0x35, None, 1), [QE]);
        assert_eq!(
            user(&mut spi1, 0x03, Some(0x10), 4),
            [0x10, 0x11, 0x12, 0x13]
        );
        assert_eq!(
            user(&mut spi1, 0x03, Some(0xfc), 4),
            [0xfc, 0xfd, 0xfe, 0xff],
            "the last bytes"
        );
    }

    #[test]
    fn a_chip_with_no_flash_reads_its_id_as_ff() {
        let mut spi1 = spi1();
        assert_eq!(send(&mut spi1, None, 0x9f, None, 3), Ok(vec![0xff; 3]));
        spi1.write(Tick(0), CMD, FLASH_RDID, None).unwrap();
        assert_eq!(spi1.read(W0), Some(0x00ff_ffff));
    }

    #[test]
    fn a_status_write_is_refused_before_any_status_bit_changes() {
        let mut f = flash(vec![0xff; 16]);
        for enable in [false, true] {
            for command in [0x01, 0x31, 0x11] {
                let mut spi1 = spi1();
                if enable {
                    send(&mut spi1, Some(&mut f), 0x06, None, 0).unwrap();
                }
                spi1.write(Tick(0), W0, 0, Some(&mut f)).unwrap();
                spi1.write(Tick(0), MOSI_DLEN, 15, Some(&mut f)).unwrap();
                spi1.write(Tick(0), USER, USR_COMMAND | USR_MOSI, Some(&mut f))
                    .unwrap();
                spi1.write(Tick(0), USER2, 7 << 28 | u32::from(command), Some(&mut f))
                    .unwrap();
                assert_eq!(
                    spi1.write(Tick(0), CMD, USR, Some(&mut f)),
                    Err(FlashRefusal::StatusWrite(command)),
                    "{command:#04x}, WREN {enable}"
                );
                let wel = if enable { WEL } else { 0 };
                assert_eq!(spi1.status, [wel, QE, 0], "{command:#04x}, WREN {enable}");
            }
            let mut spi1 = spi1();
            if enable {
                send(&mut spi1, Some(&mut f), 0x06, None, 0).unwrap();
            }
            assert_eq!(
                spi1.write(Tick(0), CMD, FLASH_WRSR, Some(&mut f)),
                Err(FlashRefusal::StatusWrite(0x01)),
                "the fixed WRSR, WREN {enable}"
            );
            assert_eq!(spi1.status[1], QE);
        }
    }

    #[test]
    fn sector_block_and_chip_erase_work_with_sheet_times_and_pms_split_address() {
        let mut f = flash(vec![0x5a; flash::BLOCK_64K * 2]);
        let mut spi1 = spi1();

        // Sector erase via ESP32-S3 PMS split address (16-bit ADDR + 1-byte MOSI).
        let t = Tick(0);
        spi1.write(t, CMD, FLASH_WREN, Some(&mut f)).unwrap();
        spi1.write(t, USER1, 15 << 26, Some(&mut f)).unwrap();
        spi1.write(t, ADDR, 0x0010, Some(&mut f)).unwrap();
        spi1.write(t, MOSI_DLEN, 7, Some(&mut f)).unwrap();
        spi1.write(t, W0, 0x34, Some(&mut f)).unwrap();
        spi1.write(t, USER, USR_COMMAND | USR_ADDR | USR_MOSI, Some(&mut f))
            .unwrap();
        spi1.write(t, USER2, 7 << 28 | 0x20, Some(&mut f)).unwrap();
        assert!(
            spi1.write(t, CMD, USR | 1 << 17, Some(&mut f))
                .unwrap()
                .mutated
        );
        assert!(spi1.is_busy(Tick(T_SE - 1)));
        assert!(!spi1.is_busy(Tick(T_SE)));
        assert_eq!(f.read(0x1000, 4), Some(vec![0xff; 4]));
        assert_eq!(f.read(0x0ffc, 4), Some(vec![0x5a; 4]));
        assert_eq!(f.read(0x2000, 4), Some(vec![0x5a; 4]));

        // 32 KB block erase (0x52) via 24-bit user command.
        let t = Tick(T_SE);
        spi1.write(t, CMD, FLASH_WREN, Some(&mut f)).unwrap();
        spi1.write(t, USER1, 23 << 26, Some(&mut f)).unwrap();
        spi1.write(t, ADDR, 0x0000_0100, Some(&mut f)).unwrap();
        spi1.write(t, USER, USR_COMMAND | USR_ADDR, Some(&mut f))
            .unwrap();
        spi1.write(t, USER2, 7 << 28 | 0x52, Some(&mut f)).unwrap();
        assert!(spi1.write(t, CMD, USR, Some(&mut f)).unwrap().mutated);
        assert!(spi1.is_busy(Tick(t.0 + T_BE_32K - 1)));
        assert!(!spi1.is_busy(Tick(t.0 + T_BE_32K)));
        assert_eq!(f.read(0x0000, 1), Some(vec![0xff]));
        assert_eq!(f.read(0x7fff, 1), Some(vec![0xff]));
        assert_eq!(f.read(0x8000, 1), Some(vec![0x5a]));

        // 64 KB block erase via fixed FLASH_BE.
        let t = Tick(t.0 + T_BE_32K);
        spi1.write(t, CMD, FLASH_WREN, Some(&mut f)).unwrap();
        spi1.write(t, ADDR, 0x0000_9000, Some(&mut f)).unwrap();
        assert!(spi1.write(t, CMD, FLASH_BE, Some(&mut f)).unwrap().mutated);
        assert!(spi1.is_busy(Tick(t.0 + T_BE_64K - 1)));
        assert!(!spi1.is_busy(Tick(t.0 + T_BE_64K)));
        assert_eq!(f.read(0x8000, 1), Some(vec![0xff]));
        assert_eq!(f.read(flash::BLOCK_64K, 1), Some(vec![0x5a]));

        // Chip erase via fixed FLASH_CE.
        let t = Tick(t.0 + T_BE_64K);
        spi1.write(t, CMD, FLASH_WREN, Some(&mut f)).unwrap();
        assert!(spi1.write(t, CMD, FLASH_CE, Some(&mut f)).unwrap().mutated);
        assert!(spi1.is_busy(Tick(t.0 + T_CE - 1)));
        assert!(!spi1.is_busy(Tick(t.0 + T_CE)));
        assert_eq!(f.read(flash::BLOCK_64K, 1), Some(vec![0xff]));
    }

    #[test]
    fn unsupported_fixed_commands_lengths_and_modes_fail_loudly() {
        let mut f = flash(vec![0xff; flash::SECTOR]);
        assert_eq!(
            spi1().write(Tick(0), CMD, FLASH_DP, Some(&mut f)),
            Err(FlashRefusal::Command(0xb9)),
            "the fixed deep power-down"
        );
        // FLASH_PP with length 0 or > 64 fails loudly.
        let mut s = spi1();
        s.write(Tick(0), ADDR, 0, Some(&mut f)).unwrap();
        assert_eq!(
            s.write(Tick(0), CMD, FLASH_PP, Some(&mut f)),
            Err(FlashRefusal::Length(0x02))
        );
        s.write(Tick(0), ADDR, 65 << 24, Some(&mut f)).unwrap();
        assert_eq!(
            s.write(Tick(0), CMD, FLASH_PP, Some(&mut f)),
            Err(FlashRefusal::Length(0x02))
        );
        // Quad write mode on 0x02 fails loudly; 0x32 succeeds.
        let mut s = spi1();
        s.write(Tick(0), CMD, FLASH_WREN, Some(&mut f)).unwrap();
        s.write(Tick(0), ADDR, 0, Some(&mut f)).unwrap();
        s.write(Tick(0), MOSI_DLEN, 7, Some(&mut f)).unwrap();
        s.write(
            Tick(0),
            USER,
            USR_COMMAND | USR_ADDR | USR_MOSI | FWRITE_QUAD,
            Some(&mut f),
        )
        .unwrap();
        s.write(Tick(0), USER2, 7 << 28 | 0x02, Some(&mut f))
            .unwrap();
        assert_eq!(
            s.write(Tick(0), CMD, USR, Some(&mut f)),
            Err(FlashRefusal::Mode(0x02))
        );
        assert!(
            program_user(&mut s, Tick(0), &mut f, 0x32, 0, &[0x12])
                .unwrap()
                .mutated
        );
    }

    #[test]
    fn a_write_that_starts_two_commands_runs_neither() {
        let mut f = flash(vec![0xff; flash::SECTOR]);
        let mut spi1 = spi1();
        assert_eq!(
            spi1.write(Tick(0), CMD, FLASH_WREN | FLASH_SE, Some(&mut f)),
            Err(FlashRefusal::StartBits),
            "WREN and a sector erase"
        );
        assert_eq!(spi1.status[0], 0, "no WREN");
        spi1.write(Tick(0), RD_STATUS, 0xa5, Some(&mut f)).unwrap();
        assert_eq!(
            spi1.write(Tick(0), CMD, FLASH_RDSR | FLASH_PP, Some(&mut f)),
            Err(FlashRefusal::StartBits),
            "RDSR and a page program"
        );
        assert_eq!(spi1.read(RD_STATUS), Some(0xa5), "no RDSR");
        assert_eq!(
            spi1.write(Tick(0), CMD, USR | FLASH_RDID, Some(&mut f)),
            Err(FlashRefusal::StartBits),
            "a user command and RDID"
        );
        assert_eq!(spi1.read(CMD), Some(0), "the start bits clear");
    }

    #[test]
    fn a_read_or_write_past_the_flash_or_on_no_flash_is_refused() {
        let mut f = flash((0..=255).collect());
        let mut spi1 = spi1();
        assert_eq!(
            send(&mut spi1, Some(&mut f), 0x03, Some(0xfe), 4),
            Err(FlashRefusal::PastEnd(0x03))
        );
        assert_eq!(
            send(&mut spi1, None, 0x03, Some(0), 1),
            Err(FlashRefusal::PastEnd(0x03)),
            "no flash"
        );
        assert_eq!(
            send(&mut spi1, Some(&mut f), 0xeb, Some(0xff_ffff), 4),
            Err(FlashRefusal::PastEnd(0xeb))
        );
        assert_eq!(
            spi1.write(Tick(0), CMD, FLASH_SE, None),
            Err(FlashRefusal::PastEnd(0x20)),
            "erase on no flash"
        );
    }

    #[test]
    fn an_address_longer_than_32_bits_is_refused() {
        let mut f = flash((0..=255).collect());
        let mut spi1 = spi1();
        spi1.regs[(USER1 / 4) as usize] = 32 << 26;
        assert_eq!(
            send(&mut spi1, Some(&mut f), 0x03, Some(0x10), 4),
            Err(FlashRefusal::AddressBits(0x03)),
            "33 bits"
        );
        spi1.regs[(USER1 / 4) as usize] = 31 << 26;
        assert_eq!(
            send(&mut spi1, Some(&mut f), 0x03, Some(0x10), 1),
            Ok(vec![0x10]),
            "32 bits"
        );
    }

    #[test]
    fn a_user_command_with_the_wrong_chip_select_is_refused() {
        let mut f = flash((0..=255).collect());
        let mut reset = spi1();
        assert_eq!(reset.read(MISC), Some(CS1_DIS), "CS0 on, CS1 off");
        assert_eq!(
            send(&mut reset, Some(&mut f), 0x03, Some(0x10), 1),
            Ok(vec![0x10]),
            "the reset select"
        );

        let mut cs0 = spi1();
        cs0.write(Tick(0), MISC, CS0_DIS | CS1_DIS, Some(&mut f))
            .unwrap();
        assert_eq!(
            send(&mut cs0, Some(&mut f), 0x03, Some(0x10), 1),
            Err(FlashRefusal::Cs(0x03)),
            "CS0 disabled"
        );
        assert_eq!(cs0.read(W0), Some(0), "the read does not run");

        let mut cs1 = spi1();
        cs1.write(Tick(0), MISC, 0, Some(&mut f)).unwrap();
        assert_eq!(
            send(&mut cs1, Some(&mut f), 0x9f, None, 3),
            Err(FlashRefusal::Cs(0x9f)),
            "CS1 enabled"
        );

        let mut bare = spi1();
        bare.write(Tick(0), MISC, CS0_DIS, Some(&mut f)).unwrap();
        bare.write(Tick(0), USER, 0, Some(&mut f)).unwrap();
        bare.write(Tick(0), USER2, 7 << 28 | 0x03, Some(&mut f))
            .unwrap();
        assert_eq!(
            bare.write(Tick(0), CMD, USR, Some(&mut f)),
            Err(FlashRefusal::NoCommandPhase),
            "no command phase is refused first"
        );

        let mut fixed = spi1();
        fixed.write(Tick(0), MISC, 0, Some(&mut f)).unwrap();
        fixed.write(Tick(0), CMD, FLASH_RDSR, Some(&mut f)).unwrap();
        assert_eq!(
            fixed.read(RD_STATUS),
            Some(0),
            "a fixed command ignores the select"
        );
    }

    #[test]
    fn abh_returns_device_id_17_after_three_dummy_bytes_and_refuses_bad_phases() {
        let mut f = flash(vec![0xff; flash::SECTOR]);
        let mut s = spi1();

        // 3 dummy bytes via MOSI + 1 read byte (the raw SPI1 sketch form).
        s.write(Tick(0), W0, 0, Some(&mut f)).unwrap();
        s.write(Tick(0), MOSI_DLEN, 23, Some(&mut f)).unwrap();
        s.write(Tick(0), MISO_DLEN, 7, Some(&mut f)).unwrap();
        s.write(
            Tick(0),
            USER,
            USR_COMMAND | USR_MOSI | USR_MISO,
            Some(&mut f),
        )
        .unwrap();
        s.write(Tick(0), USER2, 7 << 28 | 0xab, Some(&mut f))
            .unwrap();
        s.write(Tick(0), CMD, USR, Some(&mut f)).unwrap();
        assert_eq!(s.read(W0).unwrap() & 0xff, 0x17);

        // 3 dummy bytes via 24-bit ADDR + continuous multi-byte MISO read.
        let mut s = spi1();
        assert_eq!(
            send(&mut s, Some(&mut f), 0xab, Some(0), 3),
            Ok(vec![0x17, 0x17, 0x17])
        );

        // 3 dummy bytes via 24 dummy cycles + 2 read bytes.
        let mut s = spi1();
        s.write(Tick(0), USER1, 23, Some(&mut f)).unwrap();
        s.write(Tick(0), MISO_DLEN, 15, Some(&mut f)).unwrap();
        s.write(
            Tick(0),
            USER,
            USR_COMMAND | USR_DUMMY | USR_MISO,
            Some(&mut f),
        )
        .unwrap();
        s.write(Tick(0), USER2, 7 << 28 | 0xab, Some(&mut f))
            .unwrap();
        s.write(Tick(0), CMD, USR, Some(&mut f)).unwrap();
        assert_eq!(s.read(W0).unwrap() & 0xffff, 0x1717);

        // Release-only form (Figure 29): command only, no dummy, no MISO.
        let mut s = spi1();
        assert_eq!(send(&mut s, Some(&mut f), 0xab, None, 0), Ok(vec![]));

        // With no flash attached, MISO idles high (0xff).
        let mut s = spi1();
        assert_eq!(send(&mut s, None, 0xab, Some(0), 1), Ok(vec![0xff]));

        // Fixed FLASH_RES stores 0x17 (or 0xff with no flash) in RD_STATUS when RESANDRES is set.
        let mut s = spi1();
        s.write(Tick(0), CMD, FLASH_RES, Some(&mut f)).unwrap();
        assert_eq!(s.read(RD_STATUS), Some(0x17));
        s.write(Tick(0), CMD, FLASH_RES, None).unwrap();
        assert_eq!(s.read(RD_STATUS), Some(0xff));
        // With RESANDRES clear, RD_STATUS stays unchanged.
        s.write(Tick(0), CTRL, 0, Some(&mut f)).unwrap();
        s.write(Tick(0), RD_STATUS, 0xaa, Some(&mut f)).unwrap();
        s.write(Tick(0), CMD, FLASH_RES, Some(&mut f)).unwrap();
        assert_eq!(s.read(RD_STATUS), Some(0xaa));

        // Bad phase lengths fail loudly: 0 dummy bytes with MISO, 16 dummy bits with MISO, or
        // 24 dummy bits with no MISO.
        let mut s = spi1();
        assert_eq!(
            send(&mut s, Some(&mut f), 0xab, None, 1),
            Err(FlashRefusal::Length(0xab))
        );
        s.write(Tick(0), USER1, 15 << 26, Some(&mut f)).unwrap();
        assert_eq!(
            send(&mut s, Some(&mut f), 0xab, Some(0), 1),
            Err(FlashRefusal::Length(0xab))
        );
        s.write(Tick(0), USER1, 23 << 26, Some(&mut f)).unwrap();
        assert_eq!(
            send(&mut s, Some(&mut f), 0xab, Some(0), 0),
            Err(FlashRefusal::Length(0xab))
        );

        // ABH while WIP is set fails loudly with Busy.
        let mut s = spi1();
        s.write(Tick(0), CMD, FLASH_WREN, Some(&mut f)).unwrap();
        program_user(&mut s, Tick(0), &mut f, 0x02, 0, &[0x55]).unwrap();
        assert_eq!(
            send_at(&mut s, Tick(1), Some(&mut f), 0xab, Some(0), 1),
            Err(FlashRefusal::Busy(Some(0xab)))
        );
        assert_eq!(
            s.write(Tick(1), CMD, FLASH_RES, Some(&mut f)),
            Err(FlashRefusal::Busy(Some(0xab)))
        );
    }

    /// What IDF sends past 16 MB, on a 32 MB flash and on a 16 MB one.
    #[test]
    fn a_32_mb_flash_has_its_own_id_and_32_bit_commands() {
        let top = 0x01ff_f000u32;
        let mut big = flash(vec![0xff; 32 << 20]);
        let mut spi1 = spi1();
        let id = send(&mut spi1, Some(&mut big), 0x9f, None, 3);
        assert_eq!(id, Ok(vec![0xef, 0x40, 0x19]));

        // Page program with a 32-bit address, then each read of it.
        spi1.write(Tick(0), CMD, FLASH_WREN, Some(&mut big))
            .unwrap();
        spi1.write(Tick(0), W0, 0x4433_2211, Some(&mut big))
            .unwrap();
        spi1.write(Tick(0), ADDR, top, Some(&mut big)).unwrap();
        spi1.write(Tick(0), USER1, 31 << 26, Some(&mut big))
            .unwrap();
        spi1.write(Tick(0), MOSI_DLEN, 31, Some(&mut big)).unwrap();
        let phases = USR_COMMAND | USR_ADDR | USR_MOSI;
        spi1.write(Tick(0), USER, phases, Some(&mut big)).unwrap();
        spi1.write(Tick(0), USER2, 7 << 28 | 0x12, Some(&mut big))
            .unwrap();
        spi1.write(Tick(0), CMD, USR, Some(&mut big)).unwrap();
        let written = Tick(W25Q256JV.program);
        assert!(spi1.is_busy(Tick(written.0 - 1)) && !spi1.is_busy(written));
        for read in [0x13, 0x0c, 0x3c, 0x6c, 0xbc, 0xec] {
            let bytes = send_at(&mut spi1, written, Some(&mut big), read, Some(top), 4);
            assert_eq!(bytes, Ok(vec![0x11, 0x22, 0x33, 0x44]), "{read:#04x}");
        }

        // The erase as IDF splits it: 24 bits of ADDR, then the low 8 as MOSI.
        spi1.write(written, CMD, FLASH_WREN, Some(&mut big))
            .unwrap();
        spi1.write(written, W0, 0, Some(&mut big)).unwrap();
        spi1.write(written, ADDR, top >> 8, Some(&mut big)).unwrap();
        spi1.write(written, USER1, 23 << 26, Some(&mut big))
            .unwrap();
        spi1.write(written, MOSI_DLEN, 7, Some(&mut big)).unwrap();
        spi1.write(written, USER, phases, Some(&mut big)).unwrap();
        spi1.write(written, USER2, 7 << 28 | 0x21, Some(&mut big))
            .unwrap();
        spi1.write(written, CMD, USR, Some(&mut big)).unwrap();
        assert_eq!(big.read(top as usize, 4), Some(vec![0xff; 4]));
        let erased = Tick(written.0 + W25Q256JV.erase_4k);
        assert!(spi1.is_busy(Tick(erased.0 - 1)) && !spi1.is_busy(erased));

        // A 32-bit command with a 24-bit address is refused, and a 16 MB flash has none.
        let short = send_at(&mut spi1, erased, Some(&mut big), 0x13, Some(0), 4);
        assert_eq!(short, Err(FlashRefusal::AddressBits(0x13)));
        let mut small = flash(vec![0xff; 16 << 20]);
        let refused = send_at(&mut spi1, erased, Some(&mut small), 0x13, Some(0), 4);
        assert_eq!(refused, Err(FlashRefusal::Command(0x13)));
    }

    #[test]
    fn unimplemented_commands_fail_loudly_instead_of_returning_zeros() {
        let mut f = flash(vec![0xff; flash::SECTOR]);
        for cmd in [0xb9u8, 0x66, 0x99, 0x75, 0x7a, 0xff, 0x90, 0x4b, 0x5a, 0xa3] {
            let mut s = spi1();
            assert_eq!(
                send(&mut s, Some(&mut f), cmd, None, 1),
                Err(FlashRefusal::Command(cmd)),
                "user command {cmd:#04x} must fail loudly"
            );
        }
        for (bit, cmd) in [(FLASH_READ, 0x03), (FLASH_DP, 0xb9), (FLASH_HPM, 0xa3)] {
            assert_eq!(
                spi1().write(Tick(0), CMD, bit, Some(&mut f)),
                Err(FlashRefusal::Command(cmd)),
                "fixed command {cmd:#04x} must fail loudly"
            );
        }
    }
}
