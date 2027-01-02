//! The classic ESP32 on the `orbe-mcu` contract. Each GPIO the host wires becomes an output and a
//! watch around [`Esp32`], each byte a UART sends is a frame of `UART0`, `UART1` or `UART2`, and
//! the chip's 480 MHz tick converts between picoseconds and its timeline.
//!
//! Where the host says that a pad's net goes to parts that take what a peripheral sends whole, an
//! SPI transfer, an RMT send and each event of an I2C bus are records, and its pads rest. A record
//! and a change of a pad never land together. Whichever comes second lands 1 ps later.
//!
//! Its samples are its wired ADC pads, each against `GND`, in output order. A conversion's start is
//! a stop that asks for them, and the chip takes its pad's voltage there.
//!
//! The chip is off until its supply and `CHIP_PU` are both high. It then starts as the real one
//! does, in its mask ROM, with the bytes its flash has. Losing either turns it off again, and
//! what it holds outside its flash is gone. While it runs, its brown-out detector looks at
//! whether the supply stands over each of [`BROWN_OUT_V`].
//!
//! The chip's cores may stand a few cycles past the time of a stop. So a pad's drive comes from the
//! change the chip tells of, and never from the chip as it stands.

use std::collections::VecDeque;

use orbe_mcu::{
    self as mcu, Frame, I2cEdge, I2cSent, Mcu, Note, Phase, Place, Sent, SentKind, SpiPins,
};
use orbe_model::air::{Ack, AirFrame, Channel, Signal};
use orbe_model::{Cs, Drive, Lanes, Miso, Pulses, Readings, Spi, Stop, Time};

use super::{Esp32, Fault, Halt, Load, Record, Refused, TICK_HZ, Why, pins};
use crate::host::{
    Drove, crashed, flash_refused, fold_crashes, pad_drive, pc, tick, time, unsupported,
};
use crate::s3::wifi::Heard;
use crate::s3::{PadDrive, Pc, Tick};

/// The supply pins, the GPIOs a board can wire, and the chip's enable and reset pin, `CHIP_PU`,
/// which boards label `EN`. GPIO6 to GPIO11 carry the flash. GPIO20 is on one package only, and
/// GPIO24 and GPIO28 to GPIO31 do not exist.
pub const PINS: [&str; 31] = [
    "VCC", "GND", "GPIO0", "GPIO1", "GPIO2", "GPIO3", "GPIO4", "GPIO5", "GPIO12", "GPIO13",
    "GPIO14", "GPIO15", "GPIO16", "GPIO17", "GPIO18", "GPIO19", "GPIO21", "GPIO22", "GPIO23",
    "GPIO25", "GPIO26", "GPIO27", "GPIO32", "GPIO33", "GPIO34", "GPIO35", "GPIO36", "GPIO37",
    "GPIO38", "GPIO39", "CHIP_PU",
];

/// Volt. The supply the brown-out detector finds too low at each of its levels, the first the one
/// ESP-IDF's Arduino setting picks. Each chip's is within 0.05 V of it. IDF v5.5.5,
/// `components/esp_hw_support/power_supply/port/esp32/Kconfig.power`.
pub const BROWN_OUT_V: [f64; 8] = [2.43, 2.48, 2.58, 2.62, 2.67, 2.70, 2.77, 2.80];

/// Whether `pad` is a channel of an ADC. ESP32 datasheet v5.3, section 4.9.1.
pub fn adc_pad(pad: u8) -> bool {
    super::adc::CHANNELS
        .iter()
        .any(|channels| channels.contains(&pad))
}

/// Whether the chip runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Power {
    /// Before the first `input` at t = 0. It runs from there unless that input turns it off.
    Init,
    /// Its supply or `CHIP_PU` is low.
    Off,
    /// It runs, with its tick 0 at `origin`.
    On { origin: Time },
}

/// What comes next and has no place in the stop before it.
#[derive(Clone, Copy, Debug)]
enum Next {
    /// The chip told of it.
    Halt(Halt),
    /// The pads take what the chip does to them at power-on.
    PowerOn,
    /// The pads let go.
    PowerOff,
}

