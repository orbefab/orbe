//! RTC_CNTL, the RTC controller: resets, their causes, and the RTC's stall of each CPU.
//!
//! A CPU stalls while its two fields read `0x86` together: 2 in `RTC_CNTL_OPTIONS0_REG` and
//! `0x21` in `RTC_CNTL_SW_CPU_STALL_REG`. The reset bits of `RTC_CNTL_OPTIONS0_REG` act when
//! they are written and read 0.
//!
//! IDF v5.5.5, `components/soc/esp32/register/soc/rtc_cntl_reg.h` and
//! `components/esp_rom/esp32/include/esp32/rom/rtc.h`.

use super::blocks::Refused;
use crate::s3::CoreId;

pub(crate) const BASE: u32 = 0x3ff4_8000;

const OPTIONS0: u32 = 0x00;
const RESET_STATE: u32 = 0x34;
const SW_CPU_STALL: u32 = 0xac;

const OPTIONS0_RESET: u32 = 0x1c49_2000;
const SW_SYS_RST: u32 = 1 << 31;
const SW_PROCPU_RST: u32 = 1 << 5;
const SW_APPCPU_RST: u32 = 1 << 4;
/// `RTC_CNTL_PROCPU_STAT_VECTOR_SEL` and `RTC_CNTL_APPCPU_STAT_VECTOR_SEL`, set at reset. The
/// model starts both CPUs at the ROM's vector, which is what they pick.
const STAT_VECTOR_SEL: u32 = 0x3 << 12;

/// Why a CPU last left reset, as the ROM prints it after `rst:`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ResetCause {
    PowerOn = 1,
    /// `RTC_CNTL_SW_SYS_RST`.
    Software = 3,
    /// A stage of timer group 0's watchdog that resets the system.
    Timer0Watchdog = 7,
    /// The same of timer group 1's.
    Timer1Watchdog = 8,
    /// A stage of the RTC watchdog that resets the system.
    RtcWatchdog = 9,
    /// A stage of a timer group's watchdog that resets one CPU: group 0's the PRO CPU, and group
    /// 1's the APP CPU.
    TimerWatchdogCpu = 11,
    /// `RTC_CNTL_SW_PROCPU_RST` or `RTC_CNTL_SW_APPCPU_RST`, as `ESP.restart()` uses them.
    SoftwareCpu = 12,
    /// A stage of the RTC watchdog that resets a CPU.
    RtcWatchdogCpu = 13,
    /// The PRO CPU reset the APP CPU through DPORT.
    AppCpu = 14,
    /// A stage of the RTC watchdog that resets the RTC domain with everything else.
    RtcWatchdogRtc = 16,
}

/// What a store to RTC_CNTL asks of the cores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Steer {
    pub(crate) system: bool,
    /// The PRO CPU's reset, then the APP CPU's.
    pub(crate) cpu: [bool; 2],
    /// A stall field changed.
    pub(crate) hold: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Rtc {
    options0: u32,
    sw_cpu_stall: u32,
    causes: [ResetCause; 2],
}

impl Rtc {
    pub(crate) fn new() -> Rtc {
        Rtc {
            options0: OPTIONS0_RESET,
            sw_cpu_stall: 0,
            causes: [ResetCause::PowerOn; 2],
        }
    }

    pub(crate) fn note_reset(&mut self, id: CoreId, cause: ResetCause) {
        self.causes[id as usize] = cause;
    }

    pub(crate) fn stalled(&self, id: CoreId) -> bool {
        let (low, high) = match id {
            CoreId::Pro => (2, 26),
            CoreId::App => (0, 20),
        };
        (self.options0 >> low) & 0x3 == 0x2 && (self.sw_cpu_stall >> high) & 0x3f == 0x21
    }

    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            OPTIONS0 => self.options0,
            RESET_STATE => STAT_VECTOR_SEL | (self.causes[1] as u32) << 6 | self.causes[0] as u32,
            SW_CPU_STALL => self.sw_cpu_stall,
            _ => return None,
        })
    }

    pub(crate) fn write(&mut self, offset: u32, value: u32) -> Option<Result<Steer, Refused>> {
        let before = [CoreId::Pro, CoreId::App].map(|id| self.stalled(id));
        let mut steer = Steer::default();
        match offset {
            OPTIONS0 => {
                steer.system = value & SW_SYS_RST != 0;
                steer.cpu = [SW_PROCPU_RST, SW_APPCPU_RST].map(|bit| value & bit != 0);
                self.options0 = value & !(SW_SYS_RST | SW_PROCPU_RST | SW_APPCPU_RST);
            }
            RESET_STATE if value & STAT_VECTOR_SEL != STAT_VECTOR_SEL => {
                return Some(Err(Refused::Setting(
                    "the RTC controller",
                    "a reset vector in RTC memory",
                )));
            }
            RESET_STATE => {}
            SW_CPU_STALL => self.sw_cpu_stall = value,
            _ => return None,
        }
        steer.hold = before != [CoreId::Pro, CoreId::App].map(|id| self.stalled(id));
        Some(Ok(steer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cpu_stalls_on_its_own_two_fields() {
        let mut rtc = Rtc::new();
        rtc.write(OPTIONS0, OPTIONS0_RESET | 2 << 2)
            .unwrap()
            .unwrap();
        assert!(!rtc.stalled(CoreId::Pro), "one field alone");
        let steer = rtc.write(SW_CPU_STALL, 0x21 << 26).unwrap().unwrap();
        assert!(steer.hold && rtc.stalled(CoreId::Pro));
        assert!(!rtc.stalled(CoreId::App));
        rtc.write(OPTIONS0, OPTIONS0_RESET | 2).unwrap().unwrap();
        rtc.write(SW_CPU_STALL, 0x21 << 20).unwrap().unwrap();
        assert!(rtc.stalled(CoreId::App) && !rtc.stalled(CoreId::Pro));
    }

    #[test]
    fn a_reset_bit_acts_once_and_reads_0() {
        let mut rtc = Rtc::new();
        let steer = rtc.write(OPTIONS0, OPTIONS0_RESET | SW_APPCPU_RST);
        assert_eq!(steer.unwrap().unwrap().cpu, [false, true]);
        assert_eq!(rtc.read(OPTIONS0), Some(OPTIONS0_RESET));
        assert_eq!(rtc.read(RESET_STATE), Some(0x3041), "power-on");
        rtc.note_reset(CoreId::Pro, ResetCause::SoftwareCpu);
        assert_eq!(rtc.read(RESET_STATE), Some(0x304c));
    }
}
