//! Where a CPU stands in its program, for a caller that shows where a chip's time goes.

/// A CPU at one time.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    /// Its index among its chip's CPUs.
    pub cpu: u8,
    /// Whether it sleeps until an interrupt.
    pub waiting: bool,
    /// The byte address of its next instruction, as the program's ELF numbers code.
    pub pc: u32,
    /// The calls it may be inside of, innermost first.
    pub callers: Vec<Caller>,
}

/// A call a CPU may be inside of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Caller {
    /// The byte address it returns to.
    pub returns: u32,
    /// The byte address it called, when the instruction names it. A core that finds its callers
    /// by looking for return addresses on the stack may find a stale one, and this tells which
    /// are real: the function called is the one the next frame in runs.
    pub called: Option<u32>,
}
