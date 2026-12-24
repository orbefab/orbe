//! Stock Arduino sketches that join a simulated network, on the chip's `orbe-mcu` contract.

use std::net::Ipv4Addr;

use super::run::on_both_roms;
use super::{ROMS, Rom, chip, flash};
use orbe_espressif::esp32::{Bridge, Esp32, Load, Modulation};
use orbe_mcu::{Fault, Mcu, Setting};
use orbe_model::air::{Ack, AirFrame, Channel, Rate, Signal};
use orbe_model::{Drive, Readings, Stop, Time};
use orbe_net::{
    Config, Event, HttpHost, HttpMethod, HttpRoute, Mac, MqttConfig, Network, Security,
};

const MS: u64 = 1_000_000_000;

fn ms(ms: u64) -> Time {
    Time::from_ps(ms * MS)
}

/// The station's MAC, which the chip's own eFuses hold, and the access point's.
const STA: Mac = Mac([2, 0, 0, 0, 0, 1]);
const AP: Mac = Mac([2, 0, 0, 0, 1, 0]);
const WPA2: Security<'static> = Security::Wpa2Psk {
    passphrase: "orbe-password",
};
const SIGNAL: Signal = Signal {
    rssi_dbm: -61,
    noise_dbm: -95,
};
/// The levels of the supply, of each brown-out level and of `CHIP_PU`.
const POWERED: [bool; 10] = [true; 10];

/// The network "orbe" on channel 6.
fn config(security: Security<'_>) -> Config {
    Config::new(b"orbe", AP, Channel::new(6).unwrap(), security).unwrap()
}

/// A chip and the network "orbe" on channel 6, run as the engine runs them: the network runs ahead on a copy, and it takes each frame that ends by then first.
#[derive(Clone)]
struct Air {
    chip: Bridge,
    /// The levels of its wired pads, all low, and [`POWERED`].
    levels: Vec<bool>,
    /// What each of its ADC pads reads, in volts.
    volts: Vec<f64>,
    /// The row the chip draws from each time on, where its draw is followed.
    loads: Vec<(Time, Load)>,
    network: Network,
    /// The network run to its next stop, which it takes once the chip has run there.
    ahead: Option<(Network, Option<Stop>)>,
    text: String,
    rows: Vec<(Time, Event)>,
    /// Each frame the chip sent, and whether the network acknowledged it.
    sent: Vec<(AirFrame, Ack)>,
    /// The first octet of Frame Control of the chip's next frame that the network does not hear.
    misses: Option<u8>,
}

impl Air {
    /// `sketch` on a chip with no net on its pads.
    fn new(rom: &Rom, sketch: &str, security: Security<'_>) -> Air {
        Air::wired(rom, sketch, config(security), &[])
    }

    /// The same on a chip whose draw from its supply is followed.
    fn drawing(rom: &Rom, sketch: &str, security: Security<'_>) -> Air {
        let mut chip = chip(rom, flash(sketch), &[]);
        chip.follow_load();
        Air::on(chip, config(security), &[])
    }

    /// `sketch` on a chip whose `analog` pads each sit at a voltage.
    fn wired(rom: &Rom, sketch: &str, config: Config, analog: &[(u8, f64)]) -> Air {
        let pads: Vec<u8> = analog.iter().map(|&(pad, _)| pad).collect();
        Air::on(chip(rom, flash(sketch), &pads), config, analog)
    }

    fn on(mut chip: Esp32, config: Config, analog: &[(u8, f64)]) -> Air {
        let pads = analog.iter().map(|&(pad, _)| pad).collect();
        chip.use_radio();
        let mut chip = Bridge::new(chip, pads);
        assert!(chip.drive().iter().all(|&drive| drive == Drive::Off));
        let levels = [&vec![false; analog.len()][..], &POWERED].concat();
        chip.input(Time::ZERO, &levels);
        let loads = vec![(Time::ZERO, Load::ALL[usize::from(chip.load())])];
        Air {
            chip,
            levels,
            volts: analog.iter().map(|&(_, volts)| volts).collect(),
            loads,
            network: Network::new(config),
            ahead: None,
            text: String::new(),
            rows: Vec::new(),
            sent: Vec::new(),
            misses: None,
        }
    }

