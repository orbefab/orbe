use orbe_mcu::{Crash, FlashRefusal, ResetReason, Setting, Unsupported};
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

/// Who can act on a finding, which decides how a test and a build verdict judge it. Every code
/// has one group, in [`GROUPS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// The scene or the firmware can fix it. It fails a test unless the scene accepts it or the
    /// test expects it.
    BuildProblem,
    /// A reading outside the part's guaranteed range and inside its absolute maximum, or a
    /// module's own supply that only pull-up resistors lift past its maximum. It passes, and the
    /// verdict lists it to check on the bench.
    Margin,
    /// Something orbe does not model or support. It never fails a test, and the verdict reads
    /// not fully checked. A run it ends reads `STOPPED (orbe cannot run this)`.
    OrbeLimit,
    /// The solver could not go on. It stops the run, and the test fails.
    Solver,
    /// The netlist is not one this engine runs, so the run never starts.
    Input,
    /// A layout rule only `orbe check` reports. No verdict reads it.
    Lint,
}

impl Group {
    pub fn as_str(self) -> &'static str {
        match self {
            Group::BuildProblem => "build_problem",
            Group::Margin => "margin",
            Group::OrbeLimit => "orbe_limit",
            Group::Solver => "solver",
            Group::Input => "input",
            Group::Lint => "lint",
        }
    }

    /// The group of `code`, an engine code or one of the scene's lint codes. `None` for a code
    /// no table here names.
    pub fn of(code: &str) -> Option<Group> {
        GROUPS
            .iter()
            .find(|(c, _)| *c == code)
            .map(|(_, group)| *group)
    }

    /// The group of a warning of `code` that broke `rule`. A rule of `net.undriven` sets its own,
    /// and so does a contrast knob.
    pub fn of_rule(code: &str, rule: Option<&str>) -> Option<Group> {
        match (code, rule) {
            ("net.undriven", Some(rule)) => UndrivenRule::ALL
                .into_iter()
                .find(|each| each.name() == rule)
                .map(UndrivenRule::group),
            ("chip.protocol", Some(rule)) if rule == ProtocolRule::ContrastKnob.name() => {
                Some(Group::Margin)
            }
            _ => Group::of(code),
        }
    }
}

/// Each code with its group: the engine's codes, then the scene's lint codes, which the scene
/// reader reports and which share this list. A test holds every engine code to a row.
pub const GROUPS: &[(&str, Group)] = &[
    ("netlist.syntax", Group::Input),
    ("netlist.version", Group::Input),
    ("netlist.name", Group::Input),
    ("netlist.duplicate", Group::Input),
    ("netlist.unknown_net", Group::Input),
    ("netlist.pins", Group::Input),
    ("netlist.unit", Group::Input),
    ("netlist.value", Group::Input),
    ("netlist.firmware", Group::Input),
    ("netlist.blob", Group::Input),
    ("netlist.same_net", Group::Input),
    ("netlist.ground", Group::Input),
    ("netlist.analysis", Group::Input),
    ("netlist.schedule", Group::Input),
    ("netlist.world", Group::Input),
    ("netlist.waveform", Group::Input),
    ("net.floating", Group::BuildProblem),
    ("net.undriven", Group::BuildProblem),
    ("scene.no_supply", Group::BuildProblem),
    ("net.short", Group::BuildProblem),
    ("solver.singular", Group::Solver),
    ("solver.nonfinite", Group::Solver),
    ("solver.too_large", Group::Solver),
    ("solver.step_limit", Group::Solver),
    ("solver.step_work", Group::Solver),
    ("solver.convergence", Group::Solver),
    ("chip.unsettled", Group::BuildProblem),
    ("chip.supply_cycling", Group::BuildProblem),
    ("chip.protocol", Group::BuildProblem),
    ("chip.unmodeled_feature", Group::OrbeLimit),
    ("chip.supply_low", Group::Margin),
    ("chip.input_level", Group::Margin),
    ("net.slow_edge", Group::Margin),
    ("chip.glass_settings", Group::BuildProblem),
    ("chip.link_miswired", Group::BuildProblem),
    ("chip.link_unsupported", Group::OrbeLimit),
    ("chip.link_levels", Group::BuildProblem),
    ("chip.floating_input", Group::BuildProblem),
    ("chip.unsupported_instruction", Group::OrbeLimit),
    ("chip.unmapped_fetch", Group::OrbeLimit),
    ("chip.halted", Group::BuildProblem),
    ("chip.unsupported_setting", Group::OrbeLimit),
    ("chip.watchdog", Group::BuildProblem),
    ("chip.efuse_program", Group::OrbeLimit),
    ("chip.flash_command", Group::OrbeLimit),
    ("chip.unsupported_clock", Group::OrbeLimit),
    ("chip.restart", Group::BuildProblem),
    ("chip.crashed", Group::BuildProblem),
    ("chip.stack_overflow", Group::BuildProblem),
    ("chip.data_overwritten", Group::Margin),
    ("chip.fault_restart", Group::BuildProblem),
    ("chip.strap", Group::BuildProblem),
    ("chip.flash_pin", Group::BuildProblem),
    ("chip.unmapped_load", Group::OrbeLimit),
    ("chip.psram_past_end", Group::OrbeLimit),
    ("chip.unmodeled_register", Group::OrbeLimit),
    ("trace.too_large", Group::OrbeLimit),
    ("trace.row_interpolated", Group::OrbeLimit),
    ("rating.current", Group::BuildProblem),
    ("rating.power", Group::BuildProblem),
    ("rating.voltage", Group::BuildProblem),
    ("rating.supply_low", Group::Margin),
    ("rating.supply_reversed", Group::BuildProblem),
    ("regulator.current_limit", Group::BuildProblem),
    ("rating.temperature", Group::BuildProblem),
    ("capacitor.power_on_surge", Group::OrbeLimit),
    ("network.http", Group::BuildProblem),
    ("network.tls", Group::BuildProblem),
    ("network.dns", Group::BuildProblem),
    ("network.join", Group::BuildProblem),
    ("network.unreachable", Group::BuildProblem),
    ("scene.shorted", Group::BuildProblem),
    ("scene.led_no_resistor", Group::BuildProblem),
    ("scene.no_model", Group::OrbeLimit),
    ("scene.unplaced", Group::Lint),
    ("scene.unconnected", Group::BuildProblem),
    ("scene.covered_hole", Group::Lint),
    ("scene.idle_wire", Group::Lint),
    ("scene.overlap", Group::Lint),
    ("scene.keepout", Group::Lint),
    ("scene.fit", Group::Lint),
    ("scene.fit_unchecked", Group::Lint),
    ("scene.moving_wire", Group::Lint),
    ("scene.part_file", Group::Lint),
];

/// The rules `code` checks, for a code an `accept` can name that checks more than one. An
/// `accept` entry and an `expect warning` on such a code name the one rule they mean, so neither
/// covers a warning about another. Empty for every other code.
pub fn rules(code: &str) -> Vec<&'static str> {
    match code {
        "chip.protocol" => ProtocolRule::ALL.map(ProtocolRule::name).to_vec(),
        "net.undriven" => UndrivenRule::ALL.map(UndrivenRule::name).to_vec(),
        "net.slow_edge" => crate::edges::EdgeRule::ALL
            .map(crate::edges::EdgeRule::key)
            .to_vec(),
        _ => Vec::new(),
    }
}

/// What an `accept` entry names to cover a warning: the ref the warning is about, which is its
/// first ref of a kind its code can be about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    /// A pin, such as `rating.voltage` on `#u1.pin.VCC`.
    Pin,
    /// A part, such as `chip.protocol` on `#u1`.
    Part,
    /// A net, such as `net.floating` on `#net.A6`.
    Net,
    /// A quantity, such as `rating.current` on `#led1.i`.
    Quantity,
}

impl Subject {
    /// What a warning of `code` can be about, for each warning an `accept` may name: a build
    /// problem or a margin warning a run raises. A rating is about what the part rates: a
    /// chip's `rating.current` and `rating.voltage` are about a pin, and a two-terminal part's
    /// are about its `i` and `v`. Empty for any other code, such as an orbe limit or
    /// `net.short`, an error that refuses the netlist before anything runs.
    pub fn of(code: &str) -> &'static [Subject] {
        match code {
            "net.floating" | "net.slow_edge" => &[Subject::Net],
            "rating.current" | "rating.voltage" => &[Subject::Pin, Subject::Quantity],
            "chip.link_levels"
            | "chip.floating_input"
            | "chip.input_level"
            | "net.undriven"
            | "rating.supply_low"
            | "rating.supply_reversed"
            | "regulator.current_limit"
            | "scene.unconnected" => &[Subject::Pin],
            "rating.power" => &[Subject::Quantity],
            "scene.no_supply"
            | "chip.unsettled"
            | "chip.supply_cycling"
            | "chip.protocol"
            | "chip.supply_low"
            | "chip.glass_settings"
            | "chip.link_miswired"
            | "chip.halted"
            | "chip.watchdog"
            | "chip.restart"
            | "chip.stack_overflow"
            | "chip.data_overwritten"
            | "chip.crashed"
            | "chip.fault_restart"
            | "chip.strap"
            | "chip.flash_pin"
            | "rating.temperature"
            | "network.http"
            | "network.tls"
            | "network.dns"
            | "network.join"
            | "network.unreachable"
            | "scene.shorted"
            | "scene.led_no_resistor" => &[Subject::Part],
            _ => &[],
        }
    }

    /// What `r` is, as an `accept` entry names it. `None` for a ref no entry names, such as a
    /// logic signal or a world quantity.
    pub fn of_ref(r: &Ref) -> Option<Subject> {
        match r {
            Ref::Pin(..) => Some(Subject::Pin),
            Ref::Part(_) => Some(Subject::Part),
            Ref::Net(_) => Some(Subject::Net),
            Ref::Quantity(..) => Some(Subject::Quantity),
            Ref::Logic(..) | Ref::World(_) => None,
        }
    }

    /// Whether a warning of `code` about `r` is one an `accept` entry can name.
    pub fn names(code: &str, r: &Ref) -> bool {
        Subject::of_ref(r).is_some_and(|subject| Subject::of(code).contains(&subject))
    }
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
    /// A changeover switch's position is neither 1 nor 3.
    Position,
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
    /// A device event's integer is outside its span, 0 to `max`, such as a touch coordinate of a
    /// `cst816` outside 0 to 4095.
    Span {
        max: i64,
    },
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
    /// A rail of an `axp2101` has no such voltage.
    Step,
    /// An ESP32-S3's `console` sends bytes to a port with no USB host (`usb_host` false).
    NoHost,
    /// A round glass has a width and a height that differ. The circle is about the glass centre,
    /// so the two sides are equal.
    Square,
    /// A `ds3231` with no cell is given the time it kept before t = 0.
    NoCell,
    /// A threshold's typical switch point is outside its guaranteed limits, or its typical
    /// `fall` is above its typical `rise`, or only one of `low` and `high` gives a typical.
    Typical,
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
            ValueRule::Position => "position",
            ValueRule::BelowOne => "below_one",
            ValueRule::AboveHigh => "above_high",
            ValueRule::Hysteresis => "hysteresis",
            ValueRule::AboveResistance => "above_resistance",
            ValueRule::AboveDrop => "above_drop",
            ValueRule::Unsupported => "unsupported",
            ValueRule::Span { .. } => "span",
            ValueRule::Leds => "leds",
            ValueRule::Delay => "delay",
            ValueRule::Range(_) => "range",
            ValueRule::Finite => "finite",
            ValueRule::Distinct => "distinct",
            ValueRule::Serial => "serial",
            ValueRule::Detents => "detents",
            ValueRule::Step => "step",
            ValueRule::NoHost => "no_host",
            ValueRule::Square => "square",
            ValueRule::NoCell => "no_cell",
            ValueRule::Typical => "typical",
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
                // A share, whose unit is `1`, reads as a bare number.
                let end = |v: f64| match unit {
                    "1" => number_text(v),
                    _ => format!("{} {unit}", number_text(v)),
                };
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
    /// [`FirmwareRule::Region`] on an `esp32`'s flash.
    #[serde(rename = "region")]
    Esp32Region,
    /// An `esp32`'s flash with no bootloader where the ROM reads it, or no partition table.
    #[serde(rename = "image")]
    Esp32Image,
    /// A `rom` that is none of the classic ESP32's, or a program that is no flash.
    #[serde(rename = "rom")]
    Esp32Rom,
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
    /// A command the chip cannot take: a command word cut short by a release of CS, phases
    /// past the command word, an opcode other than the one that command takes, data lanes that
    /// do not match that opcode, too few parameter bytes, or a window past the panel.
    Command,
    /// An I2C target's SDA change came due while SCL was high, so SDA stayed.
    SdaWhileSclHigh,
    /// A bit whose high or low sat outside the timing windows.
    Bit,
    /// A read that came sooner than the sensor answers one: inside its warm-up after power-on,
    /// or before its minimum interval after the last read it answered.
    Interval,
    /// A sketch addressed a part on I2C whose `CSB` was low, which is SPI mode, so it does not
    /// answer.
    Spi,
    /// A `config` (0xF5) write arrived in normal mode and would have changed `config`, so it was
    /// ignored (BST-BMP280-DS001 §4.3.5).
    ConfigInNormal,
    /// The moving draw pulled an SG90's supply under 3.0 V. The shaft holds.
    SupplySag,
    /// An HD44780 operation attempted in 8-bit bus mode over a 4-bit PCF8574 backpack.
    BusWidth,
    /// A 5×10 font selection on a 5×8 character LCD.
    Font,
    /// An HD44780 command or data write arrived after its internal reset's busy time and before
    /// its power-on reset wait elapsed (15 ms after VCC reaches 4.5 V), and ran.
    InitWait,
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
    /// shows no characters, and no turn of a knob brings them.
    Contrast,
    /// The same with `V0` on a potentiometer that brings the characters back when it is turned.
    /// It says why the glass is blank, and the build is sound.
    ContrastKnob,
    /// An HD44780 command or data write arrived inside its internal reset's busy time (10 ms
    /// after VCC reaches 4.5 V, or the 40 ms wait below it), and was dropped.
    InitBusy,
    /// A 1-Wire temperature sensor answered `Read Scratchpad [BEh]` with stale data while a
    /// `Convert T [44h]` conversion was still running.
    Converting,
    /// An ultrasonic sensor saw a `TRIG` high pulse shorter than its 10 us minimum and ignored it.
    TriggerWidth,
    /// A TFT controller took a command inside a wait its sheet sets after a reset, `SWRESET`,
    /// `SLPIN` or `SLPOUT`. The command still runs.
    Timing,
    /// A TFT controller took a transaction it cannot read on 4-wire SPI: a phase on more than
    /// one lane, data on more than one lane, or bits that are not whole bytes.
    Bus,
    /// An SD card module drove `MISO` while its `CS` was high, on a line another chip answers on.
    MisoHeld,
    /// An SPI target's `CS`, which the firmware drives itself, changed inside a transfer.
    CsInTransfer,
    /// A motion sensor's register was written before its start-up was over, and the write was
    /// dropped.
    InitWrite,
    /// A screen took pixels in a window with an odd start or size, where its sheet allows even
    /// ones only. orbe draws them where they were sent.
    OddWindow,
    /// A screen took pixels while its frame memory was closed to the SPI bus. It draws none.
    MemoryClosed,
    /// An HX711 was clocked with no reading ready, or past the 27 pulses of a read.
    ReadEarly,
    /// A read of an HX711 stopped before its 25th pulse.
    ReadShort,
    /// An input of an HX711 was outside the voltages it can measure at.
    CommonMode,
}

impl ProtocolRule {
    pub(crate) const ALL: [ProtocolRule; 29] = [
        ProtocolRule::Command,
        ProtocolRule::SdaWhileSclHigh,
        ProtocolRule::Bit,
        ProtocolRule::Interval,
        ProtocolRule::Spi,
        ProtocolRule::ConfigInNormal,
        ProtocolRule::SupplySag,
        ProtocolRule::BusWidth,
        ProtocolRule::Font,
        ProtocolRule::InitWait,
        ProtocolRule::EnableCycle,
        ProtocolRule::EnableWidth,
        ProtocolRule::Setup,
        ProtocolRule::Hold,
        ProtocolRule::Contrast,
        ProtocolRule::ContrastKnob,
        ProtocolRule::InitBusy,
        ProtocolRule::Converting,
        ProtocolRule::TriggerWidth,
        ProtocolRule::Timing,
        ProtocolRule::Bus,
        ProtocolRule::MisoHeld,
        ProtocolRule::CsInTransfer,
        ProtocolRule::InitWrite,
        ProtocolRule::OddWindow,
        ProtocolRule::MemoryClosed,
        ProtocolRule::ReadEarly,
        ProtocolRule::ReadShort,
        ProtocolRule::CommonMode,
    ];

    /// Its place in [`ALL`](Self::ALL).
    pub(crate) const fn index(self) -> usize {
        self as usize
    }

    /// Its name in `diagnostics.json`, in an `accept` entry and in an `expect warning`.
    pub const fn name(self) -> &'static str {
        match self {
            ProtocolRule::Command => "command",
            ProtocolRule::SdaWhileSclHigh => "sda_while_scl_high",
            ProtocolRule::Bit => "bit",
            ProtocolRule::Interval => "interval",
            ProtocolRule::Spi => "spi",
            ProtocolRule::ConfigInNormal => "config_in_normal",
            ProtocolRule::SupplySag => "supply_sag",
            ProtocolRule::BusWidth => "bus_width",
            ProtocolRule::Font => "font",
            ProtocolRule::InitWait => "init_wait",
            ProtocolRule::EnableCycle => "enable_cycle",
            ProtocolRule::EnableWidth => "enable_width",
            ProtocolRule::Setup => "setup",
            ProtocolRule::Hold => "hold",
            ProtocolRule::Contrast => "contrast",
            ProtocolRule::ContrastKnob => "contrast_knob",
            ProtocolRule::InitBusy => "init_busy",
            ProtocolRule::Converting => "converting",
            ProtocolRule::TriggerWidth => "trigger_width",
            ProtocolRule::MisoHeld => "miso_held",
            ProtocolRule::CsInTransfer => "cs_in_transfer",
            ProtocolRule::InitWrite => "init_write",
            ProtocolRule::OddWindow => "odd_window",
            ProtocolRule::MemoryClosed => "memory_closed",
            ProtocolRule::ReadEarly => "read_early",
            ProtocolRule::ReadShort => "read_short",
            ProtocolRule::CommonMode => "common_mode",
            ProtocolRule::Timing => "timing",
            ProtocolRule::Bus => "bus",
        }
    }

    /// The rule a device names in `Cx::broke`, by its [`name`](Self::name).
    pub(crate) fn named(name: &str) -> Option<ProtocolRule> {
        ProtocolRule::ALL
            .into_iter()
            .find(|rule| rule.name() == name)
    }
}

/// What a part has and its model does not run. The part goes on without it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    /// Pixels in a format a screen does not draw here.
    PixelFormat,
    /// A `bmp280` or `bme280` took `spi3w_en`, 3-wire SPI.
    Spi3w,
    /// A sketch talked SPI to a `bmp280` or `bme280`, which answers on I2C only.
    Spi,
    /// A scroll command. The picture stays still.
    Scroll,
    /// A read from a screen, which answers none.
    Read,
    /// A screen's partial or idle mode, refresh order bit, flipped gate scan, or a mode of its
    /// light or colour.
    PanelMode,
    /// A `ds18b20` saw a bus reset with `VDD` at or below 0.1 V, parasite power.
    ParasitePower,
    /// An `mpu6050`'s FIFO.
    Fifo,
    /// An `mpu6050`'s digital motion processor.
    Dmp,
    /// An `mpu6050`'s auxiliary I2C master or bypass.
    AuxI2c,
    /// An `mpu6050`'s interrupts and FSYNC. Its INT pin stays undriven.
    Interrupt,
    /// An `mpu6050`'s low-power cycling or an axis in standby. Every axis keeps sampling.
    LowPower,
    /// An `mpu6050`'s self-test. The axes read their inputs.
    SelfTest,
    /// A command an SD card has and the model does not run.
    SdCommand,
    /// A screen's TE pulses at each line, or from a line the firmware picks.
    TearingLines,
    /// A command or a register of a touch controller that the model does not have.
    TouchAccess,
    /// SPI, or a register write or a command of a `qmi8658`, for something other than reading its
    /// motion.
    MotionAccess,
    /// A `qmi8658`'s AttitudeEngine.
    AttitudeEngine,
    /// A rail of an `axp2101` with no pin, or a voltage its regulator does not have.
    PowerRail,
    /// A setting of an `axp2101`'s charger or its input limits that the model does not follow.
    PowerCharger,
    /// The parameters or a reset of an `axp2101`'s fuel gauge.
    PowerGauge,
    /// Another register of an `axp2101`, such as its sleep or its watchdog.
    PowerAccess,
    /// A `ds3231`'s 32.768 kHz output.
    #[serde(rename = "output_32khz")]
    Output32Khz,
    /// The EEPROM beside a `ds3231` on its module.
    ModuleEeprom,
    /// A setting a sketch sends a `neo6m`.
    GpsCommand,
}

impl Feature {
    pub(crate) const ALL: [Feature; 25] = [
        Feature::PixelFormat,
        Feature::Spi3w,
        Feature::Spi,
        Feature::Scroll,
        Feature::Read,
        Feature::PanelMode,
        Feature::ParasitePower,
        Feature::Fifo,
        Feature::Dmp,
        Feature::AuxI2c,
        Feature::Interrupt,
        Feature::LowPower,
        Feature::SelfTest,
        Feature::SdCommand,
        Feature::TearingLines,
        Feature::TouchAccess,
        Feature::MotionAccess,
        Feature::AttitudeEngine,
        Feature::PowerRail,
        Feature::PowerCharger,
        Feature::PowerGauge,
        Feature::PowerAccess,
        Feature::Output32Khz,
        Feature::ModuleEeprom,
        Feature::GpsCommand,
    ];

    /// Its place in [`ALL`](Self::ALL).
    pub(crate) const fn index(self) -> usize {
        self as usize
    }

    /// Its name in `diagnostics.json`.
    pub const fn name(self) -> &'static str {
        match self {
            Feature::PixelFormat => "pixel_format",
            Feature::Spi3w => "spi3w",
            Feature::Spi => "spi",
            Feature::Scroll => "scroll",
            Feature::Read => "read",
            Feature::PanelMode => "panel_mode",
            Feature::ParasitePower => "parasite_power",
            Feature::Fifo => "fifo",
            Feature::Dmp => "dmp",
            Feature::AuxI2c => "aux_i2c",
            Feature::Interrupt => "interrupt",
            Feature::LowPower => "low_power",
            Feature::SelfTest => "self_test",
            Feature::SdCommand => "sd_command",
            Feature::TearingLines => "tearing_lines",
            Feature::TouchAccess => "touch_access",
            Feature::MotionAccess => "motion_access",
            Feature::AttitudeEngine => "attitude_engine",
            Feature::PowerRail => "power_rail",
            Feature::PowerCharger => "power_charger",
            Feature::PowerGauge => "power_gauge",
            Feature::PowerAccess => "power_access",
            Feature::Output32Khz => "output_32khz",
            Feature::ModuleEeprom => "module_eeprom",
            Feature::GpsCommand => "gps_command",
        }
    }

    /// The feature a device names in `Cx::unmodeled`, by its name in `diagnostics.json`.
    pub(crate) fn named(name: &str) -> Option<Feature> {
        Feature::ALL
            .into_iter()
            .find(|feature| feature.name() == name)
    }

    /// What the firmware did, and what the model does instead.
    fn what(self) -> &'static str {
        match self {
            Feature::PixelFormat => {
                "started a pixel write in a pixel format orbe does not draw, so it draws none of it. 16 bits a pixel works"
            }
            Feature::Spi3w => "was set to 3-wire SPI",
            Feature::Spi => "was clocked over SPI with CSB low, so it answered nothing",
            Feature::Scroll => "took a scroll command, so its picture stays still",
            Feature::Read => "took a read, so what it answers is not its own data",
            Feature::PanelMode => {
                "took a command for a panel mode orbe does not run, such as partial or idle mode, a scan or refresh order, or a mode of its brightness or colour, so its picture does not show that mode"
            }
            Feature::ParasitePower => {
                "saw a 1-Wire reset with VDD at or below 0.1 V, which is parasite power, so it did not answer"
            }
            Feature::Fifo => {
                "took a register access that turns on or reads its FIFO, so the FIFO stays empty. The data registers from 0x3B are modelled"
            }
            Feature::Dmp => {
                "took a register access that turns on, loads or reads its digital motion processor. The data registers from 0x3B are modelled"
            }
            Feature::AuxI2c => {
                "took a register write that turns on its auxiliary I2C master or bypass"
            }
            Feature::Interrupt => {
                "took a register write that turns on an interrupt or FSYNC, so INT stays undriven"
            }
            Feature::LowPower => {
                "took a register write that turns on low-power cycling or axis standby, so every axis keeps sampling"
            }
            Feature::SelfTest => {
                "took a register write that turns on a self-test, so the axes read their inputs without the self-test response"
            }
            Feature::SdCommand => {
                "took a command for a register or a mode of the card, so it answered that it does not know it. Blocks read, write and erase"
            }
            Feature::TearingLines => {
                "was set to pulse TE at each line or from a line the firmware picks, so TE pulses once a refresh, at no known line"
            }
            Feature::TouchAccess => {
                "took a command or a register access that its public drivers do not need for a finger, so the command did nothing or the register read 0. One finger's touch works"
            }
            Feature::MotionAccess => {
                "was asked for something past its motion and temperature readings, such as SPI, its FIFO, a step or tap engine, self-test, calibration or a rate it does not have, so that part does nothing"
            }
            Feature::AttitudeEngine => {
                "had its AttitudeEngine turned on, so the registers of its quaternion and its velocity hold no motion. The acceleration, the rotation and the temperature are modelled"
            }
            Feature::PowerRail => {
                "turned on a rail with no pin here, or set DCDC1 or ALDO1 to another voltage than the board starts with, so no voltage changed. DCDC1 and ALDO1 turn on and off"
            }
            Feature::PowerCharger => {
                "took a charger or input setting that changes nothing here, such as an input limit, the JEITA profile or a charge that does not end. The charge current, the target and the on bit are modelled"
            }
            Feature::PowerGauge => {
                "took a reset or parameters for its fuel gauge, so its percentage stays the part's battery_charge"
            }
            Feature::PowerAccess => {
                "was asked for something past its rails, charger, ADC and power key, such as sleep, its watchdog, another power-off voltage or a register its datasheet does not have, so nothing changed"
            }
            Feature::Output32Khz => {
                "had its 32.768 kHz output turned on, so that pin stays high and gives no pulses"
            }
            Feature::ModuleEeprom => {
                "has an EEPROM beside it on the module, at address 0x57, which the firmware addressed. orbe has no model of it, so nothing answered there"
            }
            Feature::GpsCommand => {
                "took a setting or a request over its serial port, in UBX or a $PUBX line, which it did not follow. It goes on as it left the factory: 9600 baud, each sentence once a second"
            }
        }
    }
}

/// What a part did on a supply under its minimum operating voltage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LowSupplyWork {
    /// An `sg90` followed its pulse between 3.0 V and 4.5 V, slower than at 4.8 V.
    Move,
    /// An `hd44780` ran a bus cycle under its module's minimum.
    BusCycle,
}

