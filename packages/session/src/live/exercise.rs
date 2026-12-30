//! What a test can drive on the open scene and what it can read there, with what its lines
//! drove and read so far. The verdict is clean once every output was read.

use std::collections::{BTreeMap, BTreeSet};

use orbe_engine::name::{Quantity, Ref as EngineRef};
use orbe_scene::{EnginePart, MapPart, RefMap};

use super::bound::Bound;
use super::{Open, board, engine_name, relay_engine};
use crate::command::Command;
use crate::digit;
use crate::reply::Code;
use crate::target::{Ref, TOUCH_KINDS, screen_engines, text_reading};

/// Something in the scene that lights, shows, moves, sounds or switches.
pub(super) struct Output {
    /// Its scene name, as a condition reads it, such as `led1`, `rgb.green` or `ring.px3`.
    name: String,
    engine: String,
    kind: Role,
    /// It sits on a catalog board, with the generation of its frame memory at the open when it
    /// is a screen. It counts once the sketch wrote to it, since a build may leave it unused.
    board: Option<Option<u64>>,
    /// The id of the module or board it is an LED on, when the scene or a part names that one
    /// by id.
    light_of: Option<String>,
}

/// Something a test drives, by its shortest scene name and what it moves.
pub(super) struct Driven {
    name: String,
    key: String,
}

/// What the lines drove and read on this scene.
#[derive(Default)]
pub(super) struct Exercised {
    driven: BTreeSet<String>,
    /// The engine part of each output read.
    read: BTreeSet<String>,
}

/// What a part of an engine kind is to a person who built it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// It lights with its current.
    Light,
    /// Addressable LEDs, each with a colour.
    Color,
    /// A glass with pixels.
    Screen,
    /// A character LCD.
    Text,
    /// A shaft that turns to an angle.
    Angle,
    /// A shaft that spins.
    Speed,
    /// A part whose reading is a frequency, whatever it is made of.
    Sound,
    /// A contact it closes.
    Contact,
    /// The files on an SD card.
    Files,
    /// It shows nothing itself: a person moves it, or only other parts see what it does.
    Quiet,
}

/// The [`Role`] of engine kind `kind`. `None` for a kind this list does not name, which its own
/// test refuses.
pub(super) fn role(kind: &str) -> Option<Role> {
    Some(match kind {
        "led" => Role::Light,
        "ws2812" => Role::Color,
        "ssd1306" | "sh1106" | "st7789" | "ili9341" | "gc9a01" | "st77916" | "max7219" => {
            Role::Screen
        }
        "hd44780" | "hd44780_i2c" => Role::Text,
        "sg90" => Role::Angle,
        "dc_motor" => Role::Speed,
        "relay" => Role::Contact,
        "sd_card" => Role::Files,
        "resistor" | "capacitor" | "inductor" | "diode" | "zener" | "npn" | "pnp" | "nmos"
        | "pmos" | "switch" | "changeover_switch" | "potentiometer" | "voltage_source"
        | "current_source" | "linear_regulator" | "op_amp" | "analog_temp_sensor" | "ne555"
        | "atmega328p" | "esp32" | "esp32s3" | "hc595" | "ahct125" | "cst816" | "cst9217"
        | "dht22" | "ds18b20" | "hc_sr04" | "hc_sr501" | "bmp280" | "bme280" | "mpu6050"
        | "qmi8658" | "axp2101" | "ds3231" | "hx711" | "ir_receiver" | "ir_remote"
        | "load_cell" | "neo6m"
        | "quadrature_encoder" | "detent_knob" | "h_bridge" | "spi_replay" | "pulses_replay"
        | "test_live" => Role::Quiet,
        _ => return None,
    })
}

/// `path` and each part around it, the innermost first.
fn around(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(path), |path| path.rsplit_once('.').map(|(up, _)| up))
}

/// Whether the LED at `path` only lights a glass from behind: a part around it states a
/// `backlight`, or its own file gives it no light to read and it sits beside a screen.
fn backlight(refs: &RefMap, path: &str) -> bool {
    around(path).any(|up| (refs.parts[up].readings.values()).any(|r| r.of == "backlight"))
        || (!refs.parts[path].readings.contains_key("lit")
            && around(path)
                .skip(1)
                .any(|up| !screen_engines(refs, up).is_empty()))
}

/// How many engine pins sit on each net.
fn on_net(refs: &RefMap) -> BTreeMap<&str, usize> {
    // A part lists its own engine parts and those of the parts inside it, so each counts once,
    // by its name.
    let bodies: BTreeMap<&str, &EnginePart> = (refs.parts.values())
        .flat_map(|part| &part.engine)
        .map(|body| (body.name.as_str(), body))
        .collect();
    let mut on_net = BTreeMap::new();
    for net in bodies.values().flat_map(|body| body.pins.values()) {
        *on_net.entry(net.as_str()).or_default() += 1;
    }
    on_net
}

