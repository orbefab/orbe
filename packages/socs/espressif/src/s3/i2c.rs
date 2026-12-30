//! I2C0 and I2C1 as bus masters: each port's command list, both FIFOs, the master interrupts, and
//! the SCL and SDA waveform at pin level, timed in cycles of its clock from its own registers.
//!
//! The clock is the 40 MHz crystal over `I2C_SCLK_DIV_NUM + 1`. `I2C_CONF_UPGATE` copies the
//! timing registers into the timing a transfer runs with. Five lengths count their register plus
//! one: SCL low, the SDA hold after SCL falls, the SDA sample after SCL reads high, and the start
//! and stop setups and holds. `I2C_SCL_WAIT_HIGH_PERIOD` and `I2C_SCL_HIGH_PERIOD` count as
//! stored, so a bit is `low + wait_high + high` cycles, as IDF's `i2c_ll_master_set_bus_timing`
//! says the hardware measures.
//!
//! `I2C_TRANS_START` starts the list one cycle after its store. No source gives that delay, so it
//! is inferred. A STOP in the first command, which the driver writes to start a later run after a
//! NACK, makes the stop from the levels the pins already read: both high, it waits the setup and
//! the hold and raises `I2C_TRANS_COMPLETE_INT_RAW` with no edge. A bit drives SDA `sda_hold` after
//! SCL falls and releases SCL at `low`. The master then reads SCL through the input matrix: a pad
//! with no net reads its own output at once, and a netted pad reads high at the first input that
//! brings it high, `h`, so a target that holds SCL stretches the bit. The sample comes at
//! `h + sda_sample`, and SCL falls at `max(release + wait_high, h) + high`. With `I2C_TIME_OUT_EN`
//! set, a wait for SCL high that reaches `2^I2C_TIME_OUT_VALUE` cycles of this clock sets
//! `I2C_TIME_OUT_INT_RAW`, releases SDA, clears `I2C_BUS_BUSY` and ends the transfer with no
//! `I2C_TRANS_COMPLETE_INT_RAW` (TRM v1.8, 27.4.8, 27.6 and Register 27.12, which states
//! `I2C_SCLK` cycles). With `I2C_TIME_OUT_EN` clear, the wait does not time out. A read command
//! sends its `ack_val` as the ACK of every byte, as IDF's `I2C_MASTER_NACK`, "nack for each byte
//! read", says.
//!
//! An event that moves a netted pad's drive waits in `moved` for the chip's `Moved` halt, and no
//! later event runs before it, so each one reads the inputs of every edge before it. A write's
//! ninth bit that reads no ACK with `ack_en` set raises `I2C_NACK_INT_RAW`, and the master makes
//! the stop and clears `I2C_BUS_BUSY` with no `I2C_TRANS_COMPLETE_INT_RAW`. A list's stop raises
//! `I2C_TRANS_COMPLETE_INT_RAW`. While a NACK's automatic stop is running, `CMD_Controller` reads
//! no further command registers (TRM v1.8, 27.4.9), so a command-register store updates the
//! register without disturbing the stop. While a NACK's automatic stop runs or a standalone `STOP`
//! command started right after a NACK runs, and `COMD0` holds `STOP`, a `CONF_UPGATE` with
//! unchanged `CTR` and timing registers is a no-op and a `TRANS_START` is ignored, as IDF v5.5.5's
//! `s_i2c_send_commands` writes `COMD0 = STOP` and two `i2c_hal_master_trans_start` calls on
//! `I2C_STATUS_ACK_ERROR`. Reading `I2C_DATA_REG` from an empty RX FIFO returns 0 and sets
//! `I2C_RXFIFO_UDF_INT_RAW` (TRM v1.8, 27.6 and Register 27.22).
//!
//! An END command, as the ESP32-S3 TRM v1.8 (27.4.9 and 27.5.4) describes it, marks its command
//! done, raises `I2C_END_DETECT_INT_RAW` and stops the list with SCL held low. `I2C_BUS_BUSY`
//! reads 0 from there until the list goes on. The manual says "the I2C bus is busy transferring
//! data", and LovyanGFX and M5GFX wait for the bit to clear between an END and their STOP.
//! IDF's driver splits a write or read longer than the 32-byte FIFO this way, and refills the
//! FIFO and the commands between parts. The next `I2C_TRANS_START` resumes the list from
//! `I2C_COMD0` with any command, one cycle after its store as a first start does, and that
//! command clocks from that tick: SDA moves `sda_hold` later and SCL releases `low` later.
//! The TRM says only that END extends SCL low, so that resume timing is inferred.
//!
//! `I2C_RX_FULL_ACK_LEVEL` is the ACK the master sends when `I2C_RXFIFO_CNT` reaches its
//! threshold, the TRM's Register 27.11 says, and 27.4.3 that it replaces the ACK when RX RAM is
//! full. The model takes that as the ACK of the byte that fills the 32-byte FIFO, and refuses a
//! read whose command asks a different level there. IDF clears it, and its parts never end a
//! read with a NACK on a full FIFO.
//!
//! `I2C_SCL_RST_SLV_EN` asks an idle master for `I2C_SCL_RST_SLV_NUM` pulses on SCL, which free a
//! target that holds SDA in the middle of a byte. The hardware sends them and then clears the bit
//! (TRM v1.8, 27.4.4 and Register 27.17). Both fields cross to the I2C clock at `CONF_UPGATE`
//! (Table 27.4-1), so the pulses start there, and one that takes the bit clear ends them. The TRM
//! gives no shape for a pulse, so it is inferred: SCL low and high as in a bit, SDA released, no
//! START and no STOP, and `I2C_BUS_BUSY` clear. IDF v5.5.5's `s_i2c_master_clear_bus` asks for 9
//! and then, without reading the bit, which its `i2c_ll_master_is_bus_clear_done` calls "not
//! supported on esp32s3", strobes `CONF_UPGATE`, sets up the next transfer and starts it. So
//! while the pulses run a `CONF_UPGATE` leaves them running, and a `TRANS_START` waits for their
//! end, which is inferred too. A pulse whose SCL does not read high waits, until `SCL_FSM` has
//! stood still for `2^I2C_SCL_ST_TO_I2C` cycles, which raises `I2C_SCL_ST_TO_INT_RAW` and idles it
//! (27.4.8), or the SCL timeout above comes first. Either ends the pulses. The TRM does not say
//! that this clears the bit. The model clears it, and IDF does not read it.
//!
//! The port's reset bit ends whatever runs and releases both lines, as IDF's
//! `s_i2c_hw_fsm_reset` does to a transfer its software timeout gave up on, and to the pulses of
//! the call before. On a bus of records a target keeps the byte it was in, as [`Heard`] holds, so a
//! START over an SDA it holds low is none. A chip reset and a lost supply release both lines too, and
//! there the record ends with an [`I2cOp::Cut`]. A target inside a byte stays in it on its pins, and
//! the pulses of a bus clear before the port's first START move the pads.
//!
//! The registers come from IDF v5.5.5's `soc/esp32s3/register/soc/i2c_reg.h`, with the reset
//! values its field comments give. Only IDF's master setup runs, and every other setting the
//! model meets ends the run by name.

use std::ops::Range;

use orbe_mcu::{I2cHold, I2cOp};
use orbe_model::Time;

use super::clock::{TICK_HZ, Tick, XTAL};
use super::gpio::Gpio;

/// One record of a port whose bus runs as records, ending at `end`, where a pin-level target
/// acts on its last event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Out {
    pub(crate) end: Tick,
    pub(crate) ops: Vec<I2cOp>,
    pub(crate) reads: bool,
    /// The level changes a pin-level bus would have put on SCL and SDA since the record before.
    pub(crate) edges: Vec<OutEdge>,
}

/// A level change of SCL or SDA on a bus of records, `after_ps` after tick `at`. This master's
/// own changes land on a tick, and a target's `I2cHold::target_hold_ps` after the SCL fall that
/// starts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OutEdge {
    pub(crate) at: Tick,
    pub(crate) after_ps: u64,
    pub(crate) scl: bool,
    pub(crate) high: bool,
}

/// The I2C buses the host armed to run as records, each a pair of `SCL` and `SDA` pads, and how
/// fast a transfer on one may run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Armed {
    pub(crate) pads: Vec<(u8, u8)>,
    pub(crate) hold: I2cHold,
    /// The pairs of `pads` whose pull-ups have no supply now.
    pub(crate) unfed: Vec<(u8, u8)>,
    /// The time around each move of a switch that may change a supply.
    pub(crate) moves: Vec<Range<Tick>>,
}

