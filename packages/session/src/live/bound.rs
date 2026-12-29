//! The one condition grammar bound to an open scene: what each condition reads, and
//! whether it holds now.

use std::fmt::Write;
use std::io;
use std::path::Path;

use orbe_engine::diagnostic::Group;
use orbe_engine::display::widen;
use orbe_engine::name::Ref as EngineRef;
use orbe_scene::Text;

use super::{Open, Outcome, engine_name, fail, failed, quantity, read_probe, t, unit_of};
use crate::condition::{Condition, Op, Rgb, State as Want, Unit};
use crate::reply::{
    Check, Code, Data, Diagnostic, Error, Level, Light, Reading, current_beside,
    current_beside_all, number_beside,
};
use crate::target::{
    Ref, Target, lcd_engine, one_engine, rgb_reading, screen_reading, text_reading,
};

pub(super) mod shows;

/// What a condition reads, resolved against the open scene.
pub(super) enum Bound {
    Light {
        part: String,
        index: usize,
        want: Light,
    },
    /// `@rgb off` on a light with an LED per colour: each lamp in `lamps` is off.
    Dark {
        lamps: Vec<usize>,
    },
    /// `@relay closed` or `@relay open`.
    Contact {
        label: String,
        signal: usize,
        closed: bool,
    },
    /// `@led1.brightness > 2mA`, the average forward current.
    Brightness {
        label: String,
        index: usize,
        op: Op,
        value: f64,
    },
    /// `@matrix.brightness > 2mA`, the average lit-dot current of a MAX7219 matrix.
    MatrixBrightness {
        label: String,
        path: String,
        op: Op,
        value: f64,
    },
    /// `@bz.hz > 400Hz`, the frequency across a part whose reading is `"of": "hz"`.
    Hertz {
        label: String,
        index: usize,
        op: Op,
        value: f64,
    },
    Level {
        pin: String,
        signal: usize,
        want: Level,
    },
    Compare {
        label: String,
        column: EngineRef,
        op: Op,
        value: f64,
        unit: Unit,
    },
    /// `@servo.angle > 60deg`, the shaft angle in degrees.
    Angle {
        label: String,
        engine: String,
        op: Op,
        value: f64,
    },
    /// `@pixel rgb(255,0,0)`, every LED of the part's chain.
    Color {
        label: String,
        engine: String,
        want: Rgb,
    },
    /// `@oled.display.screen lit` or `off`: whether any pixel of the glass is lit.
    ScreenLit {
        label: String,
        engines: Vec<String>,
        want: bool,
    },
    /// `@oled.display.screen shows <file>`: each row of the glass, as the file writes it.
    Shows {
        label: String,
        engines: Vec<String>,
        file: String,
        rows: Vec<String>,
    },
    /// `@lcd.display.screen shows <file>.rgb565`: each pixel of the glass, as RGB565.
    ShowsColour {
        label: String,
        engines: Vec<String>,
        file: String,
        pixels: Vec<u16>,
    },
    /// `@oled.display.screen shows one of <file> <file>`, each file that is there.
    ShowsOneOf {
        engines: Vec<String>,
        files: Vec<Bound>,
    },
    /// `@lcd.display.screen pixel 30 30 rgb(255,0,0)`.
    Pixel {
        label: String,
        engines: Vec<String>,
        x: u16,
        y: u16,
        want: Rgb,
    },
    /// `@lcd.text contains "Hello"`.
    TextContains {
        label: String,
        engine: String,
        needle: String,
    },
    /// `@sd.card file log.csv contains "3,9"`.
    CardFile {
        label: String,
        engine: String,
        file: String,
        needle: String,
    },
    /// `@lcd.text line 0 "Hello"`.
    TextLine {
        label: String,
        engine: String,
        row: u8,
        want: String,
    },
    /// `@lcd.text blank`.
    TextBlank {
        label: String,
        engine: String,
    },
    /// `@lcd.backlight lit` or `off`.
    Backlight {
        label: String,
        engine: String,
        want: bool,
    },
    /// `on` lists the ports it reads, by their place in the session's.
    SerialContains {
        on: Vec<usize>,
        needle: String,
    },
    SerialLacks {
        on: Vec<usize>,
        needle: String,
    },
    /// `warning <code> @<name>`: a warning with that code, about that rule when the code has
    /// rules, on `name` or on a part inside it.
    Warning {
        code: String,
        rule: Option<String>,
        name: String,
    },
    NoDiagnostics,
    /// `@disp.digit 8`.
    Digit {
        path: String,
        want: String,
    },
    /// `@board.wifi connected` or `disconnected`, read from the board's chip, whatever MAC
    /// its sketch gives it.
    Wifi {
        label: String,
        engine: String,
        connected: bool,
    },
    /// `@board.wifi.ip 192.168.1.100`.
    WifiIp {
        label: String,
        engine: String,
        want: String,
    },
    NetworkContains(String),
    NetworkLacks(String),
    HttpCount(Op, u64),
    HttpBodyContains(String),
    Mqtt {
        topic: String,
        want: String,
        contains: bool,
    },
}

impl Open {
    /// The serial ports `r` names, such as `@left.serial`, or every port of the scene without
    /// one.
    pub(super) fn serial_ports(&self, r: Option<&Ref>) -> Result<Vec<usize>, Error> {
        let Some(r) = r else {
            return Ok(self.serial.all());
        };
        let path = r.path();
        let path = (path.strip_suffix(orbe_scene::word::SERIAL))
            .and_then(|path| path.strip_suffix('.'))
            .unwrap_or(&path);
        let on = self.serial.of(path);
        if !on.is_empty() {
            return Ok(on);
        }
        let have: Vec<String> = self
            .serial
            .parts()
            .iter()
            .map(|part| format!("`@{part}.serial`"))
            .collect();
        let hint = match have.as_slice() {
            [] => "no part of the scene has one".to_string(),
            have => format!("read {}", have.join(" or ")),
        };
        Err(if self.refs.parts.contains_key(path) {
            Error::new(
                Code::NoReading,
                format!("`{path}` has no serial port"),
                hint,
            )
        } else {
            Error::new(
                Code::UnknownRef,
                format!("{r}: the scene has no part `{path}`"),
                hint,
            )
        })
    }

