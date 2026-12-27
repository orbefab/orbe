//! An SG90 on a stiff 5 V rail follows a 3.3 V signal and ignores one under half the supply.
//! On a 3.3 V rail limited to 30 mA the moving draw pulls the rail down, the shaft stops, and the rail recovers.

use orbe_engine::blob::Blobs;
use orbe_engine::name::{Name, Ref};
use orbe_engine::{Session, Status};
use orbe_model::Time;

const US: u64 = 1_000_000;
const MS: u64 = 1_000 * US;
const STOP: u64 = 400 * MS;

fn pulse(high: f64) -> String {
    format!(
        r#"{{ "kind": "pulse", "initial": {{ "value": 0.0, "unit": "V" }},
             "pulsed": {{ "value": {high}, "unit": "V" }},
             "delay_ps": {delay}, "width_ps": 2400000000, "period_ps": 20000000000 }}"#,
        delay = 20 * MS
    )
}

fn servo() -> &'static str {
    r#"{ "name": "servo", "kind": "sg90",
        "pins": { "VCC": "vservo", "GND": "gnd", "SIGNAL": "sig" },
        "input_threshold": {
          "low": { "value": 0.3, "unit": "1" },
          "high": { "value": 0.5, "unit": "1" }
        } }"#
}

fn stiff(volts: f64) -> String {
    format!(
        r#"{{ "name": "vservo", "kind": "voltage_source",
             "pins": {{ "p": "vservo", "n": "gnd" }},
             "voltage": {{ "value": {volts}, "unit": "V" }} }}"#
    )
}

fn netlist(nets: &str, supply: &str, signal: f64) -> String {
    format!(
        r#"{{ "version": 1, "seed": 0,
             "analysis": {{ "transient": {{ "stop_ps": {STOP}, "max_step_ps": {MS}, "grid_ps": {MS} }} }},
             "ground": "gnd", "nets": [{nets}],
             "parts": [ {supply},
               {{ "name": "vsig", "kind": "voltage_source",
                  "pins": {{ "p": "sig", "n": "gnd" }}, "voltage": {pulse} }},
               {servo} ] }}"#,
        pulse = pulse(signal),
        servo = servo()
    )
}

fn run(supply: &str, signal: f64) -> Session {
    let json = netlist(r#""gnd", "vservo", "sig""#, supply, signal);
    let mut session = Session::open_json(json.as_bytes(), &Blobs::new()).unwrap_or_else(|err| {
        panic!("the netlist did not open: {err:?}\n{json}");
    });
    let status = session.advance_to(Time::from_ps(STOP));
    assert_eq!(status, Status::Stopped, "{:?}", session.diagnostics());
    session
}

fn angle(session: &Session) -> f64 {
    session
        .angle(&Name::new("servo").unwrap())
        .expect("the servo shows an angle")
}

#[test]
fn a_three_point_three_volt_signal_sweeps_the_shaft() {
    let session = run(&stiff(5.0), 3.3);
    let horn = angle(&session);
    assert!(horn > 170.0, "{horn}");
}

#[test]
fn a_signal_under_half_the_supply_does_not_move_the_shaft() {
    let session = run(&stiff(5.0), 2.4);
    let horn = angle(&session);
    assert!((horn - 90.0).abs() < 0.1, "{horn}");
}

fn steps_supply(initial: f64, events: &[(u64, f64)]) -> String {
    let events: String = events
        .iter()
        .map(|(t, volts)| {
            format!(r#"{{ "t_ps": {t}, "level": {{ "value": {volts}, "unit": "V" }} }}"#)
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r#"{{ "name": "vservo", "kind": "voltage_source",
             "pins": {{ "p": "vservo", "n": "gnd" }},
             "voltage": {{ "kind": "steps", "initial": {{ "value": {initial}, "unit": "V" }},
                           "events": [{events}] }} }}"#
    )
}

fn open_supply(supply: &str, stop: u64, step: u64) -> Session {
    let json = format!(
        r#"{{ "version": 1, "seed": 0,
             "analysis": {{ "transient": {{ "stop_ps": {stop}, "max_step_ps": {step}, "grid_ps": {MS} }} }},
             "ground": "gnd", "nets": ["gnd", "vservo", "sig"],
             "parts": [ {supply},
               {{ "name": "vsig", "kind": "voltage_source",
                  "pins": {{ "p": "sig", "n": "gnd" }}, "voltage": {pulse} }},
               {servo} ] }}"#,
        pulse = pulse(5.0),
        servo = servo()
    );
    Session::open_json(json.as_bytes(), &Blobs::new()).unwrap_or_else(|err| {
        panic!("the netlist did not open: {err:?}\n{json}");
    })
}

