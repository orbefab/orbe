/// Where a chip's CPU was: the address of the instruction it ran, and which CPU ran it, 0 for
/// the first. On the ESP32-S3, 0 is the PRO CPU and 1 the APP CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pc {
    pub pc: u32,
    pub core: u8,
}

/// Why a chip's run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// A CPU reached `op` at `pc`, which the model does not run there.
    UnsupportedInstruction {
        op: &'static str,
        reason: Unsupported,
        pc: Pc,
    },
    /// A CPU fetched code where the model maps no memory.
    UnmappedFetch(Pc),
    /// A CPU reached a jump to itself that nothing can take it out of.
    Halted(Pc),
    /// The store at `pc` started a `peripheral` transfer with `setting`, or set `setting` on
    /// `peripheral`, which the model does not run.
    UnsupportedSetting {
        peripheral: &'static str,
        setting: Setting,
        pc: Pc,
    },
    /// A stage of a watchdog ran out and reset `reset`.
    Watchdog {
        watchdog: &'static str,
        stage: u8,
        reset: &'static str,
    },
    /// The store at this PC started an eFuse program command, which would burn eFuses.
    EfuseProgram(Pc),
    /// The store at `pc` sent the flash `command`, which the model refuses for `reason`.
    /// `command` is `None` when no one command byte went.
    FlashCommand {
        command: Option<u8>,
        reason: FlashRefusal,
        pc: Pc,
    },
    /// The store at `pc` took `pin`, which the flash the program runs from needs, for another use.
    FlashPin { pin: &'static str, pc: Pc },
    /// The store at this PC picked a CPU clock the model does not run.
    UnsupportedClock(Pc),
    /// The store at `pc` reset the chip after the firmware recorded `reason`.
    FaultRestart { reason: ResetReason, pc: Pc },
    /// The chip came out of reset with strapping pin `pin` at a level, high or low, that does not
    /// start the program in its flash.
    Strap { pin: &'static str, high: bool },
    /// The load at `pc` read `address` in a cache window where no flash is mapped.
    UnmappedLoad { address: u32, pc: Pc },
    /// The load or store at `pc` accessed `address` past the end of the 8 MB PSRAM.
    PsramPastEnd { address: u32, write: bool, pc: Pc },
}

/// Something a chip did that the run goes on past.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// The firmware first read or wrote `register` at `address`, which the model keeps no state
    /// for, from `pc`.
    UnmodeledRegister {
        address: u32,
        register: String,
        pc: Pc,
        write: bool,
        /// The register keeps the write, and the model does not run what it does.
        kept: bool,
    },
    /// The store at this PC reset the chip, which stays in reset to the end of the run.
    Restart(Pc),
    /// The chip went to sleep at the store before this PC with no wakeup source on, so it sleeps
    /// until its supply or its reset pin starts it again.
    SleepsForever(Pc),
    /// The stack pointer stood at `sp`, under the chip's RAM, at a store from `pc`: the stack
    /// ran out of RAM. The run goes on, as the chip does.
    StackOverflow { sp: u32, pc: Pc },
    /// The stack pointer stood at `sp` at a push from `pc` over the program's own variables: the
    /// program ran out of RAM. The run goes on, as the chip does. A chip gives
    /// [`Note::StackOverflow`] in its place once the stack goes on under the RAM.
    DataOverwritten { sp: u32, pc: Pc },
    /// The program crashed `times` times in this way, and its panic handler took each one. The
    /// first was on core `core`, 0 for the one that starts, at `pc` where the core holds one. The
    /// run goes on, as the chip does.
    Crashed {
        kind: Crash,
        core: u8,
        pc: Option<u32>,
        times: u32,
    },
}

/// How a program crashed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crash {
    /// A CPU exception nothing handled, by the name the panic handler prints.
    Exception(&'static str),
    /// A store past the end of a task's stack.
    StackCanary,
    /// A debug exception that no debugger took.
    Debug,
    /// Interrupts were off, or one ran, for too long.
    InterruptWatchdog,
    /// A task kept the idle task from running for too long.
    TaskWatchdog,
    /// The panic handler ran, and the chip holds no sign of why.
    Panic,
}

impl Crash {
    pub fn name(self) -> &'static str {
        match self {
            Crash::Exception(name) => name,
            Crash::StackCanary => "StackCanary",
            Crash::Debug => "DebugException",
            Crash::InterruptWatchdog => "InterruptWatchdog",
            Crash::TaskWatchdog => "TaskWatchdog",
            Crash::Panic => "Panic",
        }
    }
}

