//! PSRAM cache timing against the measurements on the Guition JC3636K718 board (ESP32-S3R8,
//! 8 MB octal PSRAM, 240 MHz CPU, 80 MHz octal DDR, `SPI_MEM_SPI_SMEM_TIMING_CALI_REG` = `0x7`).
//!
//! On the board, a probe timed with `CCOUNT` single loads and stores into cold lines, two misses
//! a counted gap apart, code called from cold PSRAM lines, and straight-line code across cold
//! lines, with the other core parked and interrupts off. Three captures agreed within 2 cycles.
//! Each test here runs the same sequences on the chip model, with the board's SPI0 registers,
//! and checks that each miss costs at least what it cost the board, and at most [`ABOVE`]
//! more, save where a test names a wider bound and says why. A cost is the time of the
//! sequence on cold lines less its time on cached lines, so the core's own timing, which differs
//! from the board's by a few cycles in places, drops out. The probe's windowed calls are `call0`
//! calls here, and its `entry` is a 3-byte `nop`, so every instruction lies where it lay on the
//! board.

use super::psram::{callx0, rsr_ccount, setup_chip};
use super::*;

const SPI0: u32 = 0x6000_3000;
const EXTMEM: u32 = 0x600c_4000;
const DATA_SRAM: u32 = 0x3fcb_0000;
const ICACHE_SYNC_CTRL: u32 = EXTMEM + 0x88;
const ICACHE_SYNC_ADDR: u32 = EXTMEM + 0x8c;
const ICACHE_SYNC_SIZE: u32 = EXTMEM + 0x90;

/// PSRAM page 0 holds the code, at `CODE` on the instruction bus. Pages 1 and 2 hold data, at
/// `DATA` on the data bus.
const CODE: u32 = 0x4200_0000;
const DATA: u32 = 0x3c01_0000;
/// A `ret.n` that every test calls once first, so it stays cached: the target of each `j` exit.
const STUB: u32 = CODE;

/// Cycles a cost may lie over the board's. The board's sequences put a fill's first word at 76
/// to 80 cycles after its start, as the MSPI clock's phase against the request and the probe's
/// own path move it, and the model takes 80, so a cost lies from the board's to 4 over it.
const ABOVE: i64 = 4;

const NOP3: [u8; 3] = [0xf0, 0x20, 0x00];
const NOP_N: [u8; 2] = [0x3d, 0xf0];
const RET_N: [u8; 2] = [0x0d, 0xf0];
const MEMW: [u8; 3] = [0xc0, 0x20, 0x00];

fn movi_a2(k: u8) -> [u8; 3] {
    [0x22, 0xa0, k]
}

/// `j target` at `pc`.
fn j(pc: u32, target: u32) -> [u8; 3] {
    let w = ((target.wrapping_sub(pc).wrapping_sub(4) & 0x3ffff) << 6) | 0x06;
    [w as u8, (w >> 8) as u8, (w >> 16) as u8]
}

/// `add ar, as, at`.
fn add(r: u8, s: u8, t: u8) -> [u8; 3] {
    [t << 4, r << 4 | s, 0x80]
}

/// The probe's code builder: a function from byte `start` of the line at `at` whose last
/// instruction ends at byte `end`, as `nop3; movi a2, id; <nop.n and at most one nop3>; exit`,
/// where the exit is `ret.n` or a `j` to [`STUB`]. Returns the bytes from the line's start.
fn function(at: u32, start: u32, end: u32, jump: bool, id: u8) -> Vec<u8> {
    let tail = if jump { 3 } else { 2 };
    let mut fill = end as i32 - start as i32 - 6 - tail;
    assert!(fill >= 0 && fill != 1, "no function of {start}..{end}");
    let mut code = vec![0; start as usize];
    code.extend(NOP3);
    code.extend(movi_a2(id));
    if fill % 2 == 1 {
        code.extend(NOP3);
        fill -= 3;
    }
    for _ in 0..fill / 2 {
        code.extend(NOP_N);
    }
    if jump {
        code.extend(j(at + code.len() as u32, STUB));
    } else {
        code.extend(RET_N);
    }
    assert_eq!(code.len(), end as usize);
    code
}

/// The probe's `fb`: `nop3; movi a2, 99; ret.n`, 8 bytes from the start of its line.
fn fb() -> Vec<u8> {
    let mut code = NOP3.to_vec();
    code.extend(movi_a2(99));
    code.extend(RET_N);
    code
}

enum Item {
    Raw(Vec<u8>),
    L32r(u8, usize),
}

/// A program for the PRO CPU that sets the board's clocks and SPI0 registers, then runs the
/// test's sequence from SRAM and stores the `CCOUNT` values it reads at `DATA_SRAM`.
struct Probe {
    literals: Vec<u32>,
    items: Vec<Item>,
    /// Bytes of code so far, from the program's entry, which is word-aligned.
    len: u32,
    saved: usize,
    /// Code to place in PSRAM: (offset in page 0, bytes).
    code: Vec<(u32, Vec<u8>)>,
    /// Bytes to place in SRAM: (data-bus address, bytes).
    sram: Vec<(u32, Vec<u8>)>,
}

impl Probe {
    fn new() -> Probe {
        let mut probe = Probe {
            literals: Vec::new(),
            items: Vec::new(),
            len: 0,
            saved: 0,
            code: vec![(STUB - CODE, RET_N.to_vec())],
            sram: Vec::new(),
        };
        for (addr, value) in [
            // 240 MHz CPU from the PLL.
            (SYSTEM + 0x60, 1 << 10),
            (SYSTEM + 0x10, 0x6),
            // SPI0 as on the board: 160 MHz MSPI core clock, 80 MHz octal DDR PSRAM, read dummy
            // 17 + 1 extra.
            (SPI0 + crate::s3::psram::SPI0_CORE_CLK_SEL, 0x0000_0002),
            (SPI0 + crate::s3::psram::SPI0_SRAM_CLK, 0x0001_0001),
            (SPI0 + crate::s3::psram::SPI0_CACHE_SCTRL, 0x01f7_c479),
            (SPI0 + crate::s3::psram::SPI0_SMEM_AC, 0x0400_b18f),
            (SPI0 + crate::s3::psram::SPI0_SMEM_TIMING_CALI, 0x0000_0007),
            // DCache 32 KB, 32-byte lines; ICache 16 KB, 8 ways, 32-byte lines.
            (EXTMEM + crate::s3::psram::EXTMEM_DCACHE_CTRL, 0x0000_0009),
            (EXTMEM + crate::s3::icache::EXTMEM_ICACHE_CTRL, 0x0000_000b),
        ] {
            probe.set(addr, value);
        }
        probe.l32r(6, DATA_SRAM);
        // Brings the stub into the ICache.
        probe.call(STUB);
        probe
    }

    fn literal(&mut self, value: u32) -> usize {
        match self.literals.iter().position(|&v| v == value) {
            Some(k) => k,
            None => {
                self.literals.push(value);
                self.literals.len() - 1
            }
        }
    }

    fn l32r(&mut self, t: u8, value: u32) -> &mut Probe {
        let k = self.literal(value);
        self.items.push(Item::L32r(t, k));
        self.len += 3;
        self
    }

    fn raw(&mut self, bytes: &[u8]) -> &mut Probe {
        self.items.push(Item::Raw(bytes.to_vec()));
        self.len += bytes.len() as u32;
        self
    }

