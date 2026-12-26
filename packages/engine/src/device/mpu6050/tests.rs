//! RM-MPU-6000A-00 Rev 4.2 reset values, wake, full-scale scaling, burst reads and saturation,
//! and the warnings for features the model does not run.

use orbe_model::{
    Cx, Device, Dir, Draw, Fields, I2cTarget, Inputs, Levels, Quantity, Readings, Time,
};

use super::model::{MEASURING_A, Mpu6050, SLEEP_A, VDD_MIN_V};

struct Bench {
    dev: Mpu6050,
    axes: [f64; 6],
    celsius: f64,
}

impl Bench {
    /// Powered, with SCL and SDA high and `AD0` low.
    fn new() -> Bench {
        let mut bench = Bench {
            dev: Mpu6050::new(&Fields::NONE).unwrap(),
            axes: [0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            celsius: 25.0,
        };
        bench.power(true);
        bench
    }

    fn power(&mut self, on: bool) {
        let mut cx = self.cx();
        self.dev.input(
            &mut cx,
            Time::ZERO,
            Levels::from_slice(&[true, true, false, on, on]),
        );
        assert_eq!(cx.first_unmodeled(), None);
    }

    fn cx(&self) -> Cx {
        let mut inputs = Inputs::NONE;
        for (k, value) in self.axes.iter().enumerate() {
            inputs = inputs.with(k, *value);
        }
        Cx::new(Readings::NONE.with(Quantity::Temperature, self.celsius)).with_inputs(inputs)
    }

    fn write(&mut self, reg: u8, byte: u8) -> Option<&'static str> {
        let mut cx = self.cx();
        let at = Time::ZERO;
        self.dev.start(&mut cx, at, Dir::Write);
        self.dev.write(&mut cx, at, reg);
        self.dev.write(&mut cx, at, byte);
        self.dev.stop(&mut cx, at);
        assert_eq!(cx.broken(), None, "it checks no protocol rule");
        cx.first_unmodeled().map(|(feature, _)| feature)
    }

    /// A pointer write, then a repeated start and `count` bytes from `reg` on.
    fn burst(&mut self, reg: u8, count: usize) -> Vec<u8> {
        let mut cx = self.cx();
        let at = Time::ZERO;
        self.dev.start(&mut cx, at, Dir::Write);
        self.dev.write(&mut cx, at, reg);
        self.dev.start(&mut cx, at, Dir::Read);
        let bytes = (0..count).map(|_| self.dev.read(&mut cx, at)).collect();
        self.dev.stop(&mut cx, at);
        assert_eq!(cx.broken(), None);
        bytes
    }

    fn read(&mut self, reg: u8) -> u8 {
        self.burst(reg, 1)[0]
    }

    /// The seven words of `ACCEL_XOUT_H..=GYRO_ZOUT_L`, from one burst.
    fn words(&mut self) -> [i16; 7] {
        let bytes = self.burst(0x3B, 14);
        let mut words = [0i16; 7];
        for (k, word) in words.iter_mut().enumerate() {
            *word = i16::from_be_bytes([bytes[2 * k], bytes[2 * k + 1]]);
        }
        words
    }
}

#[test]
fn it_powers_up_asleep_with_the_register_maps_reset_values() {
    let mut bench = Bench::new();
    assert_eq!(bench.read(0x6B), 0x40, "PWR_MGMT_1 resets with SLEEP set");
    assert_eq!(bench.read(0x75), 0x68, "WHO_AM_I");
    for reg in [0x19, 0x1A, 0x1B, 0x1C, 0x38, 0x6A, 0x6C] {
        assert_eq!(bench.read(reg), 0, "register {reg:#04x}");
    }
    // Asleep, the data registers keep their reset zeros whatever the inputs are.
    bench.axes = [0.5, -0.5, 1.0, 10.0, -10.0, 90.0];
    assert_eq!(bench.words(), [0; 7]);
    assert_eq!(bench.read(0x3A), 0, "no data ready while asleep");
    assert_eq!(
        bench.dev.draw(),
        Draw {
            amps: SLEEP_A,
            holds_above_v: VDD_MIN_V
        }
    );
}

#[test]
fn clearing_sleep_wakes_it_and_the_axes_read_at_the_default_ranges() {
    let mut bench = Bench::new();
    assert_eq!(bench.write(0x6B, 0x00), None);
    bench.axes = [0.5, -0.25, 1.0, 10.0, -250.0, 0.5];
    bench.celsius = 25.0;
    // ±2 g is 16384 LSB/g and ±250 °/s is 131 LSB/(°/s). 25 °C is (25 - 36.53) * 340.
    assert_eq!(bench.words(), [8192, -4096, 16384, -3920, 1310, -32750, 66]);
    assert_eq!(bench.read(0x3A) & 1, 1, "DATA_RDY_INT while sampling");
    assert_eq!(bench.dev.draw().amps, MEASURING_A);
}

