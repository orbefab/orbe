//! ADC1 and ADC2 as `analogRead` uses them: the RTC controllers in SENS, one conversion a start.
//!
//! IDF v5.5.5's `adc_oneshot_read` (`components/hal/adc_oneshot_hal.c`,
//! `components/hal/esp32/include/hal/adc_ll.h`) sets the clock divider to 1, the data inverted,
//! the pad's attenuation, the width, the pad as the only bit of `SARn_EN_PAD` and the RTC
//! controller under software. It then clears and sets `MEASn_START_SAR` and polls `MEASn_DONE_SAR`
//! before it reads `MEASn_DATA_SAR`. Any other setting that changes a conversion is refused at the
//! start it would change, and so is a change of one while it converts.
//!
//! A start samples the pad at its tick, and the caller gives its voltage. The conversion takes the
//! cycles of `RTC_FAST_CLK` that IDF's page on the ULP's `ADC` instruction gives for the same
//! controller, `23 + max(1, SAR_AMP_WAIT1) + max(1, SAR_AMP_WAIT2) + max(1, SAR_AMP_WAIT3) +
//! SARn_SAMPLE_CYCLE + SARn_SAMPLE_BIT` (`docs/en/api-reference/system/ulp_instruction_set.rst`).
//!
//! # The code for a voltage
//!
//! IDF turns a 12-bit code into a voltage with a line, and above code 2880 at 11 dB with a table
//! Espressif measured, since the converter bends there
//! (`components/esp_adc/esp32/adc_cali_line_fitting.c`). Both hang on the chip's reference
//! voltage, which its eFuse holds. The model gives a voltage the code that this maps back to it,
//! so a calibrated reading is right to a step.
//!
//! The line meets code 0 at 63 to 142 mV. A voltage under it reads 0. A real converter is outside
//! its effective range there, below 100 or 150 mV (ESP32 datasheet v5.3, table 4-4), and no source
//! gives its codes. The same holds near the top at 0, 2.5 and 6 dB, where the model keeps to the
//! line. A real chip also differs from the line by up to 60 mV, its reference by up to 6% from
//! the nominal one, and its readings from each other by noise. The model has none of the three.

use super::blocks::{self, Refused};
use super::efuse::VREF_MV;
use crate::s3::{TICK_HZ, Tick};

pub(crate) const BASE: u32 = 0x3ff4_8800;
/// `SYSCON_SARADC_CTRL_REG`, with `SARADC_SAR2_MUX`, which takes ADC2 from the radio.
pub(crate) const SARADC_CTRL: u32 = 0x3ff6_6010;
const SAR2_MUX: u32 = 1 << 2;

const READ_CTRL: [u32; 2] = [0x00, 0x90];
const MEAS_WAIT1: u32 = 0x08;
const MEAS_WAIT2: u32 = 0x0c;
const MEAS_CTRL: u32 = 0x10;
const START_FORCE: u32 = 0x2c;
const ATTEN: [u32; 2] = [0x34, 0x38];
/// `SENS_SAR_SLAVE_ADDR1_REG`, for its `MEAS_STATUS`.
const STATUS: u32 = 0x3c;
const MEAS_START: [u32; 2] = [0x54, 0x94];
/// `SENS_SAR_TOUCH_CTRL1_REG`, for the two bits that take the Hall sensor from the ULP.
const TOUCH_CTRL1: u32 = 0x58;
const MEAS_CTRL2: u32 = 0xa0;

/// Each register the model keeps with its reset value, `soc/esp32/register/soc/sens_reg.h`.
const RESET: [(u32, u32); 12] = [
    (READ_CTRL[0], 0x0007_0902),
    (MEAS_WAIT1, 0x000a_000a),
    (MEAS_WAIT2, 0x0020_000a),
    (MEAS_CTRL, 0x0707_338f),
    (START_FORCE, 0xf),
    (ATTEN[0], 0xffff_ffff),
    (ATTEN[1], 0xffff_ffff),
    (MEAS_START[0], 0),
    (TOUCH_CTRL1, 0x0204_1000),
    (READ_CTRL[1], 0x0007_0902),
    (MEAS_START[1], 0),
    (MEAS_CTRL2, 0x3),
];

