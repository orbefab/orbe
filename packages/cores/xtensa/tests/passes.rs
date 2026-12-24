//! The passes of a loop that change nothing, which a straight run skips. `fixtures/inline/idle.S`
//! waits three times for a flag the bus sets, through calls and a jump back, then runs four
//! loops that jump back and change something: a word in memory, a register, what `CCOUNT` reads
//! and what a clock's word reads. The bus runs it plain, where it keeps no code version and
//! every op is a full step, and kept, where the core skips. Both must stop alike, leave the core
//! and the memory alike, and make the same stores on the same cycles, and the kept run must make
//! far fewer loads.

use orbe_xtensa::{Bus, Cause, Core, Cycle, Esp32, Esp32s3, Exit, PagedRam, Sr, Stop, Width};

use crate::common::{Pieces, run_in_pieces};
use crate::core::core_at;

/// `VECBASE`, where the image starts. The reset PC is 0x400 on.
const BASE: u32 = 0x4020_0000;
/// The flag, and the words the program writes past it.
const DATA: u32 = 0x4020_8000;
/// Reads the cycle.
const CLOCK: u32 = DATA + 64;
const WOE: u32 = 1 << 18;
const TIMER0: u32 = 1 << 6;
const END: Cycle = Cycle(120_000);

const IDLE: &[u8] = include_bytes!("fixtures/inline/idle.bin");

/// 64 KB of memory from [`BASE`], whose flag turns 1 at each cycle of `sets`.
struct Board {
    mem: PagedRam,
    kept: bool,
    sets: Vec<u64>,
    /// The start of the last step.
    start: Cycle,
    loads: u64,
    /// Each store: the start of its step, its cycle, address and value.
    stores: Vec<(Cycle, Cycle, u32, u32)>,
}

impl Board {
    fn new(kept: bool, sets: &[u64]) -> Board {
        let mut mem = PagedRam::new(BASE, 64 * 1024);
        mem.write_bytes(BASE, IDLE);
        Board {
            mem,
            kept,
            sets: sets.to_vec(),
            start: Cycle(0),
            loads: 0,
            stores: Vec::new(),
        }
    }
}

impl Bus for Board {
    fn fetch(&mut self, _now: Cycle, addr: u32) -> Result<u32, Exit> {
        Ok(self.mem.read(addr, Width::Word))
    }

    fn load(&mut self, now: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
        self.loads += 1;
        match addr {
            CLOCK => Ok(now.0 as u32),
            _ if self.mem.contains(addr) => Ok(self.mem.read(addr, width)),
            _ => Err(Exit::Fault(Cause::LoadProhibited)),
        }
    }

    fn store(&mut self, now: Cycle, addr: u32, width: Width, value: u32) -> Result<(), Exit> {
        self.stores.push((self.start, now, addr, value));
        self.mem.write(addr, width, value);
        Ok(())
    }

    fn interrupts(&mut self, now: Cycle) -> u32 {
        self.start = now;
        while self.sets.first().is_some_and(|&at| at <= now.0) {
            self.sets.remove(0);
            self.mem.write(DATA, Width::Word, 1);
        }
        0
    }

    fn next_event(&mut self, _now: Cycle) -> Option<Cycle> {
        self.sets.first().copied().map(Cycle)
    }

    fn begin_step(&mut self, now: Cycle) {
        self.start = now;
    }

    fn access_moves_lines(&self, _addr: u32) -> bool {
        false
    }

    fn code_version(&self) -> Option<u64> {
        self.kept.then_some(1)
    }

    fn steady_word(&self, _now: Cycle, addr: u32) -> bool {
        self.mem.contains(addr) && addr != CLOCK
    }
}

/// Runs the program plain and kept, the kept run in `pieces`, with the flag set at each of
/// `sets` and the timer's first match at `timer`, and requires both to match. Returns the loads
/// of each.
fn same<C: orbe_xtensa::Config>(
    sets: &[u64],
    timer: Option<u32>,
    pieces: Option<Pieces>,
) -> [u64; 2] {
    let run = |kept: bool, mut pieces: Option<Pieces>| {
        let mut core: Core<C> = core_at(BASE + 0x400);
        core.set_special(Sr::Ps, WOE);
        if let Some(at) = timer {
            core.set_special(Sr::IntEnable, TIMER0);
            core.set_special(Sr::Ccompare0, at);
        }
        let mut bus = Board::new(kept, sets);
        let stop = run_in_pieces(&mut core, &mut bus, END, &mut pieces);
        (stop, core, bus)
    };
    let (plain_stop, plain_core, plain) = run(false, None);
    let (stop, core, kept) = run(true, pieces);
    assert_eq!((stop, plain_stop), (Stop::Limit, Stop::Limit));
    assert_eq!(
        core, plain_core,
        "the core, flag at {sets:?}, timer {timer:?}"
    );
    assert_eq!(
        kept.stores, plain.stores,
        "flag at {sets:?}, timer {timer:?}"
    );
    assert_eq!(kept.start, plain.start, "the start of the last step");
    [kept.loads, plain.loads]
}

/// The flag comes a cycle later at a time, so it lands on each op of a pass, and each wait
/// ends on the op it would.
#[test]
fn a_loop_that_changes_nothing_ends_on_the_op_it_would() {
    for at in 20_000..20_080 {
        let sets = [at, at + 30_000, at + 60_001];
        let [kept, plain] = same::<Esp32s3>(&sets, None, None);
        assert!(kept * 5 < plain, "{kept} loads kept, {plain} plain");
        same::<Esp32>(&sets, None, None);
    }
    // The program got past every wait and loop.
    let mut bus = Board::new(true, &[2_000, 4_000, 6_000]);
    let mut core: Core<Esp32s3> = core_at(BASE + 0x400);
    core.set_special(Sr::Ps, WOE);
    core.run_until(&mut bus, END);
    assert_eq!(bus.mem.read(DATA + 36, Width::Word), 700);
}

/// A timer match inside a wait, on each op of a pass in turn, is taken on its op. Its handler
/// sets the next one 61 cycles on, so from there no pass has room to be skipped.
#[test]
fn an_interrupt_lands_on_the_op_it_would() {
    for at in 15_000..15_080 {
        same::<Esp32s3>(&[17_000, 20_000, 24_000], Some(at), None);
    }
}

/// A run cut at random limits matches one run.
#[test]
fn a_cut_run_skips_to_the_same_ops() {
    for seed in 1..40 {
        same::<Esp32s3>(&[9_000, 30_000, 70_000], None, Some(Pieces::new(seed)));
        same::<Esp32s3>(
            &[9_000, 30_000, 70_000],
            Some(60_000),
            Some(Pieces::new(seed)),
        );
    }
}
