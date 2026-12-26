//! Each number here has a closed form. The errors print with `--nocapture`, and the limits
//! hold the trial's own solver. With `--features rapier` the same cases print Rapier's errors.

use std::f64::consts::{PI, TAU};

use orbe_motion::math::{IDENTITY, V3, about};
use orbe_motion::{
    Body, Contact, Drive, DriveKind, Engine, GRAVITY, In, Joint, Model, Out, Pin, Plane, Rig,
};

const FLAT: Joint = Joint::Turn {
    range: None,
    friction: 0.0,
};

fn body(name: &str, parent: Option<usize>, at: V3, mass: f64, com: V3) -> Body {
    let small = |v: f64| [[v, 0.0, 0.0], [0.0, v, 0.0], [0.0, 0.0, v]];
    Body {
        name: name.into(),
        parent,
        joint: FLAT,
        at,
        turn: IDENTITY,
        mass,
        com,
        inertia: small(mass * 1e-6),
        contacts: Vec::new(),
        parts: Vec::new(),
    }
}

/// Z along the world's -Y, so a turn about it swings in the XZ plane, X towards Z.
fn upright() -> [[f64; 3]; 3] {
    about([1.0, 0.0, 0.0], PI / 2.0)
}

fn model(engine: Engine, bodies: Vec<Body>) -> Model {
    Model {
        engine,
        tick_us: 500,
        steps: 2,
        bodies,
        pins: Vec::new(),
        ground: Vec::new(),
        drives: Vec::new(),
    }
}

fn engines() -> Vec<Engine> {
    let mut all = vec![Engine::Own];
    if cfg!(feature = "rapier") {
        all.push(Engine::Rapier);
    }
    all
}

/// Prints an error in percent and holds the own solver to `limit`.
fn hold(what: &str, engine: Engine, got: f64, want: f64, limit: f64) {
    let error = 100.0 * (got - want) / want;
    println!("{engine:?} {what}: {got:.6} for {want:.6}, {error:+.3} %");
    assert!(
        engine != Engine::Own || error.abs() <= limit,
        "{what} is off by {error} %"
    );
}

fn servo(command: f64, volts: f64) -> In {
    In::Servo {
        command_deg: Some(command),
        volts,
    }
}

fn with_servo(mut model: Model) -> Rig {
    let kind = DriveKind::Servo { zero_deg: 90.0 };
    model.drives.push(Drive {
        part: "servo".into(),
        body: 0,
        kind,
    });
    Rig::new(model).expect("a rig")
}

#[test]
fn a_pendulum_swings_at_its_exact_period() {
    for engine in engines() {
        // Released level, 100 mm long. The exact period of a 90 degree swing takes the
        // arithmetic-geometric mean of 1 and cos 45 degrees.
        let mut arm = body("arm", None, [0.0; 3], 0.05, [0.1, 0.0, 0.0]);
        arm.turn = upright();
        let length = (0.1 * 0.1 + 1e-6) / 0.1;
        let (mut a, mut g) = (1.0_f64, 0.5_f64.sqrt());
        for _ in 0..6 {
            (a, g) = ((a + g) / 2.0, (a * g).sqrt());
        }
        let period = TAU * (length / GRAVITY).sqrt() / a;
        let mut rig = Rig::new(model(engine, vec![arm])).expect("a rig");
        let mut returns = Vec::new();
        let mut last = -1.0;
        for tick in 1..12_000 {
            rig.tick(&[]);
            let v = rig.readings()[0].joint[1];
            if last > 0.0 && v <= 0.0 {
                returns.push((tick as f64 - v / (v - last)) * 5e-4);
            }
            last = v;
        }
        let swings = returns.len() as f64;
        hold(
            "pendulum period",
            engine,
            returns[returns.len() - 1] / swings,
            period,
            0.2,
        );
    }
}