/// `SARn_DATA_INV`, `SARn_DIG_FORCE` and `SAR2_PWDET_FORCE`.
const DATA_INV: [u32; 2] = [1 << 28, 1 << 29];
const DIG_FORCE: [u32; 2] = [1 << 27, 1 << 28];
const PWDET_FORCE: [u32; 2] = [0, 1 << 27];
const SAMPLE_NUM: u32 = 0xff << 19;
const FORCE_XPD_SAR: u32 = 0x3 << 18;
/// The ULP's two start bits, `SAR1_STOP`, `SAR2_STOP`, `SAR2_PWDET_EN` and `SAR2_EN_TEST`, which
/// connects ADC2 to the chip's own supply or its reference voltage.
const ULP_START: u32 = 0x3 << 8;
const STOPS: [u32; 2] = [1 << 23, 1 << 22 | 1 << 24];
const EN_TEST: u32 = 1 << 4;
/// The refusal of a reading of ADC2's test input. The bootloader connects it too, for noise to seed
/// the random numbers with, and reads nothing.
pub(crate) const TEST: Refused = Refused::Setting(
    "the ADC (SENS)",
    "a reading of the chip's own supply or reference voltage",
);
const EN_PAD_FORCE: u32 = 1 << 31;
const EN_PAD_SHIFT: u32 = 19;
const MEAS_START_FORCE: u32 = 1 << 18;
const START_SAR: u32 = 1 << 17;
const DONE: u32 = 1 << 16;
const DATA: u32 = 0xffff;
const HALL_FORCES: u32 = 0x3 << 26;
/// `SAR1_DAC_XPD_FSM`.
const DAC_XPD: u32 = 0xf;

/// The GPIO of each channel, `soc/esp32/include/soc/adc_channel.h`.
pub(crate) const CHANNELS: [&[u8]; 2] = [
    &[36, 37, 38, 39, 32, 33, 34, 35],
    &[4, 0, 2, 15, 13, 12, 14, 27, 25, 26],
];

/// `ADC_12_BIT_RES`.
const CODES: u32 = 4096;
/// Each unit's slope and offset by attenuation, `adc1_vref_atten_scale` and its fellows.
const SCALE: [[u32; 4]; 2] = [
    [57_431, 76_236, 105_481, 196_602],
    [57_236, 76_175, 105_678, 197_170],
];
const OFFSET: [[u32; 4]; 2] = [[75, 78, 107, 142], [63, 66, 89, 128]];
/// `LUT_LOW_THRESH` and `LUT_ADC_STEP_SIZE`, the first code of the table and its step. Over the
/// first step the line passes into the table.
const BEND: u32 = 2880;
const STEP: u32 = 64;
/// Each unit's voltages at 11 dB for a reference of 1000 mV and one of 1200 mV, `lut_adc1_low`
/// and its fellows.
const BENT: [[[u16; 20]; 2]; 2] = [
    [
        [
            2240, 2297, 2352, 2405, 2457, 2512, 2564, 2616, 2664, 2709, 2754, 2795, 2832, 2868,
            2903, 2937, 2969, 3000, 3030, 3060,
        ],
        [
            2667, 2706, 2745, 2780, 2813, 2844, 2873, 2901, 2928, 2956, 2982, 3006, 3032, 3059,
            3084, 3110, 3135, 3160, 3184, 3209,
        ],
    ],
    [
        [
            2238, 2293, 2347, 2399, 2451, 2507, 2561, 2613, 2662, 2710, 2754, 2792, 2831, 2869,
            2904, 2937, 2968, 2999, 3029, 3059,
        ],
        [
            2657, 2698, 2738, 2774, 2807, 2838, 2867, 2894, 2921, 2946, 2971, 2996, 3020, 3043,
            3067, 3092, 3116, 3139, 3162, 3185,
        ],
    ],
];

/// The voltage in mV that reads `code` on `unit` at attenuation `atten`.
fn millivolts(unit: usize, atten: usize, code: u32) -> f64 {
    let slope = VREF_MV * SCALE[unit][atten] / CODES;
    let line = f64::from(slope * code) / 65_536.0 + f64::from(OFFSET[unit][atten]);
    if atten != 3 || code < BEND {
        return line;
    }
    let (at, past) = ((code - BEND) / STEP, f64::from((code - BEND) % STEP));
    let past = past / f64::from(STEP);
    let share = f64::from(VREF_MV - 1000) / 200.0;
    let point = |at: u32| {
        let [low, high] = BENT[unit].map(|row| f64::from(row[at as usize]));
        low + (high - low) * share
    };
    let bent = point(at) + (point(at + 1) - point(at)) * past;
    if code < BEND + STEP {
        line + (bent - line) * past
    } else {
        bent
    }
}