/// An ESP32 and the GPIOs the host wired.
#[derive(Debug)]
pub struct Bridge {
    chip: Esp32,
    /// The GPIO of each output and watch.
    gpios: Vec<u8>,
    /// The output of each GPIO with one.
    outputs: [Option<u8>; 40],
    /// The GPIO of each sample.
    sampled: Vec<u8>,
    image: Vec<Drive>,
    /// Whether each output pulls down, beside its drive in `image`.
    pulled_down: Vec<bool>,
    /// How many times each output's drive strength is halved, beside its drive in `image`.
    weaker: Vec<u8>,
    /// The GPIOs' levels it last took, in watch order. Empty before the first input.
    levels: Vec<bool>,
    /// The brown-out levels the supply stands under, bit `k` for level `k`.
    under: u8,
    power: Power,
    /// Its place in [`Load::ALL`], as of the last stop.
    load: u8,
    next: Option<(Time, Next)>,
    /// The latest time this copy has given the host: its last stop, or the limit of a call
    /// that met none.
    served: Option<Time>,
    /// The fault that ended its run, once a stop reported it.
    fault: Option<(Time, Fault)>,
    /// The frames sent before the chip last turned off that `deliver` has not handed over.
    archived: VecDeque<Frame>,
    /// The program's crashes before the chip last turned off.
    archived_notes: Vec<(Time, Note)>,
    /// When the flash ends the program or erase that `CHIP_PU` cut the chip off from.
    flash_free: Option<Time>,
    /// Its program had started before the chip last turned off.
    ran: bool,
    /// What its program drove up to some stop. What it drives now joins when it changes.
    drove: Drove,
    /// The outputs whose drive takes the armed I2C buses to their pads for good, one bit each.
    i2c_inputs: u64,
    /// Outputs armed by [`Bridge::tell`] to send `[spi, pulses]` as records.
    armed: [u64; 2],
}

impl Clone for Bridge {
    fn clone(&self) -> Self {
        Bridge {
            chip: self.chip.clone(),
            gpios: self.gpios.clone(),
            sampled: self.sampled.clone(),
            image: self.image.clone(),
            pulled_down: self.pulled_down.clone(),
            weaker: self.weaker.clone(),
            levels: self.levels.clone(),
            archived: self.archived.clone(),
            archived_notes: self.archived_notes.clone(),
            ..*self
        }
    }

    /// Keeps the cores' decode tables when they hold on `source`'s code, which spares a rewind
    /// to the committed copy decoding its code again.
    fn clone_from(&mut self, source: &Self) {
        let Bridge {
            chip,
            gpios,
            outputs,
            sampled,
            image,
            pulled_down,
            weaker,
            levels,
            under,
            power,
            load,
            next,
            served,
            fault,
            archived,
            archived_notes,
            flash_free,
            ran,
            drove,
            i2c_inputs,
            armed,
        } = self;
        chip.copy_from(&source.chip);
        gpios.clone_from(&source.gpios);
        sampled.clone_from(&source.sampled);
        image.clone_from(&source.image);
        pulled_down.clone_from(&source.pulled_down);
        weaker.clone_from(&source.weaker);
        levels.clone_from(&source.levels);
        archived.clone_from(&source.archived);
        archived_notes.clone_from(&source.archived_notes);
        *outputs = source.outputs;
        *under = source.under;
        *power = source.power;
        *load = source.load;
        *next = source.next;
        *served = source.served;
        *fault = source.fault;
        *flash_free = source.flash_free;
        *ran = source.ran;
        *drove = source.drove;
        *i2c_inputs = source.i2c_inputs;
        *armed = source.armed;
    }
}

impl Bridge {
    /// `chip` at power-on, wired on `gpios` in output order. They are the pads it started with a
    /// net on.
    pub fn new(mut chip: Esp32, gpios: Vec<u8>) -> Bridge {
        chip.hear_serial();
        let mut outputs = [None; 40];
        for (k, &gpio) in gpios.iter().enumerate() {
            outputs[usize::from(gpio)] = Some(k as u8);
        }
        let mut bridge = Bridge {
            sampled: gpios.iter().copied().filter(|&pad| adc_pad(pad)).collect(),
            image: vec![Drive::Off; gpios.len()],
            pulled_down: vec![false; gpios.len()],
            weaker: vec![0; gpios.len()],
            chip,
            gpios,
            outputs,
            levels: Vec::new(),
            under: 0,
            power: Power::Init,
            load: 0,
            next: None,
            served: None,
            fault: None,
            archived: VecDeque::new(),
            archived_notes: Vec::new(),
            flash_free: None,
            ran: false,
            drove: Drove::default(),
            i2c_inputs: 0,
            armed: [0; 2],
        };
        bridge.take_pads();
        bridge.load = bridge.drawn().index();
        bridge
    }

