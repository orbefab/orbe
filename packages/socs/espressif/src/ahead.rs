//! Two busy cores, each run ahead of the other, with the result of running them step by step.
//!
//! The order of two cores' steps shows only where both touch the same thing. So in a stretch in
//! which nothing but the cores can act, one core runs alone up to its next step that reaches past
//! RAM and constant memory, and logs each RAM word it reads or writes with the step it did it in.
//! Then the other core runs as far. A word the first core wrote in a later step reads as it was
//! before that write. A write to a word the first core touched in a later step cuts the first
//! core's run at that step.
//!
//! The second core can also meet a step that reaches past the memory, which cuts the first
//! core's run there. A first core that ran past its cut, or polled its interrupts there before a
//! step that did not run, goes back: its writes from there on are undone, its registers are put
//! back, and it runs again up to the cut, on the values its log says it read. Both cores then
//! stand where the strict order puts them, and the chip runs the next step in that order.
//!
//! What this rests on is [`Chip`], and `docs/engine/README.md#two-busy-cores` says what a new
//! part of a chip must do for it. A debug build checks each stretch against the chip.

use std::fmt;

use orbe_xtensa::{Bus, Config, Core, Cycle, Exit, PagedRam, RamSpin, Stop, Width};

use crate::s3::CoreId;

/// What a chip says to two cores that run ahead of each other.
pub(crate) trait Chip {
    /// The bytes of RAM both cores share.
    const RAM: usize;
    /// The offset in RAM of `addr`, or the fault a `width` access there raises.
    fn ram_offset(addr: u32, width: Width) -> Result<Option<u32>, Exit>;
    /// The RAM, whose base is 0.
    fn ram(&self) -> &PagedRam;
    fn ram_mut(&mut self) -> &mut PagedRam;
    /// Whether a store at RAM offset `at` changes that word and nothing else: no core fetched from
    /// its line, and no transfer under way reads it.
    fn plain_store(&self, at: u32, width: Width) -> bool;
    /// What `core` loads at `addr`, outside RAM, when it is constant and reading it takes no time.
    fn constant(&self, core: CoreId, addr: u32, width: Width) -> Option<u32>;
    /// The word a fetch by `core` at `addr` reads, when it takes no time and changes nothing.
    fn code(&self, core: CoreId, addr: u32) -> Option<u32>;
    fn code_version(&self) -> u64;
    fn on_instruction_bus(addr: u32) -> bool;
    /// The stretch from `start`, the next step's start, to `until` at the latest. In it no
    /// interrupt line moves, and nothing but the cores changes RAM or reads what they change.
    /// `None` while the chip must run the next step in the strict order.
    fn stretch(&mut self, start: Cycle, until: Cycle) -> Option<Stretch>;
    /// Each core's interrupt lines, as a step that starts at `at` polls them.
    fn lines(&mut self, at: Cycle) -> [u32; 2];
    /// Stamps what a stretch leaves, as its steps would have one by one: the start of its last
    /// step, and the cycle of its last store.
    fn ran(&mut self, last: Cycle, stored: Option<Cycle>);
    /// A load and a fetch as the strict order makes them, to check `constant` and `code` by.
    fn strict_load(&mut self, core: CoreId, now: Cycle, addr: u32, width: Width) -> Option<u32>;
    fn strict_fetch(&mut self, core: CoreId, now: Cycle, addr: u32) -> Option<u32>;
}

/// The chip as it stands at the start of a stretch.
pub(crate) struct Stretch {
    /// No step at or past this cycle runs.
    pub(crate) limit: Cycle,
    /// Each core's interrupt lines, and the cycle they can next change at.
    pub(crate) lines: [u32; 2],
    pub(crate) next: Option<Cycle>,
}

/// The fewest cycles a stretch is worth its cost for, and the most it runs.
const LEAST: u64 = 24;
const MOST: u64 = 512;

/// One read or write of a RAM word by the first core.
#[derive(Clone, Copy)]
struct Access {
    step: Cycle,
    /// The word's offset, or [`UNDONE`].
    at: u32,
    /// The word as read, or as it was before the write.
    word: u32,
    /// The mark of the access of the same kind to this word before this one.
    before: u32,
}

const UNDONE: u32 = u32::MAX;
const READ: usize = 0;
const WRITE: usize = 1;

