//! The `esp32` part, the classic ESP32: its netlist struct and how parse reads it, its flash and
//! ROM, and the outputs and watches its wired GPIOs give the circuit around
//! `orbe_espressif::esp32::Bridge`.

use std::ops::Range;
use std::sync::Arc;

use serde::Deserialize;

use orbe_espressif::esp32::{self as chip_crate, Boot, Bridge, Revision};

use super::espressif::{
    CpuDraw, DC_PATHS, Ratings, TxDraw, WireBlob, WireCpu, WireFirmware, WireRatings, WireTx,
    chip_pu, draw_from, find, gpio_count, gpios, mac, pin_ratings, resolve_cpu_draw,
    resolve_ratings, resolve_tx_draw,
};
use crate::active::route::{NetLines, passes_on_edges};
use crate::active::{Chip, Core};
use crate::blob::{Blob, Blobs, Role};
use crate::diagnostic::{Diagnostic, FirmwareRule};
use crate::mna::Node;
use crate::name::Ref;
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::{
    ParseCtx, PinMap, WireRating, WireValue, resolve_rating, resolve_some_pins, resolve_value,
};
use crate::netlist::{Model, NetId, Netlist, PartId, Rating, Threshold, Value};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage};
use crate::ratings::{PinCurrent, PinRatings, least_quiet_supply};
use crate::watch::{SUPPLY_BOUND_INSIDE_V, Signal, Watch};

const _: () = assert!(Esp32::PINS.len() - 3 <= DC_PATHS.len() / 2);

pub(crate) fn dc_paths(mcu: &Esp32) -> &'static [(usize, usize)] {
    &DC_PATHS[..2 * gpio_count(&mcu.names)]
}

/// Volt. The supply the chip starts at: the least one the ESP32 Series Datasheet v5.3, Table 5-2,
/// recommends with a 3.3 V flash. The chip alone takes 2.3 V.
const SUPPLY_ON_V: f64 = 3.0;
/// Volt. The supply at and below which the chip is off, the least one Table 5-2 recommends for the
/// chip alone. Below it Section 2.5.2 asks for `CHIP_PU` to be held low.
const SUPPLY_OFF_V: f64 = 2.3;
/// The share of its supply `CHIP_PU` releases the chip above, and the volts it holds it in reset
/// at or below. Datasheet v5.3, Table 5-3, `VIH_nRST` at least 0.75 VDD and `VIL_nRST` at most
/// 0.6 V. The sheet gives no hysteresis, so the band between the two is the hysteresis.
const CHIP_PU_HIGH: f64 = 0.75;
const CHIP_PU_LOW_V: f64 = 0.6;

/// Volt. How far over a level of its brown-out detector the supply rises before the detector takes
/// it as back over it. No Espressif document gives a figure, so this is an assumption, a fifth of
/// the 0.05 V a chip's level may be off by.
const BROWN_OUT_BAND_V: f64 = 0.01;

/// The pads with no output and no pulls. Datasheet v5.3, Section 2.2.
const INPUT_ONLY: Range<u8> = 34..40;
/// The pads the chip powers from its `VDD_SDIO` pin, apart from the flash's.
/// Datasheet v5.3, Table 2-1.
const SDIO: [u8; 2] = [16, 17];

