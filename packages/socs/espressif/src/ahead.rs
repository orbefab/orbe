//! Two busy cores, each run ahead of the other, with the result of running them step by step.
//!
//! The order of two cores' steps shows only where both touch the same thing. So in a stretch in
//! which no interrupt line can change, one core runs alone up to its next step that reaches past
//! RAM and constant memory, and logs each RAM word it reads or writes with the step it did it in.
//! Then the other core runs as far. A word the first core wrote in a later step reads as it was
//! before that write. A write to a word the first core touched in a later step cuts the first
//! core's run at that step.
//!
//! The second core can also meet a step that reaches past the memory, which cuts the first
//! core's run there. A first core that ran past its cut goes back: its writes from there on are
//! undone, its registers are put back, and it runs again up to the cut, on the values its log
//! says it read. Both cores then stand where the strict order puts them, and the chip runs the
//! next step in that order.

use std::fmt;

use orbe_xtensa::{Bus, Config, Core, Cycle, Exit, PagedRam, Stop, Width};

use crate::s3::CoreId;

/// What a chip's memories say to a core that runs ahead. Only `ram_mut` changes the chip.
pub(crate) trait Memory {
    /// The bytes of RAM both cores share.
    const RAM: usize;
    /// The offset in RAM of `addr`, or the fault a `width` access there raises.
    fn ram_offset(addr: u32, width: Width) -> Result<Option<u32>, Exit>;
    /// The RAM, whose base is 0.
    fn ram(&self) -> &PagedRam;
    fn ram_mut(&mut self) -> &mut PagedRam;
    /// Whether a store at RAM offset `at` changes that word alone: no core fetched from its line,
    /// and no transfer under way reads it.
    fn plain_store(&self, at: u32, width: Width) -> bool;
    /// What `core` loads at `addr`, outside RAM, when it is constant and reading it takes no time.
    fn constant(&self, core: CoreId, addr: u32, width: Width) -> Option<u32>;
    /// The word a fetch by `core` at `addr` reads, when it takes no time and changes nothing.
    fn code(&self, core: CoreId, addr: u32) -> Option<u32>;
    fn code_version(&self) -> u64;
    fn on_instruction_bus(addr: u32) -> bool;
}

/// The fewest cycles a stretch is worth its cost for, and the most it runs.
const LEAST: u64 = 24;
const MOST: u64 = 512;
/// The most later writes of a word a read looks past.
const LATER: usize = 64;

/// One read or write of a RAM word by the first core.
#[derive(Clone, Copy)]
struct Access {
    step: Cycle,
    /// The word's offset, or `UNDONE`.
    at: u32,
    /// The word as read, or as it was before the write.
    word: u32,
    /// The mark of the access of the same kind to this word before this one.
    before: u32,
}

const UNDONE: u32 = u32::MAX;

/// What the stretches keep from one to the next. None of it changes a result, so a copy starts
/// empty and prints the same.
pub(crate) struct Ahead {
    log: Log,
    /// The core to run first, the last one that was held.
    first: CoreId,
    /// How far the next stretch goes.
    room: u64,
    #[cfg(test)]
    pub(crate) stretches: u64,
}

#[derive(Default)]
struct Log {
    /// For each RAM word, the last read and the last write of it in `reads` and `writes`, as
    /// `base` plus the index. A mark below `base` is from an earlier stretch.
    marks: Vec<[u32; 2]>,
    base: u32,
    reads: Vec<Access>,
    writes: Vec<Access>,
    /// The second core's writes: the step, the offset and the word before.
    second: Vec<(Cycle, u32, u32)>,
}

const READ: usize = 0;
const WRITE: usize = 1;

impl Log {
    fn open(&mut self, words: usize) {
        let used = self.reads.len().max(self.writes.len()) as u32;
        if self.marks.is_empty() || self.base > u32::MAX / 2 {
            self.marks.clear();
            self.marks.resize(words, [0; 2]);
            self.base = 1;
        } else {
            self.base += used;
        }
        self.reads.clear();
        self.writes.clear();
        self.second.clear();
    }

