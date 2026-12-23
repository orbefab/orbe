//! What the netlist parts of both Espressif chips share: how parse reads their blobs, MAC and
//! ratings, and which of their nets are GPIOs.

use serde::Deserialize;

use crate::blob::{Blob, Blobs, Role, Sha256};
use crate::diagnostic::{BlobRule, Diagnostic};
use crate::name::Ref;
use crate::netlist::json::{WireRating, WireValue, resolve_limit, resolve_rating};
use crate::netlist::{NetId, Rating, Value};
use crate::ratings::{Ceiling, PinRatings, PinWindow, SupplyMin};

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
        pin_current: ratings.pin_current.clone(),
        supply_current: ratings.supply_current.clone(),
        vcc: (names[0], pins[0]),
        gnd: (names[1], pins[1]),
        windows,
        supply_mins,
        supply_max: None,
    }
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
    pin_current: Option<WireRating>,
    #[serde(default)]
    supply_current: Option<WireRating>,
    #[serde(deserialize_with = "Option::deserialize")]
    rail_margin: Option<WireValue>,
    #[serde(deserialize_with = "Option::deserialize")]
    supply_voltage: Option<WireValue>,
    #[serde(default)]
    supply_min: Option<WireValue>,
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