/// The engine name of each LED with a pin nothing else is on, which no current can pass.
pub(super) fn open_leds(refs: &RefMap) -> BTreeSet<&str> {
    let on_net = on_net(refs);
    (refs.parts.values())
        .flat_map(|part| &part.engine)
        .filter(|body| body.kind == "led")
        .filter(|body| body.pins.values().any(|net| on_net[net.as_str()] == 1))
        .map(|body| body.name.as_str())
        .collect()
}

/// Whether the lamp `body` of `part`, which holds several, has a pin nothing else is on while
/// another lamp of it is wired, such as the decimal point a build leaves open.
fn left_open(part: &MapPart, body: &EnginePart, on_net: &BTreeMap<&str, usize>) -> bool {
    let open = |lamp: &EnginePart| lamp.pins.values().any(|net| on_net[net.as_str()] == 1);
    let mut lamps = part.engine.iter().filter(|e| e.kind == "led");
    open(body) && lamps.any(|lamp| !open(lamp))
}

/// The name a condition reads the output at `path` by. A module that hands on its contact, its
/// text or its one screen gives its own.
fn read_name(refs: &RefMap, path: &str, engine: &str, kind: Role) -> String {
    let hands_on = |up: &&str| match kind {
        Role::Contact => {
            refs.parts[*up].readings.values().any(|r| r.of == "contact")
                && relay_engine(refs, up).as_deref() == Some(engine)
        }
        Role::Text => text_reading(&refs.parts[*up]).is_some(),
        Role::Screen => !board(refs, up) && screen_engines(refs, up).len() == 1,
        _ => false,
    };
    let name = around(path).filter(hands_on).last().unwrap_or(path);
    name.to_string()
}

impl Open {
    /// Each output of the scene, in the order of its parts. An LED on a board or a module named
    /// by id keeps that id, since on a catalog one it shows its state and is no output.
    pub(super) fn find_outputs(&self) -> Vec<Output> {
        let refs = &self.refs;
        let on_net = on_net(refs);
        let mut outputs = Vec::new();
        for top in &refs.top {
            let on_board = board(refs, top) && !refs.parts[top].own;
            let inside = format!("{top}.");
            for (path, part) in
                (refs.parts.iter()).filter(|(path, _)| *path == top || path.starts_with(&inside))
            {
                for body in &part.engine {
                    let sounds = part.readings.values().any(|r| r.of == "hz");
                    let kind = match role(&body.kind) {
                        Some(Role::Quiet) if sounds => Role::Sound,
                        Some(Role::Quiet) | None => continue,
                        Some(kind) => kind,
                    };
                    // The parent of several lamps lists each, and each is also a part of its own.
                    let named_inside = part.children.iter().any(|child| {
                        refs.parts[&format!("{path}.{child}")]
                            .engine
                            .iter()
                            .any(|e| e.name == body.name)
                    });
                    let mut light_of = None;
                    if kind == Role::Light {
                        let several = around(path)
                            .nth(1)
                            .map(|up| &refs.parts[up])
                            .filter(|up| up.engine.iter().any(|e| e.name == body.name));
                        if named_inside
                            || backlight(refs, path)
                            || several.is_some_and(|up| left_open(up, body, &on_net))
                        {
                            continue;
                        }
                        // The lamps of a display or an RGB LED are what that part is for,
                        // unless a board holds it.
                        light_of = (around(path).nth(1).filter(|_| several.is_none()))
                            .map(|up| &refs.parts[up])
                            .filter(|module| !module.own)
                            .or_else(|| on_board.then(|| &refs.parts[top]))
                            .map(|module| module.ty.clone());
                    }
                    outputs.push(Output {
                        name: read_name(refs, path, &body.name, kind),
                        engine: body.name.clone(),
                        kind,
                        board: (on_board && kind != Role::Light)
                            .then(|| self.generation(kind, &body.name)),
                        light_of,
                    });
                }
            }
        }
        outputs
    }

    /// The generation of `engine`'s frame memory, when it is a screen that counts them.
    fn generation(&self, kind: Role, engine: &str) -> Option<u64> {
        matches!(kind, Role::Screen | Role::Text)
            .then(|| self.engine.display(&engine_name(engine))?.generation())
            .flatten()
    }

