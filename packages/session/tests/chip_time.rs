//! `step --chip-time` on Blocks: it changes nothing of a run, and says what it needs.

use std::path::Path;

use orbe_session::{Command, Data, Files, Live, Reply};

fn run(live: &mut Live, line: &str) -> Reply {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks");
    let command = Command::parse(line, &root).unwrap().unwrap();
    let reply = live.run(&command);
    assert!(reply.ok(), "{line}: {reply:?}");
    reply
}

/// The steps and the reads of a Block, with `flag` on each step, and each CPU's chip time.
fn steps(block: &str, flag: &str) -> (Vec<String>, Vec<Option<usize>>) {
    let mut live = Live::new("t", Files::disk());
    run(&mut live, &format!("open {block}/scene.jsonc"));
    let (mut said, mut cpus) = (Vec::new(), Vec::new());
    for length in ["70ms", "1100us", "50ms"] {
        let mut reply = run(&mut live, &format!("step {flag} {length}"));
        let Data::Stepped(stepped) = &mut reply.data else {
            panic!("a step steps");
        };
        cpus.push(stepped.chip_time.take().map(|chips| {
            assert!(chips.iter().all(|chip| {
                let all: f64 = chip.shares.iter().map(|line| line.share).sum();
                (all - 1.0).abs() < 1e-9 && chip.unnamed.is_some()
            }));
            chips.len()
        }));
        said.push(format!("{:?}", stepped));
        said.push(format!("{:?}", run(&mut live, "get").data));
    }
    (said, cpus)
}

#[test]
fn a_nano_runs_the_same_with_chip_time() {
    let (plain, none) = steps("nano-oled", "");
    let (timed, cpus) = steps("nano-oled", "--chip-time");
    assert_eq!(plain, timed);
    assert_eq!(none, [None; 3]);
    assert_eq!(cpus, [Some(1); 3]);
}

#[test]
fn an_esp32s3_runs_the_same_with_chip_time() {
    let (plain, _) = steps("devkitc-button-led", "");
    let (timed, cpus) = steps("devkitc-button-led", "--chip-time");
    assert_eq!(plain, timed);
    assert_eq!(cpus.last(), Some(&Some(2)));
}
