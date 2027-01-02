use crate::{Drives, Duty, Levels, Pulses, Quantity, Readings, Spi, SpiPhase, Stop, Time};

/// Everything a device remembers. A clone is a checkpoint. The host keeps several copies of
/// each part's state and runs, rewinds and commits them. A move is not a checkpoint, so a
/// memory too large for the wasm stack lives behind a `Box` and [`clone`](Clone::clone) copies
/// its bytes. A device small enough to stay `Copy` still copies by value.
pub trait State: Clone + Send + 'static {
    /// Becomes `source`. The host copies a state only with this, and only onto a copy made
    /// before or after it. The whole state by default. A state that holds
    /// [`HeapPages`](crate::HeapPages) copies them with
    /// [`HeapPages::copy_from`](crate::HeapPages::copy_from), which skips the pages that match,
    /// and the rest whole.
    fn copy_from(&mut self, source: &Self) {
        *self = source.clone();
    }
}

/// A device on the circuit's clock. Each call reads nothing but the device and its arguments,
/// so two equal devices given the same calls stay equal.
///
/// The host keeps the contract the run depends on:
/// - `run_until(limit)` runs from the last time it reached and stops at the first time in
///   `(reached, limit]` where its drives may change or it samples, or returns `None` once it has
///   done everything up to `limit`. Two calls to `l1` then `l2` leave the state one call to `l2`
///   does. All of a time's effects are one stop.
/// - Only `run_until` changes the drives. What any other call causes comes at least 1 ps
///   later, at a stop.
/// - The host stamps the [`Draw`] it read at the device's last stop. A draw that another call
///   changes takes effect at a stop the host puts 1 ps after that call.
pub trait Device: State {
    /// What it shows besides its drives. Nothing, unless it says otherwise.
    const SHOWS: Shows = Shows::Nothing;
    /// The world quantities it reads with [`Cx::world`]. A scene with a part of this device
    /// declares each one. None, unless it says otherwise.
    const WORLD: &'static [Quantity] = &[];
    /// The live inputs it reads with [`Cx::input`], in index order. None, unless it says
    /// otherwise. At most [`Inputs::MAX`].
    const INPUTS: &'static [&'static str] = &[];
    /// Volt. The host stamps every output and [`Device::draw`] once the supply rises to this,
    /// both at 3 significant digits, and stamps every output off and
    /// [`Device::released_draw`] once it falls below
    /// [`RELEASE_SUPPLY_V`](Self::RELEASE_SUPPLY_V), until it rises to this again.
    /// [`Device::drive`] and [`Device::draw`] still report the powered levels. `None` drives
    /// at any supply.
    const MIN_SUPPLY_V: Option<f64> = None;
    /// Volt, at most [`MIN_SUPPLY_V`](Self::MIN_SUPPLY_V). `None` releases at
    /// [`MIN_SUPPLY_V`](Self::MIN_SUPPLY_V) itself, with no band between the two.
    const RELEASE_SUPPLY_V: Option<f64> = None;
    /// [`MIN_SUPPLY_V`](Self::MIN_SUPPLY_V) by default, so a device whose floor comes from its
    /// part params can override it.
    fn min_supply_v(&self) -> Option<f64> {
        Self::MIN_SUPPLY_V
    }
    /// [`RELEASE_SUPPLY_V`](Self::RELEASE_SUPPLY_V), or [`Device::min_supply_v`] without it.
    /// The host reads both once, at power-on.
    fn release_supply_v(&self) -> Option<f64> {
        Self::RELEASE_SUPPLY_V.or_else(|| self.min_supply_v())
    }
    /// The host reads this device's samples at every accepted step, so a supply it follows
    /// is the voltage of that step and not a clock of its own.
    const TRACKS_SUPPLY: bool = false;
    /// For a device with [`TRACKS_SUPPLY`](Self::TRACKS_SUPPLY) that holds a value read from its
    /// samples between landings: how far `volts`, its samples' volts on some solution, are from
    /// moving what it holds. Above 0 while a sample at `volts` would leave it as it is, and at
    /// or below 0 once it would take them. The host lands at the first picosecond of a step where
    /// this reaches 0, as it lands at a watch's flip, and samples the device there, so where a
    /// held value moves does not hang on where else the run lands. It reads the device as at its
    /// last landing, so it reads nothing but the device and `volts`. Infinite by default.
    fn margin(&self, _volts: &[f64]) -> f64 {
        f64::INFINITY
    }
    /// Parses the part's logic params. Electrical params never reach the device.
    fn new(params: &Params<'_>) -> Result<Self, Error>;
    /// The first time in `(reached, limit]` where the drives may change or a sample is due.
    /// `None` once everything up to `limit` is done.
    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop>;
    /// One drive per declared output, in declaration order.
    fn drive(&self) -> Drives;
    /// What it draws from its supply now. [`Draw::NONE`] unless it says otherwise.
    fn draw(&self) -> Draw {
        Draw::NONE
    }
    /// What it draws from its supply while its supply gate is off, when
    /// [`min_supply_v`](Self::min_supply_v) is `Some`. [`Draw::NONE`] by default. Once a start
    /// failed because the supply cannot carry [`draw`](Self::draw), as behind an open switch, the
    /// host stamps that in its place for the rest of the run. So `draw` after
    /// [`supply_released`](Self::supply_released) is what the device draws on powering up.
    fn released_draw(&self) -> Draw {
        Draw::NONE
    }
    /// Called as part of the supply gate switching from powered to released, when
    /// [`min_supply_v`](Self::min_supply_v) is `Some`. A device that resets on brown-out
    /// clears its state, drives and draw here so any immediate re-powering stamps the
    /// post-reset image with no 1 ps lag.
    fn supply_released(&mut self) {}
    /// Called as part of the supply gate switching from released to powered, when
    /// [`min_supply_v`](Self::min_supply_v) is `Some`, with the device's watch levels on the
    /// solve that crossed [`min_supply_v`](Self::min_supply_v), and again in later settle rounds
    /// of that same instant if those watch levels move. A device whose power-up drives depend on
    /// an input level initializes its power-up state and drives here with no propagation delay.
    fn supply_powered(&mut self, _levels: Levels) {}
    /// Its watches' levels from `at` on.
    fn input(&mut self, _cx: &mut Cx, _at: Time, _levels: Levels) {}
    /// The volts of each of its samples at its stop at `at`, in declaration order.
    fn sample(&mut self, _cx: &mut Cx, _at: Time, _volts: &[f64]) {}
    /// An event it declares, such as a touch, at `at`.
    fn event(&mut self, _cx: &mut Cx, _at: Time, _event: Event<'_>) {}
    /// What this device shows: [`SHOWS`](Self::SHOWS), unless its params size its screen, as a
    /// screen whose glass shows a window of its frame memory does. The host reads this and not
    /// the const. It is the same variant and kind as [`SHOWS`](Self::SHOWS).
    fn shows(&self) -> Shows {
        Self::SHOWS
    }
    /// What it shows now, the [`View`] that [`shows`](Self::shows) declares. The host reads it
    /// after a call that ran [`Cx::show`], and at the end of a run.
    fn view(&self) -> View<'_> {
        View::Nothing
    }
    /// The shaft angle in millidegrees at `at`, for a device that shows one. `None` when it
    /// shows nothing of the kind. A read can fall between stops, so this is the angle at the
    /// read and not the angle at the last stop.
    fn angle_at(&self, _at: Time) -> Option<i32> {
        None
    }
    /// What went through its serial shift register so far. `None` for a device with none.
    fn shifted(&self) -> Option<Shifted> {
        None
    }
    /// How the settings its glass needs stand, for a screen whose part gives their list. `None`
    /// for any other device.
    fn glass_check(&self) -> Option<GlassCheck<'_>> {
        None
    }
    /// Which of its samples the stop it waits at reads, bit `k` for sample `k`, so the host can
    /// tell when a conversion reads an input nothing drove. 0 by default.
    fn sampling(&self) -> u32 {
        0
    }
    /// Whether this device emits infrared light into the room.
    const IR_EMITTER: bool = false;
    /// Whether this device receives infrared light from the room.
    const IR_RECEIVER: bool = false;
    /// Whether this emitter's infrared carrier is on now.
    fn ir_on(&self) -> bool {
        false
    }
    /// The room's combined infrared light changed to `on` at `at`. Never changes drives directly.
    fn ir_light(&mut self, _at: Time, _on: bool) {}
}

