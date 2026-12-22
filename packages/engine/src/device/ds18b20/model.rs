//! The Maxim Integrated DS18B20 programmable-resolution 1-Wire digital thermometer, as a device.
//!
//! Every timing, register and electrical value cites the Maxim Integrated DS18B20 datasheet
//! (Rev 042208, 22 pp.; identical in ADI/Maxim 19-7487 Rev 6).
//!
//! The host's 1-Wire engine runs the open-drain `DQ` pin: reset detection, presence pulse,
//! write slots and read slots. This device implements the 64-bit ROM, ROM commands (`F0h`,
//! `33h`, `55h`, `CCh`, `ECh`), function commands (`44h`, `4Eh`, `BEh`, `48h`, `B8h`, `B4h`),
//! 9-byte scratchpad with CRC-8, in-state EEPROM for `TH`/`TL`/config, resolution-dependent
//! conversion timing and low-bit masking, alarm flagging, and active/standby supply current.

use orbe_model::{
    Cx, Device, Draw, Drives, Error, Levels, OneWireTarget, Params, Quantity, Sha256, Slot, State,
    Stop, Time,
};

const MS: u64 = 1_000_000_000;

/// Watch index for `DQ` (fixed `VIL = 0.8 V`, `VIH = 2.2 V` over `GND`, p. 19).
pub const WATCH_DQ: usize = 0;
/// Watch index for `V(VDD) - V(GND) > 0.1 V`, distinguishing parasite wiring (`VDD <= 0.1 V`)
/// from a low-supply brownout (`0.1 V < VDD < 3.0 V`).
pub const WATCH_VDD_PRESENT: usize = 1;

/// DS18B20 family code in ROM byte 0 (p. 6 Fig. 6).
pub const FAMILY_CODE: u8 = 0x28;
/// Largest 48-bit serial number in ROM bytes 1..=6 (p. 6 Fig. 6).
pub const SERIAL_MAX: u64 = (1u64 << 48) - 1;

/// Minimum operating supply `VDD = 3.0 V` (p. 19, DC Electrical Characteristics).
pub const MIN_SUPPLY_V: f64 = 3.0;
/// Supply-gate release threshold, 10% below `MIN_SUPPLY_V` (matching `ws2812`; the datasheet
/// gives no separate power-on-reset release voltage).
pub const RELEASE_SUPPLY_V: f64 = 2.7;

/// Standby supply current `IDDS = 750 nA` typical (p. 19, DC Electrical Characteristics).
pub const STANDBY_CURRENT_A: f64 = 750e-9;
/// Active supply current `IDD = 1.0 mA` typical during `Convert T` or `Copy Scratchpad`
/// (p. 19, DC Electrical Characteristics).
pub const ACTIVE_CURRENT_A: f64 = 1.0e-3;

/// Sensor measurement range `-55 C` to `+125 C` (p. 1, p. 4 Table 1, p. 19).
pub const TEMP_MIN_C: f64 = -55.0;
pub const TEMP_MAX_C: f64 = 125.0;

/// Power-on reset temperature register value `+85.0 C` = `0x0550` (p. 4 Table 1, p. 7).
pub const POWER_ON_TEMP_LSB: u8 = 0x50;
pub const POWER_ON_TEMP_MSB: u8 = 0x05;

/// Initial EEPROM `TH` (`+127 C`) and `TL` (`-128 C`). The datasheet specifies no factory default
/// for `TH`/`TL`; placing defaults outside `-55..+125 C` keeps the alarm flag clear across the
/// full sensor range until firmware writes thresholds.
pub const DEFAULT_TH: u8 = 0x7F;
pub const DEFAULT_TL: u8 = 0x80;

/// Power-on configuration register `0x7F` (`0 R1=1 R0=1 11111` = 12-bit resolution, p. 8 Fig. 8,
/// Table 2).
pub const DEFAULT_CONFIG: u8 = 0x7F;

/// Reserved scratchpad bytes 5, 6 and 7 (p. 7 Fig. 7: byte 5 is `0xFF`, byte 7 is `0x10`;
/// byte 6 is reserved and reads `0x0C` on Maxim DS18B20 parts).
pub const RESERVED_BYTE_5: u8 = 0xFF;
pub const RESERVED_BYTE_6: u8 = 0x0C;
pub const RESERVED_BYTE_7: u8 = 0x10;