    /// What `condition` checks in this scene. `line` is the command it came in, `expect` or
    /// `step --until`, for a hint that gives the line to write.
    pub(super) fn bind(&self, condition: &Condition, line: &str) -> Result<Bound, Error> {
        Ok(match condition {
            Condition::NoDiagnostics => Bound::NoDiagnostics,
            Condition::Wifi(r, connected) => {
                let (label, engine) = self.wifi_target(r, false)?;
                Bound::Wifi {
                    label,
                    engine,
                    connected: *connected,
                }
            }
            Condition::WifiIp(r, want) => {
                let (label, engine) = self.wifi_target(r, true)?;
                Bound::WifiIp {
                    label,
                    engine,
                    want: want.clone(),
                }
            }
            Condition::NetworkContains(text) => {
                self.get_network(orbe_scene::word::NETWORK, None)
                    .map_err(|failed| failed.error)?;
                Bound::NetworkContains(text.as_str().to_string())
            }
            Condition::NetworkLacks(text) => {
                self.get_network(orbe_scene::word::NETWORK, None)
                    .map_err(|failed| failed.error)?;
                Bound::NetworkLacks(text.as_str().to_string())
            }
            Condition::HttpCount(op, count) => {
                self.get_network("network.http.count", None)
                    .map_err(|failed| failed.error)?;
                Bound::HttpCount(*op, *count)
            }
            Condition::HttpBodyContains(text) => {
                self.get_network("network.http.last.body", None)
                    .map_err(|failed| failed.error)?;
                Bound::HttpBodyContains(text.as_str().to_string())
            }
            Condition::Mqtt {
                topic,
                want,
                contains,
            } => {
                self.get_network("network.mqtt", Some(topic))
                    .map_err(|failed| failed.error)?;
                Bound::Mqtt {
                    topic: topic.clone(),
                    want: want.clone(),
                    contains: *contains,
                }
            }
            Condition::Warning { code, rule, on: r } => {
                if !self.refs.parts.contains_key(r.top()) {
                    return Err(Error::new(
                        Code::UnknownRef,
                        format!("{r}: the scene has no part `{}`", r.top()),
                        "name a pin, a part or a quantity of the scene, such as `warning rating.voltage @lcd.VCC`",
                    ));
                }
                if rule.is_none() {
                    self.needs_rule(code, r, line)?;
                }
                Bound::Warning {
                    code: code.clone(),
                    rule: rule.clone(),
                    name: r.path(),
                }
            }
            Condition::Digit(r, want) => match self.resolve(r)? {
                Target::Digit { path } => {
                    self.shown_digit(&path)?;
                    Bound::Digit {
                        path,
                        want: want.clone(),
                    }
                }
                _ => {
                    return Err(Error::new(
                        Code::NoReading,
                        format!("{r} is not a 7-segment digit"),
                        "expect a digit on a part whose readings include digit, such as `@disp.digit 8`",
                    ));
                }
            },
            Condition::SerialContains(r, text) => Bound::SerialContains {
                on: self.serial_ports(r.as_ref())?,
                needle: text.as_str().to_string(),
            },
            Condition::SerialLacks(r, text) => Bound::SerialLacks {
                on: self.serial_ports(r.as_ref())?,
                needle: text.as_str().to_string(),
            },
            Condition::Shows(r, files) if files.len() > 1 => {
                let mut there: Vec<_> = files.iter().filter(|file| !self.missing(file)).collect();
                if there.is_empty() {
                    there.push(&files[0]);
                }
                let one = |file: &String| Condition::Shows(r.clone(), vec![file.clone()]);
                let bound = there.into_iter().map(|file| self.bind(&one(file), line));
                Bound::ShowsOneOf {
                    engines: self.screen_target(r)?.1,
                    files: bound.collect::<Result<_, _>>()?,
                }
            }
            Condition::Shows(r, files) if files[0].ends_with(".rgb565") => {
                let (label, engines) = self.screen_target(r)?;
                let file = &files[0];
                let pixels = self.colour_picture(file)?;
                Bound::ShowsColour {
                    label,
                    engines,
                    file: file.clone(),
                    pixels,
                }
            }
            Condition::Pixel(r, x, y, want) => {
                let (label, engines) = self.screen_target(r)?;
                let glass = self.glass_of(&engines);
                if *x >= glass.width || *y >= glass.height {
                    return Err(Error::new(
                        Code::NoReading,
                        format!(
                            "pixel {x} {y} is off {label}, which is {} by {} pixels",
                            glass.width, glass.height
                        ),
                        "count a column from 0 at the left and a row from 0 at the top",
                    ));
                }
                Bound::Pixel {
                    label,
                    engines,
                    x: *x,
                    y: *y,
                    want: *want,
                }
            }
            Condition::Shows(r, files) => {
                let (label, engines) = self.screen_target(r)?;
                let file = &files[0];
                let rows = self.picture(file)?;
                Bound::Shows {
                    label,
                    engines,
                    file: file.clone(),
                    rows,
                }
            }
            Condition::TextContains(r, needle) => {
                let (label, engine) = self.text_target(r)?;
                Bound::TextContains {
                    label,
                    engine,
                    needle: needle.as_str().to_string(),
                }
            }
            Condition::CardFile(r, file, needle) => {
                let (label, engine) = self.card_target(r)?;
                Bound::CardFile {
                    label,
                    engine,
                    file: file.clone(),
                    needle: needle.as_str().to_string(),
                }
            }
            Condition::TextLine(r, row, want) => {
                let (label, engine) = self.text_target(r)?;
                Bound::TextLine {
                    label,
                    engine,
                    row: *row,
                    want: want.clone(),
                }
            }
            Condition::TextBlank(r) => {
                let (label, engine) = self.text_target(r)?;
                Bound::TextBlank { label, engine }
            }
            Condition::State(r, want) => {
                match (self.resolve(r)?, want) {
                    (Target::Part(path), Want::Closed | Want::Open) => {
                        let signal = self.contact_signal(&path)?;
                        Bound::Contact {
                            label: path,
                            signal,
                            closed: *want == Want::Closed,
                        }
                    }
                    (
                        Target::Screen {
                            path,
                            reading,
                            engine,
                        },
                        Want::Lit | Want::Off,
                    ) => Bound::ScreenLit {
                        label: format!("{path}.{reading}"),
                        engines: vec![engine],
                        want: *want == Want::Lit,
                    },
                    (
                        Target::Backlight {
                            path,
                            reading,
                            engine,
                        },
                        Want::Lit | Want::Off,
                    ) => Bound::Backlight {
                        label: format!("{path}.{reading}"),
                        engine,
                        want: *want == Want::Lit,
                    },
                    (Target::Part(path), want)
                        if matches!(want, Want::Lit | Want::Off)
                            && !self.refs.parts[&path].readings.contains_key("lit")
                            && !self.ordered_screen_engines(&path).is_empty() =>
                    {
                        let engines = self.ordered_screen_engines(&path);
                        Bound::ScreenLit {
                            label: path,
                            engines,
                            want: *want == Want::Lit,
                        }
                    }
                    // An addressable light that is off shows black.
                    (target, Want::Off) if self.is_colour(&target) => {
                        return self.bind(&Condition::Color(r.clone(), Rgb([0; 3])), line);
                    }
                    (Target::Part(path), Want::Off) if !self.colours(&path).is_empty() => {
                        Bound::Dark {
                            lamps: self.colours(&path),
                        }
                    }
                    (Target::Part(path), want) if want.light().is_some() => {
                        let index = self.light.require(&self.refs, &path)?;
                        Bound::Light {
                            part: path,
                            index,
                            want: want.light().expect("just matched"),
                        }
                    }
                    (
                        Target::Pin {
                            path,
                            pin,
                            net: None,
                        },
                        Want::High | Want::Low,
                    ) => {
                        return Err(self.not_simulated(&path, &pin));
                    }
                    (
                        Target::Pin {
                            path,
                            pin,
                            net: Some(net),
                        },
                        Want::High | Want::Low,
                    ) => {
                        let name = format!("{path}.{pin}");
                        let signal = self.signals.get(&net).copied().ok_or_else(|| {
                        Error::new(
                            Code::NoReading,
                            format!("`{name}` has no logic level, because no chip pin shares its net"),
                            format!("compare its voltage instead, such as `{r} > 2.5V`"),
                        )
                    })?;
                        let want = if *want == Want::High {
                            Level::High
                        } else {
                            Level::Low
                        };
                        Bound::Level {
                            pin: name,
                            signal,
                            want,
                        }
                    }
                    (_, want) => {
                        return Err(Error::new(
                            Code::NoReading,
                            format!("{r} cannot be {}", want.as_str()),
                            "a part with `lit` and `dim` readings is lit, dim or off, a relay contact is closed or open, and a pin on a chip's net is high or low",
                        ));
                    }
                }
            }
            Condition::Color(r, want) => {
                let (label, engine) = match self.resolve(r)? {
                    Target::Color {
                        path,
                        reading,
                        engine,
                    } => (format!("{path}.{reading}"), engine),
                    Target::Part(path) => {
                        let part = &self.refs.parts[&path];
                        let Some(reading) = rgb_reading(part) else {
                            return Err(no_color(r));
                        };
                        let engine = one_engine(&path, part, Code::NoReading)?;
                        (format!("{path}.{reading}"), engine)
                    }
                    _ => return Err(no_color(r)),
                };
                Bound::Color {
                    label,
                    engine,
                    want: *want,
                }
            }
            Condition::Compare(r, op, amount) => {
                let (label, column, unit) = match self.resolve(r)? {
                    Target::Pin {
                        path,
                        pin,
                        net: Some(net),
                    } => (
                        format!("{path}.{pin}"),
                        EngineRef::Net(engine_name(&net)),
                        Unit::Volt,
                    ),
                    Target::Brightness { path } => {
                        let index = self.light.require(&self.refs, &path)?;
                        if amount.unit != Unit::Ampere {
                            return Err(Error::new(
                                Code::NoReading,
                                format!(
                                    "{r} is in {}, not {}",
                                    Unit::Ampere.as_str(),
                                    amount.unit.as_str()
                                ),
                                format!("write the value in {}", Unit::Ampere.as_str()),
                            ));
                        }
                        return Ok(Bound::Brightness {
                            label: format!("{path}.brightness"),
                            index,
                            op: *op,
                            value: amount.value,
                        });
                    }
                    Target::MatrixBrightness { path } => {
                        if amount.unit != Unit::Ampere {
                            return Err(Error::new(
                                Code::NoReading,
                                format!(
                                    "{r} is in {}, not {}",
                                    Unit::Ampere.as_str(),
                                    amount.unit.as_str()
                                ),
                                format!("write the value in {}", Unit::Ampere.as_str()),
                            ));
                        }
                        return Ok(Bound::MatrixBrightness {
                            label: format!("{path}.brightness"),
                            path,
                            op: *op,
                            value: amount.value,
                        });
                    }
                    Target::Hertz { path } => {
                        let index = self.tone.position(&path).ok_or_else(|| {
                            Error::new(
                                Code::NoReading,
                                format!("`{path}` has no frequency reading"),
                                "the part file's reading `of` `hz` needs a voltage the engine reports",
                            )
                        })?;
                        if amount.unit != Unit::Hertz {
                            return Err(Error::new(
                                Code::NoReading,
                                format!(
                                    "{r} is in {}, not {}",
                                    Unit::Hertz.as_str(),
                                    amount.unit.as_str()
                                ),
                                format!("write the value in {}", Unit::Hertz.as_str()),
                            ));
                        }
                        return Ok(Bound::Hertz {
                            label: format!("{path}.{}", self.tone.reading(index)),
                            index,
                            op: *op,
                            value: amount.value,
                        });
                    }
                    Target::Quantity {
                        path,
                        engine,
                        quantity: q,
                    } => (
                        format!("{path}.{}", q.as_str()),
                        quantity(&engine, q),
                        unit_of(q),
                    ),
                    Target::Pin {
                        path,
                        pin,
                        net: None,
                    } => return Err(self.not_simulated(&path, &pin)),
                    Target::Screen { .. } => {
                        return Err(Error::new(
                            Code::NoReading,
                            format!("{r} is a screen, not a value to compare"),
                            format!(
                                "expect what it shows, such as `{r} lit` or `{r} shows tests/screen.txt`"
                            ),
                        ));
                    }
                    Target::Text { .. } => {
                        return Err(Error::new(
                            Code::NoReading,
                            format!("{r} is LCD text, not a value to compare"),
                            format!(
                                "expect what it shows, such as `{r} contains \"Hello\"` or `{r} line 0 \"Hello\"`"
                            ),
                        ));
                    }
                    Target::Backlight { .. } => {
                        return Err(Error::new(
                            Code::NoReading,
                            format!("{r} is a backlight, not a value to compare"),
                            format!("expect its state, such as `{r} lit` or `{r} off`"),
                        ));
                    }
                    Target::Color { .. } => {
                        return Err(Error::new(
                            Code::NoReading,
                            format!("{r} is a colour, not a value to compare"),
                            format!("expect the colour itself, such as `{r} rgb(255,0,0)`"),
                        ));
                    }
                    Target::Angle {
                        path,
                        reading,
                        engine,
                    } => {
                        if amount.unit != Unit::Degree {
                            return Err(Error::new(
                                Code::NoReading,
                                format!("{r} is in deg, not {}", amount.unit.as_str()),
                                "write the angle in deg, such as `60deg`".to_string(),
                            ));
                        }
                        return Ok(Bound::Angle {
                            label: format!("{path}.{reading}"),
                            engine,
                            op: *op,
                            value: amount.value,
                        });
                    }
                    Target::Param { .. } => {
                        return Err(Error::new(
                            Code::NoReading,
                            format!("{r} is a param, which `expect` does not compare"),
                            format!(
                                "read it with `get {r}`, or expect what it drives, such as a pin's voltage"
                            ),
                        ));
                    }
                    Target::Part(_) => {
                        return Err(Error::new(
                            Code::NoReading,
                            format!("{r} has no one value to compare"),
                            "compare a pin's voltage, a quantity or a brightness, such as `@led1.i > 5mA` or `@led1.brightness > 2mA`",
                        ));
                    }
                    Target::Digit { .. } => {
                        return Err(Error::new(
                            Code::NoReading,
                            format!("{r} is a digit, not a value to compare"),
                            format!("expect the digit itself, such as `{r} 8`"),
                        ));
                    }
                    Target::Wifi { .. } => {
                        return Err(Error::new(
                            Code::NoReading,
                            format!("{r} is a Wi-Fi link, not a value to compare"),
                            "expect `@board.wifi connected` or `@board.wifi.ip 192.168.1.100`",
                        ));
                    }
                };
                if unit != amount.unit {
                    return Err(Error::new(
                        Code::NoReading,
                        format!("{r} is in {}, not {}", unit.as_str(), amount.unit.as_str()),
                        format!("write the value in {}", unit.as_str()),
                    ));
                }
                Bound::Compare {
                    label,
                    column,
                    op: *op,
                    value: amount.value,
                    unit,
                }
            }
        })
    }