/// The settings a screen's glass needs against the ones the firmware sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlassCheck<'a> {
    /// How many settings the glass needs.
    pub settings: usize,
    /// The starts that showed a picture with a setting missing or different, in time order.
    pub starts: &'a [WrongStart],
    /// The picture seen now came with a setting missing or different, and one still is.
    pub wrong_now: bool,
}

/// A start of a screen that showed a picture with settings its glass does not take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrongStart {
    /// When the first such picture was seen.
    pub at: Time,
    /// Which start of the screen that showed a picture in this run, from 1.
    pub start: u32,
    /// How many settings were missing or different.
    pub wrong: usize,
}

/// The bits a device's serial shift register took, whether from its pins or from a record,
/// counted from the start of the run and through a loss of power. The host tells from it which
/// bits the device acted on, so it can say what drove the data pin for each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shifted {
    /// How many bits it took.
    pub bits: u64,
    /// How many it had taken when it was last cleared.
    pub cleared: u64,
    /// How many the register had taken in when it last latched.
    pub latched: u64,
}

impl Shifted {
    /// The register is cleared, so it holds none of the bits it took.
    pub fn clear(&mut self) {
        self.cleared = self.bits;
    }
}

/// A device's draw from its supply: `amps` from its supply pin into its ground pin while the
/// supply is at or above `holds_above_v`. Below that it fades smoothly to none at 0 V, so it
/// never pulls the supply below its ground. The host stamps it with its slope.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw {
    /// Ampere, at least 0.
    pub amps: f64,
    /// Volt, greater than 0.
    pub holds_above_v: f64,
}

