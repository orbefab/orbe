//! The `esp32s3` part: its netlist struct and how parse reads it, its firmware and blobs, and
//! the outputs and watches its wired GPIOs give the circuit around `orbe_espressif::s3::Bridge`.

use serde::Deserialize;

use orbe_model::Time;

use crate::active::Chip;
use crate::blob::{Blob, Blobs, Role, Sha256};
use crate::diagnostic::{Diagnostic, FirmwareRule, ScheduleRule, ValueRule};
use crate::mna::Node;
use crate::name::Ref;
use crate::netlist::Event;
use crate::netlist::NetId;
use crate::netlist::PartId;
use crate::netlist::Threshold;
use crate::netlist::Value;
use crate::netlist::elf::{self, Elf};
use crate::netlist::json::ParseCtx;
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::{PinMap, WireValue, resolve_some_pins, resolve_value};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage};
use crate::ratings::{PinRatings, least_quiet_supply};
use crate::watch::{SUPPLY_BOUND_INSIDE_V, Signal, Watch};
use orbe_espressif::s3::{self, Bridge};

use super::espressif::{
    BROWN_OUT_BAND_V, CpuDraw, DC_PATHS, Ratings, TxDraw, WireBlob, WireCpu, WireFirmware,
    WireRatings, WireTx, chip_pu, draw_from, find, gpio_count, gpios, mac, pin_ratings,
    resolve_cpu_draw, resolve_ratings, resolve_tx_draw,
};

const _: () = assert!(Esp32s3::PINS.len() == 3 + DC_PATHS.len() / 2);

pub(crate) fn dc_paths(mcu: &Esp32s3) -> &'static [(usize, usize)] {
    &DC_PATHS[..2 * mcu.gpio_count()]
}

/// USB Serial/JTAG internal PHY Full-Speed D+ pull-up on GPIO20 at `PULLUP_VALUE = 0` (reset):
/// typical 2.4 kohm per ESP-IDF v5.5.5 `soc/esp32s3/register/soc/usb_wrap_struct.h` and
/// `hal/esp32s3/include/hal/usb_serial_jtag_ll.h` (the internal FSLS PHY shared by USB
/// Serial/JTAG and USB OTG).
const USB_DP_PULL_UP_OHM: f64 = 2_400.0;

