//! The core keeps each instruction it decodes, by its PC and the bytes the fetch read, and by the
//! bus's code version when it keeps one. Each test changes what a cached PC holds, or what runs
//! around it, and checks that the core runs what memory holds now, on a bus with no version and on
//! one whose version moves at every change.

use std::ops::Range;

use orbe_xtensa::{Bus, Cause, Config, Core, Cycle, Esp32, Esp32s3, Exit, Sr, Stop, Width};

use crate::core::{CODE, core_at};

const WOE: u32 = 1 << 18;
const LIMIT: Cycle = Cycle(10_000);

/// Code and data in one array from `CODE`, which the core fetches, loads and stores. `alias`
/// maps a second window onto the same bytes, the way the data-bus window aliases the
/// instruction-bus window. `banks` swaps which array the fetch reads, as a remap of the MMU
/// would. A versioned memory moves its code version at every store, poke, remap and new fetch
/// fault, and counts its fetches. A fetch of a word in `timed` is timed, as one behind an
/// instruction cache is, and stalls `stall` cycles, one that then faults included.
struct Memory {
    banks: Vec<Vec<u8>>,
    bank: usize,
    alias: Option<u32>,
    fetch_fault: Option<u32>,
    version: Option<u64>,
    held: bool,
    fetches: u64,
    timed: Range<u32>,
    stall: u64,
    stalled: u64,
}

impl Memory {
    fn new(hex: &str) -> Memory {
        Memory {
            banks: vec![bytes(hex)],
            bank: 0,
            alias: None,
            fetch_fault: None,
            version: None,
            held: false,
            fetches: 0,
            timed: 0..0,
            stall: 0,
            stalled: 0,
        }
    }

    /// `hex`, unversioned and then versioned.
    fn both(hex: &str) -> [Memory; 2] {
        let mut versioned = Memory::new(hex);
        versioned.version = Some(0);
        [Memory::new(hex), versioned]
    }

    fn moved(&mut self) {
        if let Some(version) = &mut self.version {
            *version += 1;
        }
    }

    fn remap(&mut self, bank: usize) {
        self.bank = bank;
        self.moved();
    }

    fn fault_fetch(&mut self, addr: u32) {
        self.fetch_fault = Some(addr);
        self.moved();
    }

    fn offset(&self, addr: u32, len: u32) -> Option<Range<usize>> {
        let base = match self.alias {
            Some(alias) if addr >= alias => alias,
            _ => CODE,
        };
        let at = addr.checked_sub(base)? as usize;
        let end = at + len as usize;
        (end <= self.banks[self.bank].len()).then_some(at..end)
    }

    fn poke(&mut self, addr: u32, hex: &str) {
        let at = (addr - CODE) as usize;
        let new = bytes(hex);
        self.banks[self.bank][at..at + new.len()].copy_from_slice(&new);
        self.moved();
    }
}

fn bytes(hex: &str) -> Vec<u8> {
    let mut out: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    out.resize(out.len().next_multiple_of(4), 0);
    out
}

impl Bus for Memory {
    fn fetch(&mut self, _now: Cycle, addr: u32) -> Result<u32, Exit> {
        self.fetches += 1;
        if self.held {
            return Err(Exit::Stop);
        }
        let range = self.offset(addr, 4).ok_or(Exit::Stop)?;
        if self.timed.contains(&addr) {
            self.stalled += self.stall;
        }
        if self.fetch_fault == Some(addr) {
            return Err(Exit::Fault(Cause::InstructionFetchError));
        }
        let word = &self.banks[self.bank][range];
        Ok(u32::from_le_bytes(word.try_into().unwrap()))
    }

    fn load(&mut self, _now: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
        let range = self
            .offset(addr, width.bytes())
            .ok_or(Exit::Fault(Cause::LoadProhibited))?;
        let mut word = [0u8; 4];
        word[..range.len()].copy_from_slice(&self.banks[self.bank][range]);
        Ok(u32::from_le_bytes(word))
    }