    /// Pads with `nop` and `nop.n` to a word boundary. A timed sequence that starts there lies
    /// at the same offsets in its words wherever it falls in the program, so the core's own
    /// costs that hang on them, such as a return into an instruction that crosses a word, are
    /// the same in a cold run and a cached one and drop out of the cost.
    fn align(&mut self) -> &mut Probe {
        match self.len % 4 {
            1 => self.raw(&NOP3).raw(&NOP_N),
            2 => self.raw(&NOP_N),
            3 => self.raw(&NOP3),
            _ => self,
        }
    }

    /// Starts a timed span at a word boundary: reads `CCOUNT` into a12.
    fn mark(&mut self) -> &mut Probe {
        self.align().rsr(12)
    }

    /// Stores `value` at `addr`, with a10 and a11.
    fn set(&mut self, addr: u32, value: u32) -> &mut Probe {
        self.l32r(10, addr).l32r(11, value);
        self.raw(&[0xb2, 0x6a, 0x00])
    }

    /// `l32i at, as, offset`.
    fn l32i(&mut self, t: u8, s: u8, offset: u8) -> &mut Probe {
        self.raw(&[t << 4 | 2, 0x20 | s, offset / 4])
    }

    /// `s32i at, as, offset`.
    fn s32i(&mut self, t: u8, s: u8, offset: u8) -> &mut Probe {
        self.raw(&[t << 4 | 2, 0x60 | s, offset / 4])
    }

    fn rsr(&mut self, t: u8) -> &mut Probe {
        self.raw(&rsr_ccount(t))
    }

    /// The probe's counted loop, `1: addi a8, a8, -1; bnez a8, 1b`, with a8 set to `n` first.
    fn counted(&mut self, n: u8) -> &mut Probe {
        self.raw(&[0x82, 0xa0, n])
            .raw(&[0x82, 0xc8, 0xff, 0x56, 0x98, 0xff])
    }

    /// About `4 * n` cycles of nothing.
    fn idle(&mut self, n: u8) -> &mut Probe {
        self.counted(n)
    }

    /// Stores register `t` in the next result slot, and returns the slot.
    fn save(&mut self, t: u8) -> usize {
        let k = self.saved;
        self.saved += 1;
        self.s32i(t, 6, 4 * (k % 64) as u8);
        if k % 64 == 63 {
            // `addmi a6, a6, 256`: slot k stays at `DATA_SRAM + 4k`.
            self.raw(&[0x62, 0xd6, 0x01]);
        }
        k
    }

    fn call(&mut self, target: u32) -> &mut Probe {
        self.l32r(9, target).raw(&callx0(9))
    }

    /// Times a call of `target`, and returns the result slot of its time.
    fn time_call(&mut self, target: u32) -> usize {
        self.align().l32r(9, target).rsr(12).raw(&callx0(9)).rsr(13);
        let k = self.save(12);
        self.save(13);
        k
    }

    /// Drops `lines` instruction cache lines from `addr`.
    fn icache_drop(&mut self, addr: u32, lines: u32) -> &mut Probe {
        self.set(ICACHE_SYNC_ADDR, addr)
            .set(ICACHE_SYNC_SIZE, lines)
            .set(ICACHE_SYNC_CTRL, 1)
    }

    /// Places `bytes` at instruction-bus address `at`.
    fn place(&mut self, at: u32, bytes: Vec<u8>) {
        self.code.push((at - CODE, bytes));
    }

    /// The chip, ready to run the program. MMU slot `k` maps PSRAM page `k`, for the first 64.
    fn chip(&self) -> Esp32s3 {
        let mut program = Program::new(&self.literals);
        for item in &self.items {
            match item {
                Item::Raw(bytes) => program.raw(bytes),
                Item::L32r(t, k) => program.l32r(*t, *k),
            };
        }
        program.raw(&LOOP);
        let mut chip = setup_chip(
            program.chip(),
            true,
            &(0..64).map(|k| (k, 0x8000 + k)).collect::<Vec<_>>(),
        );
        let psram = chip.soc.psram_mut().expect("PSRAM");
        for (offset, bytes) in &self.code {
            psram.spi_write(*offset, bytes).unwrap();
        }
        for (addr, bytes) in &self.sram {
            chip.soc.poke(*addr, bytes);
        }
        chip
    }

    /// Runs the program and returns the result slots.
    fn run(&self) -> Vec<u32> {
        let mut chip = self.chip();
        assert_eq!(chip.run_until(c(100_000)), None);
        assert_eq!(chip.unmodeled().count(), 0);
        self.results(&mut chip)
    }

    /// The result slots `chip` holds.
    fn results(&self, chip: &mut Esp32s3) -> Vec<u32> {
        (0..self.saved)
            .map(|k| chip.load_word(DATA_SRAM + 4 * k as u32).unwrap())
            .collect()
    }
}

/// The time between result slots `k` and `k + 1`.
fn span(results: &[u32], k: usize) -> i64 {
    i64::from(results[k + 1].wrapping_sub(results[k]))
}

/// Collects each check's model and board costs, and fails listing every one outside its
/// bounds.
#[derive(Default)]
struct Checks(Vec<(String, i64, i64, i64, i64)>);

impl Checks {
    /// The model's cost lies from the board's to [`ABOVE`] over it.
    fn check(&mut self, name: impl Into<String>, model: i64, board: i64) {
        self.within(name, model, board, 0, ABOVE);
    }

    /// The model's cost lies from the board's to `above` over it.
    fn slower_by(&mut self, name: impl Into<String>, model: i64, board: i64, above: i64) {
        self.within(name, model, board, 0, above);
    }

    /// The model's cost lies from `below` under the board's to `above` over it.
    fn within(&mut self, name: impl Into<String>, model: i64, board: i64, below: i64, above: i64) {
        self.0.push((name.into(), model, board, below, above));
    }

    fn verify(self) {
        let off = |&(_, model, board, below, above): &(String, i64, i64, i64, i64)| {
            model < board - below || model > board + above
        };
        let report: Vec<String> = self
            .0
            .iter()
            .map(|check| {
                let (name, model, board, ..) = check;
                let mark = if off(check) { "  <-- off" } else { "" };
                format!("{name}: model {model}, board {board}{mark}")
            })
            .collect();
        if std::env::var_os("PSRAM_TIMING_REPORT").is_some() {
            eprintln!("{}", report.join("\n"));
        }
        assert!(
            !self.0.iter().any(off),
            "costs off the board's:\n{}",
            report.join("\n")
        );
    }
}

/// A fresh data line for sample `k`: 1056 bytes apart, as on the board, so each is in its own
/// set and SPI0 page.
fn data_line(k: u32) -> u32 {
    DATA + k * 1056
}

/// Times `body`, which uses a5 as the line's address, on a cold line after SPI0 idles, then on
/// the same line once cached. Returns `(cold, cached)`.
fn cold_and_cached(probe: &mut Probe, line: u32, body: &dyn Fn(&mut Probe)) -> (usize, usize) {
    probe.l32r(5, line).idle(250).mark();
    body(probe);
    probe.rsr(13);
    let cold = probe.save(12);
    probe.save(13);
    probe.idle(250).mark();
    body(probe);
    probe.rsr(13);
    let cached = probe.save(12);
    probe.save(13);
    (cold, cached)
}

