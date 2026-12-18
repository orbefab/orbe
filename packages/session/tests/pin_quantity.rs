//! A quantity on a pin is read on a part. The hint names parts that report that quantity.

use std::path::{Path, PathBuf};

use orbe_scene::Files;
use orbe_session::{
    Code, Command, Error, Files as SessionFiles, Live, Ref, Target, model_reports, resolve,
};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn decide(block: &str, reference: &str) -> Result<Target, Error> {
    let scene = repo().join("blocks").join(block).join("scene.jsonc");
    let net = orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|found| {
        panic!(
            "{block} did not read: {}",
            found
                .iter()
                .map(|d| d.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        )
    });
    let reported = model_reports(&net.json, &net.blobs);
    let reports = |engine: &str| reported.get(engine).cloned().unwrap_or_default();
    let parsed = Ref::parse(reference).unwrap();
    resolve(&net.refs, &parsed, &reports)
}

fn refusal(block: &str, reference: &str) -> Error {
    match decide(block, reference) {
        Ok(target) => panic!("{reference} resolved: {target:?}"),
        Err(error) => {
            assert_eq!(error.code, Code::UnknownRef, "{error:?}");
            error
        }
    }
}

/// The message a quantity after a pin keeps.
fn quantity_message(reference: &str) -> String {
    format!(
        "{reference}: `nano.D9` is a pin, read as `@nano.D9`, and a quantity such as current is read on a part"
    )
}

/// `level` and `voltage`, in any case. The text after the ref is the same for each.
fn pin_read(reference: &str, pin: &str) -> String {
    format!("{reference}: `{pin}` is a pin, read as `@{pin}`.")
}

/// Every other word. The same text for each, so it says nothing about the word that was asked.
fn pin_only(reference: &str, pin: &str) -> String {
    format!(
        "{} `orbe part <ID>` lists what a part reads.",
        pin_read(reference, pin)
    )
}

fn assert_never_unread(error: &Error) {
    assert!(
        !error.message.contains("not something orbe reads"),
        "{error:?}"
    );
    assert!(
        !error.hint.contains("not something orbe reads"),
        "{error:?}"
    );
    assert!(!error.message.contains("reads its level"), "{error:?}");
    assert!(!error.hint.contains("reads its level"), "{error:?}");
}

fn hint(block: &str, reference: &str) -> String {
    refusal(block, reference).hint
}

fn listed(hint: &str) -> Vec<&str> {
    hint.split("; ")
        .filter(|entry| entry.starts_with('`'))
        .collect()
}

fn reports(entry: &str, quantity: &str) -> bool {
    let Some(rest) = entry.split("reports ").nth(1) else {
        return false;
    };
    rest.replace(" and ", ", ")
        .split(',')
        .any(|word| word.trim() == quantity)
}

#[test]
fn a_pin_quantity_names_only_parts_that_report_it_and_caps_the_list() {
    let ib = hint("nano-shift-leds", "@nano.D9.ib");
    assert_eq!(ib, "no part in this scene reports `ib`");

    let iout = hint("nano-shift-leds", "@nano.D9.iout");
    let parts = listed(&iout);
    assert!(!parts.is_empty(), "{iout}");
    assert!(parts.len() <= 5, "{iout}");
    assert!(parts.iter().all(|entry| reports(entry, "iout")), "{iout}");
    assert!(iout.contains("`nano.regulator`"), "{iout}");
    assert!(!iout.contains("`led1`"), "{iout}");
    assert!(!iout.contains("`r1`"), "{iout}");

    let current = hint("nano-shift-leds", "@nano.D9.i");
    let parts = listed(&current);
    assert_eq!(parts.len(), 5, "{current}");
    assert!(parts.iter().all(|entry| reports(entry, "i")), "{current}");
    assert!(current.contains("and "), "{current}");
    assert!(current.ends_with(" more"), "{current}");
    assert!(!current.contains("reports ib"), "{current}");
}

#[test]
fn a_pin_quantity_includes_a_nested_part_and_lists_the_pins_part_first() {
    let current = hint("nano-keypad", "@nano.D9.i");
    assert_ne!(current, "no part in this scene reports a quantity");
    assert!(current.contains("`nano.led_l` reports"), "{current}");
    assert!(listed(&current).len() <= 5, "{current}");
    assert!(
        listed(&current).iter().all(|entry| reports(entry, "i")),
        "{current}"
    );

    let owned = hint("nano-keypad", "@nano.led_l.anode.i");
    assert!(owned.starts_with("`nano.led_l` reports"), "{owned}");
    assert!(reports(listed(&owned)[0], "i"), "{owned}");

    let fade = hint("nano-led-fade", "@nano.D9.i");
    let shown = listed(&fade);
    assert!(shown.len() <= 5, "{fade}");
    assert!(shown.iter().all(|entry| reports(entry, "i")), "{fade}");
    let names: Vec<&str> = shown
        .iter()
        .map(|entry| entry.split('`').nth(1).unwrap_or(""))
        .collect();
    let at = |part: &str| names.iter().position(|name| *name == part);
    let nested = names.iter().position(|name| name.starts_with("nano."));
    assert!(
        matches!(
            (at("r1"), at("led1"), nested),
            (Some(r1), Some(led1), Some(nested)) if r1 < nested && led1 < nested
        ),
        "{fade}"
    );

    let fade_led = hint("nano-led-fade", "@nano.led_l.anode.i");
    assert!(fade_led.starts_with("`nano.led_l` reports"), "{fade_led}");
}