/// The chip `mcu` describes. With `radio` it keeps its Wi-Fi radio's registers.
pub(crate) fn chip(part: PartId, mcu: &Esp32s3, radio: bool) -> Chip {
    let (vcc, gnd) = (mcu.pins[0], mcu.pins[1]);
    let gpio_count = mcu.gpio_count();
    let gpios: Vec<u8> = mcu.gpios().collect();
    let pins = &mcu.pins[2..2 + gpio_count];
    let pads = super::Pads {
        vcc,
        gnd,
        output: &mcu.output,
        leakage: mcu.leakage_resistance.si.get(),
        // The supply watch below turns low there, where the chip is off, so its pads read low.
        off: s3::MIN_SUPPLY_V,
        pads: pins
            .iter()
            .zip(&gpios)
            .map(|(&net, &gpio)| super::Pad {
                net,
                stage: None,
                pull_up: Some(mcu.pull_up_resistance.si.get()),
                strong_pull_up: (gpio == 20).then_some(USB_DP_PULL_UP_OHM),
                pull_down: mcu
                    .pull_down_resistance
                    .as_ref()
                    .map(|value| value.si.get()),
                threshold: &mcu.input_threshold,
            })
            .collect(),
    };
    let (outputs, mut watches) = pads.build();
    // Supply watch with hysteresis:
    // - `rise` turns high once V(VCC) - V(GND) enters the recommended operating range
    //   (3.0 V min, ESP32-S3 Series Datasheet v2.2 Section 5.2, Table 5-2), from the least
    //   supply `rating.supply_low` takes as at it.
    // - `fall` turns low where the chip is off.
    let supply = |offset| Signal {
        terms: vec![(Node::from(vcc), 1.0), (Node::from(gnd), -1.0)],
        offset,
    };
    watches.push(Watch {
        rise: supply(least_quiet_supply(s3::OPERATING_SUPPLY_MIN_V) - SUPPLY_BOUND_INSIDE_V),
        fall: supply(s3::MIN_SUPPLY_V),
        gate: None,
        guaranteed: None,
    });
    watches.push(Watch {
        rise: supply(s3::BROWN_OUT_V + BROWN_OUT_BAND_V),
        fall: supply(s3::BROWN_OUT_V),
        gate: None,
        guaranteed: None,
    });
    let mut signals: Vec<(&'static str, usize)> = mcu.names[2..2 + gpio_count]
        .iter()
        .enumerate()
        .map(|(n, &name)| (name, n))
        .collect();
    // Optional CHIP_PU watch. ESP32-S3 Series Datasheet v2.2 Table 5-4: `VIH_nRST` (chip reset
    // release) is at least 0.75 * VDD and `VIL_nRST` (chip reset) at most 0.25 * VDD, the same
    // fractions as the GPIOs' `input_threshold`. The sheet gives no hysteresis figure, so the
    // band between the two is the hysteresis. Like a pad, it reads low, reset held, while the
    // supply is at or below `MIN_SUPPLY_V`, where the chip is off.
    if let Some(chip_pu) = mcu.chip_pu() {
        signals.push(("CHIP_PU", watches.len()));
        watches.push(pads.input(chip_pu, &mcu.input_threshold));
    }
    // V(pin) - V(GND) of each ADC pad, in the order the bridge reads them.
    let samples = pins
        .iter()
        .zip(&gpios)
        .filter(|&(_, &gpio)| s3::adc_pad(gpio))
        .map(|(&pin, _)| Signal {
            terms: vec![(Node::from(pin), 1.0), (Node::from(gnd), -1.0)],
            offset: 0.0,
        })
        .collect();
    signals.sort_unstable();

    let mut chip = match &mcu.firmware {
        Esp32s3Firmware::Elf(elf) => {
            let segments = elf
                .segments()
                .iter()
                .map(|segment| (segment.addr, elf.data(segment)));
            s3::Esp32s3::new(&gpios, elf.entry(), segments, None)
        }
        Esp32s3Firmware::Flash { rom, app, .. } => {
            let boot = s3::Boot {
                rom: &rom.bytes,
                flash: app.flash.clone(),
                entry: app.entry,
                segments: &app.segments,
            };
            s3::Esp32s3::boot(&gpios, boot)
        }
    };
    // A part that names no resistor has nothing to stamp, so a netted pad's pull-down is refused
    // at the store instead of being dropped here.
    if mcu.pull_down_resistance.is_none() {
        chip.omit_pull_down();
    }
    chip.use_efuse(mcu.efuse);
    if let Some(psram) = mcu.psram {
        chip.use_psram(psram);
    }
    if !mcu.usb_host {
        chip.use_usb_host(false);
    }
    if radio {
        chip.use_radio();
    }
    // A part with a draw table follows what the chip does, so each change of it is a stop.
    if mcu.draw.is_some() {
        chip.follow_load();
    }
    let console = mcu.console.iter().map(|send| (send.at, send.to.as_slice()));
    let bridge = Bridge::new(chip, gpios, console);
    let output_pins = mcu.names[2..2 + gpio_count].to_vec();
    let mut chip = super::chip(
        part,
        outputs,
        output_pins,
        watches,
        signals,
        samples,
        bridge,
    );
    if let Some(draw) = &mcu.draw {
        let rows = s3::Load::ALL.map(|load| draw.current(load).si.get());
        draw_from(&mut chip, vcc, gnd, &rows);
    }
    chip
}

/// An ESP32-S3 running `firmware`: a bare-metal program whose core starts at its entry at
/// power-on, with every segment loaded, or the app on its flash, from where the bootloader
/// leaves it.
///
/// `VCC` and `GND` need nets, and every GPIO is optional. A GPIO with no net is neither stamped
/// nor watched. One with a net drives through `output` from `VCC` and into `GND`, pulls up
/// through `pull_up_resistance`, pulls down through `pull_down_resistance` when the part has
/// one, pulls both ways, or is off, as the firmware sets it. A part that names no pull-down
/// refuses a store that sets one on a pad with a net, and writes nothing. It leaks to `VCC`
/// and to `GND` through `leakage_resistance`, and reads its level through `input_threshold`.
/// Its ADCs read GPIO1 to GPIO20 against `GND`, through the calibration of the eFuse set `efuse`.
/// `usb_host` says whether a USB host sits on the USB Serial/JTAG console's D+ and D-, and
/// `console` is what that host sends: each event's bytes, in order, after t = 0 and after the
/// previous event. Only parse builds one.
#[derive(Clone, Debug, PartialEq)]
pub struct Esp32s3 {
    /// `VCC`, `GND`, then each GPIO with a net, in `PINS` order.
    pub pins: Vec<NetId>,
    /// The name of each of `pins`.
    pub names: Vec<&'static str>,
    pub firmware: Esp32s3Firmware,
    pub output: OutputStage,
    /// Ohm. Every GPIO's pull-up.
    pub pull_up_resistance: Value,
    /// Ohm. Every GPIO's pull-down. `None` when the part names none: a store that sets `FUN_WPD`
    /// on a pad with a net ends the run, and a pad with no net keeps the bit.
    pub pull_down_resistance: Option<Value>,
    /// Ohm. Every GPIO's to `VCC` and again to `GND`, in every drive state.
    pub leakage_resistance: Value,
    pub input_threshold: Threshold,
    /// The chip's eFuses, by the name of a set the chip crate holds, with the netlist's `mac`
    /// in place of the set's MAC when it names one.
    pub efuse: s3::EfuseSet,
    /// External PSRAM attached on SPI0/SPI1 CS1. `None` (the default) leaves PSRAM disabled and
    /// refused; catalog parts omit this until PSRAM is wired into the catalog.
    pub psram: Option<s3::PsramKind>,
    /// A USB host on the USB Serial/JTAG console's D+ and D- (GPIO20 and GPIO19). True (the
    /// default) attaches one, so the host reads what the firmware sends there and starts a
    /// frame each 1 ms. False leaves the port with no host, as a board with nothing in the
    /// socket wired to those pins, and refuses `console`.
    pub usb_host: bool,
    pub console: Vec<Event<Vec<u8>>>,
    /// The chip's own draw from its supply in each row of the datasheet's current tables.
    /// `None` when the part leaves it out, and the chip then draws only what its pins pass.
    pub draw: Option<Esp32s3Draw>,
    /// The ratings the run checks. `None` when the part has no `ratings` object, which leaves
    /// the chip unrated.
    pub ratings: Option<Ratings>,
}

/// Ampere, each greater than 0. The chip's own draw at `VCC` = 3.3 V in each row of the ESP32-S3
/// Series Datasheet v2.2 current tables, a conductance from `VCC` to `GND` that the chip picks
/// from what it does, as [`s3::Load`] names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Esp32s3Draw {
    /// Unpowered, or held in reset.
    pub off: Value,
    pub light_sleep: Value,
    /// The light sleep's where the part leaves it out.
    pub deep_sleep: Value,
    /// The radio's RF receives and sends nothing.
    pub wifi_rx: Value,
    /// A frame on the air at an 802.11b, an 802.11g and an 802.11n rate.
    pub wifi_tx: TxDraw,
    /// The CPUs at 40, 80, 160 and 240 MHz, each with no core running, one, and both.
    pub cpu: CpuDraw,
}