    /// Runs through `end`.
    fn run(&mut self, end: Time) {
        loop {
            let (_, next) = self.ahead.get_or_insert_with(|| {
                let mut ahead = self.network.clone();
                let next = ahead.run_until(end);
                (ahead, next)
            });
            let next = *next;
            let limit = next.map_or(end, |stop| stop.at);
            let stop = self.chip.run_until(limit);
            let at = stop.map_or(limit, |stop| stop.at);
            if let Some(stop) = stop {
                if stop.sample {
                    self.chip.sample(at, &self.volts, &Readings::NONE);
                }
                if stop.record {
                    self.chip_sent(at);
                }
                self.chip.input(at, &self.levels);
            }
            let load = Load::ALL[usize::from(self.chip.load())];
            if self.loads.last().expect("the first row").1 != load {
                self.loads.push((at, load));
            }
            let text = &mut self.text;
            let take = |frame: orbe_mcu::Frame| text.push(char::from(frame.byte));
            self.chip.deliver(at, take, |_| ());
            if self.chip.fault().is_some() {
                return;
            }
            if stop.is_none() {
                // The network stopped here, or ran to the end with no stop.
                let (ahead, _) = self.ahead.take().expect("the network ran ahead");
                self.network = ahead;
                if next.is_some() {
                    self.network_sent(at);
                }
                self.take_rows();
                if next.is_none() {
                    return;
                }
            }
        }
    }

    /// The chip's frame that ended at `at` reaches the network.
    fn chip_sent(&mut self, at: Time) {
        let mut frame = None;
        self.chip.take_aired(|aired| frame = Some(aired));
        let Some(frame) = frame else {
            return;
        };
        // The network has not reached `at` yet: a stop of it there comes after the chip's.
        self.ahead = None;
        assert_eq!(self.network.run_until(at), None);
        let missed = self.misses.take_if(|&mut kind| kind == frame.mpdu[0]);
        let hears = self.network.tuned() == Some(frame.channel) && missed.is_none();
        let ack = if hears {
            self.network.hear(at, &frame, SIGNAL)
        } else {
            Ack::None
        };
        self.chip.acked(at, ack);
        self.sent.push((frame, ack));
        self.take_rows();
    }

    /// The network's stop at `at`, whose frame reaches the chip.
    fn network_sent(&mut self, at: Time) {
        let mut frame = None;
        self.network.take_aired(|aired| frame = Some(aired));
        if let Some(frame) = frame {
            let ack = if self.chip.tuned() == Some(frame.channel) {
                self.chip.hear(at, &frame, SIGNAL)
            } else {
                Ack::None
            };
            self.network.acked(at, ack);
        }
    }

    fn take_rows(&mut self) {
        let rows = &mut self.rows;
        self.network.take_rows(|row| rows.push((row.at, row.event)));
    }

    /// Changes the network at the end of the last run.
    fn network(&mut self, change: impl FnOnce(&mut Network, Time)) {
        let at = self.network.reached();
        change(&mut self.network, at);
        self.ahead = None;
        self.take_rows();
    }

    /// The lines the sketch printed.
    fn lines(&self) -> Vec<&str> {
        let program = self.text.rsplit_once("entry 0x400805b4\r\n");
        program.map_or("", |(_, text)| text).lines().collect()
    }

    /// The network's rows but for the station's sleep between beacons.
    fn joins(&self) -> Vec<Event> {
        let rows = self.rows.iter().map(|(_, event)| event.clone());
        rows.filter(|row| !matches!(row, Event::Doze { .. } | Event::Wake { .. }))
            .collect()
    }

    /// The IPv4 packets the chip sent from `from` on over a network with no password, each once.
    fn packets(&self, from: Time) -> Vec<Vec<u8>> {
        let data = self.sent.iter().filter(|(frame, ack)| {
            let mpdu = &frame.mpdu;
            frame.start >= from && *ack == Ack::Acked && mpdu[0] == 0x08 && mpdu.len() > 32
        });
        let msdus = data.map(|(frame, _)| &frame.mpdu[24..]);
        msdus
            .filter(|msdu| msdu[..8] == IPV4)
            .map(|msdu| msdu[8..].to_vec())
            .collect()
    }

