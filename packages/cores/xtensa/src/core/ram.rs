//! A spin on one word of RAM: a few ops that load from that word, test what they read, and
//! branch back to the first of them, such as `memw; l8ui; extui; beqz` waiting for the other
//! core to set a flag.
//!
//! The loop holds no store, one load, register ops that write one address register each, and
//! as its last op a `beqz` or `bnez` back to its head. The load reads a word for which
//! [`Bus::ram_word`] gives a value. At the loop's head, after a taken branch, where the lines
//! cannot change before some cycle, the core runs one pass on the side against that value. When
//! the pass goes back to the head and leaves every register as it found them, each later pass
//! runs the same ops on the same registers, at the same cycles into the pass, while the word
//! holds. The core keeps that as a [`RamSpin`], with the word's value and the first cycle at
//! which a poll could find something new: the bus's next event or a timer match.
//!
//! The core finds the spin while it runs, and goes on running it. After the run,
//! [`Core::ram_spin`] gives the spin while the core still stands in it. A chip may then stop
//! running the core, and later call [`Core::leave_spin`], which moves it to the first op that
//! starts at or after a cycle as if it had spun there: it skips whole passes from the head and
//! runs the ops of a part pass against the value the word held. That is exact only while the
//! core's own run would have found nothing new: before the spin's wake, before a store to its
//! word or one that moves the lines, and before a change of the code version.

use super::decodes::{Stores, Taken};
use super::{Core, PS_EXCM};
use crate::bus::{Bus, Cycle, Exit, Width};
use crate::config::Config;
use crate::decode::{Insn, Op};
use crate::special::Sr;

/// The most ops a spin holds, its branch included.
const MOST_OPS: usize = 8;
/// The furthest back a spin's branch goes.
const MOST_BYTES: u32 = 32;

/// Whether `insn` at `pc` is a branch a spin on RAM can end with: a `beqz` or `bnez` a few
/// bytes back.
pub(super) fn closes(insn: &Insn, pc: u32) -> bool {
    let target = insn.fields[1];
    matches!(insn.op, Op::BEQZ | Op::BEQZ_N | Op::BNEZ | Op::BNEZ_N)
        && target < pc
        && pc - target <= MOST_BYTES
}

/// Whether a spin may hold `op` before its branch, and whether it is the load.
fn allowed(op: Op) -> Option<bool> {
    match op {
        Op::L8UI | Op::L16UI | Op::L16SI | Op::L32I | Op::L32I_N => Some(true),
        Op::EXTUI
        | Op::AND
        | Op::OR
        | Op::XOR
        | Op::ADD
        | Op::ADD_N
        | Op::ADDI
        | Op::ADDI_N
        | Op::SUB
        | Op::NEG
        | Op::MOVI
        | Op::MOVI_N
        | Op::MOV_N
        | Op::SLLI
        | Op::SRLI
        | Op::SRAI
        | Op::MEMW
        | Op::NOP
        | Op::NOP_N => Some(false),
        _ => None,
    }
}

/// A spin on one word of RAM that a core stands in, as the module says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RamSpin {
    /// The word the load reads, a multiple of 4, and the value it held.
    word: u32,
    value: u32,
    /// The code version the ops were kept at.
    version: u64,
    /// The start of a pass: the cycle the head's step starts at.
    start: Cycle,
    /// The head's PC.
    head: u32,
    /// The cycles of a pass.
    pass: u8,
    len: u8,
    /// The cycle each op's step starts at, from the start of its pass. The head's is 0.
    starts: [u8; MOST_OPS],
    /// Each op's PC, from the head's.
    pcs: [u8; MOST_OPS],
    /// The first cycle at which a poll can find what the spin does not change.
    wake: Cycle,
}

impl RamSpin {
    /// The word the spin reads, a multiple of 4.
    pub fn word(&self) -> u32 {
        self.word
    }

    /// What the word held when the core found the spin.
    pub fn value(&self) -> u32 {
        self.value
    }

    /// The first cycle at which a poll can latch something: the bus's next event or a timer
    /// match, as they stood when the core found the spin.
    pub fn wake(&self) -> Cycle {
        self.wake
    }

