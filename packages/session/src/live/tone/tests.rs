//! Readings of edges recorded from sketches on a Nano, each read the way a live session reads
//! them. They name only `Log::hz` and what it reads, so they read any `tone.rs` alike.

use super::replay::read;

/// Whether `got` is `want` within 0.5%.
fn near(got: f64, want: f64) -> bool {
    (got - want).abs() <= 0.005 * want
}

/// `edges` up to `end`.
fn upto(edges: &[(usize, u64, bool)], end: u64) -> Vec<(usize, u64, bool)> {
    edges.iter().copied().filter(|e| e.1 <= end).collect()
}

/// `tone(8, 4000)`, where an interrupt delays the last rise by 2.2 us, so the latest cycle is
/// 252.2 us long.
const DELAYED: [(usize, u64, bool); 9] = [
    (8, 8_036_936_750_000, true),
    (8, 8_037_061_750_000, false),
    (8, 8_037_186_750_000, true),
    (8, 8_037_311_937_500, false),
    (8, 8_037_436_875_000, true),
    (8, 8_037_562_187_500, false),
    (8, 8_037_686_750_000, true),
    (8, 8_037_812_437_500, false),
    (8, 8_037_938_937_500, true),
];

/// `tone(8, 4000)`, where an interrupt delays a rise by 2.7 us: the cycle before it is long and
/// does not count, and the one after it is short, 4043 Hz, and counts.
const SHORTENED: [(usize, u64, bool); 9] = [
    (8, 4_262_722_250_000, true),
    (8, 4_262_847_250_000, false),
    (8, 4_262_972_250_000, true),
    (8, 4_263_097_250_000, false),
    (8, 4_263_222_375_000, true),
    (8, 4_263_347_312_500, false),
    (8, 4_263_474_937_500, true),
    (8, 4_263_598_062_500, false),
    (8, 4_263_722_250_000, true),
];

/// D8 plays 456 Hz, D9 PWM at 490 Hz for 9 ms, D8 68 Hz for 18 ms with no full cycle, and D9
/// rests 20 ms and starts again at duty 254.
const RESTED: [(usize, u64, bool); 21] = [
    (8, 1_932_152_937_500, true),
    (8, 1_933_244_812_500, false),
    (8, 1_934_340_750_000, true),
    (8, 1_935_437_562_500, false),
    (8, 1_936_532_812_500, true),
    (8, 1_937_465_312_500, false),
    (9, 1_937_470_562_500, true),
    (9, 1_937_792_875_000, false),
    (9, 1_938_304_875_000, true),
    (9, 1_939_328_875_000, false),
    (9, 1_940_344_875_000, true),
    (9, 1_941_368_875_000, false),
    (9, 1_942_384_875_000, true),
    (9, 1_943_408_875_000, false),
    (9, 1_944_424_875_000, true),
    (9, 1_945_448_875_000, false),
    (9, 1_946_464_875_000, true),
    (9, 1_947_488_875_000, false),
    (8, 1_948_274_687_500, true),
    (8, 1_955_569_875_000, false),
    (9, 1_966_864_875_000, true),
];