    fn store(&mut self, _now: Cycle, addr: u32, width: Width, value: u32) -> Result<(), Exit> {
        let range = self
            .offset(addr, width.bytes())
            .ok_or(Exit::Fault(Cause::StoreProhibited))?;
        let len = range.len();
        self.banks[self.bank][range].copy_from_slice(&value.to_le_bytes()[..len]);
        self.moved();
        Ok(())
    }

    fn interrupts(&mut self, _now: Cycle) -> u32 {
        0
    }

    fn next_event(&mut self, _now: Cycle) -> Option<Cycle> {
        None
    }

    fn code_version(&self) -> Option<u64> {
        self.version
    }

    fn fetch_held(&self) -> bool {
        self.held
    }

    fn fetch_timed(&self, addr: u32) -> bool {
        self.timed.contains(&addr)
    }

    fn take_wait_cycles(&mut self) -> u64 {
        std::mem::take(&mut self.stalled)
    }
}

fn says(hex: &str, pc: u32, text: &str) {
    let decoded = Esp32s3::decode(&bytes(hex)[..hex.len() / 2], pc).unwrap();
    assert_eq!(Esp32s3::render(&decoded), text, "{hex}");
}

fn again(core: &mut Core<Esp32s3>, bus: &mut Memory) -> Stop {
    core.set_pc(CODE);
    core.run_until(bus, LIMIT)
}

/// `addi.n a3, a3, 1`, then `s32i.n a5, a6, 0` over the first word. The second pass runs the
/// `addi.n a3, a3, 2` that the core's own store wrote there.
#[test]
fn a_store_over_a_cached_op_runs_the_new_op() {
    says("1b33", CODE, "addi.n\ta3, a3, 1");
    says("5906", CODE, "s32i.n\ta5, a6, 0");
    for mut bus in Memory::both("1b335906") {
        let mut core = core_at::<Esp32s3>(CODE);
        core.set_a(5, u32::from_le_bytes([0x2b, 0x33, 0x59, 0x06]));
        core.set_a(6, CODE);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!(core.a(3), 1);
        assert_eq!(again(&mut core, &mut bus), Stop::Bus);
        assert_eq!(core.a(3), 3, "the stored addi.n a3, a3, 2 ran");
    }
}

/// The same store, aimed at the data-bus alias of the instruction window. The fetch address
/// and the store address differ, and they name one byte.
#[test]
fn a_store_through_the_dram_alias_reaches_the_fetch() {
    says("1b33", CODE, "addi.n\ta3, a3, 1");
    says("2b33", CODE, "addi.n\ta3, a3, 2");
    for mut bus in Memory::both("1b335906") {
        let alias = CODE + 0x200;
        bus.alias = Some(alias);
        let mut core = core_at::<Esp32s3>(CODE);
        core.set_a(5, u32::from_le_bytes([0x2b, 0x33, 0x59, 0x06]));
        core.set_a(6, alias);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!(core.a(3), 1);
        assert_eq!(again(&mut core, &mut bus), Stop::Bus);
        assert_eq!(
            core.a(3),
            3,
            "the store through the alias replaced the cached addi.n"
        );
    }
}

