//! The internal bus to the analog blocks, on which a sketch reaches the CPU's PLL.
//!
//! `rom_i2c_writeReg` stores the block's address, the register, the data and the write bit in one
//! word, and `rom_i2c_readReg` the same without data and reads it back from the word. Bit 25 is
//! busy, which the model never is. The model keeps the CPU PLL's block, and reads its frequency
//! off `I2C_BBPLL_ENDIV5`. It refuses the audio PLL and every other block.
//!
//! On a chip with its radio the PHY uses four more such words, one for each host of the bus, to
//! reach the blocks of the RF. Each keeps the bytes written, reads 0 for one never written and
//! changes nothing else, since the model's RF is its channel and its power. So a PHY that polls the
//! RF's PLL for its lock gives up after its last try and goes on. That is a guess.
//!
//! IDF v5.5.5, `components/esp_rom/patches/esp_rom_regi2c_esp32.c`,
//! `components/soc/esp32/include/soc/regi2c_{bbpll,apll,defs}.h`, and
//! `components/hal/esp32/include/hal/clk_tree_ll.h`.

use std::collections::BTreeMap;

use super::blocks::Refused;

pub(crate) const BASE: u32 = 0x3ff4_e000;

/// The words of hosts 0 to 3, which the PHY uses.
const HOSTS: std::ops::Range<u32> = 0x00..0x10;
const COMMAND: u32 = 0x10;
/// `ANA_CONFIG_REG`, which opens the way to each block. IDF sets its whole field first, and no
/// source gives its reset value.
const CONFIG: u32 = 0x44;
const WRITE: u32 = 1 << 24;
const DATA: u32 = 0xff << 16;
const BBPLL: u8 = 0x66;
const APLL: u8 = 0x6d;
/// `I2C_BBPLL_ENDIV5`, with `CLK_LL_BBPLL_ENDIV5_VAL_320M` and `CLK_LL_BBPLL_ENDIV5_VAL_480M`.
const ENDIV5: usize = 11;
const AT_320: u8 = 0x43;
const AT_480: u8 = 0xc3;
/// The bit of the divider's byte that the PHY clears and sets while the CPU runs off the PLL. No
/// source says what it does. That the rate stays is a guess, from the sketch's 240 MHz after it.
const TUNES: u8 = 1;

const PART: &str = "the radio and clock tuning bus";
/// IDF tunes the audio PLL through host 3, one of the PHY's.
const APLL_USE: Refused = Refused::Setting("the audio PLL (APLL)", "any use");

#[derive(Clone, Debug, Default)]
pub(crate) struct Analog {
    word: u32,
    config: u32,
    bbpll: [Option<u8>; 16],
    /// On a chip with its radio, what the hosts' words read and each byte written, by host, block
    /// and register.
    rf: Option<Box<Rf>>,
}

#[derive(Clone, Debug, Default)]
struct Rf {
    words: [u32; 4],
    bytes: BTreeMap<[u8; 3], u8>,
}

impl Analog {
    /// The bus as it resets, on a chip with its radio when `radio`.
    pub(crate) fn new(radio: bool) -> Analog {
        Analog {
            rf: radio.then(Box::default),
            ..Analog::default()
        }
    }

    /// The frequency in MHz the CPU's PLL is set to, or `None` before software has set one.
    pub(crate) fn pll(&self) -> Option<u32> {
        match self.bbpll[ENDIV5].map(|byte| byte | TUNES) {
            Some(AT_320) => Some(320),
            Some(AT_480) => Some(480),
            _ => None,
        }
    }

    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        match offset {
            _ if HOSTS.contains(&offset) => {
                let rf = self.rf.as_ref()?;
                Some(rf.words[(offset / 4) as usize])
            }
            COMMAND => Some(self.word),
            CONFIG => Some(self.config),
            _ => None,
        }
    }

    pub(crate) fn write(&mut self, offset: u32, value: u32) -> Option<Result<(), Refused>> {
        match offset {
            _ if HOSTS.contains(&offset) => {
                let rf = self.rf.as_mut()?;
                let host = (offset / 4) as u8;
                let [block, register, data, _] = value.to_le_bytes();
                if block == APLL {
                    return Some(Err(APLL_USE));
                }
                let kept = rf.bytes.entry([host, block, register]).or_default();
                if value & WRITE != 0 {
                    *kept = data;
                }
                rf.words[usize::from(host)] = value & !DATA | u32::from(*kept) << 16;
                Some(Ok(()))
            }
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
            APLL => return Err(APLL_USE),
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
        self.word = value & !DATA | u32::from(data) << 16;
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
        assert!(analog.write(0x4, 0).is_none(), "a chip with no radio");
    }

    #[test]
    fn each_host_of_a_chip_with_its_radio_keeps_its_own_bytes() {
        let mut analog = Analog::new(true);
        analog.write(0x4, WRITE | 0x5a_0762).unwrap().unwrap();
        analog.write(0x4, 0x0762).unwrap().unwrap();
        assert_eq!(analog.read(0x4), Some(0x5a_0762));
        analog.write(0x8, 0x0762).unwrap().unwrap();
        assert_eq!(analog.read(0x8), Some(0x0762));
        analog.write(COMMAND, WRITE | 0xc2_0b66).unwrap().unwrap();
        assert_eq!(analog.pll(), Some(480));
        assert_eq!(analog.write(0xc, 0x026d), Some(Err(APLL_USE)));
    }
}
