//! DPORT, the classic chip's system registers: the APP CPU's reset, clock and stall, each CPU's
//! cache control, the CPUs' PLL rate, and the clocks and resets of the peripherals.
//!
//! The APP CPU leaves reset when `APPCPU_RESETTING` falls, and runs while its clock is on and
//! neither `APPCPU_RUNSTALL` nor the RTC's stall fields hold it. Once it has run, a store that
//! gates its clock is refused, since no source says what a gated core keeps.
//!
//! The caches hold nothing here, so a flush is done at once and the cache's state machine is
//! always idle. A CPU reads flash only while its cache is on and the window's bus is not masked.
//! The registers that name an access with the cache off read 0, since the model ends the run there.
//!
//! After a watchdog reset the bootloader reads both CPUs' PC recorders, and IDF's logs each PC. So
//! `PDEBUGPC` holds the instruction each CPU was at when the whole chip was reset. The recorders'
//! other words read 0, and IDF shows them in its debug log alone. The model lets them be read
//! while the PRO CPU's bus to code in flash is masked, as it is until the app starts.
//!
//! A peripheral answers while its clock bit is set and its reset bit clear. No source says what
//! it returns otherwise, so the model refuses that. A set reset bit resets its registers. The
//! clock bits of the flash controllers, the watchdogs, the eFuses and the UARTs' memory gate
//! nothing, since IDF leaves them clear and uses what is behind them (`esp_perip_clk_init`,
//! `components/esp_system/port/soc/esp32/clk.c`).
//!
//! IDF v5.5.5, `components/soc/esp32/register/soc/dport_reg.h`.

use super::blocks::Refused;
use super::flash;
use crate::s3::CoreId;

pub(crate) const BASE: u32 = 0x3ff0_0000;

const APPCPU_CTRL_A: u32 = 0x02c;
const APPCPU_CTRL_B: u32 = 0x030;
const APPCPU_CTRL_C: u32 = 0x034;
const APPCPU_CTRL_D: u32 = 0x038;

/// The APP CPU's four control registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AppCpu {
    resetting: bool,
    clock: bool,
    stall: bool,
    /// Where the ROM's APP CPU code jumps once it is not 0.
    boot: u32,
}

impl Default for AppCpu {
    fn default() -> AppCpu {
        AppCpu {
            resetting: true,
            clock: false,
            stall: false,
            boot: 0,
        }
    }
}

/// What a store did to the APP CPU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Steer {
    /// It left reset.
    pub(crate) reset: bool,
    /// Something that holds it or lets it run changed.
    pub(crate) hold: bool,
}

impl AppCpu {
    pub(crate) fn runs(&self) -> bool {
        self.clock && !self.resetting && !self.stall
    }

    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            APPCPU_CTRL_A => self.resetting.into(),
            APPCPU_CTRL_B => self.clock.into(),
            APPCPU_CTRL_C => self.stall.into(),
            APPCPU_CTRL_D => self.boot,
            _ => return None,
        })
    }

    /// Writes one of the four registers, or returns `None` for another offset.
    pub(crate) fn write(&mut self, offset: u32, value: u32) -> Option<Result<Steer, Refused>> {
        let before = *self;
        let bit = value & 1 != 0;
        match offset {
            APPCPU_CTRL_A => self.resetting = bit,
            APPCPU_CTRL_B => self.clock = bit,
            APPCPU_CTRL_C => self.stall = bit,
            APPCPU_CTRL_D => self.boot = value,
            _ => return None,
        }
        if before.clock && !self.clock && !self.resetting {
            return Some(Err(Refused::Setting("the APP CPU", "its clock turned off")));
        }
        Some(Ok(Steer {
            reset: before.resetting && !self.resetting,
            hold: before.runs() != self.runs(),
        }))
    }
}