impl Armed {
    /// `pads` held to `hold`, all fed and with no switch that moves.
    pub(crate) fn new(pads: Vec<(u8, u8)>, hold: I2cHold) -> Armed {
        let (unfed, moves) = Default::default();
        Armed {
            pads,
            hold,
            unfed,
            moves,
        }
    }

    /// Whether a transfer of `timing` has the SCL low the hold allows.
    fn allows(&self, timing: Timing) -> bool {
        let ps = u128::from(timing.low * timing.cycle) * 1_000_000_000_000 / u128::from(TICK_HZ);
        self.hold.allows(u64::try_from(ps).unwrap_or(u64::MAX))
    }
}

/// Picoseconds from the chip's start to tick `t`, rounded up as the bridge rounds a tick's time.
fn ps(t: Tick) -> u64 {
    let ps = (u128::from(t.0) * 1_000_000_000_000).div_ceil(u128::from(TICK_HZ));
    u64::try_from(ps).unwrap_or(u64::MAX)
}

/// Base addresses of I2C0 and I2C1 (`DR_REG_I2C_EXT_BASE`, `DR_REG_I2C1_EXT_BASE`).
pub(crate) const I2C0: u32 = 0x6001_3000;
pub(crate) const I2C1: u32 = 0x6002_7000;
pub(crate) const BASES: [u32; 2] = [I2C0, I2C1];
pub(crate) const NAMES: [&str; 2] = ["I2C0", "I2C1"];
/// `(SCL, SDA)` GPIO matrix signals for I2C0 and I2C1 (`I2CEXTn_SCL_*_IDX`, `I2CEXTn_SDA_*_IDX`),
/// from `soc/esp32s3/include/soc/gpio_sig_map.h`.
pub(crate) const SIGNALS: [(u16, u16); 2] = [(89, 90), (91, 92)];

/// Port index for the peripheral block base `base`, or `None` when `base` is not an I2C port.
pub(crate) fn index(base: u32) -> Option<usize> {
    BASES.iter().position(|&b| b == base)
}

const SCL_LOW_PERIOD: u32 = 0x00;
const CTR: u32 = 0x04;
const SR: u32 = 0x08;
const TO: u32 = 0x0c;
const FIFO_ST: u32 = 0x14;
const FIFO_CONF: u32 = 0x18;
pub(crate) const DATA: u32 = 0x1c;
const INT_RAW: u32 = 0x20;
const INT_CLR: u32 = 0x24;
const INT_ENA: u32 = 0x28;
const INT_STATUS: u32 = 0x2c;
const SDA_HOLD: u32 = 0x30;
const SDA_SAMPLE: u32 = 0x34;
const SCL_HIGH_PERIOD: u32 = 0x38;
const SCL_START_HOLD: u32 = 0x40;
const SCL_RSTART_SETUP: u32 = 0x44;
const SCL_STOP_HOLD: u32 = 0x48;
const SCL_STOP_SETUP: u32 = 0x4c;
const FILTER_CFG: u32 = 0x50;
const CLK_CONF: u32 = 0x54;
const COMD0: u32 = 0x58;
const COMMANDS: usize = 8;
const SCL_ST_TIME_OUT: u32 = 0x78;
const SCL_SP_CONF: u32 = 0x80;
const SCL_STRETCH_CONF: u32 = 0x84;
const WORDS: usize = (SCL_STRETCH_CONF / 4 + 1) as usize;

/// The registers a transfer's timing comes from.
const TIMING: [u32; 10] = [
    SCL_LOW_PERIOD,
    TO,
    SDA_HOLD,
    SDA_SAMPLE,
    SCL_HIGH_PERIOD,
    SCL_START_HOLD,
    SCL_RSTART_SETUP,
    SCL_STOP_HOLD,
    SCL_STOP_SETUP,
    CLK_CONF,
];

/// `I2C_CTR_REG`'s fields.
const SDA_FORCE_OUT: u32 = 1 << 0;
const SCL_FORCE_OUT: u32 = 1 << 1;
const SAMPLE_SCL_LEVEL: u32 = 1 << 2;
const MS_MODE: u32 = 1 << 4;
const TRANS_START: u32 = 1 << 5;
const TX_LSB_FIRST: u32 = 1 << 6;
const RX_LSB_FIRST: u32 = 1 << 7;
const ARBITRATION_EN: u32 = 1 << 9;
const FSM_RST: u32 = 1 << 10;
const CONF_UPGATE: u32 = 1 << 11;
const CTR_STROBES: u32 = TRANS_START | FSM_RST | CONF_UPGATE;
const RX_FULL_ACK_LEVEL: u32 = 1 << 3;
/// `SLV_TX_AUTO_START_EN`, `ADDR_10BIT_RW_CHECK_EN` and `ADDR_BROADCASTING_EN`, kept and not run:
/// they set a slave, and the model runs none. `RX_FULL_ACK_LEVEL` runs as the module header says,
/// and `CLK_EN` gates only the register interface's APB clock, TRM Register 27.11, so it changes
/// nothing on the bus. A write that changes either of those two is quiet.
pub(crate) const CTR_UNRUN: u32 = 1 << 12 | 1 << 13 | 1 << 14;

/// `I2C_SR_REG`'s `I2C_BUS_BUSY`, and its `I2C_STRETCH_CAUSE` at its reset value.
const BUS_BUSY: u32 = 1 << 4;
const STRETCH_CAUSE: u32 = 3 << 14;

const TIME_OUT_VALUE: u32 = 0x1f;
const TIME_OUT_EN: u32 = 1 << 5;

const NONFIFO_EN: u32 = 1 << 10;
/// `FIFO_ADDR_CFG_EN`, kept and not run.
pub(crate) const FIFO_CONF_UNRUN: u32 = 1 << 11;
const FIFO_PRT_EN: u32 = 1 << 14;
/// `I2C_RXFIFO_WM_INT_RAW` and `I2C_TXFIFO_WM_INT_RAW`, set where a FIFO goes past its threshold
/// with `FIFO_PRT_EN` set (TRM v1.8, Register 27.14), until `I2C_INT_CLR` clears them, as their
/// access type `R/SS/WTC` says (Register 27.22). A clear while the FIFO is still past it sets them
/// again, which is inferred: IDF's slave driver clears the bit before it refills the FIFO.
/// [`MASTER_EVENTS`] enables neither.
const RXFIFO_WM: u32 = 1 << 0;
const TXFIFO_WM: u32 = 1 << 1;
const RX_FIFO_RST: u32 = 1 << 12;
const TX_FIFO_RST: u32 = 1 << 13;

/// The interrupts IDF's master driver enables, `I2C_LL_MASTER_EVENT_INTR`: `END_DETECT`,
/// `ARBITRATION_LOST`, `TRANS_COMPLETE`, `TIME_OUT` and `NACK`.
const MASTER_EVENTS: u32 = END_DETECT | 1 << 5 | TRANS_COMPLETE | TIME_OUT | NACK;
const END_DETECT: u32 = 1 << 3;
const TRANS_COMPLETE: u32 = 1 << 7;
const TIME_OUT: u32 = 1 << 8;
const NACK: u32 = 1 << 10;
const RXFIFO_UDF: u32 = 1 << 12;
const SCL_ST_TO: u32 = 1 << 13;

const SCL_FILTER_EN: u32 = 1 << 8;
const SDA_FILTER_EN: u32 = 1 << 9;

const SCLK_DIV_NUM: u32 = 0xff;
const SCLK_DIV_AB: u32 = 0xfff << 8;
const SCLK_SEL: u32 = 1 << 20;
const SCLK_ACTIVE: u32 = 1 << 21;

const SCL_RST_SLV_EN: u32 = 1 << 0;
const SCL_RST_SLV_NUM_S: u32 = 1;
const SCL_RST_SLV_NUM: u32 = 0x1f;
const PD_EN: u32 = 1 << 6 | 1 << 7;

const COMMAND: u32 = 0x3fff;
const COMMAND_DONE: u32 = 1 << 31;