/// A data load or store miss waits for its own word: the line arrives from word 0, 6 cycles a
/// word, and the first word 78 cycles after the fill starts. A second access to a line still
/// filling waits for its word too, and a store waits as a load does.
#[test]
fn a_data_miss_waits_for_its_word_as_on_the_board() {
    let mut probe = Probe::new();
    let mut cases: Vec<(String, usize, usize, i64)> = Vec::new();
    let mut line = 0;
    let mut next_line = || {
        line += 1;
        data_line(line)
    };
    // The board's `ld_idle_o*` less its cached load, 4.
    for w in 0..8u8 {
        let (cold, cached) = cold_and_cached(&mut probe, next_line(), &|p| {
            p.l32i(3, 5, 4 * w).raw(&add(3, 3, 3));
        });
        let board = [84, 90, 96, 102, 108, 114, 120, 126][usize::from(w)] - 4;
        cases.push((format!("load word {w}"), cold, cached, board));
    }
    // `st_idle_o0` and `st_idle_o28` less the cached store, 7.
    for (w, board) in [(0, 86 - 7), (7, 128 - 7)] {
        let (cold, cached) = cold_and_cached(&mut probe, next_line(), &|p| {
            p.s32i(3, 5, 4 * w).raw(&MEMW);
        });
        cases.push((format!("store word {w}"), cold, cached, board));
    }
    // `stld_idle_o0` and `stld_idle_o28` less the cached store then load, 6.
    for (w, board) in [(0, 84 - 6), (7, 126 - 6)] {
        let (cold, cached) = cold_and_cached(&mut probe, next_line(), &|p| {
            p.s32i(3, 5, 4 * w).l32i(3, 5, 4 * w).raw(&add(3, 3, 3));
        });
        cases.push((format!("store then load word {w}"), cold, cached, board));
    }
    // `ld2_idle_*` less two cached loads, 7: the second load meets the line still filling.
    for (first, second, board) in [
        (0, 28, 125 - 7),
        (28, 0, 129 - 7),
        (0, 4, 89 - 7),
        (12, 16, 107 - 7),
    ] {
        let (cold, cached) = cold_and_cached(&mut probe, next_line(), &|p| {
            p.l32i(3, 5, first).l32i(4, 5, second).raw(&add(3, 3, 4));
        });
        cases.push((
            format!("load byte {first}, then byte {second} of the filling line"),
            cold,
            cached,
            board,
        ));
    }
    let results = probe.run();
    let mut checks = Checks::default();
    for (name, cold, cached, board) in cases {
        checks.check(name, span(&results, cold) - span(&results, cached), board);
    }
    checks.verify();
}

/// A timed case: its name, the slot of its start, whether it ran cold, and the board's cost at
/// a gap.
type Case = (String, usize, bool, fn(i64) -> i64);

/// Two data misses a counted gap apart: the second starts no sooner than 121 cycles after the
/// first, so it waits for what is left of that. The board's second miss costs
/// `78 + max(0, 38 - gap)` over a hit for word 0, 42 more for word 7, and a store
/// `78 + max(0, 34 - gap)`, where `gap` runs from the first's result to the second's
/// instruction. The model queues a store as it does a load, so a store that waits for SPI0
/// costs up to 6 cycles more than on the board, and never less.
#[test]
fn a_second_data_miss_queues_behind_the_first_as_on_the_board() {
    let mut probe = Probe::new();
    // (name, slot of A's start, cold, the board's cost at a gap)
    let mut cases: Vec<Case> = Vec::new();
    let mut k = 0;
    for (kind, ns) in [
        (
            "load word 0",
            &[1u8, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 20, 30][..],
        ),
        ("load word 7", &[1, 4, 7, 12, 20][..]),
        ("store word 0", &[1, 3, 5, 7, 10, 20][..]),
    ] {
        let board: fn(i64) -> i64 = match kind {
            "load word 0" => |gap| 78 + (38 - gap).max(0),
            "load word 7" => |gap| 120 + (38 - gap).max(0),
            _ => |gap| 78 + (34 - gap).max(0),
        };
        for &n in ns {
            for cold in [true, false] {
                k += 1;
                let a = DATA + k * 2112 * 4;
                let b = a + 4224 + if kind == "load word 7" { 28 } else { 0 };
                if !cold {
                    probe.l32r(5, a).l32r(10, b).l32i(3, 5, 0).l32i(4, 10, 0);
                }
                probe.l32r(5, a).l32r(10, b).idle(250).raw(&[0x82, 0xa0, n]);
                probe.mark().l32i(3, 5, 0).raw(&add(3, 3, 3)).rsr(13);
                probe.raw(&[0x82, 0xc8, 0xff, 0x56, 0x98, 0xff]).rsr(14);
                if kind == "store word 0" {
                    probe.s32i(4, 10, 0).raw(&MEMW);
                } else {
                    probe.l32i(4, 10, 0).raw(&add(4, 4, 4));
                }
                probe.rsr(15);
                let slot = probe.save(12);
                for t in 13..=15 {
                    probe.save(t);
                }
                cases.push((format!("{kind} after {n} loops"), slot, cold, board));
            }
        }
    }
    let results = probe.run();
    let mut checks = Checks::default();
    for pair in cases.chunks(2) {
        let [(name, cold, _, board), (_, cached, _, _)] = pair else {
            unreachable!()
        };
        let gap = span(&results, cold + 1);
        let cost = span(&results, cold + 2) - span(&results, cached + 2);
        if name.starts_with("store") {
            checks.slower_by(format!("{name}, gap {gap}"), cost, board(gap), 6);
        } else {
            checks.check(format!("{name}, gap {gap}"), cost, board(gap));
        }
        // The first miss, on idle SPI0, costs its word 0: the board's 83 over a hit of 5.
        let first = span(&results, *cold) - span(&results, *cached);
        checks.check(format!("{name}: first miss"), first, 78);
    }
    checks.verify();
}

/// The board's cost of `fa` cold, of `fb` cold less warm after a 400-cycle gap, and of `fb`
/// cold less warm straight after `fa`, for an `fa` from byte 0 that ends at byte `e` of its
/// line and leaves by `ret.n`, and `fb` at the start of the next line.
const RET_BOARD: [(u32, i64, i64, i64); 10] = [
    (8, 101, 88, 107),
    (12, 108, 88, 101),
    (16, 114, 88, 95),
    (20, 120, 88, 89),
    (22, 123, 89, 90),
    (24, 126, 88, 89),
    (26, 131, 0, 81),
    (28, 132, 0, 80),
    (30, 212, 0, 1),
    (32, 213, 0, 1),
];

/// The same for an `fa` that leaves by a `j` to a cached `ret.n`.
const J_BOARD: [(u32, i64, i64, i64); 7] = [
    (16, 117, 88, 92),
    (20, 123, 88, 89),
    (24, 127, 88, 89),
    (26, 134, 0, 76),
    (28, 137, 0, 75),
    (30, 215, 0, 0),
    (32, 216, 0, 0),
];

/// The board's cost of `fa` while its line is cached and only the next line is cold, and of
/// `fb` cold less warm 400 cycles later.
const CACHED_BOARD: [(u32, i64, i64); 5] = [
    (16, 16, 90),
    (24, 20, 89),
    (28, 22, 0),
    (30, 102, 0),
    (32, 102, 0),
];