impl Draw {
    /// No draw.
    pub const NONE: Draw = Draw {
        amps: 0.0,
        holds_above_v: 1.0,
    };

    /// The current at a supply of `volts`, and its slope in siemens. A cubic ramp,
    /// `3 x^2 - 2 x^3` of `amps` with `x = volts / holds_above_v`, joins none at 0 V to all of
    /// it at `holds_above_v`, with no step in the current or its slope at either end.
    pub fn at(&self, volts: f64) -> (f64, f64) {
        let x = volts / self.holds_above_v;
        if x <= 0.0 {
            (0.0, 0.0)
        } else if x >= 1.0 {
            (self.amps, 0.0)
        } else {
            let ramp = x * x * (3.0 - 2.0 * x);
            let slope = 6.0 * x * (1.0 - x) / self.holds_above_v;
            (self.amps * ramp, self.amps * slope)
        }
    }
}

/// What a device shows besides its drives. Its [`Device::view`] is the matching [`View`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shows {
    Nothing,
    /// A chain of LEDs. `kind` names the chain, such as `ws2812`, and `order` names its bytes,
    /// such as `grb`.
    Leds {
        kind: &'static str,
        order: &'static str,
    },
    /// A screen of `width` by `height` pixels whose frame memory holds each pixel in `format`:
    /// `rgb565`, two bytes a pixel, rows top to bottom and each row left to right, or `mono-pages`,
    /// one bit a pixel in pages of 8 rows, where byte `page * width + column` holds rows
    /// `8 * page` to `8 * page + 7`, bit 0 the top one. `kind` names its controller, such as
    /// `st77916` or `ssd1306`. A controller whose glass shows a window of a larger frame memory,
    /// as an `st7789`'s does, gives its glass here and its whole frame memory in its view, and
    /// its kind says how large that memory is.
    Screen {
        kind: &'static str,
        width: u16,
        height: u16,
        format: &'static str,
    },
    /// A shaft angle. [`View::Degrees`] is that angle in millidegrees.
    Angle,
}

/// What a device shows now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View<'a> {
    Nothing,
    /// Three bytes per LED, LED 0 first, in the declared order.
    Leds(&'a [u8]),
    /// The frame memory in the declared format, and the panel's state.
    Screen {
        frame: &'a [u8],
        panel: Panel,
        /// A count the device moves on each write to its frame memory and on nothing else, or
        /// `None` when it keeps none. A reader that saw a count has seen this frame memory, so
        /// it need not read the frame again.
        generation: Option<u64>,
    },
    /// The shaft angle in millidegrees. On a servo 0 is one end of the travel and 180_000 the
    /// other. On an encoder it is unbounded, positive clockwise from where the shaft started.
    Degrees(i32),
}