    /// Whether the sketch wrote to the screen or the LED chain `output` since the open.
    fn written(&self, output: &Output, at_open: Option<u64>) -> bool {
        match output.kind {
            Role::Color => (self.engine.leds(&engine_name(&output.engine)))
                .is_some_and(|leds| leds.latched().is_some()),
            Role::Screen | Role::Text => match self.generation(output.kind, &output.engine) {
                Some(now) => at_open != Some(now),
                None => self.screen(&output.engine).lit > 0,
            },
            Role::Files => {
                (self.engine.card(&engine_name(&output.engine))).is_some_and(|card| card.written())
            }
            _ => true,
        }
    }

    /// Each output that counts now, each LED on a module or a board named by id with that id,
    /// and those among both the lines read.
    pub(super) fn outputs(&self) -> (Vec<String>, BTreeMap<String, String>, Vec<String>) {
        let (mut names, mut read) = (Vec::new(), BTreeSet::new());
        let mut lights = BTreeMap::new();
        let mut unread = BTreeSet::new();
        for output in &self.outputs {
            if (output.board).is_some_and(|at_open| !self.written(output, at_open)) {
                continue;
            }
            if let Some(module) = &output.light_of {
                lights.insert(output.name.clone(), module.clone());
            } else if !names.contains(&output.name) {
                names.push(output.name.clone());
            }
            let was_read = self.exercised.read.contains(&output.engine);
            if was_read { &mut read } else { &mut unread }.insert(output.name.clone());
        }
        let read = read.difference(&unread).cloned().collect();
        (names, lights, read)
    }

    /// Each switch and touch controller among the scene's own parts, each live param, and
    /// each world quantity the scene declares, by the name a test drives it with. A param a
    /// module hands on counts once, by the module's name for it.
    pub(super) fn find_inputs(&self) -> Vec<Driven> {
        let mut found: Vec<Driven> = Vec::new();
        for top in &self.refs.top {
            if let [e] = self.refs.parts[top].engine.as_slice()
                && ((e.kind == "switch" && !self.refs.parts[top].params.values().any(|p| p.live))
                    || TOUCH_KINDS.contains(&e.kind.as_str())
                    || e.kind == "ir_remote")
            {
                found.push(Driven {
                    name: top.clone(),
                    key: e.name.clone(),
                });
            }
        }
        for (path, part) in &self.refs.parts {
            if board(&self.refs, path.split('.').next().unwrap_or(path)) {
                continue;
            }
            for (name, param) in part.params.iter().filter(|(_, param)| param.live) {
                let name = format!("{path}.{name}");
                found.push(Driven {
                    key: match (&param.engine, &param.field) {
                        (Some(engine), Some(field)) => param_key(engine, field),
                        _ => name.clone(),
                    },
                    name,
                });
            }
        }
        for (quantity, _) in self.engine.world().declared() {
            let name = format!("world.{}", quantity.name());
            found.push(Driven {
                key: name.clone(),
                name,
            });
        }
        let depth = |input: &Driven| input.name.matches('.').count();
        let mut shortest: BTreeMap<String, usize> = BTreeMap::new();
        for input in &found {
            let least = shortest.entry(input.key.clone()).or_insert(usize::MAX);
            *least = depth(input).min(*least);
        }
        found.retain(|input| shortest[&input.key] == depth(input));
        found
    }

    /// Each input a test can drive, and those among them the lines drove.
    pub(super) fn inputs(&self) -> (Vec<String>, Vec<String>) {
        let names = |inputs: &mut dyn Iterator<Item = &Driven>| -> Vec<String> {
            inputs.map(|input| input.name.clone()).collect()
        };
        (
            names(&mut self.inputs.iter()),
            names(&mut (self.inputs.iter()).filter(|i| self.exercised.driven.contains(&i.key))),
        )
    }