#[test]
fn an_rgb_led_hint_omits_brightness_that_get_cannot_read() {
    let hint = hint("nano-rgb-led", "@rgb.foo");
    assert!(!hint.contains("brightness"), "{hint}");
    assert!(hint.contains("blue"), "{hint}");

    let dir = repo().join("blocks/nano-rgb-led");
    let mut live = Live::new("rgb-hint", SessionFiles::disk());
    let opened = live.run(&Command::parse("open", &dir).unwrap().unwrap());
    assert!(opened.ok(), "{}", opened.text());
    let brightness = live.run(
        &Command::parse("get @rgb.brightness", Path::new(""))
            .unwrap()
            .unwrap(),
    );
    assert!(!brightness.ok(), "{}", brightness.text());
    assert!(
        brightness.text().contains("is 3 engine parts"),
        "{}",
        brightness.text()
    );
    let die = live.run(
        &Command::parse("get @rgb.blue.i", Path::new(""))
            .unwrap()
            .unwrap(),
    );
    assert!(die.ok(), "{}", die.text());
}

/// A quantity after a pin keeps the scene hint. `level` and `voltage` name the pin, in any
/// case. Every other word names the pin and `orbe part`, and nothing else. A pin with no
/// level says the same, and no message claims the pin reads a level.
#[test]
fn a_word_after_a_pin_is_a_quantity_a_pin_word_or_a_part_pointer() {
    let current = refusal("nano-led-fade", "@nano.D9.i");
    assert_eq!(current.message, quantity_message("@nano.D9.i"));
    assert_eq!(
        current.hint,
        "`r1` reports i, v and p; `led1` reports i, v and p; `nano.c_usb_a` reports i, v and p; `nano.diode` reports i, v and p; `nano.led_l` reports i, v and p; and 7 more"
    );
    assert_never_unread(&current);

    let deeper = refusal("nano-led-fade", "@nano.D9.i.x");
    assert_eq!(deeper.message, quantity_message("@nano.D9.i.x"));
    assert_eq!(deeper.hint, current.hint);
    assert_never_unread(&deeper);

    // `I` is the quantity `i`, so the hint names the same parts.
    let upper = refusal("nano-led-fade", "@nano.D9.I");
    assert_eq!(upper.message, quantity_message("@nano.D9.I"));
    assert_eq!(upper.hint, current.hint);
    assert!(upper.hint.contains("reports i"), "{upper:?}");
    assert_never_unread(&upper);

    let hints = [
        ("ib", "no part in this scene reports `ib`"),
        ("iout", "`nano.regulator` reports iin, iout and p"),
        (
            "p",
            "`r1` reports i, v and p; `led1` reports i, v and p; `nano.c_usb_a` reports i, v and p; `nano.diode` reports i, v and p; `nano.led_l` reports i, v and p; and 8 more",
        ),
        (
            "v",
            "`r1` reports i, v and p; `led1` reports i, v and p; `nano.c_usb_a` reports i, v and p; `nano.diode` reports i, v and p; `nano.led_l` reports i, v and p; and 7 more",
        ),
    ];
    for (word, hint) in hints {
        let error = refusal("nano-led-fade", &format!("@nano.D9.{word}"));
        assert_eq!(error.message, quantity_message(&format!("@nano.D9.{word}")));
        assert_eq!(error.hint, hint, "{word}");
        assert_never_unread(&error);
    }

    let pin = decide("nano-led-fade", "@nano.D9").expect("@nano.D9 is a pin");
    assert!(
        matches!(pin, Target::Pin { ref pin, .. } if pin == "D9"),
        "{pin:?}"
    );

    let part = refusal("nano-led-fade", "@led1.foo");
    assert_eq!(
        part.message,
        "@led1.foo: `led1` has no pin or part named `foo`"
    );
    assert_eq!(
        part.hint,
        "pins: anode, cathode; quantities: i, v, p; brightness"
    );
    assert_never_unread(&part);

    for word in [
        "brightness",
        "Brightness",
        "lit",
        "LIT",
        "high",
        "digit",
        "hz",
        "color",
        "foo",
    ] {
        let reference = format!("@nano.D9.{word}");
        let error = refusal("nano-led-fade", &reference);
        assert_eq!(error.message, pin_only(&reference, "nano.D9"), "{word}");
        assert!(error.hint.is_empty(), "{word}: {error:?}");
        assert_never_unread(&error);
    }

    let nested = refusal("nano-led-fade", "@nano.D9.foo.bar");
    assert_eq!(nested.message, pin_only("@nano.D9.foo.bar", "nano.D9"));
    assert!(nested.hint.is_empty(), "{nested:?}");
    assert_never_unread(&nested);

    let position = refusal("nano-joystick", "@nano.A0.position");
    assert_eq!(position.message, pin_only("@nano.A0.position", "nano.A0"));
    assert!(position.hint.is_empty(), "{position:?}");
    assert_never_unread(&position);

    let level = refusal("nano-led-fade", "@nano.D9.level");
    let level_case = refusal("nano-led-fade", "@nano.D9.Level");
    assert_eq!(level.message, pin_read("@nano.D9.level", "nano.D9"));
    assert_eq!(level_case.message, pin_read("@nano.D9.Level", "nano.D9"));
    assert_eq!(
        level.message.trim_start_matches("@nano.D9.level"),
        level_case.message.trim_start_matches("@nano.D9.Level"),
    );
    assert!(level.hint.is_empty() && level_case.hint.is_empty());
    assert_never_unread(&level);
    assert_never_unread(&level_case);

    for word in ["voltage", "Voltage"] {
        let reference = format!("@nano.D9.{word}");
        let error = refusal("nano-led-fade", &reference);
        assert_eq!(error.message, pin_read(&reference, "nano.D9"), "{word}");
        assert!(error.hint.is_empty(), "{error:?}");
        assert_never_unread(&error);
    }

    // `@nano.GND` prints a voltage and no level. The reply still only names the pin.
    let gnd_level = refusal("nano-led-fade", "@nano.GND.level");
    assert_eq!(gnd_level.message, pin_read("@nano.GND.level", "nano.GND"));
    assert!(gnd_level.hint.is_empty(), "{gnd_level:?}");
    assert_never_unread(&gnd_level);

    let gnd_foo = refusal("nano-led-fade", "@nano.GND.foo");
    assert_eq!(gnd_foo.message, pin_only("@nano.GND.foo", "nano.GND"));
    assert!(gnd_foo.hint.is_empty(), "{gnd_foo:?}");
    assert_never_unread(&gnd_foo);
}