/// The bytes each FIFO holds, `SOC_I2C_FIFO_LEN`.
const FIFO: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct I2c {
    /// This port's GPIO matrix signals `(SCL, SDA)`.
    scl: u16,
    sda: u16,
    /// The words as stored, the timing registers among them.
    regs: [u32; WORDS],
    /// The timing the bus runs with, as `CONF_UPGATE` last took it.
    timing: Timing,
    tx: Fifo,
    rx: Fifo,
    int_raw: u32,
    /// The level this master puts on its SDA output. `true` releases the line.
    sda_out: bool,
    run: Option<Run>,
    /// An END ran, so SCL stays low until a `TRANS_START` resumes the list.
    held: bool,
    /// From the start this master made to the stop it made.
    busy: bool,
    /// The last finished transfer ended in a NACK, so a standalone `STOP` started next is IDF's
    /// NACK recovery stop.
    after_nack: bool,
    /// The drive move that waits for its halt: its tick, signal and level.
    moved: Option<(Tick, u16, bool)>,
    /// The setting a run met that the model does not run, and its tick.
    refused: Option<(Tick, &'static str)>,
    /// The level SCL and SDA last read, and the tick that level began. Both idle
    /// released, so a high line is not an edge at the first sample.
    seen: [(bool, Tick); 2],
    /// The transfer runs as records, on a pair of pads the host armed, and moves no pad.
    records: bool,
    /// The level this master puts on SCL while it runs as records.
    scl_out: bool,
    /// A START waits for the next record.
    pending_start: bool,
    /// The records not taken, and how many of them were reported.
    outbox: Vec<Out>,
    reported: usize,
    /// A record that reads waits for its answer.
    awaiting: bool,
    /// The targets' answer to the last record that read.
    answer: u8,
    /// The SCL fall of the `Read` record that waits for its answer.
    read_fall: Option<Tick>,
    /// Picoseconds after an SCL fall that a target's SDA change lands, while it runs as records.
    target_hold_ps: u64,
    /// Whether the targets hold SDA low, while it runs as records.
    target_low: bool,
    /// A targets' SDA change, low or released, from the SCL fall at this tick.
    target_due: Option<(Tick, bool)>,
    /// The line edges since the last record.
    edges: Vec<OutEdge>,
    /// The first command of a list whose `TRANS_START` came while the pulses of a bus clear ran,
    /// and whether it runs as records. It starts when they end.
    after_pulses: Option<(Op, bool)>,
    /// The byte the targets are in, while the bus runs as records. `None` from a STOP or a NACK
    /// to the next START, while no target listens.
    heard: Option<Heard>,
    /// The pads of SCL and SDA the bus last ran on.
    pads: [Option<u8>; 2],
    /// When SCL last fell on a bus of records.
    fell: Tick,
    /// It made a START since its reset, so no target is in a byte from before.
    started: bool,
    /// The transfer moves a pair of pads the host armed, since the bus has no supply, or does from
    /// its next SCL fall on while it still runs as records.
    unfed: bool,
    used: crate::UsedI2c,
}

/// A byte as the targets on a bus of records take it, one SCL edge at a time, whoever clocks it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Heard {
    /// The clocks it has had, 9 with its ACK, and the bits the first 8 carried.
    clocks: u8,
    byte: u8,
    /// The address that had its ACK, and whether it asked for a read, so the target sends this
    /// one.
    address: Option<u8>,
    read: bool,
}

/// The lengths a transfer runs with, in cycles of the I2C clock, each the length the hardware
/// counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Timing {
    /// Ticks per cycle of the I2C clock.
    cycle: u64,
    low: u64,
    wait_high: u64,
    high: u64,
    sda_hold: u64,
    sda_sample: u64,
    start_hold: u64,
    rstart_setup: u64,
    stop_setup: u64,
    stop_hold: u64,
    /// `2^TIME_OUT_VALUE`, or `None` with `TIME_OUT_EN` clear.
    timeout: Option<u64>,
    /// `2^SCL_ST_TO_I2C`, the longest a pulse of a bus clear waits for SCL.
    still: u64,
}

impl Timing {
    fn from_regs(regs: &[u32; WORDS]) -> Timing {
        let reg = |offset: u32| u64::from(regs[(offset / 4) as usize]);
        let field = |offset| reg(offset) & 0x1ff;
        let to = reg(TO) as u32;
        Timing {
            cycle: XTAL * ((reg(CLK_CONF) & u64::from(SCLK_DIV_NUM)) + 1),
            low: field(SCL_LOW_PERIOD) + 1,
            wait_high: (reg(SCL_HIGH_PERIOD) >> 9) & 0x7f,
            high: field(SCL_HIGH_PERIOD),
            sda_hold: field(SDA_HOLD) + 1,
            sda_sample: field(SDA_SAMPLE) + 1,
            start_hold: field(SCL_START_HOLD) + 1,
            rstart_setup: field(SCL_RSTART_SETUP) + 1,
            stop_setup: field(SCL_STOP_SETUP) + 1,
            stop_hold: field(SCL_STOP_HOLD) + 1,
            timeout: (to & TIME_OUT_EN != 0).then(|| 1 << (to & TIME_OUT_VALUE)),
            still: 1 << (reg(SCL_ST_TIME_OUT) & 0x1f),
        }
    }

    /// The tick `cycles` cycles after `at`.
    fn after(&self, at: Tick, cycles: u64) -> Tick {
        Tick(at.0.saturating_add(cycles.saturating_mul(self.cycle)))
    }
}

/// A FIFO of 32 bytes held inline, so a copy of the chip stays a copy of its words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fifo {
    bytes: [u8; FIFO],
    head: u8,
    len: u8,
}

impl Fifo {
    const EMPTY: Fifo = Fifo {
        bytes: [0; FIFO],
        head: 0,
        len: 0,
    };

    fn push(&mut self, byte: u8) -> bool {
        if usize::from(self.len) == FIFO {
            return false;
        }
        self.bytes[(usize::from(self.head) + usize::from(self.len)) % FIFO] = byte;
        self.len += 1;
        true
    }

    fn first(&self) -> Option<u8> {
        (self.len > 0).then(|| self.bytes[usize::from(self.head)])
    }

    fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let byte = self.bytes[usize::from(self.head)];
        self.head = ((usize::from(self.head) + 1) % FIFO) as u8;
        self.len -= 1;
        Some(byte)
    }
}

/// One `I2C_COMDn` word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Rstart,
    Write { n: u8, check: bool, expect: bool },
    Read { n: u8, nack: bool },
    Stop,
    End,
}

impl Op {
    /// The command in `word`, or the setting that refuses it.
    fn of(word: u32) -> Result<Op, &'static str> {
        let n = (word & 0xff) as u8;
        let op = match (word >> 11) & 0x7 {
            6 => Op::Rstart,
            1 => Op::Write {
                n,
                check: word & 1 << 8 != 0,
                expect: word & 1 << 9 != 0,
            },
            3 => Op::Read {
                n,
                nack: word & 1 << 10 != 0,
            },
            2 => Op::Stop,
            4 => Op::End,
            _ => return Err("opcode"),
        };
        match op {
            Op::Write { n: 0, .. } | Op::Read { n: 0, .. } => Err("opcode"),
            op => Ok(op),
        }
    }
}

/// A transfer, from `TRANS_START` to the end of its last command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    cmd: usize,
    op: Op,
    phase: Phase,
    /// What the clock being made carries.
    slot: Slot,
    /// The tick of the next thing the run does on its own, `None` while it waits for SCL to read
    /// high.
    next: Option<Tick>,
    /// When a wait for SCL high gives up.
    deadline: Option<Tick>,
    /// The tick this master last released SCL, and the tick SCL first read high after it.
    release: Tick,
    h: Tick,
    /// The bit of the byte, 8 for its ACK, the byte, and the bytes left in the command.
    bit: u8,
    byte: u8,
    left: u8,
    /// A write read no ACK, so the run makes its stop and ends with no `TRANS_COMPLETE`.
    nack: bool,
    /// A standalone `STOP` started right after a transfer ended in a NACK.
    nack_stop: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// SDA falls, then SCL falls `start_hold` later.
    Start(Edge),
    /// SCL low. SDA moves at `sda_hold` and SCL releases at `low`.
    Low { sda_set: bool },
    /// A `TRANS_START` after an END: the first command begins at this event.
    Resume,
    /// SCL released, until an input reads it high. Its only event is the deadline.
    Rising,
    /// SCL high. The sample comes at `sda_sample` and SCL falls after it.
    High { sampled: bool },
    /// SDA releases `stop_setup` after SCL reads high, and the stop ends `stop_hold` later.
    Stop { released: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Sda,
    Scl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Bit,
    Ack,
    Restart,
    Stop,
    /// A pulse of a bus clear. `Run::left` counts those still to come.
    Pulse,
}

/// The word at `offset` of `regs`.
fn word(regs: &[u32; WORDS], offset: u32) -> u32 {
    regs[(offset / 4) as usize]
}