    fn same(&self, other: &Air) -> bool {
        self.text == other.text
            && self.rows == other.rows
            && self.sent == other.sent
            && self.loads == other.loads
            && self.chip.same_run(&other.chip)
    }
}

/// The first octet of an Authentication's Frame Control (IEEE 802.11-2020, 9.2.4.1.3).
const AUTHENTICATION: u8 = 0xb0;
const IP: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 100);
const ROUTER: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 1);
/// The LLC and SNAP headers of an IPv4 packet (RFC 1042).
const IPV4: [u8; 8] = [0xaa, 0xaa, 0x03, 0, 0, 0, 0x08, 0x00];

/// The Internet checksum of `bytes` (RFC 1071).
fn checksum(bytes: &[u8]) -> [u8; 2] {
    let words = bytes.chunks(2).map(|pair| {
        let low = pair.get(1).copied().unwrap_or(0);
        u32::from(u16::from_be_bytes([pair[0], low]))
    });
    let mut sum: u32 = words.sum();
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    (!(sum as u16)).to_be_bytes()
}

/// An IPv4 packet from the router to the station after its LLC header, with `body` of `protocol`.
fn packet(protocol: u8, body: &[u8]) -> Vec<u8> {
    let length = (20 + body.len()) as u16;
    let mut ip = vec![0x45, 0];
    ip.extend(length.to_be_bytes());
    ip.extend([0, 0, 0x40, 0, 64, protocol, 0, 0]);
    ip.extend(ROUTER.octets());
    ip.extend(IP.octets());
    let sum = checksum(&ip);
    ip[10..12].copy_from_slice(&sum);
    [&IPV4[..], &ip, body].concat()
}

/// An ICMP echo request, and a UDP datagram to port 4210 with no checksum.
fn ping(payload: &[u8]) -> Vec<u8> {
    let mut icmp = [&[8, 0, 0, 0, 0x12, 0x34, 0, 1], payload].concat();
    let sum = checksum(&icmp);
    icmp[2..4].copy_from_slice(&sum);
    packet(1, &icmp)
}

fn datagram(payload: &[u8]) -> Vec<u8> {
    let length = (8 + payload.len()) as u16;
    let header = [5000u16, 4210, length, 0].map(u16::to_be_bytes).concat();
    packet(17, &[&header, payload].concat())
}

/// What the network's log says of a join to its address.
fn joined(handshake: bool) -> Vec<Event> {
    let mut rows = vec![
        Event::Auth {
            sta: STA,
            status: 0,
        },
        Event::Assoc {
            sta: STA,
            status: 0,
            aid: Some(1),
        },
    ];
    rows.extend(handshake.then_some(Event::Handshake { sta: STA }));
    rows.push(Event::DhcpAck { sta: STA, ip: IP });
    rows
}

/// The scan finds the network with its strength, with and without a password, and the sketch joins
/// it, takes an address and sets its clock. A ping and a UDP packet then go both ways while the
/// station sleeps between beacons.
#[test]
fn a_station_scans_joins_and_answers_on_an_open_and_a_wpa2_network() {
    on_both_roms(|rom| {
        for security in [Security::Open, WPA2] {
            let open = matches!(security, Security::Open);
            let mut air = Air::new(rom, "station", security);
            air.run(ms(9_500));
            assert_eq!(air.chip.fault(), None, "{}", air.text);
            let found = format!("ap orbe ch 6 rssi -61 auth {}", if open { 0 } else { 3 });
            let ip = format!("ip {IP}");
            let lines = ["ready", "mode 1", "scan 1", &found, &ip, "time 2026-01-01"];
            assert_eq!(air.lines(), lines, "{}", rom.name);
            let rows = air.joins();
            assert_eq!(rows[..rows.len() - 2], joined(!open), "{rows:?}");
            assert!(
                matches!(rows[rows.len() - 1], Event::Sntp { .. }),
                "{rows:?}"
            );
            assert_eq!(air.rows.last().unwrap().1, Event::Doze { sta: STA });

            let from = air.network.reached();
            air.network(|network, at| {
                network.send_msdu(at, STA, &ping(b"are you there")).unwrap();
                network.send_msdu(at, STA, &datagram(b"hello")).unwrap();
            });
            air.run(ms(10_500));
            assert_eq!(air.chip.fault(), None, "{}", air.text);
            assert_eq!(air.lines().last(), Some(&"udp hello"));
            if open {
                let packets = air.packets(from);
                let of = |protocol: u8| {
                    let mut found = packets.iter().filter(move |ip| ip[9] == protocol);
                    found.next().expect("an answer")
                };
                assert_eq!(of(1)[20..22], [0, 0], "an echo reply");
                assert!(of(1).ends_with(b"are you there"));
                assert!(of(17).ends_with(b"hello"));
                assert_eq!(
                    of(17)[20..24],
                    [4210u16, 5000].map(u16::to_be_bytes).concat()
                );
            }
        }
    });
}