#[test]
fn each_full_scale_range_scales_by_its_sensitivity() {
    let accel = [(0u8, 16384), (1, 8192), (2, 4096), (3, 2048)];
    let gyro = [(0u8, 131.0_f64), (1, 65.5), (2, 32.8), (3, 16.4)];
    for ((afs_sel, lsb_g), (fs_sel, lsb_dps)) in accel.into_iter().zip(gyro) {
        let mut bench = Bench::new();
        bench.write(0x6B, 0x01);
        bench.write(0x1C, afs_sel << 3);
        bench.write(0x1B, fs_sel << 3);
        bench.axes = [1.0, -1.0, 0.0, 100.0, -100.0, 0.0];
        let words = bench.words();
        assert_eq!(words[0], lsb_g, "AFS_SEL {afs_sel}");
        assert_eq!(words[1], -lsb_g, "AFS_SEL {afs_sel}");
        let counts = (100.0 * lsb_dps).round() as i16;
        assert_eq!(words[4], counts, "FS_SEL {fs_sel}");
        assert_eq!(words[5], -counts, "FS_SEL {fs_sel}");
    }
}

#[test]
fn a_reading_past_the_range_saturates_to_i16() {
    let mut bench = Bench::new();
    bench.write(0x6B, 0x00);
    bench.axes = [16.0, -16.0, 2.5, 2000.0, -2000.0, 249.0];
    let words = bench.words();
    assert_eq!(&words[..3], &[i16::MAX, i16::MIN, i16::MAX]);
    assert_eq!(&words[4..], &[i16::MAX, i16::MIN, 32619]);
    // At ±16 g and ±2000 °/s, 16 g and 2000 °/s are still past the top by a count or more.
    bench.write(0x1C, 3 << 3);
    bench.write(0x1B, 3 << 3);
    let words = bench.words();
    assert_eq!(&words[..3], &[i16::MAX, -32768, 5120]);
    assert_eq!(&words[4..], &[32767, -32768, 4084]);
}

#[test]
fn a_burst_reads_one_sampling_instant_and_the_next_transfer_resamples() {
    let mut bench = Bench::new();
    bench.write(0x6B, 0x00);
    bench.axes[0] = 0.25;
    let mut cx = bench.cx();
    let at = Time::ZERO;
    bench.dev.start(&mut cx, at, Dir::Write);
    bench.dev.write(&mut cx, at, 0x3B);
    bench.dev.start(&mut cx, at, Dir::Read);
    let high = bench.dev.read(&mut cx, at);
    // The input moves mid-burst. The low byte still comes from the copy the start took.
    bench.axes[0] = -0.75;
    let mut moved = bench.cx();
    let low = bench.dev.read(&mut moved, at);
    bench.dev.stop(&mut moved, at);
    assert_eq!(i16::from_be_bytes([high, low]), 4096);
    assert_eq!(bench.words()[0], -12288);
}

#[test]
fn the_temperature_follows_the_world_and_temp_dis_holds_it() {
    let mut bench = Bench::new();
    bench.write(0x6B, 0x00);
    bench.celsius = 36.53;
    assert_eq!(bench.words()[3], 0);
    bench.celsius = -40.0;
    let cold = bench.words()[3];
    assert_eq!(cold, -26020);
    assert!((f64::from(cold) / 340.0 + 36.53 - -40.0).abs() < 0.01);
    bench.write(0x6B, 0x08);
    bench.celsius = 85.0;
    assert_eq!(bench.words()[3], cold, "TEMP_DIS keeps the last reading");
}

#[test]
fn sleep_holds_the_last_sample_and_device_reset_puts_it_back_to_sleep() {
    let mut bench = Bench::new();
    bench.write(0x6B, 0x00);
    bench.write(0x1C, 0x08);
    bench.axes[2] = 1.0;
    assert_eq!(bench.words()[2], 8192);
    bench.write(0x6B, 0x40);
    bench.axes[2] = -1.0;
    assert_eq!(bench.words()[2], 8192, "asleep, the last sample stays");
    assert_eq!(bench.write(0x6B, 0x80), None);
    assert_eq!(bench.read(0x6B), 0x40);
    assert_eq!(bench.read(0x1C), 0x00);
    // The reset leaves the part powered and answering.
    assert!(bench.dev.awake());
}

