//! A round 466 by 466 CO5300 screen beside an ESP32-S3, with the programs of
//! `packages/engine/tests/firmware/esp32s3/arduino/stock` that draw on it through Espressif's
//! `esp_lcd_co5300` and through Arduino_GFX. Each prints a line once a step shows, and each test
//! reads what a person sees on the glass then.

use orbe_engine::blob::{Blobs, Sha256};
use orbe_engine::diagnostic::{Diagnostic, Feature, ProtocolRule};
use orbe_engine::display::light;
use orbe_engine::name::Name;
use orbe_engine::{SerialCursor, Session, Status};
use orbe_model::Time;
use serde_json::{Value, json};

use crate::runs::common::repo;

const MS: u64 = 1_000_000_000;
const SIDE: usize = 466;
const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];
const BLACK: [u8; 3] = [0; 3];

struct Board {
    session: Session,
    serial: SerialCursor,
    text: String,
}

impl Board {
    fn new(sketch: &str) -> Board {
        let mut blobs = Blobs::new();
        let mut blob = |bytes: Vec<u8>| {
            let named = json!({ "sha256": Sha256::of(&bytes).to_string(), "bytes": bytes.len() });
            blobs.add(bytes.into());
            named
        };
        let fixtures = repo("packages/scene/tests/fixtures");
        let fixture = |file: String| orbe_scratch::program(&fixtures.join(file));
        let mut flash = [
            (0x8000, "esp32s3-stock-blink/partitions.bin".to_string()),
            (0x1_0000, format!("esp32s3-stock-{sketch}/app.bin")),
        ]
        .map(|(offset, file)| {
            let mut region = blob(fixture(file));
            region["offset"] = json!(offset);
            region
        });
        let rom = blob(std::fs::read(repo("packages/scene/rom/esp32s3_rev0_rom.elf")).unwrap());

        let path = "packages/engine/tests/circuits/esp32s3-screen/netlist.json";
        let mut netlist: Value =
            serde_json::from_slice(&std::fs::read(repo(path)).unwrap()).unwrap();
        let [_, chip, screen] = &mut netlist["parts"].as_array_mut().unwrap()[..] else {
            panic!("{path} has a supply, a chip and a screen");
        };
        chip["pins"] = json!({
            "VCC": "v3v3", "GND": "gnd", "GPIO12": "cs", "GPIO38": "sclk", "GPIO4": "d0",
            "GPIO5": "d1", "GPIO6": "d2", "GPIO7": "d3", "GPIO1": "rst", "GPIO13": "te",
        });
        chip["rom"] = rom;
        chip["firmware"]["flash"] = json!(flash.each_mut().map(|region| region.take()));
        chip.as_object_mut().unwrap().remove("console");
        screen["kind"] = json!("co5300");
        screen["pins"].as_object_mut().unwrap().remove("BLK");
        screen["glass"] = json!({ "x": 6, "y": 0, "width": SIDE, "height": SIDE });
        netlist["nets"]
            .as_array_mut()
            .unwrap()
            .retain(|net| net != "blk");
        let json = serde_json::to_vec(&netlist).unwrap();
        Board {
            session: Session::open_json(&json, &blobs).unwrap(),
            serial: SerialCursor::default(),
            text: String::new(),
        }
    }

    /// Runs until the sketch has printed a line that starts with `line`, and gives the rest of it.
    fn wait_for(&mut self, line: &str) -> String {
        for _ in 0..1000 {
            let found = (self.text.split_inclusive('\n'))
                .filter_map(|said| said.strip_suffix('\n')?.strip_prefix(line))
                .next();
            if let Some(rest) = found {
                return rest.trim().to_string();
            }
            let to = Time::from_ps(self.session.now().as_ps() + 5 * MS);
            let status = self.session.advance_to(to);
            assert!(
                !matches!(status, Status::Faulted),
                "{:?}",
                self.session.fault()
            );
            let (bytes, cursor) = self.session.serial_since(self.serial).unwrap();
            self.text
                .extend(bytes.iter().map(|byte| char::from(byte.byte)));
            self.serial = cursor;
        }
        panic!("the sketch never printed {line:?}: {}", self.text);
    }

    /// Red, green and blue at each column and row of `at`.
    fn seen<const N: usize>(&self, at: [(usize, usize); N]) -> [[u8; 3]; N] {
        let screen = Name::new("lcd1").unwrap();
        let pixels = self.session.display(&screen).unwrap().pixels();
        at.map(|(x, y)| pixels[(y * SIDE + x) * 4..][..3].try_into().unwrap())
    }

