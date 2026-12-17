//! The netlist's `network`: one access point on the air and the subnet behind it, as
//! `orbe-net` runs them.

use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::{self, Deserializer, MapAccess, Visitor};

use orbe_model::air::Channel;
use orbe_net::{
    Config, HttpBody, HttpHost, HttpMethod, HttpRoute, Mac, MqttConfig, Security, Subnet,
};

/// The top-level `network`. A field out of its range is `netlist.syntax` at `network`.
#[derive(Deserialize)]
#[serde(try_from = "WireNetworkFields")]
pub(crate) struct WireNetwork(pub(crate) Config, pub(crate) crate::air::Link);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireNetworkFields {
    ssid: String,
    bssid: String,
    channel: u8,
    #[serde(default)]
    passphrase: Option<String>,
    #[serde(default)]
    epoch_s: Option<u64>,
    /// Whether the access point is up at t = 0. Absent means up.
    #[serde(default)]
    up: Option<bool>,
    /// The signal each station hears from the access point, and it from them, in dBm.
    #[serde(default)]
    rssi_dbm: Option<i8>,
    /// Hostname to the routes that host serves. Absent means no HTTP or HTTPS listener.
    #[serde(default, deserialize_with = "hosts_map")]
    hosts: BTreeMap<String, WireHost>,
    /// The MQTT broker. Absent means no broker.
    #[serde(default)]
    mqtt: Option<WireMqtt>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireHost {
    /// Plain HTTP on port 80 when false, HTTPS on port 443 alone when true.
    #[serde(default)]
    tls: bool,
    #[serde(deserialize_with = "routes_map")]
    routes: BTreeMap<String, WireRoute>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRoute {
    #[serde(default = "status_ok")]
    status: u16,
    #[serde(default)]
    body: Option<String>,
    /// Absent when the field is missing. Present for any JSON value, including `null`.
    #[serde(default)]
    json: JsonBody,
}

/// `json` on a route. `None` would treat JSON `null` as a missing field.
#[derive(Debug, Default)]
enum JsonBody {
    #[default]
    Absent,
    Present(serde_json::Value),
}

impl<'de> Deserialize<'de> for JsonBody {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<JsonBody, D::Error> {
        Ok(JsonBody::Present(serde_json::Value::deserialize(
            deserializer,
        )?))
    }
}

fn status_ok() -> u16 {
    200
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireMqtt {
    host: String,
    #[serde(default, deserialize_with = "topics_map")]
    retained: BTreeMap<String, String>,
}

fn hosts_map<'de, D>(deserializer: D) -> Result<BTreeMap<String, WireHost>, D::Error>
where
    D: Deserializer<'de>,
{
    unique_map(deserializer, "host")
}

fn routes_map<'de, D>(deserializer: D) -> Result<BTreeMap<String, WireRoute>, D::Error>
where
    D: Deserializer<'de>,
{
    unique_map(deserializer, "route")
}

fn topics_map<'de, D>(deserializer: D) -> Result<BTreeMap<String, String>, D::Error>
where
    D: Deserializer<'de>,
{
    unique_map(deserializer, "topic")
}

/// A map that refuses a repeated key. `BTreeMap` would keep the last one.
fn unique_map<'de, D, V>(
    deserializer: D,
    kind: &'static str,
) -> Result<BTreeMap<String, V>, D::Error>
where
    D: Deserializer<'de>,
    V: Deserialize<'de>,
{
    struct Visit<V> {
        kind: &'static str,
        _value: PhantomData<V>,
    }

    impl<'de, V: Deserialize<'de>> Visitor<'de> for Visit<V> {
        type Value = BTreeMap<String, V>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("a map")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, V>()? {
                if out.insert(key.clone(), value).is_some() {
                    let kind = self.kind;
                    return Err(de::Error::custom(format!("duplicate {kind} `{key}`")));
                }
            }
            Ok(out)
        }
    }

    deserializer.deserialize_map(Visit {
        kind,
        _value: PhantomData,
    })
}

impl TryFrom<WireNetworkFields> for WireNetwork {
    type Error = String;