/// A screen controller's state besides its frame memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Panel {
    /// The display is on.
    pub on: bool,
    pub inverted: bool,
    /// Its reset pin reads low.
    pub reset: bool,
    pub asleep: bool,
    /// The controller's own settings, such as the ST77916's `madctl` or the SSD1306's
    /// `contrast`: what a reader needs besides the flags to draw the glass from the frame memory.
    pub settings: Settings,
    /// How many registers hold a write it stores and does not run.
    pub registers: u16,
    /// The last duty its backlight pin took, `None` before the first and after the chip's pin
    /// stops carrying the PWM.
    pub backlight: Option<Duty>,
}

/// A screen controller's own settings, each a name and a value, in the order the controller
/// declares them. At most [`Settings::MAX`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    names: &'static [&'static str],
    values: [u32; Settings::MAX],
}

impl Settings {
    /// The most settings a panel carries.
    pub const MAX: usize = 12;

    /// `values[k]` is the setting `names[k]`. Panics when there are more than
    /// [`MAX`](Self::MAX).
    pub const fn new<const N: usize>(
        names: &'static [&'static str; N],
        values: [u32; N],
    ) -> Settings {
        assert!(N <= Settings::MAX, "a panel carries at most 12 settings");
        let mut all = [0; Settings::MAX];
        let mut k = 0;
        while k < N {
            all[k] = values[k];
            k += 1;
        }
        Settings { names, values: all }
    }

    /// The value of the setting `name`.
    pub fn get(&self, name: &str) -> Option<u32> {
        self.iter()
            .find(|&(setting, _)| setting == name)
            .map(|(_, value)| value)
    }

    /// Each setting and its value, in declaration order.
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, u32)> + '_ {
        self.names.iter().copied().zip(self.values)
    }
}

/// A map of each name to its value, in declaration order.
#[cfg(feature = "serde")]
impl serde::Serialize for Settings {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.names.len()))?;
        for (name, value) in self.iter() {
            map.serialize_entry(name, &value)?;
        }
        map.end()
    }
}

/// A pixel write a screen closed: its window, both ends included, before any mirroring, the
/// bytes it took, and the first 8 bytes of their SHA-256, as [`Sha256`](crate::Sha256) makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drawn {
    pub x0: u16,
    pub y0: u16,
    pub x1: u16,
    pub y1: u16,
    pub bytes: u64,
    pub hash: [u8; 8],
}

/// A device that is an I2C target. The host runs the bus: it watches SCL and SDA, matches the
/// address the device declares, drives SDA for each ACK and each read bit, and holds SDA's
/// timing. The device sees only transfers and bytes.
pub trait I2cTarget: Device {
    /// Whether this target answers its address. A target that is not awake leaves the address
    /// unacknowledged, and the host calls nothing else for that transfer. Awake, unless it
    /// says otherwise.
    fn awake(&self) -> bool {
        true
    }
    /// The master addressed this target, to write to it or to read from it.
    fn start(&mut self, _cx: &mut Cx, _at: Time, _dir: Dir) {}
    /// A byte the master wrote. The host ACKs it on [`Ack::Yes`].
    fn write(&mut self, cx: &mut Cx, at: Time, byte: u8) -> Ack;
    /// The next byte the master reads.
    fn read(&mut self, cx: &mut Cx, at: Time) -> u8;
    /// The master's ACK after a read byte. `more` is whether it asked for another byte.
    fn master_ack(&mut self, _cx: &mut Cx, _at: Time, _more: bool) {}
    /// A STOP.
    fn stop(&mut self, _cx: &mut Cx, _at: Time) {}
    /// Its supplies are up and the pin that holds its bus in reset is low, so it answers
    /// nothing, and the master talked to it all the same, in the way `talk` says.
    fn talked_while_held(&mut self, _cx: &mut Cx, _at: Time, _talk: Talk) {}
    /// The master addressed the chip that sits beside this one on its module and that nothing
    /// models, at the address the host was given for it. Nothing answers it.
    fn talked_beside(&mut self, _cx: &mut Cx, _at: Time) {}
}

