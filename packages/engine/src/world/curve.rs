use orbe_model::Time;

use super::Quantity;
use crate::finite::Finite;
use crate::netlist::{Schedule, Value};
use crate::newton::Side;

/// Kelvin at 0 degC.
const ZERO_C: f64 = 273.15;

/// A part's field: one value, or a world quantity read through a curve.
#[derive(Clone, Debug, PartialEq)]
pub enum Param {
    Fixed(Value),
    World(Box<Driven>),
}

impl Param {
    /// The field's SI value on `side` of `at`.
    #[inline]
    pub(crate) fn read(&self, side: Side, at: Time) -> f64 {
        match self {
            Param::Fixed(value) => value.si.get(),
            Param::World(driven) => side.read(&driven.values, at).get(),
        }
    }

    /// The fixed value. `None` for a field the world drives.
    pub fn fixed(&self) -> Option<&Value> {
        match self {
            Param::Fixed(value) => Some(value),
            Param::World(_) => None,
        }
    }

    pub(crate) fn follow_world(&mut self, quantity: Quantity, schedule: &Schedule<Value>) {
        if let Param::World(driven) = self
            && driven.quantity == quantity
        {
            driven.follow(schedule);
        }
    }
}

/// A field that follows `quantity` through `curve`.
#[derive(Clone, Debug, PartialEq)]
pub struct Driven {
    pub quantity: Quantity,
    pub curve: Curve,
    /// `curve` on the world's schedule of `quantity`, rebuilt whenever that schedule grows.
    pub(crate) values: Schedule<Finite>,
}

impl Driven {
    pub(crate) fn new(quantity: Quantity, curve: Curve, schedule: &Schedule<Value>) -> Driven {
        Driven {
            quantity,
            values: super::evaluate(&curve, schedule),
            curve,
        }
    }

    pub(crate) fn follow(&mut self, schedule: &Schedule<Value>) {
        self.values = super::evaluate(&self.curve, schedule);
    }

    /// The field's value on each interval of the world's schedule, `initial` first.
    pub fn values(&self) -> &Schedule<Finite> {
        &self.values
    }
}

/// How a field follows a world value `w`. Each curve is monotonic in `w` over the range of a
/// quantity it may read, so over that range its values lie between its values at the two ends.
/// `x` is in the quantity's unit, and `y` and `max` in the field's.
#[derive(Clone, Debug, PartialEq)]
pub enum Curve {
    /// `y * (w / x)^exponent`, at most `max`. A light-dependent resistor, whose resistance is
    /// `max` in the dark. It reads only a quantity that does not go below 0, so `w / x` is not
    /// negative.
    Power {
        x: Value,
        y: Value,
        exponent: Value,
        max: Value,
    },
    /// `y * exp(beta * (1 / T - 1 / T0))`, with `T` and `T0` the kelvin of `w` and `x` in degC.
    /// An NTC thermistor's B equation. `beta` is in kelvin.
    Beta { x: Value, y: Value, beta: Value },
    /// `y * exp(a + b / T + c / T^2 + d / T^3)`, with `T` the kelvin of `w` in degC.
    /// An NTC thermistor's extended Steinhart-Hart polynomial (such as Vishay NTCLE100E3).
    SteinhartHart {
        y: Value,
        a: Value,
        b: Value,
        c: Value,
        d: Value,
    },
    /// The line through `(x0, y0)` and `(x1, y1)`. A sensor with a linear output, such as an
    /// LM35's 10 mV per degC.
    Linear {
        x0: Value,
        y0: Value,
        x1: Value,
        y1: Value,
    },
    /// `below` for `w <= x` and `above` for `w > x`. A datasheet parameter tabulated over two
    /// contiguous ranges, such as the TMP36's load regulation below and above 105 degC.
    Step {
        x: Value,
        below: Value,
        above: Value,
    },
}

impl Curve {
    /// The field's value at world value `w`.
    pub fn at(&self, w: f64) -> f64 {
        match self {
            Curve::Power {
                x,
                y,
                exponent,
                max,
            } => {
                let y = y.si.get() * libm::pow(w / x.si.get(), exponent.si.get());
                let max = max.si.get();
                // Not `f64::min`, which returns `max` for a NaN and so hides it from parse.
                if y > max { max } else { y }
            }
            Curve::Beta { x, y, beta } => {
                let inverse = 1.0 / (w + ZERO_C) - 1.0 / (x.si.get() + ZERO_C);
                y.si.get() * libm::exp(beta.si.get() * inverse)
            }
            Curve::SteinhartHart { y, a, b, c, d } => {
                let u = 1.0 / (w + ZERO_C);
                let exponent = a.si.get() + u * (b.si.get() + u * (c.si.get() + u * d.si.get()));
                y.si.get() * libm::exp(exponent)
            }
            Curve::Linear { x0, y0, x1, y1 } => {
                let (x0, y0) = (x0.si.get(), y0.si.get());
                let slope = (y1.si.get() - y0) / (x1.si.get() - x0);
                y0 + slope * (w - x0)
            }
            Curve::Step { x, below, above } => {
                if w > x.si.get() {
                    above.si.get()
                } else {
                    below.si.get()
                }
            }
        }
    }