const PERI_CLK_EN: u32 = 0x01c;
const PERI_RST_EN: u32 = 0x020;
/// `DPORT_PERI_EN_AES`, `DPORT_PERI_EN_SHA` and `DPORT_PERI_EN_RSA`.
pub(crate) const AES: u32 = 1 << 0;
pub(crate) const SHA: u32 = 1 << 1;
pub(crate) const RSA: u32 = 1 << 2;
/// The resets of secure boot, which also holds the AES and the SHA block, and of the digital
/// signature, which also holds the AES and the RSA block. Each driver lets go of the resets that
/// hold its block (`aes_ll_reset_register`, `sha_ll_reset_register` and `mpi_ll_reset_register` in
/// `components/hal/esp32/include/hal/`), so SHA runs with the digital signature in reset, as
/// `esp_perip_clk_init` leaves it after a restart of the CPUs.
const SECURE_BOOT: u32 = 1 << 3;
const SIGNATURE: u32 = 1 << 4;
/// `DPORT_RSA_PD_CTRL_REG`, whose bit 0, `DPORT_RSA_PD`, takes the RSA block's power away. It is
/// clear after a reset.
const RSA_PD_CTRL: u32 = 0x490;

/// `DPORT_PRO_CACHE_CTRL_REG` and `DPORT_APP_CACHE_CTRL_REG`, each with its `CTRL1` a word on.
const CACHE_CTRL: [u32; 2] = [0x040, 0x058];
/// `DPORT_PRO_DCACHE_DBUG0_REG` and `DPORT_APP_DCACHE_DBUG0_REG`.
const CACHE_STATE: [u32; 2] = [0x3f0, 0x418];
/// `DPORT_PRO_DCACHE_DBUG3_REG` and `DPORT_APP_DCACHE_DBUG3_REG`.
const CACHE_ERROR: [u32; 2] = [0x3fc, 0x424];
/// `DPORT_PRO_CPU_RECORD_STATUS_REG` to `PDEBUGLS0DATA_REG`, and the APP CPU's.
const RECORDS: [std::ops::RangeInclusive<u32>; 2] = [0x444..=0x464, 0x46c..=0x48c];
/// `PDEBUGPC` in each of them.
const RECORDED_PC: [u32; 2] = [0x458, 0x480];
/// `DPORT_PRO_CACHE_STATE` 1, idle, in bits 7 to 18.
const IDLE: u32 = 1 << 7;
const CACHE_ENABLE: u32 = 1 << 3;
const FLUSH_ENA: u32 = 1 << 4;
const FLUSH_DONE: u32 = 1 << 5;
/// `CACHE_MASK_IRAM0` and `CACHE_MASK_DROM0` in `CTRL1`.
const MASK_CODE: u32 = 1 << 0;
const MASK_DATA: u32 = 1 << 4;
/// `CMMU_FLASH_PAGE_MODE` in `CTRL1`, 0 for 64 KB pages.
const FLASH_PAGE_MODE: u32 = 0x3 << 9;

const CPU_PER_CONF: u32 = 0x03c;
const PERIP_CLK_EN: u32 = 0x0c0;
const PERIP_RST_EN: u32 = 0x0c4;
const PERIP_CLK_EN_RESET: u32 = 0xf9c1_e06f;
/// `DPORT_SPI_DMA_CHAN_SEL_REG`, with two bits for each of SPI1, SPI2 and SPI3.
const SPI_DMA_CHAN_SEL: u32 = 0x5a8;
/// `DPORT_SPI_DMA_CLK_EN`.
pub(crate) const SPI_DMA: u32 = 22;

/// Every DPORT register the model keeps, [`super::kept`]'s apart.
#[derive(Clone, Debug)]
pub(crate) struct Dport {
    pub(crate) app: AppCpu,
    /// Each CPU's `CACHE_CTRL` and `CACHE_CTRL1`.
    caches: [[u32; 2]; 2],
    crypto_clocks: u32,
    crypto_resets: u32,
    rsa_off: u32,
    cpu_per_conf: u32,
    clocks: u32,
    resets: u32,
    spi_channels: u32,
    /// Where each CPU was at the last reset of the whole chip.
    pub(crate) recorded: [u32; 2],
}

