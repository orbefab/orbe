//! DPORT, the classic chip's system registers. Here: the APP CPU's reset, clock and stall.
//!
//! The APP CPU leaves reset when `APPCPU_RESETTING` falls, and runs while its clock is on and
//! neither `APPCPU_RUNSTALL` nor the RTC's stall fields hold it. Once it has run, a store that
//! gates its clock is refused, since no source says what a gated core keeps.
//!
//! IDF v5.5.5, `components/soc/esp32/register/soc/dport_reg.h`.

use super::blocks::Refused;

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
}