#[derive(Default)]
struct Log {
    /// For each RAM word, its last read and its last write in `first`, as `base` plus the index.
    /// A mark below `base` is from an earlier stretch.
    marks: Vec<[u32; 2]>,
    base: u32,
    /// The first core's reads and its writes, in order.
    first: [Vec<Access>; 2],
    /// The second core's writes: the step, the offset and the word before.
    second: Vec<(Cycle, u32, u32)>,
}

impl Log {
    fn open(&mut self, words: usize) {
        if self.marks.is_empty() || self.base > u32::MAX / 2 {
            self.marks = vec![[0; 2]; words];
            self.base = 1;
        }
        self.base += self.first[READ].len().max(self.first[WRITE].len()) as u32;
        self.first.iter_mut().for_each(Vec::clear);
        self.second.clear();
    }

    #[inline]
    fn note(&mut self, kind: usize, step: Cycle, at: u32, word: u32) {
        let index = self.base + self.first[kind].len() as u32;
        let before = std::mem::replace(&mut self.marks[(at >> 2) as usize][kind], index);
        self.first[kind].push(Access {
            step,
            at,
            word,
            before,
        });
    }

    /// The access of `kind` at `mark`, when it is in a step from `from` on.
    #[inline]
    fn marked(&self, kind: usize, mark: u32, from: Cycle) -> Option<&Access> {
        let access = &self.first[kind][mark.checked_sub(self.base)? as usize];
        (access.step >= from).then_some(access)
    }

    /// The last access of `kind` to the word at `at`, when it is in a step from `from` on.
    #[inline]
    fn later(&self, kind: usize, at: u32, from: Cycle) -> Option<&Access> {
        self.marked(kind, self.marks[(at >> 2) as usize][kind], from)
    }

    /// The first access of `kind` to the word at `at` in a step from `from` on.
    #[inline]
    fn earliest(&self, kind: usize, at: u32, from: Cycle) -> Option<&Access> {
        let mut found = self.later(kind, at, from)?;
        while let Some(before) = self.marked(kind, found.before, from) {
            found = before;
        }
        Some(found)
    }

    /// Undoes the first core's writes of the word at `at` in the steps from `from` on.
    fn undo_word(&mut self, ram: &mut PagedRam, at: u32, from: Cycle) {
        let mark = &mut self.marks[(at >> 2) as usize][WRITE];
        while let Some(index) = mark.checked_sub(self.base) {
            let access = &mut self.first[WRITE][index as usize];
            if access.step < from {
                break;
            }
            ram.write(at, Width::Word, access.word);
            access.at = UNDONE;
            *mark = access.before;
        }
    }

    /// Undoes the first core's writes in the steps from `from` on.
    fn undo(&mut self, ram: &mut PagedRam, from: Cycle) {
        while let Some(access) = self.first[WRITE].pop_if(|access| access.step >= from) {
            if access.at != UNDONE {
                ram.write(access.at, Width::Word, access.word);
                self.marks[(access.at >> 2) as usize][WRITE] = access.before;
            }
        }
    }

    /// Undoes the second core's writes in the step at `held`, its last.
    fn undo_second(&mut self, ram: &mut PagedRam, held: Cycle) {
        while let Some((_, at, word)) = self.second.pop_if(|&mut (step, ..)| step == held) {
            ram.write(at, Width::Word, word);
        }
    }
}

/// What the stretches keep from one to the next. None of it changes a result, so a copy starts
/// empty and prints the same, and a chip made a copy of another keeps its own.
pub(crate) struct Ahead {
    log: Log,
    /// The core to run first, the last one that was held.
    first: CoreId,
    /// How far the next stretch goes.
    room: u64,
    #[cfg(test)]
    stretches: u64,
    /// Whether a test keeps every step in the strict order.
    #[cfg(test)]
    strict: bool,
}

impl Default for Ahead {
    fn default() -> Self {
        Ahead {
            log: Log::default(),
            first: CoreId::Pro,
            room: 256,
            #[cfg(test)]
            stretches: 0,
            #[cfg(test)]
            strict: false,
        }
    }
}

impl Clone for Ahead {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl fmt::Debug for Ahead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ahead")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    First,
    /// The first core once more, whose reads come from its log and whose writes stand.
    Again,
    Second,
}

