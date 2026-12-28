//! The sensor through its host core, as the engine runs it, in a parsed netlist's world. A
//! host pulls `DATA` low and releases it, and the test decodes the reply from the drive the
//! core plays on `DATA`, as a host reading the line would.

use orbe_model::{Device, Draw, Drive, Fields, Levels, Time, Value as FieldValue};

use super::model::{self, Dht22, Sheet};
use crate::active::native::{Env, Hosted, Native};
use crate::active::pulse::Pulse;
use crate::diagnostic::ProtocolRule;
use crate::world::World;

const US: u64 = 1_000_000;
const MS: u64 = 1_000 * US;
const S: u64 = 1_000 * MS;

fn level(value: f64, unit: &str) -> String {
    format!(r#"{{ "value": {value:?}, "unit": "{unit}" }}"#)
}

/// `temperature` from `initial` C, and to `to` C at `at` ps when given. Humidity holds `rh`.
fn world(initial: f64, step: Option<(u64, f64)>, rh: f64) -> World {
    let temperature = match step {
        None => level(initial, "degC"),
        Some((at, to)) => format!(
            r#"{{ "kind": "steps", "initial": {}, "events": [{{ "t_ps": {at}, "level": {} }}] }}"#,
            level(initial, "degC"),
            level(to, "degC")
        ),
    };
    let json = format!(
        r#"{{
          "version": 1, "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": 10000000000000, "max_step_ps": 1000000000, "grid_ps": 1000000000 }} }},
          "ground": "gnd", "nets": ["gnd", "vcc", "data"],
          "world": {{ "temperature": {temperature}, "humidity": {} }},
          "parts": [{{ "name": "u1", "kind": "dht22", "pins": {{ "VCC": "vcc", "DATA": "data", "GND": "gnd" }},
            "low_resistance": {}, "input_threshold": {{ "low": {}, "high": {} }} }}]
        }}"#,
        level(rh, "%RH"),
        level(100.0, "ohm"),
        level(0.3, "1"),
        level(0.7, "1"),
    );
    crate::netlist::parse(json.as_bytes())
        .expect("a dht22 netlist")
        .world()
        .clone()
}

/// A host on `DATA` and the sensor's core: the line's level as the host sees it, with no
/// analog delay, and every drive edge the core played.
struct Host {
    core: Native<Dht22, Pulse<Dht22>>,
    world: World,
    powered: bool,
    last_low: bool,
    /// Each time the core's drive on `DATA` changed, and whether it pulls low after.
    edges: Vec<(u64, bool)>,
}

impl Host {
    fn new(world: World) -> Host {
        Self::with_power(world, true)
    }

    fn with_power(world: World, powered: bool) -> Host {
        Self::with_sensor(world, powered, Dht22::new(&Fields::NONE).unwrap())
    }

    fn dht11(world: World) -> Host {
        let dht11 = Fields::new(&[("dht11", FieldValue::Bool(true))]);
        Self::with_sensor(world, true, Dht22::new(&dht11).unwrap())
    }

    fn with_sensor(world: World, powered: bool, sensor: Dht22) -> Host {
        let mut core = Native::new(sensor, Pulse::new().with_supply(model::WATCH_SUPPLY), 0);
        if powered {
            core.supply_powered(Levels::from_slice(&[true, true]));
        }
        core.input(Env::world_only(&world), Time::ZERO, &[true, powered]);
        Host {
            core,
            world,
            powered,
            last_low: false,
            edges: Vec::new(),
        }
    }

    /// Runs the core to `limit`, landing each stop and recording every `DATA` drive edge.
    fn run(&mut self, limit: u64) {
        while let Some(stop) = self
            .core
            .run_until(Env::world_only(&self.world), Time::from_ps(limit))
        {
            let low = self.core.drive()[0] == Drive::Low;
            if low != self.last_low {
                self.last_low = low;
                self.edges.push((stop.at.as_ps(), low));
            }
        }
    }

    /// Switches the sensor's supply gate off at `at` (below `RELEASE_SUPPLY_V`).
    fn power_off(&mut self, at: u64) {
        self.run(at);
        self.powered = false;
        self.core.supply_released();
        let low = self.core.drive()[0] == Drive::Low;
        if low != self.last_low {
            self.last_low = low;
            self.edges.push((at, low));
        }
        self.core.input(
            Env::world_only(&self.world),
            Time::from_ps(at),
            &[true, false],
        );
    }

    /// Switches the sensor's supply gate on at `at` (at or above `START_SUPPLY_V`).
    fn power_on(&mut self, at: u64) {
        self.run(at);
        self.powered = true;
        self.core.supply_powered(Levels::from_slice(&[true, true]));
        self.core.input(
            Env::world_only(&self.world),
            Time::from_ps(at),
            &[true, true],
        );
    }

