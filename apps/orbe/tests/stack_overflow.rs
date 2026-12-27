//! A Nano sketch whose stack runs out of RAM: its pushes land in the I/O registers, and the run
//! warns `chip.stack_overflow` before anything else. One whose stack stays in RAM but covers the
//! sketch's own variables warns `chip.data_overwritten`.

use crate::live;

use live::{orbe, with_firmware};

/// `stack` recurses 200 deep with 32 bytes at each level, far past the Nano's 2 KB of RAM. The
/// run once ended with the refused setting the overflow happened to write, which named no
/// cause. Now the stack warns first. The stack then wraps past `0x0000`, and the store past
/// RAMEND that makes ends the run.
#[test]
fn a_sketch_that_runs_its_stack_out_of_ram_warns_before_anything_else() {
    let dir = with_firmware("stack", "open\nstep 100ms\n");
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    let first = run
        .stdout
        .lines()
        .find(|line| line.contains("warning[") || line.contains("error[chip."))
        .unwrap_or_else(|| panic!("no diagnostic: {}", run.stdout));
    assert!(
        first.contains("warning[chip.stack_overflow]")
            && first.contains("the sketch's stack ran out of RAM"),
        "{}",
        run.stdout
    );
    assert!(
        !run.stdout.contains("chip.data_overwritten"),
        "{}",
        run.stdout
    );
}

/// `ram_full` prints the right sum of an array that covers its own variables, and garbles the text
/// before it. A test of the sum passes, and the build is not clean.
#[test]
fn a_sketch_that_overwrites_its_own_data_passes_and_is_not_clean() {
    let dir = with_firmware(
        "ram_full",
        "open\nstep 100ms\nstep 100ms\nexpect serial contains \"450775\"\n",
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let count = |text: &str| run.stdout.matches(text).count();
    assert!(
        count("the sketch ran out of memory and overwrote its own data at ") >= 1
            && count("chip.stack_overflow") == 0
            && count(": clean") == 0
            && count("odds:") == 0,
        "{}",
        run.stdout
    );
}