/// The chip `mcu` describes. With `radio` it has its Wi-Fi radio.
pub(crate) fn chip(part: PartId, mcu: &Esp32, radio: bool) -> Chip {
    let (vcc, gnd) = (mcu.pins[0], mcu.pins[1]);
    let gpios: Vec<u8> = gpios(&mcu.names).collect();
    let pins = &mcu.pins[2..2 + gpios.len()];
    let pads = super::Pads {
        vcc,
        gnd,
        output: &mcu.output,
        leakage: mcu.leakage_resistance.si.get(),
        off: SUPPLY_OFF_V,
        pads: (pins.iter().zip(&gpios))
            .map(|(&net, gpio)| {
                let pull = |value: &Value| (!INPUT_ONLY.contains(gpio)).then(|| value.si.get());
                super::Pad {
                    net,
                    stage: SDIO.contains(gpio).then_some(&mcu.sdio_output),
                    pull_up: pull(&mcu.pull_up_resistance),
                    strong_pull_up: None,
                    pull_down: pull(&mcu.pull_down_resistance),
                    threshold: &mcu.input_threshold,
                }
            })
            .collect(),
    };
    let (outputs, mut watches) = pads.build();
    let names = &mcu.names[2..2 + gpios.len()];
    let mut signals: Vec<(&'static str, usize)> =
        names.iter().enumerate().map(|(n, &pin)| (pin, n)).collect();
    let over_gnd = |net, offset| Signal {
        terms: vec![(Node::from(net), 1.0), (Node::from(gnd), -1.0)],
        offset,
    };
    watches.push(Watch {
        // From the least supply `rating.supply_low` takes as at the minimum.
        rise: over_gnd(vcc, least_quiet_supply(SUPPLY_ON_V) - SUPPLY_BOUND_INSIDE_V),
        fall: over_gnd(vcc, SUPPLY_OFF_V),
        gate: None,
        guaranteed: None,
    });
    watches.extend(chip_crate::BROWN_OUT_V.map(|level| Watch {
        rise: over_gnd(vcc, level + BROWN_OUT_BAND_V),
        fall: over_gnd(vcc, level),
        gate: None,
        guaranteed: None,
    }));
    if let Some(chip_pu) = mcu.chip_pu() {
        signals.push(("CHIP_PU", watches.len()));
        watches.push(Watch {
            rise: Signal {
                terms: vec![
                    (Node::from(chip_pu), 1.0),
                    (Node::from(vcc), -CHIP_PU_HIGH),
                    (Node::from(gnd), CHIP_PU_HIGH - 1.0),
                ],
                offset: 0.0,
            },
            fall: over_gnd(chip_pu, CHIP_PU_LOW_V),
            // Like a pad, it reads low while the chip has no supply.
            gate: Some(vec![over_gnd(vcc, SUPPLY_OFF_V)]),
            guaranteed: None,
        });
    }
    // The voltage of each ADC pad, in the order the bridge reads them.
    let samples = (pins.iter().zip(&gpios))
        .filter(|&(_, &gpio)| chip_crate::adc_pad(gpio))
        .map(|(&pin, _)| over_gnd(pin, 0.0))
        .collect();
    signals.sort_unstable();

    let mut chip = chip_crate::Esp32::power_on(&Boot {
        revision: mcu.firmware.revision,
        rom: &mcu.firmware.rom.bytes,
        flash: Arc::clone(&mcu.firmware.flash),
        nets: &gpios,
    })
    .expect("parse checked the ROM and the flash");
    if let Some(mac) = mcu.mac {
        chip.use_mac(mac);
    }
    if radio {
        chip.use_radio();
    }
    // A part with a draw table follows what the chip does, so each change of it is a stop.
    if mcu.draw.is_some() {
        chip.follow_load();
    }
    let output_pins = names.to_vec();
    let mut chip = super::chip(
        part,
        outputs,
        output_pins,
        watches,
        signals,
        samples,
        Bridge::new(chip, gpios),
    );
    if let Some(draw) = &mcu.draw {
        let rows = chip_crate::Load::ALL.map(|load| draw.current(load).si.get());
        draw_from(&mut chip, vcc, gnd, &rows);
    }
    chip
}

/// Has each classic ESP32 send as records what the parts on its pads take whole.
///
/// - The bytes of an SPI bus whose clock a display reads. It has no other way to take them, so
///   another part on its clock or data line ends the run with `chip.link_unsupported`. A display's
///   `CS` and `RST` stay plain levels, and each move of one starts its next byte anew.
/// - The levels of an RMT send to a line that holds only LED strips' `DIN` and resistors. Any
///   other part on the line reads its edges, and so do the strips then. A line after a strip that
///   needs edges, such as one through a level shifter, needs them from the start.
pub(crate) fn tell(netlist: &Netlist, actives: &mut [Chip]) {
    let host = |chip: &Chip| matches!(chip.core, Core::Mcu(super::Mcu::Esp32(_)));
    if !actives.iter().any(host) {
        return;
    }
    let lines = NetLines::new(netlist);
    let mut clocks = Vec::new();
    let mut frames = Vec::new();
    let mut strips = Vec::new();
    let on_edges = passes_on_edges(netlist, actives);
    for (slot, chip) in actives.iter().enumerate() {
        let Some(part) = chip.part else {
            continue;
        };
        if let Some(display) = chip.takes.spi.filter(|target| target.shifts.is_none()) {
            clocks.push(display.sclk);
            frames.push(display.cs);
            let signals = chip.signals.iter().filter(|(name, _)| *name == "RST");
            let model = &netlist.part(part).model;
            let pins = signals.filter_map(|(name, _)| {
                let names = model.pin_names().iter();
                names.zip(model.pins()).find(|(pin, _)| *pin == name)
            });
            frames.extend(pins.map(|(_, &net)| net));
        }
        // A part that samples its supply, such as a servo, acts while a level lasts, so it takes
        // the edges.
        let whole = !chip.core.tracks_supply() && !on_edges.contains(&slot);
        if let Some(din) = chip.takes.pulses_pin.filter(|_| whole) {
            strips.push((part, din));
        }
    }
    let on = |chip: &Chip, nets: &[NetId]| -> Vec<usize> {
        let outputs = chip.outputs.iter().enumerate();
        let on = outputs.filter(|(_, output)| nets.iter().any(|&net| lines.same(net, output.pin)));
        on.map(|(k, _)| k).collect()
    };
    for chip in actives.iter_mut().filter(|chip| host(chip)) {
        let (clocks, frames) = (on(chip, &clocks), on(chip, &frames));
        let only_strips = |net: NetId| {
            let line = lines.line(net);
            let (mut strip, mut own) = (false, 0);
            for (id, part) in netlist.parts() {
                for (pin, at) in part.model.pins().iter().enumerate() {
                    if !line.contains(at) || matches!(part.model, Model::Resistor(_)) {
                        continue;
                    }
                    let takes = strips.contains(&(id, pin));
                    strip |= takes;
                    if !takes && Some(id) != chip.part {
                        return false;
                    }
                    own += usize::from(!takes);
                }
            }
            strip && own == 1
        };
        let outputs = chip.outputs.iter().enumerate();
        let pulses = outputs.filter(|(_, output)| only_strips(output.pin));
        let pulses: Vec<usize> = pulses.map(|(k, _)| k).collect();
        if clocks.is_empty() && pulses.is_empty() {
            continue;
        }
        let Core::Mcu(super::Mcu::Esp32(esp32)) = &mut chip.core else {
            unreachable!("filtered above");
        };
        esp32.mcu.tell(&clocks, &frames, &pulses);
    }
}

/// A classic ESP32 with the bytes of its flash, which starts in the mask ROM as the real one does.
///
/// `VCC` and `GND` need nets, and every GPIO is optional. A GPIO with no net is neither stamped
/// nor watched. One with a net drives through `output` from `VCC` and into `GND`, pulls up and
/// down through its resistances, or is off, as the firmware sets it. GPIO16 and GPIO17 drive high
/// through `sdio_output`, and GPIO34 to GPIO39 neither drive nor pull. Each leaks to `VCC` and to
/// `GND` through `leakage_resistance`, and reads its level through `input_threshold`. Only parse
/// builds one.
#[derive(Clone, Debug, PartialEq)]
pub struct Esp32 {
    /// `VCC`, `GND`, then each GPIO with a net, in `PINS` order, then `CHIP_PU` when it has one.
    pub pins: Vec<NetId>,
    /// The name of each of `pins`.
    pub names: Vec<&'static str>,
    pub firmware: Esp32Firmware,
    /// Each GPIO's stage at its strongest, the drive strength 3 of `FUN_DRV`. Each step below it
    /// halves the current the stage gives, so it doubles its resistances.
    pub output: OutputStage,
    /// `output`, with the resistance GPIO16 and GPIO17 drive high through.
    pub sdio_output: OutputStage,
    /// Ohm. Every GPIO's but GPIO34 to GPIO39's.
    pub pull_up_resistance: Value,
    pub pull_down_resistance: Value,
    /// Ohm. Every GPIO's to `VCC` and again to `GND`, in every drive state.
    pub leakage_resistance: Value,
    pub input_threshold: Threshold,
    /// The MAC its eFuses hold. `None` keeps the chip crate's own.
    pub mac: Option<[u8; 6]>,
    /// The chip's own draw from its supply in each row of the datasheet's current tables. `None`
    /// leaves it out, and the chip then draws only what its pins pass.
    pub draw: Option<Esp32Draw>,
    /// The ratings the run checks. `None` leaves the chip unrated.
    pub ratings: Option<Esp32Ratings>,
}

/// A classic ESP32's ratings. Its datasheet characterizes what a pin sources and what it sinks
/// apart, and what GPIO16 and GPIO17 source below the others.
#[derive(Clone, Debug, PartialEq)]
pub struct Esp32Ratings {
    /// Its `pin_current` is what each GPIO may source, and what it may sink without
    /// `sink_current`.
    pub common: Ratings,
    /// Ampere. What GPIO16 and GPIO17 may source, `None` for as much as the others.
    pub sdio_current: Option<Rating>,
    /// Ampere. What any one GPIO may sink.
    pub sink_current: Option<Rating>,
}

/// Ampere, each greater than 0. The chip's own draw at `VCC` = 3.3 V in each row of ESP32 Series
/// Datasheet v5.3, Tables 4-2 and 5-4, that the model can stand in.
#[derive(Clone, Debug, PartialEq)]
pub struct Esp32Draw {
    /// Without its supply, or held in reset by `CHIP_PU`.
    pub off: Value,
    pub light_sleep: Value,
    pub deep_sleep: Value,
    /// The radio is tuned to a channel and sends nothing.
    pub wifi_rx: Value,
    /// A frame on the air at an 802.11b, an 802.11g and an 802.11n rate.
    pub wifi_tx: TxDraw,
    /// The CPUs at 40, 80, 160 and 240 MHz with the radio off.
    pub cpu: CpuDraw,
}

impl Esp32Draw {
    /// The current it draws in `load` at 3.3 V.
    pub fn current(&self, load: chip_crate::Load) -> &Value {
        match load {
            chip_crate::Load::Off => &self.off,
            chip_crate::Load::LightSleep => &self.light_sleep,
            chip_crate::Load::DeepSleep => &self.deep_sleep,
            chip_crate::Load::Rx => &self.wifi_rx,
            chip_crate::Load::Tx(modulation) => &self.wifi_tx[modulation as usize],
            chip_crate::Load::Cpu { clock, running } => {
                &self.cpu[clock as usize][usize::from(running)]
            }
        }
    }
}

/// What an `esp32` starts from.
#[derive(Clone, Debug, PartialEq)]
pub struct Esp32Firmware {
    pub rom: Blob,
    /// The chip revision `rom` belongs to.
    pub revision: Revision,
    /// In netlist order.
    pub regions: Vec<Blob>,
    /// The whole flash the regions make, `0xFF` where no region lies.
    pub flash: Arc<[u8]>,
}

impl Esp32 {
    /// The mask ROMs the model runs, each as its SHA-256, its length and the revision of the chip
    /// it starts. Revision 0's ROM is also revision 1's.
    pub const ROMS: [(&'static str, u64, Revision); 2] = [
        (
            "bef39889393de40d7ae8dcf1cfe0bba32435a96a0b6ec35839724a9fddd6049f",
            845_900,
            Revision::V1,
        ),
        (
            "920b70635440517866aab2230964a570d2cf2b676658d93c52fbac108c1cca31",
            857_500,
            Revision::V3,
        ),
    ];

    /// The supply pins, the GPIOs a board can wire, and the optional `CHIP_PU` reset pin.
    pub const PINS: [&'static str; 31] = chip_crate::PINS;
    /// How many of [`PINS`](Self::PINS) a part must wire: `VCC` and `GND`.
    pub(crate) const REQUIRED: usize = 2;

    /// The net of `CHIP_PU`, when the part wires it.
    pub fn chip_pu(&self) -> Option<NetId> {
        chip_pu(&self.pins, &self.names)
    }

    /// Its ratings, `None` when it has no `ratings` object.
    pub(crate) fn pin_ratings(&self) -> Option<PinRatings> {
        let ratings = self.ratings.as_ref()?;
        let mut rated = pin_ratings(&ratings.common, &self.pins, &self.names);
        let each = &ratings.common.pin_current;
        let sink = ratings.sink_current.as_ref().or(each.as_ref());
        let sdio = ratings.sdio_current.as_ref().or(each.as_ref());
        if sink.is_none() && sdio.is_none() {
            return Some(rated);
        }
        rated.outputs = self.names[2..2 + gpio_count(&self.names)].to_vec();
        let ways = gpios(&self.names).map(|gpio| {
            let source = if SDIO.contains(&gpio) {
                sdio
            } else {
                each.as_ref()
            };
            [source.cloned(), sink.cloned()]
        });
        rated.pin_current = Some(PinCurrent::Ways(ways.collect()));
        Some(rated)
    }

    /// The pin it draws its supply from, `VCC`, which joins every power pin of the package,
    /// with its net.
    pub(crate) fn supply_pins(&self) -> Vec<(&'static str, NetId)> {
        vec![(Esp32::PINS[0], self.pins[0])]
    }

    /// The blobs it names: the ROM and then each flash region.
    pub fn blobs(&self) -> Vec<&Blob> {
        std::iter::once(&self.firmware.rom)
            .chain(&self.firmware.regions)
            .collect()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireEsp32 {
    pub(crate) name: String,
    pins: PinMap,
    rom: WireBlob,
    firmware: WireFirmware,
    output: WireOutputStage,
    sdio_high_resistance: WireValue,
    pull_up_resistance: WireValue,
    pull_down_resistance: WireValue,
    leakage_resistance: WireValue,
    input_threshold: WireThreshold,
    #[serde(default, deserialize_with = "mac")]
    mac: Option<[u8; 6]>,
    #[serde(default)]
    draw: Option<WireDraw>,
    #[serde(default)]
    ratings: Option<WireEsp32Ratings>,
}

/// [`WireRatings`]'s keys, and the two only this chip has.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireEsp32Ratings {
    #[serde(default)]
    pin_current: Option<WireRating>,
    #[serde(default)]
    sdio_current: Option<WireRating>,
    #[serde(default)]
    sink_current: Option<WireRating>,
    #[serde(default)]
    supply_current: Option<WireRating>,
    #[serde(deserialize_with = "Option::deserialize")]
    rail_margin: Option<WireValue>,
    #[serde(deserialize_with = "Option::deserialize")]
    supply_voltage: Option<WireValue>,
    #[serde(default)]
    supply_min: Option<WireValue>,
}

/// Every key is required.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireDraw {
    off: WireValue,
    light_sleep: WireValue,
    deep_sleep: WireValue,
    wifi_rx: WireValue,
    wifi_tx: WireTx,
    cpu: WireCpu,
}

impl WireEsp32 {
    /// The SHA-256 of each blob it names: the ROM, then its firmware's.
    pub(crate) fn blob_names(&self) -> Vec<crate::blob::Sha256> {
        std::iter::once(self.rom.sha256)
            .chain(self.firmware.blob_names())
            .collect()
    }
}

pub(crate) fn resolve_esp32(ctx: ParseCtx<'_>, wire: WireEsp32) -> Option<Esp32> {
    let ParseCtx {
        name,
        part,
        nets,
        blobs,
        out,
        ..
    } = ctx;
    let ohm = |field, value, out: &mut Vec<Diagnostic>| {
        resolve_value(part, field, "ohm", true, value, out)
    };
    let wired = &wire.pins.0;
    let pins = resolve_some_pins(name, &Esp32::PINS, Esp32::REQUIRED, wired, nets, out);
    let firmware = resolve_firmware(part, wire.rom, wire.firmware, blobs, out);
    let output = resolve_output_stage(part, wire.output, out);
    let sdio_high = ohm("sdio_high_resistance", wire.sdio_high_resistance, out);
    let pull_up = ohm("pull_up_resistance", wire.pull_up_resistance, out);
    let pull_down = ohm("pull_down_resistance", wire.pull_down_resistance, out);
    let leakage = ohm("leakage_resistance", wire.leakage_resistance, out);
    let input_threshold = resolve_threshold(
        part,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let draw = match wire.draw {
        None => Some(None),
        Some(wire) => resolve_draw(part, wire, out).map(Some),
    };
    let ratings = match wire.ratings {
        None => Some(None),
        Some(wire) => resolve_esp32_ratings(part, wire, out).map(Some),
    };
    let (pins, names) = pins?;
    let output = output?;
    Some(Esp32 {
        pins,
        names,
        firmware: firmware?,
        sdio_output: OutputStage {
            high_resistance: sdio_high?,
            ..output.clone()
        },
        output,
        pull_up_resistance: pull_up?,
        pull_down_resistance: pull_down?,
        leakage_resistance: leakage?,
        input_threshold: input_threshold?,
        mac: wire.mac,
        draw: draw?,
        ratings: ratings?,
    })
}

fn resolve_esp32_ratings(
    part: &Ref,
    wire: WireEsp32Ratings,
    out: &mut Vec<Diagnostic>,
) -> Option<Esp32Ratings> {
    let sdio = resolve_rating(part, "ratings.sdio_current", "A", wire.sdio_current, out);
    let sink = resolve_rating(part, "ratings.sink_current", "A", wire.sink_current, out);
    let common = WireRatings {
        pin_current: wire.pin_current,
        supply_current: wire.supply_current,
        rail_margin: wire.rail_margin,
        supply_voltage: wire.supply_voltage,
        supply_min: wire.supply_min,
    };
    Some(Esp32Ratings {
        common: resolve_ratings(part, common, out)?,
        sdio_current: sdio?,
        sink_current: sink?,
    })
}

/// Each current of `wire`, every one greater than 0.
fn resolve_draw(part: &Ref, wire: WireDraw, out: &mut Vec<Diagnostic>) -> Option<Esp32Draw> {
    let mut amps = |field, value| resolve_value(part, field, "A", true, value, out);
    let off = amps("draw.off", wire.off);
    let light_sleep = amps("draw.light_sleep", wire.light_sleep);
    let deep_sleep = amps("draw.deep_sleep", wire.deep_sleep);
    let wifi_rx = amps("draw.wifi_rx", wire.wifi_rx);
    let wifi_tx = resolve_tx_draw(part, wire.wifi_tx, out);
    let cpu = resolve_cpu_draw(part, wire.cpu, out);
    Some(Esp32Draw {
        off: off?,
        light_sleep: light_sleep?,
        deep_sleep: deep_sleep?,
        wifi_rx: wifi_rx?,
        wifi_tx: wifi_tx?,
        cpu: cpu?,
    })
}

/// The flash, 4 MB as on every module Espressif sells the chip in but for a few larger ones.
const FLASH: usize = 4 << 20;
/// Where the ROM reads the second-stage bootloader, and an ESP-IDF image's first byte.
/// `components/bootloader/Kconfig.projbuild` and
/// `components/bootloader_support/include/esp_app_format.h`, IDF v5.5.5.
const BOOTLOADER: usize = 0x1000;
const IMAGE_MAGIC: u8 = 0xe9;
/// Where the bootloader reads the partition table, and a row's first two bytes.
/// `components/partition_table/Kconfig.projbuild` and
/// `components/bootloader_support/include/esp_flash_partitions.h`.
const PARTITION_TABLE: usize = 0x8000;
const PARTITION_MAGIC: [u8; 2] = [0xaa, 0x50];

/// The flash `wire` places, and `rom`.
fn resolve_firmware(
    part: &Ref,
    rom: WireBlob,
    wire: WireFirmware,
    blobs: &Blobs,
    out: &mut Vec<Diagnostic>,
) -> Option<Esp32Firmware> {
    let fail = |rule, out: &mut Vec<Diagnostic>| {
        out.push(Diagnostic::NetlistFirmware {
            part: part.clone(),
            line: None,
            rule,
        });
        None
    };
    let WireFirmware::Flash(wire_regions) = wire else {
        return fail(FirmwareRule::Esp32Rom, out);
    };
    let known = Esp32::ROMS
        .into_iter()
        .find(|&(sha256, bytes, _)| rom.sha256.to_string() == sha256 && rom.bytes == bytes);
    let Some((_, _, revision)) = known else {
        return fail(FirmwareRule::Esp32Rom, out);
    };
    let rom = find(part, Role::Rom, &rom, blobs, out);
    let regions: Vec<Option<Blob>> = (wire_regions.iter())
        .map(|region| find(part, Role::Flash(region.offset), &region.blob(), blobs, out))
        .collect();
    let regions: Option<Vec<Blob>> = regions.into_iter().collect();
    let (rom, regions) = (rom?, regions?);
    let mut flash = vec![0xff; FLASH];
    let mut placed: Vec<Range<usize>> = Vec::new();
    for region in &regions {
        let start = region.role.offset().expect("a flash region") as usize;
        let span = start..start.saturating_add(region.bytes.len());
        let shares = |other: &Range<usize>| other.start < span.end && span.start < other.end;
        if span.end > FLASH || placed.iter().any(shares) {
            return fail(FirmwareRule::Esp32Region, out);
        }
        flash[span.clone()].copy_from_slice(&region.bytes);
        placed.push(span);
    }
    if flash[BOOTLOADER] != IMAGE_MAGIC || !flash[PARTITION_TABLE..].starts_with(&PARTITION_MAGIC) {
        return fail(FirmwareRule::Esp32Image, out);
    }
    Some(Esp32Firmware {
        rom,
        revision,
        regions,
        flash: flash.into(),
    })
}