impl LowSupplyWork {
    /// Its name in `diagnostics.json`.
    pub const fn name(self) -> &'static str {
        match self {
            LowSupplyWork::Move => "move",
            LowSupplyWork::BusCycle => "bus_cycle",
        }
    }

    /// The work a device names in `Cx::supply_low`, by its name in `diagnostics.json`.
    pub(crate) fn named(name: &str) -> Option<LowSupplyWork> {
        match name {
            "move" => Some(LowSupplyWork::Move),
            "bus_cycle" => Some(LowSupplyWork::BusCycle),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Diagnostic {
    /// JSON is malformed or does not match the v0 schema.
    ///
    /// No refs. `t_ps` is `null`.
    ///
    /// `detail` is the parser text. A typo such as `resistence` lands here. A repeated pin key
    /// lands here, with that key in `detail`. Bytes after the JSON value land here. Trailing
    /// whitespace does not. Any other `version` is reported only as `netlist.version`, including
    /// when the rest of the document is broken.
    NetlistSyntax {
        path: String,
        line: usize,
        column: usize,
        detail: String,
    },
    /// `version` is not one this engine reads. `supported` is every version it reads.
    ///
    /// No refs. `t_ps` is `null`.
    ///
    /// `supported` lists every version this engine reads, `[1]`.
    NetlistVersion {
        found: u64,
        supported: &'static [u64],
    },
    /// A name breaks the grammar, or a part is named `net`.
    ///
    /// No refs. `t_ps` is `null`.
    ///
    /// `problem` is `empty`, `too_long`, `bad_char`, or `reserved`.
    ///
    /// `reserved` is a part named `net`. The name grammar is in [netlist.md](netlist.md).
    NetlistName {
        path: String,
        name: String,
        problem: NameError,
    },
    /// Two parts, or two nets, share a name.
    ///
    /// The `refs` array holds one ref, `#<part>` or `#net.<name>`. `t_ps` is `null`.
    NetlistDuplicate { name: Ref },
    /// A pin names a net that is not in `nets`.
    ///
    /// Refs is the pin, for example `#r2.pin.b`. `t_ps` is `null`.
    ///
    /// `data` holds `net`, the missing name.
    NetlistUnknownNet { pin: Ref, net: String },
    /// A part's pin keys differ from its kind's pin set.
    ///
    /// Refs is the part. `t_ps` is `null`.
    ///
    /// `missing` follows the kind's pin order. `unexpected` is sorted by name.
    NetlistPins {
        part: Ref,
        missing: Vec<&'static str>,
        unexpected: Vec<String>,
    },
    /// A value's `unit` is not the unit its field is measured in.
    ///
    /// Refs is the part. `t_ps` is `null`.
    ///
    /// Resistance must be `ohm`. Voltage must be `V`. Current must be `A`. A source waveform's
    /// levels take the source's unit, with dotted fields such as `voltage.final` and
    /// `current.pulsed`. Capacitance must be `F`. A switch's `on_resistance` and `off_resistance`
    /// must be `ohm`, `bounce.window` must be `ps`, and `bounce.max_bounces` must be `1`. The
    /// diode, LED, zener and linear regulator fields, the `ratings.current` and `ratings.power`
    /// fields, and an `atmega328p`'s five `ratings` fields take the units in
    /// [netlist.md](netlist.md).
    NetlistUnit {
        part: Ref,
        field: Cow<'static, str>,
        expected: &'static str,
        found: String,
    },
    /// A value is outside its field's domain.
    ///
    /// Refs is the part. `t_ps` is `null`.
    ///
    /// `rule` is `positive`, `finite_reciprocal`, `finite_junction`, `bounce_room`, `non_negative`,
    /// `fraction`, `position`, `below_one`, `above_high`, `hysteresis`, `above_resistance`, `above_drop`,
    /// `unsupported`, `span`, `leds`, `delay`, `range`, `finite`, `distinct`, `serial`, `detents`,
    /// `no_host`, `square`, `step`, or `no_cell`. Resistance must be positive, and its reciprocal must be finite. A
    /// value that breaks both reports `positive`. A potentiometer's `resistance` follows those
    /// rules. Its `position` must be inside (0, 1), which breaks `fraction`. A leg, `position *
    /// resistance` or `(1 - position) * resistance`, that breaks the resistance rules is
    /// `netlist.value` on field `resistance`, and `value` is that leg. A source's voltage or
    /// current, and each level of its waveform, only has to be finite and in its unit. The diode
    /// and LED fields follow the resistance rules. `saturation_current` and `emission_coefficient`
    /// also follow `finite_junction`, as [netlist.md](netlist.md) defines it. A zener's seven
    /// fields follow the resistance rules. `zener_impedance` must exceed `series_resistance +
    /// breakdown_resistance`, which breaks `above_resistance`. `zener_voltage` must exceed
    /// `zener_current` times that sum, which breaks `above_drop`. The derived breakdown junction
    /// follows `finite_junction`, naming `zener_impedance` or `zener_voltage` as
    /// [netlist.md](netlist.md#zener) says. An inequality that fails is reported alone, without
    /// `finite_junction`. A linear regulator's `output_voltage`, `output_resistance`,
    /// `dropout_voltage`, `dropout_resistance` and `current_limit` follow the resistance rules. Its
    /// `line_regulation` must be at least 0 and below 1, which breaks `below_one`. Its
    /// `quiescent_current` and `ground_current_ratio` must be at least 0, which breaks
    /// `non_negative`. Every `npn` and `pnp` field follows the resistance rules.
    /// `saturation_current` with `forward_emission`, and `saturation_current` with
    /// `reverse_emission`, follow `finite_junction`, which names the emission of the junction that
    /// breaks it, as [netlist.md](netlist.md#npn-and-pnp-transistors) says. An `nmos` or `pmos`
    /// `transconductance_parameter` and its three capacitances follow the resistance rules. Its
    /// `threshold_voltage` only has to be finite and in volts. Its `channel_length_modulation` must
    /// be at least 0, which breaks `non_negative`, and a wrong unit on that field reports
    /// `netlist.unit` alone. [netlist.md](netlist.md#n-channel-mosfet) says why. A rating must be
    /// positive, with field `ratings.current` or `ratings.power`, or on an `atmega328p`
    /// `ratings.pin_current`, `ratings.supply_current`, `ratings.rail_margin`,
    /// `ratings.reset_voltage` or `ratings.supply_voltage`. Capacitance and a switch's two
    /// resistances follow the resistance rules. Every relay field follows the resistance rules, and
    /// a `drop_out_current` at or above `pull_in_current` breaks `hysteresis` on
    /// `drop_out_current`. `bounce.window` and `bounce.max_bounces` must be positive, and
    /// `bounce.window` must be at least `2 * max_bounces * 2000`, which breaks `bounce_room`. An
    /// NE555's resistances follow the resistance rules, with dotted fields such as
    /// `discharge.on_resistance`. Its `reset_threshold` must be positive, and `output.high_drop`
    /// and `output.low_drop` must not be negative. An ATmega328P's output stage follows the
    /// NE555's, and its two pull-ups the resistance rules. `clock_hz` must be positive. Each of
    /// `input_threshold.low`, `input_threshold.high`, `reset_threshold.low` and
    /// `reset_threshold.high` must be inside (0, 1), which breaks `fraction`, and a `low` above its
    /// `high` breaks `above_high` on `low`. A fuse byte that selects a clock other than a crystal
    /// or ceramic resonator, or programs `CKOUT`, is `unsupported` on `fuses.low`. One that
    /// programs `DWEN` or `BOOTRST` is `unsupported` on `fuses.high`, and one with a reserved
    /// `BODLEVEL` is `unsupported` on `fuses.extended`. [netlist.md](netlist.md#atmega328p) says
    /// why. `value` is then the byte. Its `leakage_resistance` follows the resistance rules. An
    /// `ssd1306` or `sh1106` `address` other than 0x3C or 0x3D is `unsupported` on `address`, and
    /// `value` is that address. An `hd44780_i2c` `address` outside 0x20 to 0x27 and 0x38 to 0x3F is
    /// `unsupported` on `address`, and `value` is that address. A `cst816` coordinate above 4095,
    /// or a `cst9217` one above 465, breaks `span` on `touches[n].x` or `touches[n].y`. A `ws2812` `leds` from 0 to 65535 outside
    /// 1 to 1024 breaks `leds`, and any other number is `netlist.syntax`. Its `dout.delay` above
    /// 1000000 ps breaks `delay`, and the message prints it as an integer. A `ds18b20` `serial` above
    /// 281474976710655, 2^48 - 1, breaks `serial`. A `quadrature_encoder` `detents_per_turn` that
    /// does not divide 4 times `pulses_per_turn` breaks `detents`, since a detent must be a whole
    /// number of quarter steps. An `esp32s3` `console` with an event while `usb_host` is `false`
    /// breaks `no_host`, and `value` is the number of events. A `gc9a01` glass whose height differs
    /// from its width breaks `square` on `glass.height`, and `value` is that height. A round glass
    /// is a circle about its centre, so the two are equal. An `axp2101` rail's `voltage` that the
    /// chip has no setting for breaks `step` on `rails.<rail>.voltage`. A `ds3231` with a `time` and no
    /// cell at the start breaks `no_cell` on `time`. A `detent_knob` `detent_time` at or
    /// under its `low_time` breaks `range`, since the contact must open between two detents, and so
    /// does either time past 9223372036854775807 ps. A world quantity's value breaks `range` on ref
    /// `#world.<quantity>`, with field `value`, `initial` or `events[k].level`. A world-driven
    /// field keeps its own rules at both ends of its quantity's range, on field `<field>.curve at
    /// <end> <unit>`, and breaks `finite` there when the curve is not finite, for example `#r1
    /// resistance.curve at 125.0 degC is -1250.0; it must be positive`. A `power` curve's `x`
    /// follows the resistance rules' `positive`. A `beta` curve's `x` outside the temperature range
    /// breaks `range`. A `linear` curve whose `x1` equals its `x0` breaks `distinct` on
    /// `<field>.curve.x1`. A number outside the f64 range is `netlist.syntax`, and so is a
    /// non-integer `bounce` value, a non-integer or oversized `clock_hz`, and a fuse byte that is
    /// not an integer from 0 to 255.
    NetlistValue {
        part: Ref,
        field: Cow<'static, str>,
        value: f64,
        rule: ValueRule,
    },
    /// A part's `firmware` is not a program for its flash. `line` is 1-based, `None` when no
    /// one line is at fault.
    ///
    /// Refs is the part. `t_ps` is `null`.
    ///
    /// `field` is `firmware`. `line` is the 1-based line of the Intel HEX text at fault, or `null`
    /// when no one line is. `rule` is one of these.
    ///
    /// - `record`: the line is not an Intel HEX record. It has no `:`, a digit that is not
    ///   hexadecimal, an odd number of digits, or a length that does not match its byte count, or
    ///   an address record is not the length its type takes, or an end-of-file record has data.
    /// - `checksum`: the record's bytes do not sum to 0.
    /// - `record_type`: the type is not 00 to 05.
    /// - `after_end`: a record follows the end-of-file record.
    /// - `no_end`: the text has no end-of-file record. `line` is `null`.
    /// - `empty`: the text has no data record, so the flash would be all erased. `line` is `null`.
    ///   The `.eep` file a build writes beside the `.hex` holds only the end-of-file record when
    ///   the sketch has no EEPROM data.
    /// - `past_flash`: a data byte lands at or past byte 32768, the end of the ATmega328P's flash.
    /// - `overlap`: a data byte lands where an earlier record placed one. `line` is the later
    ///   record's.
    ///
    /// An `esp32s3` part's `firmware.elf` blob has three rules, each with `line` `null`. `field` is
    /// still `firmware`.
    ///
    /// - `elf`: the blob is not a 32-bit little-endian version 1 Xtensa ELF executable with a
    ///   loadable segment, or a header, a segment or the symbol table runs past the file. A program
    ///   header table must be at a nonzero offset with 32-byte entries and a count below `0xffff`.
    ///   A section table with entries must be at a nonzero offset with 40-byte entries.
    /// - `unmapped`: a loadable segment lies outside the chip's SRAM windows, or the entry lies in
    ///   no segment on the instruction bus.
    /// - `overlap`: two loadable segments reach one byte of SRAM, through one window or both.
    ///
    /// An `esp32s3` part's `firmware.flash` and `rom` have these, each with `line` `null` and
    /// `field` `firmware`.
    ///
    /// - `region`: a region lies past the end of the flash, or on a byte an earlier region
    ///   placed.
    /// - `image`: the flash has no app ESP-IDF's bootloader would start. It has no partition table
    ///   at `0x8000`, no factory or `ota_0` app partition, a partition past the flash's end, or
    ///   otadata that is not blank, or the app partition holds no ESP32-S3 app image whose
    ///   checksum, and hash when the header names one, hold. A segment in a cache window whose
    ///   address and flash offset differ modulo the 64 KB MMU page is refused too, as IDF's
    ///   bootloader refuses it.
    /// - `unmapped`: an app segment lies outside the cache windows, the SRAM windows and RTC
    ///   memory, or the entry lies in no segment in the instruction-bus SRAM window.
    /// - `rom`: `rom` is not the revision 0 ROM the model runs, or is absent beside
    ///   `firmware.flash`, or present beside `firmware.elf`. The message names the ROM's SHA-256
    ///   and length.
    ///
    /// An `esp32` part's `firmware` and `rom` have three of these, each with `line` `null` and `field`
    /// `firmware`.
    ///
    /// - `region`: a region lies past the end of the 4 MB flash, or on a byte an earlier region
    ///   placed.
    /// - `image`: the flash has no ESP-IDF image at `0x1000`, where the ROM reads the bootloader, or
    ///   no partition table at `0x8000`. What the bootloader finds past those it says on the serial
    ///   port, as on a board.
    /// - `rom`: `rom` is neither of the two ROMs [netlist.md](netlist.md#esp32) names, or `firmware`
    ///   is an ELF.
    ///
    /// Parse stops at the first fault, so a part has at most one.
    /// [netlist.md](netlist.md#atmega328p) says how the text becomes flash, and
    /// [netlist.md](netlist.md#esp32-s3) how an ELF loads and how the flash finds its app.
    NetlistFirmware {
        part: Ref,
        line: Option<usize>,
        rule: FirmwareRule,
    },
    /// A blob the part names in its `role` field is missing, or is not the blob it names.
    /// `bytes` is the netlist's length, and `found` the blob's when one was filed.
    ///
    /// Refs is the part. `t_ps` is `null`.
    ///
    /// A blob the part names is missing or is not the blob it names, as
    /// [netlist.md](netlist.md#blobs) says.
    ///
    /// `bytes` is the netlist's length. `found` is the length of the file the run read under that
    /// name, or `null` when there is none. When no file under that name has the right hash, it is
    /// the first file found, in the search order of [netlist.md](netlist.md#blobs). `role` is
    /// `elf`. `sha256` is the hash the netlist names. `rule` is one of these.
    ///
    /// - `missing`: no folder has a file under that name.
    /// - `hash`: every file under that name hashes to another digest.
    /// - `length`: the file's length is not `bytes`.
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
    ///
    /// Refs are two pins of one part, in order: the pin at fault, then the pin its kind ties it to,
    /// for example `#u1.pin.GND_22` and `#u1.pin.GND_8`. `t_ps` is `null`.
    ///
    /// `data` holds `expected` and `found`, both strings. `found` is the net the first pin names,
    /// and `expected` the net of the second. An ATmega328P's `GND_22` must be on the net of its
    /// `GND_8`, as [netlist.md](netlist.md#atmega328p) says.
    NetlistSameNet {
        pin: Ref,
        with: Ref,
        found: Name,
        expected: Name,
    },
    /// `ground` names a net that is not in `nets`.
    ///
    /// No refs. `t_ps` is `null`.
    NetlistGround { net: String },
    /// A transient analysis field breaks a rule.
    ///
    /// No refs. `t_ps` is `null`.
    ///
    /// `field` is `stop_ps`, `max_step_ps` or `grid_ps`. `rule` is one of these.
    ///
    /// - `positive`: `stop_ps` is 0.
    /// - `step_under_1ns`: `max_step_ps` is under 1000, the first step of a segment.
    /// - `step_over_stop`: `max_step_ps` is greater than `stop_ps`.
    /// - `grid_under_1ns`: `grid_ps` is under 1000.
    /// - `grid_over_stop`: `grid_ps` is greater than `stop_ps`.
    ///
    /// One analysis can break more than one rule.
    NetlistAnalysis {
        field: &'static str,
        value: u64,
        rule: AnalysisRule,
    },
    /// `field[event]` breaks a schedule rule. `field` is `events`, `voltage.events`,
    /// `current.events`, or `position.events`. `end_ps` is the previous event's end. Only an
    /// `overlap` message reads either one. `data` does not hold them.
    ///
    /// Refs is the part. `t_ps` is `null`.
    ///
    /// The message names the event by its index in `field`. `field` is `events` for a switch,
    /// `voltage.events` or `current.events` for a `steps` or `serial` source, `position.events` for
    /// a potentiometer or a changeover switch, `events` on `#world.<quantity>` for a world
    /// quantity, `touches` for a `cst816`, and `console` for an `esp32s3`. Only the message reads
    /// `field`. `data` holds `event` and `rule`.
    ///
    /// A switch that is too close says, for example:
    ///
    /// ```text
    /// #sw1 events[1] is less than 2000 ps after the previous event and its bounce window
    /// ```
    ///
    /// A source level that is too close says `#v1 voltage.events[1] is less than 2000 ps after the
    /// previous event`. A potentiometer position uses that sentence on `position.events`, and a
    /// world quantity on `events`, for example `#world.light events[3] is less than 2000 ps after
    /// the previous event`. A `cst816` touch uses it on `touches`, for example `#u2 touches[1] is
    /// less than 2000 ps after the previous event`. A level that does not change says `#v1
    /// voltage.events[1] does not change the level`. A switch that does not change says the contact
    /// does not change. A `serial` event with no bytes uses that level sentence, and so does an
    /// `esp32s3` `console` event with no bytes. `at_zero` and `not_increasing` use the same
    /// sentence for every field. A switch `overflow` says the bounce window ends past the largest
    /// time. A `serial` `overflow` says the event ends past the largest time, for example `#s1
    /// voltage.events[0] ends past the largest time`. A `serial` `overlap` says the event starts
    /// before the previous event ends, and names that end, for example `#s1 voltage.events[1]
    /// starts before the previous event ends at 21000 ps`. `data` does not hold the end.
    ///
    /// `rule` is `at_zero`, `same_state`, `not_increasing`, `too_close`, `overflow`, or `overlap`,
    /// as [netlist.md](netlist.md#switch) defines them for a switch and
    /// [netlist.md](netlist.md#source-waveforms) defines them for a level and a serial event. Each
    /// broken event is one diagnostic. After `overflow`, later events of that part are not checked.
    /// An event whose end does not fit is `overflow` even when it also starts before the previous
    /// event ends. An event that is not after the previous one says `#sw1 events[1] is not after
    /// the previous event`.
    NetlistSchedule {
        part: Ref,
        field: &'static str,
        event: usize,
        rule: ScheduleRule,
        end_ps: u64,
    },
    /// A world quantity's name breaks a rule. `part` is the part whose field reads it, or `None`
    /// for a name in `world`.
    ///
    /// Refs is the part whose field reads the quantity, or empty for a name in the netlist's
    /// `world`. `t_ps` is `null`.
    ///
    /// `name` is the quantity's name as the netlist wrote it. `rule` is one of these.
    ///
    /// - `unknown`: the name is not a row of the [world table](netlist.md#world). `field` is
    ///   `world` for a name in `world` and `<field>.quantity` for a part's.
    /// - `undeclared`: a part's field reads a quantity the netlist's `world` does not declare.
    ///   `field` is `<field>.quantity`, or `kind` when the part's device reads the quantity, as a
    ///   `dht22` reads `temperature` and `humidity`.
    /// - `temperature`: a `beta` curve reads a quantity other than `temperature`. `field` is
    ///   `<field>.curve.kind`.
    /// - `non_negative`: a `power` curve reads a quantity whose range goes below 0, which is
    ///   `temperature`. `field` is `<field>.curve.kind`.
    ///
    /// A world quantity's schedule follows [netlist.schedule](#netlistschedule), with ref
    /// `#world.<quantity>` and field `events`, and a level in another unit is
    /// [netlist.unit](#netlistunit) on that ref. A quantity whose value or schedule is rejected is
    /// still declared, so a part that reads it reports no `undeclared`.
    NetlistWorld {
        part: Option<Ref>,
        field: Cow<'static, str>,
        name: String,
        rule: WorldRule,
    },
    /// A source waveform's time field breaks a rule. `field` is owned when it names one event.
    ///
    /// Refs is the source. `t_ps` is `null`.
    ///
    /// `field` is the time's dotted field, such as `voltage.at_ps` or `current.period_ps`. `rule`
    /// is `at_zero`, `too_close`, `overflow`, or `equal`, as
    /// [netlist.md](netlist.md#source-waveforms) defines them. Each broken rule is one diagnostic,
    /// and one waveform can break more than one. An `at_zero` message ends `a jump must come after
    /// t = 0`, and an `overflow` message ends `the first fall is past the largest time`.
    ///
    /// `equal` says the two levels are equal, for example `#s1 voltage.mark and voltage.space are
    /// equal`. Its `field` is `voltage.space` or `current.space`, and `value` is 0. A `baud` above
    /// 500000000 uses `too_close` on field `voltage.events[k].baud` or `current.events[k].baud`,
    /// and `value` is that baud.
    NetlistWaveform {
        part: Ref,
        field: Cow<'static, str>,
        value: u64,
        rule: WaveformRule,
    },
    /// The net has no DC path to ground. Its voltage is held only by gmin.
    ///
    /// Refs is `#net.<name>`. `t_ps` is `null`.
    ///
    /// A DC path is a chain of resistors, potentiometers, voltage sources, diodes, LEDs, zeners,
    /// linear regulators, transistors, inductors, relays, and switches from the net to ground. A
    /// resistor, voltage source, diode, LED, zener, inductor, or switch joins its two pins. A
    /// linear regulator joins `in` to `gnd` and `out` to `gnd`. An inductor joins them through its
    /// series resistance, because its inductance is a short at DC. A relay joins `coil_a` to
    /// `coil_b` through its coil, and `com` to `no` and `com` to `nc` in either state, so a net on
    /// a contact's open side is not floating. A changeover switch joins `com` to `a` and to `b` in
    /// either position. A potentiometer joins `a` to `wiper` and `wiper` to `b`. An `npn` or a
    /// `pnp` joins `collector` to `base` and `base` to `emitter`, through its junctions. An `nmos`
    /// or a `pmos` joins `drain` to `source`. Its gate joins nothing, so a net reached only through
    /// gates and capacitors is `net.floating`. A switch joins its pins open or closed. An NE555
    /// joins VCC to CONT, CONT to GND, VCC to GND, OUT to VCC, OUT to GND, and DISCH to GND, in
    /// either latch state, and joins nothing to TRIG, THRES, or RESET. An ATmega328P joins each
    /// port pin, `PC6` included, to VCC and to `GND_8`, through the leakage it stamps in every
    /// drive state. Its `GND_22` is on the net of its `GND_8`. It joins `AREF` to `GND_8` too, and
    /// nothing to `PB6`, `PB7`, or `AVCC`, as [netlist.md](netlist.md#atmega328p) explains. An
    /// `h_bridge` joins `vs` and `sense` to `out1` and to `out2`, and `vs` and `vcc` to `gnd`. It
    /// joins its inputs to `gnd` only with `open_input` `low`, a chip with pull-downs. An SPI
    /// replay joins `CS`, `SCLK` and `D0` to `D3` each to `VCC` and to `GND`, through the stage it
    /// drives. A capacitor with `"initial": null` does not join its pins, because it is open at DC.
    /// Neither does a current source. A capacitor with an `initial` voltage joins them, because the
    /// operating point holds it. gmin, 1e-12 S from every node to ground, is separate from that
    /// chain.
    ///
    /// A complete circuit that shares nothing with the scene's ground is not floating, such as a
    /// battery and the lamp a relay's contacts switch. The minus side of its source is its ground
    /// in this check and in those of undriven pins. It holds a voltage source whose current has a
    /// way back through other parts, and no part joins it to another circuit, not even through a
    /// gate, a capacitor or a chip's input. A relay's coil and its contacts share nothing. A servo
    /// on its own battery with its signal on a board shares that signal, so its nets still warn
    /// until a wire joins the grounds.
    ///
    /// `net.floating` is a static check on the netlist's topology. It never depends on a solve, so
    /// its `t_ps` is always `null`. Because a port pin's leakage joins its net to both rails, a net
    /// that only a chip's input and an open button hold is never `net.floating`. A run whose
    /// firmware reads such an input reports [`chip.floating_input`](#chipfloating_input).
    ///
    /// A resistor from `vin` to `lonely`, with a voltage source from `vin` to `gnd`, puts `lonely`
    /// on a path to ground. Two LEDs in series from `vled` to `gnd`, with a resistor from `vin` to
    /// `vled`, put `mid` on a path to ground. A net that no part names is floating. Two nets whose
    /// only part is a resistor between them are floating. The operating point is still written, and
    /// `orbe-run run` exits 0.
    NetFloating { net: Ref },
    /// A chip that runs firmware whose supply pins reach no voltage or current source, so it
    /// stays off. `pins` are its supply pins, as its kind names them.
    ///
    /// Refs is the chip's part. `t_ps` is `null`.
    ///
    /// `data` holds `pins`, the chip's supply pins as its kind names them: `["VCC", "AVCC"]` on an
    /// ATmega328P and `["VCC"]` on an ESP32 or an ESP32-S3.
    ///
    /// A chip that runs firmware, an ATmega328P, an ESP32 or an ESP32-S3, gets it when no voltage
    /// source or current source reaches its supply pins through the netlist's parts.
    /// `unsupplied_chips` in `packages/engine/src/topology.rs` holds the walk and says which parts
    /// it crosses. Like `net.floating`, it is a static check on the netlist's topology, so its
    /// `t_ps` is always `null`. The run goes on. The chip does what an unpowered chip does: it
    /// drives nothing, draws nothing and runs none of its firmware. A supply can still come in a
    /// way the walk does not cross, such as back through a regulator's diode, so the warning goes
    /// once the chip has started its program. `orbe check` prints the same condition with the
    /// scene's names and a hint that lists the inputs that would feed the chip.
    NoSupply { part: Ref, pins: Vec<&'static str> },
    /// A voltage source's `p` and `n` are both on `net`, so the circuit shorts it.
    ///
    /// Refs are the voltage source, then `#net.<name>`, the net both its pins are on. `t_ps` is
    /// `null`.
    ///
    /// Parse checks it, so the netlist is refused and nothing solves. An ideal source across one
    /// net has a branch row of zeros, which the solve would report as `solver.singular` at the
    /// source. A wire from a board's 5V straight to its GND does this on a board whose USB source
    /// feeds 5V with nothing in between. A source of 0 V across one net is the same short.
    NetShort { part: Ref, net: Ref },
    /// The MNA matrix is singular at `unknown`.
    ///
    /// Refs is the unknown the elimination found no pivot for, a net or a part: every entry left in
    /// its column is zero, or within the rounding of the sums that made it. `t_ps` is 0 for the
    /// operating point. In a transient it is the end of the step that failed, the probe's time for
    /// a probe locating a chip event, or the restart's time for the restart solve after a switch
    /// edge, a source jump or a chip drive change.
    ///
    /// A voltage source whose two pins are on one net never gets here. Parse refuses it as
    /// [net.short](#netshort). Two voltage sources in parallel, set to different voltages, are
    /// singular. With `v1` at 5 V and `v2` at 3 V, both from `vin` to `gnd`, the ref is `#v2`, with
    /// or without a diode beside them.
    SolverSingular { at: Time, unknown: Ref },
    /// A solution component or an observed quantity is not finite.
    ///
    /// Refs is the unknown or the part. `t_ps` is 0 for the operating point. In a transient it is
    /// the end of the step that failed, or the restart's time for the restart solve after a switch
    /// edge, a source jump or a chip drive change.
    ///
    /// A stamped value, a factor or a solution component that is not finite names that unknown, in
    /// a linear circuit or a nonlinear one alike. No change of gmin or source scale makes it
    /// finite, so no fallback retries it. A 1e200 V source across 1e-300 ohm overflows the solution
    /// at `#net.vin`, with or without a diode after the resistor. An observed `ib`, `ic`, `id`,
    /// `iin`, `iout`, `i`, `v`, or `p` that is not finite names the part. A 1e200 V source across 1
    /// ohm overflows `p` on the resistor.
    SolverNonFinite { at: Time, unknown: Ref },
    /// The dense system has more unknowns than it will allocate.
    ///
    /// No refs. `t_ps` is 0 for the operating point.
    ///
    /// `limit` is 4096. The solver checks the count before it allocates any system, at t = 0, so
    /// `observations.json` is `{}`.
    SolverTooLarge {
        at: Time,
        unknowns: usize,
        limit: usize,
    },
    /// The run accepted `limit` steps and had not reached its stop.
    ///
    /// No refs. `t_ps` is the last accepted time, which is the trace's `end_ps`.
    ///
    /// The limit is 100000000 accepted steps. The operating point at t = 0 does not count. The run
    /// keeps the observations and the last row up to that time.
    ///
    /// A grid that fits in the trace can still ask for more steps than the limit. Edges and jumps
    /// are landings, not rows, so a dense switch or source schedule reaches the limit on steps.
    SolverStepLimit { at: Time, limit: u64 },
    /// The linear solves toward the step after `at`, the last accepted step, took more than
    /// `limit` multiply-adds.
    ///
    /// No refs. `t_ps` is the last accepted time, which is the trace's `end_ps`.
    ///
    /// The limit is 1073741824 multiply-adds, 2^30, about a second of solving on one core. It
    /// counts the linear solves toward one accepted step: every try, retry and probe since the last
    /// accepted step. The run keeps the observations and the last row up to that time.
    SolverStepWork { at: Time, limit: u64 },
    /// The chips kept changing state for `rounds` solves at one time. `chips` changed in the last.
    ///
    /// Refs are the chips whose state changed on the last solve, in part order. `t_ps` is 0 for the
    /// operating point, or the time of the restart solve.
    ///
    /// `data` holds `rounds`, which is 8. At one time the run solves, lets every chip react to the
    /// levels on that solve, and solves again while any state changed. A chip whose output drives
    /// its own inputs with nothing to slow it never agrees with its levels. An NE555 with OUT wired
    /// to TRIG and THRES is one: low sets the latch and high resets it. So are two NE555s, each OUT
    /// on the other's TRIG, that reset at one time. So is a relay whose `nc` feeds its own coil,
    /// when that coil is powered at t = 0. Open, the coil current is above pull-in. Closed, it is
    /// below drop-out. When the coil is powered later, it holds its current across each move and
    /// the contact buzzes. So is a supply-gated chip whose outputs, once powered, pull its own
    /// supply below its release supply while releasing lets it rise past its minimum, at t = 0 or
    /// at a later edge with no capacitance on that supply. A chip whose own draw does so loads its
    /// supply while off instead, and settles off. When the last two solves changed nothing but
    /// that chip's supply gate, the message names the chip and its supply net, and says the supply
    /// is too weak for it. At t = 0 `observations.json` is `{}`.
    ChipUnsettled {
        at: Time,
        chips: Vec<Ref>,
        rounds: u32,
        /// The supply net of the one chip in `chips`, when only its supply gate kept switching.
        weak_supply: Option<Ref>,
    },
    /// `part`'s supply gate closed sixteen cycles in a row, each shorter than 10 us.
    /// `period_ps` is the last of those cycles. `net` is that supply. It ends the run.
    ///
    /// Refs are the chip, then its supply net. `t_ps` is the accepted step that closes the cycle.
    ///
    /// `data` holds `period_ps`, the period of that cycle. A cycle is one off-to-on-to-off round
    /// trip. It closes when the gate turns off, and its period runs from the previous close, or
    /// from t = 0 when the gate has not closed before. Sixteen closes in a row, each shorter than
    /// 10 us, end the run at the step that closes the last one. A longer close clears the count.
    /// [engine.md](engine.md#active-chips) describes the gate. The observations and the trace end
    /// at that step.
    ChipSupplyCycling {
        part: Ref,
        net: Ref,
        at: Time,
        period_ps: u64,
    },
    /// The firmware or the wiring broke `rule` of a chip's protocol, first at `at`. What the chip
    /// has and orbe does not run is [`chip.unmodeled_feature`](#chipunmodeled_feature) instead.
    ///
    /// Refs are the chip. `t_ps` is the first time that rule fired. A dropped SPI transaction uses
    /// the end of that transaction. The run reports each rule once per part. An `accept` entry and
    /// an `expect warning` name the rule beside the code.
    ///
    /// An `st7789`, an `ili9341` and a `gc9a01` break `command` with a register command the next
    /// command cuts short, a window whose start is past its end, or a pixel past its frame memory,
    /// and run what they can of each. An `ili9341` also breaks `command` with `RAMWRC` in Sleep In,
    /// and those pixels are not written. [netlist.md](netlist.md#st7789) describes the shared
    /// rules, and [ILI9341](netlist.md#ili9341) and [GC9A01](netlist.md#gc9a01) where a row
    /// differs. An `ssd1306` breaks `command` with a command the datasheet does not list,
    /// addressing mode 3, a multiplex ratio below 15, or a control byte with any of its low six
    /// bits set ([netlist.md](netlist.md#ssd1306)). An `sh1106` breaks `command` with a command its
    /// sheet does not list, such as an SSD1306's `21h`, `22h` or a scroll command, but for `20h`,
    /// `8Dh` and `2Eh`, which stock libraries send and which pass quietly, a byte after `ADh` other
    /// than `8Ah` or `8Bh`, a data byte at a column past 131, or a control byte with any of its low
    /// six bits set ([netlist.md](netlist.md#sh1106)). [engine.md](engine.md#i2c-targets) describes
    /// the hold `sda_while_scl_high` checks, [engine.md](engine.md#records) has the windows of
    /// `bit`, and [netlist.md](netlist.md#dht22) has the times of `interval`.
    ///
    /// | `rule` | What broke |
    /// | --- | --- |
    /// | `command` | Its command word is cut short by a release of `CS` or followed by phases, its opcode is not one the `st77916` or the `co5300` has, its data lanes after the word do not match that opcode, a transaction with phases comes while a command is open, or its register command is short of bytes or out of range. A continuation whose data lanes do not match drops that transaction's data, and a release still closes the open command. Opcode 0x02 takes its data on one lane, 0xA2 on two, and 0x32 and 0x38 on four, for a register and for pixels alike. A `co5300` takes registers under 0x02 alone, pixels under 0x02 on one lane, 0x72 and 0x52 on two, and 0x32 and 0x12 on four, and no command in deep standby. |
    /// | `sda_while_scl_high` | An I2C target's `SDA` change came due while `SCL` was high. The target goes idle. A refused release waits for the next `SCL` fall. A release in reset is not this rule. |
    /// | `bit` | A `ws2812` high was in neither the T0H window, 150 ns to 430 ns, nor the T1H window, 580 ns to 1 µs. That bit is dropped, and its time is the fall that ended the high. The chain reports the first one. |
    /// | `interval` | A `dht22` start came within 2 s of power-on, 1 s for a DHT11, or within 2 s of the last start it answered. The sensor does not answer it, and its time is the end of the start's low. |
    /// | `spi` | A sketch sent a `bmp280` or `bme280` its I2C address while `CSB` was low. That is SPI mode, so it did not answer. The time is that address. |
    /// | `config_in_normal` | A `bmp280` or `bme280` ignored a write to `config` (0xF5) that would change it while `ctrl_meas` was in normal mode (BST-BMP280-DS001 §4.3.5, BST-BME280-DS001 §5.4.6). The message cites the BMP280 sheet on both. Write sleep mode to `ctrl_meas` (0xF4) before `config`. A write that leaves `config` unchanged, or a write in sleep or forced mode, stays silent. The time is the first such write. |
    /// | `supply_sag` | An `sg90` tried to move and the supply under that moving draw was under 3.0 V. The shaft holds. The message says the supply sags under the servo's moving draw. The draw is the 5 mA hold once the rail has recovered, so a read does not sit on the collapsed current for a solver step. A supply that stays under 3.0 V with the moving draw already dropped does not raise this rule. A real SG90 browns out and jitters there, because its controller resets. The model holds the shaft instead of buzzing. |
    /// | `timing` | An `st7789`, an `ili9341` or a `gc9a01` took a command inside a wait its sheet sets. On an `st7789` that is within 5 ms of a reset ending, of `SWRESET`, `SLPIN` or `SLPOUT`, an `SLPOUT` within 120 ms of a reset ending or of `SWRESET` in sleep, or an `SLPIN` or `SWRESET` within 120 ms of `SLPOUT`. An `ili9341` uses the same 5 ms and 120 ms, and the 120 ms after `SWRESET` applies when that reset was sent while awake. A `gc9a01` has the 5 ms and 120 ms on `SLPIN` and `SLPOUT` only, not after power-on or `RST` rising, and `01h` is not a reset. The command still runs. |
    /// | `bus` | An `st7789`, an `ili9341` or a `gc9a01` took a transaction it cannot read on 4-wire SPI: a phase or data on more than one lane, or phases that are not whole bytes, as 9-bit SPI's are. It drops the transaction. |
    /// | `bus_width` | An `hd44780_i2c` received an 8-bit command or a function set selecting the 8-bit bus (`DL = 1`), which the PCF8574 backpack cannot drive. |
    /// | `font` | An `hd44780_i2c` or `hd44780` received a function set selecting one line of the 5x10 font (`N = 0`, `F = 1`), which is not supported on a 16x2 glass. With two lines `F` is don't care. |
    /// | `enable_cycle` | An `hd44780` `E` rose sooner after its last rise than `tcycE`, 500 ns from 4.5 V and 1000 ns below (ADE-207-272 pp. 52, 49). The cycle still runs. |
    /// | `enable_width` | An `hd44780` `E` high was shorter than `PWEH`, 230 ns from 4.5 V and 450 ns below. The cycle still runs. |
    /// | `setup` | An `hd44780` `RS` or `RW` moved less than `tAS` before `E` rose, 40 ns or 60 ns, or a write's data less than `tDSW` before `E` fell, 80 ns or 195 ns. The cycle still runs. |
    /// | `hold` | An `hd44780` `RS` or `RW` moved less than `tAH` after `E` fell or while `E` was high, 10 ns or 20 ns, or a write's data less than `tH` after `E` fell, 10 ns. The cycle still runs. |
    /// | `contrast` | An `hd44780` had its display on with `VDD - V0` under its `lcd_voltage`, so its glass shows no characters. Its time is the first such moment. |
    /// | `contrast_knob` | The same, with a potentiometer between `V0` and `VSS`, nothing else that holds `V0`, and `VDD - VSS` high enough at that moment, so turning it toward `VSS` brings the characters back. It is in the group `margin`, since a knob turned to its end is not a build problem. On a lower supply no turn helps, and the rule is `contrast`, once the supply has held within 0.1% for 10 ms. So a supply that climbs or falls past such a level is not judged by it. |
    /// | `converting` | A `ds18b20` took Read Scratchpad during a temperature conversion and answered the last finished reading. The conversion runs on. |
    /// | `init_busy` | An `hd44780_i2c` or `hd44780` received a command or data write inside its HD44780U internal reset's busy time, 10 ms after `VCC` reaches 4.5 V (ADE-207-272 p. 23), or the whole 40 ms wait after `VCC` reaches 2.7 V below it (Figs. 23–24). The controller drops the write, and the message says so. Its time is the first such `E` falling edge. |
    /// | `init_write` | A `qmi8658` took a register write within 14 ms of a reset, or of a supply that came up during the run (QMI8658A Rev A §3.3.1). It drops the write. |
    /// | `init_wait` | An `hd44780_i2c` or `hd44780` received a command or data write after its internal reset's busy time and before its power-on reset wait elapsed, 15 ms after `VCC` reaches 4.5 V (Figs. 23–24). The controller runs the write, and the message says it ran early. Its time is the first such `E` falling edge. |
    /// | `trigger_width` | An `hc_sr04` saw a `TRIG` high pulse shorter than 9 us and ignored it. Its sheet asks for at least 10 us. |
    /// | `miso_held` | An `sd_card` with `holds_output` was clocked while its `CS` was high, and another chip has an output on the net of its `DO`. It drives that net low, so the other chip's bytes read 0. |
    /// | `cs_in_transfer` | The `CS` of an `st77916`, a `co5300`, a TFT controller or an `sd_card`, on a pin the firmware drives itself, changed while a transfer on its `SCLK` still ran. The real part takes the clocks that came while its `CS` was low. The model takes a transfer whole or not at all, so it drops this one. Its time is that change. |
    /// | `odd_window` | A `co5300` took a pixel write in a window whose first column, first row, width or height is odd. Its sheet allows even ones only (V0.01, 7.5.21 and 7.5.22) and does not say what the glass shows otherwise. The model draws the pixels where they were sent. |
    /// | `memory_closed` | A `co5300` took a pixel write while bit 7 of its register `C4h` was clear, as it is after a reset. That bit opens the frame memory to the SPI bus (V0.01, 7.5.57), so it draws none of those pixels. |
    /// | `read_early` | An `hx711` was clocked for 24 pulses with no reading ready, or got a 28th pulse in one read. The bits are high and no reading. |
    /// | `read_short` | An `hx711` got 1 to 24 pulses and then none for a whole conversion time. It drops the rest and starts again with its next reading. |
    /// | `common_mode` | An `hx711` converted with an input of the channel it reads under 1.2 V over `AGND` or over 1.3 V under `AVDD`, the sheet's common mode range. The reading is still the volts between the two inputs. |
    ChipProtocol {
        part: Ref,
        at: Time,
        rule: ProtocolRule,
    },
    /// The firmware used `feature`, which the part has and orbe does not run, first at `at`. The
    /// part goes on without it and the run does not end. Nothing says the build is wrong, only that
    /// this run cannot show what the feature does.
    ///
    /// Refs are the part. `t_ps` is the first time the firmware used that feature. The run reports
    /// each feature once per part.
    ///
    /// | `feature` | What the firmware did, and what the part does instead |
    /// | --- | --- |
    /// | `pixel_format` | A TFT controller or an `st77916` started a pixel write while its pixel format is not 16 bits a pixel, or a `co5300` while it is not 16, 18 or 24. It draws none of those pixels. |
    /// | `scroll` | An `ssd1306` took a scroll command, `26h`, `27h`, `29h`, `2Ah`, `2Fh` or `A3h`, or a TFT controller took a `VSCRSADD` that would move the picture. The picture stays still. |
    /// | `read` | A master read from an `ssd1306` or an `sh1106`, which answers 0xFF bytes, or a TFT controller, an `st77916` or a `co5300` took a command that reads it back, which answers nothing. |
    /// | `panel_mode` | A TFT controller took `PTLON`, `IDMON`, or a `MADCTL` that sets the refresh order bit ML or MH, or an `st7789` took an `LCMCTRL` that flips the gate scan. Or a `co5300` took `PTLON`, `IDMON`, `ALLPOFF`, `ALLPON`, a `MADCTL` with a bit its sheet does not have, a `53h` that turns brightness control off or dimming on, or a `55h`, `58h`, `66h` or `C2h` other than 0. The picture shows without it. |
    /// | `spi3w` | A `bmp280` or `bme280` took a `config` write with `spi3w_en` set. The time is that write. |
    /// | `spi` | A sketch clocked a `bmp280` or `bme280` over SPI with `CSB` low. The model answers on I2C only. The time is the 16th clock with no START, or the end of the transfer. |
    /// | `parasite_power` | A `ds18b20` saw a 1-Wire reset with `VDD` at or below 0.1 V over `GND`. It does not answer. |
    /// | `fifo` | An `mpu6050` took a register access that turns on or reads its FIFO: a write of `FIFO_EN` in `USER_CTRL` or of any bit of the `FIFO_EN` register, or a write or read of `FIFO_R_W`. The FIFO stays empty. |
    /// | `dmp` | An `mpu6050` took a register access that turns on, loads or reads its digital motion processor: a write that sets bit 7 of `USER_CTRL`, the DMP's enable, or a write or read of the DMP's memory registers 0x6D to 0x70. |
    /// | `aux_i2c` | An `mpu6050` took a write that sets `I2C_MST_EN` in `USER_CTRL` or `I2C_BYPASS_EN` in `INT_PIN_CFG`. |
    /// | `interrupt` | An `mpu6050` took a write that sets a bit of `INT_ENABLE`, `FSYNC_INT_EN` in `INT_PIN_CFG`, or `EXT_SYNC_SET` in `CONFIG`. `INT` stays undriven. |
    /// | `low_power` | An `mpu6050` took a write that sets `CYCLE` with `SLEEP` clear in `PWR_MGMT_1`, or any bit of `PWR_MGMT_2`. Every axis keeps sampling. |
    /// | `self_test` | An `mpu6050` took a write that sets a self-test bit of `GYRO_CONFIG` or `ACCEL_CONFIG`. The axes read their inputs. |
    /// | `sd_command` | An `sd_card` took `CMD1`, `CMD6`, `CMD27`, `CMD42`, `CMD56`, `ACMD13`, `ACMD22` or `ACMD51`. It answers illegal command. |
    /// | `touch_access` | A `cst9217` took a command other than `D101h`, `D105h`, `D109h` and `D11Eh`, a read of a register the model does not have, or of the information block outside the information mode, or a write other than `ABh` to `D000h`. The command does nothing, the read gives 0 and the write is dropped. |
    /// | `motion_access` | A `qmi8658` was clocked or addressed with `CS` low, which is SPI, took a write that sets a self-test bit, a full scale or an output rate its sheet does not have, a FIFO mode, a motion engine in `CTRL8`, or the magnetometer in `CTRL7` bit 2, took a `CTRL9` command other than `00h`, `10h`, `11h` and `12h`, took more than one byte in a write of `CTRL1` to `CTRL9`, or had `FIFO_DATA` read. What was asked for does nothing. A `CTRL9` command still says that it is done. |
    /// | `attitude_engine` | A `qmi8658` took a write that sets `CTRL7` bit 3, which turns on the AttitudeEngine of the QMI8658C's sheet. The quaternion and velocity registers, 0x49 to 0x56, hold no motion. |
    /// | `power_rail` | An `axp2101` took a write that turns on or moves a rail with no pin here, or that gives `DCDC1` or `ALDO1` a voltage other than the one it starts with. The registers hold it. The rail's voltage stays what its regulator gives. |
    /// | `power_charger` | An `axp2101` took a write that asks for a `VBUS` current limit under 1.5 A or a `VBUS` voltage limit over 4.36 V, that turns on the JEITA limits by the battery's temperature, or that turns off the end of the charge. It charges at its set current until the battery is at its target. |
    /// | `power_gauge` | An `axp2101` took a write to its fuel gauge's data, control or reset register. The percentage stays the part's `battery_charge`. |
    /// | `power_access` | An `axp2101` took a write that starts its watchdog, puts it to sleep or wakes it, turns on the restart by `PWROK`, the 16 s hold of `PWRON`, the wake by `IRQ`, the fast power-on or an ADC test mode, sets a `VSYS` limit over 2.6 V, or goes to a register its datasheet does not have. It does nothing of that. A read of such a register gives 0. |
    /// | `output_32khz` | A `ds3231` took a write that turns `EN32kHz` on while it was off. The chip starts with it on, which says nothing. The 32 kHz pin gives no pulses. |
    /// | `module_eeprom` | The firmware sent address 0x57 to a `ds3231` with `eeprom`, which stands for the 24C32 on its module. Nothing answers. |
    /// | `gps_command` | A `neo6m` took a whole UBX message or `$PUBX` line with a right checksum on `RXD`. It keeps its settings and answers nothing. |
    /// | `tearing_lines` | An `st77916` or a `co5300` took a `TEON` that asks for a pulse at each line, or a `TESLWR` that asks for the pulse at a line of the firmware's. `TE` pulses once a refresh. |
    ChipUnmodeledFeature {
        part: Ref,
        at: Time,
        feature: Feature,
    },
    /// A part worked on a supply under its minimum operating voltage, first at `at`.
    ///
    /// Refs are the part. `t_ps` is the first such moment. The run reports each `work` once per
    /// part.
    ///
    /// | `work` | What the part did |
    /// | --- | --- |
    /// | `move` | An `sg90` ran on at least 3.0 V and below 4.5 V. The shaft keeps moving. Below 4.8 V the speed is the 4.8 V figure times the supply over 4.8 V. 4.5 V is the low end of the range the Nano's 5 V pin can read, so a pin in that range does not warn. Below 3.0 V the shaft does not follow, and a supply that returns above 3.0 V follows the next pulse. The part reports the first sample in the slow range. A supply pulled under 3.0 V by the moving draw is [`chip.protocol`](#chipprotocol) rule `supply_sag` instead. |
    /// | `bus_cycle` | An `hd44780` started a bus cycle, an `E` rise, with `V(VDD) - V(VSS)` under its `operating_voltage`, the module's minimum operating supply, and at or above the controller's 2.7 V. The cycle still runs as the controller runs at that supply. Its time is the first such rise. |
    ChipSupplyLow {
        part: Ref,
        at: Time,
        work: LowSupplyWork,
    },
    /// A screen showed a picture while settings its glass needs were missing or different. A
    /// screen's controller drives many glasses, and each glass needs its own power, gamma and row
    /// timing. The simulated picture stays perfect. The real screen likely shows stripes or a wrong
    /// picture.
    ///
    /// Refs are the part. `t_ps` is the first such picture of a start. orbe looks at the settings
    /// each time a person sees a new picture: a pixel write that lands while the display is on,
    /// awake and lit, or the display or its light turning on over the picture it holds. So a
    /// picture nobody sees, with the backlight still off, and a setting sent before the next
    /// picture count for nothing. A backlight dimmed by PWM is lit at any duty above 0, and one
    /// whose pin is wired to nothing is lit. The run reports each start once, from power-on, from
    /// the reset pin or from `SWRESET`, up to 4 starts. `start` counts the starts that showed a
    /// picture, from 1. `settings` is how many registers the glass's list leaves set, `wrong` how
    /// many of those hold another value or none was sent, and `list` the file that has the right
    /// ones. Only a part that gives a list is checked, such as the `st77916`'s
    /// and the `co5300`'s [`glass_settings`](netlist.md#st77916).
    ChipGlassSettings {
        part: Ref,
        at: Time,
        start: u32,
        wrong: usize,
        settings: usize,
        list: String,
    },
    /// A chip's driven logic input held a level between its guaranteed `VIL` and `VIH` while
    /// powered, where the sheet does not guarantee which level it reads. It is a margin case:
    /// the part runs as a typical part, which reads high above its typical rising switch point
    /// and low at or below its typical falling one, both on its card.
    ///
    /// Refs are the pin. A level is held once it stays inside the band, within 1% of the chip's
    /// supply, for at least 100 ns, or half a bit on the serial input of a `neo6m`. It counts when
    /// an edge of at least 10% of the supply ends it within 100 ns, as a driver's edge does, or
    /// when it holds within 0.1% of the supply for 10 ms. So an edge passing through the band, or a
    /// slow one such as a reset's RC on a soft power-up, does not count. `t_ps` is the last sample
    /// at the held level, or the sample 10 ms into the hold. An input that records reach, such as a
    /// bus run as records, warns at the record whose level sits in the band, by the level the line
    /// settles to.
    ///
    /// A `ws2812` reads a bit by the length of its high, and a line too slow for its bits holds no
    /// level. Its `DIN` also warns when, of the highs an output drives until it rests low for
    /// 50 µs, one is 580 ns or longer, and the line reaches neither `VIH` nor 95% of the level that
    /// output and the line's resistors would settle at. `t_ps` and `volts` are its highest peak's.
    ///
    /// An SPI display that reads its bus by its edges, with `CS` low, also warns when `SCLK` has not
    /// reached the switch point of the level it is driven to by the time it is driven back, or
    /// `DIN` by the rise of `SCLK` that takes its bit. So does its `CS` that is driven low and has
    /// not reached it by such a rise, or by a record's end, and its `DC` that has not by the last bit
    /// of a byte, or by a record's end. `t_ps` and `volts` are the line's then.
    ///
    /// `data` holds `volts`, the held level over the chip's ground, `low` and `high`, the
    /// guaranteed `VIL` and `VIH` there in volts, `fall` and `rise`, the typical part's switch
    /// points in volts, and `reads`, the level the typical part reads, `high`, `low`, or
    /// `unchanged` between its two switch points. Once per pin.
    ChipInputLevel(Box<InputLevel>),
    /// A logic line's slowest edge takes longer than its bus allows, as the edge check counts it
    /// outside the solver. The solver lands each edge at once, so the run reads the line, and the
    /// bench may not. It is a margin case.
    ///
    /// The edge's time comes from the resistance that drives it, from the net to its line's
    /// sources through the drive the chips hold then, and the capacitance on the net: each chip
    /// pin's capacitance from the netlist's `pin_capacitance`, or 10 pF for a chip it does not
    /// name, and the netlist's `wiring` for the net. Only the lines of a clocked bus are judged.
    ///
    /// An I2C line, the clock or data line of a chip's I2C bus, such as an SSD1306's `SCL` and
    /// `SDA` or a BMP280's `SCK` and `SDI`, or a chip pin named `SCL` and the `SDA` beside it, is
    /// held to the rise time the I2C specification allows for the mode its clock runs in (NXP
    /// UM10204, Rev. 7.0, Table 11, `tr`). That is 1000 ns in Standard-mode, up to 100 kHz,
    /// 300 ns in Fast-mode, up to 400 kHz, and 120 ns in Fast-mode Plus, up to 1 MHz. Its time is the rise from 0.3 to 0.7 of a step,
    /// 0.847 times the resistance and the capacitance, as the specification measures it. The
    /// mode is the slowest one the clock's shortest period fits, within 1%.
    ///
    /// Every other clocked line, and an I2C line whose clock runs past 1 MHz, takes 1.204 times
    /// the resistance and the capacitance to reach 0.7 of a step, against a quarter of the
    /// shortest time between edges of its clock. A clock line, such as an SPI target's `SCK`, is
    /// held to its own shortest gap, and a data line a chip clocks, such as that target's `SDI`,
    /// to its clock line's.
    ///
    /// A 1-Wire line on a chip pin `DQ`, a single-wire `DATA` line, a latch's `RCLK` or `LOAD`, and
    /// a clocked data pin such as `SDA` or `DIN` with no clock beside it on its chip, are not
    /// judged, and the run lists each one as not checked. Other lines no chip clocks, such as a
    /// parallel LCD's, are not judged either. A line counts only once a chip output on it drives a
    /// level. A line that a reset or a lost supply lets go doesn't count until the chip's program
    /// drives it again. On a line that is not I2C, an edge no chip output drives, such as a rise
    /// through a pull-up, counts only if the clock's next edge comes before the line settles,
    /// within four times the edge's time with twice the wiring. So the rise of a pin with its
    /// pull-up on after `SPI.end()` doesn't warn, and an open-drain clock with a weak pull-up does.
    /// When the netlist has a `wiring`, the check judges only the nets it names, which the scene
    /// reader writes for each net the maker wires, so a line inside one part's design is left to
    /// that part.
    ///
    /// Refs are the net. `t_ps` is the edge or the clock edge at which the line first fails.
    ///
    /// `data` holds `seconds`, the edge's time, `limit`, the longest it may take, `rule`, what
    /// sets that limit, `quarter_gap`, `i2c_standard_mode`, `i2c_fast_mode` or
    /// `i2c_fast_mode_plus`, `ohms` and `farads`, the resistance and capacitance it comes from,
    /// and `wiring`, the farads of that capacitance the scene's wiring adds. Once per net.
    NetSlowEdge(Box<SlowEdge>),
    /// A pin acted on its net's level while nothing drove the net.
    ///
    /// Refs are the pin and its net. `t_ps` is when nothing first drove the net in the stretch
    /// this names for a gate, and when the pin was first read for the other rules.
    ///
    /// `data` holds `rule`, `over_ps`, how long nothing had driven the net, up to the time of the
    /// read for a gate nothing drives still, `volts`, the level the run shows there over ground,
    /// `amps`, the most the transistor carried in the run or null, and `clock`, the pin that
    /// clocked the level in or null.
    ///
    /// Nothing drives a net while its only paths to ground, or from a gate to its own source, are
    /// the leakage of chips' pins that are off and of open contacts, a switch's or a relay's. A
    /// resistor, a pull-up, a zener, a transistor, a closed contact, a source and a pin that drives
    /// high or low each count as a drive, and so does a chip with no power. A transistor counts
    /// while it is off too, so a gate on an open collector with no pull-up does not warn. The level
    /// the run shows there is what leakage leaves, which a bench does not repeat.
    ///
    /// - `gate`: a MOSFET's gate for at least 1 ms, while its drain and source stand 0.5 V apart or
    ///   it carries 1 mA. An MCU's pins are off while it resets and boots, so a gate with no
    ///   resistor on it stands so at each power-on. It is a build problem.
    /// - `gate_light_load`: the same, for a MOSFET that never carries more than 40 mA in the run, or
    ///   whose gate has a capacitor that holds its level. It is a margin warning.
    /// - `clocked_input`: a 74HC595's `SER` or a MAX7219's `DIN` as its clock shifts in a bit that
    ///   the latch pin then latches, one of the last 8 bits for a 74HC595 and of the last 12 for a
    ///   MAX7219, which does not read the top 4 of its 16. It counts bits from the time a sketch
    ///   first drives the clock after its chip's last reset, whatever any other chip does. So the
    ///   bits a bootloader's blinks shift in count neither at power-on nor after a reset, and the
    ///   bits a sketch shifted before a reset still do. `t_ps` is when the first such bit shifted
    ///   in. It is a build problem.
    /// - `analog_read`: an analog pin a firmware measures after nothing drove it for 1 ms. A sketch
    ///   may do so on purpose, to seed `random`. It is a margin warning.
    /// - `analog_reference`: an ATmega328P's `AREF` as its firmware measures any input against it,
    ///   as `analogReference(EXTERNAL)` asks, after nothing drove it for 1 ms. A capacitor does not
    ///   drive it. It is a build problem.
    /// - `analog_input`: an analog input of a converter (such as an HX711's `INPA`, `INNA`, `INPB`
    ///   or `INNB`) as it converts that channel after nothing drove the pin for 1 ms. A capacitor
    ///   does not drive it. It is a build problem.
    ///
    /// Once per pin and rule. A net with no DC path at all warns [`net.floating`](#netfloating)
    /// and not this.
    NetUndriven(Box<UndrivenNet>),
    /// A chip whose CS and SCLK sit on `sender`'s nets dropped an SPI transaction whose data
    /// lanes are not on its own data pins, first at `at`.
    ///
    /// Refs are the chip that dropped a transaction. `t_ps` is the end of the first transaction it
    /// dropped.
    ///
    /// `data` holds `sender`, the part name of the chip that sent it. A transaction goes to every
    /// chip whose `CS` and `SCLK` are on the sender's. A lane it uses, up to the most lanes any of
    /// its phases or its data take, must be on the receiver's pin of the same number, `D0` to `D3`.
    /// Otherwise the receiver drops it, and the run reports the first such drop once per part.
    ChipLinkMiswired { part: Ref, at: Time, sender: Name },
    /// A chip's `peripheral` sent a `kind` record on `pin`, whose net also reaches `other`,
    /// which does not take that record kind on that pin. It ends the run.
    ///
    /// Refs are the sender's pin, then the pin on the record's line that does not take that record
    /// kind. `t_ps` is the end of the first such record, or the run's stop for a record of any kind
    /// still in flight there, such as an SPI transfer the stop cuts. It ends the run, and no part
    /// takes that record.
    ///
    /// `data` holds `kind` (`"spi"` or `"pulses"`) and `peripheral`, the peripheral that sent the
    /// record, and `clock_hz`, its SPI clock, where `other` is a capacitor too large for it. A `Pulses` or `Spi` record carries no pin edges. Its line is the net of the sender's
    /// pin and every net that net reaches through resistors, stopping at ground and fixed supply
    /// rails. The line may hold only the sender's pin, parts that take that record kind on that
    /// pin, and resistors, so a series resistor and a pull-up or pull-down are fine. On an SPI
    /// line, an LED fed through a resistor whose net holds nothing else, back to the sender's own
    /// supply or ground, reads nothing and is fine too. So is a capacitor to a rail, where the
    /// line is through its edges in a quarter of the transfer's shortest gap and the current that
    /// charges it keeps to the pin's rating. Any other element on it, such as a larger capacitor,
    /// a transistor or another chip's pin, stops the run at the first record. An ESP32 or an
    /// ESP32-S3 sends edges there instead, unless an SD card or a QSPI panel is on the clock, or
    /// a display beside a capacitor.
    /// MISO on a transaction that reads is driven by the target, so its net may hold only the two
    /// pins and pulls to a fixed rail. `Duty` records also drive pin edges and do not raise this
    /// diagnostic.
    ChipLinkUnsupported {
        pin: Ref,
        other: Ref,
        at: Time,
        peripheral: &'static str,
        kind: LinkKind,
        clock_hz: Option<u32>,
    },
    /// A chip's `peripheral` sent a `kind` record on `pin`, but the level it reaches `other`
    /// with on `net`, through the resistors on the line, breaks that input's `limit`. An input
    /// that would not read the level as sent, past its VIH or VIL, does not take the record,
    /// as the part ignores data it cannot read. One past its rating still takes it while it is
    /// powered. The run goes on. Once per input and level, at the first such record.
    ///
    /// Refs are the sender's pin, the taker's pin, then `#net.<name>`, the taker's net. `t_ps` is
    /// the end of the first record that breaks the limit. The run goes on. It warns once per
    /// input and level: the first record whose high, or whose low, breaks a taker's limit warns,
    /// and later ones at that input and level do not. Two takers on one net each warn.
    ///
    /// A record that passes `chip.link_unsupported`, and every `Duty` record, is held to the levels
    /// it implies. The engine solves the record's line twice, once with the sender's pin driving
    /// high through its output stage and once driving low, with every resistor on the line and each
    /// fixed rail at its voltage at `t_ps`. On an SPI line each LED load the pin feeds draws its
    /// current by its own junction law and series resistance. Each taker on the line should read
    /// the high above its VIH and the low at or under its VIL, both fractions of its own supply as
    /// its part gives them, and neither should pass its input rating, when the part rates one. On
    /// an SPI record's clock and data lines the high and low a taker reads are those the line
    /// reaches half a clock period after the other level, as a line of the taker's resistance to
    /// the line's sources settles into the capacitance the edge check counts on the taker's net,
    /// each chip pin's capacitance the record reaches there and the netlist's `wiring`, as
    /// [`net.slow_edge`](#netslow_edge) says, and each capacitor on the line. The solver itself
    /// models no pin, input or wire capacitance. A line through 1 kohm and 2 kohm dividers at 8 MHz settles most of the way,
    /// and one through 1 Mohm reaches almost nothing, so its taker warns at that level, under its VIH, and
    /// takes nothing, as a panel wired that way stays dark on the bench. On a pulse record's line
    /// it is the level the line reaches in the train's shortest whole pulse, so a pixel behind
    /// 330 ohm reads its data and one behind two open solder pads reads none. A taker whose supply is
    /// under what it reads at reads nothing, so only its rating applies. What it reads at is its
    /// model's own powered state. A `ws2812` with a `min_supply` powers up at it and down only
    /// under 0.9 of it, so a pixel that powered up at 3.3 V and sagged to 2.85 V still reads with a
    /// `min_supply` of 3.0 V, and one that started at 2.85 V does not. An `sg90` follows no pulse
    /// under its own 3.0 V floor, read on each landing's supply. A model with neither reads at the
    /// `ratings.supply_min` its part gives, and with no rating at any supply over its ground.
    ///
    /// A taker that would not read a level as sent, past its VIH or VIL, does not take the record,
    /// as a real part ignores data it cannot read: a WS2812 never latches the colour and an SPI
    /// part does not take the bytes. The other takers on the line that read both levels still take
    /// it. A taker past its input rating alone still takes the record while it is powered, and an
    /// unpowered one takes nothing, as it takes nothing on the bench. A record still in flight when
    /// the run ends is held to the levels on the last landing's solution. A pulse target takes the
    /// part of a `Pulses` record sent by then, and an SPI target takes no part of an `Spi` record.
    ///
    /// A `Duty` record drives the pin's edges too, so its line holds anything, but it is held to
    /// the levels it carries: a duty of 0 has no high, and a full duty no low. Its line is found as
    /// a pulse record's is, so a `BLK` behind a series resistor takes it, and parts other than
    /// resistors on the line are left out of the solve. A taker that would not read a level the
    /// duty carries, or whose supply is under what it reads at, does not take it, and keeps the
    /// duty it had. So a 50% duty on a `BLK` held under its VIH by a pull-down never reads high
    /// there: it warns once, and the panel keeps its last brightness, none if it had none, as its
    /// backlight stays dark. A duty of 0 on the same line has no high to hold under, so the panel
    /// takes it.
    ///
    /// `data` holds `kind` (`"spi"`, `"pulses"` or `"duty"`), `peripheral`, `level` (`"high"` or
    /// `"low"`), `volts`, the level at the taker over its ground, which against a VIH or VIL on an
    /// SPI clock or data line is the level the line reaches by half a clock period, and on a pulse
    /// line in the shortest whole pulse, `limit`
    /// (`"vih"`, `"vil"`, `"max"` or `"min"`), and `limit_volts`, the limit over the taker's
    /// ground, each volt value to 3 significant digits. A 10 ohm pull-down on an ESP32-S3
    /// DevKitC-1's GPIO38 holds the RMT's high near 1.25 V, under its LED's VIH of 2.31 V at 3.3 V,
    /// so the first colour warns here and the LED never latches.
    ChipLinkLevels(Box<LinkLevels>),
    /// `pin` floats at `at`: it is an input with its pull-up off, no DC path joins `net` to a
    /// supply or to ground but the chip's own leakage, and its firmware has taken in its level
    /// since it last became such an input, alone or with the rest of its port. Once per pin, and
    /// only once the pin has floated for more than 50 ms without a break.
    ///
    /// Refs are the chip's pin, then `#net.<name>`, the pin's net. `t_ps` is the first time
    /// in that float at which all three below hold, on an accepted step or between two, not the
    /// later time where the 50 ms are up.
    ///
    /// A contact that changes over leaves its net open while it moves, and that is no mistake in
    /// the wiring. The slowest is a slide switch under a slow hand: 100 ms over 2 mm of travel,
    /// about half of it between the contacts. The time counts from when the net came loose, read
    /// or not, runs on while the chip sleeps, and starts over whenever something holds the net. An
    /// ESP32 boots for about 105 ms, in which no sketch can hold a pin, so there it counts from
    /// the firmware's first read at the earliest.
    ///
    /// A pin read only in floats of 50 ms or less, or in a run that ends sooner, stays unnamed.
    ///
    /// All three hold on a step where the pin floats:
    ///
    /// - The pin's drive is off: an input with its pull-up off, and with no pull-down.
    /// - Its firmware has read the pin at or before that step, since its drive last turned off. A
    ///   read while the pin drives or pulls up takes in a level the chip holds, so it does not
    ///   count, and neither does a read from before the pull-up last came and went. An ATmega328P
    ///   counts a read of a pin when an instruction loads its port's `PINx` while the pin's drive
    ///   is off and its digital input is on and the instructions after it keep the pin's bit, and
    ///   for as long as an enabled `INTn` or pin-change interrupt watches it with its drive off. A pin
    ///   whose digital input is off, `PC6` while it is `RESET` or a pin `DIDR0` turns off, is not
    ///   read. On an ESP32 or an ESP32-S3 a load of `GPIO_IN_REG` counts for every pad of its bank
    ///   that is off, whatever the firmware keeps. A chip on the [contract](mcu.md) that says
    ///   nothing reads no pin. The engine asks the
    ///   copy of the core it runs ahead, which has always reached the step, since a landing commits
    ///   only a core that stops there. That copy is past no change of its drive but the one at its
    ///   stop, so while the committed drive is off at the step, the copy's stretch with the drive
    ///   off is the one that holds the step.
    /// - The pin's net reaches ground through no DC path but chips' leakage. The paths are those of
    ///   [`net.floating`](#netfloating), less every active chip's and every capacitor's. A switch
    ///   joins its pins only while its contact is closed on that step, and an active chip joins an
    ///   output's net to its own supply while it drives high or pulls up, and to its own ground
    ///   while it drives low or pulls down.
    ///
    /// A load of `PINx` takes in all eight pins of the port, and `digitalRead` masks its one bit in
    /// the next instruction. So the core looks ahead from the load, through up to 64 instructions,
    /// at which bits a mask or a bit test keeps, and only those pins are read. A pin the sketch
    /// throws away floats harmlessly, as the idle columns of a keypad do. A byte a function
    /// leaves behind in a register is thrown away once its caller writes over it. Where the look
    /// ahead does not settle it, every pin of the port counts: the byte is stored, passed on or
    /// compared whole, or its mask comes from another I/O register, as in `PIND & PCMSK2`. Its
    /// message then holds for a pin taken in with the rest of its port. A button on `D4` of an Uno
    /// whose sketch reads only `D2` is quiet, and one that a sketch takes in with `byte b = PIND;`
    /// warns.
    ///
    /// A static check cannot tell this: a sketch sets `INPUT` or `INPUT_PULLUP` as it runs, and a
    /// pin the sketch never reads may float harmlessly. A net that holds only the pin, with no
    /// other part, is not checked. A button from the pin to 5V with no pull-down warns once the
    /// button has been open that long. With a pull-down, an external pull-up, `INPUT_PULLUP`, or a
    /// pin the firmware never reads, it does not. A sketch that calls `digitalRead` under
    /// `INPUT_PULLUP` and then sets `INPUT` without reading again does not warn.
    ///
    /// The message says to add a resistor or to turn the pin's pull-up on. On a pin with no
    /// pull-up of its own, it asks for the resistor alone.
    ChipFloatingInput {
        pin: Ref,
        net: Ref,
        at: Time,
        pull_up: bool,
    },
    /// A chip's core reached `op` at `pc`, which the model does not run there. `reason` says
    /// what is missing. It ends the run.
    ///
    /// Refs are the chip. `t_ps` is the time the core reached the instruction. It ends the run.
    ///
    /// `op` is the op's name. `pc` is its address. `symbol` is the ELF symbol at or below the PC,
    /// written `name+0x1c` past its start, or `null`. When the APP CPU ran the code, `data` also
    /// holds `core`, `"app"`. Every `esp32s3` diagnostic with a `pc` writes the core this way.
    /// `reason` is one of these.
    ///
    /// - `op`: the core does not model the op.
    /// - `unaligned`: the op is an `l32ai`, an `s32ri` or an `s32c1i` at an address that is not a
    ///   multiple of 4, or another load or store whose access is unaligned and one of whose parts
    ///   faults.
    /// - `litbase`: an `l32r` while `LITBASE` is enabled.
    /// - `loop_end`: the op is the last of a zero-overhead loop and loops back, and it is a call,
    ///   `isync`, `waiti` or `rsr.lcount`, which the ISA rules out there.
    ///
    /// On an `atmega328p`, `op` is `unknown` (a flash word that decodes to no instruction) or `spm`
    /// (an `SPM` instruction executed from the Boot Loader Flash section), and `reason` is `op`.
    /// `pc` is the word's byte address. An erased flash is all `0xFFFF` words, so a firmware that
    /// runs off its end stops at the first one.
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
    ///
    /// Refs are the chip. `t_ps` is the time of the fetch. It ends the run.
    ///
    /// `data` holds `pc` and `symbol`, as `chip.unsupported_instruction` writes them. On an
    /// `esp32s3` booted from flash, a jump to data or to most addresses with nothing behind them is
    /// `chip.crashed`, as [esp32s3.md](esp32s3.md#what-it-models) says.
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
    ///
    /// Refs are the chip. `t_ps` is the time the core reached the jump. With both cores started, it
    /// is the time the last core that could run stopped. It ends the run.
    ///
    /// `data` holds `pc` and `symbol`, as `chip.unsupported_instruction` writes them. The core
    /// reached a `j` to its own address while every interrupt `INTENABLE` enabled was at or below
    /// the current interrupt level, `PS.INTLEVEL` or `EXCMLEVEL` while `PS.EXCM` is set, the
    /// interrupt matrix mapped no source to that core's CPU interrupt 14, the non-maskable one, and
    /// no watchdog ran. ESP-IDF's panic handler ends in such a loop when the app is built to print
    /// and halt, so a panic there is `chip.crashed` and then ends the run with this error. A bare-metal program that ends in
    /// such a loop does too.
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
    ///
    /// Refs are the chip. `t_ps` is the time of the store that started the transfer or set the
    /// setting. It ends the run.
    ///
    /// `pc` is the address of the store, and `symbol` is written as `chip.unsupported_instruction`
    /// writes it. For a transfer, `peripheral` is `SPI2` or `SPI3`, and `setting` is the first of
    /// these the registers held when the store wrote `SPI_USR`: `slave`, `dma`, `segment`,
    /// `dma_link`, `dma_descriptor`, `dma_external`, `dma_permission`, `dma_block_size`, `dma_length`,
    /// `lsb_first`, `qpi`, `octal`, `dtr`, `dummy`, `read`, `high_part`, `three_line`,
    /// `full_duplex`, `clock_mode`, `cs_disabled`, `data_length`, `clock_off` or `unsynced`.
    /// `setting` is `interrupt` when the store set an interrupt enable bit of a source the model
    /// never raises, with `peripheral` `SPI2`, `SPI3`, `GDMA`, `TIMG0`, `TIMG1`, `USB_SERIAL_JTAG`,
    /// `SHA`, `AES`, `RSA`, `LEDC`, `MCPWM0`, `MCPWM1`, `PCNT`, `RMT`, `UART0`, `UART1` or `UART2`,
    /// or with `peripheral` `SENS` when the store set `RTC_CNTL_SARADC1_INT_ENA`,
    /// `RTC_CNTL_TSENS_INT_ENA` or `RTC_CNTL_SARADC2_INT_ENA`, bits 11, 12 and 14 of
    /// `RTC_CNTL_INT_ENA_RTC_REG`. These register settings end the run too:
    ///
    /// - `modem_pd`, `cpu_pd`, `dig_peri_pd`, `rtc_peri_pd`, `vddsdio_pd`, `rtc_mem_pd`,
    ///   `slow_clock`, `timer_not_armed`, `ext0_unpowered`, `deep_sleep` and a name that starts with
    ///   `wakeup_`, with `peripheral` `RTC_CNTL`: the store set `RTC_CNTL_SLEEP_EN` for a light sleep
    ///   that powers part of the chip down, a sleep that takes RTC memory's power, on another slow
    ///   clock than `RC_SLOW_CLK`, with the timer on and no alarm or `ext0` on and the RTC pins' power
    ///   off, a deep sleep of a chip not booted from flash, or with that wakeup source on.
    /// - `auto_wait_idle`, `auto_suspend`, `suspend` and `interrupt`, with `peripheral` `SPI1`: the
    ///   store set `SPI_MEM_WAITI_EN` in `SPI_MEM_FLASH_WAITI_CTRL_REG`, `SPI_MEM_FLASH_PES_EN` in
    ///   `SPI_MEM_FLASH_SUS_CTRL_REG`, a suspend or resume bit in `SPI_MEM_FLASH_SUS_CMD_REG`, or
    ///   any bit in `SPI_MEM_INT_ENA_REG`.
    /// - `memory_copy`, `write_back` and `restart`, with `peripheral` `GDMA`: the store set
    ///   `GDMA_MEM_TRANS_EN`, `GDMA_OUT_AUTO_WRBACK`, `GDMA_INLINK_RESTART` or
    ///   `GDMA_OUTLINK_RESTART`.
    /// - `link_peripheral`, with `peripheral` `GDMA`: the store started an OUT link whose
    ///   `GDMA_PERI_OUT_SEL` names none of SPI2, SPI3, AES or SHA, or an IN link at a descriptor in
    ///   SRAM whose `GDMA_PERI_IN_SEL` is none of SPI2, SPI3 or AES.
    /// - `peri_sel_while_started`, with `peripheral` `GDMA`: the store changed a channel's
    ///   `GDMA_PERI_OUT_SEL` or `GDMA_PERI_IN_SEL` while its link was started.
    /// - `buffer_write`, with `peripheral` `GDMA`: the store reached a byte of a descriptor or a
    ///   buffer that a running SPI2 or SPI3 transfer sends from. A byte that only shares a word
    ///   with one does not count. For a buffer in PSRAM, the write that counts is one into the
    ///   PSRAM array, a data cache write-back or eviction or an SPI1 write, at the access or
    ///   register store that made it.
    /// - `mode`, `t_length`, `dma_link`, `dma_descriptor`, `dma_external`, `dma_permission`,
    ///   `dma_block_size` and `dma_length`, with `peripheral` `SHA`: the store started a hash in an
    ///   unsupported mode or with an invalid `SHA_T_LENGTH_REG`, or a DMA hash whose GDMA channel
    ///   or list GDMA refused with that setting. `dma_link` also covers a start while GDMA's clock
    ///   is off.
    /// - `mode`, `endian`, `gcm`, `block_mode`, `block_num`, `dma_link`, `dma_descriptor` and
    ///   `dma_length`, with `peripheral` `AES`: the store wrote a reserved `AES_MODE_REG` or
    ///   `AES_BLOCK_MODE_REG`, a non-zero `AES_ENDIAN_REG`, `AES_CONTINUE_REG` (GCM), a zero
    ///   `AES_BLOCK_NUM_REG` on DMA start, or a DMA-AES start whose GDMA channel or list GDMA
    ///   refused.
    /// - `power_down`, `not_clean`, `length` and `power_down_while_running`, with `peripheral`
    ///   `RSA`: the store started an RSA operation while memory was powered down or before
    ///   `RSA_QUERY_CLEAN_REG` set, or with an invalid `RSA_LENGTH_REG`, or set
    ///   `SYSTEM_RSA_PD_CTRL_REG` to power down memory while an operation ran.
    /// - `reset_while_sending` and `clock_off_while_sending`, with `peripheral` `SPI2`, `SPI3` or
    ///   `RMT`: the store set that peripheral's reset bit, or cleared its clock bit, while an SPI2
    ///   or SPI3 transfer or an RMT transmission ran. With `peripheral` `GDMA`, the store did that
    ///   to GDMA's bits while an SPI2, SPI3 or DMA-AES transfer used it. ESP-IDF's restart and
    ///   panic paths set GDMA's reset, `SYSTEM_DMA_RST`, in `esp_system_reset_modules_on_exit`, so
    ///   an `esp_restart()` or a panic while SPI2, SPI3 or DMA-AES uses GDMA ends the run here, at
    ///   a PC in that function, in place of `chip.restart` or `chip.halted`. The console holds a
    ///   panic's text, which ESP-IDF prints first.
    /// - `reset_while_running`, `clock_off_while_running` and `clock_change_while_running`, with
    ///   `peripheral` `AES` or `RSA`: the store set the peripheral's reset bit, cleared its clock
    ///   bit, or changed the APB clock rate while an operation ran.
    /// - `hw_flow`, `sw_flow`, `sw_rts`, `sw_dtr`, `rs485`, `irda`, `autobaud`, `break`,
    ///   `power_down`, `glitch`, `stop_bits`, `fifo_size`, `high_speed`, `divider`, `clock`,
    ///   `sclk_frac`, `clock_off`, `mem_clock`, `invert_while_sending` and
    ///   `clock_change_while_sending`, with `peripheral` `UART0`, `UART1` or `UART2`: the store set
    ///   hardware or software flow control (except `UART_SW_FLOW_CON_EN` with `UART_FORCE_XOFF`
    ///   alone, which ESP-IDF's light sleep writes before `RTC_CNTL_SLEEP_EN`, unless a TX FIFO
    ///   write follows), set `sw_rts` or `sw_dtr`, RS485, IrDA (CONF0 bits 9 to 13 and bit 16;
    ///   loopback, bit 14, is run), autobaud, a break or `mem_force_pd`, enabled the glitch filter,
    ///   wrote a stop-bit field of 0, wrote an `rx_size` or `tx_size` other than 1, cleared
    ///   `high_speed`, would start a frame at a divider of 0 or set it while one was shifting,
    ///   selected a baud clock other than APB or the crystal, wrote a nonzero `sclk_div_a` or
    ///   `sclk_div_b`, wrote the TX FIFO while the baud clock was off and the module clock still
    ///   ran, read or wrote the FIFO or would start a frame while the module was running and
    ///   `mem_clk_en` or `SYSTEM_UART_MEM_CLK_EN` was clear, changed an inversion or loopback while
    ///   a frame was shifting, or changed the APB rate while an APB-clocked port was shifting. A
    ///   module clock that is off, or a peripheral reset that holds the port, does not end the run.
    ///   The access completes and no further byte is sent, as
    ///   [esp32s3.md](esp32s3.md#what-it-models) says.
    /// - `fifo_pointers`, with `peripheral` `UART0`, `UART1` or `UART2`: the store wrote the TX
    ///   FIFO, or the load read the RX FIFO, after a peripheral or core reset of that port that
    ///   came after a byte entered that FIFO, with no reset bit for that FIFO since: `txfifo_rst`
    ///   for the TX FIFO, `rxfifo_rst` for the RX FIFO. A reset keeps the FIFO pointers and empties
    ///   the FIFO, as a board capture on 2026-11-18 showed for UART0's TX side, so the model cannot
    ///   say where the byte lands or which byte the shifter or the load takes.
    ///   [esp32s3.md](esp32s3.md#what-it-models) gives the rule.
    /// - `clock_off` and `held_in_reset`, with `peripheral` `SPI2`, `SPI3`, `LEDC`, `MCPWM0`,
    ///   `MCPWM1`, `GDMA`, `SHA`, `AES`, `RSA`, `I2C0`, `I2C1`, `RMT` or `PCNT`: a load or a store
    ///   reached that peripheral, or `RMTMEM` for `RMT`, while its clock gate was clear, or while a
    ///   reset bit held it. `pc` is that access's. The two loads
    ///   [esp32s3.md](esp32s3.md#what-it-models) names go on.
    /// - `channel`, `dma`, `sync`, `rx`, `stop_while_sending` and `start_while_sending`, with
    ///   `peripheral` `RMT`: a store to `CHnCONF0` for n from 1 to 3 sets `TX_START` or
    ///   `IDLE_OUT_EN`, a store to `CHnCONF0` for n from 0 to 3 sets `DMA_ACCESS_EN`, a store sets
    ///   `TX_SIM_EN`, a store to `CHmCONF1` for m from 4 to 7 sets `RX_EN`, or a store sets
    ///   `TX_STOP` or `TX_START` on channel 0 while it sends. `TX_STOP` is named before `TX_START`.
    /// - `fifo`, `power_down`, `clock_source`, `sclk_active`, `fractional_divider`, `mem_size`,
    ///   `carrier`, `loop`, `no_wrap`, `idle_out` and `inverted`, with `peripheral` `RMT`:
    ///   `TX_START` on channel 0 finds `APB_FIFO_MASK` clear, `MEM_FORCE_PD` set, `SCLK_SEL` other
    ///   than 1, `SCLK_ACTIVE` clear, `SCLK_DIV_A` other than 0, `MEM_SIZE` other than 1,
    ///   `CARRIER_EN` set, `TX_CONTI_MODE` set, `MEM_TX_WRAP_EN` clear, `IDLE_OUT_EN` clear, or
    ///   `OUT_INV_SEL` set on a pad that carries signal 81. A store to `CHnDATA`, offsets `0x00` to
    ///   `0x1c`, is `fifo` as well. The store writes nothing.
    /// - `dma_underflow`, with `peripheral` `SPI2` or `SPI3`: a transfer that GDMA sends from PSRAM
    ///   lost a byte, as a burst landed after the byte should have gone out on the wire, which on
    ///   the chip raises `SPI_DMA_OUTFIFO_EMPTY_ERR`. The run ends at the transfer's end, which is
    ///   `t_ps`, and the transfer reaches no part. `pc` is the instruction after the store that
    ///   started it.
    /// - `clock_change_while_sending`, with `peripheral` `SPI2` or `SPI3`: a store would change the
    ///   CPU clock's source while that port sends from PSRAM, and it writes nothing.
    /// - `clock_change_while_sending` and `no_end`, with `peripheral` `RMT`: a store would change
    ///   the APB rate while channel 0 sends, and it writes nothing, or a transmission reaches
    ///   65,536 entries with no end word. For `no_end`, `pc` is the instruction after the store
    ///   that started the transmission.
    /// - `app_cpu_without_reset`, with `peripheral` `SYSTEM`: a store made the APP CPU runnable and
    ///   it has not been reset in this run, so the model cannot know its state. The run ends at a
    ///   later store to `SYSTEM_CORE_1_CONTROL_0_REG` that does not set `RESETING`, or when 1,000
    ///   PRO CPU cycles pass with no reset. `pc` is that store, or the instruction the PRO CPU had
    ///   reached at the bound, which need not be a store. The 1,000 cycles are the model's bound,
    ///   not a chip figure. ESP-IDF's `cpu_utility_ll_enable_clock_and_reset_app_cpu` sets
    ///   `CLKGATE_EN`, clears `RUNSTALL`, then sets and clears `RESETING`, and the APP CPU starts
    ///   at that clear, as [esp32s3.md](esp32s3.md#the-two-cores) says.
    /// - `pro_cpu_stall`, with `peripheral` `RTC_CNTL`: the PRO CPU's stall fields,
    ///   `RTC_CNTL_SW_STALL_PROCPU_C0` at 2 and `RTC_CNTL_SW_STALL_PROCPU_C1` at `0x21`, hold it,
    ///   the APP CPU cannot run either, and no watchdog runs, so nothing can let them go. `pc` is
    ///   where the PRO CPU stands, which need not be a store.
    /// - `pro_cpu_reset`, with `peripheral` `RTC_CNTL`: the APP CPU reset the PRO CPU and ran on
    ///   for 1,000 cycles, beside a boot ROM the model does not run. `pc` is the instruction the
    ///   APP CPU had reached. The 1,000 cycles are the model's bound.
    /// - `hpoint` and `duty_fraction`, with `peripheral` `LEDC`: the store sent a channel's update
    ///   with a nonzero `LEDC_HPOINT_LSCHn` or with a duty that has a fraction.
    /// - `clock`, `tick_sel`, `clock_divider`, `duty_resolution`, `fractional_divider`,
    ///   `duty_range` and `full_duty`, with `peripheral` `LEDC`: an update waits on a counting
    ///   timer whose `LEDC_APB_CLK_SEL` is neither 1 nor 3, whose `LEDC_TICK_SEL_LSTIMERn` is set,
    ///   whose divider is below 256, whose resolution is 0 or above 14, or whose period is not
    ///   whole ticks of 480 MHz, or the update's duty or fade target is at or above `2^14` or below
    ///   0, or is `2^14` at 14 bits; or a counting timer latches such a setting through
    ///   `LEDC_LSTIMERn_PARA_UP` or sets `LEDC_TICK_SEL_LSTIMERn`.
    /// - `clock_change_while_running`, with `peripheral` `LEDC`: the store changed
    ///   `LEDC_APB_CLK_SEL` or the APB clock while a timer counted it.
    /// - `clock_off_while_running`, with `peripheral` `LEDC`: the store cleared LEDC's clock gate
    ///   while a timer counted.
    /// - `reset_while_running`, with `peripheral` `LEDC`: the store set LEDC's reset bit while a
    ///   pin with a net carried a channel through the matrix, or while an update had yet to take
    ///   effect or to drive its signal.
    /// - `count_mode`, `timer_start`, `timer_stop`, `timer_freeze` and `timer_start_frozen`, with
    ///   `peripheral` `MCPWM0` or `MCPWM1`: the store set a timer's `MCPWM_TIMERx_MOD` to 2 or 3,
    ///   set its `MCPWM_TIMERx_START` above 4, to 3 or 4, or to 0 or 1 while the timer counted,
    ///   cleared `MCPWM_TIMERx_MOD` while the timer counted, or set `MCPWM_TIMERx_START` to 2 with
    ///   `MCPWM_TIMERx_MOD` 0 on a stopped timer.
    /// - `period_zero`, `period_change_while_running`, `period_sync_update` and
    ///   `clock_prescale_while_running`, with `peripheral` `MCPWM0` or `MCPWM1`: the store started
    ///   a timer at a period of 0, shadowed a period of 0 for a counting timer, changed a counting
    ///   timer's `MCPWM_TIMERx_PERIOD` with `MCPWM_TIMERx_PERIOD_UPMETHOD` 0 or moved a new period
    ///   into it with `MCPWM_GLOBAL_FORCE_UP`, set `MCPWM_TIMERx_PERIOD_UPMETHOD` to 2 or 3, which
    ///   update on sync, or changed `MCPWM_CLK_PRESCALE` while a timer of the unit counted. A
    ///   change to a timer's own `MCPWM_TIMERx_PRESCALE` while it counts does not end the run,
    ///   since the timer took its prescaler when it started.
    /// - `sync`, `operator_timer`, `update_method`, `shadow_update_disabled`, `toggle_action`,
    ///   `trigger_event` and `software_force`, with `peripheral` `MCPWM0` or `MCPWM1`: the store
    ///   set `MCPWM_TIMERx_SYNCI_EN` or toggled `MCPWM_TIMERx_SYNC_SW`, put an operator on timer
    ///   value 3 in `MCPWM_OPERATOR_TIMERSEL_REG`, set the sync or hold bit of an update method in
    ///   `MCPWM_GENx_STMP_CFG_REG` or `MCPWM_GENx_CFG0_REG`, cleared `MCPWM_GLOBAL_UP_EN` or an
    ///   `MCPWM_OPn_UP_EN`, wrote a toggle action or any action on `event_t0` or `event_t1` in
    ///   `MCPWM_GENx_A_REG` or `MCPWM_GENx_B_REG`, or set a `CNTUFORCE` mode or toggled an
    ///   `NCIFORCE` bit in `MCPWM_GENx_FORCE_REG`.
    /// - `dead_time`, `carrier`, `fault_handler`, `fault` and `capture`, with `peripheral` `MCPWM0`
    ///   or `MCPWM1`: the store left bits 8 to 16 of `MCPWM_DTx_CFG_REG` other than both paths
    ///   bypassed, set `MCPWM_CARRIERx_EN`, set a bit from `MCPWM_FHx_SW_CBC` to `MCPWM_FHx_F0_OST`
    ///   or toggled `MCPWM_FHx_FORCE_CBC` or `MCPWM_FHx_FORCE_OST`, set `MCPWM_F0_EN` to
    ///   `MCPWM_F2_EN`, or set `MCPWM_CAP_TIMER_EN`, `MCPWM_CAP_SYNCI_EN`, `MCPWM_CAP_SYNC_SW`,
    ///   `MCPWM_CAPn_EN` or `MCPWM_CAPn_SW`.
    /// - `clock_off_while_running`, `reset_while_running`, `clock_change_while_running` and
    ///   `sleep_while_running`, with `peripheral` `MCPWM0` or `MCPWM1`: the store cleared the
    ///   unit's clock gate while a timer of the unit counted, set its reset bit while a timer
    ///   counted or an edge of its outputs had yet to drive its signal, changed the APB rate, and
    ///   with it `CRYPTO_PWM_CLK`, while a timer counted, or set `RTC_CNTL_SLEEP_EN` while a timer
    ///   counted.
    /// - `watchdog_cpu_reset`, `watchdog_interrupt` and `watchdog_stage`, with `peripheral`
    ///   `TIMG0`, `TIMG1` or `RTC_CNTL`: the store left a running watchdog, at or before its first
    ///   stage that resets, a CPU reset while its `PROCPU_RESET_EN` is clear, an interrupt of the
    ///   RTC watchdog, or a stage field that names no action.
    /// - `super_watchdog`, with `peripheral` `RTC_CNTL`: the store left both `SWD_AUTO_FEED_EN` and
    ///   `SWD_DISABLE` clear in `RTC_CNTL_SWD_CONF_REG`.
    /// - `pin_int_ena` and `pin_int_type`, with `peripheral` `GPIO`: the store set a `GPIO_PINn`
    ///   word whose `INT_ENA` enables the NMI or an SDIO interrupt, or whose `INT_TYPE` is the
    ///   reserved 6 or 7.
    /// - `flash_quad_pin`, with `peripheral` `GPIO9` on an `esp32` or `GPIO27` or `GPIO28` on an
    ///   `esp32s3`: the store gave a pin the flash carries data on only when it is read on four
    ///   lines another use, while it is read on fewer. GPIO9 and GPIO27 are then the flash's HOLD,
    ///   which stops it while low unless the quad enable bit in the flash turns the pin off, and
    ///   the model does not know that bit. GPIO28 ends the run so only before the program's first
    ///   own read of the flash, which shows the model how many lines are in use.
    /// - `pull_down`, with `peripheral` `IO_MUX`: the store set `FUN_WPD` (or `MCU_WPD` with
    ///   `SLP_SEL`) on a pad with a net, and the part names no `pull_down_resistance`. The model
    ///   has no resistor to stamp. A pad with no net keeps the bit, because it is never stamped.
    /// - `clock_off`, with `peripheral` `RNG`: a load reached `WDEV_RND_REG` while
    ///   `SYSTEM_WIFI_CLK_RNG_EN` was clear. No source says what the register reads then.
    /// - `download_boot`, with `peripheral` `CHIP_PU`: an ESP32-S3 came out of `CHIP_PU` reset with
    ///   GPIO0 reading low once its power-on pull-up landed. GPIO0 low is the strap for the ROM's
    ///   joint download boot (ESP32-S3 Series Datasheet v2.2 Table 3-3), and the model runs only
    ///   the app in flash. `pc` is the app's entry, where the core stands, and `t_ps` is 2 ps after
    ///   the release.
    /// - `phy_sel`, `exchg_pins`, `vref`, `pad_pull`, `pullup_value`, `phy_tx_edge` and
    ///   `jtag_bridge`, with `peripheral` `USB_SERIAL_JTAG`: a store to `USB_SERIAL_JTAG_CONF0_REG`
    ///   set `PHY_SEL`, `EXCHG_PINS_OVERRIDE` or `EXCHG_PINS`, `VREF_OVERRIDE`, `VREFH` or `VREFL`,
    ///   `DP_PULLDOWN`, `DM_PULLUP` or `DM_PULLDOWN`, `PULLUP_VALUE`, `PHY_TX_EDGE_SEL`, or
    ///   `USB_JTAG_BRIDGE_EN`.
    /// - `unsimulated`, with `peripheral` the block: a load or a store reached a register no model
    ///   keeps in a block the model does not simulate, such as `I2S0`, `TWAI`, `USB_WRAP`, `BT` or
    ///   `RADIO`, as [esp32s3.md](esp32s3.md#unmodeled-registers) lists. `pc` is that access's.
    /// - `slave_mode`, `push_pull`, `not_routed`, `lsb_first`, `arbitration`, `sample_scl_level`,
    ///   `clock_off` and `timing`, with `peripheral` `I2C0` or `I2C1`: `I2C_TRANS_START` left
    ///   `MS_MODE` clear, left `SDA_FORCE_OUT` or `SCL_FORCE_OUT` clear or a routed pad without
    ///   `PAD_DRIVER`, left signals 89 and 90 (I2C0) or 91 and 92 (I2C1) unrouted both ways, set
    ///   `TX_LSB_FIRST` or `RX_LSB_FIRST`, set `ARBITRATION_EN`, set `SAMPLE_SCL_LEVEL`, left
    ///   `SCLK_ACTIVE` clear, or copied a timing whose SDA hold is at least the SCL low period or
    ///   whose SDA sample is at least `I2C_SCL_HIGH_PERIOD`. `I2C_CLK_EN` is kept and is not this
    ///   `clock_off`.
    /// - `rc_fast_clock`, `fractional_divider`, `nonfifo`, `fsm_reset`, `power_down`
    ///   and `int_ena`, with `peripheral` `I2C0` or `I2C1`: the store set `SCLK_SEL`, a nonzero
    ///   `SCLK_DIV_A` or `SCLK_DIV_B`, `NONFIFO_EN`, `FSM_RST`, `SCL_PD_EN` or
    ///   `SDA_PD_EN`, or an `INT_ENA` bit outside the NACK, timeout, transfer-complete,
    ///   arbitration-lost and end-detect bits.
    /// - `clear_bus`, with `peripheral` `I2C0` or `I2C1`: `I2C_CONF_UPGATE` took
    ///   `SCL_RST_SLV_EN` while a transfer ran or an END held the bus. The pulses of a bus clear
    ///   need an idle master, as [esp32s3.md](esp32s3.md#the-i2c-bus-clear) says. A port that
    ///   `I2C_TRANS_START` would refuse with `slave_mode`, `push_pull`, `not_routed` or
    ///   `clock_off` refuses them by that name.
    /// - `opcode`, with `peripheral` `I2C0` or `I2C1`: a command is op 0, 5 or 7, or a read or a
    ///   write whose byte count is 0, or the first command on a bus no END holds is neither a
    ///   repeated START nor a STOP.
    /// - `tx_underflow`, `tx_overflow` and `rx_overflow`, with `peripheral` `I2C0` or `I2C1`: a
    ///   write command finds the TX FIFO short, a store to `I2C_DATA_REG` finds it full, or a read
    ///   command finds the RX FIFO full.
    /// - `rx_full_ack_level`, with `peripheral` `I2C0` or `I2C1`: a read command's byte fills the
    ///   32-byte RX FIFO, and the command's ACK is not the level `I2C_RX_FULL_ACK_LEVEL` sets.
    /// - `busy_write`, with `peripheral` `I2C0` or `I2C1`: a store of `TRANS_START`, `CONF_UPGATE`,
    ///   a command, a FIFO reset or a timing word came while a transfer ran, except command writes
    ///   while a NACK's automatic stop runs and no-op `CONF_UPGATE` or `TRANS_START` strobes with
    ///   `COMD0` holding `STOP` while a NACK's automatic stop or a standalone `STOP` started right
    ///   after a NACK runs.
    /// - `glitch`, with `peripheral` `I2C0` or `I2C1`: with the filter on, SCL or SDA held a level
    ///   for fewer sclk cycles than its threshold while a transfer ran.
    /// - `reset_while_sending`, with `peripheral` `I2C0` or `I2C1`: a gate store cleared that
    ///   port's clock bit while a transfer ran.
    /// - `records_clock`, with `peripheral` `TWI`, `I2C0` or `I2C1`: a transfer on a bus that runs
    ///   as records started with an `SCL` low no longer than the 300 ns a target holds `SDA` after
    ///   `SCL` falls, a clock past about 1.6 MHz, whose edges break the target's hold, as
    ///   [avr.md](avr.md#i2c-records) says.
    /// - `records_reset`, with `peripheral` `I2C0` or `I2C1`: on a bus that runs as records, a
    ///   store set the port's reset bit, or took `SCL_RST_SLV_EN` clear, with `SCL` low and a
    ///   target about to move `SDA` for that low, which it does 300 ns after `SCL` falls.
    /// - `records_pins`, with `peripheral` `I2C0` or `I2C1`: a transfer on a bus that runs as
    ///   records was cut off with a target inside it, and a store then took a pin from the port, as
    ///   `Wire.end()` does, while the target held `SDA` low, or drove one low by hand.
    /// - `records_pin_change`, with `peripheral` `TWI`: a transfer on a bus that runs as records
    ///   started while a pin-change interrupt watched `SCL` or `SDA`, which do not move.
    /// - `records_latch`, with `peripheral` `SPI`: a store moved a latch pin of a bus of shift
    ///   registers that runs as records while a byte shifted, which would latch part of it.
    /// - `bang_clock_mid_bit`, with `peripheral` `GPIO`: a change other than a port store, such
    ///   as `pinMode` to an input or a timer's output, reached the clock pin of a bit-banged bus
    ///   that runs as records after the firmware moved it, unseen, from the level the run last
    ///   showed, to a drive that would hide that move, as
    ///   [avr.md](avr.md#bit-banged-spi-records) says. Its targets would miss a clock edge.
    /// - `data_inv`, `sample_num`, `clk_gated`, `wait_arb_cycle`, `amplifier`, `pwdet`,
    ///   `dig_controller`, `rtc_force` and `sarclk_en`, with `peripheral` `SENS`: the store set
    ///   `SARn_DATA_INV` or a nonzero `SARn_SAMPLE_NUM`, cleared `SARn_CLK_GATED`, or left
    ///   `SAR2_WAIT_ARB_CYCLE` other than 1, in `SENS_SAR_READER1_CTRL_REG` or
    ///   `SENS_SAR_READER2_CTRL_REG`; changed `SENS_SAR_MEAS1_CTRL1_REG` or one of
    ///   `SENS_SAR_AMP_CTRL1_REG` to `SENS_SAR_AMP_CTRL3_REG` from its reset value; changed
    ///   `SENS_SAR_MEAS2_CTRL1_REG` from its reset value outside `SAR2_CNTL_STATE`, its three
    ///   read-only bits; set `SENS_SAR1_DIG_FORCE` or `SENS_SAR2_RTC_FORCE`; or set
    ///   `SENS_SARCLK_EN`.
    /// - `change_while_converting`, with `peripheral` `SENS`: the store changed a unit's reader,
    ///   `MEASn_CTRL2`, a start among those changes, `MEASn_MUX` or `SENS_SAR_ATTENn_REG` word
    ///   while that unit converted, changed `APB_SARADC_APB_ADC_ARB_CTRL_REG` while ADC2 converted,
    ///   or changed `FORCE_XPD_SAR`, `SARADC_CLK_EN` or `SARADC_RESET` while either did.
    /// - `h_lim`, `l_lim`, `ctrl`, `clock_off_while_running` and `clock_change_while_running`, with
    ///   `peripheral` `PCNT`: the store wrote a negative `CNT_H_LIM`, a positive `CNT_L_LIM`,
    ///   reserved bits in `PCNT_CTRL_REG`, cleared `SYSTEM_PCNT_CLK_EN` while a glitch-filter timer
    ///   was pending, or changed the APB rate while a glitch-filter timer was pending.
    /// - `tsens_in_inv`, `tsens_clk_inv`, `tsens_clock_off`, `tsens_held_in_reset`, `tsens_power`,
    ///   `tsens_clk_div` and `tsens_range`, with `peripheral` `SENS`: the store set
    ///   `SENS_TSENS_IN_INV`, cleared `SENS_TSENS_CLK_INV`, or raised `SENS_TSENS_DUMP_OUT` while
    ///   `SENS_TSENS_CLK_EN` or `RTC_CNTL_DIG_CLK8M_EN` was clear, `SENS_TSENS_RESET` was set, the
    ///   sensor power force bits were off, `SENS_TSENS_CLK_DIV` was 0, or `I2C_SARADC_TSENS_DAC`
    ///   held an undocumented range code.
    /// - `ulp_controller`, `channels`, `pad_no_net`, `power`, `clock_off`, `held_in_reset`,
    ///   `clk_div`, `arbiter`, `arbiter_clock`, `arbiter_fair`, `calibration`, `initial_code`,
    ///   `dref`, `sample_cycle`, `internal_ground` and `test_mux`, with `peripheral` `SENS`: the
    ///   store raised `MEASn_START_SAR` and the first of these held (or, for `arbiter_clock` and
    ///   `arbiter_fair`, the APB clock dropped or PWDET contended while ADC2 converted).
    ///   `MEASn_START_FORCE` or `SARn_EN_PAD_FORCE` was clear, so the ULP would drive the start.
    ///   `SARn_EN_PAD` named no channel, more than one, or one above 9. The channel's GPIO, `n + 1`
    ///   on ADC1 and `n + 11` on ADC2, has no net. `FORCE_XPD_SAR` was not 3. `SARADC_CLK_EN` was
    ///   clear. `SARADC_RESET` was set. `SARn_CLK_DIV` was 0. ADC2's arbiter
    ///   (`APB_SARADC_APB_ADC_ARB_CTRL_REG`) set reserved bits, masked the arbiter
    ///   (`ADC_ARB_GRANT_FORCE`) with other than `ADC_ARB_RTC_FORCE` or `ADC_ARB_WIFI_FORCE` alone,
    ///   or, while unmasked, left `ADC_ARB_APB_PRIORITY` nonzero, `ADC_ARB_WIFI_PRIORITY` or
    ///   `ADC_ARB_RTC_PRIORITY` at 3, or `ADC_ARB_WIFI_PRIORITY == ADC_ARB_RTC_PRIORITY` in
    ///   fixed-priority mode (`arbiter`); ran unmasked while `APB_CLK` was 8 MHz or lower
    ///   (`arbiter_clock`); or encountered PWDET contention in fair mode with
    ///   `ADC_ARB_FIX_PRIORITY` clear (`arbiter_fair`). The chip's eFuse set gives IDF no
    ///   calibration, or a `digi` of 0, as [esp32s3.md](esp32s3.md#the-sar-adcs) says. The unit's
    ///   initial code in the analog I2C was not the one IDF works out from the set for the
    ///   channel's attenuation. `DREF` was not 4. ADC1's `SAMPLE_CYCLE` was not 0. The unit's
    ///   `ENCAL_GND` was set. A bit of the analog test mux, bits 0 to 4 of the SAR block's register
    ///   7, was set.
    ///
    /// The access writes nothing, apart from an `app_cpu_without_reset` store, whose word keeps the
    /// value it stored. An `app_cpu_without_reset` at the 1,000-cycle bound is not a store. The run keeps every row before it, as [esp32s3.md](esp32s3.md#what-it-models)
    /// says.
    ///
    /// An `esp32` names a peripheral and a setting in the words its message uses, such as `UART0`
    /// and `software flow control`, and a setting by a name.
    ///
    /// - `unsimulated`: a load or a store reached a register the model does not keep. The message
    ///   gives its address.
    ///
    /// An `atmega328p` ends the run on these, each a firmware store unless it says otherwise. `pc`
    /// is the instruction's byte address. The store completes, and nothing the chip does after it
    /// shows. [avr.md](avr.md#not-yet-modelled) gives each one's datasheet reason.
    ///
    /// - `aco_read`, with `peripheral` `AC`: a load of `ACSR` while `ACD` is clear. A store that
    ///   sets `ACD` within 1024 CPU cycles of the load shows it was `ACSR |= _BV(ACD)`, and clears
    ///   it. A second load, a store that leaves `ACD` clear, or the 1024 cycles passing end the run
    ///   at the load. The 1024 cycles are the model's bound, not a chip figure.
    /// - `ACIE`, `ACIC` and `ACBG`, with `peripheral` `AC`: the store left `ACD` clear and set that
    ///   bit.
    /// - `ADTS`, with `peripheral` `ADC`: the store wrote `ADTS` 001, the comparator trigger, while
    ///   `ACD` was clear.
    /// - `REFS` and `MUX`, with `peripheral` `ADC`: the store wrote `REFS` 10, or `MUX` 1001 to
    ///   1101.
    /// - `IVSEL`, with `peripheral` `CPU`: the store set `MCUCR.IVSEL`.
    /// - `SPMCSR`, with `peripheral` `BOOT_LOAD`: the store set a bit of `SPMCSR` below `SPMIE`.
    ///   With `SPMIE` set, `setting` is `interrupt`.
    /// - `AS2` and `EXCLK`, with `peripheral` `TC2`: the store set that bit of `ASSR`.
    /// - `synchronous`, `UMSEL` and `UPM`, with `peripheral` `USART0`: the store wrote `UMSEL0` 01
    ///   or 10, or `UPM0` 01, to `UCSR0C`.
    /// - `slave`, with `peripheral` `TWI`: a store to `TWAR`, or a store setting a nonzero bit 7:1
    ///   mask in `TWAMR`, while `TWCR` holds `TWEN` and `TWEA`, or a store to `TWCR` setting both
    ///   after such a store since the last reset. A store that puts back the byte loaded from
    ///   `TWAR` before `TWEN` was cleared, as Wire's reset after a timeout makes, does not count.
    /// - `sleep`, with `peripheral` `CPU`: a `SLEEP` with `SE` set in `SM` 100 or 101.
    /// - `unsimulated`, with `peripheral` `Optiboot`: either a byte reached USART0 while Optiboot
    ///   waited for an upload after a reset from `RESET`, on a part that names `"bootloader":
    ///   "optiboot"` with `BOOTRST` programmed (`pc` is `getch`, `0x00007fa6`, and `t_ps` is the
    ///   poll that found `RXC0` set), or the sketch jumped or called into Optiboot's unloaded boot
    ///   section (`0x7E00` to `0x7FFF`, such as `do_spm` at `0x7FFC`), where `pc` is the fetched
    ///   boot-section word. Neither is a store.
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
    ///
    /// Refs are the chip. `t_ps` is the time the watchdog's stage ran out. It ends the run.
    ///
    /// `data` holds `watchdog`, which is `RTC`, `timer group 0` or `timer group 1`, `stage`, 0 to
    /// 3, and `reset`, which is `CPU`, `system` or `RTC domain`.
    /// [esp32s3.md](esp32s3.md#what-it-models) says when each runs and what each stage does.
    ChipWatchdog {
        part: Ref,
        at: Time,
        watchdog: &'static str,
        stage: u8,
        reset: &'static str,
    },
    /// A chip's firmware started an eFuse program command from the store at `pc`, which would
    /// burn eFuses. It ends the run.
    ///
    /// Refs are the chip. `t_ps` is the time of the store. It ends the run.
    ///
    /// `data` holds `pc` and `symbol`, as `chip.unsupported_instruction` writes them. The store
    /// wrote `EFUSE_PGM_CMD` to `EFUSE_CMD_REG`. The model never burns its eFuses, and the store
    /// writes nothing.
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
    ///
    /// Refs are the chip. `t_ps` is the time of the store. It ends the run.
    ///
    /// `command` is the command byte SPI1 sent, or `null` when no one byte went. `pc` and `symbol`
    /// are as `chip.unsupported_instruction` writes them. The store writes no status bit and no
    /// flash byte. `reason` is one of these.
    ///
    /// - `unsupported`: a command the model does not know.
    /// - `status_write`: the fixed `WRSR`, or a user `0x01`, `0x31` or `0x11`, with or without
    ///   `WREN`. A status write can set the flash's protect and one-time lock bits.
    /// - `no_command_phase`: a user command with no command phase, or a write that sets only
    ///   `SPI_MEM_FLASH_PE`. `command` is `null`.
    /// - `start_bits`: one write of `SPI_MEM_CMD_REG` that starts more than one command, such as
    ///   `WREN` with a sector erase. None of them runs. `command` is `null`.
    /// - `past_end`: a read, page program or erase that reaches past the flash's end. A chip with
    ///   no flash refuses every read, program and erase.
    /// - `address_bits`: a command whose address phase is longer than 32 bits, or does not match
    ///   what the command requires.
    /// - `busy`: an SPI1 command other than a status read, or a cache fetch or load through the MMU
    ///   (`command` is `null`), while a program or erase is still in progress (`WIP` set).
    /// - `length`: a command with an invalid phase or byte count, such as a page program with zero
    ///   bytes or more than 64 bytes in one SPI1 transaction.
    /// - `mode`: an SPI1 command started in octal, DDR, or an unsupported write-width mode.
    /// - `spi0`: a write of SPI0's `SPI_MEM_CMD_REG` that starts a command. `command` is `null`.
    /// - `pads`: a write that would take GPIO26, which selects a PSRAM, from SPI0 and SPI1, as
    ///   `chip.flash_pin` says of the flash's own pins, or one of GPIO33 to GPIO37 from an octal
    ///   PSRAM that runs on it. `command` is `null`.
    /// - `cs`: a user command while `SPI_MEM_MISC_REG` has `CS0_DIS` set or `CS1_DIS` clear. The
    ///   register resets to `0x2`, so CS0 is on and CS1 is off. The fixed commands do not look at
    ///   it.
    ///
    /// The flash reads, programs, erases, and reports its ID and status, as
    /// [esp32s3.md](esp32s3.md#what-it-models) says.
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
    ///
    /// Refs are the chip. `t_ps` is the time of the store. It ends the run.
    ///
    /// `data` holds `pc` and `symbol`, as `chip.unsupported_instruction` writes them. The store to
    /// `SYSTEM_SYSCLK_CONF_REG` or `SYSTEM_CPU_PER_CONF_REG` left `SYSTEM_SOC_CLK_SEL` at the RC
    /// fast clock or its reserved value, or the PLL with the reserved `SYSTEM_CPUPERIOD_SEL` 3, or
    /// with `SYSTEM_CPUPERIOD_SEL` 2 while `SYSTEM_PLL_FREQ_SEL` picks the 320 MHz PLL.
    ChipUnsupportedClock {
        part: Ref,
        at: Time,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's firmware reset the chip from the store at `pc`, in a way the model does not run on
    /// from. The chip stays in reset to the end of the run.
    ///
    /// Refs are the chip. `t_ps` is the time of the store.
    ///
    /// `data` holds `pc` and `symbol`, as `chip.unsupported_instruction` writes them. The store set
    /// `RTC_CNTL_SW_SYS_RST` or `RTC_CNTL_SW_PROCPU_RST` in `RTC_CNTL_OPTIONS0_REG` on a chip not
    /// booted from flash, while `RTC_CNTL_STORE6_REG` held 0 or the hint `ESP_RST_SW`, as
    /// `esp_restart` leaves it. From that cycle the core runs no further and each pad drives as at
    /// power-on, while the rest of the circuit runs on to `stop_ps`. Any other such reset is
    /// `chip.fault_restart`. A chip booted from flash boots again after either, which is neither.
    ChipRestart {
        part: Ref,
        at: Time,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's firmware crashed, `times` times in the way `kind` names, first at `at` and from
    /// `pc`. Its panic handler took each crash, and the run goes on as the chip does.
    ///
    /// Refs are the chip. `t_ps` is the time of the first crash of this kind, when the panic
    /// handler stopped the other CPU, some microseconds after the fault itself. Each kind is
    /// listed once per run and chip.
    ///
    /// `data` holds `kind`, `pc`, `symbol` and `times`. `pc` is the instruction that crashed in the
    /// first of them, or `null` where the chip holds none, and `symbol` is written as
    /// `chip.unsupported_instruction` writes it. `kind` is one of these.
    ///
    /// - `LoadProhibited`, `StoreProhibited`, `InstrFetchProhibited`, `InstructionFetchError`,
    ///   `IntegerDivideByZero`, `IllegalInstruction`, `LoadStoreError`, `LoadStoreAlignment` or
    ///   `Cp0Dis`: the CPU exception, by the name ESP-IDF's panic handler prints. `abort()` ends in
    ///   an illegal instruction, so a failed `assert`, an uncaught C++ exception and a heap that
    ///   ESP-IDF finds overwritten are `IllegalInstruction` too. `Cp0Dis` is a floating-point op
    ///   where none may run, such as in an interrupt handler. A jump through a bad pointer is
    ///   `InstrFetchProhibited` at a null one, `InstructionFetchError` in data, and
    ///   `IllegalInstruction` at most addresses with nothing behind them.
    /// - `StackCanary`: a task stored past the end of its stack, where FreeRTOS keeps a data
    ///   breakpoint.
    /// - `DebugException`: another debug exception.
    /// - `InterruptWatchdog`: interrupts were off, or one interrupt ran, for longer than ESP-IDF's
    ///   interrupt watchdog allows. `pc` is where the code stood.
    /// - `TaskWatchdog`: a task kept the idle task from running for longer than ESP-IDF's task
    ///   watchdog allows. `pc` is `null`, and the console names the task.
    /// - `Panic`: ESP-IDF recorded a panic before it reset the chip, and the chip shows no more.
    ///
    /// The chip takes the sign of a crash from its registers, never from the console's text, as
    /// [esp32s3.md](esp32s3.md#what-it-models) and [esp32.md](esp32.md#restarts-and-crashes) say.
    /// `ESP.restart()` is no crash.
    ChipCrashed {
        part: Ref,
        at: Time,
        kind: Crash,
        pc: Option<u32>,
        /// The APP CPU crashed, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
        times: u32,
    },
    /// A push or a frame store from `pc` found the stack pointer at `sp`, under the chip's RAM. The
    /// firmware's stack ran out of RAM and its pushes overwrite the registers below it. The run
    /// goes on, as the chip does.
    ///
    /// Refs are the chip. `t_ps` is the time of the push or store.
    ///
    /// `data` holds `sp`, the stack pointer, and `pc` and `symbol`, as
    /// `chip.unsupported_instruction` writes them. An ATmega328P's stack grows down from RAMEND,
    /// `0x08FF`, so a sketch that runs out of RAM moves its stack pointer under `0x0100`, and its
    /// pushes land in the I/O registers (DS40002061B §7.5). The first push under `0x0100`, or the
    /// first store through a pointer into the stack there, at or above the stack pointer, warns,
    /// once per run. That is the first push there or the first store into a frame there. A store at
    /// an address its instruction names, `OUT`, `STS`, `SBI` or `CBI`, writes a register on purpose
    /// and does not warn. So the `OUT` to `SREG` that avr-gcc puts between its stores to `SPH` and
    /// `SPL`, while the stack pointer holds neither the old value nor the new, does not warn, and
    /// neither does a store to a register under a stack that fills RAM to `0x0100` exactly. The run
    /// goes on, as the chip does, so a store into a register the model does not run may then end it
    /// with `chip.unsupported_setting`, as a stack that wraps past `0x0000` to the top of the data
    /// space does.
    ChipStackOverflow {
        part: Ref,
        at: Time,
        sp: u32,
        pc: u32,
        symbol: Option<String>,
    },
    /// The sketch ran out of memory. Its stack grew down over its own variables, and a push from
    /// `pc`, with the stack pointer at `sp`, overwrote one. The run goes on, as the chip does,
    /// with the wrong values that leaves.
    ///
    /// Refs are the chip. `t_ps` is the time of the push.
    ///
    /// `data` holds `sp`, the stack pointer, and `pc` and `symbol`, as
    /// `chip.unsupported_instruction` writes them. An ATmega328P warns, once per run. Its
    /// variables end where the sketch's start-up code, which avr-libc links in, stops copying
    /// `.data` and clearing `.bss`. A stack that only comes close does not warn. These stay silent
    /// even when data is lost: other start-up code, or a loop of the sketch's own in it that fills
    /// RAM, a sketch with a stack in a variable, `longjmp` or a run-time array in a loop, and a
    /// stack over `.noinit` data or `malloc` memory. A stack that goes on under `0x0100` warns
    /// [`chip.stack_overflow`](#chipstack_overflow) in place of this, though the `step` in which
    /// both happen prints both. It passes a test, since the sketch may still do its job, and it
    /// keeps the verdict from reading clean.
    ChipDataOverwritten {
        part: Ref,
        at: Time,
        sp: u32,
        pc: u32,
        symbol: Option<String>,
    },
    /// A chip's firmware reset the chip from the store at `pc` after recording `reason`, or no
    /// reason the model can read. It ends the run.
    ///
    /// Refs are the chip. `t_ps` is the time of the store. It ends the run.
    ///
    /// `pc` and `symbol` are as `chip.unsupported_instruction` writes them. The store set
    /// `RTC_CNTL_SW_SYS_RST` or `RTC_CNTL_SW_PROCPU_RST` on a chip not booted from flash, and
    /// `RTC_CNTL_STORE6_REG` held what ESP-IDF records before such a reset,
    /// `hint | hint << 16 | 1 << 31`, as [esp32s3.md](esp32s3.md#what-it-models) says. `reason` is
    /// one of these.
    ///
    /// - `panic`: the hint `ESP_RST_PANIC`, which IDF's panic handler records after an abort, an
    ///   assert or an unhandled exception.
    /// - `interrupt_watchdog`: `ESP_RST_INT_WDT`.
    /// - `task_watchdog`: `ESP_RST_TASK_WDT`.
    /// - `watchdog`: `ESP_RST_WDT`.
    /// - `brownout`: `ESP_RST_BROWNOUT`.
    /// - `unreadable`: any other word but 0, or no `RTC_CNTL_STORE6_REG` at all, as on a bare-metal
    ///   chip.
    ///
    /// Two resets that are no fault on the board end the run here as `unreadable`: a bare-metal
    /// program's software reset, and `esp_restart` after a deep-sleep wake stub left its address,
    /// whose top bit is clear, in `RTC_CNTL_STORE6_REG`, which IDF reports as `ESP_RST_SW`.
    ChipFaultRestart {
        part: Ref,
        at: Time,
        reason: ResetReason,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip came out of reset with a strapping pin at a level that does not start the program in
    /// its flash. It ends the run.
    ///
    /// Refs are the chip. `t_ps` is when the chip read its strapping pins, some milliseconds after
    /// its reset ended. It ends the run.
    ///
    /// `pin` is the strapping pin and `level` its level, `high` or `low`. An `esp32` reads its
    /// strapping pins at power-on and at each reset of the whole chip. GPIO12 high sets the supply
    /// it gives its flash to 1.8 V, on which a 3.3 V flash does not answer. GPIO0 low starts the
    /// download mode of its ROM, which waits for a program over serial (ESP32 Series Datasheet
    /// v5.3, Section 3).
    ChipStrap {
        part: Ref,
        at: Time,
        pin: &'static str,
        high: bool,
    },
    /// A chip's program took `pin`, which the flash it runs from needs, for another use, from the
    /// store at `pc`. It ends the run.
    ///
    /// Refs are the chip. `t_ps` is the time of the store. It ends the run.
    ///
    /// `pin` is `GPIO6` to `GPIO11` on an `esp32` and `GPIO27` to `GPIO32` on an `esp32s3`, which
    /// Espressif's datasheets give the flash. `pc` and `symbol` are as
    /// `chip.unsupported_instruction` writes them. The store takes the pin from the flash, with
    /// another IO_MUX function or, on an `esp32`, another signal of the GPIO matrix, as
    /// `pinMode(6, OUTPUT)` does. Turning off the input of a pin that the flash's data comes in on
    /// takes it too, and so does, on an `esp32`, having the matrix read that signal from another
    /// pin. A store that leaves the pin the flash's, such as one that only turns on its GPIO
    /// output, does not end the run.
    ///
    /// Two of the pins, `GPIO9` and `GPIO10` on an `esp32` and `GPIO27` and `GPIO28` on an
    /// `esp32s3`, carry data only when the flash is read on four lines, as a build with Flash Mode
    /// QIO reads it. On fewer the first of them ends the run with `chip.unsupported_setting`,
    /// `flash_quad_pin`, and the run goes on without the second, which then only guards the
    /// flash's settings.
    ChipFlashPin {
        part: Ref,
        at: Time,
        pin: &'static str,
        pc: u32,
        /// The APP CPU ran the code at `pc`, rather than the PRO CPU.
        app: bool,
        symbol: Option<String>,
    },
    /// A chip's core loaded from `address` from `pc`, in a cache window where the MMU maps no
    /// flash. It ends the run.
    ///
    /// Refs are the chip. `t_ps` is the time of the load. It ends the run.
    ///
    /// `address` is the address the load read, in the instruction or data cache window. `pc` and
    /// `symbol` are as `chip.unsupported_instruction` writes them. The MMU entry of that page is
    /// invalid, or picks PSRAM, which the chip lacks, or maps a page past the flash's end, or the
    /// chip has no flash, as [esp32s3.md](esp32s3.md#what-it-models) says.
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
    ///
    /// Refs are the chip. `t_ps` is the time of the load or store. It ends the run.
    ///
    /// `data` holds `address`, `pc`, `symbol` and `write` (plus `core`: `"app"` when the APP CPU
    /// ran it). `address` is the data-bus address whose PSRAM MMU entry points past the 8 MB PSRAM
    /// (physical page 128 or higher, including the out-of-range half of an unaligned access
    /// straddling the 8 MB boundary). `pc` and `symbol` are as `chip.unsupported_instruction`
    /// writes them. `write` is true for a store. The chip's real behaviour past the 8 MB PSRAM is
    /// not modelled, as [esp32s3.md](esp32s3.md#what-it-models) says.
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
    ///
    /// Refs are the chip. `t_ps` is the time of the first access to the register, or for a register
    /// the model keeps without running its effect, the time of that write.
    ///
    /// `address` is the register's word address. `register` names it by its block and the offset
    /// into the block, such as `RTCIO+0x88` or `TIMG0+0x24`. `pc` is the address of the instruction
    /// that made the access, and `symbol` is written as `chip.unsupported_instruction` writes it.
    /// `write` is true for a store. A read of such a register gives 0 and a store is dropped. The
    /// run reports each register once per chip, at its first access, whatever later accesses do. A
    /// register the chip accepts quietly, named in [esp32s3.md](esp32s3.md#unmodeled-registers), is
    /// not reported. Its read is still 0 and its store is still dropped. The registers whose writes
    /// change the slow clock or SPI0's read command, and the clock gate and reset bits of the
    /// peripherals the model keeps without running, are kept, and their effect does not run. `kept`
    /// is true for those and false for every other register. The run reports each write that
    /// changes one of those, every time, as [esp32s3.md](esp32s3.md#what-it-models) lists. For the
    /// peripherals' gate and reset words that is a write that changes a clock bit of SYSTIMER,
    /// TIMG0, TIMG1, SPI0, SPI1, the eFuse controller, the USB Serial/JTAG unit, `SYSTEM_TIMERS` or
    /// `SYSTEM_WDG`, or a reset bit of SPI0, SPI1, the eFuse controller, the USB Serial/JTAG unit
    /// or `SYSTEM_TIMERS`. A reset of SYSTIMER, a timer group or `SYSTEM_WDG` runs, so that write
    /// is not listed. Such a write is listed once, when it lands, so a write that the core never
    /// runs again after it stops there is not listed. The list is the work queue of registers a
    /// firmware needs, as [esp32s3.md](esp32s3.md#unmodeled-registers) says.
    ///
    /// An `atmega328p` keeps every register, so each of its notes has `kept` true and `write` true,
    /// and the run lists each once, at the first store that makes it. `address` is the register's
    /// data address, and `register` is its datasheet name. [avr.md](avr.md#not-yet-modelled) gives
    /// each one's datasheet reason.
    ///
    /// - `TWBR`, at `0xb8`: a store to `TWCR` that started a START at a bit rate whose data hold
    ///   time passes Table 29-14's maximum, below about 18 kHz. The store is to `TWCR`, and the
    ///   note names the register that sets the rate.
    /// - `OSCCAL`, at `0x66`: any store.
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
    ///
    /// No refs. For an `orbe-run` build, `t_ps` is `null`.
    ///
    /// `rows` is `ceil(stop_ps / grid_ps) + 1`, the rows the grid gives. `limit` is the row cap,
    /// `min(1000000, 67108864 / columns)`. 67108864 is 2^26, so the stored f64 values of
    /// `analog.f64` stay within 512 MiB. `envelope.f64` adds at most twice that again, and writing
    /// the folder keeps a second copy of both. `columns` is the number of trace columns.
    ///
    /// The run checks the count before it solves anything, so a refused run writes `{}` to
    /// `observations.json` and no `traces/`. The rows depend only on `stop_ps` and `grid_ps`.
    /// Edges, jumps, chip events and the error control add steps, not rows, so an `orbe-run` build
    /// that passes the check never runs out of rows. The test-only step-rows mode can also stop
    /// mid-run with `t_ps` the step that did not fit, keeping its rows.
    TraceTooLarge {
        rows: u64,
        limit: usize,
        columns: usize,
        at: Option<Time>,
    },
    /// The row at `at` did not solve, twice, so it is the line between the accepted steps at
    /// `from` and `to`.
    ///
    /// No refs. `t_ps` is the row's time.
    ///
    /// `data` holds `from_ps` and `to_ps`, the accepted steps on either side of the row. A row no
    /// step lands on is a probe from the last accepted step, as [engine.md](engine.md#rows) says.
    /// When its solve fails, it is solved once more with Newton started from the step after it.
    /// When that fails too, every column of the row is the straight line from the state the probe
    /// was solved from at `from_ps` to the step at `to_ps`, read at `t_ps`. After a restart at
    /// `from_ps` that state is the restart's solve, not the step's row. Every column of it takes
    /// the new source levels and contacts, a current source's and a switch's included. The run goes
    /// on. No step, stop, edge or other diagnostic changes, and a grid with no row between those
    /// two steps has no such warning.
    TraceRowInterpolated { at: Time, from: Time, to: Time },
    /// Newton found no operating point.
    ///
    /// Refs is the junction part that failed worst in the last Newton iteration, or else the
    /// unknown that moved most against its tolerance. A rung whose solution is not finite names
    /// that unknown. `t_ps` is 0 for the operating point, and the restart's time for the restart
    /// solve after a switch edge, a source jump or a chip drive change.
    ///
    /// The code comes from one of four solves, told apart by `t_ps` and `step_ps`.
    ///
    /// - The operating point. `t_ps` is 0, and `data` has no `step_ps`.
    /// - The restart solve after a switch edge, a source jump or a chip drive change. `t_ps` is the
    ///   restart's time, after 0, and `data` has no `step_ps`. The trace ends with the row at that
    ///   time.
    /// - A time step. `data` has `step_ps`, and `t_ps` is the last accepted time, the trace's
    ///   `end_ps`.
    /// - A probe locating a chip event. `data` has `step_ps`, and `t_ps` is the probe's time, after
    ///   the trace's `end_ps`.
    ///
    /// Nothing solved, so `observations.json` is `{}`.
    ///
    /// The operating point starts with Newton at nominal conditions. If that fails, gmin stepping
    /// adds a conductance to ground from every node but a bipolar transistor's internal ones and
    /// the internal nodes of a diode, an LED or a zener, from 1e-2 S down by decades, and ends at
    /// nominal. An `nmos` or a `pmos` has no internal node, so the stepping reaches its drain, gate
    /// and source. If that fails, source stepping scales every source from 0 up to 1. If that fails
    /// too, damped Newton runs at nominal conditions and ties each net to its last value through a
    /// conductance that falls to none, which settles a part whose supply or input little but
    /// leakage holds. This code means all four failed. `iterations` counts Newton iterations over
    /// all of them. `gmin` is the smallest added conductance that converged, in S, or `null`.
    /// `source_scale` is the largest scale that converged, or 0.
    ///
    /// The restart solve runs the same ladder, with every capacitor held at its voltage, every
    /// inductor held at its current, and the new contacts, source levels and chip states in force.
    /// A restart solve follows each switch edge and source jump, and each chip event whose new
    /// state stamps differently, at its time. A flip that changes no drive takes none. Its `data`
    /// is the same as the operating point's.
    ///
    /// A fallback that succeeds is not reported. Its answer converged at nominal conditions, the
    /// same as plain Newton's. A singular matrix at any step ends the run as `solver.singular`, and
    /// a value that is not finite as `solver.nonfinite`.
    ///
    /// In a transient, a step whose Newton solve stalls is halved and retried, down to 1 ps. When
    /// the 1 ps step stalls too, the code is reported with `t_ps` at the last accepted time, which
    /// is also the trace's `end_ps`.
    ///
    /// `data` adds `step_ps`, the last step tried. `iterations` counts Newton iterations over every
    /// attempt that stalled since the last accepted step, from the first stall down to 1 ps. An
    /// attempt rejected for its truncation error converged, so it does not count. `gmin` is `null`,
    /// and `source_scale` is 1. The operating point's `data` has no `step_ps` key.
    ///
    /// A probe locating a chip event re-solves a step that already converged, so it is not halved.
    /// When its midpoint probe stalls, `t_ps` is the probe's time, after the trace's `end_ps`.
    ///
    /// `data` adds `step_ps`, the probe's step from the last accepted time. `iterations` is that
    /// probe's.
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
    ///
    /// Refs is the rated quantity, `#<part>.i` (a voltage source's too), `#<part>.ic` for a bipolar
    /// transistor, `#<part>.id` for an `nmos` or a `pmos`, `#<part>.iout` for a linear regulator,
    /// or a chip pin, `#<part>.pin.<pin>`, for an `atmega328p`. `t_ps` is the first time over the
    /// rating, 0 for the operating point.
    ///
    /// A rating is a peak rating, or a [sustained rating](#sustained-ratings), RMS or mean as its
    /// basis says, which can also be [over now](#over-now). When the rating sets `"characterized":
    /// true`, the warning names the load its sheet characterizes rather than a rating, and `data`
    /// includes `"characterized": true`. For a voltage source with a `current_limit` the warning
    /// says what the current means for the supply, and `data.supply` is `"at_limit"` when the
    /// source's voltage falls by 5% at any time over the rating, `"holds"` when it does not, and
    /// `"pushed_back"` when another supply drives the current into it.
    ///
    /// `data` holds `average`, `held_ps`, `limit`, `now`, `over_ps`, `peak`, `peak_ps`, `sample`
    /// and `tau_ps`, unrounded. `limit` is the rating. `peak` is the largest magnitude of the
    /// quantity, or the largest reading of a sustained rating's filter. `peak_ps` is when it
    /// peaked. `sample` is the quantity's own magnitude at `peak_ps`, which is `peak` for a peak
    /// rating, and for a sustained one whose quantity was falling when the reading peaked.
    /// `over_ps` is `null` for an operating point, which has no duration. `average` is `"rms"` or
    /// `"mean"` and `tau_ps` the time constant for a sustained rating, and both are `null` for a
    /// peak rating. `now` is `false` and `held_ps` is `null`, except for a rating over now.
    ///
    /// A transient checks every accepted step, not only the rows. A quantity that goes over its
    /// rating on a step, or back under, crossed inside that step. The run solves rows inside the
    /// step on a copy of the solver, as it solves a grid row, and finds the first picosecond whose
    /// row reads the change, by regula falsi with a bisection fallback, with the same check as the
    /// step. Those rows move no step. `t_ps` is when the quantity went over, and `over_ps` the time
    /// from each crossing over to the crossing back under, through the last accepted step. So the
    /// two depend on the circuit and not on the steps the solver took: a change that moves only the
    /// steps, such as a faster solve, writes the same times. The `peak_ps` of a peak rating is
    /// still an accepted step, and each of these times can fall between rows. At a switch edge the
    /// solve at the edge holds the old contact, so a change after an edge is found from a row
    /// solved 1 ps after it, and a change that row already reads is at the edge itself. With 22 ohm
    /// in place of 220 ohm in `packages/engine/tests/circuits/button-led`, `#led1.i` is first over
    /// at the press, and `over_ps` is exactly the time the contact was closed. A rating that keeps
    /// crossing, such as a pin under PWM, finds its first 64 crossings this way and each after them
    /// on the straight line between its step's ends, with no solve.
    ///
    /// The operating point at t = 0 is not a sample. It holds each capacitor at its `initial`
    /// voltage, and a capacitor held against a source there draws what the hold takes, 1e9 A per
    /// volt for 1 uF, which no part carries. So the first accepted step after t = 0 is the first
    /// sample, and a sustained rating's filter holds 0 before it. The restart solve at an edge
    /// holds each capacitor where the step left it, so it reads the currents just after the edge.
    /// It lasts no time, so only a rating judged on one instant samples it. That is a peak current
    /// or power, and a voltage window, on a pin, on a resistor's drive or at a supply's operating
    /// ceiling. A peak there counts, and a quantity over there went over at the edge, so a spike
    /// that has decayed by the first step after the edge still warns. A sustained rating's filter
    /// starts from it, since the step's own row holds the state before the edge. A supply's low
    /// episode and a regulator's current limit take nothing from it. A restart at a
    /// jump of a voltage source with no `series_resistance`, whose pins capacitances and other such
    /// sources join, is not a sample. That jump moves a capacitance's voltage at once, and the hold
    /// carries the charge in 1 fs, as at t = 0. There the next step's value holds back to the edge
    /// in the filter.
    ///
    /// A quantity is over when its magnitude, rounded to 3 significant digits, is above the rating
    /// rounded the same way. Equal is not over. `peak` is the largest magnitude. For an operating
    /// point it equals `abs(observations.op[ref])`. The operating point is still written, and
    /// `orbe-run run` exits 0.
    ///
    /// ### Sustained ratings
    ///
    /// Each current and power rating has a basis, which its part takes from the datasheet, as
    /// [netlist.md](netlist.md) says. A peak rating is checked on each accepted step. A sustained
    /// rating, with a time constant `tau` and an average, RMS or mean, bounds the heat a held value
    /// makes. A transient checks it against a first-order filter of the samples, which starts at 0
    /// as a cold part does: of their squares, read back as the root, for RMS, and of their
    /// magnitudes for mean. The filter's input runs straight over each step, with the step's average
    /// on the curve [engine.md](engine.md#averages-over-time) describes, so how long the steps are
    /// hardly moves the reading. A value
    /// `x` held from cold reads `x * sqrt(1 - exp(-t / tau))` through an RMS filter and `x * (1 -
    /// exp(-t / tau))` through a mean one. So a load at `k` times the rating crosses after `tau *
    /// ln(k^2 / (k^2 - 1))` for RMS and `tau * ln(k / (k - 1))` for mean, and is [over
    /// now](#over-now) before that unless the rating has a peak limit. A sustained rating's `peak`
    /// is a second check on the same quantity: a sample over it warns at once as a peak rating,
    /// while the filter bounds the heat. A pulse much shorter than `tau` counts by its share of it.
    /// An operating point has no duration, so its value fills the filter: one over its rating warns
    /// at once, and the reading is its value. Between two samples the filter moves in closed form,
    /// so `t_ps` is the picosecond its reading crossed the rating, with no solve. `peak` is the
    /// largest reading, also between two samples. A load that decays has fallen to the reading when
    /// the reading peaks, so there `sample` is `peak` and the message gives one value. When an edge
    /// ends the load, `sample` is the value just before the edge. `over_ps` is the time the reading
    /// was over, each crossing back under found the same way.
    ///
    /// A rating that names no basis takes its kind's. A power rating is a mean with a 10.2 ms time
    /// constant. A voltage source's `current` and an `atmega328p`'s `pin_current` and
    /// `supply_current` are RMS with 10.2 ms, and so is a relay's
    /// `contact_current`. Every other current rating is a peak.
    ///
    /// An `atmega328p`'s `pin_current` and `supply_current` are DC ratings. DS40002061B §29.1 gives
    /// 40 mA and 200 mA as DC currents and gives no pulse rating, and a supply's rating is the
    /// current it delivers steadily. What a DC current rating guards against is heat, in the output
    /// transistors, the metal and the bond wires, and electromigration, which follows the mean
    /// current. Heat follows `i^2` over time, so these are RMS. RMS is never below the mean, so it
    /// covers electromigration too.
    ///
    /// The time constant is 10.2 ms because PWM is the load a pin most often switches. Judging a
    /// PWM load by its RMS, as a DC rating's heat asks, assumes the pin heats slower than one
    /// period. The slowest PWM an Arduino core makes by default is Timer1's and Timer2's phase
    /// correct PWM on D3, D9, D10 and D11, 16 MHz / (2 * 64 * 255), 490.2 Hz, a period of exactly
    /// 2.04 ms, and 10.2 ms is five of those periods. A filter that slow reads a steady 490 Hz PWM
    /// within a few percent of its period's RMS, and a faster PWM closer still. `analogWrite(9,
    /// 128)` into 75 ohm is 50 mA at 128 / 255 duty, 35.4 mA RMS, under 40 mA, though each of its
    /// pulses lasts 1.02 ms. Into 47 ohm it is 69 mA at the same duty, 49 mA RMS, over it.
    ///
    /// A slower PWM, such as a software PWM toggled with `delay`, counts each pulse longer than a
    /// few time constants as a held level: 100 mA for 50 ms reads 99.6 mA RMS. A shorter pulse
    /// counts by its share: 100 mA for 1 ms reads 31 mA RMS and does not warn, and the datasheet
    /// gives no pulse rating to hold it to. A capacitor that a pin charges through its stage, `R`
    /// ohm, takes `I0^2 * R * C / 2` of `i^2 * t` an edge. On the model's 25 ohm stage, 100 pF
    /// takes 0.2 A for a few nanoseconds, which reads well under 1 mA RMS, and a 1 uF load on a 490
    /// Hz PWM pin stays well under 40 mA. 10 uF and 47 uF on that pin go over, as such a load does
    /// on a real pin, since every edge charges it again. A pin that charges 10 uF once from 0 V
    /// stays under; 47 uF and 100 uF go over. A held load crosses at the times above: 69 mA from a
    /// pin into 47 ohm after 4.1 ms, five LEDs taking 44 mA from one pin after 18 ms, and a pin
    /// driving low on 5V, 200 mA, after 0.42 ms. Until then it is over now.
    ///
    /// The catalog's LEDs rate their DC forward current as a mean with a 1 ms time constant and
    /// their sheet's peak forward current as its peak, so a pulse train at that peak, 0.1 ms at
    /// 1/10 duty, stays quiet, a pulse over it warns, and a held current over the DC rating warns.
    /// The catalog's diodes rate their average forward current as a mean with a time constant that
    /// holds their sheet's surge under it, and that surge as the peak.
    ///
    /// The 9 V LED example puts about 0.55 A through an LED rated 0.03 A.
    ///
    /// A voltage source with `ratings.current` names its current, `#<part>.i`, over that rating.
    /// The host source inside each of the catalog's USB cables carries 0.5 A, the most a high-power
    /// USB 2.0 function draws (Table 7-7, `ICCHPF`), and holds its `current_limit` under a heavier
    /// load. A 2.5 ohm load from a Nano's 5V to its GND draws that much through the board's USB
    /// Schottky from a cable `usb` mated into the board's socket, so `#usb__host.i` is over, and so
    /// is `#nano__diode.i`, the Schottky's own 0.5 A average forward current.
    ///
    /// An `atmega328p` with `ratings.pin_current` names each port pin whose RMS reading is over it,
    /// such as `#u1.pin.PB1`. A pin's current is the current out of the pin into the circuit,
    /// through its output stage in the state the firmware drives, its pull-up and its leakage to
    /// both rails, as [netlist.md](netlist.md#atmega328p) stamps them. With
    /// `ratings.supply_current`, `#u1.pin.VCC` is the sum of every port pin's current drawn from
    /// `VCC`, and `#u1.pin.GND_8` the sum of every port pin's current into `GND_8`, which carries
    /// `GND_22` too. With `active_current`, the chip's own draw through its conductance from `VCC`
    /// to `GND_8` is in both sums, and while a reset holds the chip that is `reset_current`'s
    /// conductance when the part has one. A row is solved with the drive the firmware had in force
    /// until that step, so a pin that changes drive on a step is checked with its new drive from
    /// the next step on.
    ///
    /// The number is the model's. The stage is linear, 25 ohm from its rail, so a pin shorted to
    /// the other rail reads 200 mA at 5 V. A real driver saturates, and a short draws about half
    /// that. Both are far over the 40 mA rating, so the warning holds. The rating is the
    /// datasheet's absolute maximum, which [avr.md](avr.md#ratings) names. A pin held over it can
    /// be damaged.
    ///
    /// An `esp32s3` with `ratings.pin_current` names each GPIO with a net whose RMS reading is over
    /// it, such as `#u1.pin.GPIO21`, a pin's current worked out as an `atmega328p`'s is. With
    /// `ratings.supply_current`, `#u1.pin.VCC` and `#u1.pin.GND` are the sums, and with `draw` the
    /// chip's own draw is in both. The catalog chip's `pin_current` is the 40 mA `IOH` its sheet
    /// characterizes, with `"characterized": true`, since Table 5-1 gives no per-pin maximum. Its
    /// 16.5 ohm high stage shorted to `GND` through 1 ohm passes 189 mA.
    ///
    /// A Nano running a sketch that drives D9 high into 47 ohm to ground names
    /// `#nano__mcu.pin.PB1`, which carries 69 mA and crosses its 0.04 A rating 4.1 ms after the pin
    /// goes high.
    ///
    /// The time over runs through the last accepted step, which a chip's core can leave behind the
    /// session's time.
    ///
    /// Six pins each driving 120 ohm to ground carry 34.5 mA each, under the pin rating, and 207 mA
    /// together, so `#nano__mcu.pin.VCC` is over its 0.2 A.
    ///
    /// ### Over now
    ///
    /// A sustained rating can be far over for a while before its filter crosses: a load at `k`
    /// times a power rating takes `tau * ln(k / (k - 1))`. So a session and a run folder also list
    /// each such rating that is over now, as a `rating.current` or `rating.power` whose `data.now`
    /// is `true`. A rating is over now when the value of the last sample is over the rating, the
    /// average over the last 2.04 ms is over it too, and the filter has not crossed. A rating with
    /// a peak limit is never over now. Its sheet bounds a pulse by that limit and by the filter,
    /// whose time constant is fitted to the sheet's pulse, so a pulse the sheet allows stays quiet
    /// throughout and a pulse past the limit warns on it. A diode or zener power rating is never
    /// over now: its current peak warns at once past the surge, and the power filter warns when the
    /// heat crosses. An LED's power stays over now. A held overload still warns when the filter
    /// crosses. That average is the RMS for an RMS rating and the mean for a mean one. While the
    /// run is younger than 2.04 ms it runs from the first sample, and at the first sample it is
    /// that sample. At t = 0 the operating point is no sample, so a session that has accepted
    /// nothing since reads the step after it, which it has already solved.
    ///
    /// 2.04 ms is one period of the 490 Hz PWM. A PWM load whose RMS over a period is under its
    /// rating stays quiet, though each pulse is over it, and so does a switching edge that spends a
    /// few hundred nanoseconds over a power rating. A load held over the rating crosses that
    /// average within 2.04 ms, at once while the run is younger than that.
    ///
    /// `t_ps` is when the samples that have each been over, through the last, went over, found
    /// inside the step as above. `peak` is the filter's reading, still under the rating, and
    /// `peak_ps` the last sample. `sample` is that sample's value. `over_ps` is the time from
    /// `t_ps` to `peak_ps`. `held_ps` is how long that sample would have to hold for the filter to
    /// pass the rating. A session lists the rating's sustained warning when its filter crosses,
    /// beside the over-now warning it listed first. A run folder lists each rating over now at its
    /// last accepted step, so a run that stops before a held overload crosses still names it:
    /// `led-9v` run for 1 us lists `#led1.p` and `#r1.p` over now.
    ///
    /// A Nano with a button from 5V to 22 ohm to GND, pressed at 50 ms and read 1 ms later:
    ///
    /// ```text
    /// #r1.p is 0.989 W now, over its 0.25 W rating; it warns if held about 2000000000 ps
    /// ```
    ///
    /// The filter crosses 2.98 ms after the press. The step at 53 ms reads:
    ///
    /// ```text
    /// #r1.p averages 0.252 W with a 10.2 ms time constant while it is 0.989 W, over its 0.25 W rating
    /// ```
    RatingCurrent(Box<Excursion>),
    /// A rated power went over its limit.
    ///
    /// Refs is the rated quantity, `#<part>.p`. `t_ps` is the first time the rating's reading is
    /// over it, 0 for the operating point.
    ///
    /// A rating can be [over now](#over-now). `data` is the same as `rating.current`'s.
    ///
    /// A power rating is the heat the part can shed. Every kind that has one, a resistor, a diode,
    /// an LED, a zener, a bipolar transistor, a MOSFET and a linear regulator, is checked the same
    /// way: as a [sustained rating](#sustained-ratings), a mean with a 10.2 ms time constant unless
    /// its part names another basis. An operating point fills the filter with its value, so one
    /// over its rating warns at once. A switching edge that spends its rating for a few hundred
    /// nanoseconds stays under it. A load held at `k` times the rating crosses after `tau * ln(k /
    /// (k - 1))`, and is over now until then. A diode or zener power rating is never over now: its
    /// current peak warns at once past the surge, and the power filter warns when the heat crosses,
    /// as [over now](#over-now) says.
    ///
    /// The 9 V LED example is a steady overload. It reports `#led1.p` over its 0.075 W rating and
    /// `#r1.p` over its 0.25 W rating.
    RatingPower(Box<Excursion>),
    /// A pin's voltage left its rated window.
    ///
    /// Refs is the pin, `#<part>.pin.<pin>`. On a transistor or a relay's contact the pin it is
    /// over comes second, such as `#q1.pin.collector` and `#q1.pin.emitter`. `t_ps` is the first
    /// time the pin is outside its window, 0 for the operating point.
    ///
    /// A voltage window is checked on each accepted step: a pin past a rail conducts into its clamp
    /// at once. A pin is outside its window when its voltage, rounded to 3 significant digits, sits
    /// below the rounded floor or above the rounded ceiling. Equal is inside.
    ///
    /// `data` holds `high`, `low`, `over_ps`, `peak`, and `peak_ps`, unrounded. Each voltage is
    /// over the chip's ground pin, `GND_8` on an `atmega328p`. `peak` is the pin's voltage where it
    /// was farthest outside the window, and `peak_ps` is when. `low` and `high` are the window at
    /// that time, and either is `null` when the part rates none. `over_ps` is `null` for an
    /// operating point, which has no duration, and counts the time outside the window as
    /// `rating.current` counts the time over.
    ///
    /// An `atmega328p` with a `ratings` object checks every pin but its two ground pins. The floor
    /// is `ratings.rail_margin` below ground. The ceiling is `ratings.rail_margin` above the chip's
    /// own `VCC`, so it follows the supply. `VCC`'s ceiling is `ratings.supply_voltage`, and
    /// `PC6`'s is `ratings.reset_voltage` while it is `RESET`. A pin exactly on the edge is inside.
    /// Every chip signal pin has a protection diode from its ground (assumed 0.6 V and 1 ohm),
    /// which holds a pin pulled under ground near -0.6 V; a dip under ground warns once that diode
    /// has carried 10 nC in one go, or conducts at an operating point, as supply pins do. There is
    /// no clamp diode to the supply, so a pin above its ceiling draws no clamp current and holds
    /// what the circuit drives.
    ///
    /// A `bmp280` checks Table 3 the same way, and a `bme280` the same windows from its Table 5.
    /// `VDD` and `VDDIO` warn below -0.3 V or above 4.25 V over `GND`. `CSB`, `SDI`, `SCK` and
    /// `SDO` warn below -0.3 V or above `VDDIO` + 0.3 V. A pin exactly on the edge is inside. The
    /// part keeps answering past either edge. There is no clamp diode to the supply, so a pin above
    /// its ceiling draws no clamp current.
    ///
    /// A `qmi8658` checks its sheet's Table 5 the same way. `VDD` and `VDDIO` warn below -0.3 V or
    /// above 3.6 V over `GND`, and every other pin below -0.3 V or above `VDDIO` + 0.3 V.
    ///
    /// An `axp2101` checks `VBUS` from `ratings.below_ground` below `GND` to `ratings.vbus_voltage`
    /// above it, and every other pin up to `ratings.pin_voltage`.
    ///
    /// An `mpu6050` checks PS-MPU-6000A-00 §6.9 the same way. `VDD` warns below -0.5 V or above 6 V
    /// over `GND`. `VLOGIC`, `SCL`, `SDA` and `AD0` warn below -0.5 V or above `VDD` + 0.5 V, so a
    /// bus pulled up while the part is unpowered warns. A pin exactly on the edge is inside, and
    /// the part keeps answering past either edge.
    ///
    /// An `hc595` checks `SER`, `SRCLK`, `RCLK`, `SRCLR` and `OE` against `ratings.input_margin`,
    /// and `QA` to `QH` and `QHp` against `ratings.output_margin`. The floor is that margin below
    /// the chip's ground and the ceiling is that margin above its `VCC`. A pin exactly on the edge
    /// is inside, and the part keeps shifting. There is no clamp diode to the supply, so a pin
    /// above its ceiling draws no clamp current. Section 6.1 of SCLS041J limits that current, IIK
    /// on an input and IOK on an output, to ±20 mA.
    ///
    /// An `ahct125` checks every pin but `GND`. The floor is `ratings.rail_margin` below the
    /// chip's ground. `VCC`'s ceiling is `ratings.supply_voltage`, each `An` and `OEn`'s is
    /// `ratings.input_voltage` over ground whatever `VCC` is, so a 5 V input on an unpowered part
    /// is inside, and each `Yn`'s is `ratings.rail_margin` above `VCC`. A pin exactly on the edge
    /// is inside, and the part keeps buffering. There is no clamp diode to the supply, so a pin
    /// above its ceiling draws no clamp current. Section 5.1 of SCLS264R limits that current, IIK
    /// below ground on an input and IOK on an output, to 20 mA.
    ///
    /// A `linear_regulator`'s `ratings.input_voltage` is the ceiling on `#<part>.pin.in` over its
    /// `gnd`, and an op-amp's `ratings.supply_voltage` the ceiling on `#<part>.pin.vcc`, as
    /// [netlist.md](netlist.md) says. An LM7805 on 40 V is outside its 35 V ceiling.
    ///
    /// A Nano with a 9 V source through 1 kohm on A0 reads, at the operating point:
    ///
    /// ```text
    /// #nano__mcu.pin.PC0 reaches 9 V over the chip's ground, outside its -0.5 V to 5.5 V rating
    /// ```
    ///
    /// An `op_amp` checks `in_p` and `in_n` over its `gnd` pin, which the message calls the chip's
    /// ground. `ratings.input_below_gnd` and `ratings.input_voltage` are the floor and the ceiling
    /// of each input. A positive `input_headroom` also gives the inputs a range, whose top is
    /// `V(vcc) - input_headroom`. Above it the part's sheet does not define the output, and nothing
    /// is damaged. With `inputs_in_range` at `both`, the default, each input over the top warns.
    /// At `one`, an input over the top is sound while the other is inside, so only the two at once
    /// warn, with the voltage of the lower one. A warning of the range has `"input_range": true` in
    /// its `data`, and one pin can warn of its floor too, each with its own time. The differential
    /// stage does not change, so the output is still the comparison. An input exactly on the top is
    /// inside. Zero rates no ceiling.
    ///
    /// An LM358 comparator on a 5 V supply, `input_headroom` 1.5 V, with `in_p` at 4 V and `in_n`
    /// at 3.9 V, reads:
    ///
    /// ```text
    /// #u1.pin.in_p and #u1.pin.in_n both reach 3.9 V over the chip's ground, above their 3.5 V input range, where the output is undefined
    /// ```
    ///
    /// A resistor with `ratings.voltage` as `{ "min", "max" }` uses the same code on `#<part>.v`.
    /// The window is that operating voltage. The warning names the peak of a drive that leaves a
    /// level under 0.2 V, not a pin over the chip's ground, for example:
    ///
    /// ```text
    /// #bz.v peaks at 0.692 V, outside its 3 V to 5 V operating voltage
    /// ```
    ///
    /// A peak inside the window is quiet. A part that never leaves the low level, including DC, is
    /// quiet. The part still conducts. The time counts from the start of the first pulse outside
    /// the window to the end of the last, with each gap under 17 ms between them, and stops once
    /// the part rests longer than that. A pulse starts and ends where `|v|` crosses 0.2 V inside
    /// its step, so a long solver step into the rest after it adds nothing. A drive past the top of
    /// the window starts where it crossed it, and one under the bottom where its pulse ended.
    ///
    /// A resistor with a single-value `ratings.voltage` checks `#<part>.v` against `-limit` to
    /// `+limit` on every accepted step.
    ///
    /// A `dc_motor` with `ratings.voltage` checks `#<part>.v` against `-limit` to `+limit` on every
    /// accepted step. The limit is the top of the sheet's operating range, not a maximum, and the
    /// warning names it an operating voltage.
    ///
    /// A capacitor with `ratings.reverse_voltage` uses the same code on pin `a`. The floor is that
    /// rating below pin `b`, and there is no ceiling. The message calls pin `b` the chip's ground.
    /// A capacitor with no `ratings` object, or with `reverse_voltage` null, is not checked. A
    /// forward voltage is not checked. A voltage exactly on the floor is inside. A reverse rating
    /// of 0 warns on any reverse voltage, and 0 V is inside.
    ///
    /// An `analog_temp_sensor` checks `vs` over `gnd` using the same code. When
    /// `ratings.supply_max` is set, a supply above it (up to `ratings.supply_voltage`, when set)
    /// warns, naming the maximum operating supply. When `ratings.supply_voltage` is set, exceeding
    /// it warns as a ceiling. A supply below `ratings.supply_min` is
    /// [`rating.supply_low`](#ratingsupply_low). A `ds18b20` checks `VDD` over `GND` the same way,
    /// as `#<part>.pin.VDD` against `ratings.supply_max`, and checks `VDD` and `DQ` against the
    /// window from `ratings.pin_margin` below `GND` to `ratings.supply_voltage` above it. An
    /// `hc_sr501` checks `VCC` over `GND` against `ratings.supply_max` the same way, as
    /// `#<part>.pin.VCC`. An `ahct125` checks `VCC` over `GND` against `ratings.supply_max` the
    /// same way, as `#<part>.pin.VCC`, up to `ratings.supply_voltage`, and so does an
    /// `atmega328p`.
    ///
    /// A supply between `ratings.supply_max` and a `ratings.supply_voltage` the part also rates is
    /// outside the guarantee and damages nothing, so that warning is in the `margin` group, with
    /// `"operating_supply": true` in its `data`. Without `ratings.supply_voltage` nothing says
    /// where damage starts, and it stays a build problem. A `linear_regulator`'s `ratings.input_max`
    /// and `ratings.input_voltage` are the same two limits on `#<part>.pin.in`.
    ///
    /// A module's own supply is the output of a regulator inside it, which takes no current back.
    /// Pull-up resistors to a higher voltage, such as an Uno's own on a sleeping 3.3 V display, can
    /// lift it past its maximum. While nothing else feeds it, the warning is in the `margin` group,
    /// with `"pulled_up": true` in its `data`, and so is one on a pin that only that supply feeds. A
    /// pull-up is a chip's own or a resistor of 1 kohm or more to a supply. A supply or a pin that
    /// drives high on the same line, a smaller resistor, a part that is no resistor, such as an LED,
    /// a diode, a transistor or a switch, and a pin that something else feeds keep it a build
    /// problem.
    ///
    /// A supply pin below its ground is [`rating.supply_reversed`](#ratingsupply_reversed), and its
    /// `low` here is that floor.
    ///
    /// A `linear_regulator` with `ratings.reverse_voltage` checks `out` over `in` while a source
    /// feeds `out` past the regulator, through resistors under 1 kohm and through contacts and
    /// transistors that are on. A supply on a board's 3.3 V pin with nothing on its 5 V does. One
    /// behind an open button does not. It warns after 1 ms, so a dip of the input stays quiet.
    ///
    /// A transistor rates each pair of its pins. A bipolar transistor has
    /// `ratings.collector_emitter_voltage`, `ratings.collector_base_voltage` and
    /// `ratings.emitter_base_voltage`, and a MOSFET `ratings.drain_source_voltage`,
    /// `ratings.gate_source_voltage` and `ratings.drain_gate_voltage`. Each limit is the voltage
    /// the pair blocks, so an `npn`'s collector warns above it and a `pnp`'s below its negative,
    /// and a gate warns on both sides. One accepted step past it counts, so the kick of a coil with
    /// no diode warns. An emitter's junction breaks down 1 V past its limit. No other pair
    /// conducts breakdown current, so `peak` is higher there than a real transistor lets it go, and
    /// once a transistor's collector or drain is past its limit, its other pairs do not warn.
    ///
    /// A relay's open contact warns when it holds more than `ratings.contact_voltage` for 1 ms, on
    /// `no` or `nc` over `com`, and a changeover switch's when it holds more than `ratings.voltage`
    /// for 1 ms, on `a` or `b` over `com`. A shorter kick as a contact opens on a coil is an arc on a real
    /// contact, which the model does not have.
    RatingVoltage(Box<VoltageExcursion>),
    /// A chip's supply pin dropped between unpowered and its datasheet minimum.
    ///
    /// Refs is the chip's supply pin, `#<part>.pin.<pin>`. `t_ps` is the first time the supply pin
    /// sat between the unpowered floor and its datasheet minimum, 0 for the operating point.
    /// Entering and leaving that band are found inside their steps, as
    /// [`rating.current`](#ratingcurrent) finds a crossing.
    ///
    /// All warning episodes for one supply pin merge into one warning per run, naming the level the
    /// rail held continuously for at least 1 us most recently while above the unpowered floor and
    /// below the minimum (or the episode's upper bound when no warning episode lasted 1 us, or the
    /// operating-point voltage).
    ///
    /// `data` holds `limit`, `over_ps`, `peak_ps`, and `voltage`, unrounded, plus `clock_hz` when
    /// the minimum depends on the clock frequency. `limit` is the part's declared
    /// `ratings.supply_min` (or `ratings.io_supply_min` on the `VDDIO` of a `bmp280`, a `bme280` or a
    /// `qmi8658` and `mpu6050`'s `VLOGIC`, or the safe-operating-area minimum at `clock_hz` on
    /// `atmega328p`).
    /// `voltage` is `V(pin) - V(ground)` at `peak_ps`, the supply voltage the rail held
    /// continuously for at least 1 us most recently while strictly above the unpowered floor and
    /// below the minimum (for an operating point or when no warning episode lasted 1 us, the
    /// operating-point sample or the episode's upper bound), so nanosecond single-clock dips inside
    /// a longer low-supply episode do not replace the voltage the rail held. The rail runs straight
    /// between two accepted steps, and from and to the voltage it had where it crossed into and out
    /// of the band, so `voltage` and `peak_ps` can fall between steps and do not depend on them.
    /// `over_ps` is `null`
    /// for an operating point, and sums the time spent below the minimum across warning episodes in
    /// the run.
    ///
    /// A supply voltage at or below 0.1 V over the chip's ground is treated as unpowered (switched
    /// off or disconnected) and stays silent, and a supply at or above the minimum (once both
    /// voltages are rounded to 3 significant digits) stays silent. A clean passage through the band
    /// from off to in range or from in range to off is a normal power cycle and stays silent; a sag
    /// that leaves and returns above the minimum, a visit that enters from off and falls back to
    /// off without reaching the minimum, or a rail in the band when the run starts or ends warns
    /// `rating.supply_low` while the part keeps running as its model already behaves. A part that
    /// starts only from a supply level starts at every supply that stays silent here over 0.1 V.
    RatingSupplyLow(SupplyExcursion),
    /// A supply pin sat below its ground, as it does when the two are swapped.
    ///
    /// Refs is the supply pin, `#<part>.pin.<pin>`. It is a chip's, an op-amp's `vcc`, a temperature
    /// sensor's `vs` or a linear regulator's `in`. A module with none of these, such as a relay
    /// module, is judged by its own supply pin, as `#relay.pin.VCC`, when a diode, an LED or a
    /// transistor in it works one way round only. `t_ps` is the first time the pin is below its
    /// floor, 0 for the operating point.
    ///
    /// The floor is the lowest voltage the part rates on that pin, and -0.3 V over its ground when
    /// the part rates none. It is checked on each accepted step, as
    /// [`rating.voltage`](#ratingvoltage) checks a pin. A supply between the floor and 0.1 V is
    /// off, and does not warn. A part whose supply and ground share a net has no supply here.
    ///
    /// Each chip but one behind a series diode has a diode from its ground to its supply, part of
    /// its protection, which holds a supply pulled under its ground near -0.6 V. It takes a short
    /// dip without harm, such as the one a transistor's own charge gives a module's supply as it
    /// switches off. So a reversal warns once that diode has carried 10 nC in one go, or conducts at
    /// an operating point, the one a run starts from too. No sheet of a catalog part gives the
    /// diode's figures, so orbe assumes 0.6 V, 1 ohm and 10 nC. A module with no chip counts the
    /// charge that comes back out of its supply pin against the same 10 nC, or warns at an
    /// operating point or once its supply is more than 2.5 V under its ground. An `hc_sr501` has
    /// the series diode, and its supply warns once it is more than 2.5 V under its ground, a
    /// figure orbe assumes too.
    ///
    /// A chip whose two supply wires are swapped has every signal under its ground pin, so this one
    /// warning stands for the rest. It covers the other supply pins of the same chip and of the
    /// chips behind the same input of its scene part, so a module's regulator input stands for the
    /// chip behind it, and a ring of LEDs gives one warning. It covers a
    /// [`rating.voltage`](#ratingvoltage) under the ground of such a chip, or across a capacitor on
    /// that supply, and between two pins of a transistor there that are no further apart than the
    /// reversal. It covers a pin only when every reading outside its window fell while the supply
    /// was more than 0.1 V under its ground, however often that happened. A dip that harms nothing
    /// covers its pins the same way, as long as none goes further past the supply in that dip than
    /// its part lets it sit past its ground. A pin rated to -0.5 V may read -1.1 V while its supply
    /// dips to -0.6 V. A pin over its ceiling, a chip on another supply, a coil's kick and a pin
    /// that is outside at any other time each give their own warning.
    ///
    /// `data` holds `blocked`, `low`, `over_ps`, `peak_ps`, `rated` and `voltage`, unrounded. `low`
    /// is the floor, `rated` whether the part rates it, and `voltage` the lowest voltage the pin reached, at `peak_ps`. `blocked` is true for a
    /// module with a diode in series with its supply pin, an `hc_sr501`. No current passes there,
    /// so the message says the part does not work.
    RatingSupplyReversed(ReversedExcursion),
    /// A linear regulator was held at its current limit and its output sagged.
    ///
    /// Refs is the regulator's output pin, `#<part>.pin.out`. `t_ps` is the first time the
    /// regulator was held at its current limit, 0 for the operating point. Reaching the limit and
    /// leaving it are found inside their steps, as [`rating.current`](#ratingcurrent) finds a
    /// crossing, and `over_ps` runs between them.
    ///
    /// `data` holds `current`, `limit`, `over_ps`, `peak_ps`, `target`, and `voltage`, unrounded.
    /// `limit` is the part's `current_limit`. `target` is its `output_voltage`. `voltage` is
    /// `V(out) - V(gnd)` at `peak_ps`, the lowest output voltage that stayed at or below that level
    /// continuously for at least 1 us while the regulator was clamped once the warning triggered
    /// (for an operating point, the operating-point voltage), so picosecond-to-nanosecond switching
    /// spikes never count, and `current` is the pass current delivered there. `over_ps` is `null`
    /// for an operating point and sums the time spent clamped across the run, merged into one
    /// warning per regulator.
    ///
    /// A regulator is clamped on a sample when its unregulated target `vo_min` is positive and the
    /// current-limit term `Rlim * d * sp((i - Ilim) / d)` subtracts at least 0.5% of
    /// `output_voltage` (about 99.7% of `current_limit` and above, so a load under the limit and a
    /// regulator merely in dropout stay quiet). An operating point warns at once. In a transient, a
    /// load that pulls an already-up rail down by at least 0.5% of `output_voltage` warns once the
    /// pull-down holds continuously for at least 1 us; shorter spikes, such as
    /// picosecond-to-nanosecond MOSFET gate-drain feedthrough on a turn-off edge under the limit,
    /// stay quiet because a real regulator's limit loop and output capacitor respond on microsecond
    /// timescales, while microsecond brownouts and PWM overloads still warn. While a clamped output
    /// starting below target keeps closing its remaining gap `drop = vo_min - vo` at a rate of at
    /// least `0.5 * drop` per second (checked over at least 500 us), such as an output capacitor
    /// charging at power-on alongside a load up to the limit, it stays quiet until it reaches
    /// regulation; because `drop` must decay at least exponentially from `vo_min` to `0.5% *
    /// output_voltage`, any real overload that does not reach regulation warns once it stalls below
    /// target, after 500 us with no capacitor, within a few `R * C` time constants with one, and in
    /// at most `ln(200) / 0.5` (~10.6 s) in any case.
    RegulatorCurrentLimit(CurrentLimitExcursion),
    /// The world's temperature left a part's operating temperature range.
    ///
    /// Refs is the part, `#<part>`. `t_ps` is when the world's temperature first left the part's
    /// operating range, 0 when it starts outside it.
    ///
    /// `data` holds `high`, `low`, `over_ps`, `peak` and `peak_ps`, unrounded. `low` and `high` are
    /// the part's `ratings.temperature`. `peak` is the level farthest outside the range, and
    /// `peak_ps` when the world reached it. `over_ps` is `null` for an operating point and sums the
    /// time outside through the last accepted step, every visit merged into one warning per part.
    /// `over_ratings` sums it through its probe, so a live session's `get` counts the time up
    /// to `now`.
    ///
    /// The world's temperature is a schedule of levels, so the check reads the schedule, not a row:
    /// the level at t = 0 holds from 0, each change holds from its time, and a change at or after
    /// the last accepted step is not reached. A level is outside when, rounded to 3 significant
    /// digits, it sits below the rounded `min` or above the rounded `max`. An end is inside. The
    /// part keeps running, and reads what its model reads there.
    ///
    /// An operating range applies to a part that is operating, so only the time the part is powered
    /// counts. A part is powered while each of its supply pins, a `dht22`'s `VCC` and the `VDD` and
    /// `VDDIO` of a `bmp280` or `bme280`, sits above 0.1 V over its `GND`, the floor
    /// `rating.supply_low` treats as off. Each accepted step's supply holds until the next step,
    /// and the operating point's from t = 0. After a restart at an edge the next step's holds back
    /// to the edge, as a filter's sample does. A supply that crosses 0.1 V inside a step while the
    /// world is outside the range counts from or to the picosecond it crossed, found as
    /// [`rating.current`](#ratingcurrent) finds a crossing. A part that is never powered never
    /// warns, whatever the world's temperature.
    ///
    /// A `dht22`, a `bmp280` and a `bme280` carry the range, as [netlist.md](netlist.md#ratings)
    /// says. The catalog's DHT22 is -40 to 80 degC and its BMP280 and BME280 -40 to 85 degC. Both
    /// minimums are the world's own floor, so only the maximum can be passed there. A DHT22 in a
    /// 110 degC world reads, after 2 s:
    ///
    /// ```text
    /// #dht__sensor sits at 110 degC, outside its -40 degC to 80 degC operating temperature for 2000000000000 ps
    /// ```
    RatingTemperature(TemperatureExcursion),
    /// A capacitor placed in the scene starts the run charged, so what it draws as a supply
    /// charges it from empty is not in the run.
    ///
    /// Refs are the capacitor. `t_ps` is null, because the start holds for the whole run.
    ///
    /// `data` holds `volts`, what it starts at, and `farads`, its capacitance. A run starts with
    /// each capacitor that has no `initial` charged to where the supplies leave it. A real one
    /// starts empty, and one of more than 47 uF takes a surge that can pull a supply down or
    /// restart a board. This names each such capacitor that is not inside a board or a module and
    /// that a source charges round a loop whose steps, before the capacitor and after it, are less
    /// than 100 ohm each. With `"initial": "0V"` it starts empty, the run charges it, and this does
    /// not warn.
    ///
    /// A capacitor that only an open contact's or an off transistor's leakage would charge starts
    /// empty on its own, so the surge when the contact closes is in the run. The check asks the
    /// operating point again with open contacts passing nothing and 1 nS across each capacitor. One
    /// that keeps less than a tenth of its voltage there starts at 0 V. With that one empty, leakage
    /// may charge the next one in series with it, so the check goes on until it finds no more.
    CapacitorPowerOnSurge { part: Ref, farads: f64, volts: f64 },
    /// An HTTP request got 404 or 405, which no route matched, or 400, 408, 417 or 501, which the
    /// router refused before a route could answer. Once per method, host and path.
    ///
    /// No refs. `t_ps` is the time of the first request for that method, host and path.
    ///
    /// `rule` is `unmatched_route` for a `status` of 404 or 405, and `refused_request` for 400,
    /// 408, 417 or 501.
    ///
    /// A request the router answers with 404 or 405 breaks `unmatched_route`. A request the router
    /// refuses before any route answers it breaks `refused_request`. That is 400 for a malformed
    /// head or a body cut short, 408 for one not finished within 60 s, 417 for an `Expect` other
    /// than `100-continue`, and 501 for a `Transfer-Encoding`, such as a chunked body. Its method,
    /// host and path are those read before the refusal, and each is empty when it was not. A
    /// connection that sent no byte before its 408 made no request, so it makes no row and does not
    /// warn. The same method, host and path warns once, at that first row's time, however many
    /// times it is requested again. A different path warns again, and so does a different method on
    /// the same path. A 405 is unmatched the same way a 404 is. A request that gets any other
    /// status does not warn.
    NetworkHttp {
        at: Time,
        method: String,
        host: String,
        path: String,
        status: u16,
    },
    /// A station sent a TLS alert. Once per host.
    ///
    /// No refs. `t_ps` is the time of the first alert that client sent for that host.
    ///
    /// `rule` is `client_alert`.
    ///
    /// A TLS alert the station sends on the router's HTTPS port breaks the rule. One host warns
    /// once, at that first row's time. A second host warns on its own. An alert the router sends
    /// does not warn. A `close_notify` makes no row and no warning.
    NetworkTls { at: Time, host: String },
    /// A station looked up a name the network's DNS does not answer and got NXDOMAIN. Once
    /// per name. `part` is the chip whose MAC the station is, when one chip has it.
    ///
    /// Refs hold the chip whose station asked, when one chip has that station's MAC, and are empty
    /// otherwise. `t_ps` is the time of the first lookup of that name.
    ///
    /// `data` holds `name`, `part` and `rule`. `rule` is `unknown_name`. `part` is the ref, or
    /// `null`.
    ///
    /// A lookup the router answers with NXDOMAIN breaks the rule. The router answers the common
    /// public time server names, each name in `hosts` and the `mqtt` host, as
    /// [netlist.md](netlist.md#network) says. One name warns once, at that first row's time,
    /// whichever station asks. A second name warns on its own.
    NetworkDns {
        at: Time,
        part: Option<Ref>,
        name: String,
    },
    /// A station or the access point gave up the WPA2 handshake with reason 15, because no
    /// answer of the station's carried a MIC under the network's passphrase. Once per station.
    ///
    /// Refs hold the chip whose station failed, when one chip has that station's MAC, and are empty
    /// otherwise. `t_ps` is the time the station or the access point gave up.
    ///
    /// `data` holds `part` and `rule`. `rule` is `password`. `part` is the ref, or `null`.
    ///
    /// The rule is broken when a station leaves, or the access point drops it, with reason 15, a
    /// 4-way handshake timeout. The access point ignores each answer whose MIC is not under the
    /// network's `passphrase`, which is what a wrong password sends, so the station stops waiting
    /// for message 3 and leaves, as an ESP32 does, or the access point gives up first. One station
    /// warns once. An open network never breaks the rule.
    NetworkJoin { at: Time, part: Option<Ref> },
    /// A station sent to an address no host on the network answers, which the router drops, since
    /// it forwards nothing. Once per address. `part` is the chip whose MAC the station is, when one
    /// chip has it.
    ///
    /// Refs hold the chip whose station sent, when one chip has that station's MAC, and are empty
    /// otherwise. `t_ps` is the time of the first packet for that address.
    ///
    /// `data` holds `ip`, `part` and `rule`. `rule` is `unreachable`. `part` is the ref, or `null`.
    ///
    /// An `unreachable` row breaks the rule. It is an IPv4 packet for an address other than the
    /// router's, or an ARP request for one, which no host answers since the router is the only one.
    /// Multicast, broadcast and a packet from 0.0.0.0 do not. One address warns once, at that first
    /// row's time, whichever station sends. A second address warns on its own.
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

/// A line whose edge is too slow for its clock, as `net.slow_edge` reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct SlowEdge {
    pub net: Ref,
    pub at: Time,
    /// Second, the edge's time as `rule` measures it.
    pub seconds: f64,
    /// Second, the longest `rule` allows.
    pub limit: f64,
    /// What sets the limit.
    pub rule: crate::edges::EdgeRule,
    pub ohms: f64,
    pub farads: f64,
    /// Farad of `farads` that the scene's wiring adds.
    pub wiring: f64,
}

/// A logic input held between its guaranteed `VIL` and `VIH`, as `chip.input_level` reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct InputLevel {
    pub pin: Ref,
    pub at: Time,
    /// Volt over the chip's ground.
    pub volts: f64,
    pub kind: InputKind,
    /// On a line that was too slow, whether the supply of the pin that drives it keeps it at or
    /// under `high` however fast it is. `false` for a level that held.
    pub under_high: bool,
    /// The guaranteed `VIL`, in volts there.
    pub low: f64,
    /// The guaranteed `VIH`, in volts there.
    pub high: f64,
    /// Where the typical part reads low, at or below, in volts there.
    pub fall: f64,
    /// Where the typical part reads high, above, in volts there.
    pub rise: f64,
}

/// What [`InputLevel::volts`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    /// A level that held.
    Held,
    /// The highest a train of pulses rose to.
    Train,
    /// Where a line that a clock paces was when its clock moved on, too low for the high it was
    /// driven to.
    Rise,
    /// The same, too high for the low it was driven to.
    Fall,
}

impl InputLevel {
    /// What the typical part reads at `volts`: `high` past `rise`, `low` at or below `fall`,
    /// and between them `unchanged`, the level it read before.
    pub fn reads(&self) -> &'static str {
        if self.volts > self.rise {
            "high"
        } else if self.volts <= self.fall {
            "low"
        } else {
            "unchanged"
        }
    }
}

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
    /// What the peak does to a `voltage_source` with a `current_limit`, such as a USB port. The
    /// message then says it. `None` for any other quantity.
    pub supply: Option<SupplyLoad>,
}

/// What a current over its rating does to the supply it is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupplyLoad {
    /// It gives all it can, and its voltage falls.
    AtLimit,
    /// It still holds its voltage.
    Holds,
    /// Another supply drives the current into it.
    PushedBack,
}

impl SupplyLoad {
    const ALL: [SupplyLoad; 3] = [Self::AtLimit, Self::Holds, Self::PushedBack];

    /// Its text in `data.supply`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AtLimit => "at_limit",
            Self::Holds => "holds",
            Self::PushedBack => "pushed_back",
        }
    }

    pub fn parse(text: &str) -> Option<SupplyLoad> {
        Self::ALL.into_iter().find(|load| load.as_str() == text)
    }

    /// What a rating message ends with.
    pub fn advice(self) -> &'static str {
        match self {
            Self::AtLimit => {
                "; the supply cannot give this circuit enough. If the wiring is right, power the heavy loads from a supply of their own and join the grounds"
            }
            Self::Holds => "; this port still holds its voltage, but others may switch off",
            Self::PushedBack => {
                "; another supply pushes this current back into the port. Use one supply at a time"
            }
        }
    }
}