/// Where case `k`'s `fa` starts: a line of its own in PSRAM page 0, with `fb` in the next.
fn case_line(k: u32) -> u32 {
    CODE + 0x100 + 0x100 * k
}

/// The instruction fetch needs the word after the one an instruction ends in, and asks for the
/// next line once it holds the last word but one. So code that ends in word 6 of its line
/// leaves the next line filling, code that ends in word 7 waits for the next line's word 0, and
/// a jump or return does not cancel either.
#[test]
fn the_instruction_fetch_runs_ahead_into_the_next_line_as_on_the_board() {
    let mut probe = Probe::new();
    // (name, board fa, board g400, board tight, slots)
    let mut cases = Vec::new();
    let mut k = 0;
    for (jump, table) in [(false, &RET_BOARD[..]), (true, &J_BOARD[..])] {
        for &(e, fa_board, g400_board, tight_board) in table {
            let at = case_line(k);
            k += 1;
            probe.place(at, function(at, 0, e, jump, 1));
            probe.place(at + 32, fb());
            // fa cold, then fb cold 400 cycles later, then both warm.
            probe.icache_drop(at, 2).idle(250);
            let fa_cold = probe.time_call(at);
            probe.idle(100);
            let fb_cold = probe.time_call(at + 32);
            let fb_warm = probe.time_call(at + 32);
            let fa_warm = probe.time_call(at);
            // fa cold, then fb cold straight after; then both warm.
            probe.icache_drop(at, 2).idle(250);
            probe
                .align()
                .l32r(9, at)
                .l32r(10, at + 32)
                .rsr(12)
                .raw(&callx0(9))
                .rsr(13)
                .raw(&callx0(10))
                .rsr(14);
            let tight_cold = probe.save(12);
            probe.save(13);
            probe.save(14);
            probe
                .mark()
                .raw(&callx0(9))
                .rsr(13)
                .raw(&callx0(10))
                .rsr(14);
            let tight_warm = probe.save(12);
            probe.save(13);
            probe.save(14);
            let exit = if jump { "j" } else { "ret.n" };
            cases.push((
                format!("fa ending at byte {e} by {exit}"),
                (fa_board, g400_board, tight_board),
                (fa_cold, fa_warm, fb_cold, fb_warm, tight_cold, tight_warm),
            ));
        }
    }
    // fa cached, only fb's line cold.
    let mut cached = Vec::new();
    for &(e, fa_board, g400_board) in &CACHED_BOARD {
        let at = case_line(k);
        k += 1;
        probe.place(at, function(at, 0, e, false, 1));
        probe.place(at + 32, fb());
        probe.icache_drop(at, 2).call(at).idle(100);
        probe.icache_drop(at + 32, 1).idle(250);
        let fa = probe.time_call(at);
        probe.idle(100);
        let fb_cold = probe.time_call(at + 32);
        let fb_warm = probe.time_call(at + 32);
        cached.push((e, fa_board, g400_board, fa, fb_cold, fb_warm));
    }
    // fa from byte 16 or 24 to the end of its line.
    let mut mid = Vec::new();
    for start in [16, 24] {
        let at = case_line(k);
        k += 1;
        probe.place(at, function(at, start, 32, false, 1));
        probe.place(at + 32, fb());
        probe.icache_drop(at, 2).idle(250);
        let fa = probe.time_call(at + start);
        probe.idle(100);
        let fb_cold = probe.time_call(at + 32);
        let fb_warm = probe.time_call(at + 32);
        mid.push((start, fa, fb_cold, fb_warm));
    }

    let r = probe.run();
    let mut checks = Checks::default();
    // The board's fa from byte 0 to byte 16, cold, less its fa warm, 16.
    let (mut model_fa16, mut model_j16) = (0, 0);
    for (name, _, (fa_cold, fa_warm, ..)) in &cases {
        if name == "fa ending at byte 16 by ret.n" {
            model_fa16 = span(&r, *fa_cold);
            checks.check(
                format!("{name}: fa cold less warm"),
                span(&r, *fa_cold) - span(&r, *fa_warm),
                114 - 16,
            );
        }
        if name == "fa ending at byte 16 by j" {
            model_j16 = span(&r, *fa_cold);
        }
    }
    for (name, (fa_board, g400_board, tight_board), slots) in &cases {
        let (fa_cold, fa_warm, fb_cold, fb_warm, tight_cold, tight_warm) = *slots;
        // fa's cost against the same function ending at byte 16: the same calls, so only the
        // cold lines differ. The board's `j` ending at byte 28 cost 20 over its byte-16 one
        // (22 in one capture), 2 more than the words it waits for, which are those of the `j`
        // ending at byte 26 and the `ret.n` ending at byte 28, and those cost the board what
        // their words say. Three later captures, of 512 calls each over 8 sets of fresh lines,
        // gave 20 in every set. Called straight after another function, it cost only 1 over the
        // `j` ending at byte 26, so the 2 hang on the calling code, not on the `j`. The model
        // costs it what its words say, so it alone may lie 2 under.
        let (model16, board16) = if name.ends_with("j") {
            (model_j16, 117)
        } else {
            (model_fa16, 114)
        };
        let below = if name == "fa ending at byte 28 by j" {
            2
        } else {
            0
        };
        let _ = fa_warm;
        checks.within(
            format!("{name}: fa cold, over the one ending at byte 16"),
            span(&r, fa_cold) - model16,
            fa_board - board16,
            below,
            ABOVE,
        );
        checks.check(
            format!("{name}: fb 400 cycles later"),
            span(&r, fb_cold) - span(&r, fb_warm),
            *g400_board,
        );
        // Called straight after fa, fb asks for its line sooner than on the board, as the
        // model's call and return run 2 to 3 cycles faster (a warm fb takes 9 or 10 cycles
        // against the board's 12), so it waits that much longer for SPI0. A wait for SPI0 does
        // not hang on the first word's arrival, so it does not have the board's 76 to 80.
        checks.slower_by(
            format!("{name}: fb straight after"),
            span(&r, tight_cold + 1) - span(&r, tight_warm + 1),
            *tight_board,
            7,
        );
    }
    // With fa cached, fa costs nothing more until it ends in word 7, where it waits for the
    // next line. Against the one ending at byte 16, as above.
    let cached16 = span(&r, cached[0].3);
    for &(e, fa_board, g400_board, fa, fb_cold, fb_warm) in &cached {
        checks.check(
            format!("cached fa ending at byte {e}: fa, over the one ending at byte 16"),
            span(&r, fa) - cached16,
            fa_board - 16,
        );
        checks.check(
            format!("cached fa ending at byte {e}: fb 400 cycles later"),
            span(&r, fb_cold) - span(&r, fb_warm),
            g400_board,
        );
    }
    // From the middle of a line to its end, as from its start: fa 213 and fb free on the
    // board, as for the fa from byte 0 to byte 32.
    for &(start, fa, fb_cold, fb_warm) in &mid {
        checks.check(
            format!("fa from byte {start} to 32: fa, over the one from byte 0 to 16"),
            span(&r, fa) - model_fa16,
            213 - 114,
        );
        checks.check(
            format!("fa from byte {start} to 32: fb 400 cycles later"),
            span(&r, fb_cold) - span(&r, fb_warm),
            0,
        );
    }
    checks.verify();
}

