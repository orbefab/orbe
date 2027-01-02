//! What the netlist parts of both Espressif chips share: how parse reads their blobs, MAC, draw
//! and ratings, which of their nets are GPIOs, and what of SPI and RMT they send as records.

use std::sync::Arc;

use orbe_espressif::s3::Whole;
use serde::Deserialize;

use crate::active::route::{LedLoad, NetLines, leave_on_edges, led_loads, passes_on_edges};
use crate::active::{Chip, Core, Output, Supply};
use crate::blob::{Blob, Blobs, Role, Sha256};
use crate::diagnostic::{BlobRule, Diagnostic};
use crate::name::Ref;
use crate::netlist::json::{WireRating, WireValue, resolve_limit, resolve_rating, resolve_value};
use crate::netlist::{self, Model, NetId, Netlist, PartId, Rating, Value};
use crate::ratings::{Ceiling, PinCurrent, PinRatings, PinWindow, SupplyMin};

/// The pin pairs the chip joins at DC, for `net.floating`, by pin index: each GPIO to `VCC`
/// and to `GND` through its leakage. A part's GPIOs with nets take the first `2 * n`.
pub(crate) const DC_PATHS: [(usize, usize); 80] = {
    let mut paths = [(0, 0); 80];
    let mut k = 0;
    while k < 40 {
        paths[2 * k] = (2 + k, 0);
        paths[2 * k + 1] = (2 + k, 1);
        k += 1;
    }
    paths
};

/// Volt. How far over a level of its brown-out detector the supply rises before the detector takes
/// it as back over it. No Espressif document gives a figure, so this is an assumption, a fifth of
/// the 0.05 V a chip's level may be off by.
pub(crate) const BROWN_OUT_BAND_V: f64 = 0.01;

/// How many of a part's `names` are GPIOs. `VCC` and `GND` come before them, and `CHIP_PU` after
/// them where the part wires it.
pub(crate) fn gpio_count(names: &[&str]) -> usize {
    names.len() - 2 - usize::from(names.last() == Some(&"CHIP_PU"))
}

