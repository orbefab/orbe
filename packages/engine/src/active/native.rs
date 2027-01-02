//! A device on the `orbe-model` contract, as a core. [`Native`] runs a device linked into the
//! engine beside the host engines of the buses it declares.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use orbe_model::{
    Cx, Device, Draw, Drawn, Drive, Drives, Event, GlassCheck, Inputs, Levels, Pulses, Quantity,
    Readings, Shifted, Shows, Stop, Time, View,
};

use super::pulse::Relay;
use crate::device::{LiveInputs, NO_INPUTS};
use crate::diagnostic::{Feature, LowSupplyWork, ProtocolRule};
use crate::link::{Answers, LinkRow, Record};
use crate::world::World;

/// What a device reads from the netlist during one call: the room's world and this part's own
/// live-input schedules.
#[derive(Clone, Copy)]
pub(crate) struct Env<'a> {
    pub(crate) world: &'a World,
    pub(crate) inputs: &'a LiveInputs,
}

impl<'a> Env<'a> {
    pub(crate) const fn new(world: &'a World, inputs: &'a LiveInputs) -> Env<'a> {
        Env { world, inputs }
    }

    pub(crate) const fn world_only(world: &'a World) -> Env<'a> {
        Env {
            world,
            inputs: &NO_INPUTS,
        }
    }
}

