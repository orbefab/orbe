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

/// An ESP32-S3 with the 3.3 V module, whose sketch reads `hello.txt` and writes `log.csv` with the
/// chip's own `SD` library.
fn esp32s3(test: &str) -> TempDir {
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
    write(dir.path(), "tests/a.test", test);
    dir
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
    for id in ["microsd-card", "microsd-module-3v3"] {
        let part = dir.path().join("parts").join(id);
        let text = fs::read_to_string(part.join("part.jsonc")).unwrap();
        let text = text.replace(r#""blocks": 15523840"#, r#""blocks": 67584"#);
        fs::remove_file(&part)
            .or_else(|_| fs::remove_dir_all(&part))
            .unwrap();
        write(&part, "part.jsonc", text);
    }
}

/// A full card takes the new name and none of the bytes, as on a bench.
#[test]
fn a_full_card_takes_no_more_and_too_many_files_are_refused() {
    let dir = esp32s3(
        "open\nstep --until serial contains \"log 0 bytes\" --timeout 2s\n\
         expect @sd.card file big.bin contains \"x\"\n",
    );
    small_card(&dir);
    // Every cluster of 512 bytes but the one of the card's own folder and the one of `hello.txt`.
    let mut big = vec![b'x'; 66_438 * 512 + 1];
    write(dir.path(), "card/big.bin", &big);
    let shown = refused(&dir);
    let says = "the files in `card` need 33 MB, and the card holds 32 MB";
    assert!(shown.contains(says), "{shown}");
    big.pop();
    write(dir.path(), "card/big.bin", &big);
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
        again.stdout.contains("is there already"),
        "{}",
        again.stdout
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

    let wrong_get = run(&["get", "@sd"]);
    assert_ne!(wrong_get.code, 0);
    assert!(
        wrong_get.stdout.contains("`@sd.card` (its files)")
            && wrong_get.stdout.contains("`@sd.card.inserted`"),
        "{}",
        wrong_get.stdout
    );
    let wrong_set = run(&["set", "@sd", "out"]);
    assert_ne!(wrong_set.code, 0);
    assert!(
        wrong_set.stdout.contains("`@sd.card.inserted`")
            && wrong_set.stdout.contains("`set @sd.card out`"),
        "{}",
        wrong_set.stdout
    );
    run(&["close"]).ok();
}

/// One reply holds 2 MiB, so files past it come out only when no reply carries them.
#[cfg(target_os = "linux")]
#[test]
fn files_larger_than_one_reply_come_out_whole() {
    let runtime = crate::harness::Runtime::new();
    let dir = logger("open\n");
    module(&dir, r#""card": "card""#);
    let song: Vec<u8> = (0..1_100_000u32)
        .map(|k| (k.wrapping_mul(k) >> 7) as u8)
        .collect();
    let text = "0123456789abcde\n".repeat(200_000);
    write(dir.path(), "card/song.wav", &song);
    write(dir.path(), "card/web/big.txt", &text);
    let run = |args: &[&str]| {
        crate::harness::Run::new(runtime.command(dir.path(), args).output().unwrap())
    };
    run(&["open"]).ok();
    let shown = run(&["get", "@sd.card", "song.wav", "--out", "o.wav"]).ok();
    assert!(shown.stdout.contains("wrote o.wav"), "{}", shown.stdout);
    assert!(fs::read(dir.path().join("o.wav")).unwrap() == song);
    let shown = run(&["get", "@sd.card", "--out", "all/"]).ok().stdout;
    assert!(shown.contains("2 files, 4300000 bytes"), "{shown}");
    assert!(fs::read(dir.path().join("all/song.wav")).unwrap() == song);
    assert!(fs::read(dir.path().join("all/web/big.txt")).unwrap() == text.as_bytes());
    let shown = run(&["get", "@sd.card", "web/big.txt"]).ok().stdout;
    assert!(
        shown.contains("3200000 bytes, too long to print"),
        "{shown}"
    );
    run(&["close"]).ok();
}

/// 24 folders, each with two links to the next, are 16 million folders to a walk that follows
/// each link.
#[cfg(unix)]
#[test]
fn a_folder_that_links_reach_twice_is_refused() {
    use std::os::unix::fs::symlink;
    let dir = logger("open\n");
    module(&dir, r#""card": "card""#);
    let card = dir.path().join("card");
    for k in 0..24 {
        let folder = card.join(format!("f{k:02}"));
        fs::create_dir_all(&folder).unwrap();
        for link in ["a", "b"] {
            symlink(format!("../f{:02}", k + 1), folder.join(link)).unwrap();
        }
    }
    fs::create_dir(card.join("f24")).unwrap();
    let shown = refused(&dir);
    assert!(shown.contains("are one folder"), "{shown}");
    // Once, a folder elsewhere in the project goes on the card.
    fs::remove_dir_all(&card).unwrap();
    write(dir.path(), "web/index.html", "hello");
    fs::create_dir(&card).unwrap();
    symlink("../web", card.join("web")).unwrap();
    write(
        dir.path(),
        "tests/logger.test",
        "open\nexpect @sd.card file web/index.html contains \"hello\"\n",
    );
    passes(&dir);
}

/// A card of 15 folders in each other with 15 entries in each, every one of them for the next
/// folder, as a sketch may write it.
#[cfg(target_os = "linux")]
fn fanned_card() -> Vec<u8> {
    use orbe_scene::fat32::{Item, Node, format};
    let mut items = Vec::new();
    for _ in 0..15 {
        let mut inner = Some(std::mem::take(&mut items));
        items = ('A'..='O')
            .map(|name| Item {
                name: name.into(),
                node: Node::Folder(inner.take().unwrap_or_default()),
            })
            .collect();
    }
    let mut image = format(15_523_840, &items).unwrap();
    let long = |image: &[u8], at: usize| {
        u32::from_le_bytes(image[at..at + 4].try_into().unwrap()) as usize
    };
    let start = long(&image, 446 + 8) * 512;
    let fat = long(&image, start + 36);
    let reserved = usize::from(u16::from_le_bytes([image[start + 14], image[start + 15]]));
    let data = start + (reserved + 2 * fat) * 512;
    let cluster = usize::from(image[start + 13]) * 512;
    let mut folder = 2;
    loop {
        let rows = data + (folder - 2) * cluster;
        let entries: Vec<usize> = (rows..rows + cluster)
            .step_by(32)
            .filter(|&at| image[at] != 0 && image[at] != b'.')
            .collect();
        let Some(&first) = entries.first() else {
            return image;
        };
        let next = [image[first + 26], image[first + 27]];
        for at in entries {
            image[at + 26..at + 28].copy_from_slice(&next);
        }
        folder = usize::from(u16::from_le_bytes(next));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_card_whose_folders_fan_out_is_an_error_and_the_session_closes() {
    let runtime = crate::harness::Runtime::new();
    let dir = logger("open\n");
    // A card of the project's own takes the whole card as one file.
    let part = dir.path().join("parts/microsd-card");
    let text = fs::read_to_string(part.join("part.jsonc")).unwrap();
    let own = text.replace(
        r#""file": "folder", "as": "fat32""#,
        r#""file": "own", "as": "blob""#,
    );
    assert_ne!(own, text);
    fs::remove_file(&part)
        .or_else(|_| fs::remove_dir_all(&part))
        .unwrap();
    write(&part, "part.jsonc", own);
    module(&dir, r#""card": "card.img""#);
    write(dir.path(), "card.img", fanned_card());
    let run = |args: &[&str]| {
        crate::harness::Run::new(runtime.command(dir.path(), args).output().unwrap())
    };
    run(&["open"]).ok();
    let shown = run(&["get", "@sd.card"]).ok().stdout;
    assert!(shown.contains("damaged at `A/A/"), "{shown}");
    let shown = run(&["get", "@sd.card", "--out", "all/"]);
    assert_ne!(shown.code, 0);
    assert!(shown.stdout.contains("damaged at"), "{}", shown.stdout);
    assert!(!dir.path().join("all").exists());
    run(&["close"]).ok();
}

#[test]
fn an_esp32s3_reads_and_writes_a_card_on_the_small_module() {
    passes(&esp32s3(
        "open\nstep --until serial contains \"log 572 bytes\" --timeout 2s\n\
         expect serial contains \"a card says hello\"\n\
         expect @sd.card file log.csv contains \"99,4\"\nexpect no diagnostics\n",
    ));
}
