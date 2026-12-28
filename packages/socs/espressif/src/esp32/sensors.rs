//! The chip's readings of itself on a chip with its radio: its temperature sensor, and its own
//! supply through ADC2's test input. The model runs neither, so a sketch that reads one ends the
//! run. The PHY uses the same registers, and what it reads changes nothing the model shows, so its
//! uses go on.
//!
//! The two differ in what they leave behind. In `libphy.a` and `librtc.a` of the Arduino-ESP32
//! 3.3.12 core:
//! - `txpwr_offset` reads the supply (`ram_phy_get_vdd33`) and then the temperature
//!   (`temprature_sens_read`, which `temperatureRead()` also calls), at most once after a restart,
//!   while the PHY starts and before it takes the sensor.
//! - `tsens_read_init` turns the sensor on with `TSENS_POWER_UP_FORCE` and `TSENS_POWER_UP`, and
//!   nothing in the PHY turns it off again. Each later reading (`tsens_code_read`) ends with
//!   `TSENS_POWER_UP` cleared and set, which is [`Sensors::held`].
//! - `temprature_sens_read` ends with `TSENS_POWER_UP_FORCE` cleared, before it returns what it
//!   read. So a store that clears it is a sketch's, but for the PHY's one.
//!
//! IDF v5.5.5, `components/soc/esp32/register/soc/sens_reg.h`.

use super::blocks::{Refused, part};

/// `SENS_SAR_SLAVE_ADDR3_REG`, which holds the sensor's result.
const RESULT: u32 = 0x3ff4_8844;
/// `SENS_SAR_TSENS_CTRL_REG`.
const CONTROL: u32 = 0x3ff4_884c;
/// `SENS_TSENS_CLK_DIV` as `temprature_sens_read` and the PHY both set it, to 2.
const CLK_DIV: u32 = 2 << 16;
const POWER_UP: u32 = 1 << 24;
const POWER_UP_FORCE: u32 = 1 << 25;
const DUMP_OUT: u32 = 1 << 26;

#[derive(Clone, Debug, Default)]
pub(crate) struct Sensors {
    control: u32,
    /// Whether a reading was made since `TSENS_POWER_UP_FORCE` last rose.
    read: bool,
    /// Whether the PHY has taken the temperature sensor for good.
    held: bool,
    /// Whether the PHY made its one reading of the supply, and the one of the temperature that
    /// follows it.
    supply: bool,
    temperature: bool,
}

impl Sensors {
    /// The word at `addr`, when it is one of the sensor's. The PHY reads 0.
    pub(crate) fn load(&self, addr: u32) -> Option<u32> {
        match addr {
            RESULT => Some(0),
            CONTROL => Some(self.control),
            _ => None,
        }
    }

    pub(crate) fn store(&mut self, addr: u32, value: u32) -> Option<Result<(), Refused>> {
        if addr != CONTROL {
            return None;
        }
        let rises = value & !self.control;
        let falls = self.control & !value;
        let forced = value & POWER_UP_FORCE != 0;
        let known = value & !(CLK_DIV | POWER_UP | POWER_UP_FORCE | DUMP_OUT) == 0;
        let mut own = known && (forced || rises & DUMP_OUT == 0);
        if rises & POWER_UP_FORCE != 0 {
            self.read = false;
        }
        self.held |= self.read && forced && rises & POWER_UP != 0;
        self.read |= rises & DUMP_OUT != 0;
        if falls & POWER_UP_FORCE != 0 {
            own &= self.supply && !self.temperature && !self.held;
            self.temperature = true;
        }
        self.control = value;
        Some(if own {
            Ok(())
        } else {
            Err(Refused::Setting(part(CONTROL), "a reading"))
        })
    }

    /// The program starts again on the PRO CPU, and with it what the PHY remembers. A reset of the
    /// CPU alone, as `esp_restart` makes one, leaves the sensor's register as it was.
    pub(crate) fn restart(&mut self) {
        *self = Sensors {
            control: self.control,
            ..Sensors::default()
        };
    }

    /// The peak detector reads ADC2 on its test input, with the RF powered when `rf`. Returns
    /// whether it is the PHY's one reading of the supply.
    pub(crate) fn reads_supply(&mut self, rf: bool) -> bool {
        let own = rf && !self.held && !self.supply;
        self.supply = true;
        own
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `temprature_sens_read` stores, one bit at a time.
    fn sketch(sensors: &mut Sensors) -> Result<(), Refused> {
        let on = sensors.control | CLK_DIV | POWER_UP_FORCE;
        for value in [
            sensors.control | CLK_DIV,
            on,
            on & !POWER_UP,
            on | POWER_UP,
            on | POWER_UP | DUMP_OUT,
            on | POWER_UP,
            on & !POWER_UP,
            CLK_DIV,
        ] {
            sensors.store(CONTROL, value).unwrap()?;
        }
        Ok(())
    }

    fn phy_takes_it(sensors: &mut Sensors) {
        let on = CLK_DIV | POWER_UP_FORCE;
        for value in [on, on | POWER_UP] {
            sensors.store(CONTROL, value).unwrap().unwrap();
        }
    }

    fn phy_reads(sensors: &mut Sensors) {
        let on = CLK_DIV | POWER_UP_FORCE | POWER_UP;
        for value in [on | DUMP_OUT, on, on & !POWER_UP, on] {
            sensors.store(CONTROL, value).unwrap().unwrap();
        }
    }

    #[test]
    fn the_phy_reads_on_and_a_sketch_is_refused_after_it() {
        let mut sensors = Sensors::default();
        assert!(sensors.reads_supply(true));
        sketch(&mut sensors).unwrap();
        phy_takes_it(&mut sensors);
        for _ in 0..3 {
            phy_reads(&mut sensors);
        }
        phy_takes_it(&mut sensors);
        phy_reads(&mut sensors);
        assert!(!sensors.reads_supply(true), "a sketch's");
        let refused = sketch(&mut sensors).unwrap_err().to_string();
        assert!(refused.contains("the temperature sensor"), "{refused}");
    }

    #[test]
    fn the_phy_reads_again_after_a_restart_of_the_cpu() {
        let mut sensors = Sensors::default();
        for _ in 0..2 {
            assert!(sensors.reads_supply(true));
            sketch(&mut sensors).unwrap();
            phy_takes_it(&mut sensors);
            phy_reads(&mut sensors);
            assert!(sketch(&mut sensors.clone()).is_err());
            sensors.restart();
        }
    }

    /// With the RF's calibration in its flash the PHY makes neither of its two first readings.
    #[test]
    fn a_sketch_is_refused_after_a_phy_that_started_from_its_stored_calibration() {
        let mut sensors = Sensors::default();
        phy_takes_it(&mut sensors);
        phy_reads(&mut sensors);
        assert!(!sensors.reads_supply(true));
        assert!(sketch(&mut sensors).is_err());
    }

    #[test]
    fn a_sketch_is_refused_before_the_phy_starts() {
        assert!(sketch(&mut Sensors::default()).is_err());
        assert!(!Sensors::default().reads_supply(false));
    }

    /// The sequence sketches carry themselves divides the clock by 10.
    #[test]
    fn a_sketch_that_sets_the_registers_itself_is_refused() {
        let mut sensors = Sensors::default();
        phy_takes_it(&mut sensors);
        phy_reads(&mut sensors);
        let value = 10 << 16 | POWER_UP_FORCE | POWER_UP;
        assert!(sensors.store(CONTROL, value).unwrap().is_err());
        assert!(sensors.store(RESULT, 0).is_none(), "nothing keeps it");
    }
}