/// The network with an HTTP host, an HTTPS host and an MQTT broker.
fn servers() -> Config {
    let routes = |host: HttpHost| {
        host.route(
            HttpMethod::Get,
            "/config",
            HttpRoute::ok_json("{\"interval_s\":5}"),
        )
        .route(HttpMethod::Post, "/readings", HttpRoute::text(201, "ok"))
    };
    let mqtt = MqttConfig::new()
        .with_host("mqtt.orbe.test")
        .with_retained("cmd/relay", "off");
    config(WPA2)
        .with_http_host(routes(HttpHost::new("plain.orbe.test")))
        .and_then(|config| config.with_http_host(routes(HttpHost::tls("api.orbe.test"))))
        .and_then(|config| config.with_mqtt(mqtt))
        .expect("each server has a port of its own")
}

/// A stock sketch restarts once, then gets and posts over HTTP, and over HTTPS with the network's
/// own certificate authority and with no check. A certificate from another authority and one for
/// another name each end the handshake with Mbed TLS's error. The broker gives it a retained
/// message, and one published while it runs, which it answers. A copy made inside a handshake goes
/// on to the same run in random steps.
#[test]
fn a_station_talks_to_http_https_and_mqtt_servers() {
    on_both_roms(|rom| {
        let mut air = Air::wired(rom, "servers", servers(), &[]);
        // In the middle of the first TLS handshake, which takes from 3.25 s to 3.53 s.
        air.run(ms(3_400));
        let mut copy = air.clone();
        air.run(ms(4_500));
        let mut step = super::run::random_steps(3);
        let mut at = ms(3_400);
        while at < ms(4_500) {
            at = Time::from_ps(at.as_ps() + step() * 2000).min(ms(4_500));
            copy.run(at);
        }
        assert!(copy.same(&air), "{}: {}", rom.name, copy.text);
        assert_eq!(air.chip.fault(), None, "{}", air.text);
        let lines = [
            "ready",
            "ip 192.168.1.100",
            "get 200 {\"interval_s\":5}",
            "post 201 ok",
            "missing 404 Not Found",
            "mqtt cmd/relay=off retain 1",
            "tls post 201 ok",
            "tls get 200 {\"interval_s\":5}",
            "tls unchecked 200 {\"interval_s\":5}",
            "tls wrong ca -1 ",
            CA_ERROR,
            "tls wrong name -1 ",
            NAME_ERROR,
            "done",
        ];
        assert_eq!(air.lines(), lines, "{}", rom.name);

        air.network(|network, at| network.mqtt_publish(at, "cmd/relay", b"on", false).unwrap());
        air.run(ms(5_000));
        assert_eq!(air.chip.fault(), None, "{}", air.text);
        let after = ["mqtt cmd/relay=on retain 0", "mqtt published"];
        assert_eq!(air.lines()[lines.len()..], after, "{}", rom.name);
        let answer = air.rows.iter().any(|(_, row)| {
            matches!(row, Event::MqttPub { topic, payload, .. } if topic == "state/relay" && payload == b"on")
        });
        assert!(answer, "{:?}", air.rows);
    });
}

const CA_ERROR: &str = "tls wrong ca error -9984 X509 - Certificate verification failed, e.g. CRL, CA or signature check failed";
const NAME_ERROR: &str = "tls wrong name error -9984 X509 - Certificate verification failed, e.g. CRL, CA or signature check failed";