    /// Each input `lines` would drive, but for a line past a `close` or another scene's `open`.
    pub(super) fn aimed<'a>(&self, lines: impl Iterator<Item = &'a Command>) -> Vec<String> {
        let mut here = true;
        let mut keys = BTreeSet::new();
        for line in lines {
            let key = match line {
                Command::Open(scene) => {
                    here = scene.display().to_string() == self.scene;
                    None
                }
                Command::Close => {
                    here = false;
                    None
                }
                Command::Press(r) | Command::Release(r) => self.moved_by(r),
                Command::Touch(touch) => self.moved_by(&touch.target),
                Command::SetParam(set) => (self
                    .live_param(&self.card_moved(set).target, Code::NotSettable)
                    .ok())
                .and_then(|(_, engine, spec)| Some(param_key(&engine, &spec.field?))),
                Command::Set(set) => Some(format!("world.{}", set.quantity.name())),
                _ => None,
            };
            keys.extend(key.filter(|_| here));
        }
        let aimed = self.inputs.iter().filter(|i| keys.contains(&i.key));
        aimed.map(|input| input.name.clone()).collect()
    }

    /// The switch or touch controller a `press` or a `release` of `r` moves.
    fn moved_by(&self, r: &Ref) -> Option<String> {
        if let Some((_, engine)) = self.touch_part(r) {
            return Some(engine);
        }
        let (_, _, input) = self.contact_input(r, true, self.engine.now()).ok()?;
        Some(input.part.as_str().to_string())
    }

    /// Notes that a line moved the switch or touch controller `engine`.
    pub(super) fn note_moved(&mut self, engine: &str) {
        self.exercised.driven.insert(engine.to_string());
    }

    /// Notes that a line set live input `field` of `engine`.
    pub(super) fn note_set(&mut self, engine: &str, field: &str) {
        self.exercised.driven.insert(param_key(engine, field));
    }

    /// Notes that a line set world quantity `name`.
    pub(super) fn note_world(&mut self, name: &str) {
        self.exercised.driven.insert(format!("world.{name}"));
    }

    /// Notes what a line that waits for or checks `bound` reads. A pin's voltage says nothing
    /// of what the part does, and neither does the voltage across one.
    pub(super) fn note_read(&mut self, bound: &Bound) {
        let named = |column: &EngineRef| match column {
            EngineRef::Quantity(engine, _) => vec![engine.as_str().to_string()],
            _ => Vec::new(),
        };
        let engines: Vec<String> = match bound {
            Bound::Light { index, .. } | Bound::Brightness { index, .. } => {
                named(&self.light.lamps()[*index].column)
            }
            Bound::Dark { lamps } => (lamps.iter())
                .flat_map(|&index| named(&self.light.lamps()[index].column))
                .collect(),
            Bound::MatrixBrightness { path, .. } => self.ordered_screen_engines(path),
            Bound::Hertz { index, .. } => named(self.tone.column(*index)),
            Bound::Contact { label, .. } => relay_engine(&self.refs, label).into_iter().collect(),
            Bound::Compare { column, .. } => match column {
                // An LED lights with its current, and a motor turns at its speed. The current
                // of any other output says nothing of what it shows.
                EngineRef::Quantity(engine, quantity) => (self.outputs.iter())
                    .filter(|output| output.engine == engine.as_str())
                    .filter(|output| {
                        matches!(
                            (output.kind, quantity),
                            (Role::Light, Quantity::I) | (Role::Speed, Quantity::Rpm)
                        )
                    })
                    .map(|output| output.engine.clone())
                    .collect(),
                _ => Vec::new(),
            },
            Bound::Angle { engine, .. }
            | Bound::Color { engine, .. }
            | Bound::CardFile { engine, .. }
            | Bound::TextContains { engine, .. }
            | Bound::TextLine { engine, .. }
            | Bound::TextBlank { engine, .. } => vec![engine.clone()],
            Bound::ScreenLit { engines, .. }
            | Bound::Shows { engines, .. }
            | Bound::ShowsColour { engines, .. }
            | Bound::ShowsOneOf { engines, .. }
            | Bound::Pixel { engines, .. } => engines.clone(),
            Bound::Digit { path, .. } => (digit::LETTERS.into_iter())
                .filter_map(|letter| {
                    let segment = format!("{path}.{}", digit::segment(letter));
                    Some(self.refs.parts.get(&segment)?.engine.first()?.name.clone())
                })
                .collect(),
            Bound::Level { .. }
            | Bound::Backlight { .. }
            | Bound::SerialContains { .. }
            | Bound::SerialLacks { .. }
            | Bound::Warning { .. }
            | Bound::NoDiagnostics
            | Bound::Wifi { .. }
            | Bound::WifiIp { .. }
            | Bound::NetworkContains(_)
            | Bound::NetworkLacks(_)
            | Bound::HttpCount(..)
            | Bound::HttpBodyContains(_)
            | Bound::Mqtt { .. } => return,
        };
        self.exercised.read.extend(engines);
    }
}

fn param_key(engine: &str, field: &str) -> String {
    format!("{engine}/{field}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new engine kind has to say whether it lights, shows, moves, sounds or switches.
    #[test]
    fn every_engine_kind_has_a_role() {
        let unnamed: Vec<&str> = orbe_engine::netlist::engine_kinds()
            .iter()
            .map(|(kind, _, _)| *kind)
            .filter(|kind| role(kind).is_none())
            .collect();
        assert_eq!(unnamed, Vec::<&str>::new());
    }
}