/// The GPIO number of each of a part's `names` that is one.
pub(crate) fn gpios<'a>(names: &'a [&'static str]) -> impl Iterator<Item = u8> + 'a {
    names[2..2 + gpio_count(names)].iter().map(|name| {
        name.strip_prefix("GPIO")
            .and_then(|number| number.parse().ok())
            .expect("a GPIO pin name")
    })
}

/// The net of `CHIP_PU`, the last of a part's pins when the part wires it.
pub(crate) fn chip_pu(pins: &[NetId], names: &[&str]) -> Option<NetId> {
    (names.last() == Some(&"CHIP_PU")).then(|| *pins.last().expect("as many nets as names"))
}

/// Farad. The reset delay capacitance on `CHIP_PU`, with 10 kohm to the 3.3 V supply. Espressif's
/// ESP32 and ESP32-S3 Hardware Design Guidelines (Schematic Checklist, "Chip Power-up and Reset
/// Timing") specify 0.1 to 1 uF (`esp32s3-devkitc-1` places 1 uF, `esp32s3-n16r8-board` 1.1 uF),
/// and makers commonly add 1 to 10 uF across `EN`/`RST` and `GND` so automatic uploads start on
/// their own (up to 11.1 uF total). Charged only from the chip's own `VCC`, this capacitance
/// discharges back through the pull-up and the unmodeled ESD clamp diode into the falling 3.3 V
/// rail without stressing the pin, whereas a much larger capacitor or an external source still
/// warns.
const RESET_DELAY_F: f64 = 12e-6;

/// Whether nothing but the chip's own supply can charge `CHIP_PU`, through resistors or a diode
/// that points at the pin, into at most [`RESET_DELAY_F`]. The transistor that resets a board for
/// an upload is such a diode while it idles, as on the ESP32-DevKitC V4. A supply that falls
/// faster than that capacitor empties leaves the pin over `VCC` for a few milliseconds, at each
/// switch-off of Espressif's own circuit, so the pin's ceiling over `VCC` is not judged there. Any
/// other part on the net, such as a source, another chip or a larger capacitor, keeps the ceiling,
/// and so do another pin of this chip, any resistor to another net and any other diode.
pub(crate) fn delayed_reset(netlist: &Netlist, id: PartId) -> bool {
    let (pins, names) = match &netlist.part(id).model {
        Model::Chip(netlist::Chip::Esp32(mcu)) => (&mcu.pins, &mcu.names),
        Model::Chip(netlist::Chip::Esp32s3(mcu)) => (&mcu.pins, &mcu.names),
        _ => return false,
    };
    let Some(reset) = chip_pu(pins, names) else {
        return false;
    };
    let alone = pins.iter().filter(|&&net| net == reset).count() == 1;
    let (vcc, gnd) = (pins[0], pins[1]);
    let across = |pins: [NetId; 2], rail| pins == [reset, rail] || pins == [rail, reset];
    let mut farads = 0.0;
    let own = (netlist.parts())
        .filter(|&(other, part)| other != id && part.model.pins().contains(&reset))
        .all(|(_, part)| match &part.model {
            Model::Resistor(part) => across(part.pins, vcc) || across(part.pins, gnd),
            Model::Diode(part) => part.pins == [vcc, reset],
            Model::Switch(part) => across(part.pins, gnd),
            Model::Capacitor(part) => {
                farads += part.capacitance.si.get();
                across(part.pins, gnd) && part.initial.is_none()
            }
            _ => false,
        });
    alone && own && farads <= RESET_DELAY_F
}

/// What the parts of a netlist take whole of what an Espressif chip sends.
struct Takers<'a> {
    netlist: &'a Netlist,
    lines: NetLines,
    leds: Vec<LedLoad>,
    /// The package pins `[CS, SCLK, D0..D3]` of each part that takes SPI transfers.
    spi: Vec<(PartId, [usize; 6])>,
    /// Those of them that are shift registers.
    shifters: Vec<PartId>,
    /// The `SCLK` of each part that takes them, and whether it reads them no other way.
    clocks: Vec<(NetId, bool)>,
    /// The `SCLK` of each SD card, which answers on MISO.
    cards: Vec<NetId>,
    /// `CS` and `RST` of each part that reads SPI no other way.
    frames: Vec<NetId>,
    /// The `DIN` of each LED strip.
    strips: Vec<(PartId, usize)>,
}

