//! A serial byte reaches the session when its stop bit ends, as on a bench, on a quiet line and
//! however the run splits into steps, in a live session and in `orbe test`.

use std::path::{Path, PathBuf};

use orbe_session::{Change, Command, Data, Files, Level, Live, Reply, test};

fn block(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../blocks")
        .join(name)
}

/// A Block's first print, its text, the start bit of its last byte, the `\n`, and the end of
/// that byte's stop bit. The line is quiet after it.
struct Print {
    block: &'static str,
    text: &'static str,
    start_ps: u64,
    end_ps: u64,
}

/// `Serial.println` in `setup` at 115200 baud. At 16 MHz with `U2X0` set and `UBRR0` 16, a bit is
/// 136 cycles, so a 10-bit frame is 85 us.
const NANO: Print = Print {
    block: "nano-tmp36",
    text: "voltage=0.75 V, temp=24.8 C",
    start_ps: 68_805_375_000,
    end_ps: 68_805_375_000 + 85_000_000,
};

/// `Serial.println(F("BMP280 test"))` on UART0 at 9600 baud. The `\n` starts where the `\r`
/// before it ended, at 20.195170834 ms + 1.04165 ms, and takes the same 1.04165 ms.
const DEVKITC: Print = Print {
    block: "devkitc-gy-bmp280",
    text: "BMP280 test",
    start_ps: 21_236_820_834,
    end_ps: 21_236_820_834 + 1_041_650_000,
};

/// Steps to 1 ps before the `\n`'s stop bit ends, split as `splits` says, reads the serial,
/// steps 1 ps and reads it again.
fn script(print: &Print, splits: &[u64]) -> String {
    let mut script = String::from("open\n");
    let mut at = 0;
    for &to in splits.iter().chain([&(print.end_ps - 1)]) {
        script.push_str(&format!("step {}ps\n", to - at));
        at = to;
    }
    let expect = format!("expect serial contains \"{}\"\n", print.text);
    script.push_str(&expect);
    script.push_str("step 1ps\n");
    script.push_str(&expect);
    script
}

/// The splits: one step, a step that ends inside the print, and a step that ends on the `\n`'s
/// start bit.
fn splits(print: &Print) -> [Vec<u64>; 3] {
    [
        vec![],
        vec![print.start_ps - 3_000_000],
        vec![print.start_ps],
    ]
}

/// The text of each reply, run as `orbe test` runs a test file of the Block. The test passes.
fn tested(root: &Path, script: &str) -> Vec<String> {
    let report = test::run(Files::disk(), &root.join("tests/serial.test"), script, root);
    let lines: Vec<String> = report.lines.iter().map(|line| line.reply.text()).collect();
    assert!(report.passed(), "{}", lines.join("\n"));
    lines
}

/// The text of each reply, run one command at a time on a live session.
fn live(root: &Path, script: &str) -> Vec<String> {
    let mut live = Live::new("t", Files::disk());
    script
        .lines()
        .filter_map(|line| Command::parse(line, root).unwrap())
        .map(|command| live.run(&command).text())
        .collect()
}