#[test]
fn the_angle_moves_on_every_millisecond_of_a_slew() {
    let mut session = open_supply(&stiff(5.0), 80 * MS, 10 * MS);
    let mut previous = None;
    let mut stuck = 0u32;
    let mut jump = 0.0f64;
    for ms in 40..=60 {
        assert_eq!(session.advance_to(Time::from_ps(ms * MS)), Status::Running);
        let horn = angle(&session);
        if let Some(before) = previous {
            let step = horn - before;
            jump = jump.max(step);
            if step < 0.05 {
                stuck += 1;
            }
        }
        previous = Some(horn);
    }
    assert_eq!(
        stuck, 0,
        "the angle sat still across a 1 ms read, last {previous:?}"
    );
    assert!(jump < 1.0, "a 1 ms read jumped {jump}°, last {previous:?}");
}

#[test]
fn a_five_millisecond_dip_slows_the_shaft_off_the_sample_grid() {
    let undipped = {
        let mut session = open_supply(&stiff(5.0), 200 * MS, 10 * MS);
        assert_eq!(session.advance_to(Time::from_ps(150 * MS)), Status::Running);
        angle(&session)
    };
    let mut dipped = Vec::new();
    for start in [25 * MS, 28 * MS] {
        let supply = steps_supply(5.0, &[(start, 2.0), (start + 5 * MS, 5.0)]);
        let mut session = open_supply(&supply, 200 * MS, 10 * MS);
        assert_eq!(session.advance_to(Time::from_ps(150 * MS)), Status::Running);
        dipped.push(angle(&session));
        let warnings = format!("{:?}", session.diagnostics());
        assert!(
            !warnings.contains("SupplySag"),
            "a stiff dip to 2 V is not the moving draw sagging the rail: {warnings}"
        );
    }
    let lost: Vec<f64> = dipped.iter().map(|horn| undipped - horn).collect();
    assert!(
        lost.iter().all(|lost| *lost > 1.0),
        "a 5 ms dip to 2 V did not hold the shaft: undipped {undipped}, lost {lost:?}"
    );
    assert!(
        (lost[0] - lost[1]).abs() < 2.5,
        "the dip's effect depends on where it sits: lost {lost:?}"
    );
}

fn series(ohms: f64) -> String {
    format!(
        r#"{{ "name": "v5", "kind": "voltage_source",
             "pins": {{ "p": "v5", "n": "gnd" }},
             "voltage": {{ "value": 5.0, "unit": "V" }} }},
           {{ "name": "rs", "kind": "resistor",
              "pins": {{ "a": "v5", "b": "vservo" }},
              "resistance": {{ "value": {ohms}, "unit": "ohm" }},
              "ratings": {{ "power": null }} }}"#
    )
}

fn open_series(ohms: f64, stop: u64, step: u64) -> Session {
    let json = format!(
        r#"{{ "version": 1, "seed": 0,
             "analysis": {{ "transient": {{ "stop_ps": {stop}, "max_step_ps": {step}, "grid_ps": {MS} }} }},
             "ground": "gnd", "nets": ["gnd", "v5", "vservo", "sig"],
             "parts": [ {supply},
               {{ "name": "vsig", "kind": "voltage_source",
                  "pins": {{ "p": "sig", "n": "gnd" }}, "voltage": {pulse} }},
               {servo} ] }}"#,
        supply = series(ohms),
        pulse = pulse(5.0),
        servo = servo()
    );
    Session::open_json(json.as_bytes(), &Blobs::new()).unwrap_or_else(|err| {
        panic!("the netlist did not open: {err:?}\n{json}");
    })
}

fn feed(session: &Session, rail: &Ref, current: &Ref) -> (f64, f64) {
    let probe = session.probe().unwrap();
    (
        probe.get(rail).unwrap().get(),
        probe.get(current).unwrap().get(),
    )
}