    /// The row of the datasheet's current tables it is in. Held in reset by `CHIP_PU` it draws the
    /// power-off row.
    fn drawn(&self) -> Load {
        match self.power {
            Power::Init | Power::On { .. } => self.chip.load(),
            Power::Off => Load::Off,
        }
    }

    fn origin(&self) -> Time {
        match self.power {
            Power::On { origin } => origin,
            Power::Init | Power::Off => Time::ZERO,
        }
    }

    fn to_tick(&self, at: Time) -> Tick {
        let since = at.as_ps().saturating_sub(self.origin().as_ps());
        tick(Time::from_ps(since))
    }

    fn time(&self, at: Tick) -> Time {
        Time::from_ps(self.origin().as_ps().saturating_add(time(at).as_ps()))
    }

    /// `at`, or the first picosecond past the last time given to the host.
    fn no_earlier(&self, at: Time) -> Time {
        let after = |served: Time| Time::from_ps(served.as_ps() + 1);
        self.served.map_or(at, |served| at.max(after(served)))
    }

    /// Puts each output at what the chip does to its pad, which holds only where the chip has not
    /// run yet.
    fn take_pads(&mut self) {
        for k in 0..self.gpios.len() {
            let gpio = self.gpios[k];
            self.put(k, self.chip.drive(gpio), self.chip.weaker(gpio));
        }
    }

    fn put(&mut self, output: usize, drive: PadDrive, weaker: u8) {
        let (drive, pulled_down, _) = pad_drive(drive);
        self.image[output] = drive;
        self.pulled_down[output] = pulled_down;
        self.weaker[output] = weaker;
        if matches!(drive, Drive::High | Drive::Low) && self.i2c_inputs >> output & 1 == 1 {
            self.chip.soc.drop_i2c();
        }
    }

    /// What its program drove up to now.
    fn drove_by_now(&self) -> Drove {
        let program = self.chip.program(self.drove.boot);
        self.drove.by_now(&self.image, program)
    }

    /// What comes next, and its time, through `limit`.
    fn next(&mut self, limit: Time) -> Option<(Time, Next)> {
        if self.next.is_none() {
            let runs = match self.power {
                Power::Init => true,
                Power::On { origin } => origin <= limit,
                Power::Off => false,
            };
            if !runs || self.fault.is_some() {
                return None;
            }
            let halt = self.chip.run_until(self.to_tick(limit))?;
            self.next = Some((self.no_earlier(self.time(halt.at())), Next::Halt(halt)));
        }
        self.next.take_if(|&mut (at, _)| at <= limit)
    }

    /// The next stop through `limit`, with everything the chip tells of at its tick.
    fn stop(&mut self, limit: Time) -> Option<Stop> {
        let (at, next) = self.next(limit)?;
        self.served = Some(at);
        let mut sample = false;
        let halt = match next {
            Next::PowerOn => {
                self.take_pads();
                None
            }
            Next::PowerOff => {
                self.image.fill(Drive::Off);
                self.pulled_down.fill(false);
                self.weaker.fill(0);
                None
            }
            Next::Halt(halt) => Some(halt),
        };
        let tick = halt.map(Halt::at);
        let mut halt = halt;
        let mut first = true;
        while let Some(told) = halt {
            match told {
                Halt::Record(_) | Halt::Aired(_) if first => {
                    self.load = self.drawn().index();
                    return Some(Stop {
                        at,
                        sample,
                        record: true,
                    });
                }
                Halt::Record(_) | Halt::Aired(_) => {
                    self.next = Some((self.no_earlier(at), Next::Halt(told)));
                    break;
                }
                Halt::Change(change) => {
                    self.drove = self.drove_by_now();
                    if let Some(output) = self.outputs[usize::from(change.pad)] {
                        self.put(output.into(), change.drive, change.weaker);
                    }
                }
                Halt::Sent(_) | Halt::Load(_) => {}
                Halt::Sample(..) => {
                    sample = true;
                    break;
                }
                Halt::Fault(_, fault) => {
                    self.fault = Some((at, fault));
                    break;
                }
            }
            first = false;
            halt = self.chip.run_until(tick.expect("a halt's tick"));
        }
        self.load = self.drawn().index();
        Some(Stop {
            at,
            sample,
            record: false,
        })
    }