/// One pin outside its rated voltage window, merged over the whole run. Volts are over the
/// chip's ground pin, or over `over`.
#[derive(Clone, Debug, PartialEq)]
pub struct VoltageExcursion {
    /// `#<part>.pin.<pin>`.
    pub pin: Ref,
    /// The pin the voltage is over, on a transistor or an open relay contact. `None` for a chip's
    /// ground pin and for a voltage across a part.
    pub over: Option<Ref>,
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
    /// What the sheet calls the limit the peak is past.
    pub limit: VoltageLimit,
}

/// What a sheet calls a voltage limit, which decides how the warning names it.
#[derive(Clone, Debug, PartialEq)]
pub enum VoltageLimit {
    /// An absolute maximum, past which the part may be damaged.
    Rated,
    /// The part's operating window. The peak is the drive across the part, or a supply.
    Operating,
    /// The top of a supply's operating range, under the absolute maximum the part also rates.
    OperatingSupply,
    /// An absolute maximum on a module's own supply, or on a pin that follows it, that only
    /// pull-up resistors lift the pin past.
    PulledUp,
    /// The top of an op-amp's input range, where the sheet does not define the output.
    InputRange {
        /// The other input, when the output holds while one input is in range. Both are then
        /// past the top, and the peak is the lower one's voltage.
        with: Option<Ref>,
    },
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

/// One supply pin under its ground, merged over the whole run. Volts are over the chip's ground
/// pin.
#[derive(Clone, Debug, PartialEq)]
pub struct ReversedExcursion {
    /// `#<part>.pin.<pin>`.
    pub pin: Ref,
    /// The lowest voltage the pin may take, in V, below 0.
    pub floor: f64,
    /// The part rates `floor`. Otherwise it is orbe's own, for a part that rates none.
    pub rated: bool,
    /// The pin's lowest voltage, in V.
    pub voltage: f64,
    pub peak_at: Time,
    /// First sample below the floor.
    pub first: Time,
    /// Total time below the floor. `None` for an operating point, which has no duration.
    pub over_ps: Option<u64>,
    /// The part has a diode in series with its supply pin, so nothing passes and it stays off.
    pub blocked: bool,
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

/// How a pin acted on a net nothing drove.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndrivenRule {
    /// A MOSFET's gate.
    Gate,
    /// The gate of a MOSFET that carries little, or that a capacitor holds.
    GateLightLoad,
    /// A data pin its chip clocked in.
    ClockedInput,
    /// An analog pin the firmware measured.
    AnalogRead,
    /// The `AREF` pin the firmware measured against.
    AnalogReference,
    /// An analog input of a converter measured while converting that channel.
    AnalogInput,
}

impl UndrivenRule {
    pub const ALL: [UndrivenRule; 6] = [
        UndrivenRule::Gate,
        UndrivenRule::GateLightLoad,
        UndrivenRule::ClockedInput,
        UndrivenRule::AnalogRead,
        UndrivenRule::AnalogReference,
        UndrivenRule::AnalogInput,
    ];

