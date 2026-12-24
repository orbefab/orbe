//! The parts of the chip by address, so a register no model keeps ends the run with the name of
//! the part a sketch reached for.
//!
//! The addresses are IDF v5.5.5's, `components/soc/esp32/register/soc/reg_base.h`.

use std::fmt;

/// Something the chip does that the model does not, which ends the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A register that no model keeps, at this address in this part of the chip.
    Register(&'static str, u32),
    /// A part of the chip, and what it was set to do.
    Setting(&'static str, &'static str),
    /// A store that takes this pad away from the flash.
    FlashPin(u8),
    /// A store that takes this pad, the flash's HOLD, away from a flash read on fewer than four
    /// data lines.
    FlashHold(u8),
    /// A start with this strapping pad at the level its pull does not give it, which has the ROM
    /// wait for a download on GPIO0, and the flash on 1.8 V on GPIO12.
    Strap(u8),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Register(part, address) => {
                write!(f, "register {address:#010x} of {part} is not simulated")
            }
            Refused::Setting(part, what) => write!(f, "{part}: {what} is not simulated"),
            Refused::FlashPin(pad) => write!(
                f,
                "GPIO{pad} was given another use, but the flash the sketch runs from uses it"
            ),
            Refused::FlashHold(pad) => write!(
                f,
                "GPIO{pad}, the flash's HOLD pin, was given another use, and whether the flash \
                 still answers is not simulated"
            ),
            Refused::Strap(pad) => {
                let level = if *pad == 0 { "low" } else { "high" };
                write!(f, "GPIO{pad} was {level} as the chip came out of reset")
            }
        }
    }
}

/// Each part from the address it starts at, which runs to the next one's.
const PARTS: &[(u32, &str)] = &[
    (0x3ff0_0000, "the system registers (DPORT)"),
    (0x3ff0_00d4, "Bluetooth"),
    (0x3ff0_00dc, "the system registers (DPORT)"),
    (0x3ff0_1000, "the AES accelerator"),
    (0x3ff0_2000, "the RSA accelerator"),
    (0x3ff0_3000, "the SHA accelerator"),
    (0x3ff0_4000, "the secure boot block"),
    (0x3ff0_5000, "the system registers (DPORT)"),
    (0x3ff1_0000, "the flash map"),
    (0x3ff1_4000, "the system registers (DPORT)"),
    (0x3ff4_0000, "UART0"),
    (0x3ff4_1000, "an unnamed part"),
    (0x3ff4_2000, "SPI1, the flash controller"),
    (0x3ff4_3000, "SPI0, the flash cache's controller"),
    (0x3ff4_4000, "GPIO"),
    (0x3ff4_4f00, "the sigma-delta outputs (GPIO_SD)"),
    (0x3ff4_5000, "the radio (Wi-Fi or Bluetooth)"),
    (0x3ff4_7000, "the FRC timers"),
    (0x3ff4_8000, "the RTC controller (RTC_CNTL)"),
    (0x3ff4_8004, "the sleep timer (RTC_CNTL)"),
    (0x3ff4_800c, "the RTC controller (RTC_CNTL)"),
    (0x3ff4_802c, "the sleep settings (RTC_CNTL)"),
    (0x3ff4_8030, "the RTC controller (RTC_CNTL)"),
    (0x3ff4_8400, "the RTC pins (RTC_IO)"),
    (0x3ff4_8490, "the touch pads"),
    (0x3ff4_8494, "the RTC pins (RTC_IO)"),
    (0x3ff4_84b4, "the touch pads"),
    (0x3ff4_84bc, "the wake from sleep by a pin (RTC_IO)"),
    (0x3ff4_84c0, "the RTC pins (RTC_IO)"),
    (0x3ff4_8800, "the ADC (SENS)"),
    (0x3ff4_884c, "the temperature sensor (SENS)"),
    (0x3ff4_8850, "the ADC (SENS)"),
    (0x3ff4_8858, "the touch pads"),
    (0x3ff4_8890, "the ADC (SENS)"),
    (0x3ff4_8898, "the DAC"),
    (0x3ff4_88a0, "the ADC (SENS)"),
    (0x3ff4_8c00, "the ULP's I2C controller"),
    (0x3ff4_9000, "the pin functions (IO_MUX)"),
    (0x3ff4_a000, "an unnamed part"),
    (0x3ff4_b000, "the SDIO slave"),
    (0x3ff4_c000, "UHCI1, the UART DMA"),
    (0x3ff4_d000, "an unnamed part"),
    (0x3ff4_e000, "the radio and clock tuning bus"),
    (0x3ff4_f000, "I2S0"),
    (0x3ff5_0000, "UART1"),
    (0x3ff5_1000, "Bluetooth"),
    (0x3ff5_3000, "I2C0"),
    (0x3ff5_4000, "UHCI0, the UART DMA"),
    (0x3ff5_5000, "the SDIO slave"),
    (0x3ff5_6000, "the RMT"),
    (0x3ff5_7000, "the pulse counter (PCNT)"),
    (0x3ff5_8000, "the SDIO slave"),
    (0x3ff5_9000, "the LED PWM (LEDC)"),
    (0x3ff5_a000, "the eFuses"),
    (0x3ff5_b000, "the flash encryption block"),
    (0x3ff5_c000, "the radio (Wi-Fi or Bluetooth)"),
    (0x3ff5_e000, "motor PWM 0 (MCPWM0)"),
    (0x3ff5_f000, "timer group 0"),
    (0x3ff6_0000, "timer group 1"),
    (0x3ff6_1000, "the RTC memory's data bus window"),
    (0x3ff6_4000, "SPI2 (HSPI)"),
    (0x3ff6_5000, "SPI3 (VSPI)"),
    (0x3ff6_6000, "the APB controller (SYSCON)"),
    (
        0x3ff6_6010,
        "the ADC's continuous mode, which runs through I2S0 (SYSCON)",
    ),
    (0x3ff6_603c, "the APB controller (SYSCON)"),
    (0x3ff6_7000, "I2C1"),
    (0x3ff6_8000, "the SD card host (SDMMC)"),
    (0x3ff6_9000, "the Ethernet MAC"),
    (0x3ff6_b000, "CAN (TWAI)"),
    (0x3ff6_c000, "motor PWM 1 (MCPWM1)"),
    (0x3ff6_d000, "I2S1"),
    (0x3ff6_e000, "UART2"),
    (0x3ff6_f000, "an unnamed part"),
    (0x3ff7_1000, "Bluetooth"),
    (0x3ff7_3000, "Wi-Fi"),
    (0x3ff7_5000, "the radio (Wi-Fi or Bluetooth)"),
];