    /// The reading a compare holds within [`NEAR_SHARE`] of its threshold, as a share of the
    /// threshold, or `None` when it sits further off, the threshold is 0, or the condition
    /// compares no number.
    ///
    /// [`NEAR_SHARE`]: orbe_engine::near::NEAR_SHARE
    fn near_threshold(&self, bound: &Bound) -> Result<Option<crate::reply::TestNear>, Error> {
        let (seen, threshold, unit) = match bound {
            Bound::Compare {
                column,
                value,
                unit,
                ..
            } => (self.read(column)?, *value, unit.as_str()),
            Bound::Brightness { index, value, .. } => {
                let probe = read_probe(&self.engine, &self.refs)?;
                (self.light.glow(*index, &probe).amperes, *value, "A")
            }
            Bound::MatrixBrightness { path, value, .. } => {
                (self.matrix_brightness(path), *value, "A")
            }
            Bound::Hertz { index, value, .. } => (
                self.tone.hz(*index, self.engine.now().as_ps()),
                *value,
                "Hz",
            ),
            Bound::Angle { engine, value, .. } => (self.angle_of(engine), *value, "deg"),
            _ => return Ok(None),
        };
        if threshold == 0.0 || !seen.is_finite() {
            return Ok(None);
        }
        let share = (seen - threshold).abs() / threshold.abs();
        Ok(
            (share <= orbe_engine::near::NEAR_SHARE).then(|| crate::reply::TestNear {
                reading: seen,
                threshold,
                unit: unit.to_string(),
                share,
            }),
        )
    }