/// A device's core, with the contract every `Core` keeps. Each call that reaches the device
/// takes `env`, and the device reads the world quantities and live inputs it declares at the
/// call's time.
pub(crate) trait Hosted: Send + fmt::Debug {
    fn run_until(&mut self, env: Env<'_>, limit: Time) -> Option<Stop>;
    fn drive(&self) -> &[Drive];
    /// [`orbe_model::Device::MIN_SUPPLY_V`] for this device.
    fn min_supply_v(&self) -> Option<f64>;
    /// [`orbe_model::Device::release_supply_v`] for this device.
    fn release_supply_v(&self) -> Option<f64>;
    /// The device's draw at its last stop, which the stamp reads.
    fn draw(&self) -> Draw;
    /// [`orbe_model::Device::released_draw`] for this device.
    fn released_draw(&self) -> Draw;
    /// Resets the device, its port and its cached image as part of a supply-gate release.
    fn supply_released(&mut self);
    /// Initializes the device and its cached image as part of a supply-gate power-up.
    fn supply_powered(&mut self, levels: Levels);
    fn sample(&mut self, env: Env<'_>, at: Time, volts: &[f64]);
    fn input(&mut self, env: Env<'_>, at: Time, levels: &[bool]);
    fn event(&mut self, env: Env<'_>, at: Time, event: Event<'_>);
    /// One call per landing. The port walks each record on the concrete device, and drives
    /// each byte the device answers into `answers`.
    fn take(&mut self, env: Env<'_>, at: Time, records: &[LinkRow], answers: &mut Answers);
    /// The part sent by `by`, no later than `at`, of one record that is still coming. The rest
    /// of it is taken when it lands, or by a later cut.
    fn cut(&mut self, env: Env<'_>, at: Time, by: Time, record: &Record);
    /// What its port passes on from its line to the device's output, when it passes edges on.
    fn relay(&self) -> Option<&Relay>;
    fn relay_mut(&mut self) -> Option<&mut Relay>;
    /// Only another device's relay feeds its line, which then brings records alone.
    fn link(&mut self);
    /// Idles such a line at `at`, a stop of this device, if it still rests there. The records
    /// the device before it sends by `at` come first, since an edge in them ends the rest.
    fn idle_linked(&mut self, env: Env<'_>, at: Time);
    /// Such a line stands at `level`, after a record its port did not take.
    fn stands_at(&mut self, level: bool);
    /// The world quantities the device reads.
    fn reads(&self) -> &'static [Quantity];
    /// The live inputs the device reads, in index order.
    fn inputs(&self) -> &'static [&'static str];
    /// The records its port sent that it still holds, in the order it sent them.
    fn records(&self) -> &[Record];
    /// Hands over and drops each record it holds that ended at or before `through`.
    fn drain_records(&mut self, through: Time, sent: &mut dyn FnMut(Record));
    /// The records its port started by `at` and has not ended, when its stops up to `at` are
    /// done.
    fn in_flight(&self, at: Time) -> Vec<Record>;
    /// Hands over and drops each pixel write it closed, with its time, in the order it closed
    /// them.
    fn drain_rows(&mut self, sent: &mut dyn FnMut(Time, Drawn));
    /// What the device shows, as it declares.
    fn shows(&self) -> Shows;
    /// What the device shows now.
    fn view(&self) -> View<'_>;
    /// [`orbe_model::Device::TRACKS_SUPPLY`].
    fn tracks_supply(&self) -> bool {
        false
    }
    /// [`orbe_model::Device::margin`].
    fn margin(&self, _volts: &[f64]) -> f64 {
        f64::INFINITY
    }
    /// [`orbe_model::Device::angle_at`].
    fn angle_at(&self, _at: Time) -> Option<i32> {
        None
    }
    /// [`orbe_model::Device::shifted`].
    fn shifted(&self) -> Option<Shifted> {
        None
    }
    /// [`orbe_model::Device::glass_check`].
    fn glass_check(&self) -> Option<GlassCheck<'_>> {
        None
    }
    /// [`orbe_model::Device::sampling`].
    fn sampling(&self) -> u32 {
        0
    }
    /// Each time what an LED chain shows changed, in time order. A core keeps every one only
    /// once [`keep_shown`](Self::keep_shown) asked it to, and otherwise the last alone.
    fn shown(&self) -> Vec<Shown>;
    /// When what an LED chain shows last latched. `None` before the first latch or after power
    /// loss cleared it.
    fn latched(&self) -> Option<Time>;
    /// Keeps every change of what an LED chain shows, for a run that writes them.
    fn keep_shown(&mut self);
    /// Each rule its port or its device saw broken, at the first time.
    fn broke(&self) -> Vec<(ProtocolRule, Time)>;
    /// Each feature its device has and does not run that the firmware used, at the first time.
    fn unmodeled(&self) -> Vec<(Feature, Time)>;
    /// The first work its device did under the part's minimum supply.
    fn supply_low(&self) -> Option<(LowSupplyWork, Time)>;
    /// The first record its port dropped because a lane sat on another net than its pin, and
    /// that record's sender, an index in the run's senders.
    fn miswired(&self) -> Option<(Time, u16)>;
    /// The I2C bus its port hosts, when the device is an I2C target.
    fn i2c_bus(&self) -> Option<super::i2c::Bus> {
        None
    }
    /// Whether this device emits infrared light into the room.
    fn ir_emitter(&self) -> bool {
        false
    }
    /// Whether this device receives infrared light from the room.
    fn ir_receiver(&self) -> bool {
        false
    }
    /// Whether this infrared emitter's carrier is currently on.
    fn ir_on(&self) -> bool {
        false
    }
    /// Delivers the room's combined infrared light state at `at` to a receiver.
    fn ir_light(&mut self, _at: Time, _on: bool) {}
    fn i2c_answered(&self) -> bool {
        false
    }
    fn boxed(&self) -> Box<dyn Hosted>;
    /// Becomes a copy of `source`, a core of the same device.
    fn copy_from(&mut self, source: &dyn Hosted);
    fn as_any(&self) -> &dyn Any;
}

/// What an LED chain showed from `at` on.
#[derive(Clone, Debug)]
pub(crate) struct Shown {
    pub(crate) at: Time,
    pub(crate) bytes: Arc<[u8]>,
}

/// What an LED chain showed, newest first, as a list each copy shares. A copy copies a pointer,
/// and a change adds one link however many copies share the list, so a chain that latches `n`
/// times costs `n` links. A copy that rewinds keeps the links it had, and the newer links go
/// with the last copy that holds them.
#[derive(Clone, Debug, Default)]
struct History(Option<Arc<Link>>);

#[derive(Debug)]
struct Link {
    shown: Shown,
    before: History,
}

impl History {
    /// Adds `shown` after the rest, or in place of the rest when `keep` is false.
    fn push(&mut self, shown: Shown, keep: bool) {
        let before = if keep {
            std::mem::take(self)
        } else {
            History::default()
        };
        self.0 = Some(Arc::new(Link { shown, before }));
    }

    /// Oldest first.
    fn to_vec(&self) -> Vec<Shown> {
        let mut all = Vec::new();
        let mut at = self.0.as_deref();
        while let Some(link) = at {
            all.push(link.shown.clone());
            at = link.before.0.as_deref();
        }
        all.reverse();
        all
    }

    fn same(&self, other: &History) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

/// Drops a long list one link at a time, so it never recurses once per link.
impl Drop for History {
    fn drop(&mut self) {
        let mut next = self.0.take();
        while let Some(link) = next {
            next = match Arc::try_unwrap(link) {
                Ok(mut link) => link.before.0.take(),
                Err(_) => None,
            };
        }
    }
}

/// A device and what its calls left besides its state. Every call on the device goes through
/// [`call`](Self::call) or [`run_until`](Self::run_until), which read its `Cx`.
pub(crate) struct Hosting<D> {
    device: D,
    /// The first time a call broke each rule, by [`ProtocolRule::index`].
    broke: [Option<Time>; ProtocolRule::ALL.len()],
    /// The first time a call used each feature the model does not run, by [`Feature::index`].
    unmodeled: [Option<Time>; Feature::ALL.len()],
    /// The first time a call worked under the part's minimum supply. A part does one kind of
    /// such work.
    supply_low: Option<(LowSupplyWork, Time)>,
    /// Shared with every copy, so a copy copies a pointer.
    shown: History,
    /// When the LED chain last latched since power-on or the last power loss. Kept separate from
    /// `shown` so `leds.csv` still holds earlier latches from a recorded run.
    latched: Option<Time>,
    /// Whether `shown` keeps every change, or the last alone. A run that writes `leds.csv`
    /// keeps them all. A session that writes nothing needs only the last, and keeping every
    /// one would grow without bound in a long session.
    keep: bool,
    /// The pixel writes it closed that a commit has not staged. A call that closes one is at a
    /// landing that commits it, so a copy holds none.
    drawn: Vec<(Time, Drawn)>,
    /// The train a call queued that its port has not taken. The port takes it in the same
    /// call on the core, so a copy holds none.
    queued: Option<(Time, Pulses)>,
    /// The edge a call passed that its port has not taken. The port takes it after that call,
    /// so a copy holds none.
    passed: Option<(Time, bool)>,
}

impl<D: Device> Clone for Hosting<D> {
    fn clone(&self) -> Self {
        Hosting {
            device: self.device.clone(),
            broke: self.broke,
            unmodeled: self.unmodeled,
            supply_low: self.supply_low,
            shown: self.shown.clone(),
            latched: self.latched,
            keep: self.keep,
            drawn: self.drawn.clone(),
            queued: self.queued.clone(),
            passed: self.passed,
        }
    }

    /// Copies the device with [`State::copy_from`](orbe_model::State::copy_from), and keeps the
    /// pointer when it is already the source's, as it is on most commits.
    fn clone_from(&mut self, source: &Self) {
        self.device.copy_from(&source.device);
        self.broke = source.broke;
        self.unmodeled = source.unmodeled;
        self.supply_low = source.supply_low;
        if !self.shown.same(&source.shown) {
            self.shown = source.shown.clone();
        }
        self.latched = source.latched;
        self.keep = source.keep;
        self.drawn.clone_from(&source.drawn);
        self.queued.clone_from(&source.queued);
        self.passed = source.passed;
    }
}

impl<D: Device> Hosting<D> {
    fn new(device: D) -> Hosting<D> {
        const {
            assert!(
                D::INPUTS.len() <= Inputs::MAX,
                "a device declares at most 8 live inputs"
            );
        }
        Hosting {
            device,
            broke: [None; ProtocolRule::ALL.len()],
            unmodeled: [None; Feature::ALL.len()],
            supply_low: None,
            shown: History::default(),
            latched: None,
            keep: false,
            drawn: Vec::new(),
            queued: None,
            passed: None,
        }
    }

    /// A context in which the device reads what it declares of `env.world` and `env.inputs` at
    /// `at`.
    #[inline]
    fn cx(env: Env<'_>, at: Time) -> Cx {
        if D::WORLD.is_empty() && D::INPUTS.is_empty() {
            Cx::default()
        } else {
            let world = if D::WORLD.is_empty() {
                Readings::NONE
            } else {
                env.world.readings(D::WORLD, at)
            };
            let inputs = if D::INPUTS.is_empty() {
                Inputs::NONE
            } else {
                debug_assert_eq!(
                    env.inputs.schedules().len(),
                    D::INPUTS.len(),
                    "a device's netlist part provides one schedule per declared live input"
                );
                env.inputs.before(at)
            };
            Cx::new(world).with_inputs(inputs)
        }
    }

    /// `call` on the device, then what it left in its `Cx`, at `at`.
    #[inline]
    pub(crate) fn call<R>(
        &mut self,
        env: Env<'_>,
        at: Time,
        call: impl FnOnce(&mut D, &mut Cx) -> R,
    ) -> R {
        let mut cx = Self::cx(env, at);
        let out = call(&mut self.device, &mut cx);
        self.read(at, cx);
        out
    }

    /// [`call`](Self::call), in a `Cx` that says the device's output runs as records.
    #[inline]
    pub(crate) fn passing<R>(
        &mut self,
        env: Env<'_>,
        at: Time,
        call: impl FnOnce(&mut D, &mut Cx) -> R,
    ) -> R {
        let mut cx = Self::cx(env, at).passing();
        let out = call(&mut self.device, &mut cx);
        self.read(at, cx);
        out
    }

    /// The device's next stop up to `limit`. What it left in its `Cx` is at that stop, or at
    /// `limit` with none. It reads the world and its live inputs at `limit`: a change of any
    /// quantity or live input it reads lands it, so no run crosses one.
    fn run_until(&mut self, env: Env<'_>, limit: Time) -> Option<Stop> {
        let mut cx = Self::cx(env, limit);
        let stop = self.device.run_until(&mut cx, limit);
        self.read(stop.map_or(limit, |stop| stop.at), cx);
        stop
    }

    /// The train a call queued, which only its port takes.
    pub(crate) fn take_queued(&mut self) -> Option<(Time, Pulses)> {
        self.queued.take()
    }

    /// The edge a call passed, which only its port takes.
    pub(crate) fn take_passed(&mut self) -> Option<(Time, bool)> {
        self.passed.take()
    }

    /// Clears the current latch timestamp on power loss without dropping `shown` history.
    pub(crate) fn clear_latched(&mut self) {
        self.latched = None;
    }

    #[inline]
    fn read(&mut self, at: Time, cx: Cx) {
        if cx.broken().is_some()
            || cx.first_unmodeled().is_some()
            || cx.first_supply_low().is_some()
            || cx.shown()
            || cx.drawn().is_some()
            || cx.queued().is_some()
            || cx.passed().is_some()
        {
            self.keep(at, cx);
        }
    }

    #[cold]
    fn keep(&mut self, at: Time, cx: Cx) {
        if let Some((name, when)) = cx.broken() {
            let rule = ProtocolRule::named(name).unwrap_or_else(|| {
                panic!("a device broke rule {name}, which the engine does not know")
            });
            self.broke[rule.index()].get_or_insert(when);
        }
        for (name, when) in cx.every_unmodeled() {
            let feature = Feature::named(name).unwrap_or_else(|| {
                panic!("a device used feature {name}, which the engine does not know")
            });
            self.unmodeled[feature.index()].get_or_insert(when);
        }
        if let Some((name, when)) = cx.first_supply_low() {
            let work = LowSupplyWork::named(name).unwrap_or_else(|| {
                panic!("a device did work {name}, which the engine does not know")
            });
            self.supply_low.get_or_insert((work, when));
        }
        if cx.shown() {
            let View::Leds(bytes) = self.device.view() else {
                panic!("only an LED chain runs show");
            };
            assert!(
                matches!(D::SHOWS, Shows::Leds { .. }) && bytes.len().is_multiple_of(3),
                "a chain shows three bytes per led"
            );
            let shown = Shown {
                at,
                bytes: Arc::from(bytes),
            };
            self.shown.push(shown, self.keep);
            self.latched = Some(at);
        }
        if let Some(drawn) = cx.drawn() {
            assert!(
                matches!(D::SHOWS, Shows::Screen { .. }),
                "only a screen draws"
            );
            self.drawn.push((at, drawn));
        }
        if let Some((start, train)) = cx.queued() {
            assert!(*start > at, "a train starts after the call that queues it");
            assert!(
                self.queued.is_none(),
                "the port takes each train before the next call"
            );
            self.queued = Some((*start, train.clone()));
        }
        if let Some(edge) = cx.passed() {
            assert!(
                self.passed.is_none(),
                "the port takes each passed edge before the next call"
            );
            self.passed = Some(edge);
        }
    }
}

/// A port with no pins. The device reads its watches itself.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Quiet;

impl<D: Device> Port<D> for Quiet {
    const PINS: usize = 0;

    fn drive(&self, _image: &mut [Drive]) {}

    fn due_at(&self) -> Option<Time> {
        None
    }

    fn take_due(&mut self, _dev: &mut Hosting<D>, _env: Env<'_>, _at: Time) -> bool {
        false
    }

    fn input(&mut self, _dev: &mut Hosting<D>, _env: Env<'_>, _at: Time, _levels: &[bool]) {}
}

/// The host engine of the bus a device declares. It drives that bus's pins, ahead of the
/// device's own outputs in the image, and turns the levels it watches into calls on the device.
pub(crate) trait Port<D>: Clone + Send + 'static {
    /// How many outputs it drives.
    const PINS: usize;
    fn drive(&self, image: &mut [Drive]);
    /// When a drive of its pins, a call it makes on its own, or the end of a record it sends is
    /// next due.
    fn due_at(&self) -> Option<Time>;
    /// Applies what is due at `at`: a drive, a call on the device, or a record's end. Returns
    /// whether a record it sent ends there, or edges it passed on are to go to the next part.
    fn take_due(&mut self, dev: &mut Hosting<D>, env: Env<'_>, at: Time) -> bool;
    /// The chip's watch levels from `at`. The port reads them before the device does.
    fn input(&mut self, dev: &mut Hosting<D>, env: Env<'_>, at: Time, levels: &[bool]);
    /// Resets the port as part of a supply-gate release.
    fn supply_released(&mut self, _dev: &mut Hosting<D>) {}
    /// Takes the train a call on the device queued at `at`. Only a port that plays trains
    /// takes one.
    fn claim(&mut self, _dev: &mut Hosting<D>, _at: Time) {}
    /// Each rule the port saw broken, at the first time.
    fn broke(&self, _found: &mut Vec<(ProtocolRule, Time)>) {}
    /// The records that end at `at`, and the bytes the device answers on MISO to those that
    /// read. A port with no record pin does nothing.
    fn take_records(
        &mut self,
        _dev: &mut Hosting<D>,
        _env: Env<'_>,
        _at: Time,
        _records: &[LinkRow],
        _answers: &mut Answers,
    ) {
    }
    /// The part of `record` sent by `by`. A port with no pulse line does nothing.
    fn cut_record(&mut self, _dev: &mut Hosting<D>, _env: Env<'_>, _by: Time, _record: &Record) {}
    /// What it passes on to the device's output. A port that passes nothing on has none.
    fn relay(&self) -> Option<&Relay> {
        None
    }
    fn relay_mut(&mut self) -> Option<&mut Relay> {
        None
    }
    /// Only another device's relay feeds its line. A port with no pulse line does nothing.
    fn link(&mut self) {}
    /// Idles such a line, if it still rests at `at`. Returns whether it did.
    fn idle_linked(&mut self, _dev: &mut Hosting<D>, _env: Env<'_>, _at: Time) -> bool {
        false
    }
    /// Such a line stands at `level`, after a record it did not take.
    fn stands_at(&mut self, _level: bool) {}
    /// The records it sent that it still holds. A port that sends none holds none.
    fn records(&self) -> &[Record] {
        &[]
    }
    /// Hands over and drops each record it holds that ended at or before `through`.
    fn drain_records(&mut self, _through: Time, _sent: &mut dyn FnMut(Record)) {}
    /// The records it started by `at` and has not ended.
    fn in_flight(&self, _at: Time) -> Vec<Record> {
        Vec::new()
    }
    /// The first record it dropped because a lane sat on another net than its pin.
    fn miswired(&self) -> Option<(Time, u16)> {
        None
    }
    /// The I2C bus it hosts, when it is an I2C target's engine.
    fn i2c_bus(&self) -> Option<super::i2c::Bus> {
        None
    }
    fn i2c_answered(&self) -> bool {
        false
    }
}

/// Two host engines on one device, such as an SPI bus and a PWM pin. The first one's pins come
/// first in the image. A device takes the records of a landing bus by bus.
impl<D, A: Port<D>, B: Port<D>> Port<D> for (A, B) {
    const PINS: usize = A::PINS + B::PINS;

    fn drive(&self, image: &mut [Drive]) {
        let (a, b) = image.split_at_mut(A::PINS);
        self.0.drive(a);
        self.1.drive(b);
    }

    fn due_at(&self) -> Option<Time> {
        match (self.0.due_at(), self.1.due_at()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn take_due(&mut self, dev: &mut Hosting<D>, env: Env<'_>, at: Time) -> bool {
        let a = self.0.due_at() == Some(at) && self.0.take_due(dev, env, at);
        let b = self.1.due_at() == Some(at) && self.1.take_due(dev, env, at);
        a || b
    }

    fn input(&mut self, dev: &mut Hosting<D>, env: Env<'_>, at: Time, levels: &[bool]) {
        self.0.input(dev, env, at, levels);
        self.1.input(dev, env, at, levels);
    }

    fn supply_released(&mut self, dev: &mut Hosting<D>) {
        self.0.supply_released(dev);
        self.1.supply_released(dev);
    }

    fn claim(&mut self, dev: &mut Hosting<D>, at: Time) {
        self.0.claim(dev, at);
        self.1.claim(dev, at);
    }

    fn broke(&self, found: &mut Vec<(ProtocolRule, Time)>) {
        self.0.broke(found);
        self.1.broke(found);
    }

    fn take_records(
        &mut self,
        dev: &mut Hosting<D>,
        env: Env<'_>,
        at: Time,
        records: &[LinkRow],
        answers: &mut Answers,
    ) {
        self.0.take_records(dev, env, at, records, answers);
        self.1.take_records(dev, env, at, records, answers);
    }

    fn cut_record(&mut self, dev: &mut Hosting<D>, env: Env<'_>, by: Time, record: &Record) {
        self.0.cut_record(dev, env, by, record);
        self.1.cut_record(dev, env, by, record);
    }

    fn relay(&self) -> Option<&Relay> {
        self.0.relay().or(self.1.relay())
    }

    fn relay_mut(&mut self) -> Option<&mut Relay> {
        self.0.relay_mut().or(self.1.relay_mut())
    }

    fn link(&mut self) {
        self.0.link();
        self.1.link();
    }

    fn idle_linked(&mut self, dev: &mut Hosting<D>, env: Env<'_>, at: Time) -> bool {
        self.0.idle_linked(dev, env, at) | self.1.idle_linked(dev, env, at)
    }

    fn stands_at(&mut self, level: bool) {
        self.0.stands_at(level);
        self.1.stands_at(level);
    }

    fn records(&self) -> &[Record] {
        debug_assert!(self.1.records().is_empty(), "one bus of a device sends");
        self.0.records()
    }

    fn drain_records(&mut self, through: Time, sent: &mut dyn FnMut(Record)) {
        self.0.drain_records(through, sent);
    }

    fn in_flight(&self, at: Time) -> Vec<Record> {
        self.0.in_flight(at)
    }

    fn miswired(&self) -> Option<(Time, u16)> {
        self.0.miswired().or(self.1.miswired())
    }

    fn i2c_bus(&self) -> Option<super::i2c::Bus> {
        self.0.i2c_bus().or(self.1.i2c_bus())
    }
    fn i2c_answered(&self) -> bool {
        self.0.i2c_answered() || self.1.i2c_answered()
    }
}

/// The most outputs a native device's image holds, its port's and its own.
const IMAGE: usize = Drives::MAX + 8;

/// A device linked into the engine, and its port. A copy is a checkpoint.
pub(crate) struct Native<D, P> {
    dev: Hosting<D>,
    port: P,
    /// The device's drives after its last stop.
    drives: Drives,
    /// The device's draw after its last stop.
    draw: Draw,
    /// A stop 1 ps after a call other than `run_until` changed the device's draw.
    redraw: Option<Time>,
    /// The port's drives, then the device's, up to `len`.
    image: [Drive; IMAGE],
    len: usize,
}

impl<D: Device, P: Clone> Clone for Native<D, P> {
    fn clone(&self) -> Self {
        Native {
            dev: self.dev.clone(),
            port: self.port.clone(),
            drives: self.drives,
            draw: self.draw,
            redraw: self.redraw,
            image: self.image,
            len: self.len,
        }
    }
}

impl<D: Device, P: Port<D>> Native<D, P> {
    /// `device` at power-on, which drives `outputs` outputs of its own.
    /// `refresh` fills the drives after the device has moved.
    pub(crate) fn new(device: D, port: P, outputs: usize) -> Native<D, P> {
        assert!(outputs <= Drives::MAX && P::PINS + outputs <= IMAGE);
        let mut native = Native {
            dev: Hosting::new(device),
            port,
            drives: Drives::OFF,
            draw: Draw::NONE,
            redraw: None,
            image: [Drive::Off; IMAGE],
            len: P::PINS + outputs,
        };
        native.refresh();
        native
    }

    pub(crate) fn device(&self) -> &D {
        &self.dev.device
    }

    /// The device as its port's calls reach it.
    #[cfg(test)]
    pub(crate) fn hosting(&mut self) -> &mut Hosting<D> {
        &mut self.dev
    }

    fn refresh(&mut self) {
        self.drives = self.dev.device.drive();
        self.draw = self.dev.device.draw();
        self.redraw = None;
        self.port.drive(&mut self.image[..P::PINS]);
        for (k, drive) in self.image[P::PINS..self.len].iter_mut().enumerate() {
            *drive = self.drives.get(k);
        }
    }

    fn held(&self) -> bool {
        self.dev.device.drive() == self.drives
    }

    /// After a call at `at` other than `run_until`: a draw that call changed takes effect at a
    /// stop 1 ps later, or at an earlier stop already due.
    fn follow_draw(&mut self, at: Time) {
        if self.dev.device.draw() != self.draw && self.redraw.is_none() {
            self.redraw = Some(Time::from_ps(at.as_ps() + 1));
        }
    }

    /// Hands the port the train a call at `at` queued. A device on a port that plays no train
    /// queues none.
    fn claim(&mut self, at: Time) {
        self.port.claim(&mut self.dev, at);
        assert!(
            self.dev.queued.is_none(),
            "only a pulse target on an open-drain line queues a train"
        );
        assert!(
            self.dev.passed.is_none(),
            "only a pulse target's port takes a passed edge"
        );
    }

    /// What the port has due at `at`, and whether a record it sent ends there. A call it makes
    /// there leaves the device's drives alone.
    fn take_due(&mut self, env: Env<'_>, at: Time) -> bool {
        let drives = self.dev.device.drive();
        let record = self.port.take_due(&mut self.dev, env, at);
        assert!(
            self.dev.device.drive() == drives,
            "a call the port makes never changes the drives"
        );
        record
    }
}

impl<D: Device, P: Port<D>> Hosted for Native<D, P> {
    /// The device's next stop and its port's next due time, whichever comes first. One that
    /// falls at the same time as the other is the same stop.
    fn run_until(&mut self, env: Env<'_>, limit: Time) -> Option<Stop> {
        let due = self.port.due_at().filter(|&due| due <= limit);
        let redraw = self.redraw.filter(|&redraw| redraw <= limit);
        let bound = due.into_iter().chain(redraw).min();
        let stop = self.dev.run_until(env, bound.unwrap_or(limit));
        self.claim(stop.map_or(bound.unwrap_or(limit), |stop| stop.at));
        let at = stop.map_or(bound, |stop| Some(stop.at));
        let at = at?;
        let record = due == Some(at) && self.take_due(env, at);
        let stop = Stop {
            at,
            sample: stop.is_some_and(|stop| stop.sample),
            record: stop.is_some_and(|stop| stop.record) || record,
        };
        self.refresh();
        Some(stop)
    }

    fn drive(&self) -> &[Drive] {
        &self.image[..self.len]
    }

    fn min_supply_v(&self) -> Option<f64> {
        self.dev.device.min_supply_v()
    }

    fn release_supply_v(&self) -> Option<f64> {
        self.dev.device.release_supply_v()
    }

    fn draw(&self) -> Draw {
        self.draw
    }

    fn released_draw(&self) -> Draw {
        self.dev.device.released_draw()
    }

    fn supply_released(&mut self) {
        self.port.supply_released(&mut self.dev);
        self.dev.device.supply_released();
        self.refresh();
    }

    fn supply_powered(&mut self, levels: Levels) {
        self.dev.device.supply_powered(levels);
        self.refresh();
    }

    fn sample(&mut self, env: Env<'_>, at: Time, volts: &[f64]) {
        self.dev
            .call(env, at, |device, cx| device.sample(cx, at, volts));
        self.claim(at);
        assert!(self.held(), "a sample never changes the drives");
        self.follow_draw(at);
    }

    fn input(&mut self, env: Env<'_>, at: Time, levels: &[bool]) {
        debug_assert!(
            self.port.due_at().is_none_or(|due| due > at),
            "a landing skipped a drive"
        );
        self.port.input(&mut self.dev, env, at, levels);
        self.dev.call(env, at, |device, cx| {
            device.input(cx, at, Levels::from_slice(levels));
        });
        self.claim(at);
        assert!(self.held(), "an input never changes the drives");
        self.follow_draw(at);
    }

    fn event(&mut self, env: Env<'_>, at: Time, event: Event<'_>) {
        self.dev
            .call(env, at, |device, cx| device.event(cx, at, event));
        self.claim(at);
        assert!(self.held(), "an event never changes the drives");
        self.follow_draw(at);
    }

    fn take(&mut self, env: Env<'_>, at: Time, records: &[LinkRow], answers: &mut Answers) {
        self.port
            .take_records(&mut self.dev, env, at, records, answers);
        self.claim(at);
        assert!(self.held(), "a record never changes the drives");
        self.follow_draw(at);
    }

    fn cut(&mut self, env: Env<'_>, at: Time, by: Time, record: &Record) {
        self.port.cut_record(&mut self.dev, env, by, record);
        self.claim(at);
        assert!(self.held(), "a record never changes the drives");
        self.follow_draw(at);
    }

    fn relay(&self) -> Option<&Relay> {
        self.port.relay()
    }

    fn relay_mut(&mut self) -> Option<&mut Relay> {
        self.port.relay_mut()
    }

    fn link(&mut self) {
        self.port.link();
    }

    fn idle_linked(&mut self, env: Env<'_>, at: Time) {
        if self.port.idle_linked(&mut self.dev, env, at) {
            self.claim(at);
            self.refresh();
        }
    }

    fn stands_at(&mut self, level: bool) {
        self.port.stands_at(level);
    }

    fn reads(&self) -> &'static [Quantity] {
        D::WORLD
    }

    fn inputs(&self) -> &'static [&'static str] {
        D::INPUTS
    }

    fn records(&self) -> &[Record] {
        self.port.records()
    }

    fn drain_records(&mut self, through: Time, sent: &mut dyn FnMut(Record)) {
        self.port.drain_records(through, sent);
    }

    fn in_flight(&self, at: Time) -> Vec<Record> {
        self.port.in_flight(at)
    }

    fn drain_rows(&mut self, sent: &mut dyn FnMut(Time, Drawn)) {
        for (at, drawn) in self.dev.drawn.drain(..) {
            sent(at, drawn);
        }
    }

    fn shows(&self) -> Shows {
        self.dev.device.shows()
    }

    fn view(&self) -> View<'_> {
        self.dev.device.view()
    }

    fn tracks_supply(&self) -> bool {
        D::TRACKS_SUPPLY
    }

    fn margin(&self, volts: &[f64]) -> f64 {
        self.dev.device.margin(volts)
    }

    fn angle_at(&self, at: Time) -> Option<i32> {
        self.dev.device.angle_at(at)
    }

    fn shifted(&self) -> Option<Shifted> {
        self.dev.device.shifted()
    }

    fn glass_check(&self) -> Option<GlassCheck<'_>> {
        self.dev.device.glass_check()
    }

    fn sampling(&self) -> u32 {
        self.dev.device.sampling()
    }

    fn shown(&self) -> Vec<Shown> {
        self.dev.shown.to_vec()
    }

    fn latched(&self) -> Option<Time> {
        self.dev.latched
    }

    fn keep_shown(&mut self) {
        self.dev.keep = true;
    }

    fn broke(&self) -> Vec<(ProtocolRule, Time)> {
        let mut found = Vec::new();
        self.port.broke(&mut found);
        found.extend(
            ProtocolRule::ALL
                .into_iter()
                .zip(self.dev.broke)
                .filter_map(|(rule, at)| at.map(|at| (rule, at))),
        );
        found
    }

    fn unmodeled(&self) -> Vec<(Feature, Time)> {
        Feature::ALL
            .into_iter()
            .zip(self.dev.unmodeled)
            .filter_map(|(feature, at)| at.map(|at| (feature, at)))
            .collect()
    }

    fn supply_low(&self) -> Option<(LowSupplyWork, Time)> {
        self.dev.supply_low
    }

    fn miswired(&self) -> Option<(Time, u16)> {
        self.port.miswired()
    }

    fn i2c_bus(&self) -> Option<super::i2c::Bus> {
        self.port.i2c_bus()
    }
    fn i2c_answered(&self) -> bool {
        self.port.i2c_answered()
    }

    fn ir_emitter(&self) -> bool {
        D::IR_EMITTER
    }

    fn ir_receiver(&self) -> bool {
        D::IR_RECEIVER
    }

    fn ir_on(&self) -> bool {
        self.dev.device.ir_on()
    }

    fn ir_light(&mut self, at: Time, on: bool) {
        self.dev.device.ir_light(at, on);
        assert!(self.held(), "ir_light never changes the drives");
    }

    fn boxed(&self) -> Box<dyn Hosted> {
        Box::new(self.clone())
    }

    fn copy_from(&mut self, source: &dyn Hosted) {
        let source = source
            .as_any()
            .downcast_ref::<Native<D, P>>()
            .expect("a core copies only a core of its own device");
        self.dev.clone_from(&source.dev);
        self.port.clone_from(&source.port);
        self.drives = source.drives;
        self.draw = source.draw;
        self.redraw = source.redraw;
        self.image = source.image;
        self.len = source.len;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl<D, P> fmt::Debug for Native<D, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Native")
            .field("device", &std::any::type_name::<D>())
            .field("image", &&self.image[..self.len])
            .finish_non_exhaustive()
    }
}