    /// The host pulls `DATA` low at `at` for `low` ps and releases it.
    fn start(&mut self, at: u64, low: u64) {
        self.run(at);
        self.core.input(
            Env::world_only(&self.world),
            Time::from_ps(at),
            &[false, self.powered],
        );
        self.run(at + low);
        self.core.input(
            Env::world_only(&self.world),
            Time::from_ps(at + low),
            &[true, self.powered],
        );
    }

    fn broke(&self) -> Vec<(ProtocolRule, u64)> {
        self.core
            .broke()
            .into_iter()
            .map(|(rule, at)| (rule, at.as_ps()))
            .collect()
    }
}

/// One decoded reply: its first edge's time after the host's release, the response's low and
/// high, the 40 bits, and the last low.
#[derive(Debug, PartialEq)]
struct Reply {
    go: u64,
    response: (u64, u64),
    bytes: [u8; 5],
    end_low: u64,
}

/// The reply in `edges` from the host's release at `released`. A bit's high over 48 us is a 1,
/// halfway between the sheet's 26 us and 70 us.
fn decode(edges: &[(u64, bool)], released: u64) -> Reply {
    decode_as(edges, released, &model::DHT22)
}

fn decode_as(edges: &[(u64, bool)], released: u64, sheet: &Sheet) -> Reply {
    let edges: Vec<(u64, bool)> = edges
        .iter()
        .copied()
        .filter(|&(at, _)| at > released)
        .collect();
    assert_eq!(edges.len(), 2 + 80 + 2, "{edges:?}");
    let spans: Vec<u64> = edges.windows(2).map(|w| w[1].0 - w[0].0).collect();
    assert!(edges.iter().step_by(2).all(|&(_, low)| low), "{edges:?}");
    assert!(
        edges.iter().skip(1).step_by(2).all(|&(_, low)| !low),
        "{edges:?}"
    );
    let mut bytes = [0u8; 5];
    for bit in 0..40 {
        assert_eq!(spans[2 + 2 * bit], sheet.bit_low_ps, "bit {bit}'s low");
        let high = spans[3 + 2 * bit];
        assert!(
            high == sheet.zero_high_ps || high == sheet.one_high_ps,
            "bit {bit}'s high {high}"
        );
        bytes[bit / 8] |= u8::from(high > 48 * US) << (7 - bit % 8);
    }
    Reply {
        go: edges[0].0 - released,
        response: (spans[0], spans[1]),
        bytes,
        end_low: spans[82],
    }
}

/// The sheet's example 1 is 65.8 %RH and 26.9 C: 0x0292, 0x010D and checksum 0xA2 (AM2302
/// manual v1.1, table 5).
#[test]
fn a_read_answers_with_the_sheets_bytes_and_timing() {
    let mut host = Host::new(world(26.9, None, 65.8));
    host.start(2 * S, MS);
    host.run(3 * S);
    let reply = decode(&host.edges, 2 * S + MS);
    assert_eq!(
        reply,
        Reply {
            go: 30 * US,
            response: (80 * US, 80 * US),
            bytes: [0x02, 0x92, 0x01, 0x0D, 0xA2],
            end_low: 50 * US,
        }
    );
    assert!(host.broke().is_empty());
}

/// The engine runs a copy of each core ahead, and when a landing comes first it copies the
/// committed core over that copy and runs it to the landing. A copy rewound to its commit at
/// the host's release, before the reply's first edge, or at 200 us or 1 ms into the reply, plays
/// the edges the run that was never rewound plays.
#[test]
fn a_copy_rewound_inside_a_reply_plays_the_same_edges() {
    let released = 2 * S + MS;
    let mut straight = Host::new(world(26.9, None, 65.8));
    straight.start(2 * S, MS);
    straight.run(3 * S);
    assert_eq!(straight.edges.len(), 84);
    for commit in [released, released + 200 * US, released + MS] {
        let mut host = Host::new(world(26.9, None, 65.8));
        host.start(2 * S, MS);
        host.run(commit);
        let committed = host.core.clone();
        host.run(3 * S);
        host.core.clone_from(&committed);
        host.edges.retain(|&(at, _)| at <= commit);
        host.last_low = host.edges.last().is_some_and(|&(_, low)| low);
        host.run(3 * S);
        assert_eq!(host.edges, straight.edges, "committed at {commit} ps");
    }
}

