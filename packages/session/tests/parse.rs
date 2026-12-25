//! The duration, condition and command parsers, as a test line meets them.

use std::path::Path;

use orbe_session::{
    Command, Condition, Duration, Needle, Op, ParamSet, Ref, Step, Touch, UNTIL_TIMEOUT, Unit, Want,
};

fn ps(text: &str) -> u64 {
    Duration::parse(text).unwrap().as_ps()
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

fn line(text: &str) -> Result<Option<Command>, String> {
    Command::parse(text, Path::new("/project"))
}

#[test]
fn durations_are_whole_picoseconds() {
    assert_eq!(ps("500ms"), 500_000_000_000);
    assert_eq!(ps("1.5ms"), 1_500_000_000);
    assert_eq!(ps("20us"), 20_000_000);
    assert_eq!(ps("20µs"), 20_000_000);
    assert_eq!(ps("3ns"), 3_000);
    assert_eq!(ps("7ps"), 7);
    assert_eq!(ps("2s"), 2_000_000_000_000);
    assert_eq!(ps("2min"), 120_000_000_000_000);
    assert_eq!(ps("0.5min"), 30_000_000_000_000);
    assert_eq!(ps("0.000000000001s"), 1);
    assert_eq!(ps("2.000ms"), 2_000_000_000);
}

#[test]
fn a_duration_refuses_what_is_not_whole_picoseconds() {
    for (text, says) in [
        ("1.5ps", "fraction of a picosecond"),
        ("1.0001ns", "fraction of a picosecond"),
        ("100", "has no unit"),
        ("10h", "not a time unit"),
        ("ms", "not a duration"),
        ("1.ms", "not a duration"),
        ("1.2.3ms", "not a duration"),
        ("99999999999s", "longer than a session can run"),
        ("2m", "write `2min` or `2ms`"),
        ("999999min", "longer than a session can run"),
    ] {
        let error = Duration::parse(text).unwrap_err();
        assert!(error.contains(says), "{text}: {error}");
    }
}

#[test]
fn get_out_on_a_test_line_says_where_it_works() {
    for text in ["get @lcd --out lcd.png", "get serial --out=log.txt"] {
        let error = line(text).unwrap_err();
        assert!(error.contains("a test writes none"), "{text}: {error}");
        assert!(error.contains("`orbe get @lcd --out lcd.png`"), "{error}");
    }
    // A topic is text, whatever it says.
    assert!(line("get network.mqtt.retained --out").is_ok());
}

#[test]
fn a_duration_prints_in_the_largest_unit_it_fills() {
    for (ps, text) in [
        (0, "0s"),
        (100_000_000_000, "100ms"),
        (100_004_062_500, "100.0040625ms"),
        (1_500_000_000_000, "1.5s"),
        (20_000_000, "20us"),
    ] {
        assert_eq!(Duration::from_ps(ps).to_string(), text);
        assert_eq!(
            Duration::parse(text).unwrap().as_ps(),
            ps,
            "{text} reads back"
        );
    }
}

#[test]
fn each_condition_form_parses() {
    let led = Ref::parse("@led1").unwrap();
    assert_eq!(
        Condition::parse(&words("@led1 lit")).unwrap(),
        Condition::State(led, Want::Lit)
    );
    assert_eq!(
        Condition::parse(&words("@nano.D13 low")).unwrap(),
        Condition::State(Ref::parse("@nano.D13").unwrap(), Want::Low)
    );
    let Condition::Compare(r, op, amount) = Condition::parse(&words("@led1.i >= 5mA")).unwrap()
    else {
        panic!("not a comparison");
    };
    assert_eq!(
        (r.to_string(), op, amount.unit),
        ("@led1.i".into(), Op::Ge, Unit::Ampere)
    );
    assert!((amount.value - 0.005).abs() < 1e-15);
    let Condition::Compare(_, _, volts) = Condition::parse(&words("@nano.D2 < 2.5V")).unwrap()
    else {
        panic!("not a comparison");
    };
    assert_eq!((volts.value, volts.unit), (2.5, Unit::Volt));
    assert_eq!(
        Condition::parse(&["serial".into(), "contains".into(), "two words".into()]).unwrap(),
        Condition::SerialContains(None, Needle::parse("two words").unwrap())
    );
    let left = Ref::parse("@left.serial").unwrap();
    assert_eq!(
        Condition::parse(&words("@left.serial contains hi")).unwrap(),
        Condition::SerialContains(Some(left.clone()), Needle::parse("hi").unwrap())
    );
    let lacks = Condition::SerialLacks(Some(left), Needle::parse("hi").unwrap());
    assert_eq!(
        Condition::parse(&words("@left.serial not contains hi")).unwrap(),
        lacks
    );
    assert_eq!(lacks.to_string(), "@left.serial not contains \"hi\"");
    assert_eq!(
        Condition::parse(&words("no diagnostics")).unwrap(),
        Condition::NoDiagnostics
    );
    let refused = Condition::parse(&[
        "diagnostics".into(),
        "contains".into(),
        "config_in_normal".into(),
    ])
    .unwrap_err();
    assert!(
        refused.contains("warning rating.voltage @lcd.VCC"),
        "{refused}"
    );
    assert_eq!(
        Condition::parse(&words("warning rating.voltage @lcd.VCC")).unwrap(),
        Condition::Warning {
            code: "rating.voltage".into(),
            rule: None,
            on: Ref::parse("@lcd.VCC").unwrap()
        }
    );
    assert!(
        Condition::parse(&words("warning rating.voltag @lcd.VCC"))
            .unwrap_err()
            .contains("not a warning code")
    );
    assert_eq!(
        Condition::parse(&[
            "serial".into(),
            "not".into(),
            "contains".into(),
            "boot".into()
        ])
        .unwrap(),
        Condition::SerialLacks(None, Needle::parse("boot").unwrap())
    );
    assert_eq!(
        Condition::parse(&[
            "network".into(),
            "not".into(),
            "contains".into(),
            "dns".into()
        ])
        .unwrap(),
        Condition::NetworkLacks(Needle::parse("dns").unwrap())
    );
}

#[test]
fn an_amount_reads_the_numbers_a_reply_prints() {
    for (text, value) in [
        ("3.2687677014840023e-7A", 3.2687677014840023e-7),
        ("1e-3mA", 1e-6),
        ("2.5E+1V", 25.0),
        ("-0.0V", 0.0),
    ] {
        let Condition::Compare(_, _, amount) =
            Condition::parse(&words(&format!("@led1.i > {text}"))).unwrap()
        else {
            panic!("not a comparison");
        };
        assert_eq!(amount.value, value, "{text}");
    }
}

#[test]
fn a_colour_is_rgb_with_or_without_spaces_and_prints_without() {
    for text in [
        "@led1 rgb(255,128,0)",
        "@led1 rgb(255, 128, 0)",
        "@led1 rgb( 255,128 ,0 )",
    ] {
        let condition = Condition::parse(&words(text)).unwrap();
        assert_eq!(condition.to_string(), "@led1 rgb(255,128,0)", "{text}");
    }
}

#[test]
fn a_pixel_names_its_column_row_and_colour() {
    for text in [
        "@lcd.display.screen pixel 30 40 rgb(255,0,0)",
        "@lcd.display.screen pixel 30 40 rgb(255, 0, 0)",
    ] {
        let condition = Condition::parse(&words(text)).unwrap();
        let Condition::Pixel(_, 30, 40, rgb) = &condition else {
            panic!("{text} is {condition:?}");
        };
        assert_eq!(rgb.0, [255, 0, 0], "{text}");
        assert_eq!(
            condition.to_string(),
            "@lcd.display.screen pixel 30 40 rgb(255,0,0)",
            "{text}"
        );
    }
    for (text, says) in [
        ("@lcd pixel 30 rgb(255,0,0)", "names no pixel"),
        ("@lcd pixel -1 0 rgb(255,0,0)", "not a pixel"),
        ("@lcd pixel 0 70000 rgb(255,0,0)", "not a pixel"),
        (
            "@lcd pixel 0 0 rgb(256,0,0)",
            "red, green and blue from 0 to 255",
        ),
    ] {
        let error = Condition::parse(&words(text)).unwrap_err();
        assert!(error.contains(says), "{text}: {error}");
    }
}

#[test]
fn a_bad_condition_says_what_to_write() {
    for (text, says) in [
        (
            "@led1 bright",
            "use lit, dim, off, closed, open, high, low or a colour",
        ),
        ("@led1 rgb(256,0,0)", "red, green and blue from 0 to 255"),
        ("@led1 rgb(1,2)", "red, green and blue from 0 to 255"),
        ("@led1 #ff0000", "not a state"),
        ("@led1.i == 5mA", "use <, <=, > or >="),
        ("@led1.i > 5", "not a value with a unit"),
        ("@led1.i > 5mOhm", "not a value with a unit"),
        ("@led1.i > 1e400A", "not a value with a unit"),
        ("@led1.i > 1e-A", "not a value with a unit"),
        ("led1 off", "not a condition"),
        ("@ off", "empty name"),
        ("@led1. off", "empty name"),
        ("", "missing"),
    ] {
        let error = Condition::parse(&words(text)).unwrap_err();
        assert!(error.contains(says), "{text}: {error}");
    }
    let error = line("expect @led1 #ff0000").unwrap_err();
    assert!(
        error.contains("a word that starts with # is a comment"),
        "{error}"
    );
    let error = line("expect serial contains \"\"").unwrap_err();
    assert!(error.contains("needs text"), "{error}");
}

#[test]
fn step_takes_a_duration_or_a_condition_with_a_timeout() {
    assert_eq!(
        line("step 100ms").unwrap(),
        Some(Command::Step(Step::For(Duration::from_ms(100))))
    );
    assert_eq!(
        line("step --until @led1 lit --timeout 50ms").unwrap(),
        Some(Command::Step(Step::Until {
            condition: Condition::State(Ref::parse("@led1").unwrap(), Want::Lit),
            timeout: Duration::from_ms(50),
        }))
    );
    assert_eq!(
        line("step --until @led1.i > 5mA").unwrap(),
        Some(Command::Step(Step::Until {
            condition: Condition::parse(&words("@led1.i > 5mA")).unwrap(),
            timeout: UNTIL_TIMEOUT,
        }))
    );
    assert_eq!(UNTIL_TIMEOUT, Duration::parse("10s").unwrap());
}

/// The text after `contains` is text, so a `--timeout` there is what the condition looks for, and
/// one after that text is the timeout.
#[test]
fn a_timeout_where_the_condition_reads_text_is_that_text() {
    let until = |text: &str, timeout: Duration| {
        Some(Command::Step(Step::Until {
            condition: Condition::SerialContains(None, Needle::parse(text).unwrap()),
            timeout,
        }))
    };
    assert_eq!(
        line("step --until serial contains --timeout=5s").unwrap(),
        until("--timeout=5s", UNTIL_TIMEOUT)
    );
    assert_eq!(
        line("step --until serial contains --timeout=5s --timeout 50ms").unwrap(),
        until("--timeout=5s", Duration::from_ms(50))
    );
    assert_eq!(
        line("step --until serial contains -- --timeout=50ms").unwrap(),
        until("--", Duration::from_ms(50))
    );
    assert!(line("step --until serial contains --timeout 5s").is_err());
    // Only the word right after `contains` is text, so a needle `contains` leaves the timeout
    // after it a timeout.
    assert_eq!(
        line("step --until serial contains contains --timeout 1ms").unwrap(),
        until("contains", Duration::from_ms(1))
    );
    assert_eq!(
        line("step --until serial contains contains --timeout=1ms").unwrap(),
        until("contains", Duration::from_ms(1))
    );
}

/// An LCD line's text is text, so a `--timeout` there is the line it looks for.
#[test]
fn a_timeout_where_an_lcd_line_reads_text_is_that_text() {
    let until = |text: &str, timeout: Duration| {
        Some(Command::Step(Step::Until {
            condition: Condition::TextLine(Ref::parse("@lcd.text").unwrap(), 0, text.into()),
            timeout,
        }))
    };
    assert_eq!(
        line("step --until @lcd.text line 0 --timeout=5s").unwrap(),
        until("--timeout=5s", UNTIL_TIMEOUT)
    );
    assert_eq!(
        line("step --until @lcd.text line 0 --timeout=5s --timeout 50ms").unwrap(),
        until("--timeout=5s", Duration::from_ms(50))
    );
}

#[test]
fn takes_text_names_each_operand_read_as_text() {
    use orbe_session::takes_text;
    assert!(takes_text("set", &["@btn1"]));
    assert!(takes_text("set", &["network.mqtt.publish"]));
    assert!(takes_text("set", &["network.mqtt.retain", "t"]));
    assert!(!takes_text("set", &["light", "50"]));
    assert!(!takes_text("set", &[]));
    // `get network.mqtt` reads the whole broker without a topic, so a flag may follow it.
    assert!(!takes_text("get", &["network.mqtt"]));
    assert!(takes_text("get", &["network.mqtt.retained"]));
    assert!(!takes_text("get", &["network"]));
    assert!(takes_text("expect", &["serial", "contains"]));
    assert!(takes_text("expect", &["@lcd.text", "contains"]));
    // Only the word right after the subject's `contains` is text.
    assert!(!takes_text("expect", &["serial", "contains", "contains"]));
    assert!(!takes_text("expect", &["contains"]));
    assert!(!takes_text(
        "expect",
        &["network.mqtt", "t", "contains", "contains"]
    ));
    assert!(!takes_text("expect", &["network.mqtt", "t", "on"]));
    assert!(takes_text("expect", &["@lcd.text", "line", "0"]));
    assert!(!takes_text("expect", &["@lcd.text", "line", "0", "hi"]));
    assert!(!takes_text("expect", &["serial", "line", "0"]));
    assert!(takes_text("step", &["--until", "@lcd.text", "line", "0"]));
    assert!(!takes_text(
        "step",
        &["--until", "serial", "contains", "contains"]
    ));
    assert!(takes_text("expect", &["network.mqtt"]));
    assert!(takes_text("expect", &["network.mqtt", "t"]));
    assert!(takes_text("expect", &["network.mqtt", "t", "contains"]));
    assert!(!takes_text("expect", &["serial"]));
    assert!(takes_text("step", &["--until", "serial", "contains"]));
    assert!(!takes_text("step", &["serial", "contains"]));
    assert!(!takes_text("press", &["@btn1"]));
}

#[test]
fn a_quoted_comparison_is_the_same_operator() {
    let bare = line("expect @led1.i > 5mA").unwrap();
    assert_eq!(line("expect @led1.i '>' 5mA").unwrap(), bare);
    assert_eq!(line(r#"expect @led1.i ">" 5mA"#).unwrap(), bare);
    assert_eq!(
        line("step --until @led1.i '<' 1V --timeout 50ms").unwrap(),
        line("step --until @led1.i < 1V --timeout 50ms").unwrap()
    );
    assert_eq!(
        line("expect @led1.i '>=' 5mA").unwrap(),
        line("expect @led1.i >= 5mA").unwrap()
    );
    assert_eq!(
        line("expect @led1.i '<=' 1V").unwrap(),
        line("expect @led1.i <= 1V").unwrap()
    );
    let error = line("expect @led1.i '> 5mA").unwrap_err();
    assert!(error.contains("a quote is not closed"), "{error}");
}

#[test]
fn a_condition_in_one_argument_splits_like_a_test_line() {
    let root = Path::new("/project");
    let expect = orbe_session::spec("expect").unwrap();
    assert_eq!(
        expect
            .command(&["@led1 rgb(255,0,0)".into()], root)
            .unwrap(),
        Command::Expect(Condition::parse(&words("@led1 rgb(255,0,0)")).unwrap())
    );
    let step = orbe_session::spec("step").unwrap();
    assert_eq!(
        step.command(
            &["--until".into(), "serial contains \"temp=35.0\"".into()],
            root
        )
        .unwrap(),
        line("step --until serial contains \"temp=35.0\"")
            .unwrap()
            .unwrap()
    );
}

#[test]
fn comments_blank_lines_and_quotes() {
    assert_eq!(line("").unwrap(), None);
    assert_eq!(line("   # a note").unwrap(), None);
    assert_eq!(line("close # done").unwrap(), Some(Command::Close));
    assert_eq!(
        line(r#"expect serial contains "a # \"b\" \\""#).unwrap(),
        Some(Command::Expect(Condition::SerialContains(
            None,
            Needle::parse(r#"a # "b" \"#).unwrap()
        )))
    );
    assert!(
        line(r#"expect serial contains "open"#)
            .unwrap_err()
            .contains("not closed")
    );
}

#[test]
fn open_reads_paths_from_the_project_folder() {
    assert_eq!(
        line("open").unwrap(),
        Some(Command::Open("/project/scene.jsonc".into()))
    );
    assert_eq!(
        line("open other.jsonc").unwrap(),
        Some(Command::Open("/project/other.jsonc".into()))
    );
}

#[test]
fn a_bad_line_names_the_command_and_its_usage() {
    for (text, says) in [
        (
            "blink @led1",
            "`blink` is not a command; the commands are open, close, press, release, set, get, step, play, pause, snapshot, expect",
        ),
        (
            "set lite 50",
            "`lite` is not a world quantity; the quantities are temperature, humidity, light, pressure",
        ),
        (
            "set light 200000",
            "light is from 0 to 100000 lx, not 200000",
        ),
        (
            "set temperature warm",
            "`warm` is not a number; write temperature in degC, such as 25",
        ),
        (
            "set light",
            "takes a quantity and a value, such as `light 50`, or a part's param and a value, such as `@pot1.position 0.8`; usage: set <quantity> <value> | set <ref> <value>",
        ),
        (
            "set @pot1 0.5",
            "`@pot1` is a part; name its param, such as `@pot1.position`",
        ),
        (
            "set @pot1.position",
            "takes a quantity and a value, such as `light 50`, or a part's param and a value, such as `@pot1.position 0.8`",
        ),
        (
            "set pot1.position 0.5",
            "`pot1.position` is not a world quantity",
        ),
        (
            "press",
            "takes one ref, such as `@btn1`, or a touch controller and a point, such as `@tp 180 90`; usage: press <ref> [<x> <y>]",
        ),
        ("press @tp 180", "or a touch controller and a point"),
        (
            "press @tp 180 -1",
            "`-1` is not a coordinate; write a whole number from 0, such as 180",
        ),
        ("press @tp 1.5 2", "`1.5` is not a coordinate"),
        ("press btn1", "`btn1` is not a ref"),
        ("close now", "takes no arguments; usage: close"),
        (
            "step",
            "usage: step <duration> | step --until <condition> [--timeout <duration>]",
        ),
        ("step 10", "has no unit"),
        ("open a b", "takes at most one scene"),
    ] {
        let error = line(text).unwrap_err();
        assert!(error.contains(says), "{text}: {error}");
    }
}

#[test]
fn the_wire_refuses_what_the_parser_refuses() {
    use serde_json::{Value, json};
    let refused = |wire: Value| serde_json::from_value::<Command>(wire).is_err();
    for text in ["btn1", "@", "@a..b", "@.a", "@a.", ""] {
        assert!(Ref::parse(text).is_err(), "{text}");
        assert!(refused(json!({ "Get": text })), "{text}");
        assert!(refused(json!({ "Press": text })), "{text}");
    }
    assert!(refused(json!({ "Get": [] })), "a ref with no name");
    assert!(refused(json!({ "Get": [""] })), "a ref with an empty name");
    for text in ["5", "mA", "5mX", "1e999A", "--5A", "5 mA"] {
        assert!(orbe_session::Amount::parse(text).is_err(), "{text}");
        assert!(
            refused(json!({ "Expect": { "Compare": ["@led1", "Gt", text] } })),
            "{text}"
        );
    }
    assert!(Condition::parse(&["serial".into(), "contains".into(), "".into()]).is_err());
    assert!(refused(
        json!({ "Expect": { "SerialContains": [null, ""] } })
    ));
    assert!(refused(
        json!({ "Step": { "Until": { "condition": { "SerialContains": [null, ""] }, "timeout": 1 } } })
    ));

    for line in [
        "get @nano.D13",
        "press @btn1",
        "expect @led1.i > 5mA",
        "expect serial contains \"ready\"",
        "step --until @led1 lit --timeout 50ms",
    ] {
        let command = line_ok(line);
        let wire = serde_json::to_value(&command).unwrap();
        assert_eq!(
            serde_json::from_value::<Command>(wire.clone()).unwrap(),
            command,
            "{wire}"
        );
    }
}

fn line_ok(text: &str) -> Command {
    line(text).unwrap().unwrap()
}

#[test]
fn set_takes_a_world_quantity_or_a_part_s_param() {
    assert_eq!(
        line_ok("set @pot1.position 0.8"),
        Command::SetParam(ParamSet {
            target: Ref::parse("@pot1.position").unwrap(),
            text: "0.8".to_string(),
        })
    );
    assert_eq!(
        line_ok("set @jack.voltage 9V"),
        Command::SetParam(ParamSet {
            target: Ref::parse("@jack.voltage").unwrap(),
            text: "9V".to_string(),
        })
    );
    assert_eq!(line_ok("set @world.light 50"), line_ok("set light 50"));
}

#[test]
fn the_broker_publishes_with_or_without_the_retain_flag() {
    for (key, retain) in [
        ("network.mqtt.publish", false),
        ("network.mqtt.retain", true),
    ] {
        assert_eq!(
            line_ok(&format!("set {key} cmd/relay on")),
            Command::Publish {
                topic: "cmd/relay".to_string(),
                payload: "on".to_string(),
                retain,
            }
        );
        assert!(
            line(&format!("set {key} cmd/relay"))
                .unwrap_err()
                .contains(&format!("such as `{key} cmd/relay on`")),
            "{key}"
        );
        assert!(
            line(&format!("set {key} cmd/# on"))
                .unwrap_err()
                .contains("has no `+` or `#`"),
            "{key}"
        );
    }
}

#[test]
fn get_reads_a_topic_s_last_or_retained_payload() {
    for path in ["network.mqtt", "network.mqtt.retained"] {
        assert_eq!(
            line_ok(&format!("get {path} cmd/relay")),
            Command::GetNetwork {
                path: path.to_string(),
                topic: Some("cmd/relay".to_string()),
            }
        );
    }
    assert!(
        line("get network.mqtt.retained")
            .unwrap_err()
            .contains("takes a topic, such as `network.mqtt.retained cmd/relay`")
    );
}

#[test]
fn press_takes_a_point_for_a_touch_controller() {
    assert_eq!(
        line_ok("press @tp 180 90"),
        Command::Touch(Touch {
            target: Ref::parse("@tp").unwrap(),
            x: 180,
            y: 90,
        })
    );
    assert_eq!(
        line_ok("press @btn1"),
        Command::Press(Ref::parse("@btn1").unwrap())
    );
}