    /// Whether the condition holds now, and what was seen. A probe that fails is its fault.
    pub(super) fn observe(&self, bound: &Bound) -> Result<(bool, Text), Error> {
        let (holds, read) = match bound {
            Bound::Light { part, index, want } => {
                let probe = read_probe(&self.engine, &self.refs)?;
                let glow = self.light.glow(*index, &probe);
                let lamp = &self.light.lamps()[*index];
                let instant = probe.get(&lamp.column).expect("a checked column").get();
                let shown = |amperes| current_beside_all(amperes, &[lamp.lit, lamp.dim]);
                (
                    glow.state == *want,
                    format!(
                        "{part} {}, i={}, brightness={} over {}",
                        glow.state.as_str(),
                        shown(instant),
                        shown(glow.amperes),
                        t(glow.over_ps)
                    ),
                )
            }
            Bound::Dark { lamps } => {
                let probe = read_probe(&self.engine, &self.refs)?;
                let glows = lamps.iter().map(|&index| self.light.glow(index, &probe));
                let read: Vec<String> = (lamps.iter().zip(glows.clone()))
                    .map(|(&index, glow)| {
                        format!("{} {}", self.light.lamps()[index].path, glow.state.as_str())
                    })
                    .collect();
                (
                    glows.into_iter().all(|glow| glow.state == Light::Off),
                    read.join(", "),
                )
            }
            Bound::Brightness {
                label,
                index,
                op,
                value,
            } => {
                let probe = read_probe(&self.engine, &self.refs)?;
                let glow = self.light.glow(*index, &probe);
                (
                    op.holds(glow.amperes, *value),
                    format!(
                        "{label} = {} over {}",
                        current_beside(glow.amperes, *value),
                        t(glow.over_ps)
                    ),
                )
            }
            Bound::MatrixBrightness {
                label,
                path,
                op,
                value,
            } => {
                let seen = self.matrix_brightness(path);
                (
                    op.holds(seen, *value),
                    format!("{label} = {}", current_beside(seen, *value)),
                )
            }
            Bound::Hertz {
                label,
                index,
                op,
                value,
            } => {
                let hz = self.tone.hz(*index, self.engine.now().as_ps());
                (
                    op.holds(hz, *value),
                    format!("{label} = {} Hz", number_beside(hz, *value)),
                )
            }
            Bound::Contact {
                label,
                signal,
                closed,
            } => {
                let level = self.level_before_now(*signal);
                let is_closed = level == Level::High;
                (
                    is_closed == *closed,
                    format!("{label} {}", if is_closed { "closed" } else { "open" }),
                )
            }
            Bound::Level { pin, signal, want } => {
                let level = self.level_before_now(*signal);
                (level == *want, format!("{pin} {}", level.as_str()))
            }
            Bound::Compare {
                label,
                column,
                op,
                value,
                unit,
            } => {
                let seen = self.read(column)?;
                (
                    op.holds(seen, *value),
                    format!(
                        "{label} = {}",
                        match unit {
                            Unit::Ampere => current_beside(seen, *value),
                            _ => format!("{} {}", number_beside(seen, *value), unit.as_str()),
                        }
                    ),
                )
            }
            Bound::Angle {
                label,
                engine,
                op,
                value,
            } => {
                let seen = self.angle_of(engine);
                (
                    op.holds(seen, *value),
                    format!("{label} = {} deg", number_beside(seen, *value)),
                )
            }
            Bound::Color {
                label,
                engine,
                want,
            } => {
                let colors = self.colors(engine);
                (
                    colors.leds.iter().all(|&led| led == want.0),
                    format!("{label} {}", colors.text()),
                )
            }
            Bound::ScreenLit {
                label,
                engines,
                want,
            } => {
                let screen = self.screens(engines);
                (
                    (screen.lit > 0) == *want,
                    format!("{label} {}", screen.brief()),
                )
            }
            Bound::Shows {
                label,
                engines,
                file,
                rows,
            } => {
                let screen = self.screens(engines);
                // The glass is read as the file is: a round screen's rows end in the spaces of
                // pixels off its glass, which a file's rows drop, and an empty row is no row.
                let shown: Vec<&str> = screen
                    .rows
                    .iter()
                    .map(|row| row.trim_end())
                    .filter(|row| !row.is_empty())
                    .collect();
                let differs = (0..rows.len().max(shown.len()))
                    .find(|&k| rows.get(k).map(String::as_str) != shown.get(k).copied());
                match differs {
                    None => (true, format!("{label} {}, as {file}", screen.brief())),
                    Some(k) => (
                        false,
                        format!(
                            "{label} {}; row {k} is `{}`, and {file} has `{}`",
                            screen.brief(),
                            shown.get(k).copied().unwrap_or(""),
                            rows.get(k).map_or("", String::as_str),
                        ),
                    ),
                }
            }
            Bound::ShowsColour {
                label,
                engines,
                file,
                pixels,
            } => {
                let glass = self.glass_of(engines);
                let width = usize::from(glass.width);
                // A pixel off a round glass is transparent, and the file holds none for it.
                let shown: Vec<(usize, u16)> = glass
                    .rgba
                    .chunks(4)
                    .enumerate()
                    .filter(|(_, pixel)| pixel[3] != 0)
                    .map(|(k, pixel)| (k, narrow([pixel[0], pixel[1], pixel[2]])))
                    .collect();
                if shown.len() != pixels.len() {
                    return Ok((
                        false,
                        format!(
                            "{label} has {} pixels on its glass, and {file} holds {}",
                            shown.len(),
                            pixels.len()
                        )
                        .into(),
                    ));
                }
                let mut differ = shown
                    .iter()
                    .zip(pixels)
                    .filter(|((_, seen), want)| seen != *want);
                match differ.next() {
                    None => (true, format!("{label} shows {file}")),
                    Some(((k, seen), want)) => {
                        let more = differ.count();
                        (
                            false,
                            format!(
                                "{label} pixel {} {} is {}, and {file} has {}{}",
                                k % width,
                                k / width,
                                Rgb(widen(*seen)),
                                Rgb(widen(*want)),
                                match more {
                                    0 => String::new(),
                                    1 => "; 1 more pixel differs".to_string(),
                                    n => format!("; {n} more pixels differ"),
                                }
                            ),
                        )
                    }
                }
            }
            Bound::ShowsOneOf { files, .. } => {
                for file in files {
                    let seen = self.observe(file)?;
                    if seen.0 {
                        return Ok(seen);
                    }
                }
                (false, "none of the files fits".to_string())
            }
            Bound::Pixel {
                label,
                engines,
                x,
                y,
                want,
            } => {
                let glass = self.glass_of(engines);
                let k = (usize::from(*y) * usize::from(glass.width) + usize::from(*x)) * 4;
                let pixel = &glass.rgba[k..k + 4];
                if pixel[3] == 0 {
                    return Ok((
                        false,
                        format!("{label} pixel {x} {y} is off its glass").into(),
                    ));
                }
                let seen = Rgb([pixel[0], pixel[1], pixel[2]]);
                (seen == *want, format!("{label} pixel {x} {y} is {seen}"))
            }
            Bound::TextContains {
                label,
                engine,
                needle,
            } => {
                let lcd = self.lcd_text(engine);
                let joined = lcd.text();
                (
                    joined.contains(needle.as_str()),
                    format!("{label} is {}", lcd.brief()),
                )
            }
            Bound::CardFile {
                label,
                engine,
                file,
                needle,
            } => self.card_file_contains(label, engine, file, needle),
            Bound::TextLine {
                label,
                engine,
                row,
                want,
            } => {
                let lcd = self.lcd_text(engine);
                let actual = lcd.lines[usize::from(*row)].trim_end();
                (
                    actual == want.trim_end(),
                    format!("{label} line {row} is {actual:?} ({})", lcd.brief()),
                )
            }
            Bound::TextBlank { label, engine } => {
                let lcd = self.lcd_text(engine);
                let blank = lcd.lines.iter().all(|line| line.trim().is_empty());
                (blank, format!("{label} is {}", lcd.brief()))
            }
            Bound::Backlight {
                label,
                engine,
                want,
            } => {
                let on = self.lcd_backlight(engine);
                (
                    on == *want,
                    format!("{label} {}", if on { "lit" } else { "off" }),
                )
            }
            Bound::SerialContains { on, needle } => {
                let (found, mut actual) = self.serial.contains(on, needle);
                if !found {
                    let _ = write!(
                        actual,
                        "; serial can reach orbe up to one step ({}) late",
                        t(self.max_step_ps)
                    );
                }
                (found, actual)
            }
            Bound::SerialLacks { on, needle } => {
                let (found, actual) = self.serial.contains(on, needle);
                (!found, actual)
            }
            Bound::Digit { path, want } => {
                let shown = self.shown_digit(path)?;
                (shown == *want, format!("{path}.digit is {shown}"))
            }
            Bound::Wifi {
                label,
                engine,
                connected,
            } => {
                let reading = self.wifi(engine);
                let now = matches!(
                    reading,
                    Reading::Wifi {
                        connected: true,
                        ..
                    }
                );
                (now == *connected, format!("{label} {}", reading.text()))
            }
            Bound::WifiIp {
                label,
                engine,
                want,
            } => {
                let ip = self.wifi_ip(engine);
                (
                    ip.as_deref() == Some(want.as_str()),
                    format!("{label} {}", ip.as_deref().unwrap_or("none")),
                )
            }
            Bound::NetworkContains(text) => self.network_contains(text),
            Bound::NetworkLacks(text) => {
                let (found, actual) = self.network_contains(text);
                (!found, actual)
            }
            Bound::HttpCount(op, count) => {
                let n = self.engine.http_count();
                (
                    op.holds(n as f64, *count as f64),
                    format!("network.http.count {n}"),
                )
            }
            Bound::HttpBodyContains(text) => match self.engine.http_last() {
                Some(record) => {
                    let body = record.body_text();
                    (
                        body.contains(text.as_str()),
                        format!("network.http.last.body {body:?}"),
                    )
                }
                None => (false, "no HTTP request yet".to_string()),
            },
            Bound::Mqtt {
                topic,
                want,
                contains,
            } => match self.mqtt_payload(topic) {
                Some(payload) => (
                    if *contains {
                        payload.contains(want.as_str())
                    } else {
                        payload == *want
                    },
                    format!("network.mqtt {topic:?} {payload:?}"),
                ),
                None => (false, format!("nothing published on {topic:?} yet")),
            },
            Bound::Warning { code, rule, name } => {
                let found: Vec<Diagnostic> = self
                    .diagnostics(&read_probe(&self.engine, &self.refs)?)
                    .into_iter()
                    .filter(|d| d.code == *code && !d.notice())
                    .filter(|d| rule.as_deref().is_none_or(|rule| d.rule() == Some(rule)))
                    .collect();
                let on: Vec<&Diagnostic> = found.iter().filter(|d| on_name(d, name)).collect();
                if !on.is_empty() {
                    return Ok((true, listed("", &on)));
                }
                if !found.is_empty() {
                    return Ok((false, listed("", &found)));
                }
                let of = rule.as_ref().map(|rule| format!(" rule {rule}"));
                let floats = if code == "chip.floating_input" {
                    orbe_engine::FLOAT_HOLD_PS
                } else {
                    0
                };
                let actual = format!(
                    "no {code}{} warning; a chip warning can show up to {} late",
                    of.unwrap_or_default(),
                    t(self.max_step_ps + floats)
                );
                (false, actual)
            }
            Bound::NoDiagnostics => {
                // An orbe limit says nothing of the build, so it fails no test. The verdict
                // lists it as not fully checked.
                let (limits, found): (Vec<Diagnostic>, Vec<Diagnostic>) = self
                    .diagnostics(&read_probe(&self.engine, &self.refs)?)
                    .into_iter()
                    .filter(|d| d.runtime() && d.accepted().is_none())
                    .partition(|d| d.group() == Some(Group::OrbeLimit));
                if !found.is_empty() {
                    return Ok((false, listed("", &found)));
                }
                if !limits.is_empty() {
                    return Ok((true, listed("only what orbe did not check: ", &limits)));
                }
                let actual = format!(
                    "no diagnostics; a chip warning can show up to {} late, a floating input's {}",
                    t(self.max_step_ps),
                    t(self.max_step_ps + orbe_engine::FLOAT_HOLD_PS)
                );
                (true, actual)
            }
        };
        Ok((holds, read.into()))
    }

