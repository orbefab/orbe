//! A Nano sketch whose stack runs out of RAM: its pushes land in the I/O registers, and the run
//! warns `chip.stack_overflow` before anything else.

mod live;
#[path = "registry_env.rs"]
mod registry_env;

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
}