/// 694 Hz, then 698 Hz with no rest between, 0.56% apart.
const CLOSE: [(usize, u64, bool); 38] = [
    (8, 5_160_021_312_500, true),
    (8, 5_160_740_750_000, false),
    (8, 5_161_460_750_000, true),
    (8, 5_162_180_812_500, false),
    (8, 5_162_900_750_000, true),
    (8, 5_163_620_750_000, false),
    (8, 5_164_340_812_500, true),
    (8, 5_165_060_750_000, false),
    (8, 5_165_780_750_000, true),
    (8, 5_166_500_750_000, false),
    (8, 5_167_220_937_500, true),
    (8, 5_167_940_750_000, false),
    (8, 5_168_660_937_500, true),
    (8, 5_169_381_375_000, false),
    (8, 5_170_100_812_500, true),
    (8, 5_170_820_937_500, false),
    (8, 5_171_540_875_000, true),
    (8, 5_172_260_750_000, false),
    (8, 5_172_980_812_500, true),
    (8, 5_173_700_750_000, false),
    (8, 5_174_420_750_000, true),
    (8, 5_175_140_750_000, false),
    (8, 5_175_860_750_000, true),
    (8, 5_176_581_000_000, false),
    (8, 5_177_300_750_000, true),
    (8, 5_178_021_500_000, false),
    (8, 5_178_741_437_500, true),
    (8, 5_179_460_750_000, false),
    (8, 5_180_180_750_000, true),
    (8, 5_180_900_937_500, false),
    (8, 5_181_620_750_000, true),
    (8, 5_182_340_750_000, false),
    (8, 5_183_057_187_500, true),
    (8, 5_183_772_750_000, false),
    (8, 5_184_488_750_000, true),
    (8, 5_185_204_750_000, false),
    (8, 5_185_920_750_000, true),
    (8, 5_186_636_937_500, false),
];