/// What the register at `offset` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Kept,
    /// It reads what the run holds now.
    Status,
    /// It reads 0.
    Strobe,
}

fn kind(offset: u32) -> Option<Kind> {
    Some(match offset {
        SR | DATA | INT_RAW | INT_STATUS => Kind::Status,
        // `I2C_FIFO_ST_REG` has the FIFOs' pointers, which only the non-FIFO mode needs, and 0x3c
        // holds no register. LovyanGFX and M5GFX read both as they save every register, with the
        // FIFOs empty, and store them back.
        INT_CLR | FIFO_ST | 0x3c => Kind::Strobe,
        SCL_LOW_PERIOD | CTR | TO | 0x10 | FIFO_CONF | INT_ENA => Kind::Kept,
        SDA_HOLD..=SCL_HIGH_PERIOD | SCL_START_HOLD..=SCL_STRETCH_CONF => Kind::Kept,
        _ => return None,
    })
}

impl I2c {
    pub(crate) fn new(port: usize) -> I2c {
        let (scl, sda) = SIGNALS[port];
        let mut regs = [0; WORDS];
        for (offset, value) in [
            (
                CTR,
                SDA_FORCE_OUT | SCL_FORCE_OUT | RX_FULL_ACK_LEVEL | ARBITRATION_EN,
            ),
            (TO, 0x10),
            (FIFO_CONF, 0x408b),
            (SCL_START_HOLD, 8),
            (SCL_RSTART_SETUP, 8),
            (SCL_STOP_HOLD, 8),
            (SCL_STOP_SETUP, 8),
            (FILTER_CFG, SCL_FILTER_EN | SDA_FILTER_EN),
            (CLK_CONF, SCLK_ACTIVE),
            (SCL_ST_TIME_OUT, 0x10),
            (0x7c, 0x10),
        ] {
            regs[(offset / 4) as usize] = value;
        }
        I2c {
            scl,
            sda,
            timing: Timing::from_regs(&regs),
            regs,
            tx: Fifo::EMPTY,
            rx: Fifo::EMPTY,
            int_raw: 0,
            sda_out: true,
            run: None,
            held: false,
            busy: false,
            after_nack: false,
            moved: None,
            refused: None,
            seen: [(true, Tick(0)); 2],
            records: false,
            scl_out: true,
            pending_start: false,
            outbox: Vec::new(),
            reported: 0,
            awaiting: false,
            answer: 0xff,
            read_fall: None,
            target_hold_ps: 0,
            target_low: false,
            target_due: None,
            edges: Vec::new(),
            after_pulses: None,
            heard: None,
            pads: [None; 2],
            fell: Tick(0),
            started: false,
            unfed: false,
            used: crate::UsedI2c::default(),
        }
    }

    pub(crate) fn used(&self) -> &[(u8, u8)] {
        self.used.slice()
    }

    /// Puts port `port` at its reset values at `now`, as its reset bit does, which ends what runs
    /// and releases both lines. On a bus of records the targets keep where they stand, and see
    /// the release.
    pub(crate) fn reset(&mut self, now: Tick, port: usize) {
        let old = std::mem::replace(self, I2c::new(port));
        self.used = old.used;
        if !old.records {
            return;
        }
        *self = I2c {
            records: true,
            scl_out: old.scl_out,
            sda_out: old.sda_out,
            pending_start: old.pending_start,
            outbox: old.outbox,
            reported: old.reported,
            awaiting: old.awaiting,
            answer: old.answer,
            read_fall: old.read_fall,
            target_hold_ps: old.target_hold_ps,
            target_low: old.target_low,
            target_due: old.target_due,
            edges: old.edges,
            heard: old.heard,
            pads: old.pads,
            fell: old.fell,
            started: old.started,
            used: old.used,
            ..I2c::new(port)
        };
        self.put(now, true, true);
    }

    /// This master lets both lines go `after_ps` past tick `now`, as the chip loses its supply or
    /// goes into reset. A transfer of records under way ends there with a [`I2cOp::Cut`], whose
    /// time counts from the chip's start, and the bus goes on on its pins.
    pub(crate) fn cut(&mut self, now: Tick, after_ps: u64) -> Option<Out> {
        if !std::mem::take(&mut self.records) {
            return None;
        }
        self.land_target(now);
        let (before, sda) = (self.lines(), self.sda_out);
        let heard = self.heard.take();
        if heard.is_none() && before == [true, true] {
            return None;
        }
        let Heard { clocks, byte, .. } = heard.unwrap_or_default();
        let fell = (!self.scl_out).then(|| Time::from_ps(ps(self.fell)));
        (self.scl_out, self.sda_out) = (true, true);
        self.note_lines(before, now, after_ps);
        let cut = I2cOp::Cut {
            clocks,
            bits: byte,
            sda,
            low: std::mem::take(&mut self.target_low),
            fell,
            reset: true,
        };
        let start = std::mem::take(&mut self.pending_start).then_some(I2cOp::Start);
        Some(Out {
            end: now,
            ops: start.into_iter().chain([cut]).collect(),
            reads: false,
            edges: std::mem::take(&mut self.edges),
        })
    }

    /// Whether a target on a bus of records moves SDA later than `now` for an SCL fall before it.
    /// An SCL released before then rises around that move, and what the target makes of the two
    /// depends on how fast each line rises, which no record says.
    pub(crate) fn target_moves(&self, now: Tick) -> bool {
        let moves =
            |(fall, low)| low != self.target_low && ps(fall) + self.target_hold_ps > ps(now);
        self.records && !self.scl_out && (self.awaiting || self.target_due.is_some_and(moves))
    }

    /// The pads of a bus of records whose target is inside a transfer, and whether it holds SDA
    /// low.
    pub(crate) fn target_inside(&self) -> Option<([u8; 2], bool)> {
        let inside = self.target_low || self.heard.is_some_and(|heard| heard.address.is_some());
        let [Some(scl), Some(sda)] = self.pads else {
            return None;
        };
        (self.records && inside).then_some(([scl, sda], self.target_low))
    }

    /// Whether its bus of records is the one on `pads`.
    fn records_on(&self, (scl, sda): (u8, u8)) -> bool {
        self.records && self.pads == [Some(scl), Some(sda)]
    }

    /// The target at `address` on `pads` lost its supply at `at`. It forgets the byte it was in
    /// and lets go of SDA, as it does on its pins.
    pub(crate) fn lose_target(&mut self, at: Tick, pads: (u8, u8), address: u8) {
        let Some(heard) = self.heard.filter(|_| self.records_on(pads)) else {
            return;
        };
        let called = (heard.address).or((heard.clocks >= 8).then_some(heard.byte >> 1));
        if called == Some(address) {
            self.land_target(at);
            self.heard = None;
            self.target_due = Some((at, false));
        }
    }

    /// Whether the pull-ups on `pads` have a supply from now on. A transfer of records there that
    /// loses it goes on on the pads.
    pub(crate) fn feed(&mut self, pads: (u8, u8), fed: bool) {
        if self.records_on(pads) && self.run.is_some() {
            self.unfed = !fed;
        }
    }

    /// Takes a transfer whose bus lost its supply from records to the pads, both released, as SCL is
    /// about to fall at `at`. The last record says where in its byte it is, so a target goes on on
    /// its pins and the move loses nothing.
    fn leave_records(&mut self, at: Tick, gpio: &Gpio) {
        if let Some(Heard { clocks, byte, .. }) = self.heard {
            self.emit(at, I2cOp::ToPins { clocks, bits: byte });
        }
        self.set_records(false, gpio);
        self.sda_out = true;
        self.pending_start = false;
        self.edges.clear();
    }

    /// The end of the first record not reported yet.
    pub(crate) fn unreported_end(&self) -> Option<Tick> {
        self.outbox.get(self.reported).map(|out| out.end)
    }

    /// Marks each record that ends at `at` reported, and returns how many of them read.
    pub(crate) fn report(&mut self, at: Tick) -> usize {
        let mut reads = 0;
        while let Some(out) = self.outbox.get(self.reported).filter(|out| out.end == at) {
            reads += usize::from(out.reads);
            self.reported += 1;
        }
        reads
    }

    /// Takes the reported records.
    pub(crate) fn take_records(&mut self) -> Vec<Out> {
        let n = std::mem::take(&mut self.reported);
        self.outbox.drain(..n).collect()
    }

    /// The targets' answer to the record that read.
    pub(crate) fn answered(&mut self, byte: u8) {
        debug_assert!(self.awaiting, "an answer for a record that reads");
        self.awaiting = false;
        self.answer = byte;
        // A target puts a read byte's first bit on SDA from the SCL fall that starts it.
        if let Some(fall) = self.read_fall.take() {
            self.target_due = Some((fall, byte & 0x80 == 0));
        }
    }