/// Maximum conversion time `tCONV` by resolution index `(config >> 5) & 3`:
/// 9-bit 93.75 ms, 10-bit 187.5 ms, 11-bit 375 ms, 12-bit 750 ms (p. 8 Table 2, p. 20).
pub const CONV_TIME_PS: [u64; 4] = [
    93_750_000_000,
    187_500_000_000,
    375_000_000_000,
    750_000_000_000,
];

/// EEPROM write duration for `Copy Scratchpad [48h]`: 2 ms typical estimate below the datasheet
/// `tWR = 10 ms` max (p. 20, AC Electrical Characteristics; no typical is specified).
pub const COPY_TIME_PS: u64 = 2 * MS;

/// ROM commands (p. 10-11, p. 13 Fig. 11).
const CMD_SEARCH_ROM: u8 = 0xF0;
const CMD_READ_ROM: u8 = 0x33;
const CMD_MATCH_ROM: u8 = 0x55;
const CMD_SKIP_ROM: u8 = 0xCC;
const CMD_ALARM_SEARCH: u8 = 0xEC;

/// Function commands (p. 11-12 Table 3, p. 14 Fig. 12).
const CMD_CONVERT_T: u8 = 0x44;
const CMD_WRITE_SCRATCHPAD: u8 = 0x4E;
const CMD_READ_SCRATCHPAD: u8 = 0xBE;
const CMD_COPY_SCRATCHPAD: u8 = 0x48;
const CMD_RECALL_E2: u8 = 0xB8;
const CMD_READ_POWER_SUPPLY: u8 = 0xB4;

/// 1-Wire CRC-8 (`X^8 + X^5 + X^4 + 1`, init 0, LSB-first; p. 8-9 Fig. 9).
pub fn crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &byte in bytes {
        let mut b = byte;
        for _ in 0..8 {
            let mix = (crc ^ b) & 1;
            crc >>= 1;
            if mix != 0 {
                crc ^= 0x8C;
            }
            b >>= 1;
        }
    }
    crc
}

/// Deterministic 48-bit ROM serial derived from `Sha256(name)` (first 6 bytes, little-endian) so
/// multiple sensors on one bus have distinct valid ROMs without a manual serial parameter.
pub fn serial_from_name(name: &str) -> u64 {
    let mut sha = Sha256::new();
    sha.update(name.as_bytes());
    let digest = sha.finish();
    let mut bytes = [0u8; 8];
    bytes[..6].copy_from_slice(&digest[..6]);
    u64::from_le_bytes(bytes)
}

/// Builds the 8-byte lasered ROM `[0x28, serial_lo..serial_hi (6 B), crc8]` (p. 6 Fig. 6).
pub fn rom_from_serial(serial: u64) -> [u8; 8] {
    let mut rom = [0u8; 8];
    rom[0] = FAMILY_CODE;
    let le = serial.to_le_bytes();
    rom[1..7].copy_from_slice(&le[..6]);
    rom[7] = crc8(&rom[..7]);
    rom
}

/// Masks a written configuration byte to `0 R1 R0 11111` (p. 8 Fig. 8).
pub const fn mask_config(byte: u8) -> u8 {
    (byte & 0x60) | 0x1F
}

