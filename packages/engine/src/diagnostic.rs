use orbe_mcu::{FlashRefusal, ResetReason, Setting, Unsupported};
use orbe_model::Time;

use crate::netlist::{Average, Basis, MIN_GAP_PS};

use std::borrow::Cow;
use std::num::NonZeroU64;

use serde::{Serialize, Serializer};

use crate::blob::{Role, Sha256, Source};
use crate::name::{Name, NameError, Ref};
use crate::world::Quantity;

/// `Error` means the engine has no trustworthy result.
/// `Warning` means the result stands and the circuit still has a problem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

/// Which numeric rule a netlist value broke. It serializes as its snake_case name alone, so
/// [`ValueRule::Range`] is `"range"` whatever its bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ValueRule {
    Positive,
    FiniteReciprocal,
    /// `n*VT` is not normal, or `vcrit` is not finite and positive.
    /// On a zener, `nbvt` is not normal, or `Isb` or its `vcrit` is not.
    FiniteJunction,
    /// `bounce.window` is less than `2 * max_bounces * MIN_GAP_PS`.
    BounceRoom,
    NonNegative,
    /// Not inside `(0, 1)`.
    Fraction,
    /// Not at least 0 and below 1. Zero is allowed. One is not.
    BelowOne,
    /// A threshold's `low` is above its `high`.
    AboveHigh,
    /// A relay's `drop_out_current` is at or above its `pull_in_current`.
    Hysteresis,
    /// A zener's `zener_impedance` does not exceed `series_resistance + breakdown_resistance`.
    AboveResistance,
    /// A zener's `zener_voltage` does not exceed `zener_current` times those two resistances.
    AboveDrop,
    /// A fuse byte selects a mode the model does not run.
    Unsupported,
    /// A device event's integer is outside its span, such as a touch coordinate outside 0 to
    /// 4095.
    Span,
    /// An LED count is outside 1 to 1024.
    Leds,
    /// A `ws2812`'s `dout.delay` is past 1 µs.
    Delay,
    /// A value is outside its field's own bounds, which the message names in the field's unit.
    Range(Bounds),
    /// A world-driven field's curve is not finite at an end of its quantity's range.
    Finite,
    /// A linear curve's two points share their world value.
    Distinct,
    /// A 1-Wire ROM serial number is past 48 bits (`2^48 - 1`).
    Serial,
    /// A quadrature encoder's `detents_per_turn` does not divide 4 times its `pulses_per_turn`,
    /// so a detent is no whole number of quarter steps.
    Detents,
    /// An ESP32-S3's `console` sends bytes to a port with no USB host (`usb_host` false).
    NoHost,
    /// A round glass has a width and a height that differ. The circle is about the glass centre,
    /// so the two sides are equal.
    Square,
}

impl ValueRule {
    fn name(self) -> &'static str {
        match self {
            ValueRule::Positive => "positive",
            ValueRule::FiniteReciprocal => "finite_reciprocal",
            ValueRule::FiniteJunction => "finite_junction",
            ValueRule::BounceRoom => "bounce_room",
            ValueRule::NonNegative => "non_negative",
            ValueRule::Fraction => "fraction",
            ValueRule::BelowOne => "below_one",
            ValueRule::AboveHigh => "above_high",
            ValueRule::Hysteresis => "hysteresis",
            ValueRule::AboveResistance => "above_resistance",
            ValueRule::AboveDrop => "above_drop",
            ValueRule::Unsupported => "unsupported",
            ValueRule::Span => "span",
            ValueRule::Leds => "leds",
            ValueRule::Delay => "delay",
            ValueRule::Range(_) => "range",
            ValueRule::Finite => "finite",
            ValueRule::Distinct => "distinct",
            ValueRule::Serial => "serial",
            ValueRule::Detents => "detents",
            ValueRule::NoHost => "no_host",
            ValueRule::Square => "square",
        }
    }
}

impl Serialize for ValueRule {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// The bounds a [`ValueRule::Range`] value had to sit in, so its message names the field's own
/// quantity, unit and ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bounds {
    /// The range of a world quantity's row of the table, both ends included: a world value, or
    /// the world end of a part's curve.
    World(Quantity),
    /// A whole number of picoseconds from `min_ps` to `max_ps`, both included, which the
    /// message prints in seconds.
    Time { min_ps: u64, max_ps: u64 },
    /// 0 (false) or 1 (true).
    Bool,
    /// From `min` to `max` in `unit`, both included. `None` leaves an end open.
    Span {
        unit: &'static str,
        min: Option<f64>,
        max: Option<f64>,
    },
}

impl Bounds {
    /// The text after `"{part} {field} is "` for a value of `value` in the field's unit.
    fn message(self, value: f64) -> String {
        match self {
            Bounds::World(quantity) => {
                let row = quantity.row();
                format!(
                    "{} {}; {} must be from {} to {} {}",
                    number_text(value),
                    row.unit,
                    row.name,
                    number_text(row.min),
                    number_text(row.max),
                    row.unit
                )
            }
            Bounds::Time { min_ps, max_ps } => format!(
                "{} s; it must be from {} s to {} s, in whole picoseconds",
                seconds_text(value),
                seconds_text(min_ps as f64),
                seconds_text(max_ps as f64)
            ),
            Bounds::Bool => format!("{}; it must be 0 or 1", number_text(value)),
            Bounds::Span { unit, min, max } => {
                let end = |v: f64| format!("{} {unit}", number_text(v));
                let requirement = match (min, max) {
                    (Some(min), Some(max)) => {
                        format!("from {} to {}", number_text(min), end(max))
                    }
                    (Some(min), None) => format!("at least {}", end(min)),
                    (None, Some(max)) => format!("at most {}", end(max)),
                    (None, None) => "finite".to_string(),
                };
                format!("{}; it must be {requirement}", end(value))
            }
        }
    }
}

/// `ps` picoseconds in seconds, with no trailing `.0`.
fn seconds_text(ps: f64) -> String {
    let text = number_text(ps / 1e12);
    match text.strip_suffix(".0") {
        Some(whole) => whole.to_string(),
        None => text,
    }
}

/// Which rule a world quantity's name broke.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorldRule {
    /// The name is not a quantity of the table.
    Unknown,
    /// A part reads a quantity the netlist's `world` does not declare.
    Undeclared,
    /// A B-equation curve reads a quantity other than temperature.
    Temperature,
    /// A power curve reads a quantity whose range goes below 0, where `w / x` is negative.
    NonNegative,
}

/// Why `firmware` is not a program for the part's flash.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareRule {
    /// The line is not an Intel HEX record: no `:`, a digit that is not hexadecimal, or a
    /// length that does not match its byte count or its type.
    Record,
    /// The record's bytes do not sum to 0.
    Checksum,
    /// A record type other than 00 to 05.
    RecordType,
    /// A record after the end-of-file record.
    AfterEnd,
    /// No end-of-file record.
    NoEnd,
    /// No data record, so the flash is erased: an `.eep` of a sketch with no EEPROM data, for
    /// one, which holds only the end-of-file record.
    Empty,
    /// A data byte at or past the end of the flash.
    PastFlash,
    /// A data byte an earlier record already placed, or an ELF segment on a byte of memory
    /// an earlier segment reaches.
    Overlap,
    /// Not a 32-bit little-endian Xtensa ELF executable with a loadable segment, or a header,
    /// segment or symbol table that runs past the file.
    Elf,
    /// An ELF or app segment outside the memory a program may load into, or an entry outside
    /// the segments in code memory.
    Unmapped,
    /// A flash region past the end of the flash, or on a byte an earlier region placed.
    Region,
    /// A flash with no partition table, no app partition the bootloader would pick, a set
    /// otadata, or an app image that is not one for the chip or fails its checksum or hash.
    Image,
    /// A `rom` that is not the one ROM the model runs, `rom` absent with `firmware.flash`, or
    /// `rom` present with `firmware.elf`.
    Rom,
}

/// Why a blob a netlist names is not there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlobRule {
    /// No blob is filed under its hash.
    Missing,
    /// The blob filed under its hash hashes to another digest.
    Hash,
    /// The blob has another length than the netlist's `bytes`.
    Length,
}

/// Which rule a transient analysis broke.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisRule {
    Positive,
    /// `max_step_ps` is below 1000, the first step of a segment.
    #[serde(rename = "step_under_1ns")]
    StepUnder1ns,
    /// `max_step_ps` is greater than `stop_ps`.
    StepOverStop,
    /// `grid_ps` is below 1000.
    #[serde(rename = "grid_under_1ns")]
    GridUnder1ns,
    /// `grid_ps` is greater than `stop_ps`.
    GridOverStop,
}

/// Which rule a schedule event broke. A switch, a `steps` source, a potentiometer, a
/// `serial` source, and a device event such as a `cst816` touch share it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleRule {
    /// The event is at t = 0, where the operating point already holds `initial`.
    AtZero,
    /// The event does not change the value in force.
    SameState,
    /// The event is not strictly after the previous event.
    NotIncreasing,
    /// The event is less than `MIN_GAP_PS` after the previous event's last possible edge.
    TooClose,
    /// The event ends past the largest `u64` picosecond. For a switch that is the end of its
    /// bounce window.
    Overflow,
    /// The event starts before the previous serial event ends.
    Overlap,
}

/// Which rule a source waveform's time broke.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WaveformRule {
    /// The first jump is at t = 0, where the operating point already holds `initial`.
    AtZero,
    /// Two jumps are less than `MIN_GAP_PS` apart.
    TooClose,
    /// The first fall is past the largest `u64` picosecond.
    Overflow,
    /// `mark` and `space` are the same SI value, so the line never changes.
    Equal,
}

/// Which rule of its protocol a chip saw broken. The chip drops what broke it, except an
/// HD44780 bus timing or contrast rule: that cycle still runs, and the glass shows what it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolRule {
    /// A command the model does not run: a command word cut short by a release of CS, phases
    /// past the command word, an opcode other than the one that command takes, data lanes that
    /// do not match that opcode, too few parameter bytes, or a window past the panel.
    Command,
    /// Pixels while the pixel format is not 16 bits.
    PixelFormat,
    /// An I2C target's SDA change came due while SCL was high, so SDA stayed.
    SdaWhileSclHigh,
    /// A bit whose high or low sat outside the timing windows.
    Bit,
    /// A read that came sooner than the sensor answers one: inside its warm-up after power-on,
    /// or before its minimum interval after the last read it answered.
    Interval,
    /// `CSB` was low, so the part is in SPI mode and does not answer on I2C.
    Spi,
    /// `spi3w_en` was set. 3-wire SPI is not modelled.
    Spi3w,
    /// A `config` (0xF5) write arrived in normal mode and would have changed `config`, so it was
    /// ignored (BST-BMP280-DS001 §4.3.5).
    ConfigInNormal,
    /// The supply is up, and under 4.5 V. The shaft still moves, slower than at 4.8 V.
    Supply,
    /// The moving draw pulled an SG90's supply under 3.0 V. The shaft holds.
    SupplySag,
    /// A scroll command, which the model does not run. The picture stays still.
    Scroll,
    /// A read transfer from a target that answers none.
    Read,
    /// An HD44780 operation attempted in 8-bit bus mode over a 4-bit PCF8574 backpack.
    BusWidth,
    /// A 5×10 font selection on a 5×8 character LCD.
    Font,
    /// An HD44780 command or data write arrived after its internal reset's busy time and before
    /// its power-on reset wait elapsed (15 ms after VCC reaches 4.5 V), and ran.
    InitWait,
    /// A digital input sat between its guaranteed `VIL` and `VIH` thresholds longer than a normal
    /// edge transition, where the datasheet does not guarantee the logic level.
    InputLevel,
    /// An HD44780 `E` rose sooner after the last rise than the enable cycle time, tcycE.
    EnableCycle,
    /// An HD44780 `E` pulse was shorter than the enable pulse width, PWEH.
    EnableWidth,
    /// An HD44780 `RS` or `R/W` changed less than tAS before `E` rose, or its data less than
    /// tDSW before `E` fell.
    Setup,
    /// An HD44780 `RS` or `R/W` changed less than tAH after `E` fell or while `E` was high, or
    /// its data less than tH after a write's fall.
    Hold,
    /// An HD44780 display was on with `VDD - V0` under the LCD voltage floor, so its glass
    /// shows no characters.
    Contrast,
    /// An HD44780 command or data write arrived inside its internal reset's busy time (10 ms
    /// after VCC reaches 4.5 V, or the 40 ms wait below it), and was dropped.
    InitBusy,
    /// An HD44780 module ran a bus cycle with its supply under the module's minimum operating
    /// voltage.
    LowSupply,
    /// A 1-Wire sensor saw a bus reset with `VDD` at or below 0.1 V (parasite power), which is
    /// not modelled, and did not answer.
    ParasitePower,
    /// A 1-Wire temperature sensor answered `Read Scratchpad [BEh]` with stale data while a
    /// `Convert T [44h]` conversion was still running.
    Converting,
    /// An ultrasonic sensor saw a `TRIG` high pulse shorter than its 10 us minimum and ignored it.
    TriggerWidth,
    /// An `mpu6050` took a register access that turns on or reads its FIFO, which is not
    /// modelled.
    Fifo,
    /// An `mpu6050` took a register access that turns on, loads or reads its digital motion
    /// processor, which is not modelled.
    Dmp,
    /// An `mpu6050` took a write that turns on its auxiliary I2C master or bypass, which is not
    /// modelled.
    AuxI2c,
    /// An `mpu6050` took a write that turns on an interrupt or FSYNC, which is not modelled. Its
    /// INT pin stays undriven.
    Interrupt,
    /// An `mpu6050` took a write that turns on low-power cycling or puts an axis in standby, which
    /// is not modelled. Every axis keeps sampling.
    LowPower,
    /// An `mpu6050` took a write that turns on a self-test, which is not modelled. The axes read
    /// their inputs.
    SelfTest,
    /// A TFT controller took a command inside a wait its sheet sets after a reset, `SWRESET`,
    /// `SLPIN` or `SLPOUT`. The command still runs.
    Timing,
    /// A TFT controller took a transaction it cannot read on 4-wire SPI: a phase on more than
    /// one lane, data on more than one lane, or bits that are not whole bytes.
    Bus,
}

impl ProtocolRule {
    pub(crate) const ALL: [ProtocolRule; 34] = [
        ProtocolRule::Command,
        ProtocolRule::PixelFormat,
        ProtocolRule::SdaWhileSclHigh,
        ProtocolRule::Bit,
        ProtocolRule::Interval,
        ProtocolRule::Spi,
        ProtocolRule::Spi3w,
        ProtocolRule::ConfigInNormal,
        ProtocolRule::Supply,
        ProtocolRule::SupplySag,
        ProtocolRule::Scroll,
        ProtocolRule::Read,
        ProtocolRule::BusWidth,
        ProtocolRule::Font,
        ProtocolRule::InitWait,
        ProtocolRule::InputLevel,
        ProtocolRule::EnableCycle,
        ProtocolRule::EnableWidth,
        ProtocolRule::Setup,
        ProtocolRule::Hold,
        ProtocolRule::Contrast,
        ProtocolRule::InitBusy,
        ProtocolRule::LowSupply,
        ProtocolRule::ParasitePower,
        ProtocolRule::Converting,
        ProtocolRule::TriggerWidth,
        ProtocolRule::Fifo,
        ProtocolRule::Dmp,
        ProtocolRule::AuxI2c,
        ProtocolRule::Interrupt,
        ProtocolRule::LowPower,
        ProtocolRule::SelfTest,
        ProtocolRule::Timing,
        ProtocolRule::Bus,
    ];