    /// Refuses a `warning` condition that names no rule when `code` checks several, with the
    /// `line` to write for each rule that fired on `r`, or the rules `code` has when none did.
    fn needs_rule(&self, code: &str, r: &crate::target::Ref, line: &str) -> Result<(), Error> {
        let rules = orbe_engine::diagnostic::rules(code);
        if rules.is_empty() {
            return Ok(());
        }
        let name = r.path();
        let mut fired: Vec<String> = Vec::new();
        for d in self.diagnostics(&read_probe(&self.engine, &self.refs)?) {
            if d.code == code
                && !d.notice()
                && on_name(&d, &name)
                && let Some(rule) = d.rule()
            {
                let whole = format!("`{line} warning {code} {rule} {r}`");
                if !fired.contains(&whole) {
                    fired.push(whole);
                }
            }
        }
        Err(Error::new(
            Code::Usage,
            format!("`{code}` checks several rules, and this line names none"),
            if fired.is_empty() {
                format!(
                    "none fired on {r} so far; write `{line} warning {code} <rule> {r}`, with one of {}",
                    rules.join(", ")
                )
            } else {
                format!("write {}", fired.join(" and "))
            },
        ))
    }

    /// The label and the engine name of the board's chip `@board.wifi` or `@board.wifi.ip`
    /// names.
    fn wifi_target(&self, r: &crate::target::Ref, ip: bool) -> Result<(String, String), Error> {
        match self.resolve(r)? {
            Target::Wifi {
                path,
                engine,
                ip: is_ip,
            } if is_ip == ip => {
                self.refs.network.as_ref().ok_or_else(|| {
                    Error::new(
                        Code::NoReading,
                        "the scene has no `network`",
                        "add `network` to scene.jsonc, as `orbe skills get wifi` shows",
                    )
                })?;
                let label = if ip {
                    format!("{path}.wifi.ip")
                } else {
                    format!("{path}.wifi")
                };
                Ok((label, engine))
            }
            _ if ip => Err(Error::new(
                Code::NoReading,
                format!("{r} is not a board's address"),
                "expect an address on a board's wifi, such as `@board.wifi.ip 192.168.1.100`",
            )),
            _ => Err(Error::new(
                Code::NoReading,
                format!("{r} is not a board's Wi-Fi link"),
                "expect connected or disconnected on a board's wifi, such as `@board.wifi connected`",
            )),
        }
    }