/// From the start of Wi-Fi to its end the driver holds ADC2, so IDF's read of it times out and
/// Arduino's gives 0 (ESP-IDF v5.5.5, esp_hw_support/adc_share_hw_ctrl.c). ADC1 reads on.
#[test]
fn adc2_cannot_be_read_while_wifi_runs_and_adc1_can() {
    on_both_roms(|rom| {
        let mut air = Air::wired(rom, "adc2wifi", config(WPA2), &[(34, 1.0), (4, 2.0)]);
        air.run(ms(3_500));
        assert_eq!(air.chip.fault(), None, "{}", air.text);
        let lines = air.lines();
        let reads = |when: &str| -> Vec<u32> {
            let line = lines.iter().find(|line| line.starts_with(when));
            let words = line.unwrap_or_else(|| panic!("no {when}: {lines:?}"));
            words
                .split(' ')
                .filter_map(|word| word.parse().ok())
                .collect()
        };
        let [one, one_mv, two, two_mv] = reads("off adc1")[..] else {
            panic!("{lines:?}");
        };
        assert!(one > 0 && one_mv.abs_diff(1000) <= 2, "{one} {one_mv}");
        assert!(two > one && two_mv.abs_diff(2000) <= 2, "{two} {two_mv}");
        assert_eq!(reads("started adc1"), [one, one_mv, 0, 0]);
        assert_eq!(reads("joined adc1"), [one, one_mv, 0, 0]);
        assert_eq!(reads("over adc1"), [one, one_mv, two, two_mv]);
        assert!(lines.contains(&"idf ESP_ERR_TIMEOUT -1"), "{lines:?}");
        let fails = lines
            .iter()
            .filter(|line| line.ends_with("adc oneshot read fail"));
        assert_eq!(fails.count(), 2, "{lines:?}");
    });
}

/// The chip draws the receive row while its radio is on, and from the start of each frame it sends
/// to the frame's end the row of the frame's rate.
fn draws_each_frame(air: &Air) {
    let row = |at: Time| {
        let after = air.loads.partition_point(|&(from, _)| from <= at);
        air.loads[after - 1]
    };
    for (frame, _) in &air.sent {
        let load = Load::Tx(match frame.rate {
            Rate::Ofdm(_) => Modulation::Ofdm,
            Rate::Ht(_) => Modulation::Ht,
            _ => Modulation::Dsss,
        });
        assert_eq!(row(frame.start), (frame.start, load));
        assert_eq!(row(frame.end), (frame.end, Load::Rx));
    }
    let of = |kind: fn(&Load) -> bool| air.loads.iter().filter(|(_, load)| kind(load)).count();
    assert_eq!(of(|load| matches!(load, Load::Tx(_))), air.sent.len());
    // The station sleeps between beacons with its radio off, which leaves the CPUs' own rows.
    let received = air.loads.iter().rposition(|&(_, load)| load == Load::Rx);
    let after = &air.loads[received.expect("the radio receives")..];
    assert!(after.len() > 1, "{:?}", air.loads.last());
}

/// A run to the join and past the first sleeps is one run in one call, a second time, in random
/// steps, and on from a copy, also one put over a chip that ran ahead of it.
#[test]
fn a_join_is_the_same_run_again_in_steps_and_from_a_copy() {
    let end = ms(5_600);
    let start = || Air::drawing(&ROMS[1], "station", WPA2);
    let run = |mut air: Air, until: Time| {
        air.run(until);
        air
    };
    let steps = |seed| {
        let mut air = start();
        let mut step = super::run::random_steps(seed);
        let mut at = Time::ZERO;
        while at < end {
            at = Time::from_ps((at.as_ps() + step() * 2000).min(end.as_ps()));
            air.run(at);
        }
        air
    };
    let copied = || {
        // In the middle of the handshake, whose third message comes at about 3.71 s.
        let kept = run(start(), Time::from_ps(3_711_500_000_000));
        let mut ahead = run(kept.clone(), ms(4_000));
        ahead.chip.clone_from(&kept.chip);
        let ahead = Air {
            chip: ahead.chip,
            ..kept.clone()
        };
        [run(kept, end), run(ahead, end)]
    };
    std::thread::scope(|scope| {
        let again = scope.spawn(|| run(start(), end));
        let split = [1, 2].map(|seed| scope.spawn(move || steps(seed)));
        let copied = scope.spawn(copied);
        let whole = run(start(), end);
        assert_eq!(whole.chip.fault(), None, "{}", whole.text);
        assert_eq!(whole.joins(), joined(true));
        let dozes = whole
            .rows
            .iter()
            .filter(|(_, row)| *row == Event::Doze { sta: STA });
        assert!(dozes.count() >= 2, "{:?}", whole.rows);
        assert!(again.join().unwrap().same(&whole), "again");
        for (seed, split) in (1..).zip(split) {
            assert!(split.join().unwrap().same(&whole), "seed {seed}");
        }
        draws_each_frame(&whole);
        for (copy, name) in copied.join().unwrap().iter().zip(["on", "put back"]) {
            assert!(copy.same(&whole), "{name}");
        }
    });
}

