/// RGB565 to 8 bits a channel by bit replication: a channel's top bits repeat below it. 0 stays
/// 0, full scale reaches 255, and every value lands within one of `value * 255 / full scale`,
/// with no table and no division.
pub fn widen(pixel: u16) -> [u8; 3] {
    let [red, green, blue] = [pixel >> 11, pixel >> 5 & 0x3f, pixel & 0x1f].map(|c| c as u8);
    [
        red << 3 | red >> 2,
        green << 2 | green >> 4,
        blue << 3 | blue >> 2,
    ]
}
