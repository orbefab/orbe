//! The one condition grammar bound to an open scene: what each condition reads, and
//! whether it holds now.

use std::fmt::Write;
use std::io;
use std::path::Path;

use orbe_engine::display::widen;
use orbe_engine::name::Ref as EngineRef;

use super::{Open, Outcome, engine_name, fail, failed, quantity, read_probe, t, unit_of};
use crate::condition::{Condition, Op, Rgb, State as Want, Unit};
use crate::reply::{Check, Code, Data, Diagnostic, Error, Level, Light, Reading, current, number};
use crate::target::{Target, lcd_engine, one_engine, rgb_reading, screen_reading, text_reading};

/// What a condition reads, resolved against the open scene.
pub(super) enum Bound {
    Light {
        part: String,
        index: usize,
        want: Light,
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
    SerialContains(String),
    DiagnosticContains(String),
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
    HttpCount(Op, u64),
    HttpBodyContains(String),
    Mqtt {
        topic: String,
        want: String,
        contains: bool,
    },
}

impl Open {
    pub(super) fn bind(&self, condition: &Condition) -> Result<Bound, Error> {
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
                self.get_network("network", None)
                    .map_err(|failed| failed.error)?;
                Bound::NetworkContains(text.as_str().to_string())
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
            Condition::DiagnosticContains(text) => {
                Bound::DiagnosticContains(text.as_str().to_string())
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
            Condition::SerialContains(text) => Bound::SerialContains(text.as_str().to_string()),
            Condition::Shows(r, file) if file.ends_with(".rgb565") => {
                let (label, engines) = self.screen_target(r)?;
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
            Condition::Shows(r, file) => {
                let (label, engines) = self.screen_target(r)?;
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

    /// Whether the condition holds now, and what was seen. A probe that fails inside a left-out
    /// edge is its fault.
    pub(super) fn observe(&self, bound: &Bound) -> Result<(bool, String), Error> {
        Ok(match bound {
            Bound::Light { part, index, want } => {
                let probe = read_probe(&self.engine, &self.refs)?;
                let glow = self.light.glow(*index, &probe);
                let instant = probe
                    .get(&self.light.lamps()[*index].column)
                    .expect("a checked column")
                    .get();
                (
                    glow.state == *want,
                    format!(
                        "{part} {}, i={}, brightness={} over {}",
                        glow.state.as_str(),
                        current(instant),
                        current(glow.amperes),
                        t(glow.over_ps)
                    ),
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
                        current(glow.amperes),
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
                    format!("{label} = {}", current(seen)),
                )
            }
            Bound::Hertz {
                label,
                index,
                op,
                value,
            } => {
                let hz = self.tone.hz(*index, self.engine.now().as_ps());
                (op.holds(hz, *value), format!("{label} = {} Hz", number(hz)))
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
                            Unit::Ampere => current(seen),
                            _ => format!("{} {}", number(seen), unit.as_str()),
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
                    format!("{label} = {} deg", number(seen)),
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
                        ),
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
                    return Ok((false, format!("{label} pixel {x} {y} is off its glass")));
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
            Bound::SerialContains(text) => {
                let found = self.serial.contains(text);
                let mut actual = self.serial.actual();
                if !found {
                    let _ = write!(
                        actual,
                        "; serial can reach orbe up to one step ({}) late",
                        t(self.max_step_ps)
                    );
                }
                (found, actual)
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
            Bound::DiagnosticContains(text) => {
                let found: Vec<String> = self
                    .diagnostics(&read_probe(&self.engine, &self.refs)?)
                    .into_iter()
                    .filter(Diagnostic::runtime)
                    .map(|d| d.text())
                    .collect();
                let matched = found.iter().any(|line| line.contains(text));
                let actual = if found.is_empty() {
                    format!(
                        "no diagnostics; a chip warning can show up to {} late",
                        t(self.max_step_ps)
                    )
                } else {
                    found.join("; ")
                };
                (matched, actual)
            }
            Bound::NoDiagnostics => {
                let found: Vec<String> = self
                    .diagnostics(&read_probe(&self.engine, &self.refs)?)
                    .into_iter()
                    .filter(Diagnostic::runtime)
                    .map(|d| d.text())
                    .collect();
                (
                    found.is_empty(),
                    if found.is_empty() {
                        format!(
                            "no diagnostics; a chip warning can show up to {} late",
                            t(self.max_step_ps)
                        )
                    } else {
                        found.join("; ")
                    },
                )
            }
        })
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
                        "add `network` to scene.jsonc with \"format\": 2; `orbe skills get wifi` shows how",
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

    pub(super) fn expect(&self, condition: &Condition) -> Outcome {
        let bound = self.bind(condition).map_err(fail)?;
        let (passed, actual) = self.observe(&bound).map_err(fail)?;
        let check = Check {
            passed,
            expected: condition.to_string(),
            actual,
        };
        if passed {
            return Ok(Data::Checked(check));
        }
        let error = Error::new(
            Code::ExpectFailed,
            format!("expected {}", check.expected),
            "",
        );
        Err(failed(
            self.noting_shortcut(error, &bound),
            Data::Checked(check),
        ))
    }

    /// `error`, the failure of a condition on `bound`, with a line more in its hint when the
    /// condition reads a transistor the switch shortcut ran, or a part or net on one. The card
    /// says what the shortcut leaves out, so the line names the card.
    pub(super) fn noting_shortcut(&self, mut error: Error, bound: &Bound) -> Error {
        let switches = self.engine.shortcut_touching(&self.columns_of(bound));
        if switches.is_empty() {
            return error;
        }
        let mut paths = Vec::new();
        let mut cards = Vec::new();
        for switch in &switches {
            let found = self.refs.parts.iter().find(|(_, part)| {
                part.engine
                    .iter()
                    .any(|engine| engine.name == switch.as_str())
            });
            let (path, ty) = found.map_or((switch.as_str(), None), |(path, part)| {
                (path.as_str(), Some(part.ty.as_str()))
            });
            paths.push(path);
            if let Some(ty) = ty
                && !cards.contains(&ty)
            {
                cards.push(ty);
            }
        }
        let cards: Vec<String> = cards.iter().map(|ty| format!("`orbe part {ty}`")).collect();
        let note = format!(
            "{} ran the switch shortcut, which leaves out each edge's shape and heat, as {} says",
            join(&paths),
            join(&cards)
        );
        error.hint = match error.hint.is_empty() {
            true => note,
            false => format!("{}; {note}", error.hint),
        };
        error
    }

    /// The engine columns, nets and parts a condition on `bound` reads.
    fn columns_of(&self, bound: &Bound) -> Vec<EngineRef> {
        let part = |engine: &str| EngineRef::Part(engine_name(engine));
        let lamp = |index: usize| self.light.lamps()[index].column.clone();
        match bound {
            Bound::Light { index, .. } | Bound::Brightness { index, .. } => vec![lamp(*index)],
            Bound::Hertz { index, .. } => vec![self.tone.column(*index).clone()],
            Bound::Contact { signal, .. } | Bound::Level { signal, .. } => self
                .engine
                .signals()
                .get(*signal)
                .cloned()
                .into_iter()
                .collect(),
            Bound::Compare { column, .. } => vec![column.clone()],
            Bound::Angle { engine, .. }
            | Bound::Color { engine, .. }
            | Bound::TextContains { engine, .. }
            | Bound::TextLine { engine, .. }
            | Bound::TextBlank { engine, .. }
            | Bound::Backlight { engine, .. }
            | Bound::Wifi { engine, .. }
            | Bound::WifiIp { engine, .. } => vec![part(engine)],
            Bound::ScreenLit { engines, .. }
            | Bound::Shows { engines, .. }
            | Bound::ShowsColour { engines, .. }
            | Bound::Pixel { engines, .. } => {
                engines.iter().map(|engine| part(engine)).collect()
            }
            Bound::MatrixBrightness { path, .. } => self
                .ordered_screen_engines(path)
                .iter()
                .map(|engine| part(engine))
                .collect(),
            Bound::Digit { path, .. } => crate::digit::LETTERS
                .into_iter()
                .filter_map(|letter| {
                    let child = format!("{path}.{}", crate::digit::segment(letter));
                    self.light.position(&child).map(lamp)
                })
                .collect(),
            Bound::SerialContains(_)
            | Bound::DiagnosticContains(_)
            | Bound::NoDiagnostics
            | Bound::NetworkContains(_)
            | Bound::HttpCount(..)
            | Bound::HttpBodyContains(_)
            | Bound::Mqtt { .. } => Vec::new(),
        }
    }
}

/// `a`, `a and b`, or `a, b and c`.
fn join<S: AsRef<str>>(items: &[S]) -> String {
    match items {
        [] => String::new(),
        [one] => one.as_ref().to_string(),
        [rest @ .., last] => {
            let rest: Vec<&str> = rest.iter().map(AsRef::as_ref).collect();
            format!("{} and {}", rest.join(", "), last.as_ref())
        }
    }
}

impl Open {
    /// The screen(s) a `shows` condition reads, as its label and its engine part(s).
    fn screen_target(&self, r: &crate::target::Ref) -> Result<(String, Vec<String>), Error> {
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
fn narrow([red, green, blue]: [u8; 3]) -> u16 {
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