/// 4000 Hz, then 3968 Hz with no rest between while the serial port sends. The new note's first
/// cycle is 251.25 us, within 0.5% of the old one, and the next is 252.06 us.
const LEANS: [(usize, u64, bool); 126] = [
    (8, 11_785_054_750_000, false),
    (8, 11_785_179_750_000, true),
    (8, 11_785_304_750_000, false),
    (8, 11_785_429_750_000, true),
    (8, 11_785_554_750_000, false),
    (8, 11_785_680_062_500, true),
    (8, 11_785_804_750_000, false),
    (8, 11_785_929_875_000, true),
    (8, 11_786_054_812_500, false),
    (8, 11_786_179_812_500, true),
    (8, 11_786_304_750_000, false),
    (8, 11_786_429_750_000, true),
    (8, 11_786_554_750_000, false),
    (8, 11_786_680_312_500, true),
    (8, 11_786_804_750_000, false),
    (8, 11_786_930_125_000, true),
    (8, 11_787_054_750_000, false),
    (8, 11_787_179_750_000, true),
    (8, 11_787_304_750_000, false),
    (8, 11_787_429_750_000, true),
    (8, 11_787_554_812_500, false),
    (8, 11_787_680_562_500, true),
    (8, 11_787_804_750_000, false),
    (8, 11_787_929_750_000, true),
    (8, 11_788_054_750_000, false),
    (8, 11_788_179_750_000, true),
    (8, 11_788_305_312_500, false),
    (8, 11_788_429_750_000, true),
    (8, 11_788_554_750_000, false),
    (8, 11_788_679_750_000, true),
    (8, 11_788_804_750_000, false),
    (8, 11_788_929_750_000, true),
    (8, 11_789_054_750_000, false),
    (8, 11_789_179_750_000, true),
    (8, 11_789_305_562_500, false),
    (8, 11_789_429_937_500, true),
    (8, 11_789_554_875_000, false),
    (8, 11_789_679_750_000, true),
    (8, 11_789_804_750_000, false),
    (8, 11_789_929_750_000, true),
    (8, 11_790_054_750_000, false),
    (8, 11_790_179_750_000, true),
    (8, 11_790_304_875_000, false),
    (8, 11_790_430_187_500, true),
    (8, 11_790_554_750_000, false),
    (8, 11_790_679_750_000, true),
    (8, 11_790_804_812_500, false),
    (8, 11_790_929_750_000, true),
    (8, 11_791_054_750_000, false),
    (8, 11_791_179_750_000, true),
    (8, 11_791_304_750_000, false),
    (8, 11_791_430_437_500, true),
    (8, 11_791_554_750_000, false),
    (8, 11_791_679_750_000, true),
    (8, 11_791_805_062_500, false),
    (8, 11_791_929_750_000, true),
    (8, 11_792_054_875_000, false),
    (8, 11_792_179_750_000, true),
    (8, 11_792_304_812_500, false),
    (8, 11_792_429_750_000, true),
    (8, 11_792_554_750_000, false),
    (8, 11_792_679_750_000, true),
    (8, 11_792_805_312_500, false),
    (8, 11_792_929_750_000, true),
    (8, 11_793_055_125_000, false),
    (8, 11_793_179_750_000, true),
    (8, 11_793_304_750_000, false),
    (8, 11_793_429_750_000, true),
    (8, 11_793_554_750_000, false),
    (8, 11_793_679_750_000, true),
    (8, 11_793_805_562_500, false),
    (8, 11_793_929_937_500, true),
    (8, 11_794_054_750_000, false),
    (8, 11_794_180_062_500, true),
    (8, 11_794_304_750_000, false),
    (8, 11_794_429_750_000, true),
    (8, 11_794_554_750_000, false),
    (8, 11_794_679_750_000, true),
    (8, 11_794_804_750_000, false),
    (8, 11_794_930_500_000, true),
    (8, 11_795_054_812_500, false),
    (8, 11_795_180_312_500, true),
    (8, 11_795_304_750_000, false),
    (8, 11_795_429_750_000, true),
    (8, 11_795_554_937_500, false),
    (8, 11_795_679_750_000, true),
    (8, 11_795_804_750_000, false),
    (8, 11_795_929_812_500, true),
    (8, 11_796_054_750_000, false),
    (8, 11_796_179_937_500, true),
    (8, 11_796_304_750_000, false),
    (8, 11_796_429_750_000, true),
    (8, 11_796_555_500_000, false),
    (8, 11_796_679_875_000, true),
    (8, 11_796_804_812_500, false),
    (8, 11_796_929_812_500, true),
    (8, 11_797_054_750_000, false),
    (8, 11_797_179_750_000, true),
    (8, 11_797_304_750_000, false),
    (8, 11_797_429_750_000, true),
    (8, 11_797_554_937_500, false),
    (8, 11_797_680_250_000, true),
    (8, 11_797_804_750_000, false),
    (8, 11_797_929_750_000, true),
    (8, 11_798_054_875_000, false),
    (8, 11_798_179_750_000, true),
    (8, 11_798_304_750_000, false),
    (8, 11_798_429_750_000, true),
    (8, 11_798_554_750_000, false),
    (8, 11_798_680_500_000, true),
    (8, 11_798_804_812_500, false),
    (8, 11_798_929_812_500, true),
    (8, 11_799_055_125_000, false),
    (8, 11_799_179_750_000, true),
    (8, 11_799_304_937_500, false),
    (8, 11_799_429_750_000, true),
    (8, 11_799_554_750_000, false),
    (8, 11_799_679_812_500, true),
    (8, 11_799_804_750_000, false),
    (8, 11_799_929_750_000, true),
    (8, 11_800_054_750_000, false),
    (8, 11_800_181_500_000, true),
    (8, 11_800_307_250_000, false),
    (8, 11_800_432_750_000, true),
    (8, 11_800_558_750_000, false),
    (8, 11_800_684_812_500, true),
];

/// 2000 Hz, then 4000 Hz, whose first full cycle is 251.7 us and the next 248.3 us, which does
/// not count, then 250 us.
const SHORTER: [(usize, u64, bool); 30] = [
    (8, 4_740_198_750_000, true),
    (8, 4_740_448_750_000, false),
    (8, 4_740_698_812_500, true),
    (8, 4_740_948_875_000, false),
    (8, 4_741_199_062_500, true),
    (8, 4_741_449_250_000, false),
    (8, 4_741_699_437_500, true),
    (8, 4_741_948_750_000, false),
    (8, 4_742_198_750_000, true),
    (8, 4_742_448_750_000, false),
    (8, 4_742_698_750_000, true),
    (8, 4_742_948_875_000, false),
    (8, 4_743_198_750_000, true),
    (8, 4_743_448_750_000, false),
    (8, 4_743_698_812_500, true),
    (8, 4_743_948_750_000, false),
    (8, 4_744_198_750_000, true),
    (8, 4_744_448_750_000, false),
    (8, 4_744_698_875_000, true),
    (8, 4_744_949_562_500, false),
    (8, 4_745_198_812_500, true),
    (8, 4_745_448_750_000, false),
    (8, 4_745_603_250_000, true),
    (8, 4_745_728_500_000, false),
    (8, 4_745_854_937_500, true),
    (8, 4_745_978_250_000, false),
    (8, 4_746_103_250_000, true),
    (8, 4_746_228_312_500, false),
    (8, 4_746_353_250_000, true),
    (8, 4_746_478_875_000, false),
];