/// How a master talked to an [`I2cTarget`] whose bus is held in reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Talk {
    /// It sent the target's own address on I2C.
    Address,
    /// It clocked the pins as SPI does: while the pin was pulled low for the transfer, or in a
    /// run of clocks with no START.
    Spi,
}

/// A device on a 1-Wire bus. The host runs the open-drain `DQ` line: it detects reset pulses,
/// drives presence pulses and read-0 slots, and samples write slots. The device sees resets and
/// logical bits.
pub trait OneWireTarget: Device {
    /// The master held `DQ` low for a reset pulse (`>= 300 us`) and released it at `at`. Returns
    /// whether this target answers with a presence pulse.
    fn reset(&mut self, cx: &mut Cx, at: Time) -> bool;
    /// What this target expects on the next time slot.
    fn next_slot(&self) -> Slot;
    /// A write time slot delivered `bit` at `at`.
    fn write_bit(&mut self, cx: &mut Cx, at: Time, bit: bool);
    /// The read time slot whose bit [`next_slot`](Self::next_slot) supplied ended at `at`.
    fn read_done(&mut self, cx: &mut Cx, at: Time);
}

/// A device on a pulsed line. The host watches the line, times each level, and calls the device
/// when a level ends. The device sees the level and how long it held.
///
/// A device whose line is [`OPEN_DRAIN`](Self::OPEN_DRAIN) also answers on it: it queues a train
/// with [`Cx::pulses`], and the host plays it. The host pulls the line low for each low level
/// and releases it for each high one, and the line rises as its pull-up and its load let it.
pub trait PulseTarget: Device {
    /// The level the line rests at, and how long it holds that level before it is idle.
    const IDLE: Idle;
    /// Whether the device pulls its line low through an open drain, ahead of its own outputs in
    /// the image. It does not, unless it says so.
    const OPEN_DRAIN: bool = false;
    /// A level that held for `width` picoseconds ended at `at`.
    fn pulse(&mut self, cx: &mut Cx, at: Time, level: bool, width: u64);
    /// The line has held `level`, [`IDLE`](Self::IDLE)'s level, for its time, at `at`. A line
    /// that rests from power-on is not idle: the host times it from the first change to it.
    fn idle(&mut self, _cx: &mut Cx, _at: Time, _level: bool) {}
}

/// A device that is an SPI target. The host takes each transaction whose CS and SCLK sit on the
/// device's pins, checks that each lane it used sits on the device's own data pin, and holds the
/// bus while the device is in reset. The device sees whole transactions, and answers each byte
/// the host reads on MISO before the transaction ends.
pub trait SpiTarget: Device {
    /// A transaction that ended at `at`, after the host asked for each byte it reads.
    fn transaction(&mut self, cx: &mut Cx, at: Time, spi: &Spi);
    /// The byte it shifts out on MISO after `phases` and `index` bytes of the data stage, and
    /// `data`, the bytes the host sent before it. In a full-duplex transaction the byte goes out
    /// beside data byte `index`, so `data` is `index` bytes long. In a read phase it follows all
    /// the data. The host asks for each byte it reads once, in order, at or before the
    /// transaction's end. `None` leaves MISO to the host, which reads `0xFF` there. A device
    /// that never answers keeps the default.
    fn answer(
        &mut self,
        _cx: &mut Cx,
        _at: Time,
        _phases: &[SpiPhase],
        _data: &[u8],
        _index: usize,
    ) -> Option<u8> {
        None
    }
}

/// A device with a PWM input pin. The host gives it each duty a chip sets on that pin.
pub trait DutyTarget: Device {
    /// The duty set at `at`, or `None` when the chip's pin stopped carrying the PWM at `at`
    /// and the pin is a plain level again.
    fn duty(&mut self, cx: &mut Cx, at: Time, duty: Option<Duty>);
}

/// When a pulsed line is idle: after it holds `level` for `after` picoseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Idle {
    pub level: bool,
    pub after: u64,
}

/// Which way a transfer goes, from the master's side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Write,
    Read,
}

/// Whether a target takes a written byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ack {
    Yes,
    No,
}

/// What a [`OneWireTarget`] expects on the next 1-Wire time slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// A write time slot from the master: the host delivers the bit to
    /// [`OneWireTarget::write_bit`].
    Write,
    /// A read time slot from the master: the host answers with the given bit (pulling `DQ` low
    /// for `false`, leaving `DQ` released for `true`) and calls [`OneWireTarget::read_done`]
    /// when the slot ends.
    Read(bool),
    /// The target is idle or deselected and ignores time slots until the next bus reset.
    Ignore,
}