/// Straight-line code across cold lines runs at one line per 123 cycles: each next line is
/// asked for 3 cycles after the fetch holds word 7 of the line before. On the board, a function
/// of `n` lines of `nop.n` ending with `ret.n` in bytes 30 and 31 costs this much cold less
/// warm, with the line after it cached, and with it cold too.
#[test]
fn straight_line_code_streams_through_cold_lines_as_on_the_board() {
    const BOARD: [(u32, i64, i64); 5] = [
        (1, 110, 187),
        (2, 215, 294),
        (3, 322, 402),
        (4, 430, 509),
        (8, 857, 936),
    ];
    let mut probe = Probe::new();
    let mut cases = Vec::new();
    for (k, &(n, next_cached, next_cold)) in BOARD.iter().enumerate() {
        let at = CODE + 0x8000 + 0x400 * k as u32;
        let mut code = NOP3.to_vec();
        code.extend(movi_a2(40));
        while code.len() < 32 * n as usize - 2 {
            code.extend(NOP_N);
        }
        code.extend(RET_N);
        probe.place(at, code);
        for (inv, board) in [(n, next_cached), (n + 1, next_cold)] {
            probe.icache_drop(at, n + 1).call(at).idle(100);
            probe.icache_drop(at, inv).idle(250);
            let cold = probe.time_call(at);
            let warm = probe.time_call(at);
            cases.push((format!("{n} lines, {inv} cold"), cold, warm, board));
        }
    }
    let r = probe.run();
    let mut checks = Checks::default();
    for (name, cold, warm, board) in cases {
        checks.check(name, span(&r, cold) - span(&r, warm), board);
    }
    checks.verify();
}

/// Instruction and data fills share SPI0's one queue: a data miss just after a cold call waits
/// for the call's fill, and a cold call just after a data miss waits for the data fill. The
/// board's data miss after an 8-byte cold function costs `78 + max(0, 21 - gap)` over a hit,
/// and a cold 8-byte function after a data miss `89 + max(0, 36 - gap)` over its warm call.
/// The model returns from the function a few cycles sooner than the board, so its data miss
/// asks for SPI0 sooner and waits up to that much longer.
#[test]
fn instruction_and_data_fills_share_spi0_as_on_the_board() {
    let mut probe = Probe::new();
    let mut i_then_d = Vec::new();
    let mut d_then_i = Vec::new();
    let mut k = 0;
    for n in [1u8, 3, 5, 7, 9, 12, 20] {
        for cold in [true, false] {
            let at = case_line(k);
            let line = DATA + k * 2112 * 4;
            k += 1;
            probe.place(at, function(at, 0, 8, false, 1));
            if cold {
                probe.icache_drop(at, 1);
            } else {
                probe.call(at).l32r(5, line).l32i(3, 5, 0);
            }
            probe
                .l32r(5, line)
                .l32r(9, at)
                .idle(250)
                .raw(&[0x82, 0xa0, n]);
            probe.mark().raw(&callx0(9)).rsr(13);
            probe.raw(&[0x82, 0xc8, 0xff, 0x56, 0x98, 0xff]).rsr(14);
            probe.l32i(3, 5, 0).raw(&add(3, 3, 3)).rsr(15);
            let slot = probe.save(12);
            for t in 13..=15 {
                probe.save(t);
            }
            i_then_d.push(slot);
        }
        for cold in [true, false] {
            let at = case_line(k);
            let line = DATA + k * 2112 * 4;
            k += 1;
            probe.place(at, fb());
            if cold {
                probe.icache_drop(at, 1);
            } else {
                probe.call(at).l32r(5, line).l32i(3, 5, 0);
            }
            probe
                .l32r(5, line)
                .l32r(9, at)
                .idle(250)
                .raw(&[0x82, 0xa0, n]);
            probe.mark().l32i(3, 5, 0).raw(&add(3, 3, 3)).rsr(13);
            probe.raw(&[0x82, 0xc8, 0xff, 0x56, 0x98, 0xff]).rsr(14);
            probe.raw(&callx0(9)).rsr(15);
            let slot = probe.save(12);
            for t in 13..=15 {
                probe.save(t);
            }
            d_then_i.push(slot);
        }
    }
    let r = probe.run();
    let mut checks = Checks::default();
    for pair in i_then_d.chunks(2) {
        let gap = span(&r, pair[0] + 1);
        let cost = span(&r, pair[0] + 2) - span(&r, pair[1] + 2);
        checks.slower_by(
            format!("data miss {gap} cycles after a cold call"),
            cost,
            78 + (21 - gap).max(0),
            6,
        );
    }
    for pair in d_then_i.chunks(2) {
        let gap = span(&r, pair[0] + 1);
        let cost = span(&r, pair[0] + 2) - span(&r, pair[1] + 2);
        checks.check(
            format!("cold call {gap} cycles after a data miss"),
            cost,
            89 + (36 - gap).max(0),
        );
    }
    checks.verify();
}

/// A loop that reads 64 KB of cold PSRAM a word at a time, 4 cycles a word when cached, as the
/// board's C loop ran: each line costs its 8 words' arrival, 78 + 7 * 6 cycles, and the loop's
/// last pass, so on the board 94 cycles a line more than the cached loop
/// ((258,060 - 4 * 16,398) / 2048).
#[test]
fn a_streaming_read_costs_94_cycles_a_line_as_on_the_board() {
    let mut probe = Probe::new();
    let read = |probe: &mut Probe, bytes: u32| {
        // `loop a11, 1f; l32i a3, a5, 0; xor a4, a4, a3; addi a5, a5, 4; nop.n; 1:`, 4 cycles
        // a word, as the board's loop ran.
        probe.align().l32r(5, DATA).l32r(11, bytes / 4).rsr(12);
        probe.raw(&[0x76, 0x8b, 0x0a]);
        probe.raw(&[0x32, 0x25, 0x00, 0x30, 0x44, 0x30, 0x52, 0xc5, 0x04]);
        probe.raw(&NOP_N);
        probe.rsr(13);
        let k = probe.save(12);
        probe.save(13);
        k
    };
    // `movi a2, 0; wsr a2, ps; rsync`: a loop loops back only with `PS.EXCM` clear.
    probe.raw(&[0x22, 0xa0, 0x00, 0x20, 0xe6, 0x13, 0x10, 0x20, 0x00]);
    let cold = read(&mut probe, 0x1_0000);
    read(&mut probe, 0x4000);
    let cached = read(&mut probe, 0x4000);
    let r = probe.run();
    let mut checks = Checks::default();
    checks.check(
        "cached loop, cycles a word",
        (span(&r, cached) + 2048) / 4096,
        (16_398 + 2048) / 4096,
    );
    let per_line = |cold: i64, cached: i64| (cold - 4 * cached + 1024) / 2048;
    checks.check(
        "64 KB cold, cycles a line over the cached loop",
        per_line(span(&r, cold), span(&r, cached)),
        per_line(258_060, 16_398),
    );
    checks.verify();
}