    fn try_from(wire: WireNetworkFields) -> Result<WireNetwork, String> {
        let bssid = mac(&wire.bssid)
            .filter(|mac| !mac.is_group())
            .ok_or("`bssid` is six hex octets joined by `:`, an individual address")?;
        let channel = Channel::new(wire.channel).ok_or("`channel` is 1 to 14")?;
        let security = match &wire.passphrase {
            None => Security::Open,
            Some(passphrase) => Security::Wpa2Psk { passphrase },
        };
        let config = Config::new(wire.ssid.as_bytes(), bssid, channel, security).ok_or(
            "`ssid` is 1 to 32 bytes, and `passphrase` 8 to 63 characters from space to `~`",
        )?;
        let mut subnet = Subnet::default();
        if let Some(epoch) = wire.epoch_s {
            subnet.epoch = epoch;
        }
        let mut config = config
            .with_subnet(subnet)
            .ok_or("`epoch_s` is at most 253383854055")?;
        config = hosts(config, &wire.hosts)?;
        if let Some(mqtt) = &wire.mqtt {
            config = broker(config, mqtt)?;
        }
        let rssi_dbm = wire.rssi_dbm.unwrap_or(crate::air::SIGNAL.rssi_dbm);
        if !crate::air::RSSI_DBM.contains(&rssi_dbm) {
            return Err("`rssi_dbm` is -100 to -20".to_string());
        }
        let link = crate::air::Link {
            up: wire.up.unwrap_or(true),
            rssi_dbm,
        };
        Ok(WireNetwork(config, link))
    }
}

/// Checks the `hosts` and `mqtt` of a network as the netlist reads them, so a scene can say
/// what is wrong before it writes one. `value` holds only those two keys.
pub fn check_services(value: &serde_json::Value) -> Result<(), String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Services {
        #[serde(default, deserialize_with = "hosts_map")]
        hosts: BTreeMap<String, WireHost>,
        #[serde(default)]
        mqtt: Option<WireMqtt>,
    }
    let services = Services::deserialize(value).map_err(|error| error.to_string())?;
    let config = Config::new(
        b"check",
        Mac([2, 0, 0, 0, 0, 1]),
        Channel::new(6).expect("6"),
        Security::Open,
    )
    .expect("a valid access point");
    let config = hosts(config, &services.hosts)?;
    if let Some(mqtt) = &services.mqtt {
        broker(config, mqtt)?;
    }
    Ok(())
}

fn hosts(mut config: Config, hosts: &BTreeMap<String, WireHost>) -> Result<Config, String> {
    let mut seen: Vec<(String, String)> = Vec::new();
    for name in hosts.keys() {
        hostname(name, "`hosts`")?;
        let lower = name.to_ascii_lowercase();
        if let Some((_, first)) = seen.iter().find(|(lowered, _)| lowered == &lower) {
            return Err(format!(
                "`hosts` names `{first}` and `{name}` are the same host"
            ));
        }
        seen.push((lower, name.clone()));
    }
    for (name, host) in hosts {
        let mut built = if host.tls {
            HttpHost::tls(name)
        } else {
            HttpHost::new(name)
        };
        for (key, route) in &host.routes {
            let (method, path) = route_key(key)?;
            if !(100..=599).contains(&route.status) {
                return Err("`status` is 100 to 599".to_string());
            }
            // RFC 9110 6.4.1: a 1xx, 204 or 304 response has no content, so a body given
            // for one would never be sent.
            let bodiless = route.status < 200 || matches!(route.status, 204 | 304);
            if bodiless && (route.body.is_some() || !matches!(route.json, JsonBody::Absent)) {
                return Err(format!(
                    "`{key}` has status {} and a body, which that status never sends; leave out `body` and `json`",
                    route.status
                ));
            }
            let body = route_body(route)?;
            built = built.route(method, path, HttpRoute::new(route.status, body));
        }
        config = config.with_http_host(built).ok_or_else(|| {
            "a plain host listens on port 80 and a TLS host on port 443, and that port is free"
                .to_string()
        })?;
    }
    Ok(config)
}