impl Default for Dport {
    fn default() -> Dport {
        Dport {
            app: AppCpu::default(),
            caches: [[FLUSH_ENA, 0x8ff]; 2],
            crypto_clocks: 0,
            crypto_resets: 0,
            rsa_off: 0,
            cpu_per_conf: 0,
            clocks: PERIP_CLK_EN_RESET,
            resets: 0,
            spi_channels: 0,
            recorded: [0; 2],
        }
    }
}

impl Dport {
    /// Whether `core` reads the flash window that holds `addr`.
    pub(crate) fn reads_flash(&self, core: CoreId, addr: u32) -> bool {
        let [ctrl, ctrl1] = self.caches[core as usize];
        let mask = if flash::DATA.contains(&addr) {
            MASK_DATA
        } else {
            MASK_CODE
        };
        ctrl & CACHE_ENABLE != 0 && ctrl1 & mask == 0
    }

    /// Whether the crypto block of `bit`, [`AES`], [`SHA`] or [`RSA`], has its clock and its power
    /// and is out of reset.
    pub(crate) fn crypto_runs(&self, bit: u32) -> bool {
        let powered = bit != RSA || self.rsa_off == 0;
        powered && self.crypto_clocks & bit != 0 && !self.crypto_reset(bit)
    }

    pub(crate) fn crypto_reset(&self, bit: u32) -> bool {
        let held_by = match bit {
            AES => AES | SECURE_BOOT | SIGNATURE,
            SHA => SHA | SECURE_BOOT,
            _ => RSA | SIGNATURE,
        };
        self.crypto_resets & held_by != 0
    }

    /// Whether the peripheral of `bit` in `DPORT_PERIP_CLK_EN_REG` has its clock and is out of
    /// reset.
    pub(crate) fn runs(&self, bit: u32) -> bool {
        self.clocks & !self.resets & 1 << bit != 0
    }

    /// The peripherals a set bit of `DPORT_PERIP_RST_EN_REG` holds in reset.
    pub(crate) fn in_reset(&self) -> u32 {
        self.resets
    }

    /// Whether the DMA has a clock and a channel for SPI2 or SPI3 that no other controller has.
    pub(crate) fn feeds_spi(&self, index: usize) -> bool {
        let channel = |controller: usize| self.spi_channels >> (2 * controller) & 0x3;
        let own = channel(index + 1);
        let others = (0..3).filter(|&other| other != index + 1);
        self.runs(SPI_DMA) && matches!(own, 1 | 2) && others.map(channel).all(|other| other != own)
    }

    /// `DPORT_CPUPERIOD_SEL`: the PLL's rate for the CPU, 0 for 80 MHz, 1 for 160 and 2 for 240.
    pub(crate) fn cpu_period(&self) -> u32 {
        self.cpu_per_conf & 0x3
    }