/// 5 V through 22, 25, 30 or 40 ohm cannot hold the 140 mA moving draw. The shaft stays
/// put and the supply diagnostic says the supply sags under that draw. A read during the
/// move sees the 5 mA hold, on a 10 ms step and a 20 ms step alike.
#[test]
fn a_weak_five_volt_feed_warns_that_the_moving_draw_sags_the_rail() {
    let rail: Ref = "#net.vservo".parse().unwrap();
    let current: Ref = "#rs.i".parse().unwrap();
    for ohms in [22.0, 25.0, 30.0, 40.0] {
        let mut session = open_series(ohms, 1_000 * MS, MS);
        assert_eq!(
            session.advance_to(Time::from_ps(1_000 * MS)),
            Status::Stopped
        );
        let horn = angle(&session);
        assert!(
            (horn - 90.0).abs() < 0.01,
            "R={ohms} ohm let the shaft creep to {horn}"
        );
        let text: String = session
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message_with(&|name| name.to_string()))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("sags under the servo's moving draw"),
            "R={ohms} ohm did not warn about the sag: {text}"
        );
        let (volts, amps) = feed(&session, &rail, &current);
        let hold = 5.0 - 0.005 * ohms;
        assert!(
            (volts - hold).abs() < 0.02 && (amps - 0.005).abs() < 0.001,
            "R={ohms} ohm settled at {volts:.3} V and {amps:.4} A, not the 5 mA hold"
        );
    }
    let mut traces = Vec::new();
    for step in [10 * MS, 20 * MS] {
        let mut session = open_series(40.0, 50 * MS, step);
        let mut rows = Vec::new();
        let mut t = 22 * MS + MS / 2;
        while t <= 45 * MS {
            assert_eq!(session.advance_to(Time::from_ps(t)), Status::Running);
            rows.push(feed(&session, &rail, &current));
            t += MS / 2;
        }
        traces.push(rows);
    }
    for (left, right) in traces[0].iter().zip(&traces[1]) {
        assert!(
            (left.0 - right.0).abs() < 0.01 && (left.1 - right.1).abs() < 0.001,
            "the rail depends on the step: {left:?} vs {right:?}"
        );
        assert!(
            (left.0 - 4.8).abs() < 0.05 && (left.1 - 0.005).abs() < 0.001,
            "the 40 ohm feed left the collapsed reading {left:?}"
        );
    }
}

fn replay_pulses(width_us: u64, count: u64) -> String {
    let width_ps = width_us * 1_000_000;
    let events: String = (1..=count)
        .map(|k| {
            format!(
                r#"{{ "t_ps": {}, "pulses": [{{ "level": true, "ps": {width_ps} }}] }}"#,
                k * 20 * MS
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    replay_trains(false, &events)
}

fn replay_trains(idle: bool, events: &str) -> String {
    format!(
        r#"{{ "name": "drv", "kind": "pulses_replay",
              "pins": {{ "VCC": "v5", "GND": "gnd", "OUT": "sig" }},
              "idle": {idle},
              "output": {{
                "high_drop": {{ "value": 0.0, "unit": "V" }},
                "high_resistance": {{ "value": 25.0, "unit": "ohm" }},
                "low_drop": {{ "value": 0.0, "unit": "V" }},
                "low_resistance": {{ "value": 25.0, "unit": "ohm" }}
              }},
              "events": [{events}] }}"#
    )
}

fn open_replay_series(ohms: f64, width_us: u64, stop: u64, step: u64) -> Session {
    let json = format!(
        r#"{{ "version": 1, "seed": 0,
             "analysis": {{ "transient": {{ "stop_ps": {stop}, "max_step_ps": {step}, "grid_ps": {MS} }} }},
             "ground": "gnd", "nets": ["gnd", "v5", "vservo", "sig"],
             "parts": [ {supply}, {driver}, {servo} ] }}"#,
        supply = series(ohms),
        driver = replay_pulses(width_us, stop / (20 * MS)),
        servo = servo()
    );
    Session::open_json(json.as_bytes(), &Blobs::new()).unwrap_or_else(|err| {
        panic!("the netlist did not open: {err:?}\n{json}");
    })
}