/// Encodes `temp_c` into the signed 16-bit DS18B20 temperature register (`1/16 C` units, clamped
/// to `-55..+125 C`) at resolution index `res` (`0` = 9-bit .. `3` = 12-bit), zeroing undefined
/// low bits (p. 3-4 Fig. 2 & Table 1, p. 8 Table 2).
pub fn encode_temperature(temp_c: f64, res: u8) -> i16 {
    let clamped = temp_c.clamp(TEMP_MIN_C, TEMP_MAX_C);
    let shift = 3 - (res & 3);
    let scale = f64::from(16u8 >> shift);
    ((clamped * scale).round() as i16) << shift
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchStep {
    Bit,
    Complement,
    Direction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BusState {
    Idle,
    Deselected,
    RomCmd {
        byte: u8,
        bits: u8,
    },
    Search {
        bit: u8,
        step: SearchStep,
    },
    ReadRom {
        bit: u8,
    },
    MatchRom {
        bit: u8,
    },
    FuncCmd {
        byte: u8,
        bits: u8,
    },
    WriteScratchpad {
        index: u8,
        byte: u8,
        bits: u8,
    },
    ReadScratchpad {
        snapshot: [u8; 9],
        byte: u8,
        bit: u8,
    },
    StatusPoll,
    ReadPowerSupply,
}

/// The DS18B20 device state. Fixed-size plain data (`Copy`) so checkpoint copies are a flat
/// memcpy with no heap allocations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ds18b20 {
    rom: [u8; 8],
    scratchpad: [u8; 9],
    eeprom: [u8; 3],
    alarm: bool,
    powered: bool,
    vdd_present: bool,
    bus: BusState,
    conv_end: Option<Time>,
    conv_res: u8,
    copy_end: Option<Time>,
}

impl State for Ds18b20 {}

impl Ds18b20 {
    /// Builds a DS18B20 with the given 48-bit serial at power-on (unpowered until the host
    /// supply gate switches on).
    pub fn with_serial(serial: u64) -> Ds18b20 {
        let eeprom = [DEFAULT_TH, DEFAULT_TL, DEFAULT_CONFIG];
        let mut dev = Ds18b20 {
            rom: rom_from_serial(serial & SERIAL_MAX),
            scratchpad: [0; 9],
            eeprom,
            alarm: false,
            powered: false,
            vdd_present: false,
            bus: BusState::Idle,
            conv_end: None,
            conv_res: 3,
            copy_end: None,
        };
        dev.reset_volatile();
        dev
    }

    /// The device's 64-bit ROM code.
    #[cfg(test)]
    pub fn rom(&self) -> [u8; 8] {
        self.rom
    }

    /// The device's current 9-byte scratchpad.
    #[cfg(test)]
    pub fn scratchpad(&self) -> [u8; 9] {
        self.scratchpad
    }

    /// Whether the alarm flag is currently set.
    #[cfg(test)]
    pub fn alarm(&self) -> bool {
        self.alarm
    }

    fn reset_volatile(&mut self) {
        self.scratchpad[0] = POWER_ON_TEMP_LSB;
        self.scratchpad[1] = POWER_ON_TEMP_MSB;
        self.scratchpad[2] = self.eeprom[0];
        self.scratchpad[3] = self.eeprom[1];
        self.scratchpad[4] = mask_config(self.eeprom[2]);
        self.scratchpad[5] = RESERVED_BYTE_5;
        self.scratchpad[6] = RESERVED_BYTE_6;
        self.scratchpad[7] = RESERVED_BYTE_7;
        self.recompute_crc();
        self.alarm = false;
        self.bus = BusState::Idle;
        self.conv_end = None;
        self.copy_end = None;
    }

    fn recompute_crc(&mut self) {
        self.scratchpad[8] = crc8(&self.scratchpad[..8]);
    }

    fn resolution_index(&self) -> u8 {
        (self.scratchpad[4] >> 5) & 0x03
    }

    fn rom_bit(&self, bit: u8) -> bool {
        let byte = usize::from(bit >> 3);
        let shift = bit & 7;
        (self.rom[byte] >> shift) & 1 != 0
    }

    fn finish_conversion(&mut self, temp_c: f64) {
        let raw = encode_temperature(temp_c, self.conv_res);
        let [lsb, msb] = raw.to_le_bytes();
        self.scratchpad[0] = lsb;
        self.scratchpad[1] = msb;
        // Alarm comparison uses bits 11..4 of the temperature register as signed 8-bit integer C
        // against signed TH and TL (p. 4-5, "Alarm Signaling").
        let temp_int = (raw >> 4) as i8;
        let th = self.scratchpad[2] as i8;
        let tl = self.scratchpad[3] as i8;
        self.alarm = temp_int >= th || temp_int <= tl;
        self.recompute_crc();
        self.conv_end = None;
    }

    fn handle_rom_cmd(&mut self, cmd: u8) {
        self.bus = match cmd {
            CMD_SEARCH_ROM => BusState::Search {
                bit: 0,
                step: SearchStep::Bit,
            },
            CMD_ALARM_SEARCH => {
                if self.alarm {
                    BusState::Search {
                        bit: 0,
                        step: SearchStep::Bit,
                    }
                } else {
                    BusState::Deselected
                }
            }
            CMD_READ_ROM => BusState::ReadRom { bit: 0 },
            CMD_MATCH_ROM => BusState::MatchRom { bit: 0 },
            CMD_SKIP_ROM => BusState::FuncCmd { byte: 0, bits: 0 },
            _ => BusState::Deselected,
        };
    }

    fn handle_func_cmd(&mut self, cx: &mut Cx, at: Time, cmd: u8) {
        match cmd {
            CMD_CONVERT_T => {
                let res = self.resolution_index();
                let duration = CONV_TIME_PS[usize::from(res)];
                self.conv_res = res;
                self.conv_end = at.as_ps().checked_add(duration).map(Time::from_ps);
                self.bus = BusState::StatusPoll;
            }
            CMD_WRITE_SCRATCHPAD => {
                self.bus = BusState::WriteScratchpad {
                    index: 0,
                    byte: 0,
                    bits: 0,
                };
            }
            CMD_READ_SCRATCHPAD => {
                if self.conv_end.is_some_and(|end| at < end) {
                    cx.broke("converting", at);
                }
                self.bus = BusState::ReadScratchpad {
                    snapshot: self.scratchpad,
                    byte: 0,
                    bit: 0,
                };
            }
            CMD_COPY_SCRATCHPAD => {
                self.eeprom.copy_from_slice(&self.scratchpad[2..5]);
                self.copy_end = at.as_ps().checked_add(COPY_TIME_PS).map(Time::from_ps);
                self.bus = BusState::StatusPoll;
            }
            CMD_RECALL_E2 => {
                self.scratchpad[2] = self.eeprom[0];
                self.scratchpad[3] = self.eeprom[1];
                self.scratchpad[4] = mask_config(self.eeprom[2]);
                self.recompute_crc();
                self.bus = BusState::StatusPoll;
            }
            CMD_READ_POWER_SUPPLY => {
                self.bus = BusState::ReadPowerSupply;
            }
            _ => {
                self.bus = BusState::Idle;
            }
        }
    }
}

impl Device for Ds18b20 {
    const WORLD: &'static [Quantity] = &[Quantity::Temperature];
    const MIN_SUPPLY_V: Option<f64> = Some(MIN_SUPPLY_V);
    const RELEASE_SUPPLY_V: Option<f64> = Some(RELEASE_SUPPLY_V);

    fn new(params: &Params<'_>) -> Result<Ds18b20, Error> {
        let serial = match params.int("serial") {
            None => 0,
            Some(value) if value >= 0 && (value as u64) <= SERIAL_MAX => value as u64,
            Some(_) => return Err(Error("ds18b20 serial must fit in 48 bits")),
        };
        Ok(Ds18b20::with_serial(serial))
    }

    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        let next = match (self.conv_end, self.copy_end) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let at = next.filter(|&at| at <= limit)?;
        if self.conv_end == Some(at) {
            self.finish_conversion(cx.world(Quantity::Temperature));
        }
        if self.copy_end == Some(at) {
            self.copy_end = None;
        }
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        Drives::OFF
    }

    fn draw(&self) -> Draw {
        if !self.powered {
            return Draw::NONE;
        }
        let amps = if self.conv_end.is_some() || self.copy_end.is_some() {
            ACTIVE_CURRENT_A
        } else {
            STANDBY_CURRENT_A
        };
        Draw {
            amps,
            holds_above_v: MIN_SUPPLY_V,
        }
    }

    fn supply_released(&mut self) {
        self.powered = false;
        self.reset_volatile();
    }

    fn supply_powered(&mut self, levels: Levels) {
        self.powered = true;
        self.vdd_present = levels.high(WATCH_VDD_PRESENT);
    }

    fn input(&mut self, _cx: &mut Cx, _at: Time, levels: Levels) {
        self.vdd_present = levels.high(WATCH_VDD_PRESENT);
    }
}