    /// The first op whose step starts at or after `at`: its start and its PC.
    fn first_at(&self, at: Cycle) -> (Cycle, u32) {
        let pass = u64::from(self.pass);
        let gap = at.0.saturating_sub(self.start.0);
        let head = self.start.0 + gap / pass * pass;
        let into = gap % pass;
        let starts = &self.starts[..usize::from(self.len)];
        match starts.iter().position(|&start| u64::from(start) >= into) {
            Some(i) => (
                Cycle(head + u64::from(starts[i])),
                self.head + u32::from(self.pcs[i]),
            ),
            None => (Cycle(head + pass), self.head),
        }
    }
}

/// Spins the core found, kept apart from what two cores compare. A copy starts empty, as the
/// decode table it reads does.
#[derive(Debug, Default)]
pub(super) struct Spins {
    /// The target of the last `beqz` or `bnez` that [`closes`] a spin and went back.
    head: Option<u32>,
    /// The spin found in this run, boxed, since the core is copied at every landing.
    found: Option<Box<RamSpin>>,
}

/// Two cores that differ only in the spins they found compare equal, since finding one
/// changes no result.
impl PartialEq for Spins {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Spins {}

impl Clone for Spins {
    fn clone(&self) -> Self {
        Spins::default()
    }
}

/// The bus a spin's ops run against off the core's run: the one word they read, and no other
/// access. While `word` is unset the first load takes it from `bus`.
struct Side<'a> {
    bus: Option<&'a dyn Bus>,
    word: Option<(u32, u32)>,
}

impl Bus for Side<'_> {
    fn fetch(&mut self, _: Cycle, _: u32) -> Result<u32, Exit> {
        Err(Exit::Stop)
    }

    fn load(&mut self, _: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
        let at = addr & !3;
        let value = match (self.word, self.bus) {
            (Some((word, value)), _) if word == at => value,
            (None, Some(bus)) => {
                let value = bus.ram_word(at).ok_or(Exit::Stop)?;
                self.word = Some((at, value));
                value
            }
            _ => return Err(Exit::Stop),
        };
        let mask = match width {
            Width::Byte => 0xff,
            Width::Half => 0xffff,
            Width::Word => u32::MAX,
        };
        Ok((value >> ((addr & 3) * 8)) & mask)
    }

    fn store(&mut self, _: Cycle, _: u32, _: Width, _: u32) -> Result<(), Exit> {
        Err(Exit::Stop)
    }

    fn instruction_bus(&self, addr: u32) -> bool {
        self.bus.is_some_and(|bus| bus.instruction_bus(addr))
    }

    fn interrupts(&mut self, _: Cycle) -> u32 {
        unreachable!("a spin's ops off the run do not poll")
    }

    fn next_event(&mut self, _: Cycle) -> Option<Cycle> {
        unreachable!("a spin's ops off the run do not poll")
    }

    fn load_moves_lines(&self, _: u32) -> bool {
        false
    }
}

impl<C: Config> Core<C> {
    /// Notes that a `beqz` or `bnez` that closes a spin went back.
    #[inline]
    pub(super) fn note_back(&mut self) {
        self.spins.head = Some(self.pc);
    }

    /// Forgets the spin found in the last run, which holds only for as long as that run did. Each
    /// run does so first, and a chip does for a core it asks for its spin without a run.
    #[inline]
    pub fn forget_spin(&mut self) {
        self.spins.found = None;
    }

    /// Whether the core stands, after a taken branch, at the head a spin's branch last went
    /// back to, with no spin found in this run, so a look may find one.
    #[inline]
    pub(super) fn at_spin_head(&self) -> bool {
        self.refetch && self.spins.head == Some(self.pc) && self.spins.found.is_none()
    }

    /// Runs the op at the PC as a straight run times it, against `side`, and returns whether it
    /// completed.
    fn run_aside(&mut self, side: &mut Side<'_>, table: &Taken, version: u64) -> bool {
        let Some(slot) = table.find(self.pc, version) else {
            return false;
        };
        let kept = table.kept(slot);
        if self.refetch && (self.pc & 3) + u32::from(kept.insn.len) > 4 {
            self.cycle.0 += 1;
        }
        self.refetch = false;
        self.run(side, kept).is_ok()
    }