    pub(super) fn expect(&mut self, condition: &Condition) -> Outcome {
        let bound = self.bind(condition, "expect").map_err(fail)?;
        self.note_read(&bound);
        let (passed, actual) = self.observe(&bound).map_err(fail)?;
        let near = if passed {
            self.near_threshold(&bound).map_err(fail)?
        } else {
            None
        };
        // A failed check names what the run simplified on its reading. A passing one needs no
        // note.
        let mut notes = match condition {
            _ if passed => Vec::new(),
            Condition::State(r, _)
            | Condition::Compare(r, ..)
            | Condition::Color(r, _)
            | Condition::Digit(r, _) => (self.resolve(r).ok())
                .map(|target| self.notes_on(&target))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        if !passed {
            notes.extend(self.light_facts(&bound));
        }
        let check = Check {
            passed,
            expected: condition.to_string(),
            actual,
            near,
            notes,
        };
        if passed {
            return Ok(Data::Checked(check));
        }
        let error = Error::new(
            Code::ExpectFailed,
            format!("expected {}", check.expected),
            "",
        );
        Err(failed(error, Data::Checked(check)))
    }
}

impl Open {
    /// The lamps of a light with an LED per colour, such as `rgb.red`, `rgb.green` and
    /// `rgb.blue`. Empty for any other part, a board with lights on it too.
    fn colours(&self, path: &str) -> Vec<usize> {
        let part = &self.refs.parts[path];
        if part.engine.len() < 2 || !part.readings.contains_key("lit") {
            return Vec::new();
        }
        let inside = format!("{path}.");
        let lamps = self.light.lamps().iter().enumerate();
        lamps
            .filter(|(_, lamp)| lamp.path.starts_with(&inside))
            .map(|(index, _)| index)
            .collect()
    }