/// A miss whose victim is dirty writes the victim back first, 100 cycles of SPI0, as on the
/// board, where it cost 203 cycles against 103 for a clean victim, back to back.
#[test]
fn a_dirty_victim_adds_its_writeback_as_on_the_board() {
    let mut probe = Probe::new();
    let mut costs = Vec::new();
    for (k, dirty) in [false, true].into_iter().enumerate() {
        let base = DATA + 0x100 * k as u32;
        // Four lines of one set, stored to or loaded, then a fifth, which evicts the first.
        for way in 0..4 {
            probe.l32r(5, base + way * 0x2000);
            if dirty {
                probe.s32i(3, 5, 0);
            } else {
                probe.l32i(3, 5, 0);
            }
        }
        let (cold, cached) = cold_and_cached(&mut probe, base + 4 * 0x2000, &|p| {
            p.l32i(3, 5, 0).raw(&add(3, 3, 3));
        });
        costs.push((cold, cached));
    }
    let r = probe.run();
    let cost = |(cold, cached): (usize, usize)| span(&r, cold) - span(&r, cached);
    let mut checks = Checks::default();
    checks.check("clean victim", cost(costs[0]), 103 - 5 - 20);
    checks.check(
        "dirty victim over a clean one",
        cost(costs[1]) - cost(costs[0]),
        203 - 103,
    );
    checks.verify();
}

/// The bytes of each GDMA transfer the board's probe sent: 32 KB on SPI2's four lanes, from
/// PSRAM or, for the control, from internal SRAM, through GDMA OUT channel 0 in 32-byte bursts.
const TXN: u32 = 32 * 1024;
const TX_PSRAM: u32 = 0x3c20_0000;
const TX_SRAM: u32 = 0x3fc9_0000;
/// The GDMA descriptor lists for the two buffers, in SRAM.
const LIST_PSRAM: u32 = 0x3fca_0000;
const LIST_SRAM: u32 = 0x3fca_1000;
/// The data the misses read: MMU slots 16 to 31, 1 MB of PSRAM.
const MISSES: u32 = 0x3c10_0000;
/// Where the timed misses keep their `CCOUNT` pairs, 2 KB a run.
const RAW: u32 = 0x3fcc_0000;
/// The board's misses back to back, and its misses after an idle gap, a run.
const B2B: u32 = 128;
const IDLE: u32 = 32;

/// `l32i at, as, offset`, as bytes.
fn l32i(t: u8, s: u8, offset: u8) -> [u8; 3] {
    [t << 4 | 2, 0x20 | s, offset / 4]
}

/// `addi at, as, imm`.
fn addi(t: u8, s: u8, imm: i8) -> [u8; 3] {
    [t << 4 | 2, 0xc0 | s, imm as u8]
}

/// `bbsi as, bit, target`, at `pc`.
fn bbsi(s: u8, bit: u8, pc: u32, target: u32) -> [u8; 3] {
    let imm = target.wrapping_sub(pc).wrapping_sub(4) as u8;
    [(bit & 0xf) << 4 | 7, (0xe | bit >> 4) << 4 | s, imm]
}

/// A GDMA OUT descriptor list at `at` for the [`TXN`] bytes at `buffer`, 4,092 bytes a
/// descriptor, as ESP-IDF's driver builds it.
fn list(at: u32, buffer: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut sent = 0;
    while sent < TXN {
        let len = (TXN - sent).min(4092);
        let last = sent + len == TXN;
        let head = 1 << 31 | u32::from(last) << 30 | len << 12 | len;
        let next = if last {
            0
        } else {
            at + bytes.len() as u32 + 12
        };
        bytes.extend(
            [head, buffer + sent, next]
                .iter()
                .flat_map(|w| w.to_le_bytes()),
        );
        sent += len;
    }
    bytes
}

impl Probe {
    /// Pads with `cycles` cycles of `nop` and `nop.n`, ending at a word boundary.
    fn pad(&mut self, cycles: u32) -> &mut Probe {
        let threes = (0..4)
            .find(|&a| a <= cycles && (self.len + 3 * a + 2 * (cycles - a)).is_multiple_of(4))
            .expect("a padding that ends on a word");
        for _ in 0..threes {
            self.raw(&NOP3);
        }
        for _ in threes..cycles {
            self.raw(&NOP_N);
        }
        self
    }

    /// Sets SPI2 as the board's probe did: a half-duplex transfer of [`TXN`] bytes on four
    /// lanes at `mhz` from the 80 MHz PLL clock, its data from GDMA OUT channel 0, which reads
    /// external RAM in 32-byte bursts.
    fn spi2(&mut self, mhz: u32) -> &mut Probe {
        let clock = match mhz {
            80 => 1 << 31,
            40 => 1 << 12,
            20 => 3 << 12,
            _ => unreachable!("{mhz} MHz"),
        };
        self.set(SYSTEM + 0x1c, 0x640)
            .set(SYSTEM + 0x24, 0x1be)
            .set(SPI2 + 0xe8, 0x7)
            .set(SPI2 + 0x0c, clock)
            .set(SPI2 + 0x10, 1 << 27 | 1 << 13)
            .set(SPI2 + 0x1c, TXN * 8 - 1)
            .set(SPI2 + 0x30, 1 << 28)
            .set(SPI2, 1 << 23)
            .set(GDMA + 0xa8, 0)
            .set(GDMA + 0x64, 1 << 13)
    }

    /// Drops every data cache line, so each miss of the next run is cold.
    fn dcache_drop(&mut self) -> &mut Probe {
        self.set(EXTMEM + crate::s3::psram::EXTMEM_DCACHE_SYNC_SIZE, 0)
            .set(EXTMEM + crate::s3::psram::EXTMEM_DCACHE_SYNC_CTRL, 1)
    }

    /// Starts SPI2 sending the list at `list`: starts GDMA's link, waits about 1,000 cycles for
    /// its FIFOs to fill, as ESP-IDF's driver waits `SPI_EDMA_SETUP_TIME_US`, and sets
    /// `SPI_USR`.
    fn send(&mut self, list: u32) -> &mut Probe {
        self.set(GDMA + 0x80, list & 0xf_ffff | 1 << 21)
            .idle(250)
            .set(SPI2, 1 << 24)
    }

    /// Waits for `SPI_USR` to clear.
    fn wait_sent(&mut self) -> &mut Probe {
        self.l32r(10, SPI2);
        let top = self.len;
        self.raw(&l32i(11, 10, 0));
        let at = self.len;
        self.raw(&bbsi(11, 24, at, top))
    }

    /// One timed miss on the line at `line`, its `CCOUNT` before and after stored at a14, which
    /// moves on 8 bytes: `pad` cycles first, and the whole a whole number of words long, so every
    /// one runs alike.
    fn timed_miss(&mut self, line: u32, pad: u32) -> &mut Probe {
        self.l32r(5, line).pad(pad);
        self.rsr(12).l32i(3, 5, 0).raw(&add(3, 3, 3)).rsr(13);
        self.s32i(12, 14, 0).s32i(13, 14, 4).raw(&addi(14, 14, 8))
    }

    /// The board's contention body: [`B2B`] misses back to back, each on its own line 1,056
    /// bytes on, then [`IDLE`] misses each after an idle gap, their `CCOUNT` pairs from `raw`.
    /// `b2b_pad` and `idle_gap` tune the model's loops to the board's.
    fn contention(&mut self, raw: u32, b2b_pad: u32, idle_gap: (u8, u32)) -> &mut Probe {
        self.l32r(14, raw).align();
        for k in 0..B2B {
            self.timed_miss(MISSES + k * 1056, b2b_pad);
        }
        for k in 0..IDLE {
            self.counted(idle_gap.0);
            self.timed_miss(MISSES + 0x4_0000 + k * 1056, idle_gap.1);
        }
        self
    }