/// Chip-driven pulses have no voltage-source ramp breakpoint after the falling edge. On a feed
/// that collapses under the 140 mA moving draw, the shaft must hold at centre across pulses
/// instead of ratcheting by one solver step per pulse, and on a sagged feed above 3 V the slew
/// must not depend on `max_step_ps`.
#[test]
fn chip_pulses_on_a_weak_supply_do_not_ratchet_or_depend_on_max_step() {
    let rail: Ref = "#net.vservo".parse().unwrap();
    let current: Ref = "#rs.i".parse().unwrap();
    let stop = 300 * MS;

    for ohms in [33.0, 47.0, 68.0] {
        for width_us in [544, 1_472, 2_400] {
            let mut session = open_replay_series(ohms, width_us, stop, 10 * MS);
            for pulse in 1..=15 {
                let t = pulse * 20 * MS;
                let status = session.advance_to(Time::from_ps(t));
                assert_eq!(
                    status,
                    if t == stop {
                        Status::Stopped
                    } else {
                        Status::Running
                    }
                );
                let horn = angle(&session);
                assert!(
                    (horn - 90.0).abs() < 0.01,
                    "R={ohms} ohm, width={width_us} us ratcheted to {horn} at {} ms",
                    pulse * 20
                );
            }
            let text: String = session
                .diagnostics()
                .iter()
                .map(|diagnostic| diagnostic.message_with(&|name| name.to_string()))
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                text.contains("sags under the servo's moving draw"),
                "R={ohms} ohm, width={width_us} us did not warn supply_sag: {text}"
            );
            let (volts, amps) = feed(&session, &rail, &current);
            let hold = 5.0 - 0.005 * ohms;
            assert!(
                (volts - hold).abs() < 0.02 && (amps - 0.005).abs() < 0.001,
                "R={ohms} ohm settled at {volts:.3} V and {amps:.4} A"
            );
        }
    }

    for ohms in [10.0, 20.0] {
        for (width_us, target) in [(544u64, 4.168f64), (2_400u64, 180.0f64)] {
            let mut traces = Vec::new();
            for step in [MS, 10 * MS] {
                let mut session = open_replay_series(ohms, width_us, stop, step);
                let mut rows = Vec::new();
                for pulse in 1..=15 {
                    let t = pulse * 20 * MS;
                    let status = session.advance_to(Time::from_ps(t));
                    assert_eq!(
                        status,
                        if t == stop {
                            Status::Stopped
                        } else {
                            Status::Running
                        }
                    );
                    rows.push(angle(&session));
                }
                let warnings = format!("{:?}", session.diagnostics());
                assert!(
                    warnings.contains("Supply"),
                    "R={ohms} ohm, width={width_us} us did not warn supply: {warnings}"
                );
                traces.push(rows);
            }
            for (k, (&fine, &coarse)) in traces[0].iter().zip(&traces[1]).enumerate() {
                assert!(
                    (fine - coarse).abs() < 0.01,
                    "R={ohms} ohm, width={width_us} us at {} ms: 1 ms step {fine} vs 10 ms step {coarse}",
                    (k + 1) * 20
                );
                if target > 90.0 {
                    assert!(
                        (90.0..=target + 0.01).contains(&coarse),
                        "R={ohms} ohm overshot {target}: {coarse}"
                    );
                } else {
                    assert!(
                        (target - 0.01..=90.0).contains(&coarse),
                        "R={ohms} ohm overshot {target}: {coarse}"
                    );
                }
            }
        }
    }
}

/// Trains of pulses, each its start and its levels with their microseconds.
type Trains = Vec<(u64, Vec<(bool, u64)>)>;

/// A train every `period_us` from 20 ms on, each a high of the next of `highs` and a low of
/// `low_us`.
fn trains(highs: &[u64], low_us: u64, period_us: u64) -> Trains {
    (0..)
        .zip(highs)
        .map(|(k, &high)| {
            let start = 20 * MS + k * period_us * US;
            (start, vec![(true, high), (false, low_us)])
        })
        .collect()
}

/// The servo on `supply`, driven by `trains` on a line at `idle` as a chip sends them, or by the
/// same levels as the edges of a source.
fn open_trains(
    supply: &str,
    idle: bool,
    trains: &Trains,
    as_edges: bool,
    stop: u64,
    step: u64,
) -> Session {
    let (mut edges, mut events) = (Vec::new(), Vec::new());
    let mut high = idle;
    for (start, levels) in trains {
        let mut at = *start;
        let mut pulses = Vec::new();
        // The line goes back to `idle` after the last level.
        for &(level, us) in levels.iter().chain([&(idle, 0)]) {
            if level != high {
                let volts = if level { 5.0 } else { 0.0 };
                edges.push(format!(
                    r#"{{ "t_ps": {at}, "level": {{ "value": {volts}, "unit": "V" }} }}"#
                ));
                high = level;
            }
            if us > 0 {
                pulses.push(format!(r#"{{ "level": {level}, "ps": {} }}"#, us * US));
            }
            at += us * US;
        }
        events.push(format!(
            r#"{{ "t_ps": {start}, "pulses": [{}] }}"#,
            pulses.join(", ")
        ));
    }
    let driver = if as_edges {
        format!(
            r#"{{ "name": "drv", "kind": "voltage_source", "pins": {{ "p": "sig", "n": "gnd" }},
                 "voltage": {{ "kind": "steps", "initial": {{ "value": {}, "unit": "V" }},
                               "events": [{}] }} }}"#,
            if idle { 5.0 } else { 0.0 },
            edges.join(", ")
        )
    } else {
        replay_trains(idle, &events.join(", "))
    };
    let json = format!(
        r#"{{ "version": 1, "seed": 0,
             "analysis": {{ "transient": {{ "stop_ps": {stop}, "max_step_ps": {step}, "grid_ps": {MS} }} }},
             "ground": "gnd", "nets": ["gnd", "v5", "vservo", "sig"],
             "parts": [ {supply}, {v5}, {driver}, {servo} ] }}"#,
        v5 = r#"{ "name": "vfive", "kind": "voltage_source", "pins": { "p": "v5", "n": "gnd" },
                  "voltage": { "value": 5.0, "unit": "V" } }"#,
        servo = servo()
    );
    Session::open_json(json.as_bytes(), &Blobs::new()).unwrap_or_else(|err| {
        panic!("the netlist did not open: {err:?}\n{json}");
    })
}

