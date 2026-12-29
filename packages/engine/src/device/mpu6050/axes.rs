//! What the motion sensors share: their six live inputs, and how a value becomes counts.

/// The live inputs, in order: acceleration in g and rotation in degrees per second.
pub const AXES: [&str; 6] = [
    "accel_x", "accel_y", "accel_z", "gyro_x", "gyro_y", "gyro_z",
];
pub const ACCEL_X: usize = 0;
pub const GYRO_X: usize = 3;

/// `value` in counts of `per_unit`, rounded to the nearest count and held to the register's `i16`
/// range.
pub fn counts(value: f64, per_unit: f64) -> i16 {
    (value * per_unit)
        .round()
        .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
}