/// The 12-bit code nearest to `volts`.
fn code(unit: usize, atten: usize, volts: f64) -> u32 {
    let wanted = volts * 1000.0;
    let (mut low, mut high) = (0, CODES - 1);
    while high - low > 1 {
        let middle = u32::midpoint(low, high);
        if millivolts(unit, atten, middle) <= wanted {
            low = middle;
        } else {
            high = middle;
        }
    }
    let half = (millivolts(unit, atten, low) + millivolts(unit, atten, high)) / 2.0;
    if wanted < half { low } else { high }
}

#[derive(Clone, Copy, Debug)]
struct Conversion {
    start: Tick,
    end: Tick,
    channel: usize,
    atten: usize,
    /// `SARn_SAMPLE_BIT`, 0 for 9 bits and 3 for 12.
    width: u32,
    /// The result, once the caller gave the pad's voltage.
    data: Option<u32>,
}

#[derive(Clone, Debug)]
pub(crate) struct Adc {
    words: [u32; RESET.len()],
    /// Each unit's last conversion.
    last: [Option<Conversion>; 2],
}

/// What a start needs from the rest of the chip.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Around {
    /// `RTC_FAST_CLK`'s rate as ticks of one cycle.
    pub(crate) cycle: (u64, u64),
    /// `SYSCON_SARADC_CTRL_REG`.
    pub(crate) syscon: u32,
    /// The pads with a net.
    pub(crate) nets: u64,
}

fn index(offset: u32) -> Option<usize> {
    RESET.iter().position(|&(at, _)| at == offset)
}

impl Adc {
    pub(crate) fn new() -> Adc {
        Adc {
            words: RESET.map(|(_, reset)| reset),
            last: [None; 2],
        }
    }

    fn word(&self, offset: u32) -> u32 {
        self.words[index(offset).expect("a kept register")]
    }

    /// Whether ADC2 is on its test input.
    pub(crate) fn on_test_input(&self) -> bool {
        self.word(START_FORCE) & EN_TEST != 0
    }

    fn converts(&self, unit: usize, now: Tick) -> bool {
        self.last[unit].is_some_and(|last| now < last.end)
    }