    /// Whether `target` is an addressable light or its colour reading.
    fn is_colour(&self, target: &Target) -> bool {
        match target {
            Target::Color { .. } => true,
            Target::Part(path) => rgb_reading(&self.refs.parts[path]).is_some(),
            _ => false,
        }
    }

    /// The screen(s) a `shows` condition reads, as its label and its engine part(s).
    pub(super) fn screen_target(
        &self,
        r: &crate::target::Ref,
    ) -> Result<(String, Vec<String>), Error> {
        match self.resolve(r)? {
            Target::Screen {
                path,
                reading,
                engine,
            } => Ok((format!("{path}.{reading}"), vec![engine])),
            Target::Part(path) => {
                let engines = self.ordered_screen_engines(&path);
                if engines.is_empty() {
                    return Err(no_screen(r));
                }
                let part = &self.refs.parts[&path];
                let label = match screen_reading(part) {
                    Some(reading) => format!("{path}.{reading}"),
                    None => path,
                };
                Ok((label, engines))
            }
            _ => Err(no_screen(r)),
        }
    }

    /// The character LCD a text condition reads, as its label and its engine part.
    fn text_target(&self, r: &crate::target::Ref) -> Result<(String, String), Error> {
        match self.resolve(r)? {
            Target::Text {
                path,
                reading,
                engine,
            } => Ok((format!("{path}.{reading}"), engine)),
            Target::Part(path) => {
                let part = &self.refs.parts[&path];
                let Some(reading) = text_reading(part) else {
                    return Err(no_text(r));
                };
                let engine = lcd_engine(&self.refs, &path)?;
                Ok((format!("{path}.{reading}"), engine))
            }
            _ => Err(no_text(r)),
        }
    }

    /// The glass `get <screen> --out` writes, the same picture `shows <file>.rgb565` reads.
    pub(super) fn glass565(&self, r: &crate::target::Ref) -> Result<crate::reply::Glass565, Error> {
        let (_, engines) = self.screen_target(r)?;
        let glass = self.glass_of(&engines);
        let mut hex = String::with_capacity(glass.rgba.len());
        for px in glass.rgba.as_chunks::<4>().0 {
            if px[3] == 0 {
                hex.push_str("----");
            } else {
                hex.push_str(&format!("{:04x}", narrow([px[0], px[1], px[2]])));
            }
        }
        Ok(crate::reply::Glass565 {
            width: glass.width,
            height: glass.height,
            hex,
        })
    }