/// What the model lacks to run an instruction a CPU reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// The op itself.
    Op,
    /// The op at an address that is not a multiple of its size.
    Unaligned,
    /// `l32r` while `LITBASE` is enabled.
    Litbase,
    /// The op as the last of a loop that loops back.
    LoopEnd,
}

impl Unsupported {
    pub fn name(self) -> &'static str {
        match self {
            Unsupported::Op => "op",
            Unsupported::Unaligned => "unaligned",
            Unsupported::Litbase => "litbase",
            Unsupported::LoopEnd => "loop_end",
        }
    }
}

/// What a chip's firmware set that the model does not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// A transfer setting, by name, that the store starting the transfer found.
    Transfer(&'static str),
    /// An interrupt of the peripheral that the model never raises.
    Interrupt,
    /// A register setting, by name, that the model does not run.
    Register(&'static str),
    /// A register of a peripheral the model does not simulate at all. The words say what the
    /// peripheral is, as a maker knows it, such as `the pulse counter`.
    Unsimulated(&'static str),
    /// A register of the peripheral, by its address, that the model does not keep.
    Address(u32),
    /// Something the peripheral does that the model does not, in the words a message names it by,
    /// such as `a touch pad`.
    Asked(&'static str),
    /// Sleep.
    Sleep,
}

impl Setting {
    pub fn name(self) -> &'static str {
        match self {
            Setting::Transfer(name) => name,
            Setting::Register(name) => name,
            Setting::Interrupt => "interrupt",
            Setting::Unsimulated(_) | Setting::Address(_) => "unsimulated",
            Setting::Asked(what) => what,
            Setting::Sleep => "sleep",
        }
    }
}

/// Why a chip's flash command ends the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashRefusal {
    /// A command the model does not know.
    Unsupported,
    /// A write of the flash's status registers, which can lock them for good.
    StatusWrite,
    /// A user command with no command phase.
    NoCommandPhase,
    /// One `SPI_MEM_CMD_REG` write that starts more than one command.
    StartBits,
    /// A read, program or erase that reaches past the flash's end.
    PastEnd,
    /// An address phase whose length the command does not take.
    AddressBits,
    /// A command started on SPI0, the controller the cache reads the flash through.
    Spi0,
    /// A write that would take the pad that selects a PSRAM, or one its data uses, from SPI0 and
    /// SPI1.
    Pads,
    /// A user command while `CS0_DIS` is set or `CS1_DIS` is clear.
    Cs,
    /// A command or cache access while a program or erase is in progress (`WIP` set).
    Busy,
    /// A program or erase with a data or address phase length SPI1 or the flash does not take.
    Length,
    /// A command started in a transfer mode (octal, DDR, or an unsupported write width) the flash
    /// or model does not run.
    Mode,
}

impl FlashRefusal {
    pub fn name(self) -> &'static str {
        match self {
            FlashRefusal::Unsupported => "unsupported",
            FlashRefusal::StatusWrite => "status_write",
            FlashRefusal::NoCommandPhase => "no_command_phase",
            FlashRefusal::StartBits => "start_bits",
            FlashRefusal::PastEnd => "past_end",
            FlashRefusal::AddressBits => "address_bits",
            FlashRefusal::Spi0 => "spi0",
            FlashRefusal::Pads => "pads",
            FlashRefusal::Cs => "cs",
            FlashRefusal::Busy => "busy",
            FlashRefusal::Length => "length",
            FlashRefusal::Mode => "mode",
        }
    }
}

/// Why firmware reset its chip, as ESP-IDF records it before the reset, when that ends the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetReason {
    Panic,
    InterruptWatchdog,
    TaskWatchdog,
    Watchdog,
    Brownout,
    /// The firmware recorded no reason the model can read.
    Unreadable,
}

impl ResetReason {
    pub fn name(self) -> &'static str {
        match self {
            ResetReason::Panic => "panic",
            ResetReason::InterruptWatchdog => "interrupt_watchdog",
            ResetReason::TaskWatchdog => "task_watchdog",
            ResetReason::Watchdog => "watchdog",
            ResetReason::Brownout => "brownout",
            ResetReason::Unreadable => "unreadable",
        }
    }
}