/// The other core stores over an op this core has cached. Each core keeps its own table, and
/// shares the memory. The first core's `addi.n` is followed by a jump out of memory, and the
/// second core's store at `CODE + 0x108` runs through the alias.
#[test]
fn a_store_by_the_other_core_reaches_this_one() {
    says("861e00", CODE + 2, "j\t0x40100080");
    for mut bus in Memory::both("1b33861e00") {
        bus.alias = Some(CODE + 0x100);
        bus.banks[0].extend(bytes("5906"));
        let mut pro = core_at::<Esp32s3>(CODE);
        assert_eq!(pro.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!((pro.a(3), pro.pc()), (1, CODE + 0x80));
        let mut app = core_at::<Esp32s3>(CODE + 0x108);
        app.set_a(5, u32::from_le_bytes([0x2b, 0x33, 0x86, 0x1e]));
        app.set_a(6, CODE);
        assert_eq!(app.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!(again(&mut pro, &mut bus), Stop::Bus);
        assert_eq!((pro.a(3), pro.pc()), (3, CODE + 0x80));
    }
}

/// The fetch reads other bytes at the same PC, as after an MMU remap, here a three-byte op
/// where a two-byte one was.
#[test]
fn a_remap_under_a_cached_pc_runs_what_the_fetch_reads() {
    says("32c305", CODE, "addi\ta3, a3, 5");
    for mut bus in Memory::both("1b330000") {
        bus.banks.push(bytes("32c30500"));
        let mut core = core_at::<Esp32s3>(CODE);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!(core.a(3), 1);
        bus.remap(1);
        assert_eq!(again(&mut core, &mut bus), Stop::Bus);
        assert_eq!(core.a(3), 6);
    }
}

/// An op that runs into the next word is keyed by the bytes of both words.
#[test]
fn a_change_in_the_second_word_of_an_op_misses() {
    says("f02000", CODE, "nop");
    for mut bus in Memory::both("3df032c305f02000") {
        let mut core = core_at::<Esp32s3>(CODE);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!(core.a(3), 5);
        bus.poke(CODE + 4, "07");
        core.set_a(3, 0);
        assert_eq!(again(&mut core, &mut bus), Stop::Bus);
        assert_eq!(core.a(3), 7);
    }
}

/// The same bytes at two PCs decode to two targets, since a PC-relative operand is the target
/// address.
#[test]
fn the_same_jump_at_two_pcs_goes_to_two_targets() {
    says("060000", CODE, "j\t0x40100004");
    for mut bus in Memory::both("060000") {
        bus.alias = Some(CODE + 0x100);
        let mut core = core_at::<Esp32s3>(CODE);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!(core.pc(), CODE + 4);
        core.set_pc(CODE + 0x100);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!(core.pc(), CODE + 0x104);
    }
}

/// A cached op whose bytes become `ill` raises the exception on the next pass.
#[test]
fn a_cached_op_overwritten_with_ill_raises_it() {
    for mut bus in Memory::both("1b330000") {
        let mut core = core_at::<Esp32s3>(CODE);
        core.set_special(Sr::Ps, WOE);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        bus.poke(CODE, "000000");
        core.set_pc(CODE);
        core.run_until(&mut bus, Cycle(core.cycle().0 + 1));
        assert_eq!(core.special(Sr::ExcCause), Cause::IllegalInstruction as u32);
        assert_eq!(core.special(Sr::Epc1), CODE);
    }
}

/// `000100` is not an instruction. Both fetches raise, and a table that kept the word would run it.
#[test]
fn an_undefined_word_stays_illegal() {
    for mut bus in Memory::both("000100") {
        let mut core = core_at::<Esp32s3>(CODE);
        for _ in 0..2 {
            core.set_special(Sr::Ps, WOE);
            core.set_special(Sr::ExcCause, 5);
            core.set_pc(CODE);
            core.run_until(&mut bus, Cycle(core.cycle().0 + 1));
            assert_eq!(core.special(Sr::ExcCause), Cause::IllegalInstruction as u32);
            assert_eq!(core.special(Sr::Epc1), CODE);
        }
    }
}

/// `LBEG`, `LEND` and `LCOUNT` are not part of a decode, so a cached loop body runs each
/// count the loop op sets.
#[test]
fn a_cached_loop_body_runs_each_new_count() {
    for mut bus in Memory::both("7682011b333df0") {
        let mut core = core_at::<Esp32s3>(CODE);
        core.set_special(Sr::Ps, WOE);
        for count in [5, 2, 7] {
            core.set_a(2, count);
            core.set_a(3, 0);
            assert_eq!(again(&mut core, &mut bus), Stop::Bus);
            assert_eq!((core.a(3), core.special(Sr::Lcount)), (count, 0));
        }
    }
}

/// The window check reads `WindowStart` when the op runs, so a cached op that reaches `a8`
/// spills once a frame above is live.
#[test]
fn a_cached_op_still_checks_the_window() {
    says("82c801", CODE, "addi\ta8, a8, 1");
    for mut bus in Memory::both("82c801") {
        let mut core = core_at::<Esp32s3>(CODE);
        core.set_special(Sr::Ps, WOE);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!(core.a(8), 1);
        core.set_special(Sr::WindowStart, 0b11);
        core.set_pc(CODE);
        core.run_until(&mut bus, Cycle(core.cycle().0 + 1));
        assert_eq!(core.special(Sr::Epc1), CODE, "the overflow was taken");
        assert_eq!(core.special(Sr::WindowBase), 1, "at the spilled frame");
    }
}

/// A clone starts with an empty table. Equality of two cores does not read the table, so this
/// checks the bytes each copy runs after a store.
#[test]
fn a_clone_runs_what_memory_holds_now() {
    for mut bus in Memory::both("1b330000") {
        let mut core = core_at::<Esp32s3>(CODE);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        let mut copy = core.clone();
        bus.poke(CODE, "2b33");
        assert_eq!(again(&mut copy, &mut bus), Stop::Bus);
        assert_eq!(copy.a(3), 3);
        bus.poke(CODE, "3b33");
        assert_eq!(again(&mut core, &mut bus), Stop::Bus);
        assert_eq!(core.a(3), 4);
    }
}

/// A fetch that faults at a PC the core has already decoded raises that fault and does not
/// run the kept instruction. `PS.EXCM` is clear, so the fault is recorded in `EPC1`.
#[test]
fn a_fetch_fault_at_a_cached_pc_does_not_run_it() {
    says("1b33", CODE, "addi.n\ta3, a3, 1");
    for mut bus in Memory::both("1b330000") {
        let mut core = core_at::<Esp32s3>(CODE);
        core.set_special(Sr::Ps, WOE);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!(core.a(3), 1);
        bus.fault_fetch(CODE);
        core.set_a(3, 0);
        core.set_special(Sr::Ps, WOE);
        core.set_special(Sr::ExcCause, 5);
        core.set_pc(CODE);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!(core.a(3), 0, "the kept addi.n did not run");
        assert_eq!(
            core.special(Sr::ExcCause),
            Cause::InstructionFetchError as u32
        );
        assert_eq!(core.special(Sr::Epc1), CODE);
        assert_eq!(core.special(Sr::ExcVaddr), CODE);
    }
}

/// While the version holds, the core runs what it kept without a fetch. A bus that changed the
/// bytes and kept its version would see the old op run, which is what the version promises
/// cannot happen.
#[test]
fn a_kept_op_runs_without_a_fetch_while_the_version_holds() {
    let [_, mut bus] = Memory::both("1b330000");
    let mut core = core_at::<Esp32s3>(CODE);
    assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
    assert_eq!(core.a(3), 1);
    let first = bus.fetches;
    bus.banks[0][0] = 0x2b;
    assert_eq!(again(&mut core, &mut bus), Stop::Bus);
    assert_eq!(core.a(3), 2, "the kept addi.n a3, a3, 1 ran");
    assert_eq!(
        bus.fetches - first,
        first - 1,
        "every fetch of the first pass but the kept op's"
    );
    bus.moved();
    assert_eq!(again(&mut core, &mut bus), Stop::Bus);
    assert_eq!(core.a(3), 4, "the fetched addi.n a3, a3, 2 ran");
}

/// A kept op stops where its fetch would have, before it runs and with no cycle charged.
#[test]
fn a_held_fetch_stops_before_a_kept_op() {
    let [_, mut bus] = Memory::both("1b330000");
    let mut core = core_at::<Esp32s3>(CODE);
    assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
    bus.held = true;
    core.set_pc(CODE);
    let cycle = core.cycle();
    assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
    assert_eq!((core.a(3), core.pc(), core.cycle()), (1, CODE, cycle));
    bus.held = false;
    assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
    assert_eq!(core.a(3), 2);
}

/// One `u32` is the fetched-byte key. A length of 0 is the empty slot, and a length above 4
/// would drop the rest of an instruction out of that key.
#[test]
fn every_instruction_length_is_from_one_to_four() {
    for first in 0..=255u8 {
        if let Some(len) = Esp32::insn_len(first) {
            assert!(
                (1..=4).contains(&len),
                "esp32 first byte {first:#04x} names {len} bytes"
            );
        }
        if let Some(len) = Esp32s3::insn_len(first) {
            assert!(
                (1..=4).contains(&len),
                "esp32s3 first byte {first:#04x} names {len} bytes"
            );
        }
    }
}

/// A timed fetch reaches the bus every time, so the bytes it reads now run even when the code
/// version has not moved, as when an instruction cache refills a line from memory that changed
/// under it. An untimed bus with the same unmoved version runs the kept op, which is why the
/// core cannot keep a timed decode by version.
#[test]
fn a_timed_fetch_runs_the_bytes_it_reads_now_and_stalls_before_the_op() {
    for timed in [true, false] {
        let [_, mut bus] = Memory::both("1b330000");
        if timed {
            bus.timed = CODE..u32::MAX;
        }
        let mut core = core_at::<Esp32s3>(CODE);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        assert_eq!(core.a(3), 1);
        // New bytes with no version move.
        bus.banks[0][..2].copy_from_slice(&bytes("2b33")[..2]);
        let fetches = bus.fetches;
        assert_eq!(again(&mut core, &mut bus), Stop::Bus);
        if timed {
            assert_eq!(core.a(3), 3, "the fetched addi.n a3, a3, 2 ran");
            assert!(bus.fetches > fetches, "the timed op was fetched again");
        } else {
            assert_eq!(core.a(3), 2, "the kept addi.n a3, a3, 1 ran");
        }
    }

    // Each timed fetch's stall passes before its op: the op reads `CCOUNT` after it.
    // `rsr.ccount a4` is `40ea03`. The next op's fetch reads the first word again and stalls,
    // and its second word stops the run.
    says("40ea03", CODE, "rsr.ccount\ta4");
    let read = |stall: u64| {
        let [_, mut bus] = Memory::both("40ea03");
        bus.timed = CODE..u32::MAX;
        bus.stall = stall;
        let mut core = core_at::<Esp32s3>(CODE);
        assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
        (core.a(4), core.cycle().0)
    };
    let (ccount, cycle) = read(0);
    assert_eq!(read(7), (ccount + 7, cycle + 14));
}

const PS_EXCM: u32 = 1 << 4;
const PS_UM: u32 = 1 << 5;
const KERNEL_VECTOR: u32 = 0x300;
const USER_VECTOR: u32 = 0x340;
const DOUBLE_VECTOR: u32 = 0x3c0;
/// `rsr.ccount a4` and `rsr.ccount a5`.
const READ_TWICE: &str = "40ea0350ea03";

/// Runs `code` from `CODE + at` with `VECBASE` at `CODE`, `PS` at `ps`, a fetch fault at
/// `fault`, and each `(offset, hex)` of `vectors` at `CODE + offset`. Each fetch of the code's
/// first 0x100 bytes stalls `stall` cycles. The vectors' fetches are untimed, as a handler in
/// internal RAM is. The run stops past the handler's ops. Returns `a4`, `a5` and the cycle.
fn handler_reads<C: Config>(
    code: &str,
    at: u32,
    fault: Option<u32>,
    ps: u32,
    vectors: &[(u32, &str)],
    stall: u64,
) -> (u32, u32, u64) {
    let mut image = bytes(code);
    for &(offset, hex) in vectors {
        let at = offset as usize;
        let new = bytes(hex);
        if image.len() < at + new.len() {
            image.resize(at + new.len(), 0);
        }
        image[at..at + new.len()].copy_from_slice(&new);
    }
    let mut bus = Memory::new("");
    bus.banks = vec![image];
    bus.fetch_fault = fault;
    bus.timed = CODE..CODE + 0x100;
    bus.stall = stall;
    let mut core = core_at::<C>(CODE + at);
    core.set_special(Sr::Vecbase, CODE);
    core.set_special(Sr::Ps, ps);
    assert_eq!(core.run_until(&mut bus, LIMIT), Stop::Bus);
    (core.a(4), core.a(5), core.cycle().0)
}

/// What a handler reads after a timed fetch raises: run with no stall, then with 7 cycles
/// for each fetch. Each case names the timed fetches it makes before it raises.
type Raise = fn(u32, &[(u32, &str)], u64) -> (u32, u32, u64);
const RAISES: [(&str, Raise, u64); 4] = [
    (
        "a first byte with no length",
        |ps, vectors, stall| handler_reads::<Esp32>("0e0000", 0, None, ps, vectors, stall),
        1,
    ),
    (
        "a second word that faults",
        |ps, vectors, stall| {
            handler_reads::<Esp32s3>("00000000", 2, Some(CODE + 4), ps, vectors, stall)
        },
        2,
    ),
    (
        "a word that faults",
        |ps, vectors, stall| handler_reads::<Esp32s3>("000000", 0, Some(CODE), ps, vectors, stall),
        1,
    ),
    (
        "an ill the fetch read",
        |ps, vectors, stall| handler_reads::<Esp32s3>("000000", 0, None, ps, vectors, stall),
        1,
    ),
];
const STALL: u64 = 7;

/// A timed fetch that raises stalls before the handler, as one that reads an op stalls before
/// the op. The handler's first `CCOUNT` read holds the stall, the gap to its second read stays
/// one op, and the run ends that much later. A stall left in the bus would land in a later op
/// or be dropped by a later raise.
#[test]
fn a_timed_fetch_that_raises_stalls_before_the_handler() {
    assert_eq!(Esp32::insn_len(0x0e), None);
    says("40ea03", CODE, "rsr.ccount\ta4");
    says("50ea03", CODE, "rsr.ccount\ta5");
    for (ps, vector) in [
        (0, KERNEL_VECTOR),
        (PS_UM, USER_VECTOR),
        (PS_EXCM, DOUBLE_VECTOR),
    ] {
        for (name, raise, fetches) in RAISES {
            let vectors = [(vector, READ_TWICE)];
            let (ccount, next, cycle) = raise(ps, &vectors, 0);
            let stall = fetches * STALL;
            assert_eq!(
                raise(ps, &vectors, STALL),
                (ccount + stall as u32, next + stall as u32, cycle + stall),
                "{name}, PS {ps:#x}"
            );
        }
    }
}

/// When the handler's first op raises too, the first fetch's stall is still in the time the
/// second handler reads.
#[test]
fn a_timed_fetch_stall_outlasts_a_raise_in_the_handler() {
    says("000000", CODE, "ill");
    for (name, raise, fetches) in RAISES {
        let vectors = [(KERNEL_VECTOR, "000000"), (DOUBLE_VECTOR, READ_TWICE)];
        let (ccount, next, cycle) = raise(0, &vectors, 0);
        let stall = fetches * STALL;
        assert_eq!(
            raise(0, &vectors, STALL),
            (ccount + stall as u32, next + stall as u32, cycle + stall),
            "{name}"
        );
    }
}