/// The registers' data bus addresses.
pub(crate) const REGISTERS: std::ops::Range<u32> = 0x3ff0_0000..0x3ff8_0000;
/// The AHB bus's window onto the peripherals from [`AHB_AT`] on. ESP32 TRM v5.5, 1.3.5.
const AHB: std::ops::Range<u32> = 0x6000_0000..0x6004_0000;
const AHB_AT: u32 = 0x3ff4_0000;

/// The register address `addr` names through either window. RTC fast memory's and the ROM's data
/// windows lie past the registers.
#[inline]
pub(crate) fn register(addr: u32) -> Option<u32> {
    if REGISTERS.contains(&addr) {
        Some(addr)
    } else if AHB.contains(&addr) {
        Some(addr - AHB.start + AHB_AT)
    } else {
        None
    }
}

/// The part of the chip a register belongs to.
pub(crate) fn part(address: u32) -> &'static str {
    let next = PARTS.partition_point(|&(start, _)| start <= address);
    PARTS[next.max(1) - 1].1
}

/// The refusal of a register no model keeps.
pub(crate) fn unkept(address: u32) -> Refused {
    Refused::Register(part(address), address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_register_names_its_part() {
        assert!(PARTS.is_sorted_by_key(|&(start, _)| start));
        let named = |address| unkept(address).to_string();
        assert_eq!(
            named(0x3ff5_9000),
            "register 0x3ff59000 of the LED PWM (LEDC) is not simulated"
        );
        assert!(unkept(0x3ff4_8858).to_string().contains("touch"));
        assert!(named(0x3ff4_889c).contains("the DAC"));
        assert!(named(0x3ff0_0000).contains("DPORT"));
        // `DPORT_BT_LPCK_DIV_FRAC_REG`, and GPIO32's and GPIO33's touch pads.
        assert!(named(0x3ff0_00d8).contains("Bluetooth"));
        assert!(named(0x3ff4_84b4).contains("touch"));
        assert!(named(0x3ff4_84b8).contains("touch"));
        assert!(named(0x3ff7_ffff).contains("radio"));
    }

    #[test]
    fn the_ahb_window_shows_the_same_registers() {
        assert_eq!(register(0x6000_0000), Some(0x3ff4_0000));
        assert_eq!(register(0x6003_5144), Some(0x3ff7_5144));
        assert_eq!(register(0x3ff8_0000), None);
        assert_eq!(register(0x6004_0000), None);
    }
}