    /// At the head of a loop, after a taken branch and before the head's op, where no poll can
    /// find anything new before `wake`, keeps the spin the module describes if the ops there
    /// make one. Out of line and cold, since it runs once for each spin it finds.
    #[cold]
    #[inline(never)]
    pub(super) fn find_ram_spin<B: Bus>(&mut self, bus: &B, table: &Taken, wake: Cycle) {
        let wake = wake.min(self.timer_next);
        if self.cycle >= wake || !self.refetch {
            return;
        }
        let Some(version) = bus.code_version() else {
            return;
        };
        let head = self.pc;
        let mut len = 0;
        let mut loads = 0;
        let mut pc = head;
        loop {
            if len == MOST_OPS || pc.wrapping_sub(head) > MOST_BYTES {
                return;
            }
            let Some(slot) = table.find(pc, version) else {
                return;
            };
            let kept = table.kept(slot);
            let insn = &kept.insn;
            if kept.coprocessor.is_some() || kept.stores != Stores::Never || kept.rechecks {
                return;
            }
            let next = pc.wrapping_add(u32::from(insn.len));
            let loops = next == self.sr[Sr::Lend as usize]
                && self.sr[Sr::Lcount as usize] != 0
                && self.ps() & PS_EXCM == 0;
            if loops {
                return;
            }
            len += 1;
            if matches!(insn.op, Op::BEQZ | Op::BEQZ_N | Op::BNEZ | Op::BNEZ_N) {
                if insn.fields[1] != head {
                    return;
                }
                break;
            }
            match allowed(insn.op) {
                None => return,
                Some(load) => loads += u32::from(load),
            }
            pc = next;
        }
        if loads != 1 {
            return;
        }

        // One pass on the side, from the state as it stands.
        let (cycle, refetch, pace, spun) = (self.cycle, self.refetch, self.pace, self.spun);
        let (ar, sr, lines_until) = (self.ar, self.sr, self.lines_until);
        let mut side = Side {
            bus: Some(bus),
            word: None,
        };
        let mut starts = [0u8; MOST_OPS];
        let mut pcs = [0u8; MOST_OPS];
        let mut ran = true;
        for i in 0..len {
            starts[i] = u8::try_from(self.cycle.0 - cycle.0).unwrap_or(u8::MAX);
            pcs[i] = self.pc.wrapping_sub(head) as u8;
            if !self.run_aside(&mut side, table, version) {
                ran = false;
                break;
            }
        }
        let same = ran
            && self.pc == head
            && self.refetch
            && self.pace == pace
            && self.ar == ar
            && self.sr == sr;
        let pass = u8::try_from(self.cycle.0 - cycle.0).ok();
        self.pc = head;
        self.cycle = cycle;
        self.refetch = refetch;
        self.pace = pace;
        self.spun = spun;
        self.ar = ar;
        self.sr = sr;
        self.lines_until = lines_until;
        let (Some((word, value)), Some(pass), true) = (side.word, pass, same) else {
            return;
        };
        if pass == u8::MAX {
            return;
        }
        self.spins.found = Some(Box::new(RamSpin {
            word,
            value,
            version,
            start: cycle,
            head,
            pass,
            len: len as u8,
            starts,
            pcs,
            wake,
        }));
    }

    /// The spin this core found in its last run, while it still stands in it before the spin's
    /// wake.
    pub fn ram_spin(&self) -> Option<RamSpin> {
        let spin = *self.spins.found.as_deref()?;
        (self.cycle < spin.wake && spin.first_at(self.cycle) == (self.cycle, self.pc))
            .then_some(spin)
    }

    /// Moves a core that stands in `spin`, as [`Core::ram_spin`] gave it, to the first op whose
    /// step starts at or after `at`, as if it had spun there. A cycle the core has reached
    /// leaves it where it is.
    pub fn leave_spin(&mut self, spin: &RamSpin, at: Cycle) {
        if at <= self.cycle {
            return;
        }
        let (target, pc) = spin.first_at(at);
        let mut side = Side {
            bus: None,
            word: Some((spin.word, spin.value)),
        };
        let table = self.decodes.take();
        while self.cycle < target {
            if self.pc == spin.head && self.refetch {
                // A whole pass leaves every register as it found them.
                let pass = u64::from(spin.pass);
                self.cycle.0 += (target.0 - self.cycle.0) / pass * pass;
                if self.cycle == target {
                    break;
                }
            }
            let ran = self.run_aside(&mut side, &table, spin.version);
            debug_assert!(ran, "a spin's op at {:#x} stopped", self.pc);
            if !ran {
                break;
            }
        }
        self.decodes.put(table);
        debug_assert_eq!(
            (self.cycle, self.pc),
            (target, pc),
            "left a spin off its steps"
        );
    }
}