    /// Has what a peripheral sends to parts that take it whole told as records, by the outputs
    /// whose nets those parts are on, as [`Esp32::tell_transfers`] and [`Esp32::tell_pulses`] say.
    pub fn tell(&mut self, [clocks, frames, answers]: [&[usize]; 3], pulses: &[usize]) {
        let mask = |outputs: &[usize]| -> u64 {
            outputs.iter().fold(0, |bits, &output| bits | 1 << output)
        };
        self.armed = [mask(clocks), mask(pulses)];
        let pads = |outputs: &[usize]| -> Vec<u8> {
            outputs.iter().map(|&output| self.gpios[output]).collect()
        };
        (self.chip).tell_transfers(&pads(clocks), &pads(frames), &pads(answers));
        self.chip.tell_pulses(&pads(pulses));
    }

    /// The outputs [`Bridge::tell`] armed to send `[spi clocks, RMT pulses]` as records.
    pub fn armed(&self) -> [u64; 2] {
        self.armed
    }

    /// Whether HSPI or VSPI is currently routed to an armed SPI clock output.
    pub fn runs_spi_records(&self) -> bool {
        let mut pads = self.chip.spi_clock_pads();
        while pads != 0 {
            let pad = pads.trailing_zeros() as u8;
            pads &= pads - 1;
            if self
                .output(pad)
                .is_some_and(|out| self.armed[0] >> out & 1 != 0)
            {
                return true;
            }
        }
        false
    }

    /// Arms the I2C buses on `buses`, each the outputs of a pair of `SCL` and `SDA` pads, to run
    /// as records, as [`Esp32::hold_i2c`] says, up to the first drive of an output of `inputs`
    /// between two transfers.
    pub fn hold_i2c(&mut self, buses: &[(usize, usize)], hold: mcu::I2cHold, inputs: &[usize]) {
        self.i2c_inputs = inputs.iter().fold(0, |bits, &output| bits | 1 << output);
        let pads = |&(scl, sda): &(usize, usize)| (self.gpios[scl], self.gpios[sda]);
        self.chip.hold_i2c(buses.iter().map(pads).collect(), hold);
    }

    /// The `SCL` and `SDA` outputs of each bus [`Bridge::hold_i2c`] armed.
    pub fn i2c_armed(&self) -> Vec<(usize, usize)> {
        let pads = self.chip.i2c_armed().iter();
        pads.filter_map(|&pads| self.outputs_of(pads)).collect()
    }

    /// The `SCL` and `SDA` outputs of each armed bus a controller drives now, so it runs as
    /// records. The other armed pairs are plain pads now and move as ever.
    pub fn i2c_driven(&self) -> Vec<(usize, usize)> {
        let pads = self.chip.i2c_driven();
        pads.filter_map(|pads| self.outputs_of(pads)).collect()
    }

    fn output(&self, pad: u8) -> Option<usize> {
        self.outputs[usize::from(pad)].map(usize::from)
    }

    fn outputs_of(&self, (scl, sda): (u8, u8)) -> Option<(usize, usize)> {
        Some((self.output(scl)?, self.output(sda)?))
    }