/// 4132 Hz, then 4000 Hz with no rest between. The cycle that spans the change does not count.
const LONGER: [(usize, u64, bool); 47] = [
    (8, 945_113_875_000, false),
    (8, 945_234_937_500, true),
    (8, 945_356_375_000, false),
    (8, 945_476_812_500, true),
    (8, 945_597_937_500, false),
    (8, 945_718_750_000, true),
    (8, 945_839_750_000, false),
    (8, 945_960_812_500, true),
    (8, 946_082_250_000, false),
    (8, 946_202_750_000, true),
    (8, 946_323_812_500, false),
    (8, 946_444_750_000, true),
    (8, 946_565_750_000, false),
    (8, 946_686_750_000, true),
    (8, 946_807_750_000, false),
    (8, 946_928_750_000, true),
    (8, 947_049_750_000, false),
    (8, 947_170_750_000, true),
    (8, 947_291_750_000, false),
    (8, 947_412_750_000, true),
    (8, 947_533_750_000, false),
    (8, 947_654_937_500, true),
    (8, 947_775_750_000, false),
    (8, 947_896_750_000, true),
    (8, 948_017_812_500, false),
    (8, 948_138_750_000, true),
    (8, 948_259_750_000, false),
    (8, 948_380_812_500, true),
    (8, 948_501_875_000, false),
    (8, 948_623_312_500, true),
    (8, 948_743_750_000, false),
    (8, 948_864_750_000, true),
    (8, 948_985_750_000, false),
    (8, 949_106_750_000, true),
    (8, 949_227_750_000, false),
    (8, 949_349_187_500, true),
    (8, 949_469_750_000, false),
    (8, 949_590_750_000, true),
    (8, 949_711_750_000, false),
    (8, 949_832_812_500, true),
    (8, 949_953_750_000, false),
    (8, 950_075_062_500, true),
    (8, 950_195_750_000, false),
    (8, 950_320_750_000, true),
    (8, 950_445_750_000, false),
    (8, 950_570_750_000, true),
    (8, 950_695_750_000, false),
];

/// `analogWrite(5, 1)` 5.7 ms after `analogWrite(5, 0)` ended 976 Hz at duty 128. Its first
/// cycle is a 507 us high from part way through the timer's count and a 508 us low, 985 Hz, and
/// the duty-1 cycles after it do not count until the second.
const PWM_985: [(usize, u64, bool); 17] = [
    (5, 8_833_144_875_000, false),
    (5, 8_833_652_875_000, true),
    (5, 8_834_168_875_000, false),
    (5, 8_834_676_875_000, true),
    (5, 8_835_192_875_000, false),
    (5, 8_835_700_875_000, true),
    (5, 8_836_216_875_000, false),
    (5, 8_836_724_875_000, true),
    (5, 8_837_159_062_500, false),
    (5, 8_842_877_937_500, true),
    (5, 8_843_384_875_000, false),
    (5, 8_843_892_875_000, true),
    (5, 8_843_900_875_000, false),
    (5, 8_844_916_875_000, true),
    (5, 8_844_924_875_000, false),
    (5, 8_845_940_875_000, true),
    (5, 8_845_948_875_000, false),
];