    pub(crate) fn read(&self, now: Tick, offset: u32) -> Option<u32> {
        if offset == STATUS {
            // IDF waits for 0 before a start. No source says what else it reads.
            return Some(u32::from(self.converts(0, now)) << 22);
        }
        let word = self.words[index(offset)?];
        let Some(unit) = MEAS_START.iter().position(|&at| at == offset) else {
            return Some(word);
        };
        let done = self.last[unit].filter(|last| last.end <= now);
        let data = done.map_or(0, |last| {
            DONE | last.data.expect("a voltage before a conversion ends")
        });
        Some(word | data)
    }

    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
        around: &Around,
    ) -> Option<Result<(), Refused>> {
        let at = index(offset)?;
        let refused = |what| Some(Err(Refused::Setting(blocks::part(BASE + offset), what)));
        let unit = MEAS_START.iter().position(|&at| at == offset);
        let value = match unit {
            Some(_) => value & !(DONE | DATA),
            None => value,
        };
        let before = std::mem::replace(&mut self.words[at], value);
        let changed = before ^ value;
        if offset == START_FORCE && value & ULP_START != 0 {
            return refused("the ULP coprocessor");
        }
        if offset == TOUCH_CTRL1 && changed & !HALL_FORCES != 0 {
            return refused("a touch sensor");
        }
        let of_unit = |unit: usize| {
            let others = [READ_CTRL, ATTEN, MEAS_START].map(|pair| pair[1 - unit]);
            !others.contains(&offset)
        };
        if changed != 0
            && [0, 1]
                .into_iter()
                .any(|unit| of_unit(unit) && self.converts(unit, now))
        {
            return refused("a change of its settings during a conversion");
        }
        if let Some(unit) = unit
            && value & !before & START_SAR != 0
        {
            match self.start(unit, now, around) {
                Ok(conversion) => self.last[unit] = Some(conversion),
                Err(what) => return refused(what),
            }
        }
        Some(Ok(()))
    }

    fn start(&self, unit: usize, now: Tick, around: &Around) -> Result<Conversion, &'static str> {
        let start = self.word(MEAS_START[unit]);
        let read = self.word(READ_CTRL[unit]);
        let force = self.word(START_FORCE);
        let wait2 = self.word(MEAS_WAIT2);
        let width = read >> 16 & 0x3;
        let channel = (start >> EN_PAD_SHIFT & 0xfff).trailing_zeros() as usize;
        let refuse = [
            (
                start & EN_PAD_FORCE == 0 || start & MEAS_START_FORCE == 0,
                "a conversion for the ULP coprocessor",
            ),
            (
                (start >> EN_PAD_SHIFT & 0xfff).count_ones() != 1,
                "a conversion of no pin or of more than one",
            ),
            (channel >= CHANNELS[unit].len(), "a channel with no pin"),
            (
                unit == 1 && force & EN_TEST != 0,
                "a conversion of the reference voltage",
            ),
            (
                read & DIG_FORCE[unit] != 0,
                "a conversion for the digital controller",
            ),
            (
                unit == 1 && (read & PWDET_FORCE[1] != 0 || around.syscon & SAR2_MUX == 0),
                "a conversion of ADC2 while the radio has it",
            ),
            (force & STOPS[unit] != 0, "a stopped conversion"),
            (
                wait2 & FORCE_XPD_SAR != FORCE_XPD_SAR,
                "a use with its power off",
            ),
            (read & 0xff != 1, "a clock divider other than 1"),
            (read & SAMPLE_NUM != 0, "a conversion of several samples"),
            (read & DATA_INV[unit] == 0, "data that is not inverted"),
            (force >> (2 * unit) & 0x3 != width, "two widths at once"),
            (
                unit == 0 && self.word(MEAS_CTRL2) & DAC_XPD != 0,
                "the DAC at work with a conversion",
            ),
        ];
        if let Some(&(_, what)) = refuse.iter().find(|&&(refused, _)| refused) {
            return Err(what);
        }
        if around.nets >> CHANNELS[unit][channel] & 1 == 0 {
            return Err("a conversion of a pin with no net");
        }
        let wait1 = self.word(MEAS_WAIT1);
        let waits = [wait1 & 0xffff, wait1 >> 16, wait2 & 0xffff];
        let waits: u32 = waits.iter().map(|&wait| wait.max(1)).sum();
        let cycles = u64::from(23 + waits + (read >> 8 & 0xff) + width);
        let (ticks, per) = around.cycle;
        Ok(Conversion {
            start: now,
            end: Tick(now.0 + (cycles * ticks).div_ceil(per)),
            channel,
            atten: (self.word(ATTEN[unit]) >> (2 * channel) & 0x3) as usize,
            width,
            data: None,
        })
    }

    /// The start of the first conversion that waits for its pad's voltage, and the pad.
    pub(crate) fn waits(&self) -> Option<(Tick, u8)> {
        let units = self.last.iter().zip(CHANNELS);
        let waiting = units.filter_map(|(last, pads)| {
            let last = last.as_ref().filter(|last| last.data.is_none())?;
            Some((last.start, pads[last.channel]))
        });
        waiting.min()
    }

    /// Gives the conversion that waits for `pad` its `volts` against GND.
    pub(crate) fn sample(&mut self, pad: u8, volts: f64) {
        for (unit, last) in self.last.iter_mut().enumerate() {
            if let Some(last) = last
                && last.data.is_none()
                && CHANNELS[unit][last.channel] == pad
            {
                last.data = Some(code(unit, last.atten, volts) >> (3 - last.width));
            }
        }
    }
}