    /// `record`, told at `at`.
    fn sent(&self, record: Record, at: Time) -> Sent {
        let wired = |pad| self.output(pad).expect("a pad with a net is an output");
        let (first, peripheral, pin, kind) = match record {
            Record::Spi(transfer) => {
                let output = |pad: Option<u8>| pad.and_then(|pad| self.output(pad));
                let name = ["SPI2", "SPI3"][transfer.spi];
                let miso = output(transfer.pads.miso).filter(|_| transfer.asks);
                let kind = SentKind::Spi {
                    spi: Spi {
                        phases: Vec::new(),
                        lanes: Lanes::One,
                        data: transfer.bytes.into(),
                        clock_hz: (TICK_HZ / transfer.period) as u32,
                        cs: Cs::Released,
                        miso: if transfer.asks {
                            Miso::Duplex
                        } else {
                            Miso::None
                        },
                    },
                    // The levels of a CS are on its net, whose edges the run solves.
                    pins: SpiPins {
                        cs: None,
                        sclk: output(transfer.pads.sck),
                        data: [output(transfer.pads.mosi), miso, None, None],
                    },
                    bang: None,
                };
                (transfer.first, name, name, kind)
            }
            Record::I2c(events) => {
                let (scl, sda) = (wired(events.pads.0), wired(events.pads.1));
                let edges = events.edges.iter().map(|edge| I2cEdge {
                    at: Time::from_ps(self.time(edge.at).as_ps() + edge.after_ps),
                    scl: edge.scl,
                    high: edge.high,
                });
                let edges = edges.collect();
                let ops = events.ops;
                let i2c = I2cSent { ops, edges };
                let name = ["I2C0", "I2C1"][events.i2c];
                let pin = pins::name(events.pads.0);
                (events.end, name, pin, SentKind::I2c { i2c, scl, sda })
            }
            Record::Pulses(train) => {
                let pulses = Pulses {
                    idle: train.idle,
                    pulses: train.pulses.into(),
                };
                let output = wired(train.pad);
                let kind = SentKind::Pulses { pulses, output };
                (train.start, "RMT", pins::name(train.pad), kind)
            }
        };
        Sent {
            start: self.time(first).min(at),
            end: at,
            peripheral,
            pin,
            kind,
        }
    }

    /// Turns the chip off at `at`. Its pads let go 1 ps later. The flash, which has no reset pin,
    /// goes on with a program or an erase.
    fn turn_off(&mut self, at: Time) {
        self.ran = self.started();
        self.drove = Drove {
            since_reset: 0,
            boot: Tick(0),
            ..self.drove_by_now()
        };
        let through = self.to_tick(at);
        let mut sent = Vec::new();
        self.drain(through, |frame| sent.push(frame));
        sent.sort_by_key(|frame| frame.end);
        self.archived.extend(sent);
        let notes: Vec<_> = self.crashes(at).collect();
        self.archived_notes.extend(notes);
        let busy = self.chip.flash_busy_until(through);
        self.flash_free = busy.map(|until| self.time(until));
        self.chip.power_cycle();
        self.power = Power::Off;
        self.next = Some((Time::from_ps(at.as_ps() + 1), Next::PowerOff));
    }

    /// Its program's crashes since it last turned on, through `through`.
    fn crashes(&self, through: Time) -> impl Iterator<Item = (Time, Note)> + '_ {
        let crashes = self.chip.crashes().iter();
        let notes = crashes.map(|crash| (self.time(crash.at), crashed(crash)));
        notes.filter(move |&(at, _)| at <= through)
    }

    /// Hands over each frame that ended by `through`.
    fn drain(&mut self, through: Tick, mut sent: impl FnMut(Frame)) {
        for usart in 0..3 {
            while let Some(byte) = self.chip.next_sent(usart.into(), through) {
                sent(Frame {
                    usart,
                    byte: byte.byte,
                    start: self.time(byte.start),
                    end: self.time(byte.end),
                });
            }
        }
    }
}

impl Halt {
    fn at(self) -> Tick {
        match self {
            Halt::Change(change) => change.at,
            Halt::Sample(at, _) | Halt::Fault(at, _) => at,
            Halt::Record(at) | Halt::Sent(at) | Halt::Load(at) | Halt::Aired(at) => at,
        }
    }
}