impl OneWireTarget for Ds18b20 {
    fn reset(&mut self, cx: &mut Cx, at: Time) -> bool {
        if !self.powered {
            if !self.vdd_present {
                cx.unmodeled("parasite_power", at);
            }
            self.bus = BusState::Idle;
            return false;
        }
        self.bus = BusState::RomCmd { byte: 0, bits: 0 };
        true
    }

    fn next_slot(&self) -> Slot {
        if !self.powered {
            return Slot::Ignore;
        }
        match self.bus {
            BusState::Idle | BusState::Deselected => Slot::Ignore,
            BusState::RomCmd { .. }
            | BusState::MatchRom { .. }
            | BusState::FuncCmd { .. }
            | BusState::WriteScratchpad { .. } => Slot::Write,
            BusState::Search { bit, step } => {
                let rom_bit = self.rom_bit(bit);
                match step {
                    SearchStep::Bit => Slot::Read(rom_bit),
                    SearchStep::Complement => Slot::Read(!rom_bit),
                    SearchStep::Direction => Slot::Write,
                }
            }
            BusState::ReadRom { bit } => Slot::Read(self.rom_bit(bit)),
            BusState::ReadScratchpad {
                snapshot,
                byte,
                bit,
            } => Slot::Read(((snapshot[usize::from(byte)] >> bit) & 1) != 0),
            BusState::StatusPoll => Slot::Read(self.conv_end.is_none() && self.copy_end.is_none()),
            BusState::ReadPowerSupply => Slot::Read(true),
        }
    }