    pub fn name(self) -> &'static str {
        match self {
            UndrivenRule::Gate => "gate",
            UndrivenRule::GateLightLoad => "gate_light_load",
            UndrivenRule::ClockedInput => "clocked_input",
            UndrivenRule::AnalogRead => "analog_read",
            UndrivenRule::AnalogReference => "analog_reference",
            UndrivenRule::AnalogInput => "analog_input",
        }
    }

    pub fn group(self) -> Group {
        match self {
            UndrivenRule::Gate
            | UndrivenRule::ClockedInput
            | UndrivenRule::AnalogReference
            | UndrivenRule::AnalogInput => Group::BuildProblem,
            UndrivenRule::GateLightLoad | UndrivenRule::AnalogRead => Group::Margin,
        }
    }
}

/// One pin that acted on a net nothing drove.
#[derive(Clone, Debug, PartialEq)]
pub struct UndrivenNet {
    pub rule: UndrivenRule,
    /// `#<part>.pin.<pin>`.
    pub pin: Ref,
    pub net: Ref,
    /// When nothing first drove a gate's net, or when the pin was first read.
    pub at: Time,
    /// How long nothing had driven the net.
    pub over_ps: u64,
    /// The net's level over ground.
    pub volts: f64,
    /// The most a gate's transistor carried in the run, in A.
    pub amps: Option<f64>,
    /// The pin that clocked the level in.
    pub clock: Option<Ref>,
}

