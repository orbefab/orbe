//! Where a CPU stands in its program, for a caller that shows where a chip's time goes.

/// A CPU at one time.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    /// Its index among its chip's CPUs.
    pub cpu: u8,
    pub doing: Doing,
    /// The byte address of its next instruction, as the program's ELF numbers code.
    pub pc: u32,
    /// The calls it may be inside of, innermost first.
    pub callers: Vec<Caller>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Doing {
    Runs,
    /// Sleeps until an interrupt.
    Sleeps,
    /// Runs what comes before the maker's program after a reset, such as a bootloader.
    StartsUp,
}

impl Place {
    /// CPU `cpu` on the way to the maker's program.
    pub fn starting_up(cpu: u8) -> Place {
        Place {
            cpu,
            doing: Doing::StartsUp,
            pc: 0,
            callers: Vec::new(),
        }
    }
}

/// A call a CPU may be inside of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Caller {
    /// The byte address it returns to.
    pub returns: u32,
    /// The byte address it called, on a core that finds its callers by looking for return
    /// addresses on the stack, when the instruction names it. Such a core may find a stale one,
    /// and a real one called the function the next frame in runs.
    pub called: Option<u32>,
}