/// The value of each live input a device reads at one call's time, in [`Device::INPUTS`] order.
/// The host fills one for every call on a device whose [`Device::INPUTS`] is non-empty, up to
/// [`Inputs::MAX`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inputs {
    values: [f64; Inputs::MAX],
    mask: u8,
}

impl Inputs {
    /// The most live inputs a device declares.
    pub const MAX: usize = 8;

    /// No live input read.
    pub const NONE: Inputs = Inputs {
        values: [0.0; Inputs::MAX],
        mask: 0,
    };

    /// These inputs, and input `index` at `value`. Panics when `index` is at least
    /// [`MAX`](Self::MAX).
    pub const fn with(mut self, index: usize, value: f64) -> Inputs {
        assert!(
            index < Inputs::MAX,
            "a device declares at most 8 live inputs"
        );
        self.values[index] = value;
        self.mask |= 1 << index;
        self
    }

    /// The value at `index`, when set.
    pub const fn get(&self, index: usize) -> Option<f64> {
        if index < Inputs::MAX && (self.mask & (1 << index)) != 0 {
            Some(self.values[index])
        } else {
            None
        }
    }
}

impl Default for Inputs {
    fn default() -> Self {
        Inputs::NONE
    }
}

/// What a device may do during a call besides change its own state, and what it reads of the
/// world. The host fills it before every call and reads it after.
///
/// [`world`](Cx::world) reads a quantity the device declares. [`broke`](Cx::broke) names a rule
/// of the device's protocol and the time, [`unmodeled`](Cx::unmodeled) a feature the model does
/// not run, and [`supply_low`](Cx::supply_low) work done under the part's minimum supply. The
/// first call of `broke` and of `supply_low` wins, and each feature `unmodeled` names is kept.
/// [`show`](Cx::show) says what an LED chain shows changed.
/// [`drew`](Cx::drew) is a pixel write a screen closed. [`pulses`](Cx::pulses) queues a train
/// on an open-drain line. [`passes`](Cx::passes) says the device's output runs as messages in
/// this call, and [`pass`](Cx::pass) hands an edge on to it.
#[derive(Clone, Debug, Default)]
pub struct Cx {
    world: Readings,
    inputs: Inputs,
    broken: Option<(&'static str, Time)>,
    unmodeled: Option<(&'static str, Time)>,
    /// Each feature after the first. One register write can turn on several.
    more_unmodeled: Vec<(&'static str, Time)>,
    supply_low: Option<(&'static str, Time)>,
    shown: bool,
    drawn: Option<Drawn>,
    queued: Option<(Time, Pulses)>,
    passes: bool,
    passed: Option<(Time, bool)>,
}

impl Cx {
    /// A call in which the device reads `world`.
    pub fn new(world: Readings) -> Cx {
        Cx {
            world,
            ..Cx::default()
        }
    }

    /// This call, with `inputs` as the device's live inputs at the call's time.
    pub fn with_inputs(mut self, inputs: Inputs) -> Cx {
        self.inputs = inputs;
        self
    }

    /// This call, marked as one whose output edges go on as messages. The host marks each
    /// [`PulseTarget`] call it makes from a record, and each call on a device whose output's
    /// line holds nothing but parts that take messages.
    pub fn passing(mut self) -> Cx {
        self.passes = true;
        self
    }

    /// Whether the device hands its output's edges on with [`pass`](Self::pass) in this call,
    /// and drives no pin. A record lands at its end, so the call's time may be before the
    /// device's own, and an edge it started on a pin would start in the past.
    pub fn passes(&self) -> bool {
        self.passes
    }

    /// The value of `quantity`, in its unit, at the call's time: after every change strictly
    /// before it. In `run_until`, the value holds from the time the device reached to the
    /// limit, since a change of a quantity it reads stops every run there. Panics on a quantity
    /// the device does not declare in [`Device::WORLD`].
    pub fn world(&self, quantity: Quantity) -> f64 {
        self.world.get(quantity).unwrap_or_else(|| {
            panic!(
                "a device reads only a quantity it declares, not {}",
                quantity.name()
            )
        })
    }

    /// The value of declared live input `index` (in [`Device::INPUTS`] order), in its SI unit,
    /// at the call's time: after every change strictly before it. A bool input reads `0.0` or
    /// `1.0`. In `run_until`, the value holds from the time the device reached to the limit,
    /// since a change of any of its live inputs stops every run there. Panics on an index the
    /// device does not declare in [`Device::INPUTS`].
    pub fn input(&self, index: usize) -> f64 {
        self.inputs.get(index).unwrap_or_else(|| {
            panic!("a device reads only a live input it declares, not index {index}")
        })
    }

    /// The rule `rule` broke at `at`. A later call in this same `Cx` changes nothing. The host
    /// knows each rule by name and stops on one it does not know.
    pub fn broke(&mut self, rule: &'static str, at: Time) {
        if self.broken.is_none() {
            self.broken = Some((rule, at));
        }
    }

    /// The firmware used `feature` at `at`, which the part has and the model does not run. A
    /// later call that names the same feature in this same `Cx` changes nothing. The host knows
    /// each feature by name and stops on one it does not know.
    pub fn unmodeled(&mut self, feature: &'static str, at: Time) {
        if self.unmodeled.is_none() {
            self.unmodeled = Some((feature, at));
        } else if self.every_unmodeled().all(|(name, _)| name != feature) {
            self.more_unmodeled.push((feature, at));
        }
    }

    /// The part did `work` at `at` on a supply under its minimum operating voltage. A later call
    /// in this same `Cx` changes nothing. The host knows each kind of work by name and stops on
    /// one it does not know.
    pub fn supply_low(&mut self, work: &'static str, at: Time) {
        if self.supply_low.is_none() {
            self.supply_low = Some((work, at));
        }
    }

    /// What the device shows changed during this call. The host reads [`Device::view`] after
    /// it, at the call's time. A device that shows nothing never calls this.
    pub fn show(&mut self) {
        self.shown = true;
    }

    /// A screen closed the pixel write `drawn` during this call, at the call's time. A call
    /// closes at most one.
    pub fn drew(&mut self, drawn: Drawn) {
        assert!(
            self.drawn.is_none(),
            "a call closes at most one pixel write"
        );
        self.drawn = Some(drawn);
    }

    /// Queues `train` on the device's open-drain line from `start`, after the call's time and
    /// after the last train it queued has ended. A low level pulls the line low and a high one
    /// releases it. The line is released after the train, so `train.idle` is high. A call
    /// queues at most one.
    pub fn pulses(&mut self, start: Time, train: Pulses) {
        assert!(self.queued.is_none(), "a call queues at most one train");
        assert!(train.idle, "an open-drain line is released after its train");
        self.queued = Some((start, train));
    }

    /// The device's output goes to `level` at `at`. `at` may be before the time the run has
    /// reached, since a record lands at its end. The host gathers these edges and sends them as
    /// a `Pulses` record of the device's own, on its output's net, so a part on that net takes
    /// them as it takes a chip's. Only a call that [`passes`](Self::passes) hands an edge on,
    /// and at most one.
    pub fn pass(&mut self, at: Time, level: bool) {
        assert!(self.passes, "only a call that passes hands an edge on");
        assert!(self.passed.is_none(), "a call passes at most one edge");
        self.passed = Some((at, level));
    }

    /// The first rule named in this call, and its time.
    pub fn broken(&self) -> Option<(&'static str, Time)> {
        self.broken
    }

    /// The first feature the model does not run named in this call, and its time.
    pub fn first_unmodeled(&self) -> Option<(&'static str, Time)> {
        self.unmodeled
    }

    /// Each feature the model does not run named in this call, and its time, in the order named.
    pub fn every_unmodeled(&self) -> impl Iterator<Item = (&'static str, Time)> + '_ {
        (self.unmodeled.iter()).chain(&self.more_unmodeled).copied()
    }

    /// The first work under the minimum supply named in this call, and its time.
    pub fn first_supply_low(&self) -> Option<(&'static str, Time)> {
        self.supply_low
    }

    /// Whether this call ran [`show`](Self::show).
    pub fn shown(&self) -> bool {
        self.shown
    }

    /// The pixel write this call closed.
    pub fn drawn(&self) -> Option<Drawn> {
        self.drawn
    }

    /// The train this call queued, and its start.
    pub fn queued(&self) -> Option<&(Time, Pulses)> {
        self.queued.as_ref()
    }

    /// The edge this call passed, and its time.
    pub fn passed(&self) -> Option<(Time, bool)> {
        self.passed
    }
}

/// A value of a param or an event field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Int(i64),
    Bool(bool),
}

/// Named values in the order a device declares them.
#[derive(Clone, Copy, Debug)]
pub struct Fields<'a>(&'a [(&'a str, Value)]);

impl<'a> Fields<'a> {
    pub const NONE: Fields<'static> = Fields(&[]);

    pub const fn new(fields: &'a [(&'a str, Value)]) -> Fields<'a> {
        Fields(fields)
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        self.0
            .iter()
            .find(|(field, _)| *field == name)
            .map(|&(_, value)| value)
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        match self.get(name)? {
            Value::Int(value) => Some(value),
            Value::Bool(_) => None,
        }
    }

    pub fn bool(&self, name: &str) -> Option<bool> {
        match self.get(name)? {
            Value::Bool(value) => Some(value),
            Value::Int(_) => None,
        }
    }
}

/// A part's logic params, which [`Device::new`] parses.
pub type Params<'a> = Fields<'a>;

/// Why [`Device::new`] refused a part's params, in words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error(pub &'static str);

/// Something that happens to a device from outside the circuit.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Event<'a> {
    /// One of the events the device declares, such as a touch, with its fields. The host has
    /// checked each field against the declaration.
    Declared { name: &'a str, fields: Fields<'a> },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_broken_rule_wins_and_a_show_stays_shown() {
        let mut cx = Cx::default();
        assert_eq!(cx.broken(), None);
        assert!(!cx.shown());
        cx.broke("bit", Time::from_ps(3));
        cx.broke("other", Time::from_ps(4));
        assert_eq!(cx.broken(), Some(("bit", Time::from_ps(3))));
        cx.unmodeled("fifo", Time::from_ps(5));
        cx.unmodeled("dmp", Time::from_ps(6));
        cx.unmodeled("fifo", Time::from_ps(6));
        assert_eq!(cx.first_unmodeled(), Some(("fifo", Time::from_ps(5))));
        let every: Vec<_> = cx.every_unmodeled().collect();
        assert_eq!(
            every,
            [("fifo", Time::from_ps(5)), ("dmp", Time::from_ps(6))]
        );
        cx.supply_low("move", Time::from_ps(7));
        assert_eq!(cx.first_supply_low(), Some(("move", Time::from_ps(7))));
        assert_eq!(cx.broken(), Some(("bit", Time::from_ps(3))));
        cx.show();
        assert!(cx.shown());
        assert_eq!(cx.drawn(), None);
        let drawn = Drawn {
            x0: 1,
            y0: 2,
            x1: 3,
            y1: 4,
            bytes: 18,
            hash: [9; 8],
        };
        cx.drew(drawn);
        assert_eq!(cx.drawn(), Some(drawn));
    }

    #[test]
    fn a_draw_ramps_from_none_at_0_v_to_all_of_it_at_its_hold() {
        let draw = Draw {
            amps: 0.6,
            holds_above_v: 3.7,
        };
        assert_eq!(draw.at(-1.0), (0.0, 0.0));
        assert_eq!(draw.at(0.0), (0.0, 0.0));
        assert_eq!(draw.at(3.7), (0.6, 0.0));
        assert_eq!(draw.at(5.0), (0.6, 0.0));
        let (half, slope) = draw.at(1.85);
        assert!((half - 0.3).abs() < 1e-15, "{half}");
        assert!((slope - 1.5 * 0.6 / 3.7).abs() < 1e-15, "{slope}");
        let h = 1e-6;
        for volts in [0.1, 1.0, 2.0, 3.0, 3.6] {
            let (up, down) = (draw.at(volts + h).0, draw.at(volts - h).0);
            let slope = draw.at(volts).1;
            assert!(
                ((up - down) / (2.0 * h) - slope).abs() < 1e-8,
                "at {volts} V"
            );
            assert!(up >= down, "at {volts} V");
        }
    }
}