/// A start inside the 2 s warm-up, or within 2 s of the last start the sensor answered, gets no
/// reply and breaks rule `interval` there. A low under 0.8 ms is no start.
#[test]
fn a_start_too_soon_or_too_short_gets_no_reply() {
    let mut host = Host::new(world(25.0, None, 50.0));
    host.start(S, MS);
    host.run(2 * S);
    assert!(host.edges.is_empty(), "{:?}", host.edges);
    assert_eq!(host.broke(), [(ProtocolRule::Interval, S + MS)]);

    host.start(2 * S, 700 * US);
    host.run(2 * S + 100 * MS);
    assert!(host.edges.is_empty(), "a 0.7 ms low: {:?}", host.edges);

    host.start(3 * S, MS);
    host.run(3 * S + 100 * MS);
    assert_eq!(host.edges.len(), 84, "the first read");
    host.edges.clear();
    host.start(4 * S, MS);
    host.run(5 * S);
    assert!(
        host.edges.is_empty(),
        "1 s after the last: {:?}",
        host.edges
    );
    host.start(5 * S + MS, MS);
    host.run(6 * S);
    assert_eq!(host.edges.len(), 84, "2 s after the last");
}

/// Unpowered, the sensor ignores start pulses and breaks no protocol rule, and its released draw
/// is its power-up draw. Once powered, it waits 2 s before answering and measures at the end of
/// that warm-up.
#[test]
fn unpowered_sensor_stays_silent_and_warms_up_from_power_on() {
    let mut host = Host::with_power(world(25.0, Some((2 * S, 31.5)), 48.0), false);
    assert_eq!(host.core.min_supply_v(), Some(model::START_SUPPLY_V));
    assert_eq!(host.core.release_supply_v(), Some(model::RELEASE_SUPPLY_V));
    assert_eq!(host.core.draw(), Draw::NONE);
    assert_eq!(
        host.core.released_draw(),
        Draw {
            amps: model::MEASURING_CURRENT_A,
            holds_above_v: model::MIN_SUPPLY_V,
        }
    );

    // Start while unpowered: no reply, no interval warning.
    host.start(2 * S + 100 * MS, MS);
    host.run(3 * S);
    assert!(host.edges.is_empty(), "{:?}", host.edges);
    assert!(host.broke().is_empty(), "{:?}", host.broke());
    assert_eq!(host.core.draw(), Draw::NONE);

    // Power on at 3 s: draws measuring current during warm-up, dormant after 5 s.
    host.power_on(3 * S);
    assert_eq!(
        host.core.draw(),
        Draw {
            amps: model::MEASURING_CURRENT_A,
            holds_above_v: model::MIN_SUPPLY_V,
        }
    );

    // Start at 4 s (inside the 2 s recovery warm-up): silent and breaks `interval`.
    host.start(4 * S, MS);
    host.run(4 * S + 500 * MS);
    assert!(host.edges.is_empty(), "{:?}", host.edges);
    assert_eq!(host.broke(), [(ProtocolRule::Interval, 4 * S + MS)]);

    // At 5 s warm-up ends: draw drops to sleep current.
    host.run(5 * S);
    assert_eq!(
        host.core.draw(),
        Draw {
            amps: model::SLEEP_CURRENT_A,
            holds_above_v: model::MIN_SUPPLY_V,
        }
    );

    // Start at 5.1 s: replies with the 31.5 C, 48.0 %RH measured at 5 s.
    host.start(5 * S + 100 * MS, MS);
    host.run(5 * S + 101 * MS + 1);
    assert_eq!(
        host.core.draw(),
        Draw {
            amps: model::MEASURING_CURRENT_A,
            holds_above_v: model::MIN_SUPPLY_V,
        }
    );
    // The reply ends near 5.106 s, and the measuring current runs on to 5.101 s + 1.1753 s.
    host.run(6 * S);
    assert_eq!(
        host.core.draw(),
        Draw {
            amps: model::MEASURING_CURRENT_A,
            holds_above_v: model::MIN_SUPPLY_V,
        }
    );
    host.run(5 * S + 101 * MS + model::MEASURING_PS);
    assert_eq!(
        host.core.draw(),
        Draw {
            amps: model::SLEEP_CURRENT_A,
            holds_above_v: model::MIN_SUPPLY_V,
        }
    );
    let reply = decode(&host.edges, 5 * S + 101 * MS);
    // 48.0 %RH = 480 = 0x01E0, 31.5 C = 315 = 0x013B, checksum = 0x1D.
    assert_eq!(reply.bytes, [0x01, 0xE0, 0x01, 0x3B, 0x1D]);
}