    /// The board's stream: while SPI2 sends, a load of a new line each pass, then a read of
    /// `SPI_CMD`. Saves the passes and the `CCOUNT` before and after, and returns the first slot.
    fn stream(&mut self) -> usize {
        self.l32r(5, MISSES + 0x8_0000)
            .l32r(10, SPI2)
            .raw(&[0x42, 0xa0, 0x00]);
        self.align().rsr(12);
        let top = self.len;
        self.raw(&l32i(3, 5, 0))
            .raw(&[0x30, 0x77, 0x30])
            .raw(&addi(5, 5, 32))
            .raw(&addi(4, 4, 1))
            .raw(&l32i(11, 10, 0));
        let at = self.len;
        self.raw(&bbsi(11, 24, at, top)).rsr(13);
        let k = self.save(4);
        self.save(12);
        self.save(13);
        k
    }
}

/// The `CCOUNT` pairs of `n` timed misses from `raw`.
fn pairs(chip: &mut Esp32s3, raw: u32, n: u32) -> Vec<(i64, i64)> {
    (0..n)
        .map(|k| {
            let mut at = |o| i64::from(chip.load_word(raw + 8 * k + o).unwrap());
            (at(0), at(4))
        })
        .collect()
}

/// Runs `chip` through crystal cycle `limit`, taking the transfers it sends, and returns the
/// fault that ended it, if one did, and the transfers.
fn run_sending(chip: &mut Esp32s3, limit: u64) -> (Option<Halt>, usize) {
    let mut sent = 0;
    while let Some(halt) = chip.run_until(c(limit)) {
        match halt {
            Halt::Change { record: true, .. } => sent += chip.take_transfers().count(),
            Halt::Change { .. } => {}
            halt => return (Some(halt), sent),
        }
    }
    (None, sent)
}

/// The median of `values`.
fn median(values: &[i64]) -> i64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted[sorted.len() / 2]
}

/// The board's GDMA contention measurements at 40 and 20 MHz, the median of three captures of
/// 16 runs each: misses back to back while SPI2 sends 32 KB from PSRAM (`b2b`: of each 128,
/// those that met a burst, 880 and 368 of 2,048, and what each waited, 191 cycles against 83),
/// misses after an idle gap (`idle`: what a miss that waited waited, 109 and 133 cycles against
/// 85), and the misses a stream of them lost to the transfer against one from SRAM over the
/// whole transfer (`stream`).
const GDMA_BOARD: [(u32, i64, i64, i64, i64); 2] = [
    // (MHz, b2b misses that met a burst, b2b wait, idle wait, stream misses lost)
    (40, 56, 108, 24, 3258 - 2339),
    (20, 23, 108, 48, 6535 - 5613),
];
/// The idle misses of 32 that wait in the model, which locks to the burst grid: every one at
/// 40 MHz, where 1,128 cycles fall 24 short of 3 bursts, and every second at 20 MHz, where
/// 2 * 1,128 fall 48 short of 3 bursts. The board's loop drifts by a few cycles, and slipped out
/// of the lock on 53 of its 512 misses at 40 MHz, and waited on 165 of 512 at 20 MHz, a third,
/// so its median there is no wait, where the model's 32 misses split evenly.
const GDMA_IDLE_LOCK: [i64; 2] = [32, 16];
/// The board's stream from SRAM: its misses over the transfer's cycles, 120.0 cycles a miss.
const GDMA_BOARD_STREAM: [(u32, i64, i64); 2] = [(40, 3258, 390_981), (20, 6535, 784_221)];

/// Model padding that puts the model's loops where the board's ran: misses back to back
/// 121 cycles apart, so each asks for SPI0 as the last fill leaves it, as the board's base run
/// shows (each costs its first word and no wait), and misses after an idle gap 1,128 cycles
/// apart, which the board's idle waits put at 360 past a multiple of 384.
const B2B_PAD: u32 = 33;
const IDLE_GAP: (u8, u32) = (250, 41);

/// GDMA's bursts from PSRAM take SPI0 time, first come first served against the data cache's
/// fills: a miss that meets one waits its 108 cycles, misses back to back meet one a burst,
/// misses after an idle gap lock to the burst grid, and a stream of misses loses one every
/// 121 cycles a burst holds SPI0.
#[test]
fn gdma_bursts_from_psram_take_spi0_as_on_the_board() {
    let mut probe = Probe::new();
    probe.sram.push((LIST_PSRAM, list(LIST_PSRAM, TX_PSRAM)));
    probe.sram.push((LIST_SRAM, list(LIST_SRAM, TX_SRAM)));
    probe.dcache_drop().contention(RAW, B2B_PAD, IDLE_GAP);
    let mut streams = Vec::new();
    for (k, &(mhz, ..)) in GDMA_BOARD.iter().enumerate() {
        probe.spi2(mhz).dcache_drop().send(LIST_PSRAM);
        probe.contention(RAW + 0x800 * (k as u32 + 1), B2B_PAD, IDLE_GAP);
        probe.wait_sent();
        let control = probe.dcache_drop().send(LIST_SRAM).stream();
        let psram = probe.dcache_drop().send(LIST_PSRAM).stream();
        streams.push((control, psram));
    }
    let mut chip = probe.chip();
    assert_eq!(
        run_sending(&mut chip, 800_000),
        (None, 3 * GDMA_BOARD.len())
    );
    assert_eq!(chip.unmodeled().count(), 0);
    let r = probe.results(&mut chip);
    let runs: Vec<Vec<(i64, i64)>> = (0..=GDMA_BOARD.len() as u32)
        .map(|k| pairs(&mut chip, RAW + 0x800 * k, B2B + IDLE))
        .collect();
    let base = &runs[0];
    let cost = |&(start, end): &(i64, i64)| end - start;
    let b2b_base = cost(&base[0]);
    let idle_base = cost(&base[B2B as usize]);
    let apart = |misses: &[(i64, i64)]| -> Vec<i64> {
        misses.windows(2).map(|w| w[1].0 - w[0].0).collect()
    };
    if std::env::var_os("PSRAM_TIMING_REPORT").is_some() {
        eprintln!(
            "base: b2b cost {b2b_base}, apart {:?}; idle cost {idle_base}, apart {:?}",
            apart(&base[..B2B as usize]),
            apart(&base[B2B as usize..])
        );
    }
    let mut checks = Checks::default();
    // The probe's loops as the board ran them, which the board's numbers hang on.
    for (name, misses, want) in [
        ("b2b", &base[..B2B as usize], 121),
        ("idle", &base[B2B as usize..], 1128),
    ] {
        for (k, gap) in apart(misses).into_iter().enumerate() {
            checks.within(
                format!("no DMA: {name} misses {k} and {} apart", k + 1),
                gap,
                want,
                0,
                0,
            );
        }
    }
    for (k, &(mhz, met, wait, idle_wait, lost)) in GDMA_BOARD.iter().enumerate() {
        let run = &runs[k + 1];
        let waits: Vec<i64> = run[..B2B as usize]
            .iter()
            .map(|m| cost(m) - b2b_base)
            .collect();
        let met_waits: Vec<i64> = waits.iter().copied().filter(|&w| w > 0).collect();
        checks.within(
            format!("{mhz} MHz: b2b misses that met a burst"),
            met_waits.len() as i64,
            met,
            4,
            4,
        );
        checks.check(
            format!("{mhz} MHz: b2b wait of a miss that met a burst, median"),
            median(&met_waits),
            wait,
        );
        let idle: Vec<i64> = run[B2B as usize..]
            .iter()
            .map(|m| cost(m) - idle_base)
            .collect();
        let idle_waits: Vec<i64> = idle.iter().copied().filter(|&w| w > 0).collect();
        checks.check(
            format!("{mhz} MHz: idle wait of a miss that waited, median"),
            median(&idle_waits),
            idle_wait,
        );
        checks.within(
            format!("{mhz} MHz: idle misses that waited, against the model's lock"),
            idle_waits.len() as i64,
            GDMA_IDLE_LOCK[k],
            0,
            0,
        );
        // The misses the stream lost, as SPI0 cycles a burst at the stream's own cycles a miss.
        let (control, psram) = streams[k];
        let misses = |slot: usize| i64::from(r[slot]);
        let length = |slot: usize| span(&r, slot + 1);
        let (_, board_misses, board_length) = GDMA_BOARD_STREAM[k];
        let per_burst =
            |lost: i64, misses: i64, length: i64| (lost * length + misses * 512) / (misses * 1024);
        if std::env::var_os("PSRAM_TIMING_REPORT").is_some() {
            eprintln!(
                "{mhz} MHz: stream from SRAM {} misses in {}, from PSRAM {} in {}; b2b waits {waits:?}; idle waits {idle:?}",
                misses(control),
                length(control),
                misses(psram),
                length(psram)
            );
        }
        checks.check(
            format!("{mhz} MHz: stream misses lost, as SPI0 cycles a burst"),
            per_burst(
                misses(control) - misses(psram),
                misses(control),
                length(control),
            ),
            per_burst(lost, board_misses, board_length),
        );
    }
    checks.verify();
}