    /// Whether this port drives the pads `pads`, `(SCL, SDA)`, now: its signals routed out on
    /// them through the GPIO matrix.
    pub(crate) fn drives(&self, gpio: &Gpio, pads: (u8, u8)) -> bool {
        [gpio.routed(self.scl), gpio.routed(self.sda)] == [Some(pads.0), Some(pads.1)]
    }

    /// SCL and SDA on a bus of records, high where nothing pulls them low: this master's drive
    /// and, on SDA, the targets' answer.
    fn lines(&self) -> [bool; 2] {
        [self.scl_out, self.sda_out && !self.target_low]
    }

    /// Keeps each line that changed from `before` as an edge `after_ps` after tick `at`.
    fn note_lines(&mut self, before: [bool; 2], at: Tick, after_ps: u64) {
        let after = self.lines();
        for (k, scl) in [(0, true), (1, false)] {
            if before[k] != after[k] {
                self.edges.push(OutEdge {
                    at,
                    after_ps,
                    scl,
                    high: after[k],
                });
            }
        }
    }

    /// Lands the targets' SDA change due by tick `now`.
    fn land_target(&mut self, now: Tick) {
        let Some((fall, low)) = self.target_due else {
            return;
        };
        if ps(fall) + self.target_hold_ps > ps(now) {
            return;
        }
        self.target_due = None;
        let before = self.lines();
        self.target_low = low;
        self.note_lines(before, fall, self.target_hold_ps);
    }

    /// This master puts `scl` and `sda` on a bus of records at `at`, and the targets take the edges
    /// the lines make of it. SDA held low by a target makes no START and no STOP.
    fn put(&mut self, at: Tick, scl: bool, sda: bool) {
        self.land_target(at);
        let before = self.lines();
        (self.scl_out, self.sda_out) = (scl, sda);
        self.note_lines(before, at, 0);
        match (before, self.lines()) {
            ([_, true], [true, false]) => {
                self.pending_start = true;
                self.heard = Some(Heard::default());
            }
            ([_, false], [true, true]) => {
                self.heard = None;
                self.emit(at, I2cOp::Stop);
            }
            ([false, _], [true, _]) => self.rise(at),
            ([true, _], [false, _]) => self.fall(at),
            _ => {}
        }
    }

    /// The pads of SCL and SDA its records are about, which the port may have left since.
    pub(crate) fn pads(&self) -> [Option<u8>; 2] {
        self.pads
    }

    /// This port's `(SCL, SDA)` signals.
    pub(crate) fn signals(&self) -> (u16, u16) {
        (self.scl, self.sda)
    }

    /// SCL rose at `at` on a bus of records, a clock of the byte the targets are in. A written byte
    /// goes out at its eighth, and the ACK of a read one at its ninth.
    fn rise(&mut self, at: Tick) {
        let high = self.lines()[1];
        let Some(heard) = &mut self.heard else {
            return;
        };
        heard.clocks += 1;
        if heard.clocks <= 8 {
            heard.byte = heard.byte << 1 | u8::from(high);
            if heard.clocks == 8 && !heard.read {
                let byte = heard.byte;
                self.emit(at, I2cOp::Write(byte));
            }
        } else if heard.read {
            if high {
                self.heard = None;
            }
            self.emit(at, I2cOp::MasterAck(!high));
        }
    }

    /// SCL fell at `at` on a bus of records, and the targets move SDA for it: the ACK of a written
    /// byte, a read byte's next bit, which the first asks for, or a release.
    fn fall(&mut self, at: Tick) {
        let mut low = false;
        self.fell = at;
        if let Some(heard) = &mut self.heard {
            match (heard.clocks, heard.read) {
                (8, false) => {
                    low = self.answer & 1 == 0;
                    if !low {
                        self.heard = None;
                    }
                }
                (9, _) => {
                    let (address, read) = match heard.address {
                        Some(address) => (address, heard.read),
                        None => (heard.byte >> 1, heard.byte & 1 != 0),
                    };
                    *heard = Heard {
                        address: Some(address),
                        read,
                        ..Heard::default()
                    };
                    if read {
                        self.emit(at, I2cOp::Read);
                        return;
                    }
                }
                (clocks @ 1..8, true) => low = self.answer >> (7 - clocks) & 1 == 0,
                _ => {}
            }
        }
        self.target_due = Some((at, low));
    }

    fn emit(&mut self, at: Tick, op: I2cOp) {
        self.land_target(at);
        if op == I2cOp::Read {
            self.read_fall = Some(at);
        }
        let mut ops = Vec::with_capacity(2);
        if std::mem::take(&mut self.pending_start) {
            ops.push(I2cOp::Start);
        }
        ops.push(op);
        let reads = matches!(op, I2cOp::Write(_) | I2cOp::Read);
        if reads {
            self.awaiting = true;
        }
        self.outbox.push(Out {
            end: at,
            ops,
            reads,
            edges: std::mem::take(&mut self.edges),
        });
    }

    /// SCL as this master reads it. On a bus of records no pad moves, so it reads its own drive
    /// and the line's released level, as its pad reads it.
    fn scl_in(&self, gpio: &Gpio) -> Option<bool> {
        let pad = gpio.input(self.scl);
        if self.records {
            pad.map(|high| high && self.scl_out)
        } else {
            pad
        }
    }

    /// SDA as this master reads it. On a bus of records it reads its own drive, the targets', and
    /// the line's released level.
    fn sda_in(&self, gpio: &Gpio) -> Option<bool> {
        let pad = gpio.input(self.sda);
        if self.records {
            pad.map(|high| high && self.lines()[1])
        } else {
            pad
        }
    }

    fn reg(&self, offset: u32) -> u32 {
        word(&self.regs, offset)
    }

    /// Latches the watermark of each FIFO past its threshold. The bytes a transfer moves only take
    /// a FIFO past it, and a load or a store only back, so once before each access is enough.
    fn note_watermarks(&mut self) {
        let conf = self.reg(FIFO_CONF);
        let on = |set: bool, bit| if set { bit } else { 0 };
        let full = u32::from(self.rx.len) > conf & 0x1f;
        let empty = u32::from(self.tx.len) < conf >> 5 & 0x1f;
        self.int_raw |= on(
            conf & FIFO_PRT_EN != 0,
            on(full, RXFIFO_WM) | on(empty, TXFIFO_WM),
        );
    }

    /// The register at `offset` at `now`, or `None` for one not kept. `I2C_DATA_REG` reads the
    /// RX FIFO's first byte, which [`I2c::take`] takes.
    pub(crate) fn read(&mut self, now: Tick, offset: u32, gpio: &mut Gpio) -> Option<u32> {
        let kind = kind(offset)?;
        self.settle(now, gpio);
        self.note_watermarks();
        Some(match (kind, offset) {
            (Kind::Status, SR) => {
                let busy = if self.busy && !self.held { BUS_BUSY } else { 0 };
                busy | STRETCH_CAUSE | u32::from(self.rx.len) << 8 | u32::from(self.tx.len) << 18
            }
            (Kind::Status, DATA) => self.rx.first().map_or(0, u32::from),
            (Kind::Status, INT_RAW) => self.int_raw,
            (Kind::Status, _) => self.int_raw & self.reg(INT_ENA),
            (Kind::Strobe, FIFO_ST) if self.rx.len > 0 || self.tx.len > 0 => return None,
            (Kind::Strobe, _) => 0,
            (Kind::Kept, CTR) => self.reg(CTR) & !CTR_STROBES,
            (Kind::Kept, _) => self.reg(offset),
        })
    }

    /// Takes the RX FIFO's first byte, as a load of `I2C_DATA_REG` does. Reading an empty RX FIFO
    /// sets `I2C_RXFIFO_UDF_INT_RAW` while `I2C_FIFO_PRT_EN` is set (TRM v1.8, 27.6 and Register
    /// 27.22) and leaves it empty.
    pub(crate) fn take(&mut self) {
        if self.rx.pop().is_none() && self.reg(FIFO_CONF) & FIFO_PRT_EN != 0 {
            self.int_raw |= RXFIFO_UDF;
        }
    }

