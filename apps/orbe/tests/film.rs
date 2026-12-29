//! `orbe step --out <file>.gif`, which films a screen while the session steps.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;

use tempfile::TempDir;

use crate::harness::{Run, Runtime};
use crate::live::common;

/// A GIF as a reader draws it: its size, and each picture's whole glass after when it starts, in
/// hundredths of a second. The last one is when the film ends.
struct Film {
    size: (usize, usize),
    pictures: Vec<(usize, Vec<[u8; 3]>)>,
    end: usize,
}

fn film(file: &Path) -> Film {
    let gif = fs::read(file).unwrap();
    let word = |at: usize| usize::from(u16::from_le_bytes([gif[at], gif[at + 1]]));
    assert_eq!(&gif[..6], b"GIF89a");
    let size = (word(6), word(8));
    let (mut glass, mut at, mut end, mut delay) = (vec![[0; 3]; size.0 * size.1], 13, 0, 0);
    let mut pictures = Vec::new();
    // The bytes of the blocks from `at`, which then stands after them.
    let blocks = |at: &mut usize| {
        let mut bytes = Vec::new();
        while gif[*at] > 0 {
            let next = *at + 1 + usize::from(gif[*at]);
            bytes.extend(&gif[*at + 1..next]);
            *at = next;
        }
        *at += 1;
        bytes
    };
    while gif[at] != 0x3b {
        if gif[at] == 0x21 {
            if gif[at + 1] == 0xf9 {
                delay = word(at + 4);
            }
            at += 2;
            blocks(&mut at);
            continue;
        }
        assert_eq!(gif[at], 0x2c);
        let (left, top, width) = (word(at + 1), word(at + 3), word(at + 5));
        let colours = 2usize << (gif[at + 9] & 7);
        let palette = &gif[at + 10..at + 10 + 3 * colours];
        at += 10 + 3 * colours;
        let bits = gif[at];
        at += 1;
        for (k, dot) in unpacked(&blocks(&mut at), bits).into_iter().enumerate() {
            let colour = &palette.as_chunks::<3>().0[usize::from(dot)];
            glass[(top + k / width) * size.0 + left + k % width] = *colour;
        }
        pictures.push((end, glass.clone()));
        end += delay;
    }
    Film {
        size,
        pictures,
        end,
    }
}

/// The dots of a picture's LZW `bytes`.
fn unpacked(bytes: &[u8], bits: u8) -> Vec<u8> {
    let clear = 1usize << bits;
    let first: Vec<Vec<u8>> = (0..clear + 2).map(|k| vec![k as u8]).collect();
    let (mut runs, mut size, mut last) = (first.clone(), bits + 1, None::<Vec<u8>>);
    let (mut out, mut held, mut have) = (Vec::new(), 0usize, 0);
    for &byte in bytes {
        held |= usize::from(byte) << have;
        have += 8;
        while have >= size {
            let code = held & ((1 << size) - 1);
            held >>= size;
            have -= size;
            if code == clear {
                (runs, size, last) = (first.clone(), bits + 1, None);
                continue;
            }
            if code == clear + 1 {
                return out;
            }
            if let Some(mut longer) = last.take().filter(|_| runs.len() < 4096) {
                longer.push(runs.get(code).unwrap_or(&longer)[0]);
                runs.push(longer);
                size += u8::from(runs.len() == 1 << size && size < 12);
            }
            out.extend(&runs[code]);
            last = Some(runs[code].clone());
        }
    }
    panic!("the picture has no end");
}

impl Film {
    /// The glass at `at`, as the `.rgb565` file that `get --out` writes.
    fn rgb565(&self, at: usize, scale: usize) -> Vec<u8> {
        let shown = self.pictures.iter().rfind(|(start, _)| *start <= at);
        let glass = &shown.expect("a film starts at 0").1;
        let rows = glass.chunks(self.size.0).step_by(scale);
        rows.flat_map(|row| row.iter().step_by(scale))
            .flat_map(|&[r, g, b]| {
                // Each channel's value, from its share of 255.
                let part = |c: u8, most: u16| (u16::from(c) * most).div_ceil(255);
                (part(r, 31) << 11 | part(g, 63) << 5 | part(b, 31)).to_be_bytes()
            })
            .collect()
    }
}

fn block(name: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    common::copy_dir(&common::repo().join("blocks").join(name), dir.path());
    fs::remove_file(dir.path().join("block.jsonc")).unwrap();
    common::link_parts(dir.path());
    dir
}

