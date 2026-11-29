//! A serial byte reaches the session when its stop bit ends, as on a bench, on a quiet line and
//! however the run splits into steps, in a live session and in `orbe test`.

use std::path::{Path, PathBuf};

use orbe_session::{Command, Files, Live, test};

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
/// before it ended, at 20.195016667 ms + 1.04165 ms, and takes the same 1.04165 ms.
const DEVKITC: Print = Print {
    block: "devkitc-gy-bmp280",
    text: "BMP280 test",
    start_ps: 21_236_666_667,
    end_ps: 21_236_666_667 + 1_041_650_000,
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

/// A step from the `\n`'s start bit past its end says the `\n` was sent from the start bit
/// `Print` names.
#[test]
fn each_print_names_the_start_bit_of_its_last_byte() {
    for print in [NANO, DEVKITC] {
        let root = block(print.block);
        let script = format!("open\nstep {}ps\nstep 2ms\n", print.start_ps);
        let lines = live(&root, &script);
        let sent = format!(
            "serial \"\\n\" (last byte sent from {}ms)",
            ms(print.start_ps)
        );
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
