//! A scene's `network`: the room's Wi-Fi, which every board on the air shares, as `world` is
//! the room's air and light. It holds the time the network's clock reads at t = 0, the access
//! points, and the HTTP hosts and MQTT broker behind the router.

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::diagnostic::{Code, Findings};
use crate::name::did_you_mean;
use crate::shape::{schema, unknown_key};
use crate::source::Span;
use crate::syntax::{Json, Node};

const NETWORK_KEYS: &[&str] = &["time", "aps", "hosts", "mqtt"];
const AP_KEYS: &[&str] = &["ssid", "password", "channel", "rssi", "up"];
/// The time a network's clock reads at t = 0 when the scene names none, 2026-01-01T00:00:00Z.
const DEFAULT_EPOCH_S: u64 = 1_767_225_600;
/// The latest time the network's clock may read at t = 0, as the engine's netlist allows it.
const MAX_EPOCH_S: u64 = 253_383_854_055;

/// The scene's `network`, as written.
#[derive(Clone, Debug)]
pub(crate) struct Network {
    /// Seconds from 1970-01-01T00:00:00Z the network's clock reads at t = 0.
    pub(crate) epoch_s: u64,
    /// The one access point, when the room has one.
    pub(crate) ap: Option<AccessPoint>,
    /// `hosts` and `mqtt` as the scene writes them, which the netlist takes unchanged.
    pub(crate) services: Map<String, Value>,
}

#[derive(Clone, Debug)]
pub(crate) struct AccessPoint {
    pub(crate) name: String,
    pub(crate) ssid: String,
    pub(crate) password: Option<String>,
    pub(crate) channel: u8,
    pub(crate) rssi: i8,
    pub(crate) up: bool,
}

/// What a live session needs to know of the scene's network.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkMap {
    /// Seconds from 1970-01-01T00:00:00Z the network's clock reads at t = 0.
    pub epoch_s: u64,
    /// The access point's name in the scene, its SSID, its channel, and whether it is up at
    /// t = 0.
    pub ap: Option<MapAccessPoint>,
    /// Each HTTP host by name, and whether it serves HTTPS.
    pub hosts: Vec<(String, bool)>,
    /// The broker's host name, when there is a broker.
    pub mqtt: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapAccessPoint {
    pub name: String,
    pub ssid: String,
    pub channel: u8,
    pub rssi: i8,
    pub up: bool,
    pub secured: bool,
}

impl Network {
    /// The netlist's `network`. A room with no access point gets one that is down for the
    /// whole run, with a name no sketch asks for, so a scan finds nothing.
    pub(crate) fn netlist(&self) -> Value {
        let mut out = Map::new();
        match &self.ap {
            Some(ap) => {
                out.insert("ssid".into(), json!(ap.ssid));
                out.insert("bssid".into(), json!(bssid(&ap.name)));
                out.insert("channel".into(), json!(ap.channel));
                if let Some(password) = &ap.password {
                    out.insert("passphrase".into(), json!(password));
                }
                if !ap.up {
                    out.insert("up".into(), json!(false));
                }
                if ap.rssi != DEFAULT_RSSI {
                    out.insert("rssi_dbm".into(), json!(ap.rssi));
                }
            }
            None => {
                out.insert("ssid".into(), json!("no access point"));
                out.insert("bssid".into(), json!(bssid("")));
                out.insert("channel".into(), json!(DEFAULT_CHANNEL));
                out.insert("up".into(), json!(false));
            }
        }
        if self.epoch_s != DEFAULT_EPOCH_S {
            out.insert("epoch_s".into(), json!(self.epoch_s));
        }
        for (key, value) in &self.services {
            out.insert(key.clone(), value.clone());
        }
        Value::Object(out)
    }

    pub(crate) fn map(&self) -> NetworkMap {
        let hosts = self.services.get("hosts").and_then(Value::as_object);
        NetworkMap {
            epoch_s: self.epoch_s,
            ap: self.ap.as_ref().map(|ap| MapAccessPoint {
                name: ap.name.clone(),
                ssid: ap.ssid.clone(),
                channel: ap.channel,
                rssi: ap.rssi,
                up: ap.up,
                secured: ap.password.is_some(),
            }),
            hosts: hosts
                .map(|hosts| {
                    (hosts.iter())
                        .map(|(name, host)| (name.clone(), host["tls"] == Value::Bool(true)))
                        .collect()
                })
                .unwrap_or_default(),
            mqtt: self
                .services
                .get("mqtt")
                .and_then(|mqtt| mqtt.get("host").and_then(Value::as_str).map(str::to_string)),
        }
    }
}