/// A network that is not there and a wrong password end a join with the reason IDF gives for each.
/// An access point that goes down is missed, and joined again once it is back.
#[test]
fn each_failed_join_says_why_and_a_lost_network_is_joined_again() {
    on_both_roms(|rom| {
        let mut air = Air::new(rom, "joins", WPA2);
        air.run(ms(9_000));
        assert_eq!(air.chip.fault(), None, "{}", air.text);
        let lines = air.lines();
        let line = |text: &str| {
            let found = lines.iter().position(|line| *line == text);
            found.unwrap_or_else(|| panic!("no {text}: {lines:?}"))
        };
        let first = line("begin orbe");
        assert!(line("left 201 NO_AP_FOUND") < first, "{lines:?}");
        assert!(line("left 15 4WAY_HANDSHAKE_TIMEOUT") > first, "{lines:?}");
        let ip = format!("ip {IP}");
        assert!(
            line(&ip) > line("left 15 4WAY_HANDSHAKE_TIMEOUT"),
            "{lines:?}"
        );
        assert_eq!(lines.last(), Some(&"status 3"));

        let before = lines.len();
        air.network(|network, at| network.set_up(at, false));
        air.run(ms(20_000));
        air.network(|network, at| network.set_up(at, true));
        air.run(ms(26_000));
        assert_eq!(air.chip.fault(), None, "{}", air.text);
        let lines = air.lines();
        let after = &lines[before..];
        assert!(after[0].starts_with("left "), "{after:?}");
        assert!(after.contains(&"left 201 NO_AP_FOUND"), "{after:?}");
        assert_eq!(after.last(), Some(&&*ip), "{after:?}");
    });
}

/// When the ACK of the station's Authentication does not reach it, the driver sends the frame
/// again with the Retry bit set (IEEE 802.11-2020, 9.2.4.1.6).
#[test]
fn a_frame_that_no_one_acknowledges_is_sent_again() {
    let mut air = Air::new(&ROMS[1], "station", WPA2);
    air.misses = Some(AUTHENTICATION);
    air.run(ms(5_000));
    let kind = |(frame, ack): &(AirFrame, Ack)| (frame.mpdu[0], frame.mpdu[1], *ack);
    let auth = air
        .sent
        .iter()
        .position(|sent| sent.0.mpdu[0] == AUTHENTICATION)
        .unwrap();
    assert_eq!(kind(&air.sent[auth]), (AUTHENTICATION, 0, Ack::None));
    assert_eq!(
        kind(&air.sent[auth + 1]),
        (AUTHENTICATION, 0x08, Ack::Acked)
    );
    let sequence = |n: usize| air.sent[n].0.mpdu[22..24].to_vec();
    assert_eq!(sequence(auth), sequence(auth + 1));
    assert_eq!(air.joins(), joined(true));
}

/// Without its radio the sketch ends at the first register of the radio, by name.
#[test]
fn a_chip_with_no_radio_stops_at_the_radio() {
    let mut chip = Bridge::new(chip(&ROMS[1], flash("station"), &[]), Vec::new());
    chip.input(Time::ZERO, &POWERED);
    while chip.run_until(ms(600)).is_some() {}
    let (_, fault) = chip.fault().expect("the sketch stops");
    let Fault::UnsupportedSetting { setting, .. } = fault else {
        panic!("{fault:?}");
    };
    assert!(matches!(setting, Setting::Address(..)), "{setting:?}");
}

