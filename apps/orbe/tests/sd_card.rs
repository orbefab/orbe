//! An SD card as a user has it: a folder of the project on the card, its files read by a test and
//! taken out, the card pulled and put back, and the modules that hold it.

use std::fs;
use std::path::Path;

use tempfile::TempDir;

use crate::live::{common, edit_scene, orbe};

/// The logger Block in a folder of its own, with `test` as its one test.
fn logger(test: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    common::copy_dir(&common::repo().join("blocks/nano-sd-logger"), dir.path());
    // A Block reads the catalog alone, and a project its own `parts/`.
    fs::remove_file(dir.path().join("block.jsonc")).unwrap();
    write(dir.path(), "tests/logger.test", test);
    dir
}

fn write(dir: &Path, path: &str, text: impl AsRef<[u8]>) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Puts `keys` on the module, such as `"card": "card"`.
fn module(dir: &TempDir, keys: &str) {
    let usual = r#""type": "microsd-module-5v""#;
    edit_scene(dir, usual, &format!("{usual}, {keys}"));
}

/// What `orbe test` prints, and that it passed.
fn passes(dir: &TempDir) -> String {
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    run.stdout
}

/// What `orbe check` prints of a scene it refuses.
fn refused(dir: &TempDir) -> String {
    let run = orbe(dir.path(), &["check"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    run.stdout + &run.stderr
}

#[test]
fn a_folder_is_on_the_card_and_a_run_leaves_it_as_it_was() {
    let dir = logger(
        "open\nexpect @sd.card file \"notes/Read me first.txt\" contains \"hello\"\nstep 2500ms\n\
         expect @sd.card file LOG.CSV contains \"second,celsius\"\n\
         expect @sd.card file log.csv contains \"2,24.8\"\nget @sd.card\n",
    );
    module(&dir, r#""card": "card""#);
    write(dir.path(), "card/notes/Read me first.txt", "hello");
    let shown = passes(&dir);
    assert!(shown.contains("in, 2 files"), "{shown}");
    assert!(shown.contains("notes/Read me first.txt 5 bytes"), "{shown}");
    let left: Vec<_> = (fs::read_dir(dir.path().join("card")).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, ["notes"]);
}

#[test]
fn a_folder_that_does_not_fit_a_card_is_refused_before_the_run() {
    let dir = logger("open\n");
    module(&dir, r#""card": "card""#);
    let shown = refused(&dir);
    assert!(shown.contains("no folder at `card`"), "{shown}");
    for (name, says) in [
        ("card/a:b.txt", "`card/a:b.txt` does not go on a card"),
        ("card/LOG.csv", "are one name on a card"),
    ] {
        write(dir.path(), "card/log.csv", "1");
        write(dir.path(), name, "2");
        let shown = refused(&dir);
        assert!(shown.contains(says), "{shown}");
        fs::remove_dir_all(dir.path().join("card")).unwrap();
    }
}

/// Shrinks the catalog's card to the smallest FAT32 one, as a part of the project's own.
fn small_card(dir: &TempDir) {
    for id in ["microsd-card", "microsd-module-5v"] {
        let part = dir.path().join("parts").join(id);
        let text = fs::read_to_string(part.join("part.jsonc")).unwrap();
        let text = text.replace(r#""blocks": 15523840"#, r#""blocks": 67584"#);
        fs::remove_file(&part)
            .or_else(|_| fs::remove_dir_all(&part))
            .unwrap();
        write(&part, "part.jsonc", text);
    }
}

/// The sketch's own error is all a full card gives, as on a bench. The files here fill the first
/// cluster of the card's own folder too, so the log cannot even be made, and the sketch looks for
/// room once.
#[test]
fn a_full_card_takes_no_more_and_too_many_files_are_refused() {
    let dir = logger(
        "open\nstep --until serial contains \"saved\" --timeout 4s\n\
         expect serial contains \"not saved 1,\"\nexpect @sd.card file BIG.BIN contains \"x\"\n",
    );
    small_card(&dir);
    module(&dir, r#""card": "card""#);
    // Every cluster of 512 bytes but the one of the card's own folder.
    for n in 0..15 {
        write(dir.path(), &format!("card/{n}.TXT"), "x");
    }
    let mut big = vec![b'x'; (66_439 - 15) * 512 + 1];
    write(dir.path(), "card/BIG.BIN", &big);
    let shown = refused(&dir);
    let says = "the files in `card` need 33 MB, and the card holds 32 MB";
    assert!(shown.contains(says), "{shown}");
    big.pop();
    write(dir.path(), "card/BIG.BIN", &big);
    passes(&dir);
}

#[test]
fn a_test_that_never_reads_the_card_is_told_so() {
    let dir = logger("open\nstep 2500ms\nexpect serial contains \"saved 2,\"\n");
    let shown = passes(&dir);
    assert!(shown.contains("never checked"), "{shown}");
    assert!(shown.contains("sd.card"), "{shown}");
}

#[test]
fn the_usual_blue_module_keeps_a_second_card_from_answering_and_the_corrected_one_does_not() {
    let test = "open\nstep 2500ms\nexpect @sd.card file log.csv contains \"2,24.8\"\n";
    let holds = "expect warning chip.protocol miso_held @other.card\n";
    for (module, extra) in [
        ("microsd-module-5v-shared-bus", "expect no diagnostics\n"),
        ("microsd-module-5v", holds),
    ] {
        let dir = logger(&format!("{test}{extra}"));
        edit_scene(
            &dir,
            r#""sd": { "type""#,
            &format!(
                r#""other": {{ "type": "{module}" }}, "up": {{ "type": "resistor-axial", "resistance": "10k" }}, "sd": {{ "type""#
            ),
        );
        edit_scene(
            &dir,
            r#""wires": ["#,
            r#""wires": [["other.VCC", "nano.5V"], ["other.GND", "nano.GND"], ["other.CS", "nano.D9"], ["other.CS", "up.a"], ["up.b", "nano.5V"], ["other.SCK", "nano.D13"], ["other.MOSI", "nano.D11"], ["other.MISO", "nano.D12"],"#,
        );
        let run = orbe(dir.path(), &["test"]);
        assert_eq!(run.code == 0, extra != holds, "{module}: {}", run.stdout);
        if extra == holds {
            write(
                dir.path(),
                "tests/logger.test",
                format!("open\nstep --until serial contains \"no card\" --timeout 4s\n{holds}"),
            );
            passes(&dir);
        }
    }
}

/// Everything `--out` and `set` do, in one session, since each session starts a process.
#[cfg(target_os = "linux")]
#[test]
fn files_come_out_and_the_card_goes_out_and_in() {
    let runtime = crate::harness::Runtime::new();
    let dir = logger("open\n");
    module(&dir, r#""card": "card""#);
    write(dir.path(), "card/notes/hello.txt", "hello");
    let run = |args: &[&str]| {
        crate::harness::Run::new(runtime.command(dir.path(), args).output().unwrap())
    };
    run(&["open"]).ok();
    run(&["step", "2500ms"]).ok();
    let log = "second,celsius\r\n1,24.8\r\n2,24.8\r\n";
    run(&["get", "@sd.card", "log.csv", "--out", "log.csv"]).ok();
    let read = |path: &str| fs::read_to_string(dir.path().join(path)).unwrap();
    assert_eq!(read("log.csv"), log);
    let again = run(&["get", "@sd.card", "log.csv", "--out", "log.csv"]);
    assert_ne!(again.code, 0);
    assert!(
        again.stderr.contains("is there already"),
        "{}",
        again.stderr
    );

    run(&["get", "@sd.card", "--out", "saved/"]).ok();
    assert_eq!(read("saved/LOG.CSV"), log);
    assert_eq!(read("saved/notes/hello.txt"), "hello");
    assert_ne!(run(&["get", "@sd.card", "--out", "saved/"]).code, 0);

    run(&["set", "@sd.card", "out"]).ok();
    // The library waits 2 s for a card that does not answer.
    let step = ["step", "--until", "serial", "contains"];
    let until = |text| run(&[&step[..], &[text, "--timeout", "6s"]].concat()).ok();
    until("no card");
    let shown = run(&["get", "@sd.card"]).ok().stdout;
    assert!(shown.contains("out, 2 files"), "{shown}");
    run(&["set", "@sd.card", "in"]).ok();
    until("saved 7,");
    run(&["close"]).ok();
}

/// The ESP32-S3's own `SD` library, on the 3.3 V module.
#[test]
fn an_esp32s3_reads_and_writes_a_card_on_the_small_module() {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    let app = orbe_scratch::program(&common::fixture("esp32s3-stock-sd/app.bin"));
    write(dir.path(), "build/sd.bin", app);
    let table = common::fixture("esp32s3-stock-blink/partitions.bin");
    write(dir.path(), "build/partitions.bin", fs::read(table).unwrap());
    write(dir.path(), "card/hello.txt", "a card says hello");
    let scene = r#"{
      "format": 4,
      "parts": {
        "s3": { "type": "esp32s3-devkitc-1", "app": "build/sd.bin", "partitions": "build/partitions.bin" },
        "usb": { "type": "usb-cable-micro-b" },
        "sd": { "type": "microsd-module-3v3", "card": "card" },
      },
      "layout": { "s3": { "at": [0, 0, 0] }, "usb": { "mate": "s3.j2" }, "sd": { "at": [0, 60, 0] } },
      "nets": { "GND": "s3.GND" },
      "wires": [
        ["sd.3V3", "s3.3V3"], ["sd.GND", "s3.GND"], ["sd.CS", "s3.GPIO10"],
        ["sd.MOSI", "s3.GPIO11"], ["sd.CLK", "s3.GPIO12"], ["sd.MISO", "s3.GPIO13"],
      ],
    }"#;
    write(dir.path(), "scene.jsonc", scene);
    let test = "open\nstep --until serial contains \"log 572 bytes\" --timeout 2s\n\
                expect serial contains \"a card says hello\"\n\
                expect @sd.card file log.csv contains \"99,4\"\nexpect no diagnostics\n";
    write(dir.path(), "tests/a.test", test);
    passes(&dir);
}