impl Takers<'_> {
    fn net(&self, part: PartId, pin: usize) -> NetId {
        self.netlist.part(part).model.pins()[pin]
    }

    /// The outputs of `chip`, one bit each, that `are` so.
    fn outputs(chip: &Chip, are: impl Fn(&Output) -> bool) -> u64 {
        let outputs = chip.outputs.iter().enumerate();
        outputs.fold(0, |bits, (k, output)| bits | u64::from(are(output)) << k)
    }

    /// Whether `nets`, which one pad of `chip` is on, hold no pin but that pad's and those that
    /// `may` be there.
    fn alone(&self, chip: &Chip, nets: &[NetId], may: impl Fn(PartId, usize) -> bool) -> bool {
        let mut own = 0;
        for (id, part) in self.netlist.parts() {
            for (pin, net) in part.model.pins().iter().enumerate() {
                if !nets.contains(net) || may(id, pin) {
                    continue;
                }
                own += 1;
                if Some(id) != chip.part || own > 1 {
                    return false;
                }
            }
        }
        own == 1
    }

    fn resistor(&self, part: PartId) -> bool {
        matches!(self.netlist.part(part).model, Model::Resistor(_))
    }

    /// Whether `output`'s line holds LED strips' `DIN` and resistors, and nothing else. Any other
    /// part there reads its edges, and so do the strips then.
    fn takes_pulses(&self, chip: &Chip, output: &Output) -> bool {
        let line = self.lines.line(output.pin);
        let strip = |part, pin| self.strips.contains(&(part, pin));
        (self.strips.iter()).any(|&(part, pin)| line.contains(&self.net(part, pin)))
            && self.alone(chip, line, |part, pin| {
                strip(part, pin) || self.resistor(part)
            })
    }

    /// Whether `output`'s line, or with `driven` false its net alone, holds only the SPI inputs
    /// `pins` of parts that take transfers, resistors, LEDs that show its level and capacitors,
    /// as [`crate::active::route`] has a transfer's lines. That judges each capacitor by the clock
    /// a transfer runs at. A shift register reads its edges past any capacitor.
    fn takes_spi(
        &self,
        chip: &Chip,
        output: &Output,
        pins: std::ops::Range<usize>,
        driven: bool,
    ) -> bool {
        let net = output.pin;
        let own = [net];
        let nets = if driven { self.lines.line(net) } else { &own };
        let pulls = |part: PartId| {
            let ends = self.netlist.part(part).model.pins();
            driven || ends.iter().any(|&end| end != net && self.lines.fixed(end))
        };
        let rails = [output.vcc, output.gnd];
        let shifts = (self.shifters.iter())
            .any(|&part| (self.netlist.part(part).model.pins().iter()).any(|n| nets.contains(n)));
        let load = |part: PartId| {
            driven && !shifts && matches!(self.netlist.part(part).model, Model::Capacitor(_))
        };
        self.alone(chip, nets, |part, pin| {
            let mut spi = self.spi.iter();
            spi.any(|(taker, at)| *taker == part && at[pins.clone()].contains(&pin))
                || self.resistor(part) && pulls(part)
                || load(part)
                || (self.leds.iter()).any(|led| led.led == part && led.on(net, rails))
        })
    }

    /// Whether each part that takes transfers clocked by `output` has its data from an output of
    /// `chip` in `data`, one bit each.
    fn feeds(&self, chip: &Chip, output: &Output, data: u64) -> bool {
        self.spi.iter().all(|&(part, pins)| {
            let own = |pin: usize| self.net(part, pins[pin]);
            let on = |other: &Output| self.lines.same(other.pin, own(2));
            !self.lines.same(own(1), output.pin)
                || (chip.outputs.iter().enumerate()).all(|(k, o)| !on(o) || data >> k & 1 != 0)
        })
    }

    /// Whether `output` clocks a part that takes SPI transfers, or with `only` one that reads them
    /// no other way.
    fn clocks(&self, output: &Output, only: bool) -> bool {
        let mut clocks = self.clocks.iter().filter(|clock| clock.1 || !only);
        clocks.any(|&(net, _)| self.lines.same(net, output.pin))
    }
}