/// The last two replies are the reads 1 ps before the stop bit ends and where it ends.
fn assert_arrives_at_its_stop_bit_end(lines: &[String], label: &str) {
    let [.., before, _, at] = lines else {
        panic!("{label}: {}", lines.join("\n"));
    };
    assert!(before.ends_with(r#"\r")"#), "{label}: {before}");
    assert!(at.ends_with(r#"\r\n")"#), "{label}: {at}");
}

#[test]
fn a_nano_print_ends_when_its_last_stop_bit_does() {
    each_split(&NANO);
}

#[test]
fn a_devkitc_print_ends_when_its_last_stop_bit_does() {
    each_split(&DEVKITC);
}

fn each_split(print: &Print) {
    let root = block(print.block);
    for splits in splits(print) {
        let script = script(print, &splits);
        let label = format!("{} {splits:?}", print.block);
        assert_arrives_at_its_stop_bit_end(&live(&root, &script), &format!("live {label}"));
        assert_arrives_at_its_stop_bit_end(&tested(&root, &script), &format!("test {label}"));
    }
}

/// A step from the `\n`'s chip tick past its end says the `\n` was sent from its pin edge:
/// the start `Print` names on an AVR, and one picosecond later on the ESP32-S3.
#[test]
fn each_print_names_the_start_bit_of_its_last_byte() {
    for print in [NANO, DEVKITC] {
        let root = block(print.block);
        let script = format!("open\nstep {}ps\nstep 2ms\n", print.start_ps);
        let lines = live(&root, &script);
        let stamp = if print.block == DEVKITC.block {
            DEVKITC_EDGE_PS
        } else {
            print.start_ps
        };
        let sent = format!("serial \"\\n\" (last byte sent from {}ms)", ms(stamp));
        assert!(
            lines.iter().any(|line| line.contains(&sent)),
            "{sent}\n{}",
            lines.join("\n")
        );
    }
}

/// `ps` in milliseconds as a reply prints it, with no trailing zeros.
fn ms(ps: u64) -> String {
    let text = format!("{}.{:09}", ps / 1_000_000_000, ps % 1_000_000_000);
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The picosecond of the DevKitC `\n` start bit in the logic trace. The chip reaches that bit
/// at [`DEVKITC.start_ps`]; an ESP32-S3 pin edge lands one picosecond later, and the serial row
/// is that edge.
const DEVKITC_EDGE_PS: u64 = DEVKITC.start_ps + 1;

fn live_replies(root: &Path, script: &str) -> Vec<Reply> {
    let mut live = Live::new("t", Files::disk());
    script
        .lines()
        .filter_map(|line| Command::parse(line, root).unwrap())
        .map(|command| live.run(&command))
        .collect()
}

/// A step's changes and its raw edges.
fn changes(reply: &Reply) -> Vec<Change> {
    match &reply.data {
        Data::Stepped(stepped) => stepped
            .changes
            .iter()
            .chain(&stepped.edges)
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

fn shown(changes: &[Change]) -> String {
    changes
        .iter()
        .map(|change| match change {
            Change::Edge { at_ps, pin, level } => format!("{at_ps} {pin} {}", level.as_str()),
            Change::Serial {
                by_ps,
                sent_at_ps,
                text,
            } => format!("serial by {by_ps} from {sent_at_ps} {text:?}"),
            other => format!("{other:?}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Low edges of the DevKitC UART0 TX pin in this step.
fn tx_falls(changes: &[Change]) -> Vec<(u64, String)> {
    changes
        .iter()
        .filter_map(|change| match change {
            Change::Edge {
                at_ps,
                pin,
                level: Level::Low,
            } if pin.contains("GPIO43") || pin.contains("TXD") || pin.ends_with(".TX") => {
                Some((*at_ps, pin.clone()))
            }
            _ => None,
        })
        .collect()
}

/// The serial text completed in this step, its last byte's start bit, and when the step read it.
fn serial_change(changes: &[Change]) -> Option<(u64, u64, &str)> {
    changes.iter().find_map(|change| match change {
        Change::Serial {
            by_ps,
            sent_at_ps,
            text,
        } => Some((*sent_at_ps, *by_ps, text.as_str())),
        _ => None,
    })
}

/// The `\n` of `BMP280 test` is stamped on the same picosecond as its TX falling edge.
#[test]
fn a_devkitc_uart_byte_is_stamped_at_its_tx_pin_edge() {
    let root = block(DEVKITC.block);
    let start = DEVKITC.start_ps;
    let end = DEVKITC.end_ps;
    let script = format!(
        "open\nstep {}ps\nstep 1ps\nstep 1ps\nstep {}ps\nstep 1ps\n",
        start - 1,
        end - start - 2,
    );
    let replies = live_replies(&root, &script);
    assert!(
        replies.iter().all(Reply::ok),
        "{}",
        replies
            .iter()
            .map(Reply::text)
            .collect::<Vec<_>>()
            .join("\n")
    );
    let at_tick = changes(&replies[2]);
    let at_edge = changes(&replies[3]);
    let at_end = changes(&replies[5]);
    let early = tx_falls(&at_tick);
    let fall = tx_falls(&at_edge);
    let serial = serial_change(&at_end);
    assert_eq!(
        (early.as_slice(), fall.as_slice(), serial),
        (
            &[][..],
            &[(DEVKITC_EDGE_PS, "board.mod.u1.GPIO43".to_string())][..],
            Some((DEVKITC_EDGE_PS, end, "\n"))
        ),
        "tick step:\n{}\nedge step:\n{}\nend step:\n{}",
        shown(&at_tick),
        shown(&at_edge),
        shown(&at_end)
    );
}

/// Where a declared input lands, and the serial change of the step that reached `end`.
fn declared_newline(script: &str) -> (u64, Option<(u64, u64, String)>, bool, String) {
    let root = block(DEVKITC.block);
    let report = test::run(
        Files::disk(),
        &root.join("tests/serial.test"),
        script,
        &root,
    );
    let mut landed = None;
    let mut serial = None;
    let mut actual = None;
    for line in &report.lines {
        match &line.reply.data {
            Data::Set {
                landed_ps, already, ..
            } if !*already => landed = Some(*landed_ps),
            Data::Stepped(stepped) => {
                if let Some((sent, by, text)) = serial_change(&stepped.changes) {
                    serial = Some((sent, by, text.to_string()));
                }
            }
            Data::Checked(check) => actual = Some(check.actual.clone()),
            _ => {}
        }
    }
    let passed = report.passed();
    let text = report
        .lines
        .iter()
        .map(|line| line.reply.text())
        .collect::<Vec<_>>()
        .join("\n");
    // `expect` prints the buffer with debug escapes, so the needle is the escaped line end.
    assert!(
        actual
            .as_deref()
            .is_some_and(|got| got.contains("BMP280 test\\r\\n")),
        "serial {actual:?}\n{text}"
    );
    (landed.expect(&text), serial, passed, text)
}

/// A byte whose stop bit ends where a declared input lands is in that step, at its start bit,
/// however the run is split around that end.
#[test]
fn a_byte_that_ends_on_a_declared_input_is_in_that_step() {
    let end = DEVKITC.end_ps;
    let start = DEVKITC.start_ps;
    let scripts = [
        format!("open\nstep {end}ps\nset temperature 20\nexpect serial contains \"BMP280 test\"\n"),
        format!(
            "open\nstep {}ps\nstep 1ps\nset temperature 20\nexpect serial contains \"BMP280 test\"\n",
            end - 1
        ),
        format!(
            "open\nstep {start}ps\nstep {}ps\nstep 1ps\nset temperature 20\nexpect serial contains \"BMP280 test\"\n",
            end - start - 1
        ),
    ];
    let mut stamps = Vec::new();
    for script in &scripts {
        let (landed, serial, passed, text) = declared_newline(script);
        assert_eq!(landed, end, "{text}");
        if script.contains("step 1ps") {
            assert_eq!(
                serial,
                Some((DEVKITC_EDGE_PS, end, "\n".to_string())),
                "{text}"
            );
            stamps.push(serial.expect("the step listed the newline"));
        }
        assert!(passed, "{text}");
    }
    assert!(
        stamps.windows(2).all(|pair| pair[0] == pair[1]),
        "{stamps:?}"
    );
}

/// The first byte of a print, a byte that starts again after the line has been idle, and a
/// byte that follows the previous one immediately are each stamped on the TX falling edge
/// the session recorded. The times come from that session, not from constants.
#[test]
fn a_uart_start_matches_the_falling_edge_the_session_recorded() {
    let root = block(DEVKITC.block);
    let netlist = orbe_scene::read(&Files::disk(), &root.join("scene.jsonc"))
        .unwrap_or_else(|err| panic!("{err:?}"));
    let mut session = orbe_engine::Session::open_json(netlist.json.as_bytes(), &netlist.blobs)
        .unwrap_or_else(|err| panic!("{err:?}"));
    // Far enough for `BMP280 test` and the next print, which starts after the line is idle.
    let status = session.advance_to(orbe_model::Time::from_ps(160_000_000_000));
    assert_eq!(status, orbe_engine::Status::Running, "{status:?}");

    let tx = session
        .signals()
        .iter()
        .position(|signal| {
            matches!(signal, orbe_engine::name::Ref::Logic(_, name) if name.as_str() == "GPIO43")
        })
        .expect("GPIO43");
    let (edges, _) = session
        .edges_since(orbe_engine::EdgeCursor::default())
        .expect("edges");
    let mut falls: Vec<u64> = edges
        .iter()
        .filter(|edge| edge.signal == tx && edge.level == orbe_engine::logic::Level::Low)
        .map(|edge| edge.at.as_ps())
        .collect();
    falls.sort_unstable();
    falls.dedup();

    let uart0 = session
        .usarts()
        .iter()
        .position(|(_, name)| *name == "UART0")
        .expect("UART0");
    let (bytes, _) = session
        .serial_since(orbe_engine::SerialCursor::default())
        .expect("serial");
    let uart: Vec<(u64, u8)> = bytes
        .iter()
        .filter(|byte| usize::from(byte.usart) == uart0)
        .map(|byte| (byte.at.as_ps(), byte.byte))
        .collect();
    let text: String = uart
        .iter()
        .map(|&(_, byte)| {
            if byte.is_ascii_graphic() || byte == b' ' {
                byte as char
            } else {
                '.'
            }
        })
        .collect();

    let mut missed = Vec::new();
    for &(at, byte) in &uart {
        if falls.binary_search(&at).is_err() {
            let near = falls
                .iter()
                .copied()
                .filter(|fall| fall.abs_diff(at) <= 2)
                .collect::<Vec<_>>();
            missed.push((at, byte, near));
        }
    }
    assert!(
        missed.is_empty(),
        "UART0 rows off their GPIO43 fall in {text:?}: {missed:?}"
    );

    let deltas: Vec<u64> = uart.windows(2).map(|pair| pair[1].0 - pair[0].0).collect();
    let frame = deltas.iter().copied().min().expect("two UART0 bytes");
    assert!(
        uart.windows(2).any(|pair| pair[1].0 - pair[0].0 == frame),
        "a back-to-back byte in {text:?}"
    );
    assert!(
        uart.windows(2)
            .any(|pair| pair[1].0 - pair[0].0 > frame * 2),
        "a byte after a gap in {text:?}, deltas {deltas:?}"
    );
    assert!(
        falls.binary_search(&uart[0].0).is_ok(),
        "the first byte, after an idle line, in {text:?}"
    );
}