    /// Its place in [`ALL`](Self::ALL).
    pub(crate) const fn index(self) -> usize {
        self as usize
    }

    /// The rule a device names in `Cx::broke`, by its name in `diagnostics.json`.
    pub(crate) fn named(name: &str) -> Option<ProtocolRule> {
        match name {
            "command" => Some(ProtocolRule::Command),
            "pixel_format" => Some(ProtocolRule::PixelFormat),
            "sda_while_scl_high" => Some(ProtocolRule::SdaWhileSclHigh),
            "bit" => Some(ProtocolRule::Bit),
            "interval" => Some(ProtocolRule::Interval),
            "spi" => Some(ProtocolRule::Spi),
            "spi3w" => Some(ProtocolRule::Spi3w),
            "config_in_normal" => Some(ProtocolRule::ConfigInNormal),
            "supply" => Some(ProtocolRule::Supply),
            "supply_sag" => Some(ProtocolRule::SupplySag),
            "scroll" => Some(ProtocolRule::Scroll),
            "read" => Some(ProtocolRule::Read),
            "bus_width" => Some(ProtocolRule::BusWidth),
            "font" => Some(ProtocolRule::Font),
            "init_wait" => Some(ProtocolRule::InitWait),
            "input_level" => Some(ProtocolRule::InputLevel),
            "enable_cycle" => Some(ProtocolRule::EnableCycle),
            "enable_width" => Some(ProtocolRule::EnableWidth),
            "setup" => Some(ProtocolRule::Setup),
            "hold" => Some(ProtocolRule::Hold),
            "contrast" => Some(ProtocolRule::Contrast),
            "init_busy" => Some(ProtocolRule::InitBusy),
            "low_supply" => Some(ProtocolRule::LowSupply),
            "parasite_power" => Some(ProtocolRule::ParasitePower),
            "converting" => Some(ProtocolRule::Converting),
            "trigger_width" => Some(ProtocolRule::TriggerWidth),
            "fifo" => Some(ProtocolRule::Fifo),
            "dmp" => Some(ProtocolRule::Dmp),
            "aux_i2c" => Some(ProtocolRule::AuxI2c),
            "interrupt" => Some(ProtocolRule::Interrupt),
            "low_power" => Some(ProtocolRule::LowPower),
            "self_test" => Some(ProtocolRule::SelfTest),
            "timing" => Some(ProtocolRule::Timing),
            "bus" => Some(ProtocolRule::Bus),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Diagnostic {
    /// JSON is malformed or does not match the v0 schema.
    NetlistSyntax {
        path: String,
        line: usize,
        column: usize,
        detail: String,
    },
    /// `version` is not one this engine reads. `supported` is every version it reads.
    NetlistVersion {
        found: u64,
        supported: &'static [u64],
    },
    /// A name breaks the grammar, or a part is named `net`.
    NetlistName {
        path: String,
        name: String,
        problem: NameError,
    },
    /// Two parts, or two nets, share a name.
    NetlistDuplicate { name: Ref },
    /// A pin names a net that is not in `nets`.
    NetlistUnknownNet { pin: Ref, net: String },
    /// A part's pin keys differ from its kind's pin set.
    NetlistPins {
        part: Ref,
        missing: Vec<&'static str>,
        unexpected: Vec<String>,
    },
    /// A value's `unit` is not the unit its field is measured in.
    NetlistUnit {
        part: Ref,
        field: Cow<'static, str>,
        expected: &'static str,
        found: String,
    },
    /// A value is outside its field's domain.
    NetlistValue {
        part: Ref,
        field: Cow<'static, str>,
        value: f64,
        rule: ValueRule,
    },
    /// A part's `firmware` is not a program for its flash. `line` is 1-based, `None` when no
    /// one line is at fault.
    NetlistFirmware {
        part: Ref,
        line: Option<usize>,
        rule: FirmwareRule,
    },
    /// A blob the part names in its `role` field is missing, or is not the blob it names.
    /// `bytes` is the netlist's length, and `found` the blob's when one was filed.
    NetlistBlob {
        part: Ref,
        role: Role,
        sha256: Sha256,
        rule: BlobRule,
        bytes: u64,
        found: Option<u64>,
        source: Source,
    },
    /// `pin` is on net `found`, and its kind ties it to `with`, on net `expected`.
    NetlistSameNet {
        pin: Ref,
        with: Ref,
        found: Name,
        expected: Name,
    },
    /// `ground` names a net that is not in `nets`.
    NetlistGround { net: String },
    /// A transient analysis field breaks a rule.
    NetlistAnalysis {
        field: &'static str,
        value: u64,
        rule: AnalysisRule,
    },
    /// `field[event]` breaks a schedule rule. `field` is `events`, `voltage.events`,
    /// `current.events`, or `position.events`. `end_ps` is the previous event's end. Only an
    /// `overlap` message reads either one. `data` does not hold them.
    NetlistSchedule {
        part: Ref,
        field: &'static str,
        event: usize,
        rule: ScheduleRule,
        end_ps: u64,
    },
    /// A world quantity's name breaks a rule. `part` is the part whose field reads it, or `None`
    /// for a name in `world`.
    NetlistWorld {
        part: Option<Ref>,
        field: Cow<'static, str>,
        name: String,
        rule: WorldRule,
    },
    /// A source waveform's time field breaks a rule. `field` is owned when it names one event.
    NetlistWaveform {
        part: Ref,
        field: Cow<'static, str>,
        value: u64,
        rule: WaveformRule,
    },
    /// The net has no DC path to ground. Its voltage is held only by gmin.
    NetFloating { net: Ref },
    /// A chip that runs firmware whose supply pins reach no voltage or current source, so it
    /// stays off for the whole run. `pins` are its supply pins, as its kind names them.
    NoSupply { part: Ref, pins: Vec<&'static str> },
    /// A voltage source's `p` and `n` are both on `net`, so the circuit shorts it.
    NetShort { part: Ref, net: Ref },
    /// The MNA matrix is singular at `unknown`.
    SolverSingular { at: Time, unknown: Ref },
    /// A solution component or an observed quantity is not finite.
    SolverNonFinite { at: Time, unknown: Ref },
    /// The dense system has more unknowns than it will allocate.
    SolverTooLarge {
        at: Time,
        unknowns: usize,
        limit: usize,
    },
    /// The run accepted `limit` steps and had not reached its stop.
    SolverStepLimit { at: Time, limit: u64 },
    /// The linear solves toward the step after `at`, the last accepted step, took more than
    /// `limit` multiply-adds.
    SolverStepWork { at: Time, limit: u64 },
    /// The chips kept changing state for `rounds` solves at one time. `chips` changed in the last.
    ChipUnsettled {
        at: Time,
        chips: Vec<Ref>,
        rounds: u32,
    },
    /// `part`'s supply gate closed sixteen cycles in a row, each shorter than 10 us.
    /// `period_ps` is the last of those cycles. `net` is that supply. It ends the run.
    ChipSupplyCycling {
        part: Ref,
        net: Ref,
        at: Time,
        period_ps: u64,
    },
    /// A chip saw `rule` broken, first at `at`.
    ChipProtocol {
        part: Ref,
        at: Time,
        rule: ProtocolRule,
    },
    /// A chip whose CS and SCLK sit on `sender`'s nets dropped an SPI transaction whose data
    /// lanes are not on its own data pins, first at `at`.
    ChipLinkMiswired { part: Ref, at: Time, sender: Name },
    /// A chip's `peripheral` sent a `kind` record on `pin`, whose net also reaches `other`,
    /// which does not take that record kind on that pin. It ends the run.
    ChipLinkUnsupported {
        pin: Ref,
        other: Ref,
        at: Time,
        peripheral: &'static str,
        kind: LinkKind,
    },
    /// A chip's `peripheral` sent a `kind` record on `pin`, but the level it reaches `other`
    /// with on `net`, through the resistors on the line, breaks that input's `limit`. An input
    /// that would not read the level as sent, past its VIH or VIL, does not take the record,
    /// as the part ignores data it cannot read. One past its rating still takes it while it is
    /// powered. The run goes on. Once per net and level, at the first such record.
    ChipLinkLevels(Box<LinkLevels>),
    /// `pin` floats at `at`: it is an input with its pull-up off, no DC path joins `net` to a
    /// supply or to ground but the chip's own leakage, and its firmware has taken in its level
    /// since it last became such an input, alone or with the rest of its port. Once per pin.
    ChipFloatingInput { pin: Ref, net: Ref, at: Time },
    /// A chip's core reached `op` at `pc`, which the model does not run there. `reason` says
    /// what is missing. It ends the run.
    ChipUnsupportedInstruction {
        part: Ref,
        at: Time,
        op: &'static str,
        reason: Unsupported,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's core fetched code at `pc`, where the model maps no memory. It ends the run.
    ChipUnmappedFetch {
        part: Ref,
        at: Time,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's core reached a jump to itself at `pc` that nothing can take it out of: every
    /// enabled interrupt at or below the core's level, no source on the NMI, and no watchdog
    /// running. It ends the run.
    ChipHalted {
        part: Ref,
        at: Time,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's firmware started a `peripheral` transfer from the store at `pc` with `setting`,
    /// or set `setting` on `peripheral` there, which the model does not run. It ends the run.
    ChipUnsupportedSetting {
        part: Ref,
        at: Time,
        peripheral: &'static str,
        setting: Setting,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A stage of a chip's watchdog ran out and reset `reset`, the CPU, the system or the RTC
    /// domain. It ends the run.
    ChipWatchdog {
        part: Ref,
        at: Time,
        watchdog: &'static str,
        stage: u8,
        reset: &'static str,
    },
    /// A chip's firmware started an eFuse program command from the store at `pc`, which would
    /// burn eFuses. It ends the run.
    ChipEfuseProgram {
        part: Ref,
        at: Time,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's firmware sent its flash `command` from the store at `pc`, which the model
    /// refuses for `reason`. `command` is `None` when no one command byte went. It ends the run.
    ChipFlashCommand {
        part: Ref,
        at: Time,
        command: Option<u8>,
        reason: FlashRefusal,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's firmware picked a CPU clock the model does not run from the store at `pc`. It
    /// ends the run.
    ChipUnsupportedClock {
        part: Ref,
        at: Time,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's firmware reset the chip from the store at `pc`. The model does not run the boot
    /// ROM, so the chip stays in reset to the end of the run.
    ChipRestart {
        part: Ref,
        at: Time,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A push or a frame store from `pc` found the stack pointer at `sp`, under the chip's RAM.
    /// The firmware's stack ran out of RAM and its pushes overwrite the registers below it. The
    /// run goes on, as the chip does.
    ChipStackOverflow {
        part: Ref,
        at: Time,
        sp: u32,
        pc: u32,
        symbol: Option<String>,
    },
    /// A chip's firmware reset the chip from the store at `pc` after recording `reason`, or no
    /// reason the model can read. It ends the run.
    ChipFaultRestart {
        part: Ref,
        at: Time,
        reason: ResetReason,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's supply returned after power loss, and power-on restart is not simulated yet. It
    /// ends the run.
    ChipPowerOnRestart { part: Ref, at: Time },
    /// A chip's core loaded from `address` from `pc`, in a cache window where the MMU maps no
    /// flash. It ends the run.
    ChipUnmappedLoad {
        part: Ref,
        at: Time,
        address: u32,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's core loaded from or stored to `address` from `pc`, in an MMU slot mapped past the
    /// end of the 8 MB PSRAM. It ends the run.
    ChipPsramPastEnd {
        part: Ref,
        at: Time,
        address: u32,
        write: bool,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's firmware read or wrote `register` at `address`, which the model keeps no state
    /// for, first at `at` from `pc`, with a write when `write` is set. A read gives 0 and a
    /// write is dropped.
    ChipUnmodeledRegister {
        part: Ref,
        at: Time,
        address: u32,
        register: String,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
        write: bool,
        /// The register keeps the write, and the model does not run what it does.
        kept: bool,
    },
    /// The grid gives more rows than the trace holds, found before the first solve, when
    /// `at` is `None`. The test-only step-rows mode can also fill the trace and refuse the
    /// next step. Then `at` is that step, and the rows already written stay.
    TraceTooLarge {
        rows: u64,
        limit: usize,
        columns: usize,
        at: Option<Time>,
    },
    /// The row at `at` did not solve, twice, so it is the line between the accepted steps at
    /// `from` and `to`.
    TraceRowInterpolated { at: Time, from: Time, to: Time },
    /// Newton found no operating point.
    SolverConvergence {
        at: Time,
        /// The junction that failed worst in the last iteration, else the unknown.
        unknown: Ref,
        /// Newton iterations over every attempt.
        iterations: u32,
        /// Smallest extra node conductance that converged, in siemens.
        gmin: Option<f64>,
        /// Largest source scale that converged, from 0 to 1.
        source_scale: f64,
        solve: Solve,
    },
    /// A rated current went over its limit.
    RatingCurrent(Box<Excursion>),
    /// A rated power went over its limit.
    RatingPower(Box<Excursion>),
    /// A chip pin's voltage left its rated window.
    RatingVoltage(VoltageExcursion),
    /// A chip's supply pin dropped between unpowered and its datasheet minimum.
    RatingSupplyLow(SupplyExcursion),
    /// A linear regulator was held at its current limit and its output sagged.
    RegulatorCurrentLimit(CurrentLimitExcursion),
    /// The world's temperature left a part's operating temperature range.
    RatingTemperature(TemperatureExcursion),
    /// A MOSFET was reverse-biased past its body diode's forward voltage, which the model omits.
    MosfetBodyDiode(BodyDiodeExcursion),
    /// An HTTP request got 404 or 405, which no route matched, or 400, 408, 417 or 501, which
    /// the router refused before a route could answer. Once per method, host and path.
    NetworkHttp {
        at: Time,
        method: String,
        host: String,
        path: String,
        status: u16,
    },
    /// A station sent a TLS alert. Once per host.
    NetworkTls { at: Time, host: String },
    /// A station looked up a name the network's DNS does not answer and got NXDOMAIN. Once
    /// per name. `part` is the chip whose MAC the station is, when one chip has it.
    NetworkDns {
        at: Time,
        part: Option<Ref>,
        name: String,
    },
    /// A station or the access point gave up the WPA2 handshake with reason 15, because no
    /// answer of the station's carried a MIC under the network's passphrase. Once per station.
    NetworkJoin { at: Time, part: Option<Ref> },
    /// A station sent to an address no host on the network answers, which the router drops,
    /// since it forwards nothing. Once per address. `part` is the chip whose MAC the station
    /// is, when one chip has it.
    NetworkUnreachable {
        at: Time,
        part: Option<Ref>,
        ip: String,
    },
}

/// Which record kind [`Diagnostic::ChipLinkUnsupported`] could not route faithfully, or
/// [`Diagnostic::ChipLinkLevels`] found a level of. A `Duty` record drives real pin edges, so
/// only its levels warn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Spi,
    Pulses,
    Duty,
}

/// A record level [`Diagnostic::ChipLinkLevels`] found an input would not read.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkLevels {
    pub pin: Ref,
    pub other: Ref,
    pub net: Ref,
    pub at: Time,
    pub peripheral: &'static str,
    pub kind: LinkKind,
    pub level: LinkLevel,
    /// Volt over the input's ground: the level the input sees.
    pub volts: f64,
    pub limit: LinkLimit,
    /// Volt over the input's ground: the limit it breaks.
    pub limit_volts: f64,
}

/// The sender's level [`Diagnostic::ChipLinkLevels`] checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkLevel {
    High,
    Low,
}

/// The input's limit a level breaks in [`Diagnostic::ChipLinkLevels`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkLimit {
    /// The lowest level it reads as high. The high sits at or under it.
    Vih,
    /// The highest level it reads as low. The low sits over it.
    Vil,
    /// The highest voltage its rating takes. The high sits over it.
    Max,
    /// The lowest voltage its rating takes. The low sits under it.
    Min,
}

/// The solve that did not converge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Solve {
    /// The operating point, or the restart solve after an edge.
    Ladder,
    /// A time step, halved down to `step_ps`.
    Step { step_ps: u64 },
    /// A probe locating a chip event, `step_ps` after the last accepted time.
    Probe { step_ps: u64 },
}

/// One rated quantity over its limit, merged over the whole run.
#[derive(Clone, Debug, PartialEq)]
pub struct Excursion {
    /// A part quantity such as `#<part>.i` or `#<part>.p`, which is also the observation key,
    /// or a chip pin, `#<part>.pin.<pin>`, whose current the run works out from its stage.
    pub quantity: Ref,
    /// The rating, in SI units.
    pub limit: f64,
    /// Largest magnitude seen. For a sustained rating, the largest reading of its filter.
    pub peak: f64,
    pub peak_at: Time,
    /// First sample over the limit.
    pub first: Time,
    /// Total time over the limit. `None` for an operating point, which has no duration.
    pub over_ps: Option<u64>,
    /// How the datasheet means the rating: a peak, checked on each sample, or sustained, read
    /// through a filter with its time constant.
    pub basis: Basis,
    /// The quantity's own magnitude at `peak_at`. For a peak rating it is `peak`.
    pub sample: f64,
    /// `Some` when the finding is a sustained rating over now: `sample` is the latest sample,
    /// over the rating, and the filter, `peak`, is still under it. The value is how long that
    /// sample would hold before the filter crosses. `None` for a filter that has crossed.
    pub held_ps: Option<NonZeroU64>,
    /// True when the sheet states no absolute maximum and `limit` is the largest load the sheet
    /// characterizes (such as a primary alkaline battery's plotted test drains).
    pub characterized: bool,
}

/// One chip pin outside its rated voltage window, merged over the whole run. Volts are over
/// the chip's ground pin.
#[derive(Clone, Debug, PartialEq)]
pub struct VoltageExcursion {
    /// `#<part>.pin.<pin>`.
    pub pin: Ref,
    /// The window's floor at the peak, or `None` when the part rates no floor.
    pub low: Option<f64>,
    /// The window's ceiling at the peak, or `None` when the part rates no ceiling.
    pub high: Option<f64>,
    /// The pin's voltage where it was farthest outside the window.
    pub peak: f64,
    pub peak_at: Time,
    /// First sample outside the window.
    pub first: Time,
    /// Total time outside the window. `None` for an operating point, which has no duration.
    pub over_ps: Option<u64>,
    /// The peak is the drive across the part, and `low`/`high` are its operating window.
    /// A chip pin's window leaves this false.
    pub operating: bool,
}

/// One chip supply pin between unpowered and its datasheet minimum, merged over the whole run.
/// Volts are over the chip's ground pin.
#[derive(Clone, Debug, PartialEq)]
pub struct SupplyExcursion {
    /// `#<part>.pin.<pin>`.
    pub pin: Ref,
    /// The datasheet minimum supply voltage, in V.
    pub min: f64,
    /// Clock frequency in Hz when the minimum depends on the chip's clock (such as an ATmega328P).
    pub clock_hz: Option<u32>,
    /// Supply voltage held continuously for at least `SUPPLY_HOLD_PS` most recently while above
    /// the unpowered floor and below the minimum (or the episode's upper bound when no warning
    /// episode lasted `SUPPLY_HOLD_PS`, or the operating-point sample), in V.
    pub voltage: f64,
    /// When the reported supply voltage occurred.
    pub peak_at: Time,
    /// First sample below the minimum.
    pub first: Time,
    /// Total time below the minimum. `None` for an operating point, which has no duration.
    pub over_ps: Option<u64>,
}

/// One part's world temperature outside its operating range, merged over the whole run.
#[derive(Clone, Debug, PartialEq)]
pub struct TemperatureExcursion {
    /// `#<part>`.
    pub part: Ref,
    /// The sheet's operating range, in degC.
    pub low: f64,
    pub high: f64,
    /// The world's temperature where it was farthest outside the range, in degC.
    pub peak: f64,
    /// When the world reached `peak`.
    pub peak_at: Time,
    /// When the world first left the range.
    pub first: Time,
    /// Total time outside the range. `None` for an operating point, which has no duration.
    pub over_ps: Option<u64>,
}

/// One linear regulator held at its current limit with its output pulled below regulation,
/// merged over the whole run.
#[derive(Clone, Debug, PartialEq)]
pub struct CurrentLimitExcursion {
    /// `#<part>.pin.out`.
    pub pin: Ref,
    /// `current_limit`, in A.
    pub limit: f64,
    /// Nominal `output_voltage`, in V.
    pub target: f64,
    /// Lowest output voltage over `gnd` held for at least `LIMIT_HOLD_PS` while clamped, in V.
    pub voltage: f64,
    /// Pass current delivered at `peak_at`, in A.
    pub current: f64,
    /// When the lowest held output voltage occurred.
    pub peak_at: Time,
    /// First sample held at the current limit.
    pub first: Time,
    /// Total time held at the current limit. `None` for an operating point, which has no duration.
    pub over_ps: Option<u64>,
}

/// One MOSFET reverse-biased past its intrinsic body diode's forward voltage, merged over the
/// whole run.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyDiodeExcursion {
    /// `#<part>`.
    pub part: Ref,
    /// `"nmos"` or `"pmos"`.
    pub channel: &'static str,
    /// Datasheet body diode forward voltage (positive magnitude), in V.
    pub forward_voltage: f64,
    /// Largest reverse bias across the body diode (`V(source) - V(drain)` for `nmos`,
    /// `V(drain) - V(source)` for `pmos`), in V.
    pub peak: f64,
    /// When `peak` occurred.
    pub peak_at: Time,
    /// First sample past `forward_voltage` in the triggering episode.
    pub first: Time,
    /// Total time held past `forward_voltage` across warning episodes. `None` for an operating
    /// point, which has no duration.
    pub over_ps: Option<u64>,
}

impl Diagnostic {
    pub fn code(&self) -> &'static str {
        match self {
            Diagnostic::NetlistSyntax { .. } => "netlist.syntax",
            Diagnostic::NetlistVersion { .. } => "netlist.version",
            Diagnostic::NetlistName { .. } => "netlist.name",
            Diagnostic::NetlistDuplicate { .. } => "netlist.duplicate",
            Diagnostic::NetlistUnknownNet { .. } => "netlist.unknown_net",
            Diagnostic::NetlistPins { .. } => "netlist.pins",
            Diagnostic::NetlistUnit { .. } => "netlist.unit",
            Diagnostic::NetlistValue { .. } => "netlist.value",
            Diagnostic::NetlistFirmware { .. } => "netlist.firmware",
            Diagnostic::NetlistBlob { .. } => "netlist.blob",
            Diagnostic::NetlistSameNet { .. } => "netlist.same_net",
            Diagnostic::NetlistGround { .. } => "netlist.ground",
            Diagnostic::NetlistAnalysis { .. } => "netlist.analysis",
            Diagnostic::NetlistSchedule { .. } => "netlist.schedule",
            Diagnostic::NetlistWaveform { .. } => "netlist.waveform",
            Diagnostic::NetlistWorld { .. } => "netlist.world",
            Diagnostic::NetFloating { .. } => "net.floating",
            Diagnostic::NoSupply { .. } => "scene.no_supply",
            Diagnostic::NetShort { .. } => "net.short",
            Diagnostic::SolverSingular { .. } => "solver.singular",
            Diagnostic::SolverNonFinite { .. } => "solver.nonfinite",
            Diagnostic::SolverTooLarge { .. } => "solver.too_large",
            Diagnostic::SolverStepLimit { .. } => "solver.step_limit",
            Diagnostic::SolverStepWork { .. } => "solver.step_work",
            Diagnostic::SolverConvergence { .. } => "solver.convergence",
            Diagnostic::ChipUnsettled { .. } => "chip.unsettled",
            Diagnostic::ChipSupplyCycling { .. } => "chip.supply_cycling",
            Diagnostic::ChipProtocol { .. } => "chip.protocol",
            Diagnostic::ChipLinkMiswired { .. } => "chip.link_miswired",
            Diagnostic::ChipLinkUnsupported { .. } => "chip.link_unsupported",
            Diagnostic::ChipLinkLevels(_) => "chip.link_levels",
            Diagnostic::ChipFloatingInput { .. } => "chip.floating_input",
            Diagnostic::ChipUnsupportedInstruction { .. } => "chip.unsupported_instruction",
            Diagnostic::ChipUnmappedFetch { .. } => "chip.unmapped_fetch",
            Diagnostic::ChipHalted { .. } => "chip.halted",
            Diagnostic::ChipUnsupportedSetting { .. } => "chip.unsupported_setting",
            Diagnostic::ChipWatchdog { .. } => "chip.watchdog",
            Diagnostic::ChipEfuseProgram { .. } => "chip.efuse_program",
            Diagnostic::ChipFlashCommand { .. } => "chip.flash_command",
            Diagnostic::ChipUnsupportedClock { .. } => "chip.unsupported_clock",
            Diagnostic::ChipRestart { .. } => "chip.restart",
            Diagnostic::ChipStackOverflow { .. } => "chip.stack_overflow",
            Diagnostic::ChipFaultRestart { .. } => "chip.fault_restart",
            Diagnostic::ChipPowerOnRestart { .. } => "chip.power_on_restart",
            Diagnostic::ChipUnmappedLoad { .. } => "chip.unmapped_load",
            Diagnostic::ChipPsramPastEnd { .. } => "chip.psram_past_end",
            Diagnostic::ChipUnmodeledRegister { .. } => "chip.unmodeled_register",
            Diagnostic::TraceTooLarge { .. } => "trace.too_large",
            Diagnostic::TraceRowInterpolated { .. } => "trace.row_interpolated",
            Diagnostic::RatingCurrent(_) => "rating.current",
            Diagnostic::RatingPower(_) => "rating.power",
            Diagnostic::RatingVoltage(_) => "rating.voltage",
            Diagnostic::RatingSupplyLow(_) => "rating.supply_low",
            Diagnostic::RegulatorCurrentLimit(_) => "regulator.current_limit",
            Diagnostic::RatingTemperature(_) => "rating.temperature",
            Diagnostic::MosfetBodyDiode(_) => "mosfet.body_diode",
            Diagnostic::NetworkHttp { .. } => "network.http",
            Diagnostic::NetworkTls { .. } => "network.tls",
            Diagnostic::NetworkDns { .. } => "network.dns",
            Diagnostic::NetworkJoin { .. } => "network.join",
            Diagnostic::NetworkUnreachable { .. } => "network.unreachable",
        }
    }

    pub fn severity(&self) -> Severity {
        match self {
            Diagnostic::NetFloating { .. }
            | Diagnostic::NoSupply { .. }
            | Diagnostic::ChipProtocol { .. }
            | Diagnostic::ChipLinkMiswired { .. }
            | Diagnostic::ChipLinkLevels(_)
            | Diagnostic::ChipFloatingInput { .. }
            | Diagnostic::ChipUnmodeledRegister { .. }
            | Diagnostic::ChipRestart { .. }
            | Diagnostic::ChipStackOverflow { .. }
            | Diagnostic::TraceRowInterpolated { .. }
            | Diagnostic::RatingCurrent(_)
            | Diagnostic::RatingPower(_)
            | Diagnostic::RatingVoltage(_)
            | Diagnostic::RatingSupplyLow(_)
            | Diagnostic::RegulatorCurrentLimit(_)
            | Diagnostic::RatingTemperature(_)
            | Diagnostic::MosfetBodyDiode(_)
            | Diagnostic::NetworkHttp { .. }
            | Diagnostic::NetworkTls { .. }
            | Diagnostic::NetworkDns { .. }
            | Diagnostic::NetworkJoin { .. }
            | Diagnostic::NetworkUnreachable { .. } => Severity::Warning,
            Diagnostic::NetlistSyntax { .. }
            | Diagnostic::NetlistVersion { .. }
            | Diagnostic::NetlistName { .. }
            | Diagnostic::NetlistDuplicate { .. }
            | Diagnostic::NetlistUnknownNet { .. }
            | Diagnostic::NetlistPins { .. }
            | Diagnostic::NetlistUnit { .. }
            | Diagnostic::NetlistValue { .. }
            | Diagnostic::NetlistFirmware { .. }
            | Diagnostic::NetlistBlob { .. }
            | Diagnostic::NetlistSameNet { .. }
            | Diagnostic::NetlistGround { .. }
            | Diagnostic::NetlistAnalysis { .. }
            | Diagnostic::NetlistSchedule { .. }
            | Diagnostic::NetlistWaveform { .. }
            | Diagnostic::NetlistWorld { .. }
            | Diagnostic::NetShort { .. }
            | Diagnostic::SolverSingular { .. }
            | Diagnostic::SolverNonFinite { .. }
            | Diagnostic::SolverTooLarge { .. }
            | Diagnostic::SolverStepLimit { .. }
            | Diagnostic::SolverStepWork { .. }
            | Diagnostic::SolverConvergence { .. }
            | Diagnostic::ChipUnsettled { .. }
            | Diagnostic::ChipSupplyCycling { .. }
            | Diagnostic::ChipLinkUnsupported { .. }
            | Diagnostic::ChipUnsupportedInstruction { .. }
            | Diagnostic::ChipUnmappedFetch { .. }
            | Diagnostic::ChipHalted { .. }
            | Diagnostic::ChipUnsupportedSetting { .. }
            | Diagnostic::ChipWatchdog { .. }
            | Diagnostic::ChipEfuseProgram { .. }
            | Diagnostic::ChipFlashCommand { .. }
            | Diagnostic::ChipUnsupportedClock { .. }
            | Diagnostic::ChipFaultRestart { .. }
            | Diagnostic::ChipPowerOnRestart { .. }
            | Diagnostic::ChipUnmappedLoad { .. }
            | Diagnostic::ChipPsramPastEnd { .. }
            | Diagnostic::TraceTooLarge { .. } => Severity::Error,
        }
    }

    pub fn at(&self) -> Option<Time> {
        match self {
            Diagnostic::SolverSingular { at, .. }
            | Diagnostic::SolverNonFinite { at, .. }
            | Diagnostic::SolverTooLarge { at, .. }
            | Diagnostic::SolverStepLimit { at, .. }
            | Diagnostic::SolverStepWork { at, .. }
            | Diagnostic::SolverConvergence { at, .. }
            | Diagnostic::ChipUnsettled { at, .. }
            | Diagnostic::ChipSupplyCycling { at, .. }
            | Diagnostic::ChipProtocol { at, .. }
            | Diagnostic::ChipLinkMiswired { at, .. }
            | Diagnostic::ChipLinkUnsupported { at, .. }
            | Diagnostic::ChipFloatingInput { at, .. }
            | Diagnostic::ChipUnsupportedInstruction { at, .. }
            | Diagnostic::ChipUnmappedFetch { at, .. }
            | Diagnostic::ChipHalted { at, .. }
            | Diagnostic::ChipUnsupportedSetting { at, .. }
            | Diagnostic::ChipWatchdog { at, .. }
            | Diagnostic::ChipEfuseProgram { at, .. }
            | Diagnostic::ChipFlashCommand { at, .. }
            | Diagnostic::ChipUnsupportedClock { at, .. }
            | Diagnostic::ChipRestart { at, .. }
            | Diagnostic::ChipStackOverflow { at, .. }
            | Diagnostic::ChipFaultRestart { at, .. }
            | Diagnostic::ChipPowerOnRestart { at, .. }
            | Diagnostic::ChipUnmappedLoad { at, .. }
            | Diagnostic::ChipPsramPastEnd { at, .. }
            | Diagnostic::ChipUnmodeledRegister { at, .. }
            | Diagnostic::TraceRowInterpolated { at, .. } => Some(*at),
            Diagnostic::TraceTooLarge { at, .. } => *at,
            Diagnostic::ChipLinkLevels(levels) => Some(levels.at),
            Diagnostic::RatingCurrent(excursion) | Diagnostic::RatingPower(excursion) => {
                Some(excursion.first)
            }
            Diagnostic::RatingVoltage(excursion) => Some(excursion.first),
            Diagnostic::RatingSupplyLow(excursion) => Some(excursion.first),
            Diagnostic::RegulatorCurrentLimit(excursion) => Some(excursion.first),
            Diagnostic::RatingTemperature(excursion) => Some(excursion.first),
            Diagnostic::MosfetBodyDiode(excursion) => Some(excursion.first),
            Diagnostic::NetworkHttp { at, .. }
            | Diagnostic::NetworkTls { at, .. }
            | Diagnostic::NetworkDns { at, .. }
            | Diagnostic::NetworkJoin { at, .. }
            | Diagnostic::NetworkUnreachable { at, .. } => Some(*at),
            Diagnostic::NetlistSyntax { .. }
            | Diagnostic::NetlistVersion { .. }
            | Diagnostic::NetlistName { .. }
            | Diagnostic::NetlistDuplicate { .. }
            | Diagnostic::NetlistUnknownNet { .. }
            | Diagnostic::NetlistPins { .. }
            | Diagnostic::NetlistUnit { .. }
            | Diagnostic::NetlistValue { .. }
            | Diagnostic::NetlistFirmware { .. }
            | Diagnostic::NetlistBlob { .. }
            | Diagnostic::NetlistSameNet { .. }
            | Diagnostic::NetlistGround { .. }
            | Diagnostic::NetlistAnalysis { .. }
            | Diagnostic::NetlistSchedule { .. }
            | Diagnostic::NetlistWaveform { .. }
            | Diagnostic::NetlistWorld { .. }
            | Diagnostic::NetFloating { .. }
            | Diagnostic::NoSupply { .. }
            | Diagnostic::NetShort { .. } => None,
        }
    }

    pub fn refs(&self) -> Vec<Ref> {
        match self {
            Diagnostic::NetlistSyntax { .. }
            | Diagnostic::NetlistVersion { .. }
            | Diagnostic::NetlistName { .. }
            | Diagnostic::NetlistGround { .. }
            | Diagnostic::NetlistAnalysis { .. } => Vec::new(),
            Diagnostic::NetlistDuplicate { name } => vec![name.clone()],
            Diagnostic::NetlistUnknownNet { pin, .. } => vec![pin.clone()],
            Diagnostic::NetlistSameNet { pin, with, .. } => vec![pin.clone(), with.clone()],
            Diagnostic::NetlistPins { part, .. }
            | Diagnostic::NetlistUnit { part, .. }
            | Diagnostic::NetlistValue { part, .. }
            | Diagnostic::NetlistFirmware { part, .. }
            | Diagnostic::NetlistBlob { part, .. }
            | Diagnostic::NetlistSchedule { part, .. }
            | Diagnostic::NetlistWaveform { part, .. } => vec![part.clone()],
            Diagnostic::NetlistWorld { part, .. } => part.iter().cloned().collect(),
            Diagnostic::NetFloating { net } => vec![net.clone()],
            Diagnostic::NoSupply { part, .. } => vec![part.clone()],
            Diagnostic::ChipFloatingInput { pin, net, .. } => vec![pin.clone(), net.clone()],
            Diagnostic::ChipLinkUnsupported { pin, other, .. } => vec![pin.clone(), other.clone()],
            Diagnostic::ChipLinkLevels(levels) => {
                vec![levels.pin.clone(), levels.other.clone(), levels.net.clone()]
            }
            Diagnostic::NetShort { part, net } => vec![part.clone(), net.clone()],
            Diagnostic::SolverSingular { unknown, .. }
            | Diagnostic::SolverNonFinite { unknown, .. }
            | Diagnostic::SolverConvergence { unknown, .. } => vec![unknown.clone()],
            Diagnostic::ChipUnsettled { chips, .. } => chips.clone(),
            Diagnostic::ChipSupplyCycling { part, net, .. } => {
                vec![part.clone(), net.clone()]
            }
            Diagnostic::ChipProtocol { part, .. }
            | Diagnostic::ChipLinkMiswired { part, .. }
            | Diagnostic::ChipUnsupportedInstruction { part, .. }
            | Diagnostic::ChipUnmappedFetch { part, .. }
            | Diagnostic::ChipHalted { part, .. }
            | Diagnostic::ChipUnsupportedSetting { part, .. }
            | Diagnostic::ChipWatchdog { part, .. }
            | Diagnostic::ChipEfuseProgram { part, .. }
            | Diagnostic::ChipFlashCommand { part, .. }
            | Diagnostic::ChipUnsupportedClock { part, .. }
            | Diagnostic::ChipRestart { part, .. }
            | Diagnostic::ChipStackOverflow { part, .. }
            | Diagnostic::ChipFaultRestart { part, .. }
            | Diagnostic::ChipPowerOnRestart { part, .. }
            | Diagnostic::ChipUnmappedLoad { part, .. }
            | Diagnostic::ChipPsramPastEnd { part, .. }
            | Diagnostic::ChipUnmodeledRegister { part, .. } => vec![part.clone()],
            Diagnostic::SolverTooLarge { .. }
            | Diagnostic::SolverStepLimit { .. }
            | Diagnostic::SolverStepWork { .. }
            | Diagnostic::TraceTooLarge { .. }
            | Diagnostic::TraceRowInterpolated { .. } => Vec::new(),
            Diagnostic::RatingCurrent(excursion) | Diagnostic::RatingPower(excursion) => {
                vec![excursion.quantity.clone()]
            }
            Diagnostic::RatingVoltage(excursion) => vec![excursion.pin.clone()],
            Diagnostic::RatingSupplyLow(excursion) => vec![excursion.pin.clone()],
            Diagnostic::RegulatorCurrentLimit(excursion) => vec![excursion.pin.clone()],
            Diagnostic::RatingTemperature(excursion) => vec![excursion.part.clone()],
            Diagnostic::MosfetBodyDiode(excursion) => vec![excursion.part.clone()],
            Diagnostic::NetworkHttp { .. } | Diagnostic::NetworkTls { .. } => Vec::new(),
            Diagnostic::NetworkDns { part, .. }
            | Diagnostic::NetworkJoin { part, .. }
            | Diagnostic::NetworkUnreachable { part, .. } => part.iter().cloned().collect(),
        }
    }

    /// Whether this is a sustained rating over now, whose filter has not crossed.
    pub fn over_now(&self) -> bool {
        match self {
            Diagnostic::RatingCurrent(excursion) | Diagnostic::RatingPower(excursion) => {
                excursion.held_ps.is_some()
            }
            _ => false,
        }
    }

    /// Whether this is a peak rating's warning. A sustained rating with a peak limit warns on
    /// the same quantity under both bases.
    pub fn peak(&self) -> bool {
        match self {
            Diagnostic::RatingCurrent(excursion) | Diagnostic::RatingPower(excursion) => {
                excursion.basis == Basis::Peak
            }
            _ => false,
        }
    }

    /// `(time, code, refs)`. `Results` sorts by this and then by JSON bytes.
    pub fn sort_key(&self) -> (Option<Time>, &'static str, Vec<Ref>) {
        (self.at(), self.code(), self.refs())
    }

    /// Each ref in its own text, as a run folder prints it.
    fn message(&self) -> String {
        self.message_with(&|r| r.to_string())
    }

    /// The same text, with each ref named by `namer`.
    pub fn message_with(&self, namer: &dyn Fn(&Ref) -> String) -> String {
        match self {
            Diagnostic::NetlistSyntax { path, detail, .. } => {
                format!("schema mismatch at `{path}` ({detail})")
            }
            Diagnostic::NetlistVersion { found, supported } => {
                let supported: Vec<_> = supported.iter().map(u64::to_string).collect();
                format!(
                    "netlist version {found} is not supported; this engine reads {}",
                    supported.join(", ")
                )
            }
            Diagnostic::NetlistName {
                path,
                name,
                problem,
            } => {
                format!(
                    "name `{name}` at `{path}` is not valid ({})",
                    name_problem(*problem)
                )
            }
            Diagnostic::NetlistDuplicate { name } => {
                let name = namer(name);
                format!("{name} is declared more than once")
            }
            Diagnostic::NetlistUnknownNet { pin, net } => {
                let pin = namer(pin);
                format!("pin {pin} names net `{net}`, which is not in `nets`")
            }
            Diagnostic::NetlistPins { part, .. } => {
                let part = namer(part);
                format!("{part} pins do not match its kind")
            }
            Diagnostic::NetlistUnit {
                part,
                field,
                expected,
                found,
            } => {
                let part = namer(part);
                format!(
                    "{part} {field} is in `{found}`; it must be in `{expected}` (SI base units)"
                )
            }
            Diagnostic::NetlistValue {
                part,
                field,
                value,
                rule,
            } => {
                let part = namer(part);
                let number = *value;
                let byte = *value as u8;
                let count = *value as u16;
                let value = number_text(*value);
                match rule {
                    ValueRule::Positive => {
                        format!("{part} {field} is {value}; it must be positive")
                    }
                    ValueRule::FiniteReciprocal => {
                        format!("{part} {field} is {value}; its reciprocal must be finite")
                    }
                    ValueRule::FiniteJunction => {
                        let requirement = if field.as_ref() == "zener_voltage" {
                            "Isb must be normal and positive, and vcrit must be finite and positive"
                        } else if field.as_ref() == "zener_impedance" {
                            "nbvt must be normal"
                        } else {
                            "n*VT must be normal, and vcrit must be finite and positive"
                        };
                        format!("{part} {field} is {value}; {requirement}")
                    }
                    ValueRule::NonNegative => {
                        format!("{part} {field} is {value}; it must not be negative")
                    }
                    ValueRule::BounceRoom => format!(
                        "{part} {field} is {value}; it must fit 2 * max_bounces edges {} ps apart",
                        MIN_GAP_PS
                    ),
                    ValueRule::Fraction => {
                        format!("{part} {field} is {value}; it must be between 0 and 1")
                    }
                    ValueRule::BelowOne => {
                        format!("{part} {field} is {value}; it must be at least 0 and below 1")
                    }
                    ValueRule::AboveHigh => {
                        format!("{part} {field} is {value}; it must not be above high")
                    }
                    ValueRule::Hysteresis => {
                        format!("{part} {field} is {value}; it must be below pull_in_current")
                    }
                    ValueRule::AboveResistance => format!(
                        "{part} {field} is {value}; it must exceed series_resistance + breakdown_resistance"
                    ),
                    ValueRule::AboveDrop => format!(
                        "{part} {field} is {value}; it must exceed zener_current * (series_resistance + breakdown_resistance)"
                    ),
                    ValueRule::Unsupported => {
                        format!("{part} {field} is 0x{byte:02X}; the model does not run that mode")
                    }
                    ValueRule::Span => {
                        format!("{part} {field} is {value}; it must be from 0 to 4095")
                    }
                    ValueRule::Leds => {
                        format!("{part} {field} is {count}; it must be from 1 to 1024")
                    }
                    ValueRule::Delay => {
                        format!("{part} {field} is {value}; it must be at most 1000000")
                    }
                    ValueRule::Range(bounds) => {
                        format!("{part} {field} is {}", bounds.message(number))
                    }
                    ValueRule::Finite => {
                        format!("{part} {field} is {value}; it must be finite")
                    }
                    ValueRule::Distinct => {
                        format!("{part} {field} is {value}; it must differ from x0")
                    }
                    ValueRule::Serial => {
                        format!(
                            "{part} {field} is {value}; it must be a 48-bit integer from 0 to 281474976710655"
                        )
                    }
                    ValueRule::Detents => {
                        format!(
                            "{part} {field} is {value}; it must divide 4 times pulses_per_turn, so a detent is a whole number of quarter steps"
                        )
                    }
                    ValueRule::NoHost => {
                        format!(
                            "{part} {field} has {value} sends, and usb_host is false, so no USB host is there to send them"
                        )
                    }
                    ValueRule::Square => format!(
                        "{part} {field} is {value}; a round glass is a circle about its centre, so its width and height are equal"
                    ),
                }
            }
            Diagnostic::NetlistFirmware { part, line, rule } => {
                let part = namer(part);
                let what = match rule {
                    FirmwareRule::Record => "is not an Intel HEX record",
                    FirmwareRule::Checksum => "has a bad checksum",
                    FirmwareRule::RecordType => "has a record type other than 00 to 05",
                    FirmwareRule::AfterEnd => "comes after the end-of-file record",
                    FirmwareRule::NoEnd => "has no end-of-file record",
                    FirmwareRule::Empty => "has no data record, so the flash would be erased",
                    FirmwareRule::PastFlash => "puts a byte past the end of the flash",
                    FirmwareRule::Region => {
                        "places a flash region past the end of the 16 MB flash or onto a byte an earlier region placed"
                    }
                    FirmwareRule::Image => {
                        "has no app the bootloader would start: a partition table, an app partition, blank otadata, and an ESP32-S3 app image whose checksum and hash hold"
                    }
                    FirmwareRule::Rom => {
                        "needs `rom` with `flash` and none with `elf`, and `rom` must be the revision 0 ROM, sha256 c0ce0f338d1de1bdc6efbef1591779a2a42c1ab7d759d3c6ae8ae63a7dd34cfd, 949552 bytes"
                    }
                    FirmwareRule::Overlap if line.is_none() => {
                        "loads two segments onto one byte of memory"
                    }
                    FirmwareRule::Overlap => "places a byte an earlier record placed",
                    FirmwareRule::Elf => "is not a 32-bit little-endian Xtensa ELF executable",
                    FirmwareRule::Unmapped => {
                        "loads a segment, or starts, outside the RAM a program may load into"
                    }
                };
                match line {
                    Some(line) => format!("{part} firmware line {line} {what}"),
                    None => format!("{part} firmware {what}"),
                }
            }
            Diagnostic::NetlistBlob {
                part,
                role,
                sha256,
                rule,
                bytes,
                found,
                source,
            } => {
                let part = namer(part);
                let role = role.as_str();
                let found = found.unwrap_or(0);
                match (source, rule) {
                    (Source::Folders, BlobRule::Missing) => format!(
                        "{part} {role} blob {sha256} is not in the blobs folder beside the netlist or in any --blobs folder"
                    ),
                    (Source::Folders, BlobRule::Hash) => format!(
                        "{part} {role} blob {sha256}: no file under that name in the blobs folder beside the netlist or in a --blobs folder has that SHA-256"
                    ),
                    (Source::Folders, BlobRule::Length) => format!(
                        "{part} {role} blob {sha256} in the blobs folder beside the netlist or a --blobs folder has {found} bytes; the netlist says {bytes}"
                    ),
                    (Source::List, BlobRule::Missing) => {
                        format!("{part} {role} blob {sha256} is not in the blob list")
                    }
                    (Source::List, BlobRule::Hash) => format!(
                        "{part} {role} blob {sha256}: the blob under that name in the blob list has another SHA-256"
                    ),
                    (Source::List, BlobRule::Length) => format!(
                        "{part} {role} blob {sha256} in the blob list has {found} bytes; the netlist says {bytes}"
                    ),
                }
            }
            Diagnostic::NetlistSameNet {
                pin,
                with,
                found,
                expected,
            } => {
                let pin = namer(pin);
                let with = namer(with);
                format!(
                    "pin {pin} is on `{}`; it must be on `{}`, as {with} is",
                    found.as_str(),
                    expected.as_str()
                )
            }
            Diagnostic::NetlistGround { net } => format!("ground `{net}` is not in `nets`"),
            Diagnostic::NetlistAnalysis { field, value, rule } => {
                let must = match rule {
                    AnalysisRule::Positive => "it must be positive",
                    AnalysisRule::StepUnder1ns | AnalysisRule::GridUnder1ns => {
                        "it must be at least 1000"
                    }
                    AnalysisRule::StepOverStop | AnalysisRule::GridOverStop => {
                        "it must not exceed stop_ps"
                    }
                };
                format!("analysis {field} is {value}; {must}")
            }
            Diagnostic::NetlistSchedule {
                part,
                field,
                event,
                rule,
                end_ps,
            } => {
                // A switch's events have a bounce window. A world quantity's are levels.
                let switch = *field == "events" && !matches!(part, Ref::World(_));
                let part = namer(part);
                let what = match rule {
                    ScheduleRule::AtZero => {
                        "is at 0 ps; an event must come after t = 0".to_string()
                    }
                    ScheduleRule::SameState if switch => "does not change the contact".to_string(),
                    ScheduleRule::SameState => "does not change the level".to_string(),
                    ScheduleRule::NotIncreasing => "is not after the previous event".to_string(),
                    ScheduleRule::TooClose if switch => format!(
                        "is less than {} ps after the previous event and its bounce window",
                        MIN_GAP_PS
                    ),
                    ScheduleRule::TooClose => {
                        format!("is less than {} ps after the previous event", MIN_GAP_PS)
                    }
                    ScheduleRule::Overflow if switch => {
                        "has a bounce window that ends past the largest time".to_string()
                    }
                    ScheduleRule::Overflow => "ends past the largest time".to_string(),
                    ScheduleRule::Overlap => {
                        format!("starts before the previous event ends at {end_ps} ps")
                    }
                };
                format!("{part} {field}[{event}] {what}")
            }
            Diagnostic::NetlistWorld {
                part,
                field,
                name,
                rule,
            } => {
                let at = match part {
                    Some(part) => format!("{} {field}", namer(part)),
                    None => field.to_string(),
                };
                match rule {
                    WorldRule::Unknown => {
                        let names: Vec<&str> = crate::world::Quantity::ALL
                            .iter()
                            .map(|q| q.name())
                            .collect();
                        format!(
                            "{at} names `{name}`, which is not a world quantity; the quantities are {}",
                            names.join(", ")
                        )
                    }
                    WorldRule::Undeclared => {
                        format!("{at} reads {name}, which the netlist's `world` does not declare")
                    }
                    WorldRule::Temperature => {
                        format!("{at} is a B equation, which reads temperature, not {name}")
                    }
                    WorldRule::NonNegative => {
                        format!(
                            "{at} is a power curve, which reads a quantity that does not go below 0, not {name}"
                        )
                    }
                }
            }
            Diagnostic::NetlistWaveform {
                part,
                field,
                value,
                rule,
            } => {
                let part = namer(part);
                match rule {
                    WaveformRule::Equal => {
                        let source = field.strip_suffix(".space").unwrap_or(field.as_ref());
                        format!("{part} {source}.mark and {source}.space are equal")
                    }
                    WaveformRule::AtZero => {
                        format!("{part} {field} is {value}; a jump must come after t = 0")
                    }
                    WaveformRule::TooClose => format!(
                        "{part} {field} is {value}; two jumps must be at least {} ps apart",
                        MIN_GAP_PS
                    ),
                    WaveformRule::Overflow => {
                        format!(
                            "{part} {field} is {value}; the first fall is past the largest time"
                        )
                    }
                }
            }
            Diagnostic::NetFloating { net } => {
                let net = namer(net);
                format!("{net} has no DC path to ground")
            }
            Diagnostic::NoSupply { part, pins } => {
                let part = namer(part);
                let pins = match pins.split_last() {
                    Some((last, rest)) if !rest.is_empty() => {
                        format!("{} or {last}", rest.join(", "))
                    }
                    _ => pins.join(""),
                };
                format!(
                    "{part} has no supply: no source reaches its {pins}, so it stays off and its firmware will not run"
                )
            }
            Diagnostic::NetShort { part, net } => {
                let part = namer(part);
                let net = namer(net);
                format!(
                    "{part} holds `p` and `n` apart, but both are on {net}, so the circuit shorts it"
                )
            }
            Diagnostic::SolverSingular { unknown, .. } => {
                let unknown = namer(unknown);
                format!("singular matrix at {unknown}")
            }
            Diagnostic::SolverNonFinite { unknown, .. } => {
                let unknown = namer(unknown);
                format!("non-finite number at {unknown}")
            }
            Diagnostic::SolverTooLarge {
                unknowns, limit, ..
            } => format!("{unknowns} unknowns exceeds the solver limit of {limit}"),
            Diagnostic::SolverStepLimit { limit, .. } => format!(
                "the run accepted {limit} steps, its limit; dense switch or source schedules cost steps, not rows"
            ),
            Diagnostic::SolverStepWork { limit, .. } => format!(
                "one step took more than {limit} solver operations, its limit; the circuit is too large or too stiff to step"
            ),
            Diagnostic::SolverConvergence {
                at,
                unknown,
                iterations,
                source_scale,
                solve: Solve::Ladder,
                ..
            } if *at > Time::ZERO => {
                let unknown = namer(unknown);
                format!(
                    "Newton did not converge at {unknown} after {iterations} iterations in the restart solve at {} ps; source stepping reached {source_scale}",
                    at.as_ps()
                )
            }
            Diagnostic::SolverConvergence {
                unknown,
                iterations,
                source_scale,
                solve: Solve::Ladder,
                ..
            } => {
                let unknown = namer(unknown);
                format!(
                    "Newton did not converge at {unknown} after {iterations} iterations; source stepping reached {source_scale}"
                )
            }
            Diagnostic::SolverConvergence {
                unknown,
                iterations,
                solve: Solve::Step { step_ps },
                ..
            } => {
                let unknown = namer(unknown);
                format!(
                    "Newton did not converge at {unknown} after {iterations} iterations; the time step halved to {step_ps} ps"
                )
            }
            Diagnostic::SolverConvergence {
                at,
                unknown,
                iterations,
                solve: Solve::Probe { .. },
                ..
            } => {
                let unknown = namer(unknown);
                format!(
                    "Newton did not converge at {unknown} after {iterations} iterations in the probe at {} ps locating a chip event",
                    at.as_ps()
                )
            }
            Diagnostic::ChipUnsettled { at, rounds, .. } => format!(
                "the chips kept changing state for {rounds} solves at {} ps",
                at.as_ps()
            ),
            Diagnostic::ChipSupplyCycling {
                part,
                net,
                period_ps,
                ..
            } => {
                let part = namer(part);
                let net = namer(net);
                format!(
                    "{part} supply {net} cycled with a {period_ps} ps period; add capacitance on the supply or make the supply stiffer"
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::SdaWhileSclHigh,
            } => {
                let part = namer(part);
                format!(
                    "{part} left SDA unmoved because SCL was high at {} ps, breaking rule {}, the first time",
                    at.as_ps(),
                    rule_text(&ProtocolRule::SdaWhileSclHigh)
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Bit,
            } => {
                let part = namer(part);
                format!(
                    "{part} dropped a bit that broke rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::Bit),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Interval,
            } => {
                let part = namer(part);
                format!(
                    "{part} did not answer a read that broke rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::Interval),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Spi,
            } => {
                let part = namer(part);
                format!(
                    "{part} did not answer on I2C because CSB was low, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::Spi),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Spi3w,
            } => {
                let part = namer(part);
                format!(
                    "{part} was set to 3-wire SPI, which is not modelled, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::Spi3w),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::ConfigInNormal,
            } => {
                let part = namer(part);
                format!(
                    "{part} ignored a write to config (0xF5) in normal mode (BST-BMP280-DS001 §4.3.5; write sleep mode to ctrl_meas 0xF4 before config), breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::ConfigInNormal),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Supply,
            } => {
                let part = namer(part);
                format!(
                    "{part} is below 4.5 V at {} ps, so it moves slower, breaking rule {}, the first time",
                    at.as_ps(),
                    rule_text(&ProtocolRule::Supply)
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::SupplySag,
            } => {
                let part = namer(part);
                format!(
                    "{part} supply sags under the servo's moving draw at {} ps, so the shaft holds, breaking rule {}, the first time",
                    at.as_ps(),
                    rule_text(&ProtocolRule::SupplySag)
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Scroll,
            } => {
                let part = namer(part);
                format!(
                    "{part} did not run a scroll command, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::Scroll),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Read,
            } => {
                let part = namer(part);
                format!(
                    "{part} answered a read with 0xFF bytes, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::Read),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::BusWidth,
            } => {
                let part = namer(part);
                format!(
                    "{part} dropped an 8-bit bus operation on a 4-bit backpack, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::BusWidth),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Font,
            } => {
                let part = namer(part);
                format!(
                    "{part} does not run the 5x10 font, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::Font),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::InitWait,
            } => {
                let part = namer(part);
                format!(
                    "{part} ran a write that came after the HD44780U internal reset's busy time but before its power-on reset wait elapsed (15 ms after VCC reaches 4.5 V), earlier than the sheet allows, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::InitWait),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::InitBusy,
            } => {
                let part = namer(part);
                format!(
                    "{part} dropped a write that came inside the HD44780U internal reset's busy time (10 ms after VCC reaches 4.5 V, or the 40 ms wait after 2.7 V below it), breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::InitBusy),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::LowSupply,
            } => {
                let part = namer(part);
                format!(
                    "{part} ran a bus cycle with its supply under the module's minimum operating voltage, outside its sheet, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::LowSupply),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::InputLevel,
            } => {
                let part = namer(part);
                format!(
                    "{part} had a logic input held between VIL and VIH at {} ps, where the logic level is not guaranteed, breaking rule {}, the first time",
                    at.as_ps(),
                    rule_text(&ProtocolRule::InputLevel)
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule:
                    rule @ (ProtocolRule::EnableCycle
                    | ProtocolRule::EnableWidth
                    | ProtocolRule::Setup
                    | ProtocolRule::Hold),
            } => {
                let part = namer(part);
                let what = match rule {
                    ProtocolRule::EnableCycle => {
                        "E rose sooner after its last rise than the HD44780U enable cycle time (tcycE)"
                    }
                    ProtocolRule::EnableWidth => {
                        "an E pulse was shorter than the HD44780U enable pulse width (PWEH)"
                    }
                    ProtocolRule::Setup => {
                        "RS, R/W or data changed inside the HD44780U set-up time before an E edge (tAS, tDSW)"
                    }
                    _ => {
                        "RS, R/W or data changed inside the HD44780U hold time after E fell (tAH, tH)"
                    }
                };
                format!(
                    "{part} took a bus cycle where {what}, breaking rule {} at {} ps, the first time",
                    rule_text(rule),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Contrast,
            } => {
                let part = namer(part);
                format!(
                    "{part} has its display on with VDD - V0 under the HD44780U LCD voltage floor, so its glass shows no characters; wire V0 to a contrast pot's wiper turned toward VSS, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::Contrast),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::ParasitePower,
            } => {
                let part = namer(part);
                format!(
                    "{part} saw a 1-Wire reset with VDD at or below 0.1 V and did not answer; parasite power is not modelled, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::ParasitePower),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Converting,
            } => {
                let part = namer(part);
                format!(
                    "{part} answered Read Scratchpad with stale data while a temperature conversion was in progress, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::Converting),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: rule @ ProtocolRule::Fifo,
            } => {
                let part = namer(part);
                format!(
                    "{part} took a register access that turns on or reads its FIFO, which is not modelled; read the data registers from 0x3B instead, breaking rule {} at {} ps, the first time",
                    rule_text(rule),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: rule @ ProtocolRule::Dmp,
            } => {
                let part = namer(part);
                format!(
                    "{part} took a register access that turns on, loads or reads its digital motion processor, which is not modelled; read the data registers from 0x3B instead, breaking rule {} at {} ps, the first time",
                    rule_text(rule),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: rule @ ProtocolRule::AuxI2c,
            } => {
                let part = namer(part);
                format!(
                    "{part} took a register write that turns on its auxiliary I2C master or bypass, which is not modelled, breaking rule {} at {} ps, the first time",
                    rule_text(rule),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: rule @ ProtocolRule::Interrupt,
            } => {
                let part = namer(part);
                format!(
                    "{part} took a register write that turns on an interrupt or FSYNC, which is not modelled, so INT stays undriven; poll the data registers instead, breaking rule {} at {} ps, the first time",
                    rule_text(rule),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: rule @ ProtocolRule::LowPower,
            } => {
                let part = namer(part);
                format!(
                    "{part} took a register write that turns on low-power cycling or axis standby, which is not modelled, so every axis keeps sampling, breaking rule {} at {} ps, the first time",
                    rule_text(rule),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: rule @ ProtocolRule::SelfTest,
            } => {
                let part = namer(part);
                format!(
                    "{part} took a register write that turns on a self-test, which is not modelled, so the axes read their inputs without the self-test response, breaking rule {} at {} ps, the first time",
                    rule_text(rule),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::TriggerWidth,
            } => {
                let part = namer(part);
                format!(
                    "{part} ignored a TRIG pulse shorter than 10 us, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::TriggerWidth),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Timing,
            } => {
                let part = namer(part);
                format!(
                    "{part} ran a command that came inside a wait its datasheet sets, earlier than the sheet allows, breaking rule {} at {} ps, the first time",
                    rule_text(&ProtocolRule::Timing),
                    at.as_ps()
                )
            }
            Diagnostic::ChipProtocol { part, at, rule } => {
                let part = namer(part);
                format!(
                    "{part} dropped a transfer that broke rule {} at {} ps, the first time",
                    rule_text(rule),
                    at.as_ps()
                )
            }
            Diagnostic::ChipFloatingInput { pin, net, at } => {
                let pin = namer(pin);
                let net = namer(net);
                format!(
                    "{pin} floats on {net} at {} ps, and the firmware has taken in its level since the pin last became an input with its pull-up off, alone or with the rest of its port: there is no DC path to a supply or to ground, and a capacitor does not hold the pin's level, so the level is whatever leakage and noise leave; add a pull-up or a pull-down resistor, or turn the pin's pull-up on",
                    at.as_ps()
                )
            }
            Diagnostic::ChipLinkMiswired { part, at, sender } => {
                let part = namer(part);
                format!(
                    "{part} dropped an SPI transaction from #{} whose data lanes are not on its own data pins at {} ps, the first time",
                    sender.as_str(),
                    at.as_ps()
                )
            }
            Diagnostic::ChipLinkUnsupported {
                pin,
                other,
                at,
                peripheral,
                kind,
            } => {
                let pin = namer(pin);
                let other = namer(other);
                match kind {
                    LinkKind::Spi => format!(
                        "{pin} sent an SPI record from {peripheral} at {} ps, but its net reaches {other}, which does not take SPI records there; the model sends {peripheral} output as records rather than pin edges and runs hardware SPI only into parts that take SPI directly, so use shiftOut or bit-banged SPI instead",
                        at.as_ps()
                    ),
                    LinkKind::Pulses => format!(
                        "{pin} sent a pulse record from {peripheral} at {} ps, but its net reaches {other}, which does not take pulse records there; the model sends {peripheral} output as records rather than pin edges, so the data line may carry only resistors between the pin and the pixel's data input",
                        at.as_ps()
                    ),
                    LinkKind::Duty => format!(
                        "{pin} sent a duty record from {peripheral} at {} ps, but its net reaches {other}, which does not take duty records there",
                        at.as_ps()
                    ),
                }
            }
            Diagnostic::ChipLinkLevels(levels) => {
                let LinkLevels {
                    pin,
                    other,
                    net,
                    at,
                    peripheral,
                    kind,
                    level,
                    volts,
                    limit,
                    limit_volts,
                } = levels.as_ref();
                let pin = namer(pin);
                let other = namer(other);
                let net = namer(net);
                let record = match kind {
                    LinkKind::Spi => "an SPI record",
                    LinkKind::Pulses => "a pulse record",
                    LinkKind::Duty => "a duty record",
                };
                let data = match kind {
                    LinkKind::Duty => "the duty",
                    LinkKind::Spi | LinkKind::Pulses => "the data",
                };
                let level = match level {
                    LinkLevel::High => "high",
                    LinkLevel::Low => "low",
                };
                let volts = significant_text(*volts);
                let bound = significant_text(*limit_volts);
                let (breaks, then) = match limit {
                    LinkLimit::Vih => (
                        format!("at or under the {bound} V it reads as high"),
                        format!("so it ignores {data}, as the part ignores a level it cannot read"),
                    ),
                    LinkLimit::Vil => (
                        format!("over the {bound} V it reads as low"),
                        format!("so it ignores {data}, as the part ignores a level it cannot read"),
                    ),
                    LinkLimit::Max => (
                        format!("over the {bound} V its input rating takes"),
                        format!(
                            "so the input may be damaged; it still takes {data} while it is powered"
                        ),
                    ),
                    LinkLimit::Min => (
                        format!("under the {bound} V its input rating takes"),
                        format!(
                            "so the input may be damaged; it still takes {data} while it is powered"
                        ),
                    ),
                };
                format!(
                    "{pin} sent {record} from {peripheral} at {} ps, but {other} on {net} sees its {level} at {volts} V, {breaks}, {then}; warned once per net and level",
                    at.as_ps()
                )
            }
            Diagnostic::ChipUnsupportedInstruction {
                part,
                at,
                op,
                reason,
                pc,
                app,
                symbol,
            } => {
                let what = match reason {
                    Unsupported::Op if *op == "unknown" => {
                        "a word that decodes to no instruction".to_string()
                    }
                    Unsupported::Op => format!("`{op}`"),
                    Unsupported::Unaligned => format!("an unaligned `{op}`"),
                    Unsupported::Litbase => "`l32r` with LITBASE".to_string(),
                    Unsupported::LoopEnd => format!("`{op}` as the last op of a loop"),
                };
                let part = namer(part);
                format!(
                    "{part} reached {what} at {pc:#010x}{}{}, which the model does not run, at {} ps",
                    symbol_text(symbol),
                    core_text(*app),
                    at.as_ps()
                )
            }
            Diagnostic::ChipUnmappedFetch {
                part,
                at,
                pc,
                app,
                symbol,
            } => {
                let part = namer(part);
                format!(
                    "{part} fetched code at {pc:#010x}{}{}, where the model maps no memory, at {} ps",
                    symbol_text(symbol),
                    core_text(*app),
                    at.as_ps()
                )
            }
            Diagnostic::ChipHalted {
                part,
                at,
                pc,
                app,
                symbol,
            } => {
                let part = namer(part);
                format!(
                    "{part} halted at {pc:#010x}{}{}, a jump to itself that no interrupt or watchdog can leave, at {} ps",
                    symbol_text(symbol),
                    core_text(*app),
                    at.as_ps()
                )
            }
            Diagnostic::ChipUnsupportedSetting {
                part,
                at,
                peripheral,
                setting,
                pc,
                app,
                symbol,
            } => {
                let what = match (*peripheral, *setting) {
                    ("AC", Setting::Register("aco_read")) => {
                        "read the AC output while the comparator is on".to_string()
                    }
                    ("CPU", Setting::Sleep) => {
                        "put the chip to sleep in a reserved sleep mode".to_string()
                    }
                    ("RTC_CNTL", Setting::Register("pin_hold")) => {
                        "enabled pin hold (gpio_hold_en)".to_string()
                    }
                    ("CHIP_PU", Setting::Register("download_boot")) => {
                        "came out of CHIP_PU reset with GPIO0 low, the strap for download boot,"
                            .to_string()
                    }
                    (_, Setting::Transfer("dma_underflow")) => format!(
                        "started a {peripheral} transfer from PSRAM that GDMA fell behind (dma_underflow)"
                    ),
                    (_, Setting::Transfer(setting)) => {
                        format!("started a {peripheral} transfer with setting {setting}")
                    }
                    (_, Setting::Interrupt) => format!("enabled a {peripheral} interrupt"),
                    (_, Setting::Register(setting)) => format!("set {peripheral} {setting}"),
                    (_, Setting::Unsimulated(what)) => format!("used {peripheral}, {what},"),
                    (_, Setting::Sleep) => "put the chip to sleep".to_string(),
                };
                let why = match (*peripheral, *setting) {
                    (_, Setting::Interrupt) => "which the model never raises",
                    (_, Setting::Unsimulated(_)) => "which the model does not simulate",
                    ("AC", Setting::Register("aco_read")) => {
                        "which the model works out from the logic level on each input pin, not its voltage"
                    }
                    (_, Setting::Transfer("dma_underflow")) => {
                        "which the model does not run, as it does not say what the bus sends after an underflow"
                    }
                    ("GDMA", Setting::Register("reset_while_sending")) => {
                        "which the model does not run; ESP-IDF sets GDMA's reset when it restarts or panics, so the console holds any panic text"
                    }
                    ("CHIP_PU", Setting::Register("download_boot")) => {
                        "and the model runs only the app in flash, not the ROM's download boot"
                    }
                    _ => "which the model does not run",
                };
                let part = namer(part);
                format!(
                    "{part} {what} at {pc:#010x}{}{}, {why}, at {} ps",
                    symbol_text(symbol),
                    core_text(*app),
                    at.as_ps()
                )
            }
            Diagnostic::ChipWatchdog {
                part,
                at,
                watchdog,
                stage,
                reset,
            } => {
                let part = namer(part);
                format!(
                    "{part} {watchdog} watchdog's stage {stage} ran out and reset the {reset} at {} ps; the firmware neither fed nor disabled it",
                    at.as_ps()
                )
            }
            Diagnostic::ChipEfuseProgram {
                part,
                at,
                pc,
                app,
                symbol,
            } => {
                let part = namer(part);
                format!(
                    "{part} started an eFuse program command at {pc:#010x}{}{}, which would burn eFuses, at {} ps",
                    symbol_text(symbol),
                    core_text(*app),
                    at.as_ps()
                )
            }
            Diagnostic::ChipFlashCommand {
                part,
                at,
                command,
                reason,
                pc,
                app,
                symbol,
            } => {
                let command = match command {
                    Some(command) => format!("command 0x{command:02X}"),
                    None => "a command".to_string(),
                };
                let (what, why) = match reason {
                    FlashRefusal::Unsupported => (
                        format!("sent the flash {command}"),
                        "which the model does not run",
                    ),
                    FlashRefusal::StatusWrite => (
                        format!("sent the flash the status write {command}"),
                        "which could lock the flash",
                    ),
                    FlashRefusal::NoCommandPhase => (
                        "sent the flash a user command with no command phase".to_string(),
                        "which the model does not run",
                    ),
                    FlashRefusal::StartBits => (
                        "started more than one SPI1 command in one write".to_string(),
                        "which the model does not run",
                    ),
                    FlashRefusal::PastEnd => (
                        format!("sent the flash {command}"),
                        "which reaches past the flash's end",
                    ),
                    FlashRefusal::AddressBits => (
                        format!("sent the flash {command}"),
                        "whose address phase length the flash or SPI1 does not take",
                    ),
                    FlashRefusal::Spi0 => (
                        "started a command on SPI0".to_string(),
                        "which the model does not run",
                    ),
                    FlashRefusal::Pads => (
                        "took a flash pad from SPI0 and SPI1".to_string(),
                        "which could send the flash any command",
                    ),
                    FlashRefusal::Cs => (
                        format!("sent the flash {command} with CS0 disabled or CS1 enabled"),
                        "which the model does not run",
                    ),
                    FlashRefusal::Busy => {
                        let what = if command.starts_with("command ") {
                            format!(
                                "sent the flash {command} while a program or erase was in progress"
                            )
                        } else {
                            "accessed the flash while a program or erase was in progress"
                                .to_string()
                        };
                        (what, "which the flash does not allow")
                    }
                    FlashRefusal::Length => (
                        format!("sent the flash {command} with an unsupported length or phase"),
                        "which the flash or SPI1 does not allow",
                    ),
                    FlashRefusal::Mode => (
                        format!("sent the flash {command} in an unsupported transfer mode"),
                        "which the flash or model does not run",
                    ),
                };
                let part = namer(part);
                format!(
                    "{part} {what} at {pc:#010x}{}{}, {why}, at {} ps",
                    symbol_text(symbol),
                    core_text(*app),
                    at.as_ps()
                )
            }
            Diagnostic::ChipUnsupportedClock {
                part,
                at,
                pc,
                app,
                symbol,
            } => {
                let part = namer(part);
                format!(
                    "{part} picked a CPU clock the model does not run, the RC fast clock or a reserved setting, at {pc:#010x}{}{} at {} ps",
                    symbol_text(symbol),
                    core_text(*app),
                    at.as_ps()
                )
            }
            Diagnostic::ChipRestart {
                part,
                at,
                pc,
                app,
                symbol,
            } => {
                let part = namer(part);
                format!(
                    "{part} reset itself at {pc:#010x}{}{} at {} ps; the model does not run the boot ROM, so the chip stays in reset",
                    symbol_text(symbol),
                    core_text(*app),
                    at.as_ps()
                )
            }
            Diagnostic::ChipStackOverflow {
                part,
                at,
                sp,
                pc,
                symbol,
            } => {
                let part = namer(part);
                format!(
                    "{part} moved its stack pointer to {sp:#06x}, under its RAM, at {pc:#010x}{} at {} ps; the sketch's stack ran out of RAM and its pushes overwrite the I/O registers, so use less RAM, such as fewer or smaller arrays and strings",
                    symbol_text(symbol),
                    at.as_ps()
                )
            }
            Diagnostic::ChipFaultRestart {
                part,
                at,
                reason,
                pc,
                app,
                symbol,
            } => {
                let part = namer(part);
                format!(
                    "{part} reset itself at {pc:#010x}{}{} {}, at {} ps",
                    symbol_text(symbol),
                    core_text(*app),
                    match reason {
                        ResetReason::Panic => "after a panic",
                        ResetReason::InterruptWatchdog => "after its interrupt watchdog fired",
                        ResetReason::TaskWatchdog => "after its task watchdog fired",
                        ResetReason::Watchdog => "after a watchdog fired",
                        ResetReason::Brownout => "after a brownout",
                        ResetReason::Unreadable => "with no reset reason the model can read",
                    },
                    at.as_ps()
                )
            }
            Diagnostic::ChipPowerOnRestart { part, at } => {
                let part = namer(part);
                format!(
                    "{part} supply returned at {} ps; power-on restart of the ESP32-S3 is not simulated yet",
                    at.as_ps()
                )
            }
            Diagnostic::ChipUnmappedLoad {
                part,
                at,
                address,
                pc,
                app,
                symbol,
            } => {
                let part = namer(part);
                format!(
                    "{part} loaded from {address:#010x} at {pc:#010x}{}{}, where the MMU maps no flash, at {} ps",
                    symbol_text(symbol),
                    core_text(*app),
                    at.as_ps()
                )
            }
            Diagnostic::ChipPsramPastEnd {
                part,
                at,
                address,
                write,
                pc,
                app,
                symbol,
            } => {
                let part = namer(part);
                format!(
                    "{part} {} {address:#010x} at {pc:#010x}{}{}, which is past the 8 MB PSRAM and not modelled, at {} ps",
                    if *write { "stored to" } else { "loaded from" },
                    symbol_text(symbol),
                    core_text(*app),
                    at.as_ps()
                )
            }
            Diagnostic::ChipUnmodeledRegister {
                part,
                at,
                address,
                register,
                pc,
                app,
                symbol,
                write,
                kept,
            } => {
                let part = namer(part);
                format!(
                    "{part} {} {register} at {address:#010x}, {} {} ps from {pc:#010x}{}{}",
                    if *write { "wrote" } else { "read" },
                    if *kept {
                        "whose effect the model does not run, at"
                    } else {
                        "which the model does not keep, first at"
                    },
                    at.as_ps(),
                    symbol_text(symbol),
                    core_text(*app)
                )
            }
            Diagnostic::TraceTooLarge {
                rows,
                limit,
                columns,
                at: None,
            } => format!(
                "the grid gives {rows} rows; the trace holds {limit} rows of {columns} columns; raise grid_ps or shorten stop_ps"
            ),
            Diagnostic::TraceTooLarge {
                limit,
                at: Some(at),
                ..
            } => format!(
                "the trace holds {limit} rows; the step at {} ps did not fit",
                at.as_ps()
            ),
            Diagnostic::TraceRowInterpolated { at, from, to } => format!(
                "the row at {} ps did not solve; it is the line between the steps at {} ps and {} ps",
                at.as_ps(),
                from.as_ps(),
                to.as_ps()
            ),
            Diagnostic::RatingCurrent(excursion) => over_rating(excursion, "A", namer),
            Diagnostic::RatingPower(excursion) => over_rating(excursion, "W", namer),
            Diagnostic::RatingVoltage(excursion) => outside_window(excursion, namer),
            Diagnostic::RatingSupplyLow(excursion) => supply_low(excursion, namer),
            Diagnostic::RegulatorCurrentLimit(excursion) => regulator_limit(excursion, namer),
            Diagnostic::RatingTemperature(excursion) => outside_temperature(excursion, namer),
            Diagnostic::MosfetBodyDiode(excursion) => mosfet_body_diode(excursion, namer),
            Diagnostic::NetworkHttp {
                at,
                method,
                host,
                path,
                status,
            } => format!(
                "{method} {host}{path} got {status}, breaking rule {} at {} ps, the first time",
                http_rule(*status),
                at.as_ps()
            ),
            Diagnostic::NetworkTls { at, host } => format!(
                "{host} sent a TLS alert at {} ps, breaking rule client_alert, the first time; pin the Orbe test CA or call setInsecure()",
                at.as_ps()
            ),
            Diagnostic::NetworkDns { at, part, name } => format!(
                "{} looked up `{name}`, which the network's DNS does not answer, at {} ps, breaking rule unknown_name, the first time",
                part.as_ref().map_or("a station".to_string(), namer),
                at.as_ps()
            ),
            Diagnostic::NetworkJoin { at, part } => format!(
                "{} failed the WPA2 handshake with reason 15 at {} ps, breaking rule password, the first time; the password the sketch passes to WiFi.begin is not the access point's",
                part.as_ref().map_or("a station".to_string(), namer),
                at.as_ps()
            ),
            Diagnostic::NetworkUnreachable { at, part, ip } => format!(
                "{} sent to {ip}, which no host on the network answers, at {} ps, breaking rule unreachable, the first time; the router forwards nothing, so reach a server by a name in the network's hosts",
                part.as_ref().map_or("a station".to_string(), namer),
                at.as_ps()
            ),
        }
    }

    fn data(&self) -> serde_json::Value {
        let mut data = self.fields();
        if self.on_app_cpu() {
            data["core"] = serde_json::json!("app");
        }
        data
    }

    /// Whether the code a chip diagnostic names ran on the APP CPU.
    fn on_app_cpu(&self) -> bool {
        matches!(
            self,
            Diagnostic::ChipUnsupportedInstruction { app: true, .. }
                | Diagnostic::ChipUnmappedFetch { app: true, .. }
                | Diagnostic::ChipHalted { app: true, .. }
                | Diagnostic::ChipUnsupportedSetting { app: true, .. }
                | Diagnostic::ChipEfuseProgram { app: true, .. }
                | Diagnostic::ChipFlashCommand { app: true, .. }
                | Diagnostic::ChipUnsupportedClock { app: true, .. }
                | Diagnostic::ChipRestart { app: true, .. }
                | Diagnostic::ChipFaultRestart { app: true, .. }
                | Diagnostic::ChipUnmappedLoad { app: true, .. }
                | Diagnostic::ChipPsramPastEnd { app: true, .. }
                | Diagnostic::ChipUnmodeledRegister { app: true, .. }
        )
    }

    fn fields(&self) -> serde_json::Value {
        match self {
            Diagnostic::NetlistSyntax {
                path,
                line,
                column,
                detail,
            } => serde_json::json!({
                "path": path,
                "line": line,
                "column": column,
                "detail": detail,
            }),
            Diagnostic::NetlistVersion { found, supported } => {
                serde_json::json!({ "found": found, "supported": supported })
            }
            Diagnostic::NetlistName {
                path,
                name,
                problem,
            } => {
                serde_json::json!({ "path": path, "name": name, "problem": problem })
            }
            Diagnostic::NetlistDuplicate { .. }
            | Diagnostic::NetFloating { .. }
            | Diagnostic::NetShort { .. }
            | Diagnostic::ChipFloatingInput { .. }
            | Diagnostic::ChipPowerOnRestart { .. } => {
                serde_json::json!({})
            }
            Diagnostic::NetlistUnknownNet { net, .. } => serde_json::json!({ "net": net }),
            Diagnostic::NoSupply { pins, .. } => serde_json::json!({ "pins": pins }),
            Diagnostic::NetlistPins {
                missing,
                unexpected,
                ..
            } => serde_json::json!({ "missing": missing, "unexpected": unexpected }),
            Diagnostic::NetlistUnit {
                field,
                expected,
                found,
                ..
            } => serde_json::json!({
                "field": field,
                "expected": expected,
                "found": found,
            }),
            Diagnostic::NetlistValue {
                field, value, rule, ..
            } => serde_json::json!({ "field": field, "value": value, "rule": rule }),
            Diagnostic::NetlistFirmware { line, rule, .. } => {
                serde_json::json!({ "field": "firmware", "line": line, "rule": rule })
            }
            Diagnostic::NetlistBlob {
                role,
                sha256,
                rule,
                bytes,
                found,
                ..
            } => serde_json::json!({
                "bytes": bytes,
                "found": found,
                "role": role.as_str(),
                "rule": rule,
                "sha256": sha256.to_string(),
            }),
            Diagnostic::NetlistSameNet {
                found, expected, ..
            } => serde_json::json!({ "expected": expected.as_str(), "found": found.as_str() }),
            Diagnostic::NetlistGround { net } => serde_json::json!({ "net": net }),
            Diagnostic::NetlistAnalysis { field, value, rule } => {
                serde_json::json!({ "field": field, "rule": rule, "value": value })
            }
            Diagnostic::NetlistSchedule { event, rule, .. } => {
                serde_json::json!({ "event": event, "rule": rule })
            }
            Diagnostic::NetlistWaveform {
                field, value, rule, ..
            } => serde_json::json!({ "field": field, "rule": rule, "value": value }),
            Diagnostic::NetlistWorld {
                field, name, rule, ..
            } => serde_json::json!({ "field": field, "name": name, "rule": rule }),
            Diagnostic::SolverSingular { .. } | Diagnostic::SolverNonFinite { .. } => {
                serde_json::json!({})
            }
            Diagnostic::SolverTooLarge {
                unknowns, limit, ..
            } => serde_json::json!({ "limit": limit, "unknowns": unknowns }),
            Diagnostic::SolverStepLimit { limit, .. }
            | Diagnostic::SolverStepWork { limit, .. } => {
                serde_json::json!({ "limit": limit })
            }
            Diagnostic::SolverConvergence {
                iterations,
                gmin,
                source_scale,
                solve,
                ..
            } => {
                let mut data = serde_json::json!({
                    "gmin": gmin,
                    "iterations": iterations,
                    "source_scale": source_scale,
                });
                if let Solve::Step { step_ps } | Solve::Probe { step_ps } = solve {
                    data["step_ps"] = serde_json::json!(step_ps);
                }
                data
            }
            Diagnostic::ChipUnsettled { rounds, .. } => serde_json::json!({ "rounds": rounds }),
            Diagnostic::ChipSupplyCycling { period_ps, .. } => {
                serde_json::json!({ "period_ps": period_ps })
            }
            Diagnostic::ChipProtocol { rule, .. } => serde_json::json!({ "rule": rule }),
            Diagnostic::ChipLinkMiswired { sender, .. } => {
                serde_json::json!({ "sender": sender.as_str() })
            }
            Diagnostic::ChipLinkUnsupported {
                peripheral, kind, ..
            } => {
                serde_json::json!({ "kind": kind, "peripheral": peripheral })
            }
            Diagnostic::ChipLinkLevels(levels) => serde_json::json!({
                "kind": levels.kind,
                "peripheral": levels.peripheral,
                "level": levels.level,
                "volts": significant(levels.volts),
                "limit": levels.limit,
                "limit_volts": significant(levels.limit_volts),
            }),
            Diagnostic::ChipUnsupportedInstruction {
                op,
                reason,
                pc,
                symbol,
                ..
            } => {
                serde_json::json!({ "op": op, "pc": pc, "reason": reason.name(), "symbol": symbol })
            }
            Diagnostic::ChipUnmappedFetch { pc, symbol, .. }
            | Diagnostic::ChipHalted { pc, symbol, .. } => {
                serde_json::json!({ "pc": pc, "symbol": symbol })
            }
            Diagnostic::ChipUnsupportedSetting {
                peripheral,
                setting,
                pc,
                symbol,
                ..
            } => serde_json::json!({
                "peripheral": peripheral,
                "pc": pc,
                "setting": setting.name(),
                "symbol": symbol,
            }),
            Diagnostic::ChipWatchdog {
                watchdog,
                stage,
                reset,
                ..
            } => {
                serde_json::json!({ "watchdog": watchdog, "stage": stage, "reset": reset })
            }
            Diagnostic::ChipEfuseProgram { pc, symbol, .. }
            | Diagnostic::ChipUnsupportedClock { pc, symbol, .. }
            | Diagnostic::ChipRestart { pc, symbol, .. } => {
                serde_json::json!({ "pc": pc, "symbol": symbol })
            }
            Diagnostic::ChipStackOverflow { sp, pc, symbol, .. } => {
                serde_json::json!({ "sp": sp, "pc": pc, "symbol": symbol })
            }
            Diagnostic::ChipFlashCommand {
                command,
                reason,
                pc,
                symbol,
                ..
            } => serde_json::json!({
                "command": command,
                "pc": pc,
                "reason": reason.name(),
                "symbol": symbol,
            }),
            Diagnostic::ChipFaultRestart {
                reason, pc, symbol, ..
            } => serde_json::json!({ "pc": pc, "reason": reason.name(), "symbol": symbol }),
            Diagnostic::ChipUnmappedLoad {
                address,
                pc,
                symbol,
                ..
            } => serde_json::json!({ "address": address, "pc": pc, "symbol": symbol }),
            Diagnostic::ChipPsramPastEnd {
                address,
                write,
                pc,
                symbol,
                ..
            } => serde_json::json!({
                "address": address,
                "pc": pc,
                "symbol": symbol,
                "write": write,
            }),
            Diagnostic::ChipUnmodeledRegister {
                address,
                register,
                pc,
                symbol,
                write,
                kept,
                ..
            } => serde_json::json!({
                "address": address,
                "kept": kept,
                "pc": pc,
                "register": register,
                "symbol": symbol,
                "write": write,
            }),
            Diagnostic::TraceTooLarge {
                rows,
                limit,
                columns,
                ..
            } => serde_json::json!({ "columns": columns, "limit": limit, "rows": rows }),
            Diagnostic::TraceRowInterpolated { from, to, .. } => {
                serde_json::json!({ "from_ps": from, "to_ps": to })
            }
            Diagnostic::RatingCurrent(excursion) | Diagnostic::RatingPower(excursion) => {
                let (tau_ps, average) = match excursion.basis {
                    Basis::Peak => (None, None),
                    Basis::Sustained { tau_ps, average } => (Some(tau_ps), Some(average.as_str())),
                };
                let mut data = serde_json::json!({
                    "average": average,
                    "held_ps": excursion.held_ps,
                    "limit": excursion.limit,
                    "now": excursion.held_ps.is_some(),
                    "over_ps": excursion.over_ps,
                    "peak": excursion.peak,
                    "peak_ps": excursion.peak_at,
                    "sample": excursion.sample,
                    "tau_ps": tau_ps,
                });
                if excursion.characterized
                    && let Some(map) = data.as_object_mut()
                {
                    map.insert("characterized".into(), serde_json::json!(true));
                }
                data
            }
            Diagnostic::RatingVoltage(excursion) => {
                serde_json::json!({
                    "high": excursion.high,
                    "low": excursion.low,
                    "over_ps": excursion.over_ps,
                    "peak": excursion.peak,
                    "peak_ps": excursion.peak_at,
                })
            }
            Diagnostic::RatingSupplyLow(excursion) => {
                let mut data = serde_json::json!({
                    "limit": excursion.min,
                    "over_ps": excursion.over_ps,
                    "peak_ps": excursion.peak_at,
                    "voltage": excursion.voltage,
                });
                if let Some(hz) = excursion.clock_hz {
                    data["clock_hz"] = serde_json::json!(hz);
                }
                data
            }
            Diagnostic::RegulatorCurrentLimit(excursion) => {
                serde_json::json!({
                    "current": excursion.current,
                    "limit": excursion.limit,
                    "over_ps": excursion.over_ps,
                    "peak_ps": excursion.peak_at,
                    "target": excursion.target,
                    "voltage": excursion.voltage,
                })
            }
            Diagnostic::RatingTemperature(excursion) => {
                serde_json::json!({
                    "high": excursion.high,
                    "low": excursion.low,
                    "over_ps": excursion.over_ps,
                    "peak": excursion.peak,
                    "peak_ps": excursion.peak_at,
                })
            }
            Diagnostic::MosfetBodyDiode(excursion) => {
                serde_json::json!({
                    "channel": excursion.channel,
                    "forward_voltage": excursion.forward_voltage,
                    "over_ps": excursion.over_ps,
                    "peak": excursion.peak,
                    "peak_ps": excursion.peak_at,
                })
            }
            Diagnostic::NetworkHttp {
                method,
                host,
                path,
                status,
                ..
            } => serde_json::json!({
                "host": host,
                "method": method,
                "path": path,
                "rule": http_rule(*status),
                "status": status,
            }),
            Diagnostic::NetworkTls { host, .. } => serde_json::json!({
                "host": host,
                "rule": "client_alert",
            }),
            Diagnostic::NetworkDns { part, name, .. } => serde_json::json!({
                "name": name,
                "part": part.as_ref().map(ToString::to_string),
                "rule": "unknown_name",
            }),
            Diagnostic::NetworkJoin { part, .. } => serde_json::json!({
                "part": part.as_ref().map(ToString::to_string),
                "rule": "password",
            }),
            Diagnostic::NetworkUnreachable { part, ip, .. } => serde_json::json!({
                "ip": ip,
                "part": part.as_ref().map(ToString::to_string),
                "rule": "unreachable",
            }),
        }
    }
}

/// ` on the APP CPU` for code the APP CPU ran, or nothing.
fn core_text(app: bool) -> &'static str {
    if app { " on the APP CPU" } else { "" }
}

/// ` in name+0x1c`, or nothing with no symbol.
fn symbol_text(symbol: &Option<String>) -> String {
    symbol
        .as_ref()
        .map(|name| format!(" in {name}"))
        .unwrap_or_default()
}

/// The rule as `data.rule` names it.
fn rule_text(rule: &ProtocolRule) -> String {
    serde_json::to_value(rule)
        .ok()
        .and_then(|name| name.as_str().map(str::to_string))
        .expect("a rule serializes to its name")
}

/// The same characters `data.value` uses. `Display` for a subnormal is hundreds of digits. A
/// value that is not finite, which `data.value` holds as `null`, is `NaN`, `inf` or `-inf`.
pub(crate) fn number_text(value: f64) -> String {
    if value.is_finite() {
        serde_json::to_string(&value).expect("a finite number serializes")
    } else {
        value.to_string()
    }
}

fn over_rating(excursion: &Excursion, unit: &str, namer: &dyn Fn(&Ref) -> String) -> String {
    let Excursion {
        quantity,
        limit,
        peak,
        over_ps,
        basis,
        sample,
        held_ps,
        characterized,
        ..
    } = excursion;
    let quantity = namer(quantity);
    let value = |v: f64| format!("{} {unit}", significant_text(v));
    let bound = if *characterized {
        format!("beyond the {} load its sheet characterizes", value(*limit))
    } else {
        format!("over its {} rating", value(*limit))
    };
    let rating = format!("{bound}{}", for_time(*over_ps));
    match (basis, held_ps) {
        (_, Some(held)) => format!(
            "{quantity} is {} now, {bound}; it warns if held about {} ps",
            value(*sample),
            significant_ps(held.get())
        ),
        (Basis::Sustained { tau_ps, average }, None) => format!(
            "{quantity} {} with a {} ms time constant{}, {rating}",
            sustained_text(*average, value(*peak)),
            significant_text(*tau_ps as f64 / 1e9),
            while_it_is(value(*sample), value(*peak))
        ),
        (Basis::Peak, None) => format!("{quantity} peaks at {}, {rating}", value(*peak)),
    }
}

/// `averages 3 W`, or `carries 43.4 mA RMS`: a sustained rating's filter reading.
pub fn sustained_text(average: Average, reading: String) -> String {
    match average {
        Average::Mean => format!("averages {reading}"),
        Average::Rms => format!("carries {reading} RMS"),
    }
}

/// `value` to 3 significant digits. A rating message prints its values so, and a value is
/// over its rating only when it is over after both are rounded.
pub fn significant(value: f64) -> f64 {
    if value == 0.0 {
        return 0.0;
    }
    if !value.is_finite() {
        return value;
    }
    format!("{value:.2e}").parse().unwrap_or(value)
}

/// [`significant`] as a message prints it: the characters `data` uses, with no `.0`.
pub fn significant_text(value: f64) -> String {
    let text = number_text(significant(value));
    match text.strip_suffix(".0") {
        Some(whole) => whole.to_string(),
        None => text,
    }
}

/// Whether `value` is over `limit` once both are rounded to 3 significant digits, when `limit`
/// is already [`significant`].
///
/// Rounding to 3 significant digits moves a finite positive number by at most half a
/// percent, so more than 1% away from `limit` the comparison needs no formatting. Inside
/// that band, and when `limit` is not a positive finite number, the check rounds `value`.
#[inline]
pub(crate) fn exceeds_rounded(value: f64, limit: f64) -> bool {
    match decided_without_rounding(value, limit) {
        Some(over) => over,
        None => significant(value) > limit,
    }
}

/// `Some` when `value` and `limit` are far enough apart that rounding cannot change
/// [`exceeds_rounded`]. `None` when the exact rounding has to run.
fn decided_without_rounding(value: f64, limit: f64) -> Option<bool> {
    if !(value > 0.0 && limit > 0.0) {
        return None;
    }
    let ratio = value / limit;
    if ratio > 1.01 {
        Some(true)
    } else if ratio < 0.99 {
        Some(false)
    } else {
        None
    }
}

/// `ps` to 2 significant digits, for a time a message gives as "about".
pub fn significant_ps(ps: u64) -> u64 {
    let digits = ps.checked_ilog10().unwrap_or(0);
    let scale = 10u64.pow(digits.saturating_sub(1));
    (ps + scale / 2) / scale * scale
}

/// ` while it is {sample}` beside a window's reading, or nothing when the two print the same,
/// as at an operating point, whose DC value fills the window.
pub fn while_it_is(sample: String, reading: String) -> String {
    if sample == reading {
        String::new()
    } else {
        format!(" while it is {sample}")
    }
}

/// ` for {over_ps} ps` once a run has been over for some time. Nothing for an operating
/// point, which has no duration, or for a finding first over on the last accepted step.
fn for_time(over_ps: Option<u64>) -> String {
    match over_ps {
        Some(over) if over > 0 => format!(" for {over} ps"),
        _ => String::new(),
    }
}

fn outside_window(excursion: &VoltageExcursion, namer: &dyn Fn(&Ref) -> String) -> String {
    let VoltageExcursion {
        pin,
        low,
        high,
        peak,
        over_ps,
        operating,
        ..
    } = excursion;
    let pin = namer(pin);
    if *operating {
        return match (low, high) {
            (Some(low), Some(high)) => format!(
                "{pin} peaks at {} V, outside its {} V to {} V operating voltage{}",
                significant_text(*peak),
                significant_text(*low),
                significant_text(*high),
                for_time(*over_ps)
            ),
            (None, Some(high)) => format!(
                "{pin} reaches {} V over the chip's ground, above its {} V maximum operating supply{}",
                significant_text(*peak),
                significant_text(*high),
                for_time(*over_ps)
            ),
            (_, None) => unreachable!("an operating voltage below a floor is rating.supply_low"),
        };
    }
    let window = match (low, high) {
        (Some(low), Some(high)) => format!(
            "its {} V to {} V rating",
            significant_text(*low),
            significant_text(*high)
        ),
        (Some(low), None) => format!("its {} V floor", significant_text(*low)),
        (None, Some(high)) => format!("its {} V ceiling", significant_text(*high)),
        (None, None) => unreachable!("a window rates a floor or a ceiling"),
    };
    let over_ground = if matches!(excursion.pin, Ref::Quantity(..)) {
        ""
    } else {
        " over the chip's ground"
    };
    format!(
        "{pin} reaches {} V{over_ground}, outside {window}{}",
        significant_text(*peak),
        for_time(*over_ps)
    )
}

fn outside_temperature(excursion: &TemperatureExcursion, namer: &dyn Fn(&Ref) -> String) -> String {
    format!(
        "{} sits at {} degC, outside its {} degC to {} degC operating temperature{}",
        namer(&excursion.part),
        significant_text(excursion.peak),
        significant_text(excursion.low),
        significant_text(excursion.high),
        for_time(excursion.over_ps)
    )
}

fn frequency_text(hz: u32) -> String {
    let hz = f64::from(hz);
    if hz >= 1e6 {
        format!("{} MHz", significant_text(hz / 1e6))
    } else if hz >= 1e3 {
        format!("{} kHz", significant_text(hz / 1e3))
    } else {
        format!("{} Hz", significant_text(hz))
    }
}

/// The rule a `network.http` status breaks. It is `unmatched_route` for 404 and 405, which no
/// route matched, and `refused_request` for a request the router refused before routing it.
fn http_rule(status: u16) -> &'static str {
    match status {
        404 | 405 => "unmatched_route",
        _ => "refused_request",
    }
}

fn supply_low(excursion: &SupplyExcursion, namer: &dyn Fn(&Ref) -> String) -> String {
    let SupplyExcursion {
        pin,
        min,
        clock_hz,
        voltage,
        over_ps,
        ..
    } = excursion;
    let pin = namer(pin);
    let at_clock = clock_hz
        .map(|hz| format!(" at {}", frequency_text(hz)))
        .unwrap_or_default();
    format!(
        "{pin} supply drops to {} V over the chip's ground, below its {} V minimum{at_clock}{}",
        significant_text(*voltage),
        significant_text(*min),
        for_time(*over_ps)
    )
}

fn regulator_limit(excursion: &CurrentLimitExcursion, namer: &dyn Fn(&Ref) -> String) -> String {
    let CurrentLimitExcursion {
        pin,
        limit,
        target,
        voltage,
        current,
        over_ps,
        ..
    } = excursion;
    let pin = namer(pin);
    format!(
        "{pin} regulator output can give {} A at {} V; the circuit asks for more, so it is giving {} A and has dropped as low as {} V{}",
        significant_text(*limit),
        significant_text(*target),
        significant_text(*current),
        significant_text(*voltage),
        for_time(*over_ps),
    )
}

fn mosfet_body_diode(excursion: &BodyDiodeExcursion, namer: &dyn Fn(&Ref) -> String) -> String {
    let BodyDiodeExcursion {
        part,
        channel,
        forward_voltage,
        peak,
        over_ps,
        ..
    } = excursion;
    let part = namer(part);
    let (high, low) = if *channel == "pmos" {
        ("drain", "source")
    } else {
        ("source", "drain")
    };
    format!(
        "{part} {high} sits {} V above {low}, past its {} V body diode forward voltage; the body diode is not simulated, so a real part would conduct from {high} to {low}{}",
        significant_text(*peak),
        significant_text(*forward_voltage),
        for_time(*over_ps),
    )
}

fn name_problem(problem: NameError) -> &'static str {
    match problem {
        NameError::Empty => "it is empty",
        NameError::TooLong => "it is longer than 64 bytes",
        NameError::BadChar => "it must be an ASCII letter, then letters, digits, or underscore",
        NameError::Reserved => "`net` is reserved",
    }
}

impl Serialize for Diagnostic {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            code: &'static str,
            severity: Severity,
            refs: Vec<Ref>,
            t_ps: Option<Time>,
            message: String,
            data: &'a serde_json::Value,
        }
        let data = self.data();
        Wire {
            code: self.code(),
            severity: self.severity(),
            refs: self.refs(),
            t_ps: self.at(),
            message: self.message(),
            data: &data,
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rounded_limit_compares_what_the_message_prints_on_a_three_digit_tie() {
        // Each value sits on a tie at the third digit, where binary rounding decides it.
        let ties = [
            (0.1255, 0.125),
            (0.02005, 0.02),
            (1.005, 1.0),
            (2.675, 2.67),
        ];
        for (value, limit) in ties {
            for (value, limit) in [(value, limit), (limit, value), (-value, -limit)] {
                assert_eq!(
                    exceeds_rounded(value, significant(limit)),
                    significant(value) > significant(limit),
                    "{value} {limit}"
                );
            }
        }
        assert!(exceeds_rounded(0.1255, 0.125), "0.1255 prints as 0.126");
        assert!(!exceeds_rounded(0.02005, 0.02), "0.02005 prints as 0.02");
        let mut value = 1e-6;
        while value < 1e4 {
            let tie = significant(value) + 5e-3 * libm::pow(10.0, libm::floor(libm::log10(value)));
            assert_eq!(
                exceeds_rounded(tie, significant(value)),
                significant(tie) > significant(value),
                "{tie} {value}"
            );
            value *= 1.07;
        }
    }

    #[test]
    fn a_device_names_each_protocol_rule_as_diagnostics_json_does() {
        for rule in ProtocolRule::ALL {
            assert_eq!(ProtocolRule::named(&rule_text(&rule)), Some(rule));
        }
        assert_eq!(ProtocolRule::named("glitch"), None);
    }

    #[test]
    fn rating_voltage_message_rounds_values_and_keeps_data_unrounded() {
        let diag = Diagnostic::RatingVoltage(VoltageExcursion {
            pin: "#s3__mod__u1.pin.GPIO4".parse().unwrap(),
            low: Some(-0.3),
            high: Some(3.600019234965837),
            peak: 4.76227892536249,
            peak_at: Time::from_ps(1_000_000),
            first: Time::from_ps(1_000_000),
            over_ps: Some(4_562_490_689),
            operating: false,
        });
        let value = serde_json::to_value(&diag).unwrap();
        assert_eq!(
            value["message"],
            "#s3__mod__u1.pin.GPIO4 reaches 4.76 V over the chip's ground, outside its -0.3 V to 3.6 V rating for 4562490689 ps"
        );
        assert_eq!(value["data"]["peak"], 4.76227892536249);
        assert_eq!(value["data"]["high"], 3.600019234965837);
        assert_eq!(value["data"]["low"], -0.3);

        let zero_floor = Diagnostic::RatingVoltage(VoltageExcursion {
            pin: "#c1.pin.a".parse().unwrap(),
            low: Some(-0.0),
            high: None,
            peak: -0.0012345,
            peak_at: Time::ZERO,
            first: Time::ZERO,
            over_ps: None,
            operating: false,
        });
        assert_eq!(
            zero_floor.message(),
            "#c1.pin.a reaches -0.00123 V over the chip's ground, outside its 0 V floor"
        );
    }

    #[test]
    fn a_value_far_from_its_rounded_limit_is_over_exactly_when_rounding_says_so() {
        let mut limits = vec![
            0.0,
            -0.0,
            -1.0,
            1.0,
            f64::MIN_POSITIVE,
            1e-320,
            f64::MAX,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        for exp in -12..=12 {
            let scale = libm::pow(10.0, exp as f64);
            for digits in [100, 101, 105, 110, 150, 500, 990, 995, 999] {
                limits.push(digits as f64 * scale / 100.0);
                limits.push(-(digits as f64) * scale / 100.0);
            }
        }
        for digits in 100..=999 {
            limits.push(digits as f64 / 100.0);
        }
        for limit in limits {
            let rounded = significant(limit);
            let mut values = vec![
                0.0,
                -0.0,
                rounded,
                -rounded,
                f64::MIN_POSITIVE,
                f64::NAN,
                f64::INFINITY,
                f64::NEG_INFINITY,
            ];
            if rounded.is_finite() && rounded != 0.0 {
                for factor in [
                    0.5, 0.97, 0.989, 0.99, 0.995, 1.0, 1.005, 1.009, 1.01, 1.011, 1.02, 2.0,
                ] {
                    values.push(rounded * factor);
                    values.push(-rounded.abs() * factor);
                }
            }
            for value in values {
                assert_eq!(
                    exceeds_rounded(value, rounded),
                    significant(value) > rounded,
                    "value {value:?} limit {limit:?} rounded {rounded:?}"
                );
            }
        }
    }
}