/// One core's bus in a stretch.
struct AheadBus<'a, M> {
    core: CoreId,
    chip: &'a mut M,
    log: &'a mut Log,
    turn: Turn,
    /// How many reads the rerun took from the log.
    taken: usize,
    /// 1 when the first core is the PRO CPU, whose step runs first at a tie, else 0.
    tie: u64,
    /// The first core's first step that a write of the second core changes.
    cut: Option<Cycle>,
    /// Whether `cut` moved since the second core last looked.
    moved: bool,
    lines: u32,
    next: Option<Cycle>,
    /// The start of this step, and of the one before it.
    step: Option<Cycle>,
    done: Option<Cycle>,
    /// The step and the cycle of the last store, and the cycle of the last one in a step before.
    stored: Option<(Cycle, Cycle)>,
    stored_before: Option<Cycle>,
}

impl<M: Chip> AheadBus<'_, M> {
    fn step(&self) -> Cycle {
        self.step.expect("a step")
    }

    /// The first cycle at which a step of the first core comes after this step of the second.
    #[inline]
    fn from(&self) -> Cycle {
        Cycle(self.step().0 + self.tie)
    }

    /// Whether the first core read or wrote the word at `at` after this step of the second.
    #[inline]
    fn clashes(&self, at: u32) -> bool {
        self.log.later(READ, at, self.from()).is_some()
            || self.log.later(WRITE, at, self.from()).is_some()
    }

    /// Cuts the first core's run at its first access of the word at `at` after this step, and
    /// undoes its writes of the word from there on.
    #[cold]
    fn cut(&mut self, at: u32) {
        let from = self.from();
        for kind in [READ, WRITE] {
            if let Some(access) = self.log.earliest(kind, at, from) {
                self.cut = Some(self.cut.map_or(access.step, |cut| cut.min(access.step)));
            }
        }
        self.log.undo_word(self.chip.ram_mut(), at, from);
        self.moved = true;
    }

    #[inline]
    fn start(&mut self, now: Cycle) {
        self.done = self.step;
        self.step = Some(now);
    }
}

/// The `width` part of `word` at `addr`.
pub(crate) fn part(word: u32, addr: u32, width: Width) -> u32 {
    let mask = match width {
        Width::Byte => 0xff,
        Width::Half => 0xffff,
        Width::Word => u32::MAX,
    };
    word >> ((addr & 3) * 8) & mask
}