/// Reads the shaft each millisecond with the pulses as trains and as edges, which agree.
fn trains_turn_as_edges(name: &str, idle: bool, trains: &Trains, last_ms: u64) {
    let supply = &stiff(5.0);
    let stop = (last_ms + 1) * MS;
    let mut sent = open_trains(supply, idle, trains, false, stop, MS);
    let mut edges = open_trains(supply, idle, trains, true, stop, MS);
    for ms in 1..=last_ms {
        let at = Time::from_ps(ms * MS);
        assert_eq!(sent.advance_to(at), Status::Running);
        assert_eq!(edges.advance_to(at), Status::Running);
        let (sent, edges) = (angle(&sent), angle(&edges));
        assert!(
            (sent - edges).abs() < 0.1,
            "{name}: at {ms} ms the shaft is at {sent}, and at {edges} on edges"
        );
    }
}

/// A servo hears each pulse of a train when it falls, however long the low after it. So a new
/// angle during a turn, pulses that stop during one, and a low past the servo's 22 ms idle turn
/// the shaft as the same edges do.
#[test]
fn a_train_turns_the_shaft_as_its_edges_do() {
    let turns = [2_400, 2_400, 2_400, 2_400, 600, 600, 600, 600, 600, 600];
    let stops = [2_400; 4];
    for (low_us, period_us) in [
        (1, 20_000),
        (2_000, 20_500),
        (2_000, 23_000),
        (17_600, 20_040),
        (18_000, 21_000),
        (25_000, 28_000),
    ] {
        let name = format!("a low of {low_us} us every {period_us} us");
        for highs in [&turns[..], &stops] {
            trains_turn_as_edges(&name, false, &trains(highs, low_us, period_us), 330);
        }
    }
    let frames = [2_400, 600, 1_200, 2_000].map(|high| [(true, high), (false, 18_000)]);
    let one = vec![(20 * MS, frames.concat())];
    trains_turn_as_edges("four pulses a train", false, &one, 150);
    let split = [(true, 600), (true, 600), (false, 300), (false, 17_000)];
    let short = vec![(20 * MS, [&[(false, 100)][..], &split, &split].concat())];
    trains_turn_as_edges("levels in halves", false, &short, 100);
    let falls = vec![(20 * MS, vec![(false, 1_000), (true, 2_000), (false, 1_000)])];
    trains_turn_as_edges("a high line that falls for 1 ms", true, &falls, 60);
}

/// The servo's supply goes away for 3 ms, at each millisecond of a 20 ms frame in turn, as when
/// a push button lets go. The shaft still reaches the angle the pulses ask for.
#[test]
fn a_servo_whose_supply_comes_back_follows_the_next_train() {
    let frames: Trains = (0..25)
        .map(|k| {
            let high = if k < 8 { 1_000 } else { 2_000 };
            let levels = vec![(true, high), (false, 20_000 - high)];
            (20 * MS + k * 20_040 * US, levels)
        })
        .collect();
    let (stop, step) = (500 * MS, 10 * MS);
    let stuck: Vec<(u64, f64)> = (180..200)
        .filter_map(|ms| {
            let off = ms * MS + MS / 4;
            let supply = steps_supply(5.0, &[(off, 0.0), (off + 3 * MS, 5.0)]);
            let mut session = open_trains(&supply, false, &frames, false, stop, step);
            assert_eq!(session.advance_to(Time::from_ps(stop)), Status::Stopped);
            // (2000 - 500) / 1900 of 180 degrees.
            let last = angle(&session);
            ((last - 142.105).abs() > 0.01).then_some((ms, last))
        })
        .collect();
    assert!(
        stuck.is_empty(),
        "off at each ms, with the last angle: {stuck:?}"
    );
}