#[test]
fn a_servo_turns_stalls_and_draws_as_its_sheet_says() {
    for engine in engines() {
        let free = |engine| {
            let mut horn = body("horn", None, [0.0; 3], 0.001, [0.0; 3]);
            horn.turn = IDENTITY;
            with_servo(model(engine, vec![horn]))
        };
        let mut rig = free(engine);
        let run = |rig: &mut Rig, ticks: usize, input: In| {
            let mut out = Vec::new();
            for _ in 0..ticks {
                out = rig.tick(&[input]);
            }
            let Out::Servo { deg, amps, stalled } = out[0] else {
                panic!("a servo")
            };
            (deg, amps, stalled)
        };
        run(&mut rig, 4_000, servo(10.0, 4.8));
        let from = run(&mut rig, 200, servo(170.0, 4.8)).0;
        let (to, amps, _) = run(&mut rig, 200, servo(170.0, 4.8));
        hold("servo speed, deg/s", engine, (to - from) / 0.1, 500.0, 0.5);
        hold("servo running current, A", engine, amps, 0.140, 0.5);
        // 1.8 kgf*cm is 180 g at 100 mm. A little less climbs, a little more does not.
        for (grams, climbs) in [(175.0, true), (185.0, false)] {
            let mut arm = body("arm", None, [0.0; 3], grams / 1e3, [0.1, 0.0, 0.0]);
            arm.turn = upright();
            let mut rig = with_servo(model(engine, vec![arm]));
            let (deg, amps, stalled) = run(&mut rig, 8_000, servo(120.0, 4.8));
            println!("{engine:?} {grams} g: {deg:.1} deg, {amps:.3} A, stalled {stalled}");
            assert!(
                engine != Engine::Own || climbs == (deg > 90.0),
                "{grams} g at {deg}"
            );
        }
    }
}

#[test]
fn a_four_bar_loop_stays_shut_and_follows_its_geometry() {
    for engine in engines() {
        // Crank 20, rod 60, rocker 40 and base 60 mm, all drawn at a right-angled crank.
        let (crank, rod, rocker, base) = (0.02, 0.06, 0.04, 0.06);
        // Where the rocker's end is for a crank angle, by the two circles that meet there.
        let far = |angle: f64| -> [f64; 2] {
            let p = [crank * libm::cos(angle), crank * libm::sin(angle)];
            let d = [base - p[0], -p[1]];
            let length = libm::hypot(d[0], d[1]);
            let a = (rod * rod - rocker * rocker + length * length) / (2.0 * length);
            let h = (rod * rod - a * a).sqrt();
            let u = [d[0] / length, d[1] / length];
            [p[0] + a * u[0] - h * u[1], p[1] + a * u[1] + h * u[0]]
        };
        let start = far(PI / 2.0);
        let at = |x: f64, z: f64| about([0.0, 0.0, 1.0], libm::atan2(z, x));
        let mut a = body("crank", None, [0.0; 3], 0.002, [crank / 2.0, 0.0, 0.0]);
        a.turn = orbe_motion::math::compose(&upright(), &at(0.0, 1.0));
        let mut b = body(
            "rod",
            Some(0),
            [crank, 0.0, 0.0],
            0.003,
            [rod / 2.0, 0.0, 0.0],
        );
        let lean = libm::atan2(start[1] - crank, start[0]) - PI / 2.0;
        b.turn = about([0.0, 0.0, 1.0], lean);
        let mut c = body(
            "rocker",
            None,
            [base, 0.0, 0.0],
            0.02,
            [rocker / 2.0, 0.0, 0.0],
        );
        c.turn = orbe_motion::math::compose(&upright(), &at(start[0] - base, start[1]));
        let mut loops = model(engine, vec![a, b, c]);
        loops.pins.push(Pin {
            a: Some(1),
            at_a: [rod, 0.0, 0.0],
            b: Some(2),
            at_b: [rocker, 0.0, 0.0],
        });
        let mut rig = with_servo(loops);
        let mut worst = 0.0_f64;
        let mut off = 0.0_f64;
        for tick in 0..8_000 {
            let command = if tick / 1_000 % 2 == 0 { 130.0 } else { 50.0 };
            rig.tick(&[servo(command, 4.8)]);
            let now = rig.readings();
            let end = |i: usize, length: f64| {
                let [x, y, z, w] = now[i].turn;
                // The frame's X axis.
                let axis = [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * z - w * y)];
                [
                    now[i].at[0] + length * axis[0],
                    now[i].at[2] + length * axis[1],
                ]
            };
            let (p, q) = (end(1, rod), end(2, rocker));
            worst = worst.max(libm::hypot(p[0] - q[0], p[1] - q[1]));
            let want = far(PI / 2.0 + now[0].joint[0]);
            off = off.max(libm::hypot(q[0] - want[0], q[1] - want[1]));
        }
        println!(
            "{engine:?} loop gap {:.2} um, end off by {:.2} um",
            worst * 1e6,
            off * 1e6
        );
        assert!(engine != Engine::Own || (worst < 2e-5 && off < 3e-5));
    }
}