/// A battery sensor wakes five times, by the timer and once by a pin, and each time joins, posts a
/// reading that counts up in RTC memory and goes back into a deep sleep. The run is the same again,
/// in random steps, and on from a copy made in the third sleep, also one put over a chip that has
/// since woken.
#[test]
fn a_battery_sensor_wakes_joins_posts_and_sleeps_again() {
    let end = ms(48_000);
    let button = |air: &mut Air, high: bool| {
        air.levels[0] = high;
        let at = air.network.reached();
        air.chip.input(at, &air.levels);
        air.ahead = None;
    };
    // GPIO33 is high but for a press in the first sleep.
    let run = |rom: &Rom, step: &mut dyn FnMut() -> u64, until: Time| {
        let mut air = Air::wired(rom, "battery", servers(), &[(33, 3.0)]);
        button(&mut air, true);
        for (to, high) in [(ms(5_000), false), (ms(5_100), true), (until, true)] {
            while air.network.reached() < to {
                let at = air.network.reached().as_ps().saturating_add(step());
                air.run(Time::from_ps(at).min(to));
            }
            button(&mut air, high);
        }
        air
    };
    let whole = || u64::MAX;
    on_both_roms(|rom| {
        let air = run(rom, &mut whole.clone(), end);
        assert_eq!(air.chip.fault(), None, "{}: {}", rom.name, air.text);
        let said = |line: &&str| line.starts_with("wake ") || line.starts_with("post ");
        let lines: Vec<_> = air.text.lines().filter(said).collect();
        let wakes = [(1, 0), (2, 2), (3, 4), (4, 4), (5, 4)];
        let wanted = wakes.map(|(count, by)| [format!("wake {count} by {by}"), "post 201".into()]);
        assert_eq!(lines[..10], wanted.concat(), "{}", rom.name);
        let posts = air.rows.iter().filter_map(|(_, row)| match row {
            Event::Http { body, .. } => Some(body.clone()),
            _ => None,
        });
        let bodies: Vec<_> = posts.collect();
        let wanted: Vec<_> = (1..=bodies.len())
            .map(|n| format!("{{\"reading\":{n}}}"))
            .collect();
        assert_eq!(bodies, wanted);
        assert!(bodies.len() >= 5, "{bodies:?}");

        let again = || {
            assert!(run(rom, &mut whole.clone(), end).same(&air), "again");
        };
        let split = || {
            // Up to 40 ms at a time, which cut each sleep and each start many times.
            let mut steps = super::run::random_steps(7);
            assert!(run(rom, &mut || steps() * 20_000, end).same(&air), "split");
        };
        let copied = || {
            let asleep = run(rom, &mut whole.clone(), ms(25_000));
            let mut copy = asleep.clone();
            copy.run(end);
            assert!(copy.same(&air), "a copy");
            copy.chip.clone_from(&asleep.chip);
            let mut back = Air {
                chip: copy.chip,
                ..asleep
            };
            back.run(end);
            assert!(back.same(&air), "put back");
        };
        std::thread::scope(|scope| {
            scope.spawn(again);
            scope.spawn(split);
            scope.spawn(copied);
        });
    });
}

/// The S3's light sleep sketch: the pins keep their levels, and the station is still joined after
/// each sleep and sends again.
#[test]
fn a_station_stays_joined_through_a_light_sleep() {
    on_both_roms(|rom| {
        let mut air = Air::new(rom, "lightsleep", WPA2);
        air.run(ms(9_000));
        assert_eq!(air.chip.fault(), None, "{}", air.text);
        let lines = [
            "boot",
            "wake 0 cause=4 dt=49693 g4=1 g5=0",
            "wake 1 cause=4 dt=150154 g4=0 g5=1",
            "wake 2 cause=4 dt=300153 g4=1 g5=1",
            "timer ok",
            "ip=192.168.1.100",
            "pre udp=1",
            "wifi_wake 0 cause=4 dt=200231 conn=1 udp=1",
            "wifi_wake 1 cause=4 dt=400227 conn=1 udp=1",
            "all ok",
        ];
        assert_eq!(air.lines(), lines, "{}", rom.name);
        assert_eq!(air.joins(), joined(true), "one join");
    });
}