#[test]
fn a_missing_quantity_lists_the_parts_own_readings_and_children() {
    let dir = repo().join("blocks/nano-servo-sweep");
    let mut live = Live::new("servo-qty-hint", SessionFiles::disk());
    let opened = live.run(&Command::parse("open", &dir).unwrap().unwrap());
    assert!(opened.ok(), "{}", opened.text());

    for line in ["get @servo.i", "expect @servo.i > 1mA"] {
        let reply = live.run(&Command::parse(line, Path::new("")).unwrap().unwrap());
        assert!(!reply.ok(), "{line}: {}", reply.text());
        assert_eq!(
            reply.text(),
            "error[no_reading]: the engine reports no `servo.i`\n  hint: `servo` reports no quantity; read one of its pins: GND, SIGNAL, VCC; angle",
            "{line}"
        );
    }

    // A part that reports other quantities also lists its own readings (and children, if any).
    let fade = repo().join("blocks/nano-led-fade");
    let mut live = Live::new("led-qty-hint", SessionFiles::disk());
    let opened = live.run(&Command::parse("open", &fade).unwrap().unwrap());
    assert!(opened.ok(), "{}", opened.text());
    let reply = live.run(
        &Command::parse("get @led1.ib", Path::new(""))
            .unwrap()
            .unwrap(),
    );
    assert!(!reply.ok(), "{}", reply.text());
    assert_eq!(
        reply.text(),
        "error[no_reading]: the engine reports no `led1.ib`\n  hint: `led1` reports i, v and p; readings: brightness"
    );
}

/// A cable has no engine part of its own, and the one inside it is the host's source, so a
/// quantity on the cable reads that source. A battery holds a cell and its internal resistance,
/// two engine parts, so a quantity on it still names one of them.
#[test]
fn a_quantity_on_a_cable_reads_the_one_source_inside_it() {
    match decide("nano-button-led", "@usb.i") {
        Ok(Target::Quantity { path, engine, .. }) => {
            assert_eq!(path, "usb");
            assert_eq!(engine, "usb__host");
        }
        other => panic!("@usb.i: {other:?}"),
    }
    match decide("nano-9v-regulator", "@bat.i") {
        Err(error) => {
            assert_eq!(error.code, Code::NoReading, "{error:?}");
            assert_eq!(error.message, "`bat` has no engine part of its own");
        }
        Ok(target) => panic!("@bat.i resolved: {target:?}"),
    }
}

/// A typo on a cable names the quantities it reads through the source inside it.
#[test]
fn a_typo_on_a_cable_names_its_quantities() {
    assert_eq!(
        hint("nano-button-led", "@usb.foo"),
        "pins: DM, DP, GND, ID, VBUS; parts: host; quantities: i, v, p"
    );
}