/// `analogWrite(5, 1)` after D5 rested since `analogWrite(5, 128)`. Timer0 keeps the old compare
/// value until the cycle ends, so the first cycle is a 507 us high, then a 508 us low, 985 Hz.
const PWM_REST: [(usize, u64, bool); 5] = [
    (5, 9_340_465_437_500, true),
    (5, 9_340_972_875_000, false),
    (5, 9_341_480_875_000, true),
    (5, 9_341_488_875_000, false),
    (5, 9_342_504_875_000, true),
];

/// D8 plays 1479 Hz, then `analogWrite(9, 1)`, whose first cycle is a 1012 us high from part
/// way through the timer's count and a 1020 us low, 492.2 Hz, within 0.5% of the PWM rate.
const PWM_490: [(usize, u64, bool); 17] = [
    (8, 14_775_184_750_000, false),
    (8, 14_775_522_750_000, true),
    (8, 14_775_860_750_000, false),
    (8, 14_776_198_750_000, true),
    (8, 14_776_537_125_000, false),
    (8, 14_776_874_750_000, true),
    (8, 14_777_212_750_000, false),
    (8, 14_777_550_812_500, true),
    (8, 14_777_889_250_000, false),
    (8, 14_778_226_875_000, true),
    (8, 14_778_564_750_000, false),
    (9, 14_778_581_000_000, true),
    (9, 14_779_592_875_000, false),
    (9, 14_780_612_875_000, true),
    (9, 14_780_620_875_000, false),
    (9, 14_782_652_875_000, true),
    (9, 14_782_660_875_000, false),
];

/// `tone(8, 2976)` 7 ms after `noTone(8)` ended 563 Hz. Its start pulse is 1.75 us short of a
/// half, so its first cycle is 334 us, 2994 Hz, and the next are 336 us.
const START: [(usize, u64, bool); 19] = [
    (8, 10_150_182_750_000, false),
    (8, 10_150_433_187_500, true),
    (8, 10_150_682_750_000, false),
    (8, 10_150_932_750_000, true),
    (8, 10_151_628_750_000, false),
    (8, 10_152_516_750_000, true),
    (8, 10_153_404_750_000, false),
    (8, 10_154_292_750_000, true),
    (8, 10_155_180_875_000, false),
    (8, 10_156_068_750_000, true),
    (8, 10_156_956_750_000, false),
    (8, 10_157_845_375_000, true),
    (8, 10_158_732_750_000, false),
    (8, 10_166_006_750_000, true),
    (8, 10_166_173_000_000, false),
    (8, 10_166_340_750_000, true),
    (8, 10_166_508_750_000, false),
    (8, 10_166_676_750_000, true),
    (8, 10_166_844_750_000, false),
];

/// `tone(8, 2717)` after D8 was still: a first cycle of 366.06 us, then 367.63 us.
const FIRST_TWO: [(usize, u64, bool); 5] = [
    (8, 19_151_197_062_500, true),
    (8, 19_151_379_562_500, false),
    (8, 19_151_563_125_000, true),
    (8, 19_151_746_812_500, false),
    (8, 19_151_930_750_000, true),
];

/// D8 plays 437 Hz, then PWM at duty 1 on D3 for 5.5 ms, whose cycles never count, then D8 rises
/// again for a 43 Hz note.
const TWO_BACK: [(usize, u64, bool); 11] = [
    (8, 32_046_748_750_000, true),
    (8, 32_047_893_500_000, false),
    (8, 32_049_036_750_000, true),
    (8, 32_050_180_750_000, false),
    (3, 32_050_572_062_500, true),
    (3, 32_051_388_875_000, false),
    (3, 32_052_408_875_000, true),
    (3, 32_052_416_875_000, false),
    (3, 32_054_448_875_000, true),
    (3, 32_054_456_875_000, false),
    (8, 32_056_372_375_000, true),
];