/// At 80 MHz on four lanes SPI2 takes a 32-byte burst every 192 cycles. Alone, GDMA's bursts
/// keep up, as on the board, where a transfer with the CPU spinning failed once in 48. Against
/// misses back to back each burst waits for a fill, one every 230 cycles, and the FIFOs drain:
/// on the board every such transfer underflowed, after about 18 bursts (298 of 16 runs' misses
/// met one), and ESP-IDF reported `DMA TX underflow`. The model ends the run at the transfer's
/// end with SPI2's `dma_underflow` and sends nothing. From SRAM nothing underflows.
#[test]
fn gdma_falling_behind_spi2_at_80_mhz_ends_the_run() {
    let probe = |list_at: u32, misses: bool| {
        let mut probe = Probe::new();
        probe.sram.push((LIST_PSRAM, list(LIST_PSRAM, TX_PSRAM)));
        probe.sram.push((LIST_SRAM, list(LIST_SRAM, TX_SRAM)));
        probe.spi2(80).dcache_drop().send(list_at);
        // The program offset just past the store that sets `SPI_USR`.
        let usr = probe.len;
        if misses {
            probe.contention(RAW, B2B_PAD, IDLE_GAP);
        }
        probe.wait_sent();
        (probe, usr)
    };
    // From PSRAM against misses back to back, or a stream of them: the run ends at the
    // transfer's end.
    let mut streamed = Probe::new();
    streamed.sram.push((LIST_PSRAM, list(LIST_PSRAM, TX_PSRAM)));
    streamed.spi2(80).dcache_drop().send(LIST_PSRAM).stream();
    let (halt, sent) = run_sending(&mut streamed.chip(), 100_000);
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::Setting("SPI2", Setting::DmaUnderflow, _)
            ))
        ),
        "{halt:?}"
    );
    assert_eq!(sent, 0);
    let (faulting, usr) = probe(LIST_PSRAM, true);
    let mut chip = faulting.chip();
    let (halt, sent) = run_sending(&mut chip, 100_000);
    let Some(Halt::Fault(at, Fault::Setting("SPI2", Setting::DmaUnderflow, pc))) = halt else {
        panic!("{halt:?}");
    };
    assert_eq!(
        sent, 0,
        "the transfer that underflowed never reaches the bus"
    );
    // The underflow names the store that set `SPI_USR`: the PC is the instruction after it.
    let entry = BASE + 4 * faulting.literals.len() as u32;
    assert_eq!(
        pc,
        Pc {
            core: CoreId::Pro,
            pc: entry + usr
        },
        "{:#x}",
        pc.pc
    );
    // 32,768 bytes, 2 clocks each at 80 MHz, after the probe's setup.
    assert!(at > c(32_768 * 2 / 2), "{at:?}");
    let waits: Vec<i64> = pairs(&mut chip, RAW, B2B)
        .iter()
        .map(|&(start, end)| end - start - 83)
        .collect();
    let met = waits.iter().filter(|&&w| w > 0).count() as i64;
    if std::env::var_os("PSRAM_TIMING_REPORT").is_some() {
        eprintln!("80 MHz: underflow at {at:?}, b2b waits {waits:?}");
    }
    // The board's bursts before the underflow, which the misses that met one count: 18.6 a run.
    // Its FIFOs' depth, from the TRM, is not fitted to it.
    let mut checks = Checks::default();
    checks.within(
        "80 MHz: b2b misses that met a burst before the underflow",
        met,
        19,
        3,
        3,
    );
    checks.verify();

    // Alone, from PSRAM, and against misses, from SRAM, the transfer runs to its end and goes.
    for (list_at, misses) in [(LIST_PSRAM, false), (LIST_SRAM, true)] {
        let mut chip = probe(list_at, misses).0.chip();
        assert_eq!(
            run_sending(&mut chip, 100_000),
            (None, 1),
            "{list_at:#x}, {misses}"
        );
    }
}

/// The bursts land the same however the run is split or rewound: a transfer from PSRAM against
/// misses at 40 MHz, and one at 80 MHz that underflows.
#[test]
fn gdma_bursts_land_the_same_however_the_run_splits() {
    for mhz in [40, 80] {
        let mut probe = Probe::new();
        probe.sram.push((LIST_PSRAM, list(LIST_PSRAM, TX_PSRAM)));
        probe.spi2(mhz).dcache_drop().send(LIST_PSRAM);
        probe.contention(RAW, B2B_PAD, IDLE_GAP).wait_sent();
        let limit = 150_000;
        let mut whole = probe.chip();
        let whole_halt = run_sending(&mut whole, limit);
        let whole_pairs = pairs(&mut whole, RAW, B2B + IDLE);
        for step in [997, 4_099] {
            let mut split = probe.chip();
            let mut halts = (None, 0);
            let mut t = 0;
            while t < limit && halts.0.is_none() {
                t = (t + step).min(limit);
                let (halt, sent) = run_sending(&mut split, t);
                halts = (halt, halts.1 + sent);
                if t == 2 * step && halts.0.is_none() {
                    // Rewind to a copy and run the same stretch again.
                    let snapshot = split.clone();
                    run_sending(&mut split, t + step);
                    split.copy_from(&snapshot);
                }
            }
            assert_eq!(halts, whole_halt, "{mhz} MHz, step {step}");
            assert_eq!(
                pairs(&mut split, RAW, B2B + IDLE),
                whole_pairs,
                "{mhz} MHz, step {step}"
            );
        }
    }
}