impl Esp32s3Draw {
    /// The current it draws in `load` at 3.3 V.
    pub fn current(&self, load: s3::Load) -> &Value {
        match load {
            s3::Load::Off => &self.off,
            s3::Load::LightSleep => &self.light_sleep,
            s3::Load::DeepSleep => &self.deep_sleep,
            s3::Load::Rx => &self.wifi_rx,
            s3::Load::Tx(modulation) => &self.wifi_tx[modulation as usize],
            s3::Load::Cpu { clock, running } => &self.cpu[clock as usize][usize::from(running)],
        }
    }
}

/// What an `esp32s3` runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Esp32s3Firmware {
    /// A bare-metal program in SRAM.
    Elf(elf::Elf),
    /// The app on the flash, booted with the mask ROM, and the flash's regions in netlist order.
    Flash {
        rom: Blob,
        regions: Vec<Blob>,
        app: s3::App,
    },
}

impl Esp32s3Firmware {
    /// The blobs it names: the ELF, or the ROM and then each flash region.
    pub fn blobs(&self) -> Vec<&Blob> {
        match self {
            Esp32s3Firmware::Elf(elf) => vec![elf.blob()],
            Esp32s3Firmware::Flash { rom, regions, .. } => {
                std::iter::once(rom).chain(regions).collect()
            }
        }
    }