    fn cache(offset: u32) -> Option<(usize, usize)> {
        let core = CACHE_CTRL.iter().position(|&at| offset & !4 == at & !4)?;
        let word = offset.checked_sub(CACHE_CTRL[core])? / 4;
        (word < 2).then_some((core, word as usize))
    }

    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        if let Some((core, word)) = Self::cache(offset) {
            return Some(self.caches[core][word]);
        }
        match offset {
            PERI_CLK_EN => Some(self.crypto_clocks),
            PERI_RST_EN => Some(self.crypto_resets),
            RSA_PD_CTRL => Some(self.rsa_off),
            CPU_PER_CONF => Some(self.cpu_per_conf),
            PERIP_CLK_EN => Some(self.clocks),
            PERIP_RST_EN => Some(self.resets),
            SPI_DMA_CHAN_SEL => Some(self.spi_channels),
            _ if CACHE_STATE.contains(&offset) => Some(IDLE),
            _ if CACHE_ERROR.contains(&offset) => Some(0),
            _ if RECORDS.iter().any(|record| record.contains(&offset)) => {
                let core = RECORDED_PC.iter().position(|&at| at == offset);
                let word = core.map_or(0, |core| self.recorded[core]);
                (self.caches[0][1] & MASK_CODE != 0).then_some(word)
            }
            _ => self.app.read(offset),
        }
    }

    pub(crate) fn write(&mut self, offset: u32, value: u32) -> Option<Result<Steer, Refused>> {
        if let Some((core, word)) = Self::cache(offset) {
            if word == 1 && value & FLASH_PAGE_MODE != 0 {
                let what = "a flash page of less than 64 KB";
                return Some(Err(Refused::Setting("the flash map", what)));
            }
            self.caches[core][word] = match word {
                0 if value & FLUSH_ENA != 0 => value | FLUSH_DONE,
                0 => value & !FLUSH_DONE,
                _ => value,
            };
            return Some(Ok(Steer::default()));
        }
        match offset {
            PERI_CLK_EN => self.crypto_clocks = value,
            PERI_RST_EN => self.crypto_resets = value,
            RSA_PD_CTRL => self.rsa_off = value & 1,
            CPU_PER_CONF => self.cpu_per_conf = value,
            PERIP_CLK_EN => self.clocks = value,
            PERIP_RST_EN => self.resets = value,
            SPI_DMA_CHAN_SEL => self.spi_channels = value & 0x3f,
            _ => return self.app.write(offset, value),
        }
        Some(Ok(Steer::default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_cpu_starts_as_idf_starts_it() {
        let mut app = AppCpu::default();
        let steer = |hold, reset| Some(Ok(Steer { reset, hold }));
        assert!(!app.runs(), "held at power-on");
        assert_eq!(app.write(APPCPU_CTRL_B, 1), steer(false, false));
        assert_eq!(app.write(APPCPU_CTRL_C, 0), steer(false, false));
        assert_eq!(app.write(APPCPU_CTRL_A, 1), steer(false, false));
        assert_eq!(app.write(APPCPU_CTRL_A, 0), steer(true, true));
        assert!(app.runs());
        assert_eq!(app.write(APPCPU_CTRL_C, 1), steer(true, false));
        assert!(matches!(app.write(APPCPU_CTRL_B, 0), Some(Err(_))));
        assert_eq!(app.write(0x40, 0), None);
    }

    #[test]
    fn a_peripheral_runs_on_its_clock_out_of_reset() {
        let mut dport = Dport::default();
        assert!(dport.runs(13) && !dport.runs(7));
        dport.write(PERIP_RST_EN, 1 << 13).unwrap().unwrap();
        assert!(!dport.runs(13));
        dport.write(PERIP_RST_EN, 0).unwrap().unwrap();
        dport.write(PERIP_CLK_EN, 1 << 7).unwrap().unwrap();
        assert!(!dport.runs(13) && dport.runs(7));
    }

    #[test]
    fn a_cpu_reads_flash_through_its_own_open_cache() {
        let mut dport = Dport::default();
        let mut write = |offset, value| {
            dport.write(offset, value).unwrap().unwrap();
            [CoreId::Pro, CoreId::App].map(|core| dport.reads_flash(core, 0x400d_0000))
        };
        assert_eq!(write(0x044, 0x8fe), [false, false], "off");
        assert_eq!(write(0x040, CACHE_ENABLE), [true, false]);
        assert_eq!(write(0x058, CACHE_ENABLE), [true, false], "masked");
        assert_eq!(write(0x05c, 0x8fe), [true, true]);
        assert!(!dport.reads_flash(CoreId::Pro, 0x3f40_0000), "masked");
        dport.write(0x040, FLUSH_ENA);
        assert_eq!(dport.read(0x040), Some(FLUSH_ENA | FLUSH_DONE));
        assert_eq!(dport.read(0x048), None);
        assert_eq!(dport.read(0x458), None);
        dport.write(0x044, 0x8ff);
        dport.recorded = [0x400d_0000, 0x400d_0004];
        let read = [0x458, 0x480, 0x484].map(|offset| dport.read(offset));
        assert_eq!(read, [Some(0x400d_0000), Some(0x400d_0004), Some(0)]);
    }
}