impl Mcu for Bridge {
    const USARTS: &'static [&'static str] = &["UART0", "UART1", "UART2"];
    const SENDS: bool = true;
    const WEAKEST: u8 = 3;

    /// Leaves out what no later output reads, as `Esp32::take_bookkeeping` says.
    fn same_run(&self, other: &Self) -> bool {
        let mut other = other.clone();
        other.chip.take_bookkeeping(&self.chip);
        mcu::digest(self) == mcu::digest(&other)
    }

    #[inline]
    fn run_until(&mut self, limit: Time) -> Option<Stop> {
        let stop = self.stop(limit);
        if stop.is_none() {
            self.served = Some(limit);
        }
        stop
    }

    #[inline]
    fn drive(&self) -> &[Drive] {
        &self.image
    }

    #[inline]
    fn pulled_down(&self) -> &[bool] {
        &self.pulled_down
    }

    #[inline]
    fn weaker(&self) -> &[u8] {
        &self.weaker
    }

    #[inline]
    fn load(&self) -> u8 {
        self.load
    }

    fn radio(&self) -> bool {
        self.chip.has_radio()
    }

    fn tuned(&self) -> Option<Channel> {
        let on = self.power != Power::Off;
        on.then(|| self.chip.tuned())
            .flatten()
            .and_then(Channel::new)
    }

    fn linked(&self) -> bool {
        self.power != Power::Off && self.chip.linked()
    }

    fn take_aired(&mut self, mut aired: impl FnMut(AirFrame)) {
        if let Some(frame) = self.chip.take_aired() {
            aired(AirFrame {
                start: self.time(frame.start),
                end: self.time(frame.end),
                channel: Channel::new(frame.channel).expect("a tuned channel"),
                rate: frame.rate,
                mpdu: frame.mpdu,
            });
        }
    }

    fn hear(&mut self, at: Time, frame: &AirFrame, signal: Signal) -> Ack {
        if self.power == Power::Off {
            return Ack::None;
        }
        let heard = Heard {
            start: self.to_tick(frame.start),
            mpdu: &frame.mpdu,
            rate: frame.rate,
            rssi_dbm: signal.rssi_dbm,
            noise_dbm: signal.noise_dbm,
        };
        if self.chip.hear(self.to_tick(at), heard) {
            Ack::Acked
        } else {
            Ack::None
        }
    }

    fn acked(&mut self, _at: Time, ack: Ack) {
        self.chip.acked(ack);
    }

    fn take_sent(&mut self, mut sent: impl FnMut(Sent)) {
        let Some(record) = self.chip.recorded() else {
            return;
        };
        let at = self.served.expect("a stop with a record");
        sent(self.sent(record, at));
    }

    fn answered(&mut self, _at: Time, answer: &[u8]) {
        self.chip.answered(answer);
    }

    /// Each record ends 1 ps past `at`, so a part that ends the run at `at` has what came by then.
    fn in_flight(&self, ahead: &Self, at: Time) -> Vec<Sent> {
        let on = |bridge: &Self| matches!(bridge.power, Power::Init | Power::On { .. });
        if !on(self) || !on(ahead) || self.fault.is_some() {
            return Vec::new();
        }
        let mut chip = self.clone();
        chip.run_until(at);
        let through = chip.to_tick(at);
        let records: Vec<Record> = chip.chip.cut(through).collect();
        let end = Time::from_ps(at.as_ps() + 1);
        let sent = records.into_iter().map(|record| chip.sent(record, end));
        sent.collect()
    }

    /// Once FreeRTOS runs its tick, which starts just before `setup()` or `app_main`.
    fn started(&self) -> bool {
        self.ran || self.chip.os_ticks()
    }

    fn asleep_no_wake(&self) -> Option<mcu::AsleepNoWake> {
        if !matches!(self.power, Power::Init | Power::On { .. })
            || self.fault.is_some()
            || !self.started()
        {
            return None;
        }
        let (entered, deep) = self.chip.asleep_no_wake()?;
        let at = self.time(entered);
        self.served
            .is_none_or(|served| at <= served)
            .then_some(mcu::AsleepNoWake { at, deep })
    }

    fn drove(&self, output: usize) -> bool {
        self.drove_by_now().run >> output & 1 == 1
    }

    fn drove_since_reset(&self, output: usize) -> bool {
        let program = self.chip.program(self.drove.boot);
        self.drove.since_reset(output, &self.image, program)
    }

    fn i2c_buses(&self) -> [Option<[usize; 2]>; 2] {
        self.chip
            .i2c_buses()
            .map(|p| p.and_then(|(c, d)| Some([self.output(c)?, self.output(d)?])))
    }

    fn sampling(&self) -> u32 {
        let waits = self.chip.samples();
        let sample = waits.and_then(|pad| self.sampled.iter().position(|&gpio| gpio == pad));
        sample.map_or(0, |k| 1 << k)
    }

    /// Its ADC pads' voltages, in `sampled` order.
    fn sample(&mut self, _at: Time, volts: &[f64], _world: &Readings) {
        let Some(pad) = self.chip.samples() else {
            return;
        };
        let k = self.sampled.iter().position(|&gpio| gpio == pad);
        self.chip
            .sample(pad, volts[k.expect("a conversion's pad has a net")]);
    }

    /// Its GPIOs' levels, in watch order, then its supply's, whether the supply is over each of
    /// [`BROWN_OUT_V`], and its `CHIP_PU`'s where the host watches it.
    fn input(&mut self, at: Time, levels: &[bool]) {
        let (gpios, powers) = levels.split_at(self.gpios.len());
        let (over, chip_pu) = powers[1..].split_at(BROWN_OUT_V.len());
        let on = powers[0] && chip_pu.iter().all(|&high| high);
        let over = over
            .iter()
            .rev()
            .fold(0, |bits, &over| bits << 1 | u8::from(over));
        let supplied = powers[0];
        let starts = match (self.power, on) {
            (Power::Init, true) => {
                self.power = Power::On { origin: Time::ZERO };
                true
            }
            (Power::Off, true) => {
                self.power = Power::On { origin: at };
                self.next = Some((Time::from_ps(at.as_ps() + 1), Next::PowerOn));
                if let Some(free) = self.flash_free.take().filter(|&free| free > at) {
                    self.chip.hold_flash(self.to_tick(free));
                }
                true
            }
            (Power::On { .. }, true) => false,
            (_, false) => {
                if self.power != Power::Off {
                    self.turn_off(at);
                }
                if !supplied {
                    self.flash_free = None;
                }
                return;
            }
        };
        let tick = self.to_tick(at);
        for (k, &level) in gpios.iter().enumerate() {
            if starts || self.levels.get(k) != Some(&level) {
                self.chip.input(tick, self.gpios[k], level);
            }
        }
        if starts || self.under != !over {
            self.under = !over;
            self.chip.supply(tick, self.under);
        }
        self.levels.clear();
        self.levels.extend_from_slice(gpios);
    }

    fn deliver(&mut self, through: Time, mut sent: impl FnMut(Frame), _saw: impl FnMut(Phase)) {
        while let Some(frame) = self.archived.pop_front_if(|frame| frame.end <= through) {
            sent(frame);
        }
        if self.origin() <= through {
            self.drain(self.to_tick(through), sent);
        }
    }

    fn fault(&self) -> Option<(Time, mcu::Fault)> {
        let (at, fault) = self.fault?;
        let from = Pc {
            core: fault.core,
            pc: fault.pc,
        };
        let setting = |peripheral, setting| mcu::Fault::UnsupportedSetting {
            peripheral,
            setting,
            pc: pc(from),
        };
        let fault = match fault.why {
            Why::Refused(Refused::Register(part, address)) => {
                setting(part, mcu::Setting::Address(address))
            }
            Why::Refused(Refused::Setting(part, what)) => setting(part, mcu::Setting::Asked(what)),
            Why::Refused(Refused::FlashPin(pad)) => mcu::Fault::FlashPin {
                pin: super::pins::name(pad),
                pc: pc(from),
            },
            Why::Refused(Refused::FlashHold(pad)) => setting(
                super::pins::name(pad),
                mcu::Setting::Register("flash_quad_pin"),
            ),
            Why::Refused(Refused::Strap(pad)) => mcu::Fault::Strap {
                pin: super::pins::name(pad),
                high: pad != 0,
            },
            Why::NoAnswer(address) => setting(
                "an empty part of the address space",
                mcu::Setting::Address(address),
            ),
            Why::CacheOff(_) => setting(
                "the flash cache",
                mcu::Setting::Asked("a flash read while it is off"),
            ),
            Why::Unmapped(address) => mcu::Fault::UnmappedLoad {
                address,
                pc: pc(from),
            },
            Why::Flash(refusal) => flash_refused(refusal, from),
            Why::Core(missing) => unsupported(fault.core, &missing),
        };
        Some((at, fault))
    }

    fn read(&self, output: usize) -> Option<Time> {
        let gpio = *self.gpios.get(output)?;
        self.chip.off_read(gpio).map(|at| self.time(at))
    }

    fn places(&self, mut saw: impl FnMut(Place)) {
        if !matches!(self.power, Power::On { .. }) {
            return;
        }
        let runs = self.chip.program(self.drove.boot).runs;
        self.chip.places(|place| match runs {
            true => saw(place),
            false => saw(Place::starting_up(place.cpu)),
        });
    }

    fn notes(&self, through: Time) -> Vec<(Time, Note)> {
        let archived = self.archived_notes.iter().cloned();
        let archived = archived.filter(|&(at, _)| at <= through);
        fold_crashes(archived.chain(self.crashes(through)).collect())
    }
}