/// D8 plays 31 Hz, then PWM at duty 1 on D3 for 5 ms, whose cycles never count, then `tone(8, 31)`
/// again.
const AGAIN: [(usize, u64, bool); 15] = [
    (3, 17_060_656_875_000, true),
    (3, 17_061_680_875_000, false),
    (3, 17_062_696_875_000, true),
    (3, 17_063_379_437_500, false),
    (8, 17_063_653_000_000, true),
    (8, 17_079_725_187_500, false),
    (8, 17_095_852_750_000, true),
    (8, 17_096_969_187_500, false),
    (3, 17_096_974_812_500, true),
    (3, 17_097_412_875_000, false),
    (3, 17_098_936_875_000, true),
    (3, 17_098_944_875_000, false),
    (3, 17_100_976_875_000, true),
    (3, 17_100_984_875_000, false),
    (8, 17_102_437_437_500, true),
];

/// 12048 Hz, whose cycles move by up to 0.94 us, 1.1%, as the interrupt that toggles the pin
/// waits for the instruction under way.
const HIGH: [(usize, u64, bool); 57] = [
    (8, 11_132_509_750_000, true),
    (8, 11_132_551_250_000, false),
    (8, 11_132_592_750_000, true),
    (8, 11_132_634_250_000, false),
    (8, 11_132_675_750_000, true),
    (8, 11_132_717_250_000, false),
    (8, 11_132_758_875_000, true),
    (8, 11_132_800_687_500, false),
    (8, 11_132_842_500_000, true),
    (8, 11_132_883_375_000, false),
    (8, 11_132_924_750_000, true),
    (8, 11_132_966_250_000, false),
    (8, 11_133_007_750_000, true),
    (8, 11_133_049_437_500, false),
    (8, 11_133_090_750_000, true),
    (8, 11_133_132_250_000, false),
    (8, 11_133_173_750_000, true),
    (8, 11_133_215_250_000, false),
    (8, 11_133_256_750_000, true),
    (8, 11_133_298_562_500, false),
    (8, 11_133_340_375_000, true),
    (8, 11_133_381_250_000, false),
    (8, 11_133_422_812_500, true),
    (8, 11_133_464_312_500, false),
    (8, 11_133_505_750_000, true),
    (8, 11_133_547_312_500, false),
    (8, 11_133_588_750_000, true),
    (8, 11_133_630_250_000, false),
    (8, 11_133_671_750_000, true),
    (8, 11_133_713_250_000, false),
    (8, 11_133_754_750_000, true),
    (8, 11_133_796_250_000, false),
    (8, 11_133_837_750_000, true),
    (8, 11_133_879_250_000, false),
    (8, 11_133_920_750_000, true),
    (8, 11_133_962_250_000, false),
    (8, 11_134_003_875_000, true),
    (8, 11_134_045_687_500, false),
    (8, 11_134_087_500_000, true),
    (8, 11_134_128_375_000, false),
    (8, 11_134_169_750_000, true),
    (8, 11_134_211_250_000, false),
    (8, 11_134_252_750_000, true),
    (8, 11_134_294_437_500, false),
    (8, 11_134_335_750_000, true),
    (8, 11_134_377_250_000, false),
    (8, 11_134_418_750_000, true),
    (8, 11_134_460_250_000, false),
    (8, 11_134_501_750_000, true),
    (8, 11_134_543_562_500, false),
    (8, 11_134_585_687_500, true),
    (8, 11_134_626_250_000, false),
    (8, 11_134_667_750_000, true),
    (8, 11_134_709_500_000, false),
    (8, 11_134_751_312_500, true),
    (8, 11_134_792_250_000, false),
    (8, 11_134_833_750_000, true),
];

/// Each test reads at the end of its edges, or at the time it names.
fn at_end(edges: &[(usize, u64, bool)]) -> f64 {
    read(edges, edges.last().unwrap().1)
}

#[test]
fn a_cycle_an_interrupt_moved_keeps_the_note() {
    for edges in [&DELAYED[..], &SHORTENED[..]] {
        let got = at_end(edges);
        assert!(near(got, 4000.0), "read {got}");
    }
}