    #[inline]
    fn note(&mut self, kind: usize, step: Cycle, at: u32, word: u32) {
        let list = if kind == READ {
            &mut self.reads
        } else {
            &mut self.writes
        };
        let mark = &mut self.marks[(at >> 2) as usize][kind];
        let index = self.base + list.len() as u32;
        list.push(Access {
            step,
            at,
            word,
            before: *mark,
        });
        *mark = index;
    }

    /// The last access of `kind` to the word at `at`, when it is in a step from `from` on.
    #[inline]
    fn later(&self, kind: usize, at: u32, from: Cycle) -> Option<&Access> {
        self.linked(kind, self.marks[(at >> 2) as usize][kind], from)
    }

    #[inline]
    fn linked(&self, kind: usize, mark: u32, from: Cycle) -> Option<&Access> {
        let list = if kind == READ {
            &self.reads
        } else {
            &self.writes
        };
        let access = &list[mark.checked_sub(self.base)? as usize];
        (access.step >= from).then_some(access)
    }
}

impl Default for Ahead {
    fn default() -> Self {
        Ahead {
            log: Log::default(),
            first: CoreId::Pro,
            room: 256,
            #[cfg(test)]
            stretches: 0,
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

/// The chip as it stands at the start of a stretch.
pub(crate) struct Stretch {
    pub(crate) start: Cycle,
    /// No step at or past this cycle runs.
    pub(crate) limit: Cycle,
    /// Each core's interrupt lines, and the cycle they can next change at.
    pub(crate) lines: [u32; 2],
    pub(crate) next: Option<Cycle>,
}

/// What a run leaves the chip to stamp.
#[derive(Clone, Copy, Default)]
pub(crate) struct Ran {
    /// The start of the last step that ran.
    pub(crate) last: Option<Cycle>,
    /// The cycle of the last store to RAM.
    pub(crate) stored: Option<Cycle>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    First,
    /// The first core once more, whose reads come from its log and whose writes stand.
    Again,
    Second,
}

struct AheadBus<'a, M> {
    core: CoreId,
    memory: &'a mut M,
    log: &'a mut Log,
    turn: Turn,
    /// How many reads the rerun took from the log.
    taken: usize,
    /// A tie runs the PRO CPU's step first, so with the PRO CPU as the first core its step on
    /// the second core's cycle is an earlier one.
    tie: u64,
    /// The first core's first step that a write of the second core changes.
    cut: Option<Cycle>,
    /// Whether `cut` moved since the core last looked.
    moved: bool,
    lines: u32,
    next: Option<Cycle>,
    /// The start of this step, and of the one before it.
    step: Option<Cycle>,
    done: Option<Cycle>,
    stored: Option<Cycle>,
}

impl<M: Memory> AheadBus<'_, M> {
    fn step(&self) -> Cycle {
        self.step.expect("a step")
    }

    /// The first cycle at which a step of the first core comes after this step of the second.
    #[inline]
    fn from(&self) -> Cycle {
        Cycle(self.step().0 + self.tie)
    }

    /// Holds the step, and takes back the parts of its store that were written.
    #[cold]
    fn hold<T>(&mut self) -> Result<T, Exit> {
        let step = self.step();
        match self.turn {
            Turn::First => {
                while let Some(&access) = self.log.writes.last()
                    && access.step == step
                {
                    self.memory
                        .ram_mut()
                        .write(access.at, Width::Word, access.word);
                    self.log.marks[(access.at >> 2) as usize][WRITE] = access.before;
                    self.log.writes.pop();
                }
            }
            Turn::Second => {
                while let Some(&(at_step, at, word)) = self.log.second.last()
                    && at_step == step
                {
                    self.memory.ram_mut().write(at, Width::Word, word);
                    self.log.second.pop();
                }
            }
            Turn::Again => debug_assert!(false, "a rerun was held"),
        }
        Err(Exit::Stop)
    }

    /// The word at `at` as it was before each later write of the first core, or `None` past
    /// [`LATER`] of them.
    #[cold]
    fn earlier(&self, mut last: Access) -> Option<u32> {
        for _ in 0..LATER {
            match self.log.linked(WRITE, last.before, self.from()) {
                Some(&access) => last = access,
                None => return Some(last.word),
            }
        }
        None
    }

    /// Cuts the first core's run at its first access of the word at `at` after this step, and
    /// undoes its writes of the word from there on.
    #[cold]
    fn cut(&mut self, at: u32) {
        let from = self.from();
        let mut first = None;
        let mut mark = self.log.marks[(at >> 2) as usize][READ];
        while let Some(access) = self.log.linked(READ, mark, from) {
            (first, mark) = (Some(access.step), access.before);
        }
        let mut written = None;
        let mut mark = self.log.marks[(at >> 2) as usize][WRITE];
        while let Some(&access) = self.log.linked(WRITE, mark, from) {
            self.memory.ram_mut().write(at, Width::Word, access.word);
            self.log.writes[(mark - self.log.base) as usize].at = UNDONE;
            (written, mark) = (Some(access.step), access.before);
        }
        self.log.marks[(at >> 2) as usize][WRITE] = mark;
        for step in [self.cut, first, written].into_iter().flatten() {
            self.cut = Some(self.cut.map_or(step, |cut| cut.min(step)));
        }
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

impl<M: Memory> Bus for AheadBus<'_, M> {
    fn ahead() -> bool {
        true
    }

    fn fetch(&mut self, _: Cycle, addr: u32) -> Result<u32, Exit> {
        match self.memory.code(self.core, addr) {
            Some(word) => Ok(word),
            None => self.hold(),
        }
    }

    #[inline]
    fn load(&mut self, _: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
        let Some(at) = M::ram_offset(addr, width)? else {
            return match self.memory.constant(self.core, addr, width) {
                Some(value) => Ok(value),
                None => self.hold(),
            };
        };
        let word = match self.turn {
            Turn::First => {
                let word = self.memory.ram().read(at & !3, Width::Word);
                self.log.note(READ, self.step(), at & !3, word);
                word
            }
            Turn::Second => match self.log.later(WRITE, at, self.from()) {
                None => self.memory.ram().read(at & !3, Width::Word),
                Some(&access) => match self.earlier(access) {
                    Some(word) => word,
                    None => return self.hold(),
                },
            },
            Turn::Again => {
                let access = self.log.reads[self.taken];
                debug_assert_eq!((Some(access.step), access.at), (self.step, at & !3));
                self.taken += 1;
                access.word
            }
        };
        Ok(part(word, addr, width))
    }

    #[inline]
    fn store(&mut self, now: Cycle, addr: u32, width: Width, value: u32) -> Result<(), Exit> {
        let Some(at) = M::ram_offset(addr, width)? else {
            return self.hold();
        };
        if self.turn != Turn::Again {
            if !self.memory.plain_store(at, width) {
                return self.hold();
            }
            if self.turn == Turn::Second && self.access_moves_lines(addr) {
                self.cut(at & !3);
            }
            let word = self.memory.ram().read(at & !3, Width::Word);
            if self.turn == Turn::First {
                self.log.note(WRITE, self.step(), at & !3, word);
            } else {
                self.log.second.push((self.step(), at & !3, word));
            }
            self.memory.ram_mut().write(at, width, value);
        }
        self.stored = Some(now);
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

    /// Every access that can move a line is held. A store that cuts the first core's run ends
    /// this core's straight run.
    #[inline]
    fn access_moves_lines(&self, addr: u32) -> bool {
        self.turn == Turn::Second
            && matches!(M::ram_offset(addr, Width::Byte), Ok(Some(at))
                if self.log.later(READ, at, self.from()).is_some()
                    || self.log.later(WRITE, at, self.from()).is_some())
    }

    fn load_moves_lines(&self, _: u32) -> bool {
        false
    }

    fn code_version(&self) -> Option<u64> {
        Some(self.memory.code_version())
    }

    /// The chip keeps a spin found here only while the word holds after the stretch.
    fn ram_word(&self, addr: u32) -> Option<u32> {
        if self.turn == Turn::Again {
            return None;
        }
        let at = M::ram_offset(addr, Width::Word).ok()??;
        Some(self.memory.ram().read(at, Width::Word))
    }

    /// A rerun reads its log in order, so no pass is skipped.
    fn steady_word(&self, _: Cycle, _: u32) -> bool {
        false
    }
}

impl Ahead {
    /// How far the next stretch may go, from `start`.
    pub(crate) fn reach(&self, start: Cycle) -> Cycle {
        Cycle(start.0 + self.room)
    }

    /// Runs both cores, the PRO CPU first in `cores`, through `stretch`. Neither is in `WAITI`.
    /// They run every step before the first that is held, and none after it. Returns what they
    /// left, or `None` when the stretch is too short.
    pub(crate) fn run<C: Config, M: Memory>(
        &mut self,
        cores: [&mut Core<C>; 2],
        memory: &mut M,
        stretch: &Stretch,
    ) -> Option<Ran> {
        let late = cores[0].cycle().max(cores[1].cycle());
        if stretch.limit.0 < late.0 + LEAST {
            return None;
        }
        #[cfg(test)]
        {
            self.stretches += 1;
        }
        self.log.open(M::RAM / 4);
        let first = self.first;
        let [pro, app] = cores;
        let (one, two, second) = match first {
            CoreId::Pro => (pro, app, CoreId::App),
            CoreId::App => (app, pro, CoreId::Pro),
        };
        let ties = [
            u64::from(first == CoreId::Pro),
            u64::from(second == CoreId::Pro),
        ];
        let log = &mut self.log;
        let mut run = |core: &mut Core<C>, turn: Turn, limit: Cycle| {
            let id = if turn == Turn::Second { second } else { first };
            let mut bus = AheadBus {
                core: id,
                memory: &mut *memory,
                log: &mut *log,
                turn,
                taken: 0,
                tie: ties[0],
                cut: None,
                moved: false,
                lines: stretch.lines[id as usize],
                next: stretch.next,
                step: None,
                done: None,
                stored: None,
            };
            let mut until = limit;
            let stop = loop {
                let stop = core.run_ahead(&mut bus, until);
                if stop != Stop::Yield {
                    break stop;
                }
                bus.moved = false;
                let cut = bus.cut.expect("a cut");
                until = until.min(Cycle(cut.0 + ties[1]));
            };
            let held = (stop != Stop::Limit).then(|| core.cycle());
            let last = if held.is_some() { bus.done } else { bus.step };
            let ran = Ran {
                last,
                stored: bus.stored,
            };
            (ran, held, bus.cut)
        };

        let before = one.clone();
        let (mut ran, held, _) = run(one, Turn::First, stretch.limit);
        let until = held.map_or(stretch.limit, |at| Cycle(at.0 + ties[1]).min(stretch.limit));
        let (mut other, mut other_held, mut cut) = (Ran::default(), None, None);
        if two.cycle() < until {
            (other, other_held, cut) = run(two, Turn::Second, until);
        }
        let back = (other_held.map(|at| Cycle(at.0 + ties[0])).into_iter())
            .chain(cut)
            .min();
        if let Some(back) = back
            && ran.last.is_some_and(|last| last >= back)
        {
            let start = before.cycle();
            let decodes = one.take_decodes();
            *one = before;
            one.put_decodes(decodes);
            ran = Ran::default();
            if start < back {
                let again;
                (ran, again, _) = run(one, Turn::Again, back);
                debug_assert_eq!(again, None, "a rerun is a part of its run");
            }
            for access in self.log.writes.iter().rev() {
                if access.at != UNDONE && access.step >= back {
                    memory.ram_mut().write(access.at, Width::Word, access.word);
                }
            }
            self.first = second;
            self.room = ((back.0.saturating_sub(stretch.start.0)) * 2).clamp(64, MOST);
        } else if held.is_none() {
            self.room = (self.room * 2).min(MOST);
        }
        Some(Ran {
            last: ran.last.max(other.last),
            stored: ran.stored.max(other.stored),
        })
    }
}