    /// The middle of each quarter of the glass, from the top left, and the pixels beside its
    /// centre.
    fn quarters(&self) -> [[u8; 3]; 8] {
        let middles = self.seen([(116, 116), (349, 116), (116, 349), (349, 349)]);
        let centre = self.seen([(232, 232), (233, 232), (232, 233), (233, 233)]);
        std::array::from_fn(|k| if k < 4 { middles[k] } else { centre[k - 4] })
    }

    fn light(&self) -> f64 {
        let screen = Name::new("lcd1").unwrap();
        light(&self.session.display(&screen).unwrap().panel(), None)
    }

    /// What the screen warned of so far.
    fn warned(&self) -> (Vec<ProtocolRule>, Vec<Feature>) {
        let (mut rules, mut features) = (Vec::new(), Vec::new());
        for diagnostic in self.session.diagnostics() {
            match diagnostic {
                Diagnostic::ChipProtocol { rule, .. } => rules.push(rule),
                Diagnostic::ChipUnmodeledFeature { feature, .. } => features.push(feature),
                other => panic!("{other:?}"),
            }
        }
        (rules, features)
    }
}

const PICTURE: [[u8; 3]; 8] = [RED, GREEN, BLUE, WHITE, RED, GREEN, BLUE, WHITE];

#[test]
fn a_picture_through_esp_lcd_shows_dims_sleeps_and_survives_a_reset() {
    let mut board = Board::new("co5300lcd");
    board.wait_for("picture");
    assert_eq!(board.quarters(), PICTURE);
    assert_eq!(board.light(), 1.0);
    let on: u32 = board.wait_for("te on").parse().unwrap();
    assert!((5..=7).contains(&on), "{on} pulses in 100 ms");
    assert_eq!(board.wait_for("te off"), "0");
    board.wait_for("half light");
    assert_eq!(board.light(), 0.5);
    board.wait_for("asleep");
    assert_eq!(board.quarters(), [BLACK; 8]);
    board.wait_for("awake");
    assert_eq!(board.quarters(), PICTURE);
    assert_eq!(board.light(), 1.0, "its start sets the brightness again");
    board.wait_for("cut off");
    assert_eq!(board.quarters(), [BLACK; 8]);
    board.wait_for("started again");
    assert_eq!(board.quarters(), PICTURE);
    assert_eq!(board.warned(), (vec![], vec![]));
    board.wait_for("odd place");
    let square = board.seen([(101, 51), (103, 53), (100, 51), (104, 53), (101, 54)]);
    assert_eq!(square, [WHITE, WHITE, RED, RED, RED]);
    assert_eq!(board.warned(), (vec![ProtocolRule::OddWindow], vec![]));
}

/// Arduino_GFX sends a rectangle in the window it was asked for, odd or not, and text a dot at a
/// time. It turns the picture with `MADCTL` bits the sheet does not have.
#[test]
fn a_picture_through_arduino_gfx_shows_and_a_turned_one_warns() {
    let mut board = Board::new("co5300gfx");
    board.wait_for("picture");
    // Its `RGB565_GREEN` is the web's darker green.
    let picture = PICTURE.map(|colour| if colour == GREEN { [0, 130, 0] } else { colour });
    assert_eq!(board.quarters(), picture);
    assert_eq!(board.warned(), (vec![ProtocolRule::OddWindow], vec![]));
    assert_eq!(board.light(), 192.0 / 256.0);
    board.wait_for("half light");
    assert_eq!(board.light(), 0.5);
    board.wait_for("asleep");
    assert_eq!(board.quarters(), [BLACK; 8]);
    board.wait_for("awake");
    assert_eq!(board.quarters(), picture);
    board.wait_for("text");
    // The left post and the bar of the "H" at (180, 220), four dots a pixel of its font.
    let letter = board.seen([(181, 221), (181, 247), (190, 234), (190, 222), (179, 234)]);
    assert_eq!(letter, [WHITE, WHITE, WHITE, BLACK, BLACK]);
    assert_eq!(board.warned(), (vec![ProtocolRule::OddWindow], vec![]));
    board.wait_for("turned");
    assert_eq!(
        board.warned(),
        (vec![ProtocolRule::OddWindow], vec![Feature::PanelMode])
    );
}
