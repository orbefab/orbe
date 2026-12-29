//! The trial's own checks: `time` one build, or compare random ones with their edges.
#![allow(dead_code, unused_imports, clippy::all)]

#[path = "../tests/common/mod.rs"]
mod common;
#[path = "../tests/i2c_pull_ups.rs"]
mod i2c_pull_ups;
#[path = "../tests/rail_circuits.rs"]
mod rail_circuits;
#[path = "../tests/records.rs"]
mod records;

use i2c_pull_ups::{armed, keep_on_edges, module_json};
use orbe_engine::netlist::{Contact, parse_with};
use orbe_engine::{Input, Session, Setting};
use orbe_model::Time;
use rail_circuits::{Beside, Random};
use serde_json::{Value, json};
use std::time::Instant;

type Warned = Vec<(String, String, u64, f64)>;

#[derive(Clone, PartialEq, Debug)]
struct Found {
    text: String,
    warned: Warned,
    fault: Option<String>,
    screen: Vec<u8>,
    /// At each time read, whether the readings held still, and each net's volts.
    read: Vec<(u64, Vec<(String, f64, bool)>)>,
}

fn sketch(name: &str) -> String {
    format!("../../../../../.scratch/sk/out/{name}/{name}.ino")
}

fn build(board: &str, oled: &str, o_rail: &str, sensor: &str, s_rail: &str, sk: &str) -> (Value, orbe_engine::blob::Blobs) {
    let mut parts = Vec::new();
    let mut wires = Vec::new();
    let mut names = ["m", "n", "o"].into_iter();
    for (kind, rail) in [(oled, o_rail), (sensor, s_rail)] {
        if kind == "-" { continue; }
        for kind in kind.split('+') {
            let (kind, rail) = kind.split_once('@').unwrap_or((kind, rail));
            let n = names.next().unwrap();
            let kind = match kind { "ssd" => "oled-ssd1306-128x64", "sh" => "oled-sh1106-128x64", k => k };
            parts.push(format!(r#""{n}": {{ "type": "{kind}" }}"#));
            wires.push(format!(r#"["b.{rail}", "{n}.VCC"]"#));
            if n != "m" {
                wires.push(format!(r#"["b.GND", "{n}.GND"], ["b.A5", "{n}.SCL"], ["b.A4", "{n}.SDA"]"#));
            }
        }
    }
    module_json(board, &parts.join(", "), &wires.join(", "), &sketch(sk))
}

fn open(json: &Value, blobs: &orbe_engine::blob::Blobs) -> Session {
    let netlist = parse_with(json.to_string().as_bytes(), blobs).unwrap_or_else(|e| panic!("{e:?}"));
    Session::open(netlist).unwrap_or_else(|e| panic!("{e:?}"))
}

fn found(s: &Session, read: Vec<(u64, Vec<(String, f64, bool)>)>) -> Found {
    let (bytes, _) = s.serial_since(Default::default()).unwrap();
    let warned = s.diagnostics().iter().map(|d| serde_json::to_value(d).unwrap()).map(|d| {
        (d["code"].as_str().unwrap().to_string(), d["refs"].to_string(), d["t_ps"].as_u64().unwrap_or(0), d["data"]["over_ps"].as_f64().unwrap_or(0.0))
    }).collect();
    let mut screen = Vec::new();
    for name in ["m", "n", "o"] {
        for at in ["display"] {
            let part = orbe_engine::name::Name::new(&format!("{name}__{at}")).unwrap();
            if let Some(d) = s.display(&part) { screen.extend(d.pixels()); }
        }
    }
    Found { text: bytes.iter().map(|b| char::from(b.byte)).collect(), warned, fault: s.fault().map(|f| format!("{f:?}")), screen, read }
}

fn row(s: &Session) -> Vec<(String, f64)> {
    let p = s.probe().unwrap();
    p.refs().iter().zip(p.values()).map(|(r, v)| (r.to_string(), v.get()))
        .filter(|(r, _)| r.starts_with("#net.") && !r.contains("A4") && !r.contains("A5") && r.matches("__").count() <= 1 && !r.contains("SDA") && !r.contains("SCL") && !r.contains("SDI") && !r.contains("SCK"))
        .collect()
}

fn press(part: &str, at: u64, closed: bool) -> Input {
    Input { part: orbe_engine::name::Name::new(part).unwrap(), at: Time::from_ps(at), setting: Setting::Contact(if closed { Contact::Closed } else { Contact::Open }) }
}

/// Runs to `stop` in the cuts at `cuts`, reading at each, with `presses` made live 2 ms ahead.
fn run(s: &mut Session, stop: u64, cuts: &[u64], presses: &[(u64, bool)]) -> Found {
    let mut read = Vec::new();
    let mut to: Vec<(u64, u8)> = cuts.iter().map(|&c| (c, 0)).collect();
    to.extend(presses.iter().enumerate().map(|(k, &(at, _))| (at - 2_000_000_000, 1 + k as u8)));
    to.sort();
    for (at, what) in to {
        s.advance_to(Time::from_ps(at));
        if s.fault().is_some() { break; }
        if what > 0 {
            let (t, closed) = presses[what as usize - 1];
            let applied = s.apply(&press("live", t, closed)).unwrap();
            assert_eq!(applied.at.as_ps(), t);
            continue;
        }
        let a = row(s);
        s.advance_to(Time::from_ps(at + 1_000_000));
        let b = row(s);
        read.push((at, a.into_iter().zip(b).map(|((r, a), (_, b))| (r, a, (a - b).abs() <= 1e-3 * a.abs().max(0.01))).collect()));
    }
    s.advance_to(Time::from_ps(stop));
    found(s, read)
}

/// How far a warning's time over may be off: 0.01%, as the repo's own tests keep it, or `OVER`.
fn bar() -> f64 {
    std::env::var("OVER").map_or(1e-4, |v| v.parse().unwrap())
}

/// The furthest a warning's start and its time over are off, in ns and as a share.
fn off(f: &Found, e: &Found) -> String {
    let start = f.warned.iter().zip(&e.warned).map(|(a, b)| a.2.abs_diff(b.2)).max().unwrap_or(0);
    let over = f.warned.iter().zip(&e.warned).filter(|(_, b)| b.3 > 0.0).map(|(a, b)| (a.3 / b.3 - 1.0).abs()).fold(0.0, f64::max);
    format!("off {:.1}ns {over:.1e}", start as f64 / 1e3)
}

fn differ(f: &Found, e: &Found) -> Option<String> {
    let mut out = Vec::new();
    if f.text != e.text { out.push(format!("text {:?} / {:?}", f.text, e.text)); }
    if f.fault != e.fault { out.push(format!("fault {:?} / {:?}", f.fault, e.fault)); }
    if f.screen != e.screen { out.push("screen".into()); }
    if f.warned.len() != e.warned.len() || f.warned.iter().zip(&e.warned).any(|(a, b)| (&a.0, &a.1) != (&b.0, &b.1) || a.2.abs_diff(b.2) > 9_000 || (a.3 - b.3).abs() > bar() * b.3.abs()) {
        out.push(format!("warned {:?} / {:?}", f.warned, e.warned));
    }
    let mut worst: Option<(f64, String)> = None;
    for ((at, a), (_, b)) in f.read.iter().zip(&e.read) {
        for ((r, x, still), (_, y, still2)) in a.iter().zip(b) {
            if !still || !still2 { continue; }
            let bar = if y.abs() < 10e-3 { 0.1e-3 } else { 0.01 * y.abs() };
            let off = (x - y).abs() / bar;
            if off > 1.0 && worst.as_ref().is_none_or(|w| off > w.0) { worst = Some((off, format!("{r} {x:.4} for {y:.4} at {at}"))); }
        }
    }
    if let Some((_, w)) = worst { out.push(w); }
    (!out.is_empty()).then(|| out.join("; "))
}

fn stop_at(json: &mut Value, ms: f64) -> u64 {
    let stop = (ms * 1e9) as u64;
    json["analysis"]["transient"]["stop_ps"] = stop.into();
    stop
}

const SKETCHES: [&str; 13] = ["w5", "s45", "s60", "s90", "s20", "s7", "m30", "ms30", "a10", "as40", "f15", "fs50", "w0"];

struct Case { json: Value, blobs: orbe_engine::blob::Blobs, name: String, stop: u64, presses: Vec<(u64, bool)>, cuts: Vec<u64> }

fn case(seed: u64) -> Case {
    let mut r = Random(seed);
    let board = r.one_of(&["nano", "uno", "uno"]);
    let oled = r.one_of(&["ssd", "ssd", "sh", "sh", "-"]);
    let o_rail = r.one_of(&["5V", "5V", "3V3"]);
    let mut sk = r.one_of(&SKETCHES);
    // From 1000 on the circuits lean on what makes a run go back.
    let hard = seed >= 1000;
    if hard && r.below(4) > 0 { sk = r.one_of(&["s45", "s60", "s90", "s20", "s7", "as40", "fs50", "ms30"]); }
    // From 4000 on the sketch reads a capacitor it charges slowly, by the time its pin turns.
    let slow = seed >= 4000;
    if slow { sk = r.one_of(&["rs30", "rs30", "rs12", "r8"]); }
    let sensor = if sk.starts_with('m') { r.one_of(&["gy-bmp280@3V3+gy-521@5V", "gy-bme280@3V3+gy-521@3V3"]) } else { r.one_of(&["gy-bmp280", "gy-bmp280", "gy-bme280"]) };
    if oled == "-" && r.below(2) == 0 { sk = "w0"; }
    let (json, blobs) = build(board, oled, o_rail, sensor, "3V3", sk);
    let mut b = Beside { parts: Vec::new(), from: 70_000_000_000 };
    for _ in 0..r.below(3) {
        match r.below(6) {
            0 => b.pull_ups(&mut r),
            1 => { let ohms = r.value(1e3, 1e5); b.resistor("b__3V3", "GND", ohms); }
            2 => { let f = r.value(1e-7, 1e-5); b.capacitor("b__3V3", f); }
            3 => { let ohms = r.value(200.0, 2e3); b.resistor("b__D9", "led", ohms); b.junction("led", "led", "GND"); }
            _ => b.plain(&mut r),
        }
    }
    if slow {
        let ohms = r.value(1e4, 1e5);
        b.resistor("b__D9", "b__D2", ohms);
        let farads = r.value(0.003, 0.03) / ohms;
        b.capacitor("b__D2", farads);
    }
    if hard {
        match r.below(6) {
            // A pin that pushes into the rail, or takes from it, as the sketch toggles it.
            0 => { let ohms = r.value(300.0, 2e4); b.resistor("b__D9", "b__3V3", ohms); }
            // A load that takes about what the lines and the pull-ups push in.
            1 => { let ohms = r.value(3e3, 3e4); b.resistor("b__3V3", "GND", ohms); }
            2 => { let ohms = r.value(3e3, 1e5); b.resistor("b__5V", "b__3V3", ohms); }
            3 => { let ohms = r.value(4e3, 4e4); for line in ["b__A4", "b__A5"] { b.resistor("b__5V", line, ohms); } }
            _ => {}
        }
    }
    if sk.starts_with('a') { let d = r.value(3e3, 3e4); b.resistor("b__3V3", "b__A0", d); b.resistor("b__A0", "GND", d); }
    let span = if sk == "w0" { 20.0 } else if sk == "s60" || sk == "s90" { 165.0 } else if sk.contains('s') { 115.0 } else { 40.0 };
    let from = 80_000_000_000u64;
    let stop = 66_000_000_000 + (span * 1e9) as u64;
    let mut presses = Vec::new();
    if r.below(3) == 0 {
        // A load the user joins to the rail, or a button on a free pin.
        let rest = json!({ "on_resistance": {"value":0.1,"unit":"ohm"}, "off_resistance": {"value":1e9,"unit":"ohm"}, "initial": "open", "bounce": null, "events": [] });
        let load = r.below(2) == 0;
        if load { let ohms = r.value(500.0, 2e4); b.resistor("b__3V3", "loaded", ohms); }
        b.add("switch", json!({ "a": if load { "loaded" } else if slow { "b__D7" } else { "b__D2" }, "b": "GND" }), rest);
        b.parts.last_mut().unwrap()["name"] = "live".into();
        let at = from + (r.share() * (stop - from) as f64 * 0.7) as u64;
        presses.push((at, true));
        let up = at + 3_000_000_000 + r.below(20_000_000) as u64 * 1000;
        if up + 1_000_000_000 < stop { presses.push((up, false)); }
    }
    let mut json = json;
    for part in &b.parts {
        for net in part["pins"].as_object().unwrap().values() {
            let nets = json["nets"].as_array_mut().unwrap();
            if !nets.contains(net) { nets.push(net.clone()); }
        }
    }
    let beside: Vec<String> = b.parts.iter().map(|p| format!("{} {} {}", p["kind"], p["pins"], p.get("resistance").or(p.get("capacitance")).map_or(String::new(), |v| v["value"].to_string()))).collect();
    json["parts"].as_array_mut().unwrap().extend(b.parts);
    json["analysis"]["transient"]["stop_ps"] = stop.into();
    let mut cuts: Vec<u64> = (0..24).map(|_| 67_000_000_000 + (r.share() * (stop - 68_000_000_000) as f64) as u64).collect();
    cuts.sort();
    cuts.dedup_by(|b, a| *b < *a + 1_100_000);
    let name = format!("{board} {oled}@{o_rail} {sensor}@3V3 {sk} [{}] presses {presses:?}", beside.join(", "));
    Case { json, blobs, name, stop, presses, cuts }
}

/// On the edges as [`keep_on_edges`] has it, by resistors that change as little.
fn nudge(json: &mut Value, phase: u64) {
    keep_on_edges(json, ["b__A4", "b__A5"]);
    let parts = json["parts"].as_array_mut().unwrap();
    let n = parts.len();
    for p in &mut parts[n - 2..] { p["resistance"]["value"] = 0.9e13.into(); }
    // A contact on a net of its own, whose moves only add steps.
    let events: Vec<Value> = (0..400u64).map(|k| json!({ "t_ps": 66_500_000_000 + phase * 97_000_000 + k * (401_000_123 + phase * 7_000_000), "state": if k % 2 == 0 { "closed" } else { "open" } })).collect();
    parts.push(json!({ "name": "apart", "kind": "switch", "pins": { "a": "apart_net", "b": "GND" }, "on_resistance": {"value":0.1,"unit":"ohm"}, "off_resistance": {"value":1e9,"unit":"ohm"}, "initial": "open", "bounce": null, "events": events }));
    parts.push(json!({ "name": "apart_r", "kind": "resistor", "pins": { "a": "apart_net", "b": "GND" }, "resistance": {"value":1e4,"unit":"ohm"}, "ratings": { "power": null } }));
    json["nets"].as_array_mut().unwrap().push("apart_net".into());
}

fn one(seed: u64) -> (String, bool) {
    let c = case(seed);
    let net = parse_with(c.json.to_string().as_bytes(), &c.blobs).unwrap_or_else(|e| panic!("{e:?}"));
    if !armed(&net) { return (format!("{seed} on edges anyway"), false); }
    let mut s = Session::open(net).unwrap();
    let waits = s.waits_for_rails();
    if !waits && seed >= 1000 { return (format!("{seed} main's own whole bytes"), false); }
    let t = Instant::now();
    let fast = run(&mut s, c.stop, &c.cuts, &c.presses);
    let took = t.elapsed().as_secs_f64();
    let redone = s.redone();
    // Whole, then on a copy that ran on and was dropped.
    let mut cuts = Vec::new();
    let mut whole = open(&c.json, &c.blobs);
    let mut w = run(&mut whole, c.stop, &[], &c.presses);
    w.read = fast.read.clone();
    if w != fast { cuts.push(format!("CUT: {:?}", differ(&w, &fast).unwrap_or("small".into()))); }
    if c.presses.is_empty() {
        let mut first = open(&c.json, &c.blobs);
        first.advance_to(Time::from_ps(c.cuts[c.cuts.len() / 2]));
        let mut kept = first.clone();
        first.advance_to(Time::from_ps(c.stop));
        let mut back = run(&mut kept, c.stop, &[], &[]);
        back.read = fast.read.clone();
        if back != fast { cuts.push(format!("BACK: {:?}", differ(&back, &fast))); }
    }
    let without = {
        let mut s = open(&c.json, &c.blobs);
        s.never_redo();
        run(&mut s, c.stop, &c.cuts, &c.presses)
    };
    let mut e = c.json.clone();
    keep_on_edges(&mut e, ["b__A4", "b__A5"]);
    let mut es = open(&e, &c.blobs);
    let t = Instant::now();
    let edges = run(&mut es, c.stop, &c.cuts, &c.presses);
    let etook = t.elapsed().as_secs_f64();
    let miss = differ(&fast, &edges);
    let old = differ(&without, &edges);
    let noise = miss.as_ref().map(|_| {
        let others: Vec<Found> = std::thread::scope(|scope| {
            let runs: Vec<_> = (0..3).map(|phase| {
                let (c, mut e) = (&c, c.json.clone());
                nudge(&mut e, phase);
                scope.spawn(move || run(&mut open(&e, &c.blobs), c.stop, &c.cuts, &c.presses))
            }).collect();
            runs.into_iter().map(|run| run.join().unwrap()).collect()
        });
        let most = |of: fn(&(String, String, u64, f64), &(String, String, u64, f64)) -> f64| {
            others.iter().flat_map(|o| o.warned.iter().zip(&edges.warned)).map(|(a, b)| of(a, b)).fold(0.0, f64::max)
        };
        let (start, over) = (most(|a, b| a.2.abs_diff(b.2) as f64), most(|a, b| (a.3 - b.3).abs()));
        ((start, over), format!(" NOISE of the edges start {:.1}ns over {:.3}us", start / 1e3, over / 1e6))
    });
    let bad = miss.is_some() || !cuts.is_empty();
    // Only starts are off, and the edges' own move by as much when an unrelated contact adds steps.
    let only_noise = cuts.is_empty() && noise.as_ref().is_some_and(|(n, _)| {
        let mut f = fast.clone();
        f.warned.iter_mut().zip(&edges.warned).for_each(|(a, b)| {
            if a.2.abs_diff(b.2) as f64 <= 3.0 * n.0 { a.2 = b.2; }
            // Each time the rail was let go may come out another way.
            if (a.3 - b.3).abs() <= 3.0 * n.1 * redone[0].max(1) as f64 { a.3 = b.3; }
        });
        differ(&f, &edges).is_none()
    });
    let noise = noise.map(|(_, text)| text);
    (format!("{seed} {} waits={waits} warns={} {} redo={:?} {took:.2}s edges {etook:.2}s {}{} without:{} | {}", if only_noise { "noise" } else if bad { "MISS" } else { "same" }, edges.warned.iter().filter(|w| w.0 == "rating.voltage").count(), off(&fast, &edges), redone,
        miss.unwrap_or_default() + &noise.unwrap_or_default(), cuts.join(" "), if old.is_some() { "differs" } else { "same" }, c.name), bad)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a[0].as_str() {
        "time" => {
            let (mut json, blobs) = build(&a[1], &a[2], &a[3], &a[4], &a[5], &a[6]);
            let from: f64 = a[7].parse().unwrap();
            let to: f64 = a[8].parse().unwrap();
            stop_at(&mut json, to + 1.0);
            let mode = a.get(9).map_or("", |m| m);
            if mode == "edges" { keep_on_edges(&mut json, ["b__A4", "b__A5"]); }
            let is = armed(&parse_with(json.to_string().as_bytes(), &blobs).unwrap());
            let mut s = open(&json, &blobs);
            if mode == "noredo" { s.never_redo(); }
            s.advance_to(Time::from_ps((from * 1e9) as u64));
            let t = Instant::now();
            let limit: f64 = std::env::var("LIMIT").map_or(1e9, |l| l.parse().unwrap());
            let mut at = from;
            while at < to && t.elapsed().as_secs_f64() < limit { at = (at + 1.0).min(to); s.advance_to(Time::from_ps((at * 1e9) as u64)); }
            let took = t.elapsed().as_secs_f64();
            let v = row(&s).into_iter().find(|(r, _)| r == "#net.b__3V3").map_or(0.0, |v| v.1);
            let warns = found(&s, vec![]).warned.iter().map(|w| w.0.clone()).collect::<Vec<_>>();
            println!("{} armed={is} {:.1} ms in {took:.2} s = {:.4}x, redo {:?}, 3V3 {v:.3}, warns {warns:?}", a[1..].join(" "), at - from, (at - from) / 1000.0 / took, s.redone());
        }
        "rand" => {
            let from: u64 = a[1].parse().unwrap();
            let n: u64 = a[2].parse().unwrap();
            let secs: f64 = a.get(3).map_or(1e9, |s| s.parse().unwrap());
            let next = std::sync::atomic::AtomicU64::new(from);
            let t = Instant::now();
            std::thread::scope(|scope| {
                for _ in 0..std::env::var("JOBS").map_or(4, |j| j.parse().unwrap()) {
                    scope.spawn(|| loop {
                        let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if seed >= from + n || t.elapsed().as_secs_f64() > secs { break; }
                        println!("{}", std::panic::catch_unwind(|| one(seed)).map_or_else(|_| format!("{seed} MISS panicked"), |r| r.0));
                    });
                }
            });
            eprintln!("next {}", next.load(std::sync::atomic::Ordering::Relaxed));
        }
        // Where a circuit's run first leaves its edges: `trace seed step_us from_ms to_ms`.
        "trace" => {
            let c = case(a[1].parse().unwrap());
            println!("{}", c.name);
            let step = (a[2].parse::<f64>().unwrap() * 1e6) as u64;
            let [from, to] = [&a[3], &a[4]].map(|v| (v.parse::<f64>().unwrap() * 1e9) as u64);
            let mut e = c.json.clone();
            keep_on_edges(&mut e, ["b__A4", "b__A5"]);
            // The edges against themselves, with another resistor that changes nothing.
            let mut other = c.json.clone();
            if std::env::var("NOISE").is_ok() { nudge(&mut other, 0); }
            let (mut f, mut e) = (open(&other, &c.blobs), open(&e, &c.blobs));
            let mut was: std::collections::BTreeMap<String, f64> = Default::default();
            let mut redone = [0; 3];
            let mut at = from;
            while at <= to {
                f.advance_to(Time::from_ps(at));
                e.advance_to(Time::from_ps(at));
                let (x, y) = (found(&f, vec![]), found(&e, vec![]));
                if at == from && std::env::var("NETS").as_deref() == Ok("list") { for r in f.probe().unwrap().refs() { print!("{r} "); } println!(); return; }
                if std::env::var("RAW").is_ok() {
                    let v = |s: &Session| { let p = s.probe().unwrap(); std::env::var("NETS").unwrap_or_default().split(',').filter_map(|n| p.refs().iter().position(|r| r.to_string() == n).map(|k| p.values()[k].get())).collect::<Vec<_>>() };
                    println!("{:.4} fast {:?} {:.3?} edges {:?} {:.3?} next {:?} {:?}", at as f64 / 1e9, x.warned.last().map(|w| w.3 / 1e6), v(&f), y.warned.last().map(|w| w.3 / 1e6), v(&e), f.next_at().map(|t| t.as_ps() / 1000), e.next_at().map(|t| t.as_ps() / 1000));
                }
                if f.redone()[0] != redone[0] { redone = f.redone(); println!("{:.3} ms redo {redone:?}", at as f64 / 1e9); }
                for (p, q) in x.warned.iter().zip(&y.warned) {
                    let key = format!("{} {}", p.0, p.1);
                    let now = p.3 - q.3;
                    if (now - was.get(&key).copied().unwrap_or(0.0)).abs() > 3e5 { println!("{:.3} ms {key} start {} over off by {:.3} us", at as f64 / 1e9, p.2 as i64 - q.2 as i64, now / 1e6); was.insert(key, now); }
                }
                if a.len() > 5 {
                    let (p, q) = (f.probe().unwrap(), e.probe().unwrap());
                    let mut line = String::new();
                    for (r, v) in p.refs().iter().zip(p.values()) {
                        let r = r.to_string();
                        if !r.starts_with("#net.") { continue; }
                        if let Some(k) = q.refs().iter().position(|o| o.to_string() == r) {
                            let w = q.values()[k].get();
                            if (v.get() - w).abs() > a[5].parse::<f64>().unwrap() { line += &format!(" {} {:.4}{:+.3}uV", &r[5..], w, (v.get() - w) * 1e6); }
                        }
                    }
                    if !line.is_empty() { println!("{:.3} ms{line}", at as f64 / 1e9); }
                }
                at += step;
            }
        }
        "pace" => {
            let mut c = case(a[1].parse().unwrap());
            println!("{}", c.name);
            if a[2] == "edges" { keep_on_edges(&mut c.json, ["b__A4", "b__A5"]); }
            let mut s = open(&c.json, &c.blobs);
            if a[2] == "noredo" { s.never_redo(); }
            let t = Instant::now();
            let mut at = 66.0;
            let mut last = 0.0;
            while at * 1e9 < c.stop as f64 && t.elapsed().as_secs_f64() < 25.0 {
                at += 0.5;
                s.advance_to(Time::from_ps((at * 1e9) as u64));
                let now = t.elapsed().as_secs_f64();
                if now - last > 1.0 { println!("{at} ms {now:.1}s redo {:?}", s.redone()); last = now; }
            }
            println!("end {at} ms {:.1}s redo {:?}", t.elapsed().as_secs_f64(), s.redone());
        }
        // Each warning's start and time over: fast, edges, then edges with one harmless change each.
        "nudges" => {
            let c = case(a[1].parse().unwrap());
            println!("{}", c.name);
            let mut kinds: Vec<(String, Value)> = vec![("fast".into(), c.json.clone())];
            let mut e = c.json.clone();
            keep_on_edges(&mut e, ["b__A4", "b__A5"]);
            kinds.push(("edges".into(), e.clone()));
            let mut ohms = e.clone();
            let parts = ohms["parts"].as_array_mut().unwrap();
            let n = parts.len();
            for p in &mut parts[n - 2..] { p["resistance"]["value"] = 0.9e13.into(); }
            kinds.push(("edges, 0.9e13".into(), ohms));
            for phase in 0..3 {
                let mut j = c.json.clone();
                nudge(&mut j, phase);
                let parts = j["parts"].as_array_mut().unwrap();
                let n = parts.len();
                let was = e["parts"].as_array().unwrap();
                for k in 1..3 { parts[n - 2 - k]["resistance"] = was[was.len() - k]["resistance"].clone(); }
                kinds.push((format!("edges, contact {phase}"), j));
            }
            let runs: Vec<_> = std::thread::scope(|scope| {
                let all: Vec<_> = kinds.iter().map(|(_, j)| { let c = &c; scope.spawn(move || run(&mut open(j, &c.blobs), c.stop, &c.cuts, &c.presses)) }).collect();
                all.into_iter().map(|r| r.join().unwrap()).collect()
            });
            for ((name, _), r) in kinds.iter().zip(&runs) {
                print!("{name:18}");
                for (w, o) in r.warned.iter().zip(&runs[1].warned) { print!(" {} {:.6}ms {:+.1}ns over {:+.3}us |", w.1, o.2 as f64 / 1e9, (w.2 as f64 - o.2 as f64) / 1e3, (w.3 - o.3) / 1e6); }
                println!();
            }
        }
        "block" => {
            let path = common::repo().join(format!("blocks/{}/scene.jsonc", a[1]));
            let read = orbe_scene::read(&orbe_scene::Files::over_disk([] as [(&std::path::Path, _); 0]), &path).unwrap_or_else(|e| panic!("{e:#?}"));
            let ms: f64 = a[2].parse().unwrap();
            let mut json: Value = serde_json::from_str(&read.json).unwrap();
            stop_at(&mut json, ms);
            let mut s = open(&json, &read.blobs);
            let t = Instant::now();
            s.advance_to(Time::from_ps((ms * 1e9) as u64));
            let took = t.elapsed().as_secs_f64();
            println!("block {} {ms} ms in {took:.3} s = {:.4}x waits {}", a[1], ms / 1000.0 / took, s.waits_for_rails());
        }
        "one" => println!("{}", one(a[1].parse().unwrap()).0),
        _ => panic!("time or rand"),
    }
}