#[test]
fn a_film_shows_a_chain_of_matrices_as_get_saves_it() {
    let dir = block("nano-max7219-scroll");
    let runtime = Runtime::new();
    let run = |session, words: &str| {
        let words = format!("{words} --session {session}");
        runtime.orbe(dir.path(), &words.split(' ').collect::<Vec<_>>())
    };
    run("film", "open").ok();
    run("plain", "open").ok();
    let mut saved = Vec::new();
    for (step, reached) in [(370, 370), (40, 410), (50, 460), (70, 530)] {
        let filmed = run("film", &format!("step {step}ms --out m.gif"))
            .ok()
            .stdout;
        let (reply, wrote) = filmed.trim_end().rsplit_once('\n').unwrap();
        assert!(wrote.starts_with("wrote m.gif, 512x128, "), "{wrote}");
        assert!(
            wrote.ends_with(&format!("t=0s to t={reached}ms")),
            "{wrote}"
        );
        // A filmed step says and changes nothing else.
        let plain = run("plain", &format!("step {step}ms")).ok().stdout;
        assert_eq!(reply, plain.trim_end());
        run("film", "get @matrix --out m.rgb565").ok();
        saved.push((reached / 10, fs::read(dir.path().join("m.rgb565")).unwrap()));
    }
    // What changes in a film's last 20 ms shows once a step goes on with it.
    run("film", "step 30ms --out m.gif").ok();
    let film = film(&dir.path().join("m.gif"));
    assert_eq!((film.size, film.end), ((512, 128), 56));
    assert!(film.pictures.len() > 5, "{}", film.pictures.len());
    for (at, glass) in saved {
        // A picture taken just after it rounds to the same hundredth.
        let mut near = [at - 1, at].into_iter();
        assert!(near.any(|at| film.rgb565(at, 16) == glass), "at {at}");
    }
    for session in ["film", "plain"] {
        run(session, "close").ok();
    }
}

#[test]
fn a_press_lands_inside_a_film() {
    let dir = block("knob-dial");
    let runtime = Runtime::new();
    let run = |words: &str| runtime.orbe(dir.path(), &words.split(' ').collect::<Vec<_>>());
    let file = dir.path().join("tap.gif");
    run("open").ok();
    run("step 800ms").ok();
    run("step 50ms --out tap.gif").ok();
    assert_eq!(film(&file).pictures.len(), 1, "the dial rests");

    // A refused step leaves the film and its file as they are.
    for (words, says) in [
        ("step 9ms --out tap.mp4", "name it `.gif`"),
        ("step 9ms --out no/tap.gif", "its folder is not there"),
        ("step 9ms --out tap.gif --screen @nob", "nob"),
        ("step 9ms --out tap.gif --screen @knob.px1", "not a screen"),
        ("step 9ms --screen @knob", "`--screen` goes with `--out"),
        ("step 180min --out tap.gif", "stop"),
    ] {
        let refused = run(words);
        let said = format!("{}{}", refused.stdout, refused.stderr);
        assert!(refused.code != 0 && said.contains(says), "{words}: {said}");
    }
    run("press @knob.tp 180 300").ok();
    let step = "step 100ms --out tap.gif --screen @knob --json";
    let tap = run(step).ok().json();
    let wrote = tap["data"]["wrote"].as_str().unwrap();
    assert!(wrote.starts_with("tap.gif, 360x360, "), "{wrote}");
    assert!(wrote.ends_with("t=800ms to t=950ms"), "{wrote}");
    let shown = film(&file);
    assert_eq!((shown.size, shown.end), ((360, 360), 15));
    assert!(shown.pictures[1..].iter().all(|(at, _)| *at >= 5));
    assert!(shown.pictures.len() > 1);

    // One that ends short still writes what it filmed, and its hint goes on with the film.
    let unmet = run("step --until serial contains nothing --timeout 20ms --out tap.gif");
    assert_ne!(unmet.code, 0);
    assert!(
        unmet.stdout.contains("t=800ms to t=970ms"),
        "{}",
        unmet.stdout
    );
    let slow = runtime
        .command(dir.path(), &["step", "5s", "--out", "tap.gif"])
        .env("ORBE_TEST_STEP_BUDGET", "15ms")
        .output();
    let slow = Run::new(slow.unwrap());
    assert_ne!(slow.code, 0);
    assert!(
        slow.stdout.contains("s --out tap.gif` to"),
        "{}",
        slow.stdout
    );
    assert!(slow.stdout.contains("\nwrote tap.gif, "), "{}", slow.stdout);

    // After a step it did not see, the film starts again.
    run("step 10ms").ok();
    run("step 30ms --out tap.gif").ok();
    assert_eq!(film(&file).end, 3);
    run("close").ok();
}

#[test]
fn a_film_needs_one_screen() {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    let runtime = Runtime::new();
    let run = |words: &str| runtime.orbe(dir.path(), &words.split(' ').collect::<Vec<_>>());
    let oled = r#""type": "oled-ssd1306-128x64""#;
    for (parts, ground, says) in [
        (
            r#""usb": { "type": "usb-cable-mini-b" }"#.to_string(),
            "usb.GND",
            "no screen",
        ),
        (
            format!(r#""a": {{ {oled} }}, "b": {{ {oled} }}"#),
            "a.GND",
            "`--screen @a` or `--screen @b`",
        ),
    ] {
        let scene = format!(r#"{{ "format": 4, "parts": {{ {parts} }}, "ground": "{ground}" }}"#);
        fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
        run("open").ok();
        let refused = run("step 1ms --out a.gif");
        assert_ne!(refused.code, 0);
        assert!(refused.stdout.contains(says), "{}", refused.stdout);
    }
    run("step 1ms --out a.gif --screen @b").ok();
    run("close").ok();
}