    /// The symbol a diagnostic names `pc` by. A flash's app carries none.
    pub fn symbolize(&self, pc: u32) -> Option<String> {
        match self {
            Esp32s3Firmware::Elf(elf) => elf.symbolize(pc),
            Esp32s3Firmware::Flash { .. } => None,
        }
    }
}

impl Esp32s3 {
    /// The mask ROM the model runs, revision 0, as its SHA-256 and length.
    pub const ROM: (&'static str, u64) = (
        "c0ce0f338d1de1bdc6efbef1591779a2a42c1ab7d759d3c6ae8ae63a7dd34cfd",
        949_552,
    );

    /// The supply pins, the GPIOs a board can wire, and the optional `CHIP_PU` reset pin, as the
    /// chip names them.
    pub const PINS: [&'static str; 43] = s3::PINS;
    /// How many of [`PINS`](Self::PINS) a part must wire: the supply pins, `VCC` and `GND`.
    pub(crate) const REQUIRED: usize = 2;

    /// The net of `CHIP_PU`, when the part wires it.
    pub fn chip_pu(&self) -> Option<NetId> {
        chip_pu(&self.pins, &self.names)
    }

    /// How many wired GPIOs `pins` holds past `VCC` and `GND` (excluding `CHIP_PU`).
    pub fn gpio_count(&self) -> usize {
        gpio_count(&self.names)
    }

    /// Its ratings, `None` when it has no `ratings` object.
    pub(crate) fn pin_ratings(&self) -> Option<PinRatings> {
        let ratings = self.ratings.as_ref()?;
        Some(pin_ratings(ratings, &self.pins, &self.names))
    }

    /// The pin it draws its supply from, `VCC`, which joins every power pin of the package,
    /// with its net.
    pub(crate) fn supply_pins(&self) -> Vec<(&'static str, NetId)> {
        vec![(Esp32s3::PINS[0], self.pins[0])]
    }

    /// The GPIO number of each of `pins` past `VCC` and `GND`.
    pub fn gpios(&self) -> impl Iterator<Item = u8> + '_ {
        gpios(&self.names)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireEsp32s3 {
    pub(crate) name: String,
    pins: PinMap,
    #[serde(default)]
    rom: Option<WireBlob>,
    firmware: WireFirmware,
    output: WireOutputStage,
    pull_up_resistance: WireValue,
    #[serde(default)]
    pull_down_resistance: Option<WireValue>,
    leakage_resistance: WireValue,
    input_threshold: WireThreshold,
    #[serde(default = "default_efuse", deserialize_with = "efuse")]
    efuse: s3::EfuseSet,
    /// Optional, so a netlist written before each chip had its own MAC keeps its eFuse set's.
    #[serde(default, deserialize_with = "mac")]
    mac: Option<[u8; 6]>,
    #[serde(default)]
    psram: Option<WirePsram>,
    /// Optional, so a netlist written before the flash had a size keeps the 16 MB one.
    #[serde(default)]
    flash_size: WireFlashSize,
    /// Optional, so a netlist written before a board decided its USB host keeps one.
    #[serde(default = "default_usb_host")]
    usb_host: bool,
    #[serde(default)]
    console: Vec<WireSend>,
    /// Optional, so a netlist written before the chip drew its own current keeps its meaning.
    #[serde(default)]
    draw: Option<WireDraw>,
    /// Optional, so a netlist written before the chip had ratings keeps its meaning.
    #[serde(default)]
    ratings: Option<WireRatings>,
}

/// Every key but `deep_sleep` is required, which a part written before the chip slept deeply lacks.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireDraw {
    off: WireValue,
    light_sleep: WireValue,
    #[serde(default)]
    deep_sleep: Option<WireValue>,
    wifi_rx: WireValue,
    wifi_tx: WireTx,
    cpu: WireCpu,
}

#[derive(Deserialize)]
enum WirePsram {
    #[serde(rename = "octal_8mb")]
    Octal8mb,
}

impl From<WirePsram> for s3::PsramKind {
    fn from(wire: WirePsram) -> Self {
        match wire {
            WirePsram::Octal8mb => s3::PsramKind::Octal8Mb,
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize)]
enum WireFlashSize {
    #[default]
    #[serde(rename = "16mb")]
    Mb16,
    #[serde(rename = "32mb")]
    Mb32,
}

impl From<WireFlashSize> for s3::FlashSize {
    fn from(wire: WireFlashSize) -> Self {
        match wire {
            WireFlashSize::Mb16 => s3::FlashSize::Mb16,
            WireFlashSize::Mb32 => s3::FlashSize::Mb32,
        }
    }
}

fn default_usb_host() -> bool {
    true
}

fn default_efuse() -> s3::EfuseSet {
    s3::EfuseSet::default()
}

/// The eFuse set a name picks. A section that does not parse is the same `netlist.syntax`
/// failure as an unknown name, with the parse error as the message, and it does not panic.
fn efuse<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<s3::EfuseSet, D::Error> {
    let name = String::deserialize(deserializer)?;
    match s3::EfuseSet::named(&name) {
        Ok(Some(set)) => Ok(set),
        Ok(None) => {
            let names: Vec<&str> = s3::EfuseSet::names().collect();
            Err(serde::de::Error::custom(format!(
                "`{name}` is not an eFuse set; the sets are {}",
                names.join(", ")
            )))
        }
        Err(error) => Err(serde::de::Error::custom(error.to_string())),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireSend {
    t_ps: u64,
    bytes: Vec<u8>,
}

impl WireEsp32s3 {
    /// The SHA-256 of each blob it names: the ROM, then its firmware's.
    pub(crate) fn blob_names(&self) -> Vec<Sha256> {
        self.rom
            .iter()
            .map(|rom| rom.sha256)
            .chain(self.firmware.blob_names())
            .collect()
    }
}

pub(crate) fn resolve_esp32s3(ctx: ParseCtx<'_>, wire: WireEsp32s3) -> Option<Esp32s3> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        blobs,
        out,
        ..
    } = ctx;
    let ohm = |field, value, out: &mut Vec<Diagnostic>| {
        resolve_value(part_ref, field, "ohm", true, value, out)
    };
    // `VCC` and `GND`, then each GPIO the part has a net on.
    let pins = resolve_some_pins(
        name,
        &Esp32s3::PINS,
        Esp32s3::REQUIRED,
        &wire.pins.0,
        nets,
        out,
    );
    let size = wire.flash_size.into();
    let firmware = resolve_firmware(part_ref, wire.rom, wire.firmware, size, blobs, out);
    let output = resolve_output_stage(part_ref, wire.output, out);
    let pull_up = ohm("pull_up_resistance", wire.pull_up_resistance, out);
    let pull_down = match wire.pull_down_resistance {
        None => Some(None),
        Some(value) => ohm("pull_down_resistance", value, out).map(Some),
    };
    let leakage = ohm("leakage_resistance", wire.leakage_resistance, out);
    let input_threshold = resolve_threshold(
        part_ref,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let console = resolve_console(part_ref, wire.usb_host, wire.console, out);
    let draw = match wire.draw {
        None => Some(None),
        Some(wire) => resolve_draw(part_ref, wire, out).map(Some),
    };
    let ratings = match wire.ratings {
        None => Some(None),
        Some(wire) => resolve_ratings(part_ref, wire, out).map(Some),
    };
    let (pins, names) = pins?;
    Some(Esp32s3 {
        pins,
        names,
        firmware: firmware?,
        output: output?,
        pull_up_resistance: pull_up?,
        pull_down_resistance: pull_down?,
        leakage_resistance: leakage?,
        input_threshold: input_threshold?,
        efuse: match wire.mac {
            Some(mac) => wire.efuse.with_mac(mac),
            None => wire.efuse,
        },
        psram: wire.psram.map(Into::into),
        usb_host: wire.usb_host,
        console: console?,
        draw: draw?,
        ratings: ratings?,
    })
}

/// Each current of `wire`, every one greater than 0.
fn resolve_draw(part: &Ref, wire: WireDraw, out: &mut Vec<Diagnostic>) -> Option<Esp32s3Draw> {
    let mut amp = |field: &'static str, value| resolve_value(part, field, "A", true, value, out);
    let off = amp("draw.off", wire.off);
    let light_sleep = amp("draw.light_sleep", wire.light_sleep);
    let deep_sleep = match wire.deep_sleep {
        Some(value) => amp("draw.deep_sleep", value),
        None => light_sleep.clone(),
    };
    let wifi_rx = amp("draw.wifi_rx", wire.wifi_rx);
    let wifi_tx = resolve_tx_draw(part, wire.wifi_tx, out);
    let cpu = resolve_cpu_draw(part, wire.cpu, out);
    Some(Esp32s3Draw {
        off: off?,
        light_sleep: light_sleep?,
        deep_sleep: deep_sleep?,
        wifi_rx: wifi_rx?,
        wifi_tx: wifi_tx?,
        cpu: cpu?,
    })
}

/// The console's sends, each after t = 0, after the previous one, and with a byte. A port
/// with no USB host has nobody to send them, so it takes none.
fn resolve_console(
    part: &Ref,
    usb_host: bool,
    wires: Vec<WireSend>,
    out: &mut Vec<Diagnostic>,
) -> Option<Vec<Event<Vec<u8>>>> {
    if !usb_host && !wires.is_empty() {
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: "console".into(),
            value: wires.len() as f64,
            rule: ValueRule::NoHost,
        });
        return None;
    }
    let mut ok = true;
    let mut previous = None;
    let mut events = Vec::with_capacity(wires.len());
    for (index, wire) in wires.into_iter().enumerate() {
        let rule = if previous.is_some_and(|previous| wire.t_ps <= previous) {
            Some(ScheduleRule::NotIncreasing)
        } else if wire.t_ps == 0 {
            Some(ScheduleRule::AtZero)
        } else if wire.bytes.is_empty() {
            Some(ScheduleRule::SameState)
        } else {
            None
        };
        if let Some(rule) = rule {
            ok = false;
            out.push(Diagnostic::NetlistSchedule {
                part: part.clone(),
                field: "console",
                event: index,
                rule,
                end_ps: 0,
            });
        }
        previous = Some(wire.t_ps);
        events.push(Event {
            at: Time::from_ps(wire.t_ps),
            to: wire.bytes,
        });
    }
    ok.then_some(events)
}

/// The firmware `wire` names, with `rom` beside a flash and absent beside an ELF.
fn resolve_firmware(
    part: &Ref,
    rom: Option<WireBlob>,
    wire: WireFirmware,
    size: s3::FlashSize,
    blobs: &Blobs,
    out: &mut Vec<Diagnostic>,
) -> Option<Esp32s3Firmware> {
    let fail = |rule, out: &mut Vec<Diagnostic>| {
        out.push(Diagnostic::NetlistFirmware {
            part: part.clone(),
            line: None,
            rule,
        });
        None
    };
    match (rom, wire) {
        (None, WireFirmware::Elf(elf)) => {
            let blob = find(part, Role::Elf, &elf, blobs, out)?;
            let windows = s3::RAM.map(|window| elf::Window {
                start: window.start,
                end: window.end,
                offset: window.offset,
                code: window.code,
            });
            match Elf::parse(blob, &windows) {
                Ok(elf) => Some(Esp32s3Firmware::Elf(elf)),
                Err(rule) => fail(rule, out),
            }
        }
        (Some(rom), WireFirmware::Flash(wire_regions)) => {
            let (sha256, bytes) = Esp32s3::ROM;
            if rom.sha256.to_string() != sha256 || rom.bytes != bytes {
                return fail(FirmwareRule::Rom, out);
            }
            let rom = find(part, Role::Rom, &rom, blobs, out);
            let mut regions = Vec::new();
            for region in wire_regions {
                let wire = region.blob();
                regions.push(find(part, Role::Flash(region.offset), &wire, blobs, out));
            }
            let regions: Option<Vec<_>> = regions.into_iter().collect();
            let (rom, regions) = (rom?, regions?);
            let placed: Vec<(u32, &[u8])> = regions
                .iter()
                .map(|region| {
                    let offset = region.role.offset().expect("a flash region");
                    (offset, &region.bytes[..])
                })
                .collect();
            let rule = match s3::App::parse(size, &placed) {
                Ok(app) => return Some(Esp32s3Firmware::Flash { rom, regions, app }),
                Err(s3::ImageRule::Region) => FirmwareRule::Region,
                Err(s3::ImageRule::Image) => FirmwareRule::Image,
                Err(s3::ImageRule::Unmapped) => FirmwareRule::Unmapped,
            };
            fail(rule, out)
        }
        _ => fail(FirmwareRule::Rom, out),
    }
}