impl<M: Chip> Bus for AheadBus<'_, M> {
    fn ahead() -> bool {
        true
    }

    fn fetch(&mut self, now: Cycle, addr: u32) -> Result<u32, Exit> {
        let word = self.chip.code(self.core, addr).ok_or(Exit::Stop)?;
        debug_assert_eq!(
            self.chip.strict_fetch(self.core, now, addr),
            Some(word),
            "code at {addr:#x}"
        );
        Ok(word)
    }

    #[inline]
    fn load(&mut self, now: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
        let Some(at) = M::ram_offset(addr, width)? else {
            let value = self.chip.constant(self.core, addr, width);
            let value = value.ok_or(Exit::Stop)?;
            debug_assert_eq!(
                self.chip.strict_load(self.core, now, addr, width),
                Some(value),
                "a constant at {addr:#x}"
            );
            return Ok(value);
        };
        let at = at & !3;
        let word = match self.turn {
            Turn::First => {
                let word = self.chip.ram().read(at, Width::Word);
                self.log.note(READ, self.step(), at, word);
                word
            }
            Turn::Second => match self.log.earliest(WRITE, at, self.from()) {
                None => self.chip.ram().read(at, Width::Word),
                Some(access) => access.word,
            },
            Turn::Again => {
                let access = self.log.first[READ][self.taken];
                debug_assert_eq!((Some(access.step), access.at), (self.step, at));
                self.taken += 1;
                access.word
            }
        };
        Ok(part(word, addr, width))
    }

    #[inline]
    fn store(&mut self, now: Cycle, addr: u32, width: Width, value: u32) -> Result<(), Exit> {
        let at = M::ram_offset(addr, width)?.ok_or(Exit::Stop)?;
        if self.turn != Turn::Again {
            if !self.chip.plain_store(at, width) {
                return Err(Exit::Stop);
            }
            let word_at = at & !3;
            if self.turn == Turn::Second && self.clashes(word_at) {
                self.cut(word_at);
            }
            let word = self.chip.ram().read(word_at, Width::Word);
            if self.turn == Turn::First {
                self.log.note(WRITE, self.step(), word_at, word);
            } else {
                self.log.second.push((self.step(), word_at, word));
            }
            self.chip.ram_mut().write(at, width, value);
        }
        if let Some((step, at)) = self.stored
            && step != self.step()
        {
            self.stored_before = Some(at);
        }
        self.stored = Some((self.step(), now));
        Ok(())
    }

    fn instruction_bus(&self, addr: u32) -> bool {
        M::on_instruction_bus(addr)
    }

    fn interrupts(&mut self, now: Cycle) -> u32 {
        self.start(now);
        self.lines
    }

    fn next_event(&mut self, _: Cycle) -> Option<Cycle> {
        self.next
    }

    /// After a store that cuts the first core's run, the second one looks how far it may go.
    fn yields(&self) -> bool {
        self.moved
    }

    #[inline]
    fn begin_step(&mut self, now: Cycle) {
        self.start(now);
    }

    /// Every access that can move a line stops the core. A store that cuts the first core's run
    /// ends this core's straight run, so it asks [`Bus::yields`] next.
    #[inline]
    fn access_moves_lines(&self, addr: u32) -> bool {
        self.turn == Turn::Second
            && matches!(M::ram_offset(addr, Width::Byte), Ok(Some(at)) if self.clashes(at))
    }

    fn load_moves_lines(&self, _: u32) -> bool {
        false
    }

    fn code_version(&self) -> Option<u64> {
        Some(self.chip.code_version())
    }

    /// A spin holds only while its word does. So the second core finds none on a word the first
    /// one wrote in a later step, and [`spinning`] looks at the word again after the stretch.
    fn ram_word(&self, addr: u32) -> Option<u32> {
        let at = M::ram_offset(addr, Width::Word).ok()??;
        let holds = match self.turn {
            Turn::First => true,
            Turn::Second => self.log.later(WRITE, at, self.from()).is_none(),
            Turn::Again => false,
        };
        holds.then(|| self.chip.ram().read(at, Width::Word))
    }

    /// The log has a read for each load of the rerun, so no pass is skipped.
    fn steady_word(&self, _: Cycle, _: u32) -> bool {
        false
    }
}

/// The spin on a RAM word `core` stands in after a stretch, while the word holds.
pub(crate) fn spinning<C: Config, M: Chip>(core: &Core<C>, chip: &M) -> Option<RamSpin> {
    core.ram_spin().filter(|spin| {
        let at = M::ram_offset(spin.word(), Width::Word).ok().flatten();
        at.is_some_and(|at| chip.ram().read(at, Width::Word) == spin.value())
    })
}

/// How far a core ran.
#[derive(Default)]
struct Ran {
    /// The start of the last step that ran, and the cycle of the last store.
    last: Option<Cycle>,
    stored: Option<Cycle>,
    /// The step that stopped it, which polled and did not run.
    held: Option<Cycle>,
    /// The first core's first step that this core's writes change.
    cut: Option<Cycle>,
}