    /// World values at which to check the field's value rule: the two ends of `[min, max]`, plus
    /// any interior stationary point of a polynomial curve.
    pub(crate) fn check_points(&self, min: f64, max: f64) -> Vec<f64> {
        let mut points = vec![min, max];
        if let Curve::SteinhartHart { b, c, d, .. } = self {
            let (b, c, d) = (b.si.get(), c.si.get(), d.si.get());
            let (u_lo, u_hi) = (1.0 / (max + ZERO_C), 1.0 / (min + ZERO_C));
            let mut push_u = |u: f64| {
                if u > u_lo && u < u_hi {
                    points.push(1.0 / u - ZERO_C);
                }
            };
            if d == 0.0 {
                if c != 0.0 {
                    push_u(-b / (2.0 * c));
                }
            } else {
                // Derivative of a + b*u + c*u^2 + d*u^3 is 3*d*u^2 + 2*c*u + b.
                let disc = c * c - 3.0 * b * d;
                if disc >= 0.0 {
                    let root = disc.sqrt();
                    push_u((-c - root) / (3.0 * d));
                    push_u((-c + root) / (3.0 * d));
                }
            }
        }
        points
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Curve::Power { .. } => "power",
            Curve::Beta { .. } => "beta",
            Curve::SteinhartHart { .. } => "steinhart_hart",
            Curve::Linear { .. } => "linear",
            Curve::Step { .. } => "step",
        }
    }
}

#[cfg(test)]
mod tests {
    use orbe_model::Time;

    use crate::finite::Finite;
    use crate::name::Ref;
    use crate::session::{Session, WorldChange};
    use crate::world::Quantity;

    const US: u64 = 1_000_000;

    /// 1 kohm from 5 V over a resistor on a world curve, 1 kohm at 0 °C to 2 kohm at 100 °C, at
    /// 25 °C to start. A set of 75 °C at 3 us moves the resistance from 1.25 kohm to 1.75 kohm
    /// at that picosecond, and the divider with it, with no lag.
    #[test]
    fn a_world_set_moves_a_driven_resistance_at_its_time() {
        let json = r#"{
          "version": 1,
          "seed": 0,
          "analysis": { "transient": { "stop_ps": 10000000, "max_step_ps": 1000000, "grid_ps": 1000000 } },
          "ground": "gnd",
          "nets": ["gnd", "vcc", "mid"],
          "world": { "temperature": { "value": 25.0, "unit": "degC" } },
          "parts": [
            { "name": "v1", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" },
              "voltage": { "value": 5.0, "unit": "V" } },
            { "name": "r1", "kind": "resistor", "pins": { "a": "vcc", "b": "mid" },
              "resistance": { "value": 1000.0, "unit": "ohm" },
              "ratings": { "power": null } },
            { "name": "rt", "kind": "resistor", "pins": { "a": "mid", "b": "gnd" },
              "resistance": {
                "kind": "world",
                "quantity": "temperature",
                "curve": {
                  "kind": "linear",
                  "x0": { "value": 0.0, "unit": "degC" },
                  "y0": { "value": 1000.0, "unit": "ohm" },
                  "x1": { "value": 100.0, "unit": "degC" },
                  "y1": { "value": 2000.0, "unit": "ohm" }
                }
              },
              "ratings": { "power": null } }
          ]
        }"#;
        let netlist = crate::netlist::parse(json.as_bytes()).unwrap();
        let mut session = Session::open(netlist).unwrap();
        let mid: Ref = "#net.mid".parse().unwrap();
        let read = |session: &Session| session.probe().unwrap().get(&mid).unwrap().get();
        let divider = |ohm: f64| 5.0 * ohm / (1000.0 + ohm);
        session.advance_to(Time::from_ps(2 * US));
        assert!(
            (read(&session) - divider(1250.0)).abs() < 1e-6,
            "{}",
            read(&session)
        );
        let applied = session
            .set(&WorldChange {
                quantity: Quantity::Temperature,
                at: Time::from_ps(3 * US),
                value: Finite::new(75.0).unwrap(),
            })
            .unwrap();
        assert_eq!(applied.at, Time::from_ps(3 * US));
        session.advance_to(Time::from_ps(3 * US - 1));
        assert!(
            (read(&session) - divider(1250.0)).abs() < 1e-6,
            "{}",
            read(&session)
        );
        session.advance_to(Time::from_ps(3 * US + 1));
        assert!(
            (read(&session) - divider(1750.0)).abs() < 1e-6,
            "{}",
            read(&session)
        );
        assert!(
            session.diagnostics().is_empty(),
            "{:?}",
            session.diagnostics()
        );
    }
}