    fn write_bit(&mut self, cx: &mut Cx, at: Time, bit: bool) {
        if !self.powered {
            return;
        }
        match self.bus {
            BusState::RomCmd { mut byte, mut bits } => {
                if bit {
                    byte |= 1 << bits;
                }
                bits += 1;
                if bits < 8 {
                    self.bus = BusState::RomCmd { byte, bits };
                } else {
                    self.handle_rom_cmd(byte);
                }
            }
            BusState::Search {
                bit: idx,
                step: SearchStep::Direction,
            } => {
                if bit != self.rom_bit(idx) {
                    self.bus = BusState::Deselected;
                } else if idx + 1 < 64 {
                    self.bus = BusState::Search {
                        bit: idx + 1,
                        step: SearchStep::Bit,
                    };
                } else {
                    self.bus = BusState::FuncCmd { byte: 0, bits: 0 };
                }
            }
            BusState::MatchRom { bit: idx } => {
                if bit != self.rom_bit(idx) {
                    self.bus = BusState::Deselected;
                } else if idx + 1 < 64 {
                    self.bus = BusState::MatchRom { bit: idx + 1 };
                } else {
                    self.bus = BusState::FuncCmd { byte: 0, bits: 0 };
                }
            }
            BusState::FuncCmd { mut byte, mut bits } => {
                if bit {
                    byte |= 1 << bits;
                }
                bits += 1;
                if bits < 8 {
                    self.bus = BusState::FuncCmd { byte, bits };
                } else {
                    self.handle_func_cmd(cx, at, byte);
                }
            }
            BusState::WriteScratchpad {
                index,
                mut byte,
                mut bits,
            } => {
                if bit {
                    byte |= 1 << bits;
                }
                bits += 1;
                if bits < 8 {
                    self.bus = BusState::WriteScratchpad { index, byte, bits };
                } else {
                    let stored = if index == 2 { mask_config(byte) } else { byte };
                    self.scratchpad[2 + usize::from(index)] = stored;
                    self.recompute_crc();
                    if index + 1 < 3 {
                        self.bus = BusState::WriteScratchpad {
                            index: index + 1,
                            byte: 0,
                            bits: 0,
                        };
                    } else {
                        self.bus = BusState::Idle;
                    }
                }
            }
            _ => {}
        }
    }

    fn read_done(&mut self, _cx: &mut Cx, _at: Time) {
        if !self.powered {
            return;
        }
        match self.bus {
            BusState::Search { bit, step } => {
                self.bus = match step {
                    SearchStep::Bit => BusState::Search {
                        bit,
                        step: SearchStep::Complement,
                    },
                    SearchStep::Complement => BusState::Search {
                        bit,
                        step: SearchStep::Direction,
                    },
                    SearchStep::Direction => BusState::Idle,
                };
            }
            BusState::ReadRom { bit } => {
                self.bus = if bit + 1 < 64 {
                    BusState::ReadRom { bit: bit + 1 }
                } else {
                    BusState::FuncCmd { byte: 0, bits: 0 }
                };
            }
            BusState::ReadScratchpad {
                snapshot,
                byte,
                bit,
            } => {
                if bit + 1 < 8 {
                    self.bus = BusState::ReadScratchpad {
                        snapshot,
                        byte,
                        bit: bit + 1,
                    };
                } else if byte + 1 < 9 {
                    self.bus = BusState::ReadScratchpad {
                        snapshot,
                        byte: byte + 1,
                        bit: 0,
                    };
                } else {
                    self.bus = BusState::Idle;
                }
            }
            BusState::StatusPoll => {}
            BusState::ReadPowerSupply => {
                self.bus = BusState::Idle;
            }
            _ => {}
        }
    }
}
