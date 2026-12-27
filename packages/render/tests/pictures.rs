//! Pictures of Blocks run in a session, each compared byte for byte with its golden PNG in
//! `tests/golden/`. `ORBE_BLESS=1` writes the goldens again. A picture is the same bytes on
//! every run and on any number of threads, which the first test checks too.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use orbe_render::{Input, Labels, Options, Pieces, View};
use orbe_session::viewer::Feed;
use orbe_session::{Command, Files, Live};
use serde_json::{Value, json};

const WIDTH: usize = 480;
const HEIGHT: usize = 360;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Ran {
    scene: Value,
    frame: Value,
    models: BTreeMap<String, Arc<[u8]>>,
}

/// The Block `block` opened in a session, with each of `lines` run, as `orbe render` sees it.
fn run(block: &str, lines: &[&str]) -> Ran {
    let dir = repo().join("blocks").join(block);
    let mut live = Live::new("t", Files::disk());
    let opened = live.run(&Command::Open(dir.join("scene.jsonc")));
    assert!(opened.ok(), "{}", opened.text());
    for line in lines {
        let command = Command::parse(line, &dir).unwrap().unwrap();
        let reply = live.run(&command);
        assert!(reply.ok(), "{line}: {}", reply.text());
    }
    let mut messages = Feed::default().join(&live).into_iter();
    Ran {
        scene: messages.next().expect("a scene"),
        frame: messages.next().unwrap_or(Value::Null),
        models: live.models(),
    }
}

fn picture(ran: &Ran, options: &Options) -> Vec<u8> {
    let input = Input {
        scene: &ran.scene,
        frame: &ran.frame,
        models: &ran.models,
        pins: &BTreeMap::new(),
    };
    let picture = orbe_render::render(&input, options).unwrap();
    assert_eq!(picture.notes, Vec::<String>::new());
    picture.png
}

fn options(view: View, labels: Labels) -> Options {
    Options {
        view,
        labels,
        pieces: Pieces::See,
        width: WIDTH,
        height: HEIGHT,
        threads: 4,
        ..Options::default()
    }
}

/// Compares `png` with the golden `name`, or writes it under `ORBE_BLESS`.
fn golden(name: &str, png: &[u8]) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("ORBE_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, png).unwrap();
        return;
    }
    let want = std::fs::read(&path).unwrap_or_default();
    if want != png {
        let got = std::env::temp_dir().join(format!("orbe-render-{name}.png"));
        std::fs::write(&got, png).unwrap();
        panic!(
            "{name}.png differs from its golden; the new picture is {}. Run ORBE_BLESS=1 on this test to write it, and look at the picture before you commit it",
            got.display()
        );
    }
}

#[test]
fn a_pressed_button_lights_the_led_the_same_on_every_run() {
    let ran = run("nano-button-led", &["press @btn1", "step 1000ms"]);
    let mut one = options(View::Iso, Labels::Parts);
    let first = picture(&ran, &one);
    one.threads = 1;
    assert!(
        picture(&ran, &one) == first,
        "one thread drew other bytes than four"
    );
    golden("nano-button-led-iso", &first);
}

#[test]
fn the_top_view_names_the_holes_each_wire_goes_into() {
    let ran = run("nano-button-led", &[]);
    golden(
        "nano-button-led-top-holes",
        &picture(&ran, &options(View::Top, Labels::Holes)),
    );
}

#[test]
fn a_screen_shows_its_pixels() {
    let ran = run("nano-lcd-st7789", &["step 1000ms"]);
    golden(
        "nano-lcd-st7789-iso",
        &picture(&ran, &options(View::Iso, Labels::None)),
    );
}

#[test]
fn a_ring_of_pixels_glows_in_its_colours() {
    let ran = run("nano-neopixel-ring", &["step 1000ms"]);
    golden(
        "nano-neopixel-ring-iso",
        &picture(&ran, &options(View::Iso, Labels::None)),
    );
}