/// Has each ESP32 and ESP32-S3 send as records what the parts on its pads take whole, and the
/// rest by the edges of its pads.
///
/// - The bytes of an SPI bus whose clock a display or an SD card reads. Another part on its clock
///   or data line that needs the edges leaves a TFT to read its pins. An SD card or a QSPI panel
///   has no other way to take them, so there it ends the run with `chip.link_unsupported`. Its
///   `CS` and `RST` stay plain levels on an ESP32, and each move of one starts its next byte
///   anew. An ESP32-S3 also sends a MAX7219 its bytes, where nothing else is on the lines.
/// - The levels of an RMT send to a line that holds only LED strips' `DIN` and resistors. A line
///   after a strip that needs edges, such as one through a level shifter, needs them from the
///   start.
pub(crate) fn tell(netlist: &Netlist, actives: &mut [Chip]) {
    use super::Mcu::{Esp32, Esp32s3};
    let host = |chip: &Chip| matches!(chip.core, Core::Mcu(Esp32(_) | Esp32s3(_)));
    if !actives.iter().any(host) {
        return;
    }
    let mut takers = Takers {
        netlist,
        lines: NetLines::new(netlist),
        leds: led_loads(netlist),
        spi: Vec::new(),
        shifters: Vec::new(),
        clocks: Vec::new(),
        cards: Vec::new(),
        frames: Vec::new(),
        strips: Vec::new(),
    };
    let on_edges = passes_on_edges(netlist, actives);
    for (slot, chip) in actives.iter().enumerate() {
        if let Some(target) = &chip.takes.spi {
            (takers.clocks).push((target.sclk, !target.edges));
            let card = crate::device::sd_card::card(netlist, chip).map(|_| target.sclk);
            takers.cards.extend(card);
        }
        let Some(part) = chip.part else {
            continue;
        };
        if let Some((target, pins)) = chip.takes.spi.and_then(|spi| Some((spi, spi.pins?))) {
            let framed = target.shifts.is_none();
            takers.spi.push((part, pins));
            takers.shifters.extend((!framed).then_some(part));
            let model = &netlist.part(part).model;
            let reset =
                |name: &str| framed && name == "RST" && chip.signals.iter().any(|s| s.0 == name);
            let names = model.pin_names().iter().zip(model.pins());
            let resets = names.filter(|(name, _)| reset(name)).map(|(_, &net)| net);
            takers
                .frames
                .extend(framed.then_some(target.cs).into_iter().chain(resets));
        }
        // A part that samples its supply, such as a servo, acts while a level lasts, so it takes
        // the edges.
        let whole = !chip.core.tracks_supply() && !on_edges.contains(&slot);
        takers.strips.extend(
            chip.takes
                .pulses_pin
                .filter(|_| whole)
                .map(|din| (part, din)),
        );
    }
    let mut sends = Vec::new();
    for (slot, chip) in actives.iter_mut().enumerate() {
        if !host(chip) {
            continue;
        }
        let only = Takers::outputs(chip, |output| takers.clocks(output, true));
        let pulses = Takers::outputs(chip, |output| takers.takes_pulses(chip, output));
        let spi = |pins: std::ops::Range<usize>, driven| {
            Takers::outputs(chip, |output| {
                takers.takes_spi(chip, output, pins.clone(), driven)
            })
        };
        let whole = Whole {
            cs: spi(0..1, true),
            clock: spi(1..2, true) & Takers::outputs(chip, |output| takers.clocks(output, false)),
            data: spi(2..6, true),
            miso: spi(2..6, false),
            pulses,
            only,
        };
        let on = |nets: &[NetId]| {
            Takers::outputs(chip, |output| {
                (nets.iter()).any(|&net| takers.lines.same(net, output.pin))
            })
        };
        let (frames, answers) = (on(&takers.frames), on(&takers.cards));
        // An ESP32 tells its transfers whole by their clock alone.
        let clocks = Takers::outputs(chip, |output| {
            takers.clocks(output, false) && takers.feeds(chip, output, whole.data)
        });
        let clocks = only | clocks & whole.clock;
        let whole = Whole {
            clock: clocks & whole.clock,
            ..whole
        };
        sends.extend((0..64).filter(|k| clocks >> k & 1 != 0).map(|k| (slot, k)));
        match &mut chip.core {
            Core::Mcu(Esp32(esp32)) if clocks | pulses != 0 => {
                let list = |bits: u64| (0..64).filter(|k| bits >> k & 1 != 0).collect::<Vec<_>>();
                let spi = [clocks, frames, answers].map(list);
                (esp32.mcu).tell(spi.each_ref().map(Vec::as_slice), &list(pulses));
            }
            Core::Mcu(Esp32s3(esp32s3)) => esp32s3.mcu.tell(whole),
            _ => {}
        }
    }
    leave_on_edges(&takers.lines, actives, host, &sends);
}