const DEFAULT_CHANNEL: u8 = 6;
const DEFAULT_RSSI: i8 = -50;

/// The access point's BSSID: the first six bytes of the SHA-256 of `orbe-ap:` and its name,
/// with the locally administered bit set and the group bit clear.
fn bssid(name: &str) -> String {
    let digest = Sha256::digest(format!("orbe-ap:{name}").as_bytes());
    let mut octets = [0u8; 6];
    octets.copy_from_slice(&digest[..6]);
    octets[0] = (octets[0] & 0xfc) | 0x02;
    (octets.iter())
        .map(|octet| format!("{octet:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// `"network": { "time": "...", "aps": { "home": { "ssid": "orbe-lab" } }, "hosts": {...}, "mqtt": {...} }`.
pub(crate) fn decode(node: &Node, format: u32, out: &mut Findings) -> Option<Network> {
    if format < 2 {
        out.push(
            Code::Network,
            node.span,
            "`network` needs scene format 2; this scene is format 1",
            "set \"format\": 2 at the top of the scene".into(),
        );
        return None;
    }
    let Some(props) = node.props() else {
        schema(
            out,
            node,
            "an object with `aps`, and optionally `time`, `hosts` and `mqtt`",
        );
        return None;
    };
    let mut network = Network {
        epoch_s: DEFAULT_EPOCH_S,
        ap: None,
        services: Map::new(),
    };
    let mut ok = true;
    for prop in props {
        let value = &prop.value;
        match prop.key.as_str() {
            "time" => match value.str().map(epoch) {
                Some(Some(epoch_s)) if epoch_s <= MAX_EPOCH_S => network.epoch_s = epoch_s,
                _ => {
                    out.push(
                        Code::Network,
                        value.span,
                        "`time` is a UTC time in whole seconds, such as \"2026-03-14T09:26:00Z\"",
                        "write the date, `T`, the time and `Z`, from 1970 on".into(),
                    );
                    ok = false;
                }
            },
            "aps" => match decode_aps(value, out) {
                Some(ap) => network.ap = ap,
                None => ok = false,
            },
            "hosts" | "mqtt" => {
                network.services.insert(prop.key.clone(), value.to_value());
            }
            _ => {
                unknown_key(out, prop, NETWORK_KEYS, "`network`");
                ok = false;
            }
        }
    }
    if !network.services.is_empty()
        && let Err(reason) =
            orbe_engine::netlist::check_services(&Value::Object(network.services.clone()))
    {
        let span = node
            .get("hosts")
            .filter(|_| !reason.contains("mqtt"))
            .or_else(|| node.get("mqtt"))
            .map_or(node.span, |n| n.span);
        out.push(
            Code::Network,
            span,
            reason,
            "`hosts` maps a host name to its `routes`, and `mqtt` names the broker's `host`; `orbe skills get wifi` shows both".into(),
        );
        ok = false;
    }
    ok.then_some(network)
}

/// The one access point, `None` inside for a room with none.
fn decode_aps(node: &Node, out: &mut Findings) -> Option<Option<AccessPoint>> {
    let Some(props) = node.props() else {
        schema(out, node, "an object of access points by name");
        return None;
    };
    match props {
        [] => Some(None),
        [prop] => decode_ap(&prop.key, prop.key_span, &prop.value, out).map(Some),
        [_, second, ..] => {
            out.push(
                Code::Network,
                second.key_span,
                "one access point per scene for now",
                "keep one entry in `aps`".into(),
            );
            None
        }
    }
}

fn decode_ap(name: &str, name_span: Span, node: &Node, out: &mut Findings) -> Option<AccessPoint> {
    if crate::name::problem(name, crate::name::NameKind::Name).is_some() {
        out.push(
            Code::Network,
            name_span,
            format!("access point name `{name}` is not a name"),
            "start with a letter, then letters, digits or `_`, such as \"home\"".into(),
        );
        return None;
    }
    let Some(props) = node.props() else {
        schema(out, node, "an object with `ssid`");
        return None;
    };
    let mut ap = AccessPoint {
        name: name.to_string(),
        ssid: String::new(),
        password: None,
        channel: DEFAULT_CHANNEL,
        rssi: DEFAULT_RSSI,
        up: true,
    };
    let before = out.len();
    let bad = |out: &mut Findings, span: Span, message: String, hint: &str| {
        out.push(Code::Network, span, message, hint.into());
    };
    let mut ssid = false;
    for prop in props {
        let value = &prop.value;
        match prop.key.as_str() {
            "ssid" => match value.str() {
                Some(text) if (1..=32).contains(&text.len()) => {
                    ap.ssid = text.to_string();
                    ssid = true;
                }
                _ => bad(
                    out,
                    value.span,
                    format!("`ssid` is 1 to 32 bytes of text, found {}", value.what()),
                    "write the name the sketch passes to WiFi.begin, such as \"orbe-lab\"",
                ),
            },
            "password" => match value.str() {
                Some(text)
                    if (8..=63).contains(&text.len())
                        && text.bytes().all(|b| (b' '..=b'~').contains(&b)) =>
                {
                    ap.password = Some(text.to_string());
                }
                Some(text) => bad(
                    out,
                    value.span,
                    format!(
                        "`password` is a WPA2 passphrase of 8 to 63 characters from space to `~`; \"{text}\" has {}",
                        text.chars().count()
                    ),
                    "leave `password` out for an open network",
                ),
                None => bad(
                    out,
                    value.span,
                    format!("`password` is text, found {}", value.what()),
                    "leave `password` out for an open network",
                ),
            },
            "channel" => match whole(value) {
                Some(n @ 1..=13) => ap.channel = n as u8,
                _ => bad(
                    out,
                    value.span,
                    "`channel` is a whole number from 1 to 13".into(),
                    "leave it out for channel 6",
                ),
            },
            "rssi" => match whole(value) {
                Some(n @ -100..=-20) => ap.rssi = n as i8,
                _ => bad(
                    out,
                    value.span,
                    "`rssi` is the signal in dBm, a whole number from -100 to -20".into(),
                    "leave it out for -50 dBm",
                ),
            },
            "up" => match value.json {
                Json::Bool(up) => ap.up = up,
                _ => bad(
                    out,
                    value.span,
                    format!("`up` is true or false, found {}", value.what()),
                    "leave it out for an access point that is up",
                ),
            },
            _ => {
                let hint = did_you_mean(&prop.key, AP_KEYS.iter().copied(), "");
                bad(
                    out,
                    prop.key_span,
                    format!("an access point has no key `{}`", prop.key),
                    &format!("{hint}its keys are {}", AP_KEYS.join(", ")),
                );
            }
        }
    }
    if !ssid && out.len() == before {
        bad(
            out,
            node.span,
            format!("access point `{name}` has no `ssid`"),
            "add the name the sketch passes to WiFi.begin, such as \"ssid\": \"orbe-lab\"",
        );
    }
    (out.len() == before).then_some(ap)
}

fn whole(node: &Node) -> Option<i64> {
    let n = node.number()?;
    (n.fract() == 0.0 && n.abs() < 1e9).then_some(n as i64)
}

/// `YYYY-MM-DDTHH:MM:SSZ` as seconds from 1970-01-01T00:00:00Z.
fn epoch(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() != 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'Z'
    {
        return None;
    }
    let field = |from: usize, to: usize| -> Option<u64> {
        let digits = text.get(from..to)?;
        digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse().ok())?
    };
    let (year, month, day) = (field(0, 4)?, field(5, 7)?, field(8, 10)?);
    let (hour, minute, second) = (field(11, 13)?, field(14, 16)?, field(17, 19)?);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days_in = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if year < 1970
        || !(1..=12).contains(&month)
        || day == 0
        || day > days_in[month as usize - 1]
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let days = days_from_civil(year as i64, month as i64, day as i64);
    Some(days as u64 * 86_400 + hour * 3600 + minute * 60 + second)
}

/// Days from 1970-01-01 to the date, in the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_whole_utc_seconds() {
        assert_eq!(epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch("2026-01-01T00:00:00Z"), Some(DEFAULT_EPOCH_S));
        assert_eq!(epoch("2026-03-14T09:26:00Z"), Some(1_773_480_360));
        assert_eq!(epoch("2024-02-29T23:59:59Z"), Some(1_709_251_199));
        for bad in [
            "2026-03-14T09:26:00",
            "2026-03-14T09:26:00.5Z",
            "2026-02-29T00:00:00Z",
            "1969-12-31T23:59:59Z",
            "2026-13-01T00:00:00Z",
            "2026-03-14 09:26:00Z",
        ] {
            assert_eq!(epoch(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_bssid_is_a_local_individual_address() {
        let text = bssid("home");
        let first = u8::from_str_radix(&text[..2], 16).unwrap();
        assert_eq!(first & 0x03, 0x02);
        assert_eq!(text.len(), 17);
        assert_ne!(bssid("home"), bssid("work"));
    }
}
