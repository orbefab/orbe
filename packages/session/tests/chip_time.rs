//! Looks at where a chip's CPUs stand, which `orbe step --chip-time` names: they change nothing of
//! a run, and find the calls each CPU is inside of.

use std::collections::BTreeSet;
use std::path::Path;

use orbe_session::{Command, Files, Live, Places};

/// The replies to the steps and reads of a Block. With `looks`, also what the looks saw, and the
/// images its chip runs.
fn steps(block: &str, looks: bool) -> (Vec<String>, Vec<Places>, Vec<Vec<u8>>) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks");
    let mut live = Live::new("t", Files::disk());
    let run = |live: &mut Live, line: &str| {
        let reply = live.run(&Command::parse(line, &root).unwrap().unwrap());
        assert!(reply.ok(), "{line}: {reply:?}");
        format!("{:?}", reply.data)
    };
    run(&mut live, &format!("open {block}/scene.jsonc"));
    let (mut said, mut saw, mut chip) = (Vec::new(), Vec::new(), Vec::new());
    // The second starts and ends inside an engine step.
    for step in ["step 250ms", "step 1100us", "step 50ms"] {
        if looks {
            live.look_at_chips(10_000_000);
        }
        said.push(run(&mut live, step));
        live.end_looks(|_, places, images| {
            saw.push(places.clone());
            chip = images.iter().map(|image| image.to_vec()).collect();
        });
        said.push(run(&mut live, "get"));
    }
    (said, saw, chip)
}

#[test]
fn looks_change_nothing_of_a_nano() {
    let (plain, none, _) = steps("nano-oled", false);
    let (looked, saw, _) = steps("nano-oled", true);
    assert_eq!(plain, looked);
    assert!(none.is_empty());
    let looks: Vec<u64> = saw.iter().map(|places| places.values().sum()).collect();
    // One look each 10 us, from the end of the reset delay on, 66 ms after power-on.
    assert!(looks[0].abs_diff(18_400) < 100, "{looks:?}");
    assert!(looks[1].abs_diff(110) < 3, "{looks:?}");
    assert!(looks[2].abs_diff(5_000) < 3, "{looks:?}");
}

/// The code of an ESP32-S3 app image at `at`, from its segments.
fn code(app: &[u8], at: u32) -> Option<&[u8]> {
    let word = |k: usize| u32::from_le_bytes(app[k..k + 4].try_into().unwrap());
    let mut segment = 24;
    for _ in 0..app[1] {
        let (start, len) = (word(segment), word(segment + 4) as usize);
        if let Some(offset) = at.checked_sub(start).filter(|&k| (k as usize) < len) {
            return app.get(segment + 8 + offset as usize..);
        }
        segment += 8 + len;
    }
    None
}

#[test]
fn looks_change_nothing_of_an_esp32s3_and_find_its_calls() {
    let (plain, ..) = steps("devkitc-button-led", false);
    let (looked, saw, images) = steps("devkitc-button-led", true);
    assert_eq!(plain, looked);
    let app = images.iter().find(|image| image[0] == 0xE9).unwrap();
    let places: Vec<_> = saw.iter().flat_map(|places| places.keys()).collect();
    let cpus: BTreeSet<u8> = places.iter().map(|place| place.cpu).collect();
    assert_eq!(cpus, BTreeSet::from([0, 1]));
    let mut deepest = 0;
    for place in places {
        deepest = deepest.max(place.callers.len());
        // Each address a call returns to follows a CALL4, 8 or 12, or a CALLX4, 8 or 12. An
        // interrupt's entry returns to where the interrupt came instead.
        let odd = place.callers.iter().filter(|caller| {
            code(app, caller.returns - 3).is_some_and(|code| {
                let call = code[0] & 0x0F == 5 && code[0] & 0x30 != 0;
                !call && !matches!(code[0], 0xD0 | 0xE0 | 0xF0)
            })
        });
        assert!(odd.count() <= 1, "{place:x?}");
    }
    assert!(deepest > 5, "{deepest}");
}