/// The knob's band over two of its LEDs, as a session's build would write them, lit by `rgb`.
fn band(rgb: [[u8; 3]; 2]) -> Ran {
    let model = |id: &str| std::fs::read(repo().join(format!("parts/{id}/{id}.glb"))).unwrap();
    let still = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
    let led = |channel: usize, x: f64| {
        let mut matrix = still.map(f64::from);
        (matrix[12], matrix[13], matrix[14]) = (x, -31.0, 12.5);
        json!({ "path": format!("knob.px{channel}"), "part": "led", "on": { "instance": 0 }, "matrix": matrix,
            "glows": [{ "node": "lens", "by": { "kind": "pixel", "channel": channel } }] })
    };
    let lamp = |instance: usize, x: f64| json!({ "instance": instance, "node": "lens", "at": [x, -32.5, 13.0], "way": [0.0, -1.0, 0.0], "reach": 6.7 });
    Ran {
        scene: json!({
            "parts": { "knob": { "model": "knob.glb" }, "led": { "model": "led.glb" } },
            "built": {
                "instances": [{ "path": "knob", "part": "knob", "matrix": still }, led(0, -8.0), led(1, 8.0)],
                "diffuse": [{ "instance": 0, "node": "band", "share": 0.9, "lamps": [lamp(1, -8.0), lamp(2, 8.0)] }],
                "boxes": [{ "min": [-33.0, 0.0, -33.0], "max": [33.0, 26.0, 33.0] }],
            },
        }),
        frame: json!({ "pixel_rgb": rgb }),
        models: BTreeMap::from([
            ("knob.glb".to_string(), Arc::from(model("jc3636k718"))),
            ("led.glb".to_string(), Arc::from(model("ws2812e-1313"))),
        ]),
    }
}

/// The band mixes the colours of the LEDs behind it, and one that is off adds nothing.
#[test]
fn a_milky_band_mixes_the_leds_behind_it() {
    let front = options(View::Front, Labels::None);
    let two = picture(&band([[255, 60, 0], [0, 60, 255]]), &front);
    let off = picture(&band([[0; 3]; 2]), &front);
    golden("milky-band", &two);
    golden("milky-band-off", &off);
}

/// A slide switch's knob stands at the end its param names, and at its own value before a frame.
/// Its model draws it halfway.
#[test]
fn a_slide_switchs_knob_stands_where_its_param_says() {
    let switch = "slide-switch-ss12d00";
    let glb = std::fs::read(repo().join(format!("parts/{switch}/{switch}.glb"))).unwrap();
    let still = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
    let drawn = |value: f64, frame: Value| {
        let ran = Ran {
            scene: json!({
                "parts": { "switch": { "model": "switch.glb" } },
                "built": {
                    "instances": [{ "path": "sw1", "part": "switch", "matrix": still }],
                    "sliders": [{ "instance": 0, "node": "knob", "delta": [0.002, 0.0, 0.0], "min": 1, "max": 3, "channel": 0, "value": value }],
                    "boxes": [{ "min": [-4.25, -3.7, -1.85], "max": [4.25, 6.5, 1.85] }],
                },
            }),
            frame,
            models: BTreeMap::from([("switch.glb".to_string(), Arc::from(glb.clone()))]),
        };
        picture(&ran, &options(View::Front, Labels::None))
    };
    let [one, three] = [1.0, 3.0].map(|to| drawn(1.0, json!({ "params": [to] })));
    let halfway = drawn(2.0, Value::Null);
    assert!(one != three && one != halfway && three != halfway);
    assert!(drawn(1.0, Value::Null) == one && drawn(3.0, Value::Null) == three);
}

#[test]
fn a_card_is_clear_around_the_part() {
    let ran = run("nano-button-led", &[]);
    let card = Options {
        card: true,
        labels: Labels::None,
        ..options(View::Iso, Labels::None)
    };
    golden("nano-button-led-card", &picture(&ran, &card));
}