/// A 200 g cart on four 20 mm wheels, its back axle turned by `torque` through a stiff shaft.
fn cart(engine: Engine, slope_deg: f64, mu: f64, amps: f64) -> f64 {
    let tilt = about([0.0, 1.0, 0.0], -slope_deg.to_radians());
    let mut chassis = body("cart", None, [0.0; 3], 0.2, [0.0, 0.0, 0.0]);
    let normal = [tilt[0][2], tilt[1][2], tilt[2][2]];
    chassis.at = normal.map(|n| n * 0.02);
    chassis.turn = tilt;
    chassis.joint = Joint::Loose;
    chassis.inertia = [[1e-4, 0.0, 0.0], [0.0, 1e-4, 0.0], [0.0, 0.0, 1e-4]];
    let mut bodies = vec![chassis];
    for (name, x) in [("back", -0.05), ("front", 0.05)] {
        let mut axle = body(name, Some(0), [x, 0.0, 0.0], 0.02, [0.0; 3]);
        // The axle along the cart's Y, so a positive turn rolls it forward.
        axle.turn = about([1.0, 0.0, 0.0], -PI / 2.0);
        axle.inertia = [[4e-6, 0.0, 0.0], [0.0, 4e-6, 0.0], [0.0, 0.0, 4e-6]];
        axle.contacts = [-0.03, 0.03]
            .map(|y| Contact::Rim {
                at: [0.0, 0.0, y],
                radius: 0.02,
            })
            .to_vec();
        bodies.push(axle);
    }
    let mut all = model(engine, bodies);
    all.ground.push(Plane {
        normal,
        offset: 0.0,
        friction: mu,
    });
    let motor = DriveKind::Motor {
        ratio: 1.0,
        constant: 1.0,
        inertia: 0.0,
        friction: 0.0,
    };
    all.drives.push(Drive {
        part: "motor".into(),
        body: 1,
        kind: motor,
    });
    let mut rig = Rig::new(all).expect("a rig");
    let along = |rig: &Rig| {
        let at = rig.readings()[0].at;
        at[0] * tilt[0][0] + at[2] * tilt[2][0]
    };
    // It settles, then the acceleration comes from two equal times.
    let run = |rig: &mut Rig| (0..400).for_each(|_| drop(rig.tick(&[In::Motor { amps }])));
    run(&mut rig);
    let a = along(&rig);
    run(&mut rig);
    let b = along(&rig);
    run(&mut rig);
    (along(&rig) - 2.0 * b + a) / 0.04
}

#[test]
fn a_cart_rolls_climbs_and_slips_as_the_formulas_say() {
    for engine in engines() {
        // 240 g, and each axle's 4e-6 kg*m^2 counts as 10 g more at a 20 mm rim.
        let rolling = 0.24 + 2.0 * 4e-6 / (0.02 * 0.02);
        hold(
            "cart on the flat, m/s2",
            engine,
            cart(engine, 0.0, 0.8, 0.004),
            0.2 / rolling,
            0.5,
        );
        let pull = 0.24 * GRAVITY * libm::sin(10.0_f64.to_radians());
        let climb = (0.5 - pull) / rolling;
        hold(
            "cart up 10 degrees, m/s2",
            engine,
            cart(engine, 10.0, 0.8, 0.01),
            climb,
            0.5,
        );
        // Too much torque for the grip: the back wheels spin and push with mu times their load.
        // The motor's 50 mN*m also presses the back axle down, by itself over the wheelbase.
        // The free front axle rolls along and counts as 10 g.
        let mu = 0.3;
        let back = 0.24 * GRAVITY / 2.0 + 0.05 / 0.1;
        let a = mu * back / (0.24 + 0.01);
        hold(
            "cart slipping, m/s2",
            engine,
            cart(engine, 0.0, mu, 0.05),
            a,
            1.0,
        );
    }
}

#[test]
fn a_run_ends_on_the_same_bits_on_every_target() {
    for engine in engines() {
        let mut arm = body("arm", None, [0.0; 3], 0.05, [0.1, 0.0, 0.0]);
        arm.turn = upright();
        let mut load = body("load", Some(0), [0.1, 0.0, 0.0], 0.03, [0.03, 0.0, 0.0]);
        load.contacts.push(Contact::Point([0.03, 0.0, 0.0]));
        let mut model = model(engine, vec![arm, load]);
        model.ground.push(Plane {
            normal: [0.0, 0.0, 1.0],
            offset: -0.05,
            friction: 0.5,
        });
        let mut rig = with_servo(model);
        let mut mixed = 0_u64;
        for tick in 0..4_000 {
            rig.tick(&[servo(if tick / 700 % 2 == 0 { 140.0 } else { 60.0 }, 4.8)]);
            for reading in rig.readings() {
                for v in reading.at.iter().chain(&reading.joint) {
                    mixed = mixed.rotate_left(7) ^ v.to_bits();
                }
            }
        }
        println!("{engine:?} bits {mixed:#018x}");
        assert!(engine != Engine::Own || mixed == 0x8553_55cb_4841_06fe);
    }
}
