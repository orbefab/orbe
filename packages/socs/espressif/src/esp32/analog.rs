//! The internal bus to the analog blocks, on which a sketch reaches the CPU's PLL.
//!
//! `rom_i2c_writeReg` stores the block's address, the register, the data and the write bit in one
//! word, and `rom_i2c_readReg` the same without data and reads it back from the word. Bit 25 is
//! busy, which the model never is. The model keeps the CPU PLL's block, and reads its frequency
//! off `I2C_BBPLL_ENDIV5`. It refuses the audio PLL and every other block.
//!
//! IDF v5.5.5, `components/esp_rom/patches/esp_rom_regi2c_esp32.c`,
//! `components/soc/esp32/include/soc/regi2c_{bbpll,apll,defs}.h`, and
//! `components/hal/esp32/include/hal/clk_tree_ll.h`.

use super::blocks::Refused;

pub(crate) const BASE: u32 = 0x3ff4_e000;

const COMMAND: u32 = 0x10;
/// `ANA_CONFIG_REG`, which opens the way to each block. IDF sets its whole field first, and no
/// source gives its reset value.
const CONFIG: u32 = 0x44;
const WRITE: u32 = 1 << 24;
const BBPLL: u8 = 0x66;
const APLL: u8 = 0x6d;
/// `I2C_BBPLL_ENDIV5`, with `CLK_LL_BBPLL_ENDIV5_VAL_320M` and `CLK_LL_BBPLL_ENDIV5_VAL_480M`.
const ENDIV5: usize = 11;
const AT_320: u8 = 0x43;
const AT_480: u8 = 0xc3;

const PART: &str = "the radio and clock tuning bus";

#[derive(Clone, Debug, Default)]
pub(crate) struct Analog {
    word: u32,
    config: u32,
    bbpll: [Option<u8>; 16],
}

impl Analog {
    /// The frequency in MHz the CPU's PLL is set to, or `None` before software has set one.
    pub(crate) fn pll(&self) -> Option<u32> {
        match self.bbpll[ENDIV5] {
            Some(AT_320) => Some(320),
            Some(AT_480) => Some(480),
            _ => None,
        }
    }

    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        match offset {
            COMMAND => Some(self.word),
            CONFIG => Some(self.config),
            _ => None,
        }
    }

    pub(crate) fn write(&mut self, offset: u32, value: u32) -> Option<Result<(), Refused>> {
        match offset {
            COMMAND => Some(self.command(value)),
            CONFIG => {
                self.config = value;
                Some(Ok(()))
            }
            _ => None,
        }
    }

    fn command(&mut self, value: u32) -> Result<(), Refused> {
        let [block, register, data, _] = value.to_le_bytes();
        match block {
            BBPLL => {}
            APLL => return Err(Refused::Setting("the audio PLL (APLL)", "any use")),
            _ => return Err(Refused::Setting(PART, "a use of a block other than a PLL")),
        }
        let Some(kept) = self.bbpll.get_mut(usize::from(register)) else {
            return Err(Refused::Setting(PART, "this register of the CPU's PLL"));
        };
        if value & WRITE != 0 {
            *kept = Some(data);
            self.word = value;
            return Ok(());
        }
        let Some(data) = *kept else {
            let what = "a read of a PLL register no write has set";
            return Err(Refused::Setting(PART, what));
        };
        self.word = value & !0x00ff_0000 | u32::from(data) << 16;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pll_runs_at_what_its_divider_says() {
        let mut analog = Analog::default();
        assert_eq!(analog.pll(), None);
        let command = |word: u32| WRITE | word;
        analog.write(COMMAND, command(0x43_0b66)).unwrap().unwrap();
        assert_eq!(analog.pll(), Some(320));
        analog.write(COMMAND, command(0xc3_0b66)).unwrap().unwrap();
        assert_eq!(analog.pll(), Some(480));
        analog.write(COMMAND, 0x0b66).unwrap().unwrap();
        assert_eq!(analog.read(COMMAND).unwrap() >> 16 & 0xff, 0xc3);
        assert!(analog.write(COMMAND, 0x0366).unwrap().is_err());
        assert!(analog.write(COMMAND, command(0x026d)).unwrap().is_err());
        assert!(analog.write(0x14, 0).is_none());
    }
}