    /// What the screens `engines` show, side by side as [`screens`](Open::screens) stitches
    /// their rows.
    fn glass_of(&self, engines: &[String]) -> Pixels {
        let tiles: Vec<Pixels> = engines
            .iter()
            .map(|engine| {
                let display = self
                    .engine
                    .display(&engine_name(engine))
                    .expect("a part with a reading of screen is a display");
                let panel = display.panel();
                Pixels {
                    width: panel.width,
                    height: panel.height,
                    rgba: display.pixels(),
                }
            })
            .collect();
        let height = tiles.iter().map(|tile| tile.height).max().unwrap_or(0);
        let width = tiles.iter().map(|tile| tile.width).sum();
        let mut rgba = Vec::with_capacity(usize::from(width) * usize::from(height) * 4);
        for row in 0..usize::from(height) {
            for tile in &tiles {
                let span = usize::from(tile.width) * 4;
                match tile.rgba.get(row * span..(row + 1) * span) {
                    Some(line) => rgba.extend_from_slice(line),
                    None => rgba.resize(rgba.len() + span, 0),
                }
            }
        }
        Pixels {
            width,
            height,
            rgba,
        }
    }

    /// The pixels of `file`, by its path from the scene's folder. It holds two bytes a pixel,
    /// RGB565 high byte first, rows top to bottom and each row left to right, with none for a
    /// pixel off a round glass.
    fn colour_picture(&self, file: &str) -> Result<Vec<u16>, Error> {
        let dir = Path::new(&self.scene).parent().unwrap_or(Path::new(""));
        let read = orbe_scene::read_project_file(&self.files, dir, file)
            .map_err(|(message, hint)| Error::new(Code::NoReading, message, hint))?;
        let bytes = read.map_err(|err| {
            Error::new(
                Code::NoReading,
                format!("cannot read `{file}`: {err}"),
                "name a file by its path from the scene's folder",
            )
        })?;
        let (pairs, rest) = bytes.as_chunks::<2>();
        if !rest.is_empty() {
            return Err(Error::new(
                Code::NoReading,
                format!("`{file}` holds {} bytes, and a pixel is two", bytes.len()),
                "write each pixel as RGB565, high byte first",
            ));
        }
        Ok(pairs.iter().map(|&pair| u16::from_be_bytes(pair)).collect())
    }

    /// The rows of `file`, by its path from the scene's folder: one line a row, `#` lit and
    /// `.` dark, as `get` writes them.
    fn picture(&self, file: &str) -> Result<Vec<String>, Error> {
        let dir = Path::new(&self.scene).parent().unwrap_or(Path::new(""));
        let read = orbe_scene::read_project_file(&self.files, dir, file)
            .map_err(|(message, hint)| Error::new(Code::NoReading, message, hint))?;
        let text = read
            .and_then(|bytes| {
                String::from_utf8(bytes)
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "stream did not contain valid UTF-8"))
            })
            .map_err(|err| {
                Error::new(
                    Code::NoReading,
                    format!("cannot read `{file}`: {err}"),
                    "name a file by its path from the scene's folder, with the rows `get` prints for the screen",
                )
            })?;
        // An editor may save a byte order mark first. It is not a row.
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        Ok(text
            .lines()
            .map(|row| row.trim_end().to_string())
            .filter(|row| !row.is_empty())
            .collect())
    }
}

/// A screen's glass, `width` by `height` pixels of red, green, blue and alpha, a byte each, rows
/// top to bottom.
struct Pixels {
    width: u16,
    height: u16,
    rgba: Vec<u8>,
}

/// A glass colour as RGB565, each channel's top bits.
pub fn narrow([red, green, blue]: [u8; 3]) -> u16 {
    u16::from(red >> 3) << 11 | u16::from(green >> 2) << 5 | u16::from(blue >> 3)
}

fn no_screen(r: &crate::target::Ref) -> Error {
    Error::new(
        Code::NoReading,
        format!("{r} is not a screen"),
        "a display, a part with a reading of screen, shows rows, such as `@oled.display.screen shows tests/hello.screen`",
    )
}

fn no_text(r: &crate::target::Ref) -> Error {
    Error::new(
        Code::NoReading,
        format!("{r} has no LCD text"),
        "a character LCD with a reading of text shows lines, such as `@lcd.text contains \"Hello\"` or `@lcd.text line 0 \"Hello\"`",
    )
}

fn no_color(r: &crate::target::Ref) -> Error {
    Error::new(
        Code::NoReading,
        format!("{r} has no colour"),
        "an addressable LED, a part with a reading of rgb, has a colour, such as `@pixel rgb(255,0,0)`",
    )
}

/// `lead`, then each of `found` with a `; ` between them.
fn listed<D: std::borrow::Borrow<Diagnostic>>(lead: &str, found: &[D]) -> Text {
    let mut text = Text::from(lead.to_string());
    for (index, d) in found.iter().enumerate() {
        if index > 0 {
            text.push_str("; ");
        }
        text.push(&d.borrow().text());
    }
    text
}

/// Whether `d` names `name` or a part inside it, by the scene names its refs show, such as
/// `lcd.VCC` or `bat.cell.i`. A pin inside a board shows as each board pin on its net.
pub(crate) fn on_name(d: &Diagnostic, name: &str) -> bool {
    // A network warning that names no station's chip is the scene's network's, so any name
    // the test gives finds it.
    let refs = d.json["refs"].as_array();
    if d.code.starts_with("network.") && refs.is_none_or(Vec::is_empty) {
        return true;
    }
    let under = format!("{name}.");
    d.json["refs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .flat_map(|shown| shown.split(", "))
        .any(|shown| shown == name || shown.starts_with(&under))
}