/// One cycle of `RTC_FAST_CLK` at `hz` over `divider`, as ticks and the cycles they hold.
pub(crate) const fn cycle(hz: u64, divider: u64) -> (u64, u64) {
    (TICK_HZ * divider, hz)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AROUND: Around = Around {
        cycle: cycle(8_500_000, 1),
        syscon: SAR2_MUX,
        nets: 1 << 34 | 1 << 26,
    };

    /// The stores of IDF's one-shot read of GPIO34, up to the start.
    fn ready() -> Adc {
        let mut adc = Adc::new();
        for (offset, value) in [
            (MEAS_WAIT2, 0x002c_000a),
            (READ_CTRL[0], 0x1007_0901),
            (MEAS_CTRL2, 0),
            (MEAS_START[0], 0x8204_0000),
        ] {
            adc.write(Tick(0), offset, value, &AROUND).unwrap().unwrap();
        }
        adc
    }

    #[test]
    fn a_calibrated_reading_is_the_pads_voltage() {
        // What IDF makes of the code for a reference of 1100 mV: its line, and the middle of its
        // two tables at 11 dB.
        let idf = |unit: usize, atten: usize, code: u32| {
            let slope = 1100 * SCALE[unit][atten] / 4096;
            let line = (slope * code + 32_768) / 65_536 + OFFSET[unit][atten];
            if atten != 3 || code < BEND {
                return line;
            }
            let (at, past) = (((code - BEND) / 64) as usize, (code - BEND) % 64);
            let point = |at| BENT[unit].iter().map(|row| u32::from(row[at])).sum::<u32>();
            let bent = (point(at) * (64 - past) + point(at + 1) * past + 64) / 128;
            if code <= BEND + 64 {
                (line * (64 - past) + bent * past + 32) / 64
            } else {
                bent
            }
        };
        for (unit, offsets) in OFFSET.iter().enumerate() {
            for (atten, &low) in offsets.iter().enumerate() {
                let high = millivolts(unit, atten, 4095) as u32;
                for mv in low..=high {
                    let read = idf(unit, atten, code(unit, atten, f64::from(mv) / 1000.0));
                    assert!(read.abs_diff(mv) <= 1, "{unit} {atten} {mv} mV: {read}");
                }
                assert_eq!(code(unit, atten, 0.0), 0);
                assert_eq!(code(unit, atten, 3.3), 4095);
            }
        }
        let tops = [0, 1, 2, 3].map(|atten| millivolts(0, atten, 4095) as u32);
        assert_eq!(tops, [1038, 1357, 1877, 3134]);
    }

    #[test]
    fn a_conversion_takes_its_cycles_and_gives_its_bits() {
        let mut adc = ready();
        let start = 0x8206_0000;
        adc.write(Tick(100), MEAS_START[0], start, &AROUND)
            .unwrap()
            .unwrap();
        assert_eq!(adc.waits(), Some((Tick(100), 34)));
        adc.sample(34, 1.65);
        assert_eq!(adc.waits(), None);
        // 23 cycles, 10 for each wait, 9 to sample and 3 for the bits.
        let end = 100 + (65 * TICK_HZ).div_ceil(8_500_000);
        assert_eq!(adc.read(Tick(end - 1), MEAS_START[0]), Some(start));
        assert_eq!(adc.read(Tick(end - 1), STATUS), Some(1 << 22));
        assert_eq!(adc.read(Tick(end), STATUS), Some(0));
        let read = adc.read(Tick(end), MEAS_START[0]).unwrap();
        assert_eq!(read & !DATA, start | DONE);
        assert!((1650.0 - millivolts(0, 3, read & DATA)).abs() < 0.5);
        let told = adc.write(Tick(end - 1), ATTEN[0], 0, &AROUND);
        assert!(told.unwrap().is_err(), "a change on the way");
    }

    #[test]
    fn a_setting_that_changes_a_conversion_is_refused() {
        let start = 0x8206_0000;
        let refusal = |offset, value, start, around: &Around| {
            let mut adc = ready();
            adc.write(Tick(0), offset, value, around).unwrap().unwrap();
            let told = adc.write(Tick(0), MEAS_START[0], start, around).unwrap();
            told.unwrap_err().to_string()
        };
        for (offset, value, what) in [
            (READ_CTRL[0], 0x0007_0901, "not inverted"),
            (READ_CTRL[0], 0x1807_0901, "the digital controller"),
            (READ_CTRL[0], 0x1007_0902, "a clock divider"),
            (READ_CTRL[0], 0x1006_0901, "two widths"),
            (MEAS_WAIT2, 0x0020_000a, "power off"),
            (MEAS_CTRL2, 3, "the DAC"),
            (START_FORCE, 0xf | 1 << 23, "stopped"),
        ] {
            let told = refusal(offset, value, start, &AROUND);
            assert!(told.contains(what), "{what}: {told}");
        }
        let unnetted = Around { nets: 0, ..AROUND };
        let told = refusal(START_FORCE, 0xf, start, &unnetted);
        assert!(told.contains("no net"), "{told}");
        assert!(refusal(START_FORCE, 0xf, 0x8006_0000, &AROUND).contains("no pin"));
        assert!(refusal(START_FORCE, 0xf, 0x8202_0000, &AROUND).contains("the ULP"));
        let mut adc = ready();
        let told = adc.write(Tick(0), START_FORCE, 1 << 9, &AROUND).unwrap();
        assert!(
            told.unwrap_err()
                .to_string()
                .contains("the ULP coprocessor")
        );
        let touch = adc.write(Tick(0), TOUCH_CTRL1, 0, &AROUND).unwrap();
        assert!(touch.unwrap_err().to_string().starts_with("the touch pads"));
    }
}