#[test]
fn losing_a_supply_resets_it_and_it_comes_back_asleep() {
    let mut bench = Bench::new();
    bench.write(0x6B, 0x00);
    bench.write(0x1B, 0x18);
    bench.power(false);
    assert!(!bench.dev.awake());
    assert_eq!(bench.dev.draw().amps, SLEEP_A);
    bench.power(true);
    assert_eq!(bench.read(0x6B), 0x40);
    assert_eq!(bench.read(0x1B), 0x00);
    assert_eq!(bench.words(), [0; 7]);
}

#[test]
fn sig_cond_reset_clears_the_sensor_registers_and_clears_itself() {
    let mut bench = Bench::new();
    bench.write(0x6B, 0x00);
    bench.axes[0] = 1.0;
    assert_eq!(bench.words()[0], 16384);
    bench.write(0x6B, 0x40);
    assert_eq!(bench.write(0x6A, 0x01), None);
    assert_eq!(bench.words(), [0; 7]);
    assert_eq!(bench.read(0x6A), 0);
}

#[test]
fn each_unmodelled_feature_warns_its_rule() {
    let cases: [(u8, u8, &str); 11] = [
        (0x6A, 0x40, "fifo"),
        (0x23, 0x78, "fifo"),
        (0x6A, 0x80, "dmp"),
        (0x6D, 0x00, "dmp"),
        (0x6A, 0x20, "aux_i2c"),
        (0x37, 0x02, "aux_i2c"),
        (0x38, 0x01, "interrupt"),
        (0x1A, 0x08, "interrupt"),
        (0x6B, 0x20, "low_power"),
        (0x6C, 0x07, "low_power"),
        (0x1B, 0xE0, "self_test"),
    ];
    for (reg, byte, rule) in cases {
        let mut bench = Bench::new();
        assert_eq!(
            bench.write(reg, byte),
            Some(rule),
            "{reg:#04x} = {byte:#04x}"
        );
    }
}

#[test]
fn a_read_of_the_fifo_or_the_dmp_memory_warns_its_feature() {
    for (reg, feature) in [(0x74, "fifo"), (0x6D, "dmp"), (0x6F, "dmp")] {
        let mut bench = Bench::new();
        let mut cx = bench.cx();
        let at = Time::ZERO;
        bench.dev.start(&mut cx, at, Dir::Write);
        bench.dev.write(&mut cx, at, reg);
        bench.dev.start(&mut cx, at, Dir::Read);
        bench.dev.read(&mut cx, at);
        bench.dev.stop(&mut cx, at);
        assert_eq!(
            cx.first_unmodeled().map(|(feature, _)| feature),
            Some(feature),
            "read of {reg:#04x}"
        );
    }
}

#[test]
fn the_configuration_sketches_write_stays_silent() {
    let mut bench = Bench::new();
    // Wake on the X gyro's PLL, a 1 kHz sample rate with the 44 Hz filter, ±4 g and ±500 °/s,
    // an INT pin configured but not enabled, and the reset bits of USER_CTRL.
    for (reg, byte) in [
        (0x6B, 0x01),
        (0x19, 0x07),
        (0x1A, 0x03),
        (0x1C, 0x08),
        (0x1B, 0x08),
        (0x37, 0x30),
        (0x38, 0x00),
        (0x6A, 0x07),
    ] {
        assert_eq!(bench.write(reg, byte), None, "{reg:#04x} = {byte:#04x}");
    }
    assert_eq!(bench.read(0x19), 0x07);
    assert_eq!(bench.read(0x1A), 0x03);
    // Data and identity registers are read-only.
    assert_eq!(bench.write(0x75, 0x00), None);
    assert_eq!(bench.read(0x75), 0x68);
}

#[test]
fn the_live_inputs_are_six_axes_in_order() {
    assert_eq!(
        <Mpu6050 as Device>::INPUTS,
        &[
            "accel_x", "accel_y", "accel_z", "gyro_x", "gyro_y", "gyro_z"
        ]
    );
    assert_eq!(
        crate::netlist::live_fields("mpu6050"),
        <Mpu6050 as Device>::INPUTS
    );
}

/// `USER_CTRL` turns on the DMP, the FIFO and the auxiliary I2C master in one write.
#[test]
fn a_write_that_turns_on_several_features_names_each() {
    let mut bench = Bench::new();
    let mut cx = bench.cx();
    let at = Time::ZERO;
    bench.dev.start(&mut cx, at, Dir::Write);
    bench.dev.write(&mut cx, at, 0x6A);
    bench.dev.write(&mut cx, at, 0xE0);
    let named: Vec<&str> = cx.every_unmodeled().map(|(feature, _)| feature).collect();
    assert_eq!(named, ["dmp", "fifo", "aux_i2c"]);
}