impl Diagnostic {
    /// Whether it says a message's level is past what an input's rating takes.
    pub(crate) fn is_past_a_link_rating(&self) -> bool {
        matches!(self, Diagnostic::ChipLinkLevels(levels)
            if matches!(levels.limit, LinkLimit::Max | LinkLimit::Min))
    }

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
            Diagnostic::ChipUnmodeledFeature { .. } => "chip.unmodeled_feature",
            Diagnostic::ChipSupplyLow { .. } => "chip.supply_low",
            Diagnostic::ChipGlassSettings { .. } => "chip.glass_settings",
            Diagnostic::ChipInputLevel(_) => "chip.input_level",
            Diagnostic::NetSlowEdge(_) => "net.slow_edge",
            Diagnostic::NetUndriven(_) => "net.undriven",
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
            Diagnostic::ChipCrashed { .. } => "chip.crashed",
            Diagnostic::ChipStackOverflow { .. } => "chip.stack_overflow",
            Diagnostic::ChipDataOverwritten { .. } => "chip.data_overwritten",
            Diagnostic::ChipFaultRestart { .. } => "chip.fault_restart",
            Diagnostic::ChipStrap { .. } => "chip.strap",
            Diagnostic::ChipFlashPin { .. } => "chip.flash_pin",
            Diagnostic::ChipUnmappedLoad { .. } => "chip.unmapped_load",
            Diagnostic::ChipPsramPastEnd { .. } => "chip.psram_past_end",
            Diagnostic::ChipUnmodeledRegister { .. } => "chip.unmodeled_register",
            Diagnostic::TraceTooLarge { .. } => "trace.too_large",
            Diagnostic::TraceRowInterpolated { .. } => "trace.row_interpolated",
            Diagnostic::RatingCurrent(_) => "rating.current",
            Diagnostic::RatingPower(_) => "rating.power",
            Diagnostic::RatingVoltage(_) => "rating.voltage",
            Diagnostic::RatingSupplyLow(_) => "rating.supply_low",
            Diagnostic::RatingSupplyReversed(_) => "rating.supply_reversed",
            Diagnostic::RegulatorCurrentLimit(_) => "regulator.current_limit",
            Diagnostic::RatingTemperature(_) => "rating.temperature",
            Diagnostic::CapacitorPowerOnSurge { .. } => "capacitor.power_on_surge",
            Diagnostic::NetworkHttp { .. } => "network.http",
            Diagnostic::NetworkTls { .. } => "network.tls",
            Diagnostic::NetworkDns { .. } => "network.dns",
            Diagnostic::NetworkJoin { .. } => "network.join",
            Diagnostic::NetworkUnreachable { .. } => "network.unreachable",
        }
    }

    /// The code's group, from [`GROUPS`], or its rule's own.
    pub fn group(&self) -> Group {
        if self.operating_supply() || self.pulled_up() {
            return Group::Margin;
        }
        Group::of_rule(self.code(), self.rule()).expect("GROUPS names every engine code")
    }

    /// How the firmware crashed, for `chip.crashed`, whose kinds are listed one by one.
    pub fn crash(&self) -> Option<&'static str> {
        match self {
            Diagnostic::ChipCrashed { kind, .. } => Some(kind.name()),
            _ => None,
        }
    }

    /// The rule of its code this warning broke, one of [`rules`] its code has. `None` for a code
    /// with no rules.
    pub fn rule(&self) -> Option<&'static str> {
        match self {
            Diagnostic::ChipProtocol { rule, .. } => Some(rule.name()),
            Diagnostic::NetSlowEdge(edge) => Some(edge.rule.key()),
            Diagnostic::NetUndriven(undriven) => Some(undriven.rule.name()),
            _ => None,
        }
    }

    pub fn severity(&self) -> Severity {
        match self {
            Diagnostic::NetFloating { .. }
            | Diagnostic::NoSupply { .. }
            | Diagnostic::ChipProtocol { .. }
            | Diagnostic::ChipUnmodeledFeature { .. }
            | Diagnostic::ChipSupplyLow { .. }
            | Diagnostic::ChipGlassSettings { .. }
            | Diagnostic::ChipInputLevel(_)
            | Diagnostic::NetSlowEdge(_)
            | Diagnostic::NetUndriven(_)
            | Diagnostic::CapacitorPowerOnSurge { .. }
            | Diagnostic::ChipLinkMiswired { .. }
            | Diagnostic::ChipLinkLevels(_)
            | Diagnostic::ChipFloatingInput { .. }
            | Diagnostic::ChipUnmodeledRegister { .. }
            | Diagnostic::ChipRestart { .. }
            | Diagnostic::ChipCrashed { .. }
            | Diagnostic::ChipStackOverflow { .. }
            | Diagnostic::ChipDataOverwritten { .. }
            | Diagnostic::TraceRowInterpolated { .. }
            | Diagnostic::RatingCurrent(_)
            | Diagnostic::RatingPower(_)
            | Diagnostic::RatingVoltage(_)
            | Diagnostic::RatingSupplyLow(_)
            | Diagnostic::RatingSupplyReversed(_)
            | Diagnostic::RegulatorCurrentLimit(_)
            | Diagnostic::RatingTemperature(_)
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
            | Diagnostic::ChipStrap { .. }
            | Diagnostic::ChipFlashPin { .. }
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
            | Diagnostic::ChipUnmodeledFeature { at, .. }
            | Diagnostic::ChipSupplyLow { at, .. }
            | Diagnostic::ChipGlassSettings { at, .. }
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
            | Diagnostic::ChipCrashed { at, .. }
            | Diagnostic::ChipStackOverflow { at, .. }
            | Diagnostic::ChipDataOverwritten { at, .. }
            | Diagnostic::ChipFaultRestart { at, .. }
            | Diagnostic::ChipStrap { at, .. }
            | Diagnostic::ChipFlashPin { at, .. }
            | Diagnostic::ChipUnmappedLoad { at, .. }
            | Diagnostic::ChipPsramPastEnd { at, .. }
            | Diagnostic::ChipUnmodeledRegister { at, .. }
            | Diagnostic::TraceRowInterpolated { at, .. } => Some(*at),
            Diagnostic::TraceTooLarge { at, .. } => *at,
            Diagnostic::ChipLinkLevels(levels) => Some(levels.at),
            Diagnostic::ChipInputLevel(level) => Some(level.at),
            Diagnostic::NetSlowEdge(edge) => Some(edge.at),
            Diagnostic::NetUndriven(undriven) => Some(undriven.at),
            Diagnostic::RatingCurrent(excursion) | Diagnostic::RatingPower(excursion) => {
                Some(excursion.first)
            }
            Diagnostic::RatingVoltage(excursion) => Some(excursion.first),
            Diagnostic::RatingSupplyLow(excursion) => Some(excursion.first),
            Diagnostic::RatingSupplyReversed(excursion) => Some(excursion.first),
            Diagnostic::RegulatorCurrentLimit(excursion) => Some(excursion.first),
            Diagnostic::RatingTemperature(excursion) => Some(excursion.first),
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
            | Diagnostic::CapacitorPowerOnSurge { .. }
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
            Diagnostic::ChipInputLevel(level) => vec![level.pin.clone()],
            Diagnostic::NetSlowEdge(edge) => vec![edge.net.clone()],
            Diagnostic::NetUndriven(undriven) => vec![undriven.pin.clone(), undriven.net.clone()],
            Diagnostic::CapacitorPowerOnSurge { part, .. } => vec![part.clone()],
            Diagnostic::ChipProtocol { part, .. }
            | Diagnostic::ChipUnmodeledFeature { part, .. }
            | Diagnostic::ChipSupplyLow { part, .. }
            | Diagnostic::ChipGlassSettings { part, .. }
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
            | Diagnostic::ChipCrashed { part, .. }
            | Diagnostic::ChipStackOverflow { part, .. }
            | Diagnostic::ChipDataOverwritten { part, .. }
            | Diagnostic::ChipFaultRestart { part, .. }
            | Diagnostic::ChipStrap { part, .. }
            | Diagnostic::ChipFlashPin { part, .. }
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
            Diagnostic::RatingVoltage(excursion) => std::iter::once(&excursion.pin)
                .chain(&excursion.over)
                .chain(match &excursion.limit {
                    VoltageLimit::InputRange { with } => with.as_ref(),
                    VoltageLimit::Rated
                    | VoltageLimit::Operating
                    | VoltageLimit::OperatingSupply
                    | VoltageLimit::PulledUp => None,
                })
                .cloned()
                .collect(),
            Diagnostic::RatingSupplyLow(excursion) => vec![excursion.pin.clone()],
            Diagnostic::RatingSupplyReversed(excursion) => vec![excursion.pin.clone()],
            Diagnostic::RegulatorCurrentLimit(excursion) => vec![excursion.pin.clone()],
            Diagnostic::RatingTemperature(excursion) => vec![excursion.part.clone()],
            Diagnostic::NetworkHttp { .. } | Diagnostic::NetworkTls { .. } => Vec::new(),
            Diagnostic::NetworkDns { part, .. }
            | Diagnostic::NetworkJoin { part, .. }
            | Diagnostic::NetworkUnreachable { part, .. } => part.iter().cloned().collect(),
        }
    }

    /// The refs an `accept` entry of its code must name one of to cover it: every chip of
    /// `chip.unsettled`, the taker's pin of `chip.link_levels`, or else its first ref of a kind
    /// its code can be about, as [`Subject::of`] lists them. Empty for a code no entry may name,
    /// and for a network warning with no station's chip.
    pub fn subjects(&self) -> Vec<Ref> {
        let code = self.code();
        let mut refs = self.refs().into_iter().filter(|r| Subject::names(code, r));
        match self {
            Diagnostic::ChipUnsettled { .. } => refs.collect(),
            // The level breaks the taker's input, so an entry on the sender's pin, which every
            // taker on its line shares, covers none of them.
            Diagnostic::ChipLinkLevels(levels) => vec![levels.other.clone()],
            _ => refs.next().into_iter().collect(),
        }
    }

    /// The reading an `accept` entry's `up_to` bounds: the peak of a rating past its limit, or
    /// the current a regulator held at its limit gives. `None` for any other code.
    pub fn bounded(&self) -> Option<f64> {
        match self {
            Diagnostic::RatingCurrent(excursion) | Diagnostic::RatingPower(excursion) => {
                Some(excursion.peak)
            }
            Diagnostic::RatingVoltage(excursion) => Some(excursion.peak),
            Diagnostic::RegulatorCurrentLimit(excursion) => Some(excursion.current),
            _ => None,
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

    /// Whether this is an op-amp input past its input range. The same pin's floor and maximum
    /// warn under the same code.
    pub fn input_range(&self) -> bool {
        matches!(self, Diagnostic::RatingVoltage(excursion)
            if matches!(excursion.limit, VoltageLimit::InputRange { .. }))
    }

    /// Whether this is a supply over its operating maximum and under the absolute maximum its
    /// part also rates. The same pin's absolute maximum warns under the same code.
    pub fn operating_supply(&self) -> bool {
        matches!(self, Diagnostic::RatingVoltage(excursion)
            if excursion.limit == VoltageLimit::OperatingSupply)
    }

    /// Whether this is a module's own supply past its maximum, or a pin that follows it, that only
    /// pull-up resistors lift.
    pub fn pulled_up(&self) -> bool {
        matches!(self, Diagnostic::RatingVoltage(excursion)
            if excursion.limit == VoltageLimit::PulledUp)
    }

    /// What tells two diagnostics apart when a run or a session lists them: code, refs, the
    /// variant's own distinguishing fields, and a rating's mode. Every variant names its fields
    /// here, so a new variant cannot be forgotten.
    pub fn key(&self) -> Key {
        let (detail, rating) = match self {
            Diagnostic::NetlistSyntax {
                path, line, column, ..
            } => (
                Cow::Owned(format!("{path}:{line}:{column}")),
                RatingMode::None,
            ),
            Diagnostic::NetlistName { path, name, .. } => {
                (Cow::Owned(format!("{path}:{name}")), RatingMode::None)
            }
            Diagnostic::NetlistUnknownNet { net, .. } | Diagnostic::NetlistGround { net } => {
                (Cow::Owned(net.clone()), RatingMode::None)
            }
            Diagnostic::NetlistUnit { field, .. } => (field.clone(), RatingMode::None),
            Diagnostic::NetlistValue { field, rule, .. } => (
                Cow::Owned(format!("{field}:{}", rule.name())),
                RatingMode::None,
            ),
            Diagnostic::NetlistFirmware { line, rule, .. } => (
                Cow::Owned(format!("{line:?}:{}", rule_text(rule))),
                RatingMode::None,
            ),
            Diagnostic::NetlistBlob { role, rule, .. } => (
                Cow::Owned(format!("{}:{}", role.as_str(), rule_text(rule))),
                RatingMode::None,
            ),
            Diagnostic::NetlistAnalysis { field, rule, .. } => (
                Cow::Owned(format!("{field}:{}", rule_text(rule))),
                RatingMode::None,
            ),
            Diagnostic::NetlistSchedule {
                field, event, rule, ..
            } => (
                Cow::Owned(format!("{field}[{event}]:{}", rule_text(rule))),
                RatingMode::None,
            ),
            Diagnostic::NetlistWaveform { field, rule, .. } => (
                Cow::Owned(format!("{field}:{}", rule_text(rule))),
                RatingMode::None,
            ),
            Diagnostic::NetlistWorld {
                field, name, rule, ..
            } => (
                Cow::Owned(format!("{field}:{name}:{}", rule_text(rule))),
                RatingMode::None,
            ),
            Diagnostic::ChipProtocol { rule, .. } => (Cow::Borrowed(rule.name()), RatingMode::None),
            Diagnostic::ChipUnmodeledFeature { feature, .. } => {
                (Cow::Borrowed(feature.name()), RatingMode::None)
            }
            Diagnostic::ChipSupplyLow { work, .. } => {
                (Cow::Borrowed(work.name()), RatingMode::None)
            }
            Diagnostic::ChipGlassSettings { start, .. } => {
                (Cow::Owned(format!("start {start}")), RatingMode::None)
            }
            Diagnostic::ChipInputLevel(level) => (Cow::Borrowed(level.reads()), RatingMode::None),
            Diagnostic::NetSlowEdge(edge) => (Cow::Borrowed(edge.rule.key()), RatingMode::None),
            Diagnostic::NetUndriven(undriven) => {
                let rule = match undriven.rule {
                    UndrivenRule::Gate | UndrivenRule::GateLightLoad => "gate",
                    other => other.name(),
                };
                (Cow::Borrowed(rule), RatingMode::None)
            }
            Diagnostic::ChipLinkLevels(levels) => {
                let level = match levels.level {
                    LinkLevel::High => "high",
                    LinkLevel::Low => "low",
                };
                (Cow::Borrowed(level), RatingMode::None)
            }
            Diagnostic::ChipUnsupportedSetting {
                peripheral,
                setting,
                ..
            } => (
                Cow::Owned(format!("{peripheral}:{}", setting.name())),
                RatingMode::None,
            ),
            Diagnostic::ChipCrashed { kind, .. } => (Cow::Borrowed(kind.name()), RatingMode::None),
            Diagnostic::ChipStrap { pin, .. } | Diagnostic::ChipFlashPin { pin, .. } => {
                (Cow::Borrowed(*pin), RatingMode::None)
            }
            Diagnostic::ChipUnmodeledRegister { address, .. } => {
                (Cow::Owned(format!("{address:#x}")), RatingMode::None)
            }
            Diagnostic::RatingCurrent(excursion) | Diagnostic::RatingPower(excursion) => {
                let mode = if excursion.held_ps.is_some() {
                    RatingMode::OverNow
                } else if excursion.basis == Basis::Peak {
                    RatingMode::Peak
                } else {
                    RatingMode::Sustained
                };
                (Cow::Borrowed(""), mode)
            }
            Diagnostic::RatingVoltage(excursion) => {
                let detail = match excursion.limit {
                    VoltageLimit::InputRange { .. } => "input_range",
                    VoltageLimit::OperatingSupply => "operating_supply",
                    VoltageLimit::PulledUp => "pulled_up",
                    VoltageLimit::Rated | VoltageLimit::Operating => "",
                };
                (Cow::Borrowed(detail), RatingMode::None)
            }
            Diagnostic::NetworkHttp {
                method, host, path, ..
            } => (
                Cow::Owned(format!("{method} {host}{path}")),
                RatingMode::None,
            ),
            Diagnostic::NetworkTls { host, .. } => (Cow::Owned(host.clone()), RatingMode::None),
            Diagnostic::NetworkDns { name, .. } => (Cow::Owned(name.clone()), RatingMode::None),
            Diagnostic::NetworkUnreachable { ip, .. } => (Cow::Owned(ip.clone()), RatingMode::None),
            Diagnostic::NetlistVersion { .. }
            | Diagnostic::NetlistDuplicate { .. }
            | Diagnostic::NetlistPins { .. }
            | Diagnostic::NetlistSameNet { .. }
            | Diagnostic::NetFloating { .. }
            | Diagnostic::NoSupply { .. }
            | Diagnostic::NetShort { .. }
            | Diagnostic::SolverSingular { .. }
            | Diagnostic::SolverNonFinite { .. }
            | Diagnostic::SolverTooLarge { .. }
            | Diagnostic::SolverStepLimit { .. }
            | Diagnostic::SolverStepWork { .. }
            | Diagnostic::SolverConvergence { .. }
            | Diagnostic::ChipUnsettled { .. }
            | Diagnostic::ChipSupplyCycling { .. }
            | Diagnostic::ChipLinkMiswired { .. }
            | Diagnostic::ChipLinkUnsupported { .. }
            | Diagnostic::ChipFloatingInput { .. }
            | Diagnostic::ChipUnsupportedInstruction { .. }
            | Diagnostic::ChipUnmappedFetch { .. }
            | Diagnostic::ChipHalted { .. }
            | Diagnostic::ChipWatchdog { .. }
            | Diagnostic::ChipEfuseProgram { .. }
            | Diagnostic::ChipFlashCommand { .. }
            | Diagnostic::ChipUnsupportedClock { .. }
            | Diagnostic::ChipRestart { .. }
            | Diagnostic::ChipStackOverflow { .. }
            | Diagnostic::ChipDataOverwritten { .. }
            | Diagnostic::ChipFaultRestart { .. }
            | Diagnostic::ChipUnmappedLoad { .. }
            | Diagnostic::ChipPsramPastEnd { .. }
            | Diagnostic::TraceTooLarge { .. }
            | Diagnostic::TraceRowInterpolated { .. }
            | Diagnostic::RatingSupplyLow(_)
            | Diagnostic::RatingSupplyReversed(_)
            | Diagnostic::RegulatorCurrentLimit(_)
            | Diagnostic::RatingTemperature(_)
            | Diagnostic::CapacitorPowerOnSurge { .. }
            | Diagnostic::NetworkJoin { .. } => (Cow::Borrowed(""), RatingMode::None),
        };
        Key {
            code: self.code(),
            refs: self.refs(),
            detail,
            rating,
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
        self.message_in(namer, &|ps| format!("{ps} ps"))
    }

    /// The same text, with each ref named by `namer` and each time and span in picoseconds
    /// written by `time`, so a reader can name them in its own units. The times stay in
    /// `t_ps` and `data`.
    pub fn message_in(
        &self,
        namer: &dyn Fn(&Ref) -> String,
        time: &dyn Fn(u64) -> String,
    ) -> String {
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
                    ValueRule::Position => {
                        format!("{part} {field} is {value}; it must be 1 or 3")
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
                    ValueRule::Span { max } => {
                        format!("{part} {field} is {value}; it must be from 0 to {max}")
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
                    ValueRule::Step => {
                        format!("{part} {field} is {value}; the chip has no such step on that rail")
                    }
                    ValueRule::NoHost => {
                        format!(
                            "{part} {field} has {value} sends, and usb_host is false, so no USB host is there to send them"
                        )
                    }
                    ValueRule::Square => format!(
                        "{part} {field} is {value}; a round glass is a circle about its centre, so its width and height are equal"
                    ),
                    ValueRule::NoCell => format!(
                        "{part} {field} is {value}, and its cell is out, so nothing kept that time before the run; put the cell in, or leave the time out"
                    ),
                    ValueRule::Typical => format!(
                        "{part} {field} is {value}; a typical switch point sits between low and high, with fall at most rise, and low and high each give one"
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
                        "places a flash region past the end of the flash or onto a byte an earlier region placed"
                    }
                    FirmwareRule::Image => {
                        "has no app the bootloader would start: a partition table, an app partition, blank otadata, and an ESP32-S3 app image whose checksum and hash hold"
                    }
                    FirmwareRule::Rom => {
                        "needs `rom` with `flash` and none with `elf`, and `rom` must be the revision 0 ROM, sha256 c0ce0f338d1de1bdc6efbef1591779a2a42c1ab7d759d3c6ae8ae63a7dd34cfd, 949552 bytes"
                    }
                    FirmwareRule::Esp32Region => {
                        "places a flash region past the end of the 4 MB flash or onto a byte an earlier region placed"
                    }
                    FirmwareRule::Esp32Image => {
                        "has no bootloader at 0x1000 or no partition table at 0x8000"
                    }
                    FirmwareRule::Esp32Rom => {
                        "needs `rom` to be a ROM of the ESP32, revision 0's or 3's, and a `flash`"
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
                    "Newton did not converge at {unknown} after {iterations} iterations in the restart solve at {}; source stepping reached {source_scale}",
                    time(at.as_ps())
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
                    "Newton did not converge at {unknown} after {iterations} iterations; the time step halved to {step_ps_time}",
                    step_ps_time = time(*step_ps)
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
                    "Newton did not converge at {unknown} after {iterations} iterations in the probe at {} locating a chip event",
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipUnsettled {
                at,
                chips,
                weak_supply: Some(net),
                ..
            } => {
                let part = namer(&chips[0]);
                let net = namer(net);
                format!(
                    "{part} supply {net} is too weak for it at {}: once on, the part pulls it under the voltage it runs from; make the supply stiffer",
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipUnsettled { at, rounds, .. } => format!(
                "the chips kept changing state for {rounds} solves at {}",
                time(at.as_ps())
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
                    "{part} supply {net} cycled with a {period_ps_time} period; add capacitance on the supply or make the supply stiffer",
                    period_ps_time = time(*period_ps)
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::SdaWhileSclHigh,
            } => {
                let part = namer(part);
                format!(
                    "{part} left SDA unmoved because SCL was high at {}, breaking rule {}, the first time",
                    time(at.as_ps()),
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
                    "{part} dropped a bit that broke rule {} at {}, the first time",
                    rule_text(&ProtocolRule::Bit),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Interval,
            } => {
                let part = namer(part);
                format!(
                    "{part} did not answer a read that broke rule {} at {}, the first time",
                    rule_text(&ProtocolRule::Interval),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Spi,
            } => {
                let part = namer(part);
                format!(
                    "{part} did not answer on I2C because CSB was low, breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::Spi),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::ConfigInNormal,
            } => {
                let part = namer(part);
                format!(
                    "{part} ignored a write to config (0xF5) in normal mode (BST-BMP280-DS001 §4.3.5; write sleep mode to ctrl_meas 0xF4 before config), breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::ConfigInNormal),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::SupplySag,
            } => {
                let part = namer(part);
                format!(
                    "{part} supply sags under the servo's moving draw at {}, so the shaft holds, breaking rule {}, the first time",
                    time(at.as_ps()),
                    rule_text(&ProtocolRule::SupplySag)
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::BusWidth,
            } => {
                let part = namer(part);
                format!(
                    "{part} dropped an 8-bit bus operation on a 4-bit backpack, breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::BusWidth),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Font,
            } => {
                let part = namer(part);
                format!(
                    "{part} does not run the 5x10 font, breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::Font),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::InitWait,
            } => {
                let part = namer(part);
                format!(
                    "{part} ran a write that came after the HD44780U internal reset's busy time but before its power-on reset wait elapsed (15 ms after VCC reaches 4.5 V), earlier than the sheet allows, breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::InitWait),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::InitBusy,
            } => {
                let part = namer(part);
                format!(
                    "{part} dropped a write that came inside the HD44780U internal reset's busy time (10 ms after VCC reaches 4.5 V, or the 40 ms wait after 2.7 V below it), breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::InitBusy),
                    time(at.as_ps())
                )
            }
            Diagnostic::NetSlowEdge(edge) => {
                let (takes, allows) = match edge.rule {
                    crate::edges::EdgeRule::QuarterGap => {
                        ("take", "to reach 0.7 of a step".to_string())
                    }
                    crate::edges::EdgeRule::I2c(_) => {
                        ("rise", "from 0.3 to 0.7 of a step".to_string())
                    }
                };
                let (seconds, limit) = apart(edge.seconds * 1e9, edge.limit * 1e9);
                format!(
                    "{} has its slowest edge {takes} {seconds} ns {allows}, through {} ohm into {} pF ({} pF of it wiring), past the {limit} ns {}, from {}. The run lands each edge at once, and the bench may miss it",
                    namer(&edge.net),
                    significant(edge.ohms),
                    significant(edge.farads * 1e12),
                    significant(edge.wiring * 1e12),
                    edge.rule.allows(),
                    time(edge.at.as_ps()),
                )
            }
            Diagnostic::ChipInputLevel(level) => {
                let pin = namer(&level.pin);
                let reads = match level.reads() {
                    "unchanged" => "as the level it read before".to_string(),
                    level => format!("as {level}"),
                };
                let mut volts = String::new();
                let [low, high, rise, fall] =
                    [level.low, level.high, level.rise, level.fall].map(|limit| {
                        let (reading, limit) = apart(level.volts, limit);
                        if reading.len() > volts.len() {
                            volts = reading;
                        }
                        limit
                    });
                let at = time(level.at.as_ps());
                let slow = match level.kind {
                    InputKind::Held => None,
                    InputKind::Train => Some(format!(
                        "rose only to {volts} V at {at}, under its guaranteed high of {high} V, so its bits may read wrong or not at all. A smaller resistor or capacitor on the line lets it rise further"
                    )),
                    InputKind::Rise => Some(format!(
                        "rose only to {volts} V by {at}, under its guaranteed high of {high} V, before the clock moved on, so bits read wrong or not at all. The resistance and capacitance on the line are too much for this clock. A smaller resistor or capacitor there, or a slower clock, lets it rise in time"
                    )),
                    InputKind::Fall => Some(format!(
                        "fell only to {volts} V by {at}, over its guaranteed low of {low} V, before the clock moved on, so bits read wrong or not at all. The resistance and capacitance on the line are too much for this clock. A smaller resistor or capacitor there, or a slower clock, lets it fall in time"
                    )),
                };
                if let Some(slow) = slow {
                    return format!(
                        "{pin} {slow}. orbe runs a typical part, switching near {rise} V rising and {fall} V falling"
                    );
                }
                format!(
                    "{pin} held {volts} V at {}, between its guaranteed low of {low} V and high of {high} V, outside the guarantee. orbe runs a typical part, which reads it {reads}, switching near {rise} V rising and {fall} V falling",
                    at,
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
                    "{part} took a bus cycle where {what}, breaking rule {} at {}, the first time",
                    rule_text(rule),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Contrast,
            } => {
                let part = namer(part);
                format!(
                    "{part} has its display on with VDD - V0 under the HD44780U LCD voltage floor, so its glass shows no characters; wire V0 to a contrast pot's wiper turned toward VSS, breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::Contrast),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::ContrastKnob,
            } => {
                let part = namer(part);
                format!(
                    "{part} has its display on with VDD - V0 under the HD44780U LCD voltage floor, so its glass shows no characters where the contrast knob on V0 is set, breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::ContrastKnob),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Converting,
            } => {
                let part = namer(part);
                format!(
                    "{part} answered Read Scratchpad with stale data while a temperature conversion was in progress, breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::Converting),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::MisoHeld,
            } => {
                let part = namer(part);
                format!(
                    "{part} drives MISO while its CS is high, so no other chip on that line can answer, breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::MisoHeld),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::CsInTransfer,
            } => {
                let part = namer(part);
                format!(
                    "the CS of {part} changed while a transfer still ran, so the real part takes only some of it and orbe drops it all. Wait for the transfer to end before CS changes. This breaks rule {} at {}, the first time",
                    rule_text(&ProtocolRule::CsInTransfer),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::OddWindow,
            } => {
                let part = namer(part);
                format!(
                    "{part} took a picture that starts at an odd column or row, or is an odd number of them wide or high. Its sheet allows even ones only, so the real screen may show it wrong. Round each area out to even edges. This breaks rule {} at {}, the first time",
                    rule_text(&ProtocolRule::OddWindow),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::MemoryClosed,
            } => {
                let part = namer(part);
                format!(
                    "{part} took a picture before the sketch opened its memory to SPI, so it shows none of it. Send C4h with 80h in the start-up. This breaks rule {} at {}, the first time",
                    rule_text(&ProtocolRule::MemoryClosed),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::TriggerWidth,
            } => {
                let part = namer(part);
                format!(
                    "{part} ignored a TRIG pulse shorter than 9 us, where its datasheet asks for at least 10 us, breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::TriggerWidth),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::InitWrite,
            } => {
                let part = namer(part);
                format!(
                    "{part} dropped a register write that came before its start-up was over, up to 15 ms after a reset or power-on, breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::InitWrite),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule: ProtocolRule::Timing,
            } => {
                let part = namer(part);
                format!(
                    "{part} ran a command that came inside a wait its datasheet sets, earlier than the sheet allows, breaking rule {} at {}, the first time",
                    rule_text(&ProtocolRule::Timing),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipUnmodeledFeature { part, at, feature } => format!(
                "{} {}. orbe does not model this, feature {}, first at {}",
                namer(part),
                feature.what(),
                rule_text(feature),
                time(at.as_ps()),
            ),
            Diagnostic::ChipSupplyLow { part, at, work } => {
                let what = match work {
                    LowSupplyWork::Move => {
                        "had its supply under 4.5 V, where it moves slower than at 4.8 V,"
                    }
                    LowSupplyWork::BusCycle => {
                        "ran a bus cycle with its supply under the module's minimum operating voltage"
                    }
                };
                format!(
                    "{} {what} at {}, the first time",
                    namer(part),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipGlassSettings {
                part,
                at,
                start,
                wrong,
                settings,
                list,
            } => {
                let again = match start {
                    1 => String::new(),
                    start => format!(" after start {start}"),
                };
                let what = if wrong == settings {
                    format!("none of the {settings} settings its glass needs")
                } else {
                    format!(
                        "{wrong} of the {settings} settings its glass needs missing or different"
                    )
                };
                format!(
                    "{} showed a picture{again} at {} with {what}, so the real screen will likely show stripes or a wrong picture. Send the list in {list}",
                    namer(part),
                    time(at.as_ps()),
                )
            }
            Diagnostic::ChipProtocol {
                part,
                at,
                rule:
                    rule
                    @ (ProtocolRule::ReadEarly | ProtocolRule::ReadShort | ProtocolRule::CommonMode),
            } => {
                let what = match rule {
                    ProtocolRule::ReadEarly => {
                        "was clocked while it had no reading ready, so the sketch read bits that are no reading. Wait until its data pin goes low before each read"
                    }
                    ProtocolRule::ReadShort => {
                        "got fewer than 25 clock pulses for a reading, so its data pin never went back high. Send 25 pulses, or 26 or 27 for another gain"
                    }
                    _ => {
                        "converted with an input outside the voltages it can measure at, 1.2 V over its ground to 1.3 V under its analog supply, so the reading means nothing. A wire of the load cell is loose or on the wrong pin"
                    }
                };
                format!(
                    "{} {what}, breaking rule {} at {}, the first time",
                    namer(part),
                    rule_text(rule),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipProtocol { part, at, rule } => {
                let part = namer(part);
                format!(
                    "{part} dropped a transfer that broke rule {} at {}, the first time",
                    rule_text(rule),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipFloatingInput {
                pin,
                net,
                at,
                pull_up,
            } => {
                let pin = namer(pin);
                let net = namer(net);
                // A board pin and its net often share a scene name.
                let on = if net == pin {
                    String::new()
                } else {
                    format!(" on {net}")
                };
                let (off, or_pull_up) = if *pull_up {
                    (" with its pull-up off", ", or turn the pin's pull-up on")
                } else {
                    ("", ", since this pin has no pull-up of its own")
                };
                format!(
                    "{pin} floats{on} at {}, and the firmware has taken in its level since the pin last became an input{off}, alone or with the rest of its port: there is no DC path to a supply or to ground, and a capacitor does not hold the pin's level, so the level is whatever leakage and noise leave; add a pull-up or a pull-down resistor{or_pull_up}",
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipLinkMiswired { part, at, sender } => {
                let part = namer(part);
                format!(
                    "{part} dropped an SPI transaction from #{} whose data lanes are not on its own data pins at {}, the first time",
                    sender.as_str(),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipLinkUnsupported {
                pin,
                other,
                at,
                peripheral,
                kind,
                clock_hz,
            } => {
                let pin = namer(pin);
                let other = namer(other);
                if let Some(hz) = clock_hz {
                    return format!(
                        "{pin} sent an SPI record from {peripheral} at {} with its clock at {} MHz, and the capacitor at {other} is too large for that clock; the model sends {peripheral} output there as records rather than pin edges, so the line has to settle well inside each half of the clock; this is orbe's limit, not a fault it found in the build; it runs with a smaller capacitor or a slower clock, but ask the maker before you change the build",
                        time(at.as_ps()),
                        significant(f64::from(*hz) / 1e6),
                    );
                }
                match kind {
                    LinkKind::Spi => format!(
                        "{pin} sent an SPI record from {peripheral} at {}, but its net reaches {other}, which does not take SPI records there; the model sends {peripheral} output there as records rather than pin edges; this is orbe's limit, not a fault it found in the build; it runs without {other} on that net, but ask the maker before you change the build",
                        time(at.as_ps())
                    ),
                    LinkKind::Pulses => format!(
                        "{pin} sent a pulse record from {peripheral} at {}, but its net reaches {other}, which does not take pulse records there; the model sends {peripheral} output as records rather than pin edges, so the data line may carry only resistors between the pin and the pixel's data input",
                        time(at.as_ps())
                    ),
                    LinkKind::Duty => format!(
                        "{pin} sent a duty record from {peripheral} at {}, but its net reaches {other}, which does not take duty records there",
                        time(at.as_ps())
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
                let (volts, bound) = apart(*volts, *limit_volts);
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
                // A pin and its net often share a scene name.
                let on = if net == other {
                    String::new()
                } else {
                    format!(" on {net}")
                };
                format!(
                    "{pin} sent {record} from {peripheral} at {}, but {other}{on} sees its {level} at {volts} V, {breaks}, {then}; warned once per input and level",
                    time(at.as_ps())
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
                    "{part} reached {what} at {pc:#010x}{}{}, which the model does not run, at {}",
                    symbol_text(symbol),
                    core_text(*app),
                    time(at.as_ps())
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
                    "{part} fetched code at {pc:#010x}{}{}, where the model maps no memory, at {}",
                    symbol_text(symbol),
                    core_text(*app),
                    time(at.as_ps())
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
                    "{part} halted at {pc:#010x}{}{}, a jump to itself that no interrupt or watchdog can leave, at {}",
                    symbol_text(symbol),
                    core_text(*app),
                    time(at.as_ps())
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
                    ("CHIP_PU", Setting::Register("download_boot")) => {
                        "came out of CHIP_PU reset with GPIO0 low, the strap for download boot,"
                            .to_string()
                    }
                    (_, Setting::Transfer("dma_underflow")) => format!(
                        "started a {peripheral} transfer from PSRAM that GDMA fell behind (dma_underflow)"
                    ),
                    (_, Setting::Register("records_clock")) => format!(
                        "started a transfer on {peripheral} whose SCL low is no longer than the 300 ns an I2C target holds SDA after SCL falls, a clock past about 1.6 MHz,"
                    ),
                    (_, Setting::Register("records_reset")) => format!(
                        "cut a transfer on {peripheral} off within the 300 ns an I2C target takes to move SDA after SCL falls"
                    ),
                    (_, Setting::Register("records_pins")) => format!(
                        "took the pins of {peripheral} from it while an I2C target was in the middle of a transfer that was cut off"
                    ),
                    (_, Setting::Register("records_pin_change")) => format!(
                        "started a transfer on {peripheral} with a pin change interrupt on SCL or SDA"
                    ),
                    (_, Setting::Register("records_latch")) => {
                        format!("moved a latch pin while an {peripheral} byte shifted")
                    }
                    ("GPIO", Setting::Register("bang_clock_mid_bit")) => {
                        "changed the drive of a bit-banged clock pin in the middle of a bit"
                            .to_string()
                    }
                    (_, Setting::Register("flash_quad_pin")) => format!(
                        "took {peripheral}, a pin that carries the flash's data only when it is read on four lines, for another use"
                    ),
                    (_, Setting::Transfer(setting)) => {
                        format!("started a {peripheral} transfer with setting {setting}")
                    }
                    (_, Setting::Interrupt) => format!("enabled a {peripheral} interrupt"),
                    (_, Setting::Register(setting)) => format!("set {peripheral} {setting}"),
                    (_, Setting::Unsimulated(what)) => format!("used {peripheral}, {what},"),
                    (_, Setting::Address(address)) => {
                        format!("reached {address:#010x} in {peripheral}")
                    }
                    (_, Setting::Asked(what)) => format!("asked {peripheral} for {what}"),
                    (_, Setting::Sleep) => "put the chip to sleep".to_string(),
                };
                let why = match (*peripheral, *setting) {
                    (_, Setting::Interrupt) => "which the model never raises",
                    (_, Setting::Unsimulated(_) | Setting::Address(_)) => {
                        "which the model does not simulate"
                    }
                    ("AC", Setting::Register("aco_read")) => {
                        "which the model works out from the logic level on each input pin, not its voltage"
                    }
                    (_, Setting::Transfer("dma_underflow")) => {
                        "which the model does not run, as it does not say what the bus sends after an underflow"
                    }
                    (_, Setting::Register("records_clock")) => {
                        "which the model does not run, since the bus runs as records and a target breaks its hold at this clock; set the bus clock to 1 MHz or slower, such as Wire.setClock(1000000)"
                    }
                    (_, Setting::Register("records_reset")) => {
                        "which the model does not run, since the bus runs as records and what the target makes of SCL and SDA rising together depends on how fast each rises; give the transfer time to finish, such as with a longer Wire.setTimeOut"
                    }
                    (_, Setting::Register("records_pins")) => {
                        "which the model does not run, since the bus runs as records and plain pins do not show what the target does or reach it; give the transfer time to finish, such as with a longer Wire.setTimeOut"
                    }
                    (_, Setting::Register("records_pin_change")) => {
                        "which the model does not run, since the bus runs as records and its pins do not move; clear PCINT12 and PCINT13 in PCMSK1 while the TWI runs, and watch the bus through Wire instead"
                    }
                    (_, Setting::Register("records_latch")) => {
                        "which the model does not run, since the bus runs as records and the shift registers would latch part of the byte; wait for SPIF before moving the latch pin, as SPI.transfer does"
                    }
                    ("GPIO", Setting::Register("bang_clock_mid_bit")) => {
                        "which the model does not run, since the bus runs as records and its shift registers would miss a clock edge the firmware made; finish the bit, returning the clock to the level it idles at, as shiftOut leaves it, before pinMode or analogWrite changes it"
                    }
                    (_, Setting::Register("flash_quad_pin")) => {
                        "which the model does not run, since the flash decides what comes next; a real board runs on when it reads its flash on two lines or one and that flash's quad enable (QE) bit is set, and can stop otherwise, so use another pin"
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
                    "{part} {what} at {pc:#010x}{}{}, {why}, at {}",
                    symbol_text(symbol),
                    core_text(*app),
                    time(at.as_ps())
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
                    "{part} {watchdog} watchdog's stage {stage} ran out and reset the {reset} at {}; the firmware neither fed nor disabled it",
                    time(at.as_ps())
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
                    "{part} started an eFuse program command at {pc:#010x}{}{}, which would burn eFuses, at {}",
                    symbol_text(symbol),
                    core_text(*app),
                    time(at.as_ps())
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
                        "took GPIO26, or one of GPIO33 to GPIO37 that a PSRAM uses, from SPI0 and SPI1"
                            .to_string(),
                        "which the model does not run",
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
                    "{part} {what} at {pc:#010x}{}{}, {why}, at {}",
                    symbol_text(symbol),
                    core_text(*app),
                    time(at.as_ps())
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
                    "{part} picked a CPU clock the model does not run, the RC fast clock or a reserved setting, at {pc:#010x}{}{} at {}",
                    symbol_text(symbol),
                    core_text(*app),
                    time(at.as_ps())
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
                    "{part} reset itself at {pc:#010x}{}{} at {}; the model does not run the boot ROM, so the chip stays in reset",
                    symbol_text(symbol),
                    core_text(*app),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipCrashed {
                part,
                at,
                kind,
                pc,
                app,
                symbol,
                times,
            } => {
                let part = namer(part);
                let place = pc.map_or(String::new(), |pc| {
                    format!(" at {pc:#010x}{}", symbol_text(symbol))
                });
                // Without a PC, the PRO CPU is only the core that found the crash.
                let core = match (app, pc) {
                    (false, Some(_)) => " on the PRO CPU",
                    _ => core_text(*app),
                };
                let again = match times {
                    1 => String::new(),
                    2 => ", and once more since".to_string(),
                    times => format!(", and {} more times since", times - 1),
                };
                format!(
                    "{part} crashed with {}{place}{core} at {}{again}; {}, and the panic text on its console has the backtrace",
                    kind.name(),
                    time(at.as_ps()),
                    crash_text(*kind)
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
                    "{part} moved its stack pointer to {sp:#06x}, under its RAM, at {pc:#010x}{} at {}; the sketch's stack ran out of RAM and its pushes overwrite the I/O registers, so use less RAM, such as fewer or smaller arrays and strings",
                    symbol_text(symbol),
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipDataOverwritten { part, at, .. } => {
                let part = namer(part);
                format!(
                    "the sketch ran out of memory and overwrote its own data at {}, on {part}",
                    time(at.as_ps())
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
                    "{part} reset itself at {pc:#010x}{}{} {}, at {}",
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
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipStrap {
                part,
                at,
                pin,
                high,
            } => {
                let part = namer(part);
                let (level, then) = if *high {
                    (
                        "high",
                        "its flash gets 1.8 V in place of 3.3 V and the chip does not start",
                    )
                } else {
                    (
                        "low",
                        "it waits for a download over serial in place of starting the program in its flash",
                    )
                };
                format!(
                    "{part} came out of reset with its strapping pin {pin} {level}, so {then}, at {}",
                    time(at.as_ps())
                )
            }
            Diagnostic::ChipFlashPin {
                part,
                at,
                pin,
                pc,
                app,
                symbol,
            } => {
                let part = namer(part);
                format!(
                    "{part} took {pin}, a pin of the flash the sketch runs from, for another use at {pc:#010x}{}{}, where a real chip crashes, at {}",
                    symbol_text(symbol),
                    core_text(*app),
                    time(at.as_ps())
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
                    "{part} loaded from {address:#010x} at {pc:#010x}{}{}, where the MMU maps no flash, at {}",
                    symbol_text(symbol),
                    core_text(*app),
                    time(at.as_ps())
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
                    "{part} {} {address:#010x} at {pc:#010x}{}{}, which is past the 8 MB PSRAM and not modelled, at {}",
                    if *write { "stored to" } else { "loaded from" },
                    symbol_text(symbol),
                    core_text(*app),
                    time(at.as_ps())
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
                    "{part} {} {register} at {address:#010x}, {} {} from {pc:#010x}{}{}",
                    if *write { "wrote" } else { "read" },
                    if *kept {
                        "whose effect the model does not run, at"
                    } else {
                        "which the model does not keep, first at"
                    },
                    time(at.as_ps()),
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
                "the trace holds {limit} rows; the step at {} did not fit",
                time(at.as_ps())
            ),
            Diagnostic::TraceRowInterpolated { at, from, to } => format!(
                "the row at {} did not solve; it is the line between the steps at {} and {}",
                time(at.as_ps()),
                time(from.as_ps()),
                time(to.as_ps())
            ),
            Diagnostic::RatingCurrent(excursion) => over_rating(excursion, "A", namer, time),
            Diagnostic::RatingPower(excursion) => over_rating(excursion, "W", namer, time),
            Diagnostic::RatingVoltage(excursion) => outside_window(excursion, namer, time),
            Diagnostic::RatingSupplyLow(excursion) => supply_low(excursion, namer, time),
            Diagnostic::RatingSupplyReversed(excursion) => supply_reversed(excursion, namer, time),
            Diagnostic::RegulatorCurrentLimit(excursion) => regulator_limit(excursion, namer, time),
            Diagnostic::RatingTemperature(excursion) => outside_temperature(excursion, namer, time),
            Diagnostic::NetUndriven(undriven) => undriven_net(undriven, namer, time),
            Diagnostic::CapacitorPowerOnSurge {
                part,
                farads,
                volts,
            } => format!(
                "{} is {} uF and starts the run charged to {} V, so the surge that charges it at power-on is not checked; give it \"initial\": \"0V\" to check it",
                namer(part),
                significant_text(farads * 1e6),
                significant_text(*volts),
            ),
            Diagnostic::NetworkHttp {
                at,
                method,
                host,
                path,
                status,
            } => format!(
                "{method} {host}{path} got {status}, breaking rule {} at {}, the first time",
                http_rule(*status),
                time(at.as_ps())
            ),
            Diagnostic::NetworkTls { at, host } => format!(
                "{host} sent a TLS alert at {}, breaking rule client_alert, the first time; pin the Orbe test CA or call setInsecure()",
                time(at.as_ps())
            ),
            Diagnostic::NetworkDns { at, part, name } => format!(
                "{} looked up `{name}`, which the network's DNS does not answer, at {}, breaking rule unknown_name, the first time",
                part.as_ref().map_or("a station".to_string(), namer),
                time(at.as_ps())
            ),
            Diagnostic::NetworkJoin { at, part } => format!(
                "{} failed the WPA2 handshake with reason 15 at {}, breaking rule password, the first time; the password the sketch passes to WiFi.begin is not the access point's",
                part.as_ref().map_or("a station".to_string(), namer),
                time(at.as_ps())
            ),
            Diagnostic::NetworkUnreachable { at, part, ip } => format!(
                "{} sent to {ip}, which no host on the network answers, at {}, breaking rule unreachable, the first time; the router forwards nothing, so reach a server by a name in the network's hosts",
                part.as_ref().map_or("a station".to_string(), namer),
                time(at.as_ps())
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
                | Diagnostic::ChipFlashPin { app: true, .. }
                | Diagnostic::ChipUnsupportedClock { app: true, .. }
                | Diagnostic::ChipRestart { app: true, .. }
                | Diagnostic::ChipCrashed { app: true, .. }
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
            | Diagnostic::ChipFloatingInput { .. } => {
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
            Diagnostic::ChipUnmodeledFeature { feature, .. } => {
                serde_json::json!({ "feature": feature })
            }
            Diagnostic::ChipSupplyLow { work, .. } => serde_json::json!({ "work": work }),
            Diagnostic::ChipGlassSettings {
                start,
                wrong,
                settings,
                list,
                ..
            } => serde_json::json!({
                "list": list,
                "settings": settings,
                "start": start,
                "wrong": wrong,
            }),
            Diagnostic::NetUndriven(undriven) => serde_json::json!({
                "amps": undriven.amps,
                "clock": undriven.clock,
                "over_ps": undriven.over_ps,
                "rule": undriven.rule.name(),
                "volts": undriven.volts,
            }),
            Diagnostic::CapacitorPowerOnSurge { farads, volts, .. } => serde_json::json!({
                "farads": farads,
                "volts": volts,
            }),
            Diagnostic::NetSlowEdge(edge) => serde_json::json!({
                "farads": edge.farads,
                "limit": edge.limit,
                "ohms": edge.ohms,
                "rule": edge.rule.key(),
                "seconds": edge.seconds,
                "wiring": edge.wiring,
            }),
            Diagnostic::ChipInputLevel(level) => serde_json::json!({
                "fall": level.fall,
                "high": level.high,
                "low": level.low,
                "reads": level.reads(),
                "rise": level.rise,
                "volts": level.volts,
            }),
            Diagnostic::ChipLinkMiswired { sender, .. } => {
                serde_json::json!({ "sender": sender.as_str() })
            }
            Diagnostic::ChipLinkUnsupported {
                peripheral,
                kind,
                clock_hz,
                ..
            } => {
                let mut data = serde_json::json!({ "kind": kind, "peripheral": peripheral });
                if let Some(hz) = clock_hz {
                    data["clock_hz"] = (*hz).into();
                }
                data
            }
            Diagnostic::ChipLinkLevels(levels) => serde_json::json!({
                "kind": levels.kind,
                "peripheral": levels.peripheral,
                "level": levels.level,
                "volts": levels.volts,
                "limit": levels.limit,
                "limit_volts": levels.limit_volts,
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
            Diagnostic::ChipCrashed {
                kind,
                pc,
                symbol,
                times,
                ..
            } => serde_json::json!({
                "kind": kind.name(),
                "pc": pc,
                "symbol": symbol,
                "times": times,
            }),
            Diagnostic::ChipStackOverflow { sp, pc, symbol, .. }
            | Diagnostic::ChipDataOverwritten { sp, pc, symbol, .. } => {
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
            Diagnostic::ChipFlashPin {
                pin, pc, symbol, ..
            } => serde_json::json!({ "pc": pc, "pin": pin, "symbol": symbol }),
            Diagnostic::ChipStrap { pin, high, .. } => {
                serde_json::json!({ "level": if *high { "high" } else { "low" }, "pin": pin })
            }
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
                if let Some(supply) = excursion.supply {
                    data["supply"] = serde_json::json!(supply.as_str());
                }
                data
            }
            Diagnostic::RatingVoltage(excursion) => {
                let mut data = serde_json::json!({
                    "high": excursion.high,
                    "low": excursion.low,
                    "over_ps": excursion.over_ps,
                    "peak": excursion.peak,
                    "peak_ps": excursion.peak_at,
                });
                if self.input_range() {
                    data["input_range"] = serde_json::json!(true);
                }
                if self.operating_supply() {
                    data["operating_supply"] = serde_json::json!(true);
                }
                if self.pulled_up() {
                    data["pulled_up"] = serde_json::json!(true);
                }
                data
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
            Diagnostic::RatingSupplyReversed(excursion) => {
                serde_json::json!({
                    "blocked": excursion.blocked,
                    "low": excursion.floor,
                    "over_ps": excursion.over_ps,
                    "peak_ps": excursion.peak_at,
                    "rated": excursion.rated,
                    "voltage": excursion.voltage,
                })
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

/// What a crash of `kind` says of the firmware.
fn crash_text(kind: Crash) -> &'static str {
    match kind.name() {
        "LoadProhibited" => "it read an address it may not read, as through a null pointer",
        "StoreProhibited" => "it wrote an address it may not write, as through a null pointer",
        "InstrFetchProhibited" => {
            "it ran on at an address that holds no code, as through a null function pointer"
        }
        "InstructionFetchError" => {
            "it ran on at an address that holds data, as through an overwritten function pointer"
        }
        "IntegerDivideByZero" => "it divided an integer by zero",
        "IllegalInstruction" => {
            "it ran an instruction the CPU does not have, as abort(), a failed assert, an uncaught C++ exception and a jump to no code do"
        }
        "Cp0Dis" => "it used the floating-point unit where it may not, as in an interrupt handler",
        "StackCanary" => "a task stored past the end of its stack",
        "InterruptWatchdog" => "interrupts were off, or one interrupt ran, for too long",
        "TaskWatchdog" => "a task kept the idle task from running for too long",
        "DebugException" => "it raised a debug exception that no debugger took",
        "Panic" => "ESP-IDF recorded a panic before it reset the chip",
        _ => "nothing in the firmware handles that CPU exception",
    }
}

/// ` in name+0x1c`, or nothing with no symbol.
fn symbol_text(symbol: &Option<String>) -> String {
    symbol
        .as_ref()
        .map(|name| format!(" in {name}"))
        .unwrap_or_default()
}

/// A rule or a feature as `data` names it.
fn rule_text(rule: &impl Serialize) -> String {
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

fn over_rating(
    excursion: &Excursion,
    unit: &str,
    namer: &dyn Fn(&Ref) -> String,
    time: &dyn Fn(u64) -> String,
) -> String {
    let Excursion {
        quantity,
        limit,
        peak,
        over_ps,
        basis,
        sample,
        held_ps,
        characterized,
        supply,
        ..
    } = excursion;
    let quantity = namer(quantity);
    let value = |v: f64| format!("{} {unit}", significant_text(v));
    let bound = if *characterized {
        format!("beyond the {} load its sheet characterizes", value(*limit))
    } else {
        format!("over its {} rating", value(*limit))
    };
    let advice = supply.map_or("", SupplyLoad::advice);
    let rating = format!("{bound}{}{advice}", for_time(time, *over_ps));
    match (basis, held_ps) {
        (_, Some(held)) => format!(
            "{quantity} is {} now, {bound}; it warns if held about {}",
            value(*sample),
            time(significant_ps(held.get()))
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

/// `value` and `limit` as a message prints one beside the other: to 3 significant digits, or
/// as many more as tell them apart, so a reading never prints as a limit it differs from.
pub(crate) fn apart(value: f64, limit: f64) -> (String, String) {
    /// The most digits that tell two different numbers apart.
    const MOST: usize = 17;
    let shown = |digits: usize| {
        [value, limit].map(|number| {
            let places = digits - 1;
            let rounded = format!("{number:.places$e}").parse().unwrap_or(number);
            let text = number_text(rounded);
            text.strip_suffix(".0").map(str::to_string).unwrap_or(text)
        })
    };
    let [value, limit] = (3..MOST)
        .map(shown)
        .find(|[a, b]| a != b || value == limit)
        .unwrap_or_else(|| shown(MOST));
    (value, limit)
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

/// ` for {over_ps}`, as `time` writes it, once a run has been over for some time. Nothing for an operating
/// point, which has no duration, or for a finding first over on the last accepted step.
fn for_time(time: &dyn Fn(u64) -> String, over_ps: Option<u64>) -> String {
    match over_ps {
        Some(over) if over > 0 => format!(" for {}", time(over)),
        _ => String::new(),
    }
}

fn outside_window(
    excursion: &VoltageExcursion,
    namer: &dyn Fn(&Ref) -> String,
    time: &dyn Fn(u64) -> String,
) -> String {
    let VoltageExcursion {
        pin,
        over,
        low,
        high,
        peak,
        over_ps,
        limit,
        ..
    } = excursion;
    let pin = namer(pin);
    if let (VoltageLimit::InputRange { with }, Some(high)) = (limit, high) {
        let peak = significant_text(*peak);
        let high = significant_text(*high);
        let held = for_time(time, *over_ps);
        return match with {
            Some(other) => format!(
                "{pin} and {} both reach {peak} V over the chip's ground{held}, above their {high} V input range, where the output is undefined",
                namer(other)
            ),
            None => format!(
                "{pin} reaches {peak} V over the chip's ground{held}, above its {high} V input range, where the output is undefined"
            ),
        };
    }
    if matches!(
        limit,
        VoltageLimit::Operating | VoltageLimit::OperatingSupply
    ) {
        return match (low, high) {
            (Some(low), Some(high)) => format!(
                "{pin} peaks at {} V, outside its {} V to {} V operating voltage{}",
                significant_text(*peak),
                significant_text(*low),
                significant_text(*high),
                for_time(time, *over_ps)
            ),
            (None, Some(high)) => format!(
                "{pin} reaches {} V over the chip's ground, above its {} V maximum operating supply{}",
                significant_text(*peak),
                significant_text(*high),
                for_time(time, *over_ps)
            ),
            (_, None) => unreachable!("an operating voltage below a floor is rating.supply_low"),
        };
    }
    if let (VoltageLimit::PulledUp, Some(high)) = (limit, high) {
        return format!(
            "{pin} reaches {} V over the chip's ground, above its {} V rating{}, because pull-up resistors to a higher voltage lift the module's own supply",
            significant_text(*peak),
            significant_text(*high),
            for_time(time, *over_ps)
        );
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
    let over = match (&excursion.pin, over) {
        (_, Some(over)) => format!(" over {}", namer(over)),
        (Ref::Quantity(..), None) => String::new(),
        _ => " over the chip's ground".into(),
    };
    format!(
        "{pin} reaches {} V{over}, outside {window}{}",
        significant_text(*peak),
        for_time(time, *over_ps)
    )
}

fn outside_temperature(
    excursion: &TemperatureExcursion,
    namer: &dyn Fn(&Ref) -> String,
    time: &dyn Fn(u64) -> String,
) -> String {
    format!(
        "{} sits at {} degC, outside its {} degC to {} degC operating temperature{}",
        namer(&excursion.part),
        significant_text(excursion.peak),
        significant_text(excursion.low),
        significant_text(excursion.high),
        for_time(time, excursion.over_ps)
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

fn supply_low(
    excursion: &SupplyExcursion,
    namer: &dyn Fn(&Ref) -> String,
    time: &dyn Fn(u64) -> String,
) -> String {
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
    let (voltage, min) = apart(*voltage, *min);
    format!(
        "{pin} supply drops to {voltage} V over the chip's ground, below its {min} V minimum{at_clock}{}",
        for_time(time, *over_ps)
    )
}

fn supply_reversed(
    excursion: &ReversedExcursion,
    namer: &dyn Fn(&Ref) -> String,
    time: &dyn Fn(u64) -> String,
) -> String {
    let ReversedExcursion {
        pin,
        floor,
        voltage,
        over_ps,
        blocked,
        rated,
        ..
    } = excursion;
    let pin = namer(pin);
    let floor = significant_text(*floor);
    let floor = if *rated {
        format!("its {floor} V floor")
    } else {
        format!("the {floor} V orbe allows a part that rates none")
    };
    let blocked = if *blocked {
        "; its series diode blocks the current, so the part does not work"
    } else {
        ""
    };
    format!(
        "{pin} supply is reversed, at {} V over its ground, below {floor}{}{blocked}",
        significant_text(*voltage),
        for_time(time, *over_ps)
    )
}

fn regulator_limit(
    excursion: &CurrentLimitExcursion,
    namer: &dyn Fn(&Ref) -> String,
    time: &dyn Fn(u64) -> String,
) -> String {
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
        for_time(time, *over_ps),
    )
}

fn undriven_net(
    undriven: &UndrivenNet,
    namer: &dyn Fn(&Ref) -> String,
    time: &dyn Fn(u64) -> String,
) -> String {
    let pin = namer(&undriven.pin);
    let net = namer(&undriven.net);
    // A board pin and its net often share a scene name.
    let on = if net == pin {
        String::new()
    } else {
        format!(" on {net}")
    };
    let at = time(undriven.at.as_ps());
    let over = time(undriven.over_ps);
    let volts = significant_text(undriven.volts);
    match undriven.rule {
        UndrivenRule::Gate | UndrivenRule::GateLightLoad => {
            let carried = undriven.amps.map_or(String::new(), |amps| {
                format!(
                    "; its transistor carried up to {} A in this run",
                    significant_text(amps)
                )
            });
            format!(
                "nothing drives the gate {pin}{on} for {over} from {at}, and the {volts} V the run shows there is not a real level{carried}"
            )
        }
        UndrivenRule::ClockedInput => {
            let clock = undriven.clock.as_ref().map(namer).unwrap_or_default();
            format!(
                "{clock} clocked {pin} in at {at}{on} with nothing driving it for {over} by then, and the {volts} V the run shows there is not a real level"
            )
        }
        UndrivenRule::AnalogRead => format!(
            "the firmware measured {pin}{on} at {at} with nothing driving it for {over} by then, and the {volts} V the run shows there is not a real level"
        ),
        UndrivenRule::AnalogReference => format!(
            "the firmware measured against {pin}{on} at {at} with nothing driving it for {over} by then, so its analog readings mean nothing; wire {pin} to a reference voltage, or measure against the supply with `analogReference(DEFAULT)`"
        ),
        UndrivenRule::AnalogInput => format!(
            "the converter measured {pin}{on} at {at} with nothing driving it for {over} by then, and the {volts} V the run shows there is not a real level; wire the sensor to {pin}"
        ),
    }
}

fn name_problem(problem: NameError) -> &'static str {
    match problem {
        NameError::Empty => "it is empty",
        NameError::TooLong => "it is longer than 64 bytes",
        NameError::BadChar => "it must be an ASCII letter, then letters, digits, or underscore",
        NameError::Reserved => "`net` is reserved",
    }
}

/// Which kind of excursion a `rating.current` or `rating.power` diagnostic is, since one
/// quantity can warn over now, on its sustained filter and on its peak limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RatingMode {
    None,
    OverNow,
    Peak,
    Sustained,
}

/// What tells two diagnostics apart when a run or a session lists them: their code, their refs,
/// the variant's own distinguishing detail, and a rating's mode.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub code: &'static str,
    pub refs: Vec<Ref>,
    pub detail: Cow<'static, str>,
    pub rating: RatingMode,
}

/// The [`Key::detail`] of a diagnostic from its serialized JSON (either raw engine JSON or a
/// session reply's). Kept right beside [`Diagnostic::key`] so both
/// tell the same diagnostics apart.
pub fn json_detail(code: &str, json: &serde_json::Value) -> String {
    let data = &json["data"];
    let str_at = |field: &str| data[field].as_str().unwrap_or_default().to_string();
    match code {
        "chip.protocol" | "net.slow_edge" => str_at("rule"),
        "chip.unmodeled_feature" => str_at("feature"),
        "chip.supply_low" => str_at("work"),
        "chip.glass_settings" => format!("start {}", data["start"]),
        "chip.crashed" => str_at("kind"),
        "chip.link_levels" => str_at("level"),
        "chip.input_level" => str_at("reads"),
        "net.undriven" => match data["rule"].as_str() {
            Some("gate" | "gate_light_load") => "gate".to_string(),
            Some(rule) => rule.to_string(),
            None => String::new(),
        },
        "chip.unsupported_setting" => match (data["peripheral"].as_str(), data["setting"].as_str())
        {
            (Some(p), Some(s)) => format!("{p}:{s}"),
            _ => String::new(),
        },
        "chip.strap" | "chip.flash_pin" => str_at("pin"),
        "chip.unmodeled_register" => match data["address"].as_u64() {
            Some(address) => format!("{address:#x}"),
            None => String::new(),
        },
        "rating.voltage" => {
            if data["input_range"] == true {
                "input_range".to_string()
            } else if data["operating_supply"] == true {
                "operating_supply".to_string()
            } else if data["pulled_up"] == true {
                "pulled_up".to_string()
            } else {
                String::new()
            }
        }
        "network.http" => format!(
            "{} {}{}",
            data["method"].as_str().unwrap_or_default(),
            data["host"].as_str().unwrap_or_default(),
            data["path"].as_str().unwrap_or_default()
        ),
        "network.tls" => str_at("host"),
        "network.dns" => str_at("name"),
        "network.unreachable" => str_at("ip"),
        _ => String::new(),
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
        for (index, feature) in Feature::ALL.into_iter().enumerate() {
            assert_eq!(feature.name(), rule_text(&feature));
            assert_eq!(Feature::named(&rule_text(&feature)), Some(feature));
            assert_eq!(feature.index(), index);
        }
        for work in [LowSupplyWork::Move, LowSupplyWork::BusCycle] {
            assert_eq!(work.name(), rule_text(&work));
            assert_eq!(LowSupplyWork::named(&rule_text(&work)), Some(work));
        }
    }

    #[test]
    fn key_distinguishes_every_multi_instance_warning_and_matches_json_detail() {
        let part: Ref = "#u1".parse().unwrap();
        let pin_a: Ref = "#u1.pin.A".parse().unwrap();
        let pin_b: Ref = "#u2.pin.B".parse().unwrap();
        let net: Ref = "#net.n1".parse().unwrap();
        let qty: Ref = "#led1.i".parse().unwrap();

        let assert_json_matches = |d: &Diagnostic| {
            let value = serde_json::to_value(d).unwrap();
            assert_eq!(
                json_detail(d.code(), &value),
                d.key().detail.as_ref(),
                "{d:?}"
            );
        };

        // Pairs on the same refs that must have distinct keys.
        let distinct_pairs: Vec<(Diagnostic, Diagnostic)> = vec![
            (
                Diagnostic::ChipUnmodeledFeature {
                    part: part.clone(),
                    at: Time::from_ps(1),
                    feature: Feature::ModuleEeprom,
                },
                Diagnostic::ChipUnmodeledFeature {
                    part: part.clone(),
                    at: Time::from_ps(2),
                    feature: Feature::Output32Khz,
                },
            ),
            (
                Diagnostic::ChipProtocol {
                    part: part.clone(),
                    at: Time::from_ps(1),
                    rule: ProtocolRule::InitWait,
                },
                Diagnostic::ChipProtocol {
                    part: part.clone(),
                    at: Time::from_ps(2),
                    rule: ProtocolRule::Font,
                },
            ),
            (
                Diagnostic::ChipSupplyLow {
                    part: part.clone(),
                    at: Time::from_ps(1),
                    work: LowSupplyWork::Move,
                },
                Diagnostic::ChipSupplyLow {
                    part: part.clone(),
                    at: Time::from_ps(2),
                    work: LowSupplyWork::BusCycle,
                },
            ),
            (
                Diagnostic::ChipGlassSettings {
                    part: part.clone(),
                    at: Time::from_ps(1),
                    start: 1,
                    wrong: 168,
                    settings: 168,
                    list: "glass_settings.h".into(),
                },
                Diagnostic::ChipGlassSettings {
                    part: part.clone(),
                    at: Time::from_ps(2),
                    start: 2,
                    wrong: 168,
                    settings: 168,
                    list: "glass_settings.h".into(),
                },
            ),
            (
                Diagnostic::ChipLinkLevels(Box::new(LinkLevels {
                    pin: pin_a.clone(),
                    other: pin_b.clone(),
                    net: net.clone(),
                    at: Time::from_ps(1),
                    peripheral: "SPI",
                    kind: LinkKind::Spi,
                    level: LinkLevel::High,
                    volts: 2.0,
                    limit: LinkLimit::Vih,
                    limit_volts: 3.0,
                })),
                Diagnostic::ChipLinkLevels(Box::new(LinkLevels {
                    pin: pin_a.clone(),
                    other: pin_b.clone(),
                    net: net.clone(),
                    at: Time::from_ps(2),
                    peripheral: "SPI",
                    kind: LinkKind::Spi,
                    level: LinkLevel::Low,
                    volts: 1.5,
                    limit: LinkLimit::Vil,
                    limit_volts: 1.0,
                })),
            ),
            (
                Diagnostic::ChipInputLevel(Box::new(InputLevel {
                    pin: pin_a.clone(),
                    at: Time::from_ps(1),
                    volts: 2.6,
                    kind: InputKind::Held,
                    under_high: false,
                    low: 1.0,
                    high: 3.0,
                    fall: 2.0,
                    rise: 2.5,
                })),
                Diagnostic::ChipInputLevel(Box::new(InputLevel {
                    pin: pin_a.clone(),
                    at: Time::from_ps(2),
                    volts: 1.8,
                    kind: InputKind::Held,
                    under_high: false,
                    low: 1.0,
                    high: 3.0,
                    fall: 2.0,
                    rise: 2.5,
                })),
            ),
            (
                Diagnostic::ChipUnmodeledRegister {
                    part: part.clone(),
                    at: Time::from_ps(1),
                    address: 0x66,
                    register: "OSCCAL".into(),
                    pc: 0x100,
                    app: false,
                    symbol: None,
                    write: true,
                    kept: false,
                },
                Diagnostic::ChipUnmodeledRegister {
                    part: part.clone(),
                    at: Time::from_ps(2),
                    address: 0xb8,
                    register: "TWBR".into(),
                    pc: 0x104,
                    app: false,
                    symbol: None,
                    write: true,
                    kept: false,
                },
            ),
            (
                Diagnostic::NetworkHttp {
                    at: Time::from_ps(1),
                    method: "GET".into(),
                    host: "example.test".into(),
                    path: "/a".into(),
                    status: 404,
                },
                Diagnostic::NetworkHttp {
                    at: Time::from_ps(2),
                    method: "GET".into(),
                    host: "example.test".into(),
                    path: "/b".into(),
                    status: 404,
                },
            ),
            (
                Diagnostic::NetworkTls {
                    at: Time::from_ps(1),
                    host: "a.test".into(),
                },
                Diagnostic::NetworkTls {
                    at: Time::from_ps(2),
                    host: "b.test".into(),
                },
            ),
            (
                Diagnostic::NetworkDns {
                    at: Time::from_ps(1),
                    part: Some(part.clone()),
                    name: "a.test".into(),
                },
                Diagnostic::NetworkDns {
                    at: Time::from_ps(2),
                    part: Some(part.clone()),
                    name: "b.test".into(),
                },
            ),
            (
                Diagnostic::NetworkUnreachable {
                    at: Time::from_ps(1),
                    part: Some(part.clone()),
                    ip: "1.2.3.4".into(),
                },
                Diagnostic::NetworkUnreachable {
                    at: Time::from_ps(2),
                    part: Some(part.clone()),
                    ip: "5.6.7.8".into(),
                },
            ),
            (
                Diagnostic::RatingCurrent(Box::new(Excursion {
                    quantity: qty.clone(),
                    limit: 0.02,
                    peak: 0.01,
                    peak_at: Time::from_ps(1),
                    first: Time::from_ps(1),
                    over_ps: Some(1),
                    basis: Basis::Sustained {
                        tau_ps: 1_000_000_000,
                        average: Average::Mean,
                    },
                    sample: 0.03,
                    held_ps: NonZeroU64::new(100),
                    characterized: false,
                    supply: None,
                })),
                Diagnostic::RatingCurrent(Box::new(Excursion {
                    quantity: qty.clone(),
                    limit: 0.02,
                    peak: 0.025,
                    peak_at: Time::from_ps(2),
                    first: Time::from_ps(1),
                    over_ps: Some(2),
                    basis: Basis::Sustained {
                        tau_ps: 1_000_000_000,
                        average: Average::Mean,
                    },
                    sample: 0.03,
                    held_ps: None,
                    characterized: false,
                    supply: None,
                })),
            ),
            (
                Diagnostic::RatingVoltage(Box::new(VoltageExcursion {
                    pin: pin_a.clone(),
                    over: None,
                    low: Some(-0.3),
                    high: Some(3.6),
                    peak: 4.0,
                    peak_at: Time::from_ps(1),
                    first: Time::from_ps(1),
                    over_ps: Some(1),
                    limit: VoltageLimit::Rated,
                })),
                Diagnostic::RatingVoltage(Box::new(VoltageExcursion {
                    pin: pin_a.clone(),
                    over: None,
                    low: Some(-0.3),
                    high: Some(3.6),
                    peak: 4.0,
                    peak_at: Time::from_ps(1),
                    first: Time::from_ps(1),
                    over_ps: Some(1),
                    limit: VoltageLimit::PulledUp,
                })),
            ),
        ];
        for (a, b) in &distinct_pairs {
            assert_eq!(a.code(), b.code());
            assert_eq!(a.refs(), b.refs());
            assert_ne!(a.key(), b.key(), "{a:?} vs {b:?}");
            assert_json_matches(a);
            assert_json_matches(b);
        }

        // A gate upgrading from GateLightLoad to Gate keeps the same key so probe updates replace it.
        let gate_light = Diagnostic::NetUndriven(Box::new(UndrivenNet {
            rule: UndrivenRule::GateLightLoad,
            pin: pin_a.clone(),
            net: net.clone(),
            at: Time::from_ps(1),
            over_ps: 1_000,
            volts: 0.0,
            amps: Some(0.001),
            clock: None,
        }));
        let gate_heavy = Diagnostic::NetUndriven(Box::new(UndrivenNet {
            rule: UndrivenRule::Gate,
            pin: pin_a.clone(),
            net: net.clone(),
            at: Time::from_ps(1),
            over_ps: 2_000,
            volts: 0.0,
            amps: Some(0.5),
            clock: None,
        }));
        assert_eq!(gate_light.key(), gate_heavy.key());
        assert_json_matches(&gate_light);
        assert_json_matches(&gate_heavy);

        // An ESP32-S3 notes every write to a register it keeps. A list names the register once.
        let write = |at| Diagnostic::ChipUnmodeledRegister {
            part: part.clone(),
            at: Time::from_ps(at),
            address: 0x600c_0000,
            register: "SYSTEM+0x00".into(),
            pc: 0x100,
            app: false,
            symbol: None,
            write: true,
            kept: true,
        };
        assert_eq!(write(10).key(), write(20).key());
        assert_json_matches(&write(10));

        // A repeated crash of the same kind keeps the same key.
        let crash_once = Diagnostic::ChipCrashed {
            part: part.clone(),
            at: Time::from_ps(1),
            kind: Crash::Exception("LoadProhibited"),
            pc: Some(0x100),
            app: false,
            symbol: None,
            times: 1,
        };
        let crash_twice = Diagnostic::ChipCrashed {
            part: part.clone(),
            at: Time::from_ps(1),
            kind: Crash::Exception("LoadProhibited"),
            pc: Some(0x100),
            app: false,
            symbol: None,
            times: 2,
        };
        assert_eq!(crash_once.key(), crash_twice.key());
        assert_json_matches(&crash_once);

        // The same start of one glass keeps the same key so it is told once.
        let glass_first = Diagnostic::ChipGlassSettings {
            part: part.clone(),
            at: Time::from_ps(1),
            start: 1,
            wrong: 168,
            settings: 168,
            list: "glass_settings.h".into(),
        };
        let glass_same_start = Diagnostic::ChipGlassSettings {
            part,
            at: Time::from_ps(2),
            start: 1,
            wrong: 87,
            settings: 168,
            list: "glass_settings.h".into(),
        };
        assert_eq!(glass_first.key(), glass_same_start.key());
        assert_json_matches(&glass_first);
    }

    #[test]
    fn rating_voltage_message_rounds_values_and_keeps_data_unrounded() {
        let diag = Diagnostic::RatingVoltage(Box::new(VoltageExcursion {
            over: None,
            pin: "#s3__mod__u1.pin.GPIO4".parse().unwrap(),
            low: Some(-0.3),
            high: Some(3.600019234965837),
            peak: 4.76227892536249,
            peak_at: Time::from_ps(1_000_000),
            first: Time::from_ps(1_000_000),
            over_ps: Some(4_562_490_689),
            limit: VoltageLimit::Rated,
        }));
        let value = serde_json::to_value(&diag).unwrap();
        assert_eq!(
            value["message"],
            "#s3__mod__u1.pin.GPIO4 reaches 4.76 V over the chip's ground, outside its -0.3 V to 3.6 V rating for 4562490689 ps"
        );
        assert_eq!(value["data"]["peak"], 4.76227892536249);
        assert_eq!(value["data"]["high"], 3.600019234965837);
        assert_eq!(value["data"]["low"], -0.3);

        let zero_floor = Diagnostic::RatingVoltage(Box::new(VoltageExcursion {
            over: None,
            pin: "#c1.pin.a".parse().unwrap(),
            low: Some(-0.0),
            high: None,
            peak: -0.0012345,
            peak_at: Time::ZERO,
            first: Time::ZERO,
            over_ps: None,
            limit: VoltageLimit::Rated,
        }));
        assert_eq!(
            zero_floor.message(),
            "#c1.pin.a reaches -0.00123 V over the chip's ground, outside its 0 V floor"
        );
    }

    /// A dip too short to hold a level reports the band's own edge, a hair under the minimum.
    #[test]
    fn a_supply_never_drops_to_its_own_minimum() {
        let low = Diagnostic::RatingSupplyLow(SupplyExcursion {
            pin: "#amp.pin.vcc".parse().unwrap(),
            min: 3.0,
            clock_hz: None,
            voltage: 2.99501,
            peak_at: Time::from_ps(9_500),
            first: Time::from_ps(8_500),
            over_ps: Some(1_000),
        });
        assert_eq!(
            low.message(),
            "#amp.pin.vcc supply drops to 2.995 V over the chip's ground, below its 3 V minimum for 1000 ps"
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