    /// Writes the register at `offset` at `now`. `Ok(false)` for one not kept, which drops the
    /// write, and `Err` names the setting the model does not run, writing nothing. A transfer
    /// it starts on a pair of pads in `armed` runs as records while they are fed and no switch
    /// moves.
    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
        gpio: &mut Gpio,
        armed: Option<&Armed>,
    ) -> Result<bool, &'static str> {
        let Some(kind) = kind(offset) else {
            return Ok(false);
        };
        self.settle(now, gpio);
        self.note_watermarks();
        let pulsing = self.pulses();
        let running = self.run.is_some() && !pulsing || self.after_pulses.is_some();
        let nack_stopping = self.run.is_some_and(|run| run.nack);
        let nack_recovery = self.run.is_some_and(|run| run.nack || run.nack_stop)
            && Op::of(self.reg(COMD0) & COMMAND) == Ok(Op::Stop);
        let busy_write = match offset {
            CTR if value & (TRANS_START | CONF_UPGATE) != 0 => {
                let same_ctr = value & !CTR_STROBES == self.reg(CTR) & !CTR_STROBES;
                let same_timing =
                    value & CONF_UPGATE == 0 || Timing::from_regs(&self.regs) == self.timing;
                !(nack_recovery && same_ctr && same_timing)
            }
            CTR => false,
            FIFO_CONF => value & (TX_FIFO_RST | RX_FIFO_RST) != 0,
            _ if Self::command(offset).is_some() => !nack_stopping,
            _ => TIMING.contains(&offset),
        };
        let refused = [
            (offset == CTR && value & FSM_RST != 0, "fsm_reset"),
            (running && busy_write, "busy_write"),
            (offset == FIFO_CONF && value & NONFIFO_EN != 0, "nonfifo"),
            (offset == CLK_CONF && value & SCLK_SEL != 0, "rc_fast_clock"),
            (
                offset == CLK_CONF && value & SCLK_DIV_AB != 0,
                "fractional_divider",
            ),
            (offset == SCL_SP_CONF && value & PD_EN != 0, "power_down"),
            (offset == INT_ENA && value & !MASTER_EVENTS != 0, "int_ena"),
        ];
        if let Some(&(_, setting)) = refused.iter().find(|&&(refused, _)| refused) {
            return Err(setting);
        }
        match (kind, offset) {
            (Kind::Status, DATA) => {
                if !self.tx.push(value as u8) {
                    return Err("tx_overflow");
                }
            }
            (Kind::Status | Kind::Strobe, INT_RAW | INT_CLR) => self.int_raw &= !value,
            (Kind::Status | Kind::Strobe, _) => {}
            (Kind::Kept, _) => {
                let mut regs = self.regs;
                regs[(offset / 4) as usize] = value;
                let pair = armed.and_then(|armed| {
                    let pads = armed.pads.iter().find(|&&pads| self.drives(gpio, pads))?;
                    let moves = armed.moves.iter().any(|moves| moves.contains(&now));
                    Some((armed, !moves && !armed.unfed.contains(pads)))
                });
                let records = pair
                    .filter(|&(_, fed)| self.goes_as_records(fed, gpio))
                    .map(|(armed, _)| armed);
                let timing = if offset == CTR && value & CONF_UPGATE != 0 {
                    Timing::from_regs(&regs)
                } else {
                    self.timing
                };
                let sync = offset == CTR && value & CONF_UPGATE != 0;
                let asked = sync && word(&regs, SCL_SP_CONF) & SCL_RST_SLV_EN != 0;
                let pulse = (asked && !pulsing && !running)
                    .then(|| {
                        if self.held {
                            return Err("clear_bus");
                        }
                        Self::wired(&regs, gpio, (self.scl, self.sda))
                    })
                    .transpose()?
                    .is_some();
                if sync && pulsing && !asked && self.target_moves(now) {
                    return Err("records_reset");
                }
                let start = !running && offset == CTR && value & TRANS_START != 0;
                let op = start
                    .then(|| {
                        let signals = (self.scl, self.sda);
                        Self::startable(&regs, timing, gpio, self.held, signals, records)
                    })
                    .transpose()?;
                self.regs = regs;
                self.timing = timing;
                if offset == FIFO_CONF {
                    if value & TX_FIFO_RST != 0 {
                        self.tx = Fifo::EMPTY;
                    }
                    if value & RX_FIFO_RST != 0 {
                        self.rx = Fifo::EMPTY;
                    }
                }
                if pulse || op.is_some() {
                    self.unfed = pair.is_some_and(|(_, fed)| records.is_none() || !fed);
                }
                if pulse {
                    let records = records.filter(|_| self.started || self.records);
                    self.start_pulses(now, records, gpio);
                } else if sync && pulsing && !asked {
                    self.end_pulses(now, gpio);
                }
                if let Some(op) = op {
                    if let Some(armed) = records {
                        self.target_hold_ps = armed.hold.target_hold_ps;
                    }
                    let records = records.is_some();
                    if self.pulses() {
                        self.after_pulses = Some((op, records));
                    } else {
                        self.start(now, op, gpio, records);
                    }
                }
            }
        }
        Ok(true)
    }

    /// The index of the `I2C_COMDn` register at `offset`.
    fn command(offset: u32) -> Option<usize> {
        let k = (offset.checked_sub(COMD0)? / 4) as usize;
        (offset.is_multiple_of(4) && k < COMMANDS).then_some(k)
    }

    /// Whether what this port starts now on a pair of pads the host armed goes as records, with
    /// `fed` whether their pull-ups have a supply. With none each low pulls their rail down, and
    /// the port reads the line that is left, which only the pads show. So the transfer or the
    /// pulses move them. They do too while a target they left inside a byte still holds a line. A
    /// list that goes on after an END, or finds a target inside a byte of records, keeps the way
    /// that byte took.
    fn goes_as_records(&self, fed: bool, gpio: &Gpio) -> bool {
        if self.held || self.heard.is_some() {
            return self.records;
        }
        let low = |signal| gpio.input(signal) == Some(false);
        fed && !low(self.scl) && !low(self.sda)
    }

    /// The first command of a list that `regs` and `timing` would start, or the setting that
    /// refuses it. The bus must be IDF's open-drain master on two routed pads, and the timing must
    /// keep each SDA move inside its SCL level. A list on an idle bus starts with a repeated START
    /// or a STOP, and one `held` after an END with any command. `records` is the host's hold when
    /// the list goes as records, and one that runs faster than the host judged that bus for has no
    /// model.
    fn startable(
        regs: &[u32; WORDS],
        timing: Timing,
        gpio: &Gpio,
        held: bool,
        (scl, sda): (u16, u16),
        records: Option<&Armed>,
    ) -> Result<Op, &'static str> {
        Self::wired(regs, gpio, (scl, sda))?;
        let ctr = word(regs, CTR);
        let refused = [
            (ctr & (TX_LSB_FIRST | RX_LSB_FIRST) != 0, "lsb_first"),
            (ctr & ARBITRATION_EN != 0, "arbitration"),
            (ctr & SAMPLE_SCL_LEVEL != 0, "sample_scl_level"),
            (
                timing.sda_hold >= timing.low || timing.sda_sample >= timing.high,
                "timing",
            ),
        ];
        if let Some(&(_, setting)) = refused.iter().find(|&&(refused, _)| refused) {
            return Err(setting);
        }
        if records.is_some_and(|armed| !armed.allows(timing)) {
            return Err("records_clock");
        }
        match Op::of(word(regs, COMD0))? {
            op @ (Op::Rstart | Op::Stop) => Ok(op),
            op if held => Ok(op),
            _ => Err("opcode"),
        }
    }

    /// Whether the port drives its pads as `regs` set it, or the setting that refuses them.
    /// The port must be IDF's open-drain master on two routed pads, with its clock on.
    fn wired(regs: &[u32; WORDS], gpio: &Gpio, (scl, sda): (u16, u16)) -> Result<(), &'static str> {
        let ctr = word(regs, CTR);
        let pads = [scl, sda].map(|signal| {
            let pad = gpio.routed(signal)?;
            let both = gpio.carries(usize::from(pad)) == Some((signal, false))
                && gpio.reads(signal) == Some(pad);
            both.then_some(pad)
        });
        let refused = [
            (ctr & MS_MODE == 0, "slave_mode"),
            (pads.contains(&None), "not_routed"),
            (
                ctr & (SDA_FORCE_OUT | SCL_FORCE_OUT) != SDA_FORCE_OUT | SCL_FORCE_OUT
                    || pads.iter().flatten().any(|&pad| !gpio.open_drain(pad)),
                "push_pull",
            ),
            (word(regs, CLK_CONF) & SCLK_ACTIVE == 0, "clock_off"),
        ];
        if let Some(&(_, setting)) = refused.iter().find(|&&(refused, _)| refused) {
            return Err(setting);
        }
        Ok(())
    }

    /// Whether the pulses of a bus clear run.
    pub(crate) fn pulses(&self) -> bool {
        (self.run.as_ref()).is_some_and(|run| run.slot == Slot::Pulse)
    }

    /// Starts the pulses of a bus clear at `now`, the first SCL fall a cycle later, as a list's
    /// first move is. `armed` is the host's hold when they go as records.
    fn start_pulses(&mut self, now: Tick, armed: Option<&Armed>, gpio: &Gpio) {
        self.set_records(armed.is_some(), gpio);
        if let Some(armed) = armed {
            self.target_hold_ps = armed.hold.target_hold_ps;
        }
        self.after_nack = false;
        self.run = Some(Run {
            cmd: 0,
            op: Op::Stop,
            phase: Phase::High { sampled: true },
            slot: Slot::Pulse,
            next: Some(self.timing.after(now, 1)),
            deadline: None,
            release: now,
            h: now,
            bit: 0,
            byte: 0,
            left: (self.reg(SCL_SP_CONF) >> SCL_RST_SLV_NUM_S & SCL_RST_SLV_NUM) as u8,
            nack: false,
            nack_stop: false,
        });
    }

    /// Ends the pulses of a bus clear at `at` with SCL released, clears `SCL_RST_SLV_EN`, and
    /// starts the list that waited for them.
    fn end_pulses(&mut self, at: Tick, gpio: &mut Gpio) {
        self.run = None;
        self.regs[(SCL_SP_CONF / 4) as usize] &= !SCL_RST_SLV_EN;
        self.drive(at, self.scl, true, gpio);
        if let Some((op, records)) = self.after_pulses.take() {
            self.start(at, op, gpio, records);
        }
    }

    /// Stops the pulses of a bus clear where they are, as the port's clock gate does. SCL keeps
    /// its level until the port's reset.
    pub(crate) fn freeze_pulses(&mut self) {
        if self.pulses() {
            self.run = None;
            self.after_pulses = None;
        }
    }

    /// Runs the bus as records or on its pads from now on.
    fn set_records(&mut self, records: bool, gpio: &Gpio) {
        let pads = [self.scl, self.sda].map(|signal| gpio.routed(signal));
        if (records, pads) != (self.records, self.pads) {
            (self.records, self.pads) = (records, pads);
            self.scl_out = true;
            self.target_low = false;
            self.target_due = None;
            self.heard = None;
        }
    }

    /// Starts the command list at `now` with its first command `op`: a repeated START or a STOP
    /// on an idle bus, and any command on one an END holds.
    fn start(&mut self, now: Tick, op: Op, gpio: &Gpio, records: bool) {
        let timing = self.timing;
        self.set_records(records, gpio);
        if let [Some(scl), Some(sda)] = self.pads {
            self.used.push((scl, sda));
        }
        self.started = true;
        let after_nack = std::mem::take(&mut self.after_nack);
        self.observe(now, gpio);
        if self.held {
            self.held = false;
            self.run = Some(Run {
                cmd: 0,
                op,
                phase: Phase::Resume,
                slot: Slot::Bit,
                next: Some(timing.after(now, 1)),
                deadline: None,
                release: now,
                h: now,
                bit: 0,
                byte: 0,
                left: 0,
                nack: false,
                nack_stop: false,
            });
            return;
        }
        if op == Op::Stop {
            self.start_stop(now, gpio, after_nack);
            return;
        }
        self.run = Some(Run {
            cmd: 0,
            op,
            phase: Phase::Start(Edge::Sda),
            slot: Slot::Restart,
            next: Some(timing.after(now, 1)),
            deadline: None,
            release: now,
            h: now,
            bit: 0,
            byte: 0,
            left: 0,
            nack: false,
            nack_stop: false,
        });
    }

    /// A STOP that is the first command. Both lines already high, the bus is idle and the
    /// command only waits its setup and hold. SCL still low, it makes the stop from this tick.
    /// SDA still low while SCL is high, it releases SDA after the setup.
    fn start_stop(&mut self, now: Tick, gpio: &Gpio, nack_stop: bool) {
        let timing = self.timing;
        let scl_high = self.scl_in(gpio) == Some(true);
        let sda_high = self.sda_in(gpio) == Some(true);
        self.busy = true;
        let mut run = Run {
            cmd: 0,
            op: Op::Stop,
            phase: Phase::Stop { released: true },
            slot: Slot::Stop,
            next: None,
            deadline: None,
            release: now,
            h: now,
            bit: 0,
            byte: 0,
            left: 0,
            nack: false,
            nack_stop,
        };
        if scl_high && sda_high {
            let wait = timing.stop_setup + timing.stop_hold;
            run.next = Some(timing.after(now, wait));
        } else if scl_high {
            run.phase = Phase::Stop { released: false };
            run.next = Some(timing.after(now, timing.stop_setup));
        } else {
            self.clock(&mut run, now, Slot::Stop);
        }
        self.run = Some(run);
    }

    /// Whether a transfer runs.
    pub(crate) fn runs(&self) -> bool {
        self.run.is_some()
    }

    /// Whether nothing waits to settle: no transfer and no refusal. A drive move waits only
    /// inside a transfer, or after a step that a refusal ended.
    pub(crate) fn idle(&self) -> bool {
        self.run.is_none() && self.refused.is_none()
    }

    /// Whether the interrupt line is high.
    pub(crate) fn line(&self) -> bool {
        self.int_raw & self.reg(INT_ENA) != 0
    }

    /// The tick of the run's next event: its next step, or the deadline of its wait for SCL.
    pub(crate) fn next_event(&self) -> Option<Tick> {
        if self.refused.is_some() || self.awaiting {
            return None;
        }
        let run = self.run.as_ref()?;
        run.next.or(run.deadline)
    }

    /// The drive move that waits for its halt.
    pub(crate) fn moved(&self) -> Option<(Tick, u16, bool)> {
        self.moved
    }

    /// Lets the move at `at` land, so the run goes on.
    pub(crate) fn land(&mut self, at: Tick) -> Option<(u16, bool)> {
        let (_, signal, level) = self.moved.take_if(|&mut (tick, ..)| tick == at)?;
        Some((signal, level))
    }

    /// Takes the setting a run met that the model does not run, with its tick.
    pub(crate) fn take_refused(&mut self) -> Option<(Tick, &'static str)> {
        self.refused.take().inspect(|_| self.run = None)
    }

    /// Runs every event due at or before `through`, until one waits for its drive to land.
    pub(crate) fn settle(&mut self, through: Tick, gpio: &mut Gpio) {
        while self.moved.is_none()
            && !self.awaiting
            && let Some(at) = self.next_event().filter(|&at| at <= through)
        {
            if let Err(setting) = self.step(at, gpio) {
                self.refused = Some((at, setting));
            }
        }
    }

    /// The levels of the netted pads from `at` on, as the chip took them. A run waiting for SCL
    /// to read high takes `at` as the start of the high side.
    pub(crate) fn input(&mut self, at: Tick, gpio: &Gpio) {
        if self.refused.is_some() {
            return;
        }
        self.observe(at, gpio);
        if let Some(mut run) = self.run
            && run.phase == Phase::Rising
            && self.scl_in(gpio) == Some(true)
        {
            self.high(&mut run, at);
            self.run = Some(run);
        }
    }

    /// Takes the levels SCL and SDA read at `at`. While this master holds the bus with the filter
    /// on, a level that held for fewer cycles than the filter's threshold is a pulse the hardware
    /// would drop, which the model refuses, since it does not run the filter. A line of a bus
    /// that had no supply moves with the supply too, so a short level there is not refused.
    fn observe(&mut self, at: Tick, gpio: &Gpio) {
        if self.records || self.unfed {
            return;
        }
        let filter = self.reg(FILTER_CFG);
        for (k, signal) in [self.scl, self.sda].into_iter().enumerate() {
            let Some(level) = gpio.input(signal) else {
                continue;
            };
            let (was, since) = self.seen[k];
            if level == was {
                continue;
            }
            let threshold = u64::from((filter >> (4 * k)) & 0xf) * self.timing.cycle;
            let on = filter & [SCL_FILTER_EN, SDA_FILTER_EN][k] != 0;
            if self.busy && on && at.0.saturating_sub(since.0) < threshold {
                self.refused.get_or_insert((at, "glitch"));
            }
            self.seen[k] = (level, at);
        }
    }

    /// Puts `level` on `signal` at `at`. A move of a netted pad's drive waits for its halt, and
    /// any other takes effect at once.
    fn drive(&mut self, at: Tick, signal: u16, level: bool, gpio: &mut Gpio) {
        if self.records {
            if signal == self.sda {
                self.put(at, self.scl_out, level);
            } else {
                self.put(at, level, self.sda_out);
            }
            return;
        }
        if signal == self.sda {
            self.sda_out = level;
        }
        if gpio.moves(signal, level) {
            self.moved = Some((at, signal, level));
        } else {
            gpio.set_signal(signal, level);
            self.observe(at, gpio);
        }
    }

    /// SCL read high at `h`: the high side of `run`'s clock starts.
    fn high(&self, run: &mut Run, h: Tick) {
        let timing = self.timing;
        run.h = h;
        run.deadline = None;
        if run.slot == Slot::Pulse {
            let waited = timing.after(run.release, timing.wait_high).max(h);
            run.phase = Phase::High { sampled: true };
            run.next = Some(timing.after(waited, timing.high));
            return;
        }
        let (phase, cycles) = match run.slot {
            Slot::Bit | Slot::Ack => (Phase::High { sampled: false }, timing.sda_sample),
            Slot::Restart => (Phase::Start(Edge::Sda), timing.rstart_setup),
            Slot::Stop => (Phase::Stop { released: false }, timing.stop_setup),
            Slot::Pulse => unreachable!("a pulse carries no sample"),
        };
        run.phase = phase;
        run.next = Some(timing.after(h, cycles));
    }

    /// Starts a clock of `run` carrying `slot`, after SCL fell at `fall`.
    fn clock(&self, run: &mut Run, fall: Tick, slot: Slot) {
        run.slot = slot;
        if slot == Slot::Pulse {
            run.phase = Phase::Low { sda_set: true };
            run.next = Some(self.timing.after(fall, self.timing.low));
            return;
        }
        run.phase = Phase::Low { sda_set: false };
        run.next = Some(self.timing.after(fall, self.timing.sda_hold));
    }

    /// Marks `run`'s command done and starts the next one, after SCL fell at `fall`.
    fn next_command(&mut self, run: &mut Run, fall: Tick) -> Result<(), &'static str> {
        self.regs[(COMD0 / 4) as usize + run.cmd] |= COMMAND_DONE;
        run.cmd += 1;
        if run.cmd == COMMANDS {
            return Err("opcode");
        }
        self.begin(run, fall)
    }

    /// Starts `run`'s command `cmd` with SCL low since `fall`. An END marks itself done, raises
    /// `END_DETECT` and holds the bus, which ends the run.
    fn begin(&mut self, run: &mut Run, fall: Tick) -> Result<(), &'static str> {
        let k = (COMD0 / 4) as usize + run.cmd;
        run.op = Op::of(self.regs[k] & COMMAND)?;
        let slot = match run.op {
            Op::End => {
                self.regs[k] |= COMMAND_DONE;
                self.int_raw |= END_DETECT;
                self.held = true;
                return Ok(());
            }
            Op::Rstart => Slot::Restart,
            Op::Stop => Slot::Stop,
            Op::Write { n, .. } | Op::Read { n, .. } => {
                run.left = n;
                self.byte(run)?;
                Slot::Bit
            }
        };
        self.clock(run, fall, slot);
        Ok(())
    }

    /// Starts `run`'s next byte. A write takes it from the TX FIFO.
    fn byte(&mut self, run: &mut Run) -> Result<(), &'static str> {
        run.bit = 0;
        run.byte = 0;
        if let Op::Write { .. } = run.op {
            run.byte = self.tx.pop().ok_or("tx_underflow")?;
        }
        Ok(())
    }

    /// Runs the run's event due at `at`.
    fn step(&mut self, at: Tick, gpio: &mut Gpio) -> Result<(), &'static str> {
        let timing = self.timing;
        let mut run = self.run.take().expect("a run");
        match run.phase {
            Phase::Start(Edge::Sda) => {
                self.busy = true;
                self.drive(at, self.sda, false, gpio);
                run.phase = Phase::Start(Edge::Scl);
                run.next = Some(timing.after(at, timing.start_hold));
            }
            Phase::Start(Edge::Scl) => {
                self.drive(at, self.scl, false, gpio);
                self.next_command(&mut run, at)?;
            }
            Phase::Resume => self.begin(&mut run, at)?,
            Phase::Low { sda_set: false } => {
                let level = match (run.slot, run.op) {
                    (Slot::Bit, Op::Write { .. }) => run.byte >> (7 - run.bit) & 1 != 0,
                    (Slot::Ack, Op::Read { nack, .. }) => {
                        let full = self.reg(CTR) & RX_FULL_ACK_LEVEL != 0;
                        if usize::from(self.rx.len) == FIFO && full != nack {
                            return Err("rx_full_ack_level");
                        }
                        nack
                    }
                    (Slot::Stop, _) => false,
                    _ => true,
                };
                if level != self.sda_out {
                    self.drive(at, self.sda, level, gpio);
                }
                run.phase = Phase::Low { sda_set: true };
                run.next = Some(timing.after(at, timing.low - timing.sda_hold));
            }
            Phase::Low { sda_set: true } => {
                self.drive(at, self.scl, true, gpio);
                run.release = at;
                if self.scl_in(gpio) == Some(true) {
                    self.high(&mut run, at);
                } else {
                    run.phase = Phase::Rising;
                    run.next = None;
                    let mut limit = timing.timeout;
                    if run.slot == Slot::Pulse {
                        limit = Some(limit.unwrap_or(u64::MAX).min(timing.still));
                    }
                    run.deadline = limit.map(|cycles| timing.after(at, cycles));
                }
            }
            Phase::Rising if run.slot == Slot::Pulse => {
                let timed_out = timing.timeout.is_some_and(|cycles| cycles <= timing.still);
                self.int_raw |= if timed_out { TIME_OUT } else { SCL_ST_TO };
                self.end_pulses(at, gpio);
                return Ok(());
            }
            Phase::Rising => {
                self.int_raw |= TIME_OUT;
                self.busy = false;
                self.held = false;
                self.after_nack = false;
                if !self.sda_out {
                    self.drive(at, self.sda, true, gpio);
                }
                return Ok(());
            }
            Phase::High { sampled: false } => {
                self.land_target(at);
                let sda = self.sda_in(gpio) == Some(true);
                match (run.slot, run.op) {
                    (Slot::Bit, Op::Read { .. }) => {
                        run.byte = run.byte << 1 | u8::from(sda);
                        if run.bit == 7 && !self.rx.push(run.byte) {
                            return Err("rx_overflow");
                        }
                    }
                    (Slot::Ack, Op::Write { check, expect, .. }) if check && sda != expect => {
                        run.nack = true;
                        self.int_raw |= NACK;
                    }
                    _ => {}
                }
                let waited = timing.after(run.release, timing.wait_high).max(run.h);
                run.phase = Phase::High { sampled: true };
                run.next = Some(timing.after(waited, timing.high));
            }
            Phase::High { sampled: true } => {
                if run.slot == Slot::Pulse {
                    if run.left == 0 {
                        self.end_pulses(at, gpio);
                        return Ok(());
                    }
                    run.left -= 1;
                }
                if self.records && self.unfed {
                    self.leave_records(at, gpio);
                }
                self.drive(at, self.scl, false, gpio);
                match run.slot {
                    Slot::Bit => {
                        run.bit += 1;
                        let slot = if run.bit == 8 { Slot::Ack } else { Slot::Bit };
                        self.clock(&mut run, at, slot);
                    }
                    Slot::Pulse => self.clock(&mut run, at, Slot::Pulse),
                    _ if run.nack => self.clock(&mut run, at, Slot::Stop),
                    _ => {
                        run.left -= 1;
                        if run.left == 0 {
                            self.next_command(&mut run, at)?;
                        } else {
                            self.byte(&mut run)?;
                            self.clock(&mut run, at, Slot::Bit);
                        }
                    }
                }
            }
            Phase::Stop { released: false } => {
                self.drive(at, self.sda, true, gpio);
                run.phase = Phase::Stop { released: true };
                run.next = Some(timing.after(at, timing.stop_hold));
            }
            Phase::Stop { released: true } => {
                self.busy = false;
                if run.nack {
                    self.after_nack = true;
                } else {
                    self.regs[(COMD0 / 4) as usize + run.cmd] |= COMMAND_DONE;
                    self.int_raw |= TRANS_COMPLETE;
                }
                return Ok(());
            }
        }
        if !self.held {
            self.run = Some(run);
        }
        Ok(())
    }
}