/// A part's ratings on `VCC` and each wired GPIO, from its nets and their pins' names.
/// Every window is over `GND`: `VCC` takes `-rail_margin` to `supply_voltage`, and each wired
/// GPIO takes `-rail_margin` to `VCC + rail_margin`. Each wired GPIO is an output for
/// `pin_current`, and `VCC` and `GND` carry `supply_current`.
pub(crate) fn pin_ratings(ratings: &Ratings, pins: &[NetId], names: &[&'static str]) -> PinRatings {
    let si = |value: &Option<Value>| value.as_ref().map(|value| value.si.get());
    let margin = si(&ratings.rail_margin);
    let supply = si(&ratings.supply_voltage);
    let mut windows = Vec::new();
    if margin.is_some() || supply.is_some() {
        windows.push(PinWindow {
            pin: names[0],
            net: pins[0],
            below: margin,
            above: supply.map(Ceiling::Fixed),
        });
    }
    if let Some(margin) = margin {
        for (&pin, &net) in names[2..].iter().zip(&pins[2..]) {
            windows.push(PinWindow {
                pin,
                net,
                below: Some(margin),
                above: Some(Ceiling::OverSupply(margin)),
            });
        }
    }
    let supply_mins = si(&ratings.supply_min)
        .map(|min| SupplyMin {
            pin: names[0],
            net: pins[0],
            gnd: pins[1],
            min,
            clock_hz: None,
        })
        .into_iter()
        .collect();
    let currents = ratings.pin_current.is_some() || ratings.supply_current.is_some();
    PinRatings {
        outputs: if currents {
            names[2..2 + gpio_count(names)].to_vec()
        } else {
            Vec::new()
        },
        pin_current: ratings.pin_current.clone().map(PinCurrent::Each),
        supply_current: ratings.supply_current.clone(),
        vcc: (names[0], pins[0]),
        gnd: (names[1], pins[1]),
        windows,
        supply_mins,
        supply_max: None,
    }
}

/// The supply at which a chip's own conductance draws each current of its part's `draw`, volt.
/// ESP32-S3 Series Datasheet v2.2 Section 5.6.1 measures every current with a 3.3 V supply. ESP32
/// Series Datasheet v5.3 names none for its Table 4-2, and measures its radio with 3.3 V in
/// Section 5.4.
const DRAW_AT: f64 = 3.3;

/// Picoseconds a chip's own draw takes to move linearly from one load's current to the next.
/// The datasheets give each row's current and not how a chip moves between them, so this is an
/// assumption, and a part's `not_simulated` says so. A step settles the ESP32-S3-DevKitC's 3.3 V
/// rail, 2.5 mohm against about 43 uF, at steps of about 2 ns, and so cost about 85 to 200 steps a
/// change. 5 us is under a sixth of the shortest frame an ESP32-S3 sends, about 34 us at an OFDM
/// rate, and a twentieth of the 100 us a new count of running cores holds before its row applies.
/// Changes inside one another's ramp add, so each row keeps its charge.
pub(crate) const DRAW_RAMP_PS: u64 = 5_000_000;

/// Has `chip` draw its own current from `vcc` into `gnd`, the ampere of `rows` at its load's place.
pub(crate) fn draw_from(chip: &mut Chip, vcc: NetId, gnd: NetId, rows: &[f64]) {
    chip.supply = Some(Supply {
        vcc,
        gnd,
        conductances: rows.iter().map(|amps| amps / DRAW_AT).collect(),
        ramp: DRAW_RAMP_PS,
        held: Arc::from([]),
        lows: [None, None],
    });
    if let Core::Mcu(mcu) = &mut chip.core {
        mcu.ramp_load(DRAW_RAMP_PS);
    }
}

/// Ampere, each greater than 0: the CPUs at 40, 80, 160 and 240 MHz, each with no core running,
/// one, and both.
pub type CpuDraw = [[Value; 3]; 4];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireCpu {
    mhz_40: WireCores,
    mhz_80: WireCores,
    mhz_160: WireCores,
    mhz_240: WireCores,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireCores {
    idle: WireValue,
    one_core: WireValue,
    two_cores: WireValue,
}

/// Ampere, each greater than 0: a frame on the air at an 802.11b, an 802.11g and an 802.11n rate.
pub type TxDraw = [Value; 3];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireTx {
    dsss: WireValue,
    ofdm: WireValue,
    ht: WireValue,
}

/// Each current of `wire`, every one greater than 0.
pub(crate) fn resolve_tx_draw(
    part: &Ref,
    wire: WireTx,
    out: &mut Vec<Diagnostic>,
) -> Option<TxDraw> {
    let mut amp = |field: &'static str, value| resolve_value(part, field, "A", true, value, out);
    let dsss = amp("draw.wifi_tx.dsss", wire.dsss);
    let ofdm = amp("draw.wifi_tx.ofdm", wire.ofdm);
    let ht = amp("draw.wifi_tx.ht", wire.ht);
    Some([dsss?, ofdm?, ht?])
}

/// Each current of `wire`, every one greater than 0.
pub(crate) fn resolve_cpu_draw(
    part: &Ref,
    wire: WireCpu,
    out: &mut Vec<Diagnostic>,
) -> Option<CpuDraw> {
    let mut amp = |field: &'static str, value| resolve_value(part, field, "A", true, value, out);
    let mut row = |fields: [&'static str; 3], cores: WireCores| {
        [
            amp(fields[0], cores.idle),
            amp(fields[1], cores.one_core),
            amp(fields[2], cores.two_cores),
        ]
    };
    let rows = [
        row(
            [
                "draw.cpu.mhz_40.idle",
                "draw.cpu.mhz_40.one_core",
                "draw.cpu.mhz_40.two_cores",
            ],
            wire.mhz_40,
        ),
        row(
            [
                "draw.cpu.mhz_80.idle",
                "draw.cpu.mhz_80.one_core",
                "draw.cpu.mhz_80.two_cores",
            ],
            wire.mhz_80,
        ),
        row(
            [
                "draw.cpu.mhz_160.idle",
                "draw.cpu.mhz_160.one_core",
                "draw.cpu.mhz_160.two_cores",
            ],
            wire.mhz_160,
        ),
        row(
            [
                "draw.cpu.mhz_240.idle",
                "draw.cpu.mhz_240.one_core",
                "draw.cpu.mhz_240.two_cores",
            ],
            wire.mhz_240,
        ),
    ];
    let all = |values: [Option<Value>; 3]| -> Option<[Value; 3]> {
        let [a, b, c] = values;
        Some([a?, b?, c?])
    };
    let [c40, c80, c160, c240] = rows.map(all);
    Some([c40?, c80?, c160?, c240?])
}

/// An Espressif chip's ratings. Each is `None` when the part leaves it unrated.
#[derive(Clone, Debug, PartialEq)]
pub struct Ratings {
    /// Ampere. The current through any one wired GPIO.
    pub pin_current: Option<Rating>,
    /// Ampere. The current through `VCC`, and the current through `GND`.
    pub supply_current: Option<Rating>,
    /// Volt. How far `VCC` and each wired GPIO may sit below `GND`, and each wired GPIO above
    /// `VCC`.
    pub rail_margin: Option<Value>,
    /// Volt. The most `VCC` may sit above `GND`.
    pub supply_voltage: Option<Value>,
    /// Volt. The least operating `VCC` may sit above `GND`.
    pub supply_min: Option<Value>,
}

/// Every key is required, and `null` leaves that rating out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireRatings {
    #[serde(default)]
    pub(super) pin_current: Option<WireRating>,
    #[serde(default)]
    pub(super) supply_current: Option<WireRating>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub(super) rail_margin: Option<WireValue>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub(super) supply_voltage: Option<WireValue>,
    #[serde(default)]
    pub(super) supply_min: Option<WireValue>,
}

pub(crate) fn resolve_ratings(
    part: &Ref,
    wire: WireRatings,
    out: &mut Vec<Diagnostic>,
) -> Option<Ratings> {
    let rail_margin = resolve_limit(part, "ratings.rail_margin", "V", wire.rail_margin, out);
    let supply_voltage = resolve_limit(
        part,
        "ratings.supply_voltage",
        "V",
        wire.supply_voltage,
        out,
    );
    let supply_min = resolve_limit(part, "ratings.supply_min", "V", wire.supply_min, out);
    let pin_current = resolve_rating(part, "ratings.pin_current", "A", wire.pin_current, out);
    let supply_current = resolve_rating(
        part,
        "ratings.supply_current",
        "A",
        wire.supply_current,
        out,
    );
    Some(Ratings {
        pin_current: pin_current?,
        supply_current: supply_current?,
        rail_margin: rail_margin?,
        supply_voltage: supply_voltage?,
        supply_min: supply_min?,
    })
}

/// A MAC written as six pairs of hex digits joined by `:`, such as `02:a1:b2:c3:d4:e5`. A
/// group address, bit 0 of the first byte set, is refused, as IDF's `esp_base_mac_addr_set`
/// refuses one, since a station sends from a unicast address.
pub(crate) fn mac<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<[u8; 6]>, D::Error> {
    let text = String::deserialize(deserializer)?;
    let mut mac = [0; 6];
    let mut pairs = text.split(':');
    let parsed = mac.iter_mut().all(|byte| {
        pairs
            .next()
            .filter(|pair| pair.len() == 2 && pair.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            .map(|value| *byte = value)
            .is_some()
    }) && pairs.next().is_none();
    if !parsed {
        return Err(serde::de::Error::custom(format!(
            "`{text}` is not a MAC; write six pairs of hex digits joined by `:`, such as `02:a1:b2:c3:d4:e5`"
        )));
    }
    if mac[0] & 1 != 0 {
        return Err(serde::de::Error::custom(format!(
            "`{text}` is a group address, and a station's MAC is unicast, with bit 0 of its first byte clear"
        )));
    }
    Ok(Some(mac))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum WireFirmware {
    Elf(WireBlob),
    Flash(Vec<WireRegion>),
}

impl WireFirmware {
    /// The SHA-256 of each blob it names.
    pub(crate) fn blob_names(&self) -> Vec<Sha256> {
        match self {
            WireFirmware::Elf(elf) => vec![elf.sha256],
            WireFirmware::Flash(regions) => regions.iter().map(|region| region.sha256).collect(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireRegion {
    pub(crate) offset: u32,
    #[serde(deserialize_with = "sha256")]
    pub(crate) sha256: Sha256,
    pub(crate) bytes: u64,
}

impl WireRegion {
    pub(crate) fn blob(&self) -> WireBlob {
        WireBlob {
            sha256: self.sha256,
            bytes: self.bytes,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireBlob {
    #[serde(deserialize_with = "sha256")]
    pub(crate) sha256: Sha256,
    pub(crate) bytes: u64,
}

fn sha256<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Sha256, D::Error> {
    let text = String::deserialize(deserializer)?;
    Sha256::parse(&text)
        .ok_or_else(|| serde::de::Error::custom(format!("`{text}` is not 64 lowercase hex digits")))
}

/// The blob `wire` names, when `blobs` has it under that name, it hashes to that name, and its
/// length is the netlist's.
pub(crate) fn find(
    part: &Ref,
    role: Role,
    wire: &WireBlob,
    blobs: &Blobs,
    out: &mut Vec<Diagnostic>,
) -> Option<Blob> {
    let mut fail = |rule, found| {
        out.push(Diagnostic::NetlistBlob {
            part: part.clone(),
            role,
            sha256: wire.sha256,
            rule,
            bytes: wire.bytes,
            found,
            source: blobs.source(),
        });
        None
    };
    let Some(bytes) = blobs.get(&wire.sha256) else {
        return fail(BlobRule::Missing, None);
    };
    let found = Some(bytes.len() as u64);
    if Sha256::of(bytes) != wire.sha256 {
        return fail(BlobRule::Hash, found);
    }
    if found != Some(wire.bytes) {
        return fail(BlobRule::Length, found);
    }
    Some(Blob {
        role,
        sha256: wire.sha256,
        bytes: bytes.clone(),
    })
}