/// `name` is an RFC 1035 hostname. A `.local` name is refused: mDNS is not served.
fn hostname(name: &str, field: &str) -> Result<(), String> {
    let lower = name.to_ascii_lowercase();
    if lower == "local" || lower.ends_with(".local") {
        return Err(format!(
            "{field} name `{name}` is a `.local` name and mDNS is not served; use `.test`"
        ));
    }
    let ok = !name.is_empty()
        && name.len() <= 253
        && !name.ends_with('.')
        && name.split('.').all(rfc1035_label);
    ok.then_some(()).ok_or_else(|| {
        format!(
            "{field} name `{name}` is not an RFC 1035 name; each label starts with a letter, then letters, digits or `-`, and ends with a letter or digit"
        )
    })
}

fn rfc1035_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 63
        && bytes[0].is_ascii_alphabetic()
        && bytes[bytes.len() - 1].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
}

const ROUTE: &str = "a route is `METHOD /path` with method GET, POST, PUT, PATCH, DELETE or HEAD, and a path that starts with `/` and has no `?` or space";

fn route_key(key: &str) -> Result<(HttpMethod, &str), String> {
    let Some((method, path)) = key.split_once(' ') else {
        return Err(format!("`{key}` is not a route; {ROUTE}"));
    };
    let Some(method) = HttpMethod::parse(method) else {
        return Err(format!("`{key}` is not a route; {ROUTE}"));
    };
    if !path.starts_with('/') || path.contains(['?', ' ']) {
        return Err(format!("`{key}` is not a route; {ROUTE}"));
    }
    Ok((method, path))
}

fn route_body(route: &WireRoute) -> Result<HttpBody, String> {
    match (&route.body, &route.json) {
        (Some(_), JsonBody::Present(_)) => {
            Err("a route has `body` or `json`, not both".to_string())
        }
        (Some(text), JsonBody::Absent) => Ok(HttpBody::Text(text.clone())),
        (None, JsonBody::Present(value)) => Ok(HttpBody::Json(
            serde_json::to_string(value).expect("a JSON value serializes"),
        )),
        (None, JsonBody::Absent) => Ok(HttpBody::Text(String::new())),
    }
}

fn broker(config: Config, mqtt: &WireMqtt) -> Result<Config, String> {
    hostname(&mqtt.host, "`mqtt.host`")?;
    let mut built = MqttConfig::new().with_host(&mqtt.host);
    for (topic, payload) in &mqtt.retained {
        if topic.is_empty() || topic.contains(['+', '#', '\0']) {
            return Err(format!(
                "`{topic}` is not a retained topic; a retained topic is non-empty and has no `+`, `#` or NUL"
            ));
        }
        // MQTT 3.1.1 3.3.1.3: a retained message with no payload clears the topic, so the
        // broker would keep nothing for it.
        if payload.is_empty() {
            return Err(format!(
                "`{topic}` has an empty retained payload, which retains nothing; give it a payload or leave the topic out"
            ));
        }
        built
            .retained
            .insert(topic.clone(), payload.as_bytes().to_vec());
    }
    config
        .with_mqtt(built)
        .ok_or_else(|| "the MQTT broker listens on port 1883, and that port is free".to_string())
}

/// `aa:bb:cc:dd:ee:ff`, in either case.
fn mac(text: &str) -> Option<Mac> {
    let mut octets = [0; 6];
    let mut parts = text.split(':');
    for octet in &mut octets {
        let part = (parts.next())
            .filter(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))?;
        *octet = u8::from_str_radix(part, 16).ok()?;
    }
    parts.next().is_none().then_some(Mac(octets))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_is_six_octets() {
        assert_eq!(
            mac("02:6F:72:62:65:01"),
            Some(Mac([2, 0x6f, 0x72, 0x62, 0x65, 1]))
        );
        for bad in [
            "02:6f:72:62:65",
            "02:6f:72:62:65:01:00",
            "2:6f:72:62:65:01",
            "zz:6f:72:62:65:01",
            "+2:6f:72:62:65:01",
        ] {
            assert_eq!(mac(bad), None, "{bad}");
        }
    }
}