#[test]
fn a_pin_that_rested_and_moved_again_keeps_when_its_last_cycle_ended() {
    // D9's cycle ended after D8's 456 Hz, so the reading is not 456 Hz.
    assert_eq!(read(&RESTED, 1_967_000_000_000), 0.0);
}

#[test]
fn a_note_half_a_percent_from_the_last_reads_from_its_second_cycle() {
    let got = read(&CLOSE, 5_183_000_000_000);
    assert!(near(got, 694.44), "read {got} before 698 Hz played a cycle");
    let got = read(&CLOSE, 5_187_000_000_000);
    assert!(near(got, 698.32), "read {got} after three cycles of 698 Hz");
}

#[test]
fn a_shorter_note_reads_from_its_first_cycle_but_a_shortened_cycle_does_not() {
    let got = at_end(&SHORTENED);
    assert!(near(got, 4000.0), "read {got}");
    let got = read(&SHORTER, 4_746_500_000_000);
    assert!(near(got, 4000.0), "read {got}");
}

#[test]
fn a_longer_note_reads_from_the_half_after_its_first_cycle_but_a_lengthened_cycle_does_not() {
    let got = at_end(&DELAYED);
    assert!(near(got, 4000.0), "read {got}");
    let got = read(&LONGER, 950_700_000_000);
    assert!(near(got, 4000.0), "read {got}");
}

#[test]
fn a_note_whose_first_cycle_leans_from_the_last_reads_from_its_second() {
    let got = at_end(&DELAYED);
    assert!(near(got, 4000.0), "read {got}");
    let got = read(&LEANS, 11_800_700_000_000);
    assert!(near(got, 3968.25), "read {got}");
}

#[test]
fn analog_write_part_way_through_the_count_reads_no_other_pitch() {
    let got = read(&PWM_REST, 9_341_488_875_000);
    assert!(near(got, 984.8), "read {got} after the first cycle");
    let got = at_end(&PWM_REST);
    assert_eq!(got, 0.0, "read {got} after the next");
    for end in [8_844_916_875_000, 8_845_940_875_000] {
        let got = at_end(&upto(&PWM_985, end));
        assert!(got == 0.0 || near(got, 976.5625), "read {got}");
    }
}

#[test]
fn an_analog_write_first_cycle_within_half_a_percent_of_the_rate_reads() {
    let got = at_end(&upto(&PWM_985, 8_844_916_875_000));
    assert!(got == 0.0 || near(got, 976.5625), "read {got}");
    let got = read(&PWM_490, 14_783_000_000_000);
    assert!(near(got, 490.196), "read {got}");
}

#[test]
fn a_start_pulse_and_one_full_cycle_read_the_note() {
    for at in [10_166_700_000_000, 10_166_800_000_000] {
        let got = read(&START, at);
        assert!(near(got, 2976.19), "read {got}");
    }
}

#[test]
fn a_first_cycle_and_the_next_read_their_mean() {
    let got = read(&FIRST_TWO, 19_152_000_000_000);
    assert!(near(got, 2717.39), "read {got}");
}

#[test]
fn a_note_two_back_on_another_pin_reads_0() {
    // While D3 plays, the note before it reads.
    let got = read(&TWO_BACK, 32_055_000_000_000);
    assert!(near(got, 437.06), "read {got}");
    assert_eq!(read(&TWO_BACK, 32_060_000_000_000), 0.0);
}

#[test]
fn a_note_played_again_after_another_pin_reads() {
    assert_eq!(read(&TWO_BACK, 32_060_000_000_000), 0.0);
    let got = read(&AGAIN, 17_110_000_000_000);
    assert!(near(got, 31.0), "read {got}");
}

#[test]
fn a_note_above_6_khz_keeps_through_its_jitter() {
    let got = read(&HIGH, 11_134_800_000_000);
    assert!(near(got, 12048.19), "read {got}");
}