impl Ahead {
    /// Runs both cores, the PRO CPU first in `cores`, as far as they can go ahead of each other
    /// before `until`. Neither is in `WAITI`. They run every step before the first that must run
    /// in the strict order, and none after it. Returns whether they ran.
    pub(crate) fn run<C: Config, M: Chip>(
        &mut self,
        cores: [&mut Core<C>; 2],
        chip: &mut M,
        until: Cycle,
    ) -> bool {
        #[cfg(test)]
        if self.strict {
            return false;
        }
        let [start, late] =
            [Cycle::min, Cycle::max].map(|of| of(cores[0].cycle(), cores[1].cycle()));
        let until = until.min(Cycle(start.0 + self.room));
        let worth = |limit: Cycle| limit.0 >= late.0 + LEAST;
        if !worth(until) {
            return false;
        }
        let Some(stretch) = chip
            .stretch(start, until)
            .filter(|stretch| worth(stretch.limit))
        else {
            return false;
        };
        #[cfg(test)]
        {
            self.stretches += 1;
        }
        self.log.open(M::RAM / 4);
        let [pro, app] = cores;
        let (one, two) = match self.first {
            CoreId::Pro => (pro, app),
            CoreId::App => (app, pro),
        };
        // The PRO CPU's step runs first at a tie, so it runs through a cycle the APP CPU stops at.
        let ties = match self.first {
            CoreId::Pro => [1, 0],
            CoreId::App => [0, 1],
        };
        let limit = stretch.limit;
        let before = one.clone();
        let mut first = self.go(one, chip, Turn::First, &stretch, limit);
        let until = first
            .held
            .map_or(limit, |at| limit.min(Cycle(at.0 + ties[1])));
        let second = if two.cycle() < until {
            self.go(two, chip, Turn::Second, &stretch, until)
        } else {
            // The spin it found before the last step of the first may hold no more.
            two.forget_spin();
            Ran::default()
        };
        let back = (second.held.map(|at| Cycle(at.0 + ties[0])).into_iter())
            .chain(second.cut)
            .min();
        // The step that held the first core has polled, so it too may stand past the cut.
        if let Some(back) = back
            && first.held.or(first.last).is_some_and(|at| at >= back)
        {
            self.log.undo(chip.ram_mut(), back);
            let decodes = one.take_decodes();
            *one = before;
            one.put_decodes(decodes);
            first = Ran::default();
            if one.cycle() < back {
                first = self.go(one, chip, Turn::Again, &stretch, back);
                debug_assert_eq!(first.held, None, "a rerun is a part of its run");
            }
            self.first = other(self.first);
            self.room = (back.0.saturating_sub(start.0) * 2).clamp(64, MOST);
        } else if first.held.is_none() {
            self.room = (self.room * 2).min(MOST);
        }
        if let Some(last) = first.last.max(second.last) {
            #[cfg(debug_assertions)]
            check(chip, &stretch, last);
            chip.ran(last, first.stored.max(second.stored));
        }
        true
    }

    /// Runs `core` to `limit`, or to the first step that must run in the strict order.
    fn go<C: Config, M: Chip>(
        &mut self,
        core: &mut Core<C>,
        chip: &mut M,
        turn: Turn,
        stretch: &Stretch,
        mut limit: Cycle,
    ) -> Ran {
        let id = match turn {
            Turn::First | Turn::Again => self.first,
            Turn::Second => other(self.first),
        };
        let mut bus = AheadBus {
            core: id,
            chip,
            log: &mut self.log,
            turn,
            taken: 0,
            tie: u64::from(self.first == CoreId::Pro),
            cut: None,
            moved: false,
            lines: stretch.lines[id as usize],
            next: stretch.next,
            step: None,
            done: None,
            stored: None,
            stored_before: None,
        };
        let stop = loop {
            let stop = core.run_ahead(&mut bus, limit);
            if stop != Stop::Yield {
                break stop;
            }
            bus.moved = false;
            let cut = bus.cut.expect("a cut");
            limit = limit.min(Cycle(cut.0 + u64::from(id == CoreId::Pro)));
        };
        let mut ran = Ran {
            last: bus.step,
            stored: bus.stored.map(|(_, at)| at),
            held: None,
            cut: bus.cut,
        };
        if stop != Stop::Limit {
            // The stopped step may have made a part of its store.
            let held = core.cycle();
            match turn {
                Turn::First | Turn::Again => bus.log.undo(bus.chip.ram_mut(), held),
                Turn::Second => bus.log.undo_second(bus.chip.ram_mut(), held),
            }
            if bus.stored.is_some_and(|(step, _)| step == held) {
                ran.stored = bus.stored_before;
            }
            (ran.last, ran.held) = (bus.done, Some(held));
        }
        ran
    }
}

fn other(id: CoreId) -> CoreId {
    match id {
        CoreId::Pro => CoreId::App,
        CoreId::App => CoreId::Pro,
    }
}

/// Polls the chip at `last`, the start of a stretch's last step, as the strict order would have. A
/// poll that finds anything new is a part that moved a line or changed RAM at a cycle the chip
/// did not end the stretch at, which the cores that ran ahead of it could not see.
#[cfg(debug_assertions)]
fn check<M: Chip>(chip: &mut M, stretch: &Stretch, last: Cycle) {
    // While the copy stands, each page something writes counts as a copy.
    let copy = chip.ram().clone();
    let lines = chip.lines(last);
    assert_eq!(
        lines, stretch.lines,
        "an interrupt line moved by {last:?}, before the cycle the chip gave"
    );
    assert_eq!(
        chip.ram().page_copies(),
        copy.page_copies(),
        "RAM changed by {last:?}, before the cycle the chip gave"
    );
}

#[cfg(test)]
pub(crate) mod tests;