/// Losing power mid-reply releases `DATA` immediately, aborts the remaining bits, and forces a
/// fresh 2 s warm-up after recovery.
#[test]
fn power_loss_mid_reply_releases_line_and_restarts_warm_up() {
    let mut host = Host::new(world(26.9, Some((3 * S, 12.3)), 65.8));
    host.start(2 * S, MS);
    // Cut power 50 us after the release (inside the 80 us response-low while DATA is pulled low).
    let cut = 2 * S + MS + 50 * US;
    host.run(cut);
    assert_eq!(host.core.drive()[0], Drive::Low);
    host.power_off(cut);
    assert_eq!(host.core.drive()[0], Drive::Off);
    assert_eq!(host.core.draw(), Draw::NONE);

    // No further edges are played while unpowered.
    let before = host.edges.len();
    host.run(4 * S);
    assert_eq!(host.edges.len(), before);

    // Power returns at 4 s -> fresh 2 s warm-up -> answers at 6 s with the 12.3 C measured at 6 s.
    host.edges.clear();
    host.power_on(4 * S);
    host.start(5 * S, MS);
    host.run(5 * S + 500 * MS);
    assert!(host.edges.is_empty());
    assert_eq!(host.broke(), [(ProtocolRule::Interval, 5 * S + MS)]);

    host.start(6 * S, MS);
    host.run(7 * S);
    let reply = decode(&host.edges, 6 * S + MS);
    // 65.8 %RH = 658 = 0x0292, 12.3 C = 123 = 0x007B, checksum = 0x0F.
    assert_eq!(reply.bytes, [0x02, 0x92, 0x00, 0x7B, 0x0F]);
}

/// Read every 2 s, the sensor draws 500 uA for `MEASURING_PS` and 15 uA for the rest, which
/// averages the 300 uA of the AM2302 product manual v1.1, table 4:
/// `(500 uA x 1.1753 s + 15 uA x 0.8247 s) / 2 s = (587.63 + 12.37) uA s / 2 s = 300 uA`.
#[test]
fn the_measuring_window_averages_the_sheets_300_ua() {
    let measuring = model::MEASURING_PS as f64 / S as f64;
    assert!((measuring - 1.175_257_731_958).abs() < 1e-12, "{measuring}");
    let average =
        (model::MEASURING_CURRENT_A * measuring + model::SLEEP_CURRENT_A * (2.0 - measuring)) / 2.0;
    assert!((average - 300e-6).abs() < 1e-12, "{average}");
}

/// A DHT11 in `t` C and `rh` %RH, read once with a 20 ms start 1 s after power-on.
fn read_dht11(t: f64, rh: f64) -> Reply {
    let mut host = Host::dht11(world(t, None, rh));
    host.start(S, 20 * MS);
    host.run(2 * S);
    assert!(host.broke().is_empty(), "{:?}", host.broke());
    decode_as(&host.edges, S + 20 * MS, &model::DHT11)
}

/// Aosong's DHT11 manual v1.3: whole %RH and 0, then whole degrees and tenths with the sign in the
/// low byte's top bit, with table 10's typical times.
#[test]
fn a_dht11_answers_with_its_own_bytes_and_timing() {
    assert_eq!(
        read_dht11(24.4, 53.2),
        Reply {
            go: 13 * US,
            response: (83 * US, 87 * US),
            bytes: [53, 0, 24, 4, 81],
            end_low: 54 * US,
        }
    );
    assert_eq!(read_dht11(-10.1, 40.0).bytes, [40, 0, 10, 0x81, 0xB3]);
}

/// Tables 1 and 2: 5 to 95 %RH and -20 to 60 C. Past either end it reads that end.
#[test]
fn a_dht11_reads_its_own_range() {
    assert_eq!(read_dht11(70.0, 100.0).bytes, [95, 0, 60, 0, 155]);
    assert_eq!(read_dht11(-30.0, 2.0).bytes, [5, 0, 20, 0x80, 0x99]);
}

/// The 1 ms start a DHT22 library sends is no start for a DHT11, and a second read waits 2 s.
#[test]
fn a_dht11_needs_a_long_start_and_two_seconds() {
    let mut host = Host::dht11(world(25.0, None, 50.0));
    host.start(S, MS);
    host.run(S + 100 * MS);
    assert!(host.edges.is_empty() && host.broke().is_empty());
    host.start(2 * S, 20 * MS);
    host.run(2 * S + 100 * MS);
    assert_eq!(host.edges.len(), 84);
    host.start(3 * S, 20 * MS);
    host.run(3 * S + 100 * MS);
    assert_eq!(host.edges.len(), 84);
    assert_eq!(host.broke(), [(ProtocolRule::Interval, 3 * S + 20 * MS)]);
}

/// Section 5.3: 1.0 mA while it measures and 0.06 mA between reads.
#[test]
fn a_dht11_draws_its_own_current() {
    let mut host = Host::dht11(world(25.0, None, 50.0));
    let amps = |host: &Host| host.core.draw().amps;
    assert_eq!(amps(&host), 1e-3);
    host.run(S + MS);
    assert_eq!(amps(&host), 60e-6);
    host.start(2 * S, 20 * MS);
    host.run(2 * S + 20 * MS + 1);
    assert_eq!(amps(&host), 1e-3);
    host.run(2 * S + 300 * MS);
    assert_eq!(amps(&host), 60e-6);
}
