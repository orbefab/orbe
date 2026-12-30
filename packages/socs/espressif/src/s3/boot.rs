//! The chip as the board's second-stage bootloader leaves it at the app's entry,
//! `call_start_cpu0`.
//!
//! The boot ROM and the bootloader are not run. Their result is: the app's RAM segments in
//! SRAM and RTC memory, its flash segments mapped by the MMU, and the rest of the state as the
//! board showed it at that point after a software restart, which `boot/state.txt` holds. The
//! MMU entries come from the captured table, and the app's own DROM and IROM entries are mapped
//! over it as the bootloader maps them, so another app image gets its own.
//!
//! A restart of the chip's CPUs applies the same state over the chip as its program left it. A CPU
//! reset leaves what [`kept`] names, the peripherals the state does not list, and the RAM it does
//! not write as they were.

use orbe_xtensa::{Core, Esp32s3, Sr};

use super::clock::Tick;
use super::flash;
use super::soc::{RTC_FAST, Soc};

/// The captured state: the core registers, the peripheral registers, and words of RAM.
const STATE: &str = include_str!("boot/state.txt");

/// One value of the captured state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Value<'a> {
    /// A core register by its lowercase name, such as `a1` or `windowbase`.
    Core(&'a str, u32),
    Register(u32, u32),
    Word(u32, u32),
}

/// Every value of the captured state, in file order.
pub(crate) fn state() -> impl Iterator<Item = Value<'static>> {
    STATE.lines().flat_map(|line| {
        let mut fields = line.split_whitespace();
        let kind = fields.next().filter(|kind| !kind.starts_with('#'));
        let hex = |text: Option<&str>| {
            u32::from_str_radix(text.expect("a value"), 16).expect("a hex value")
        };
        let values: Vec<Value<'static>> = match kind {
            None => Vec::new(),
            Some("core") => {
                let name = fields.next().expect("a register name");
                vec![Value::Core(name, hex(fields.next()))]
            }
            Some("reg") => {
                let addr = hex(fields.next());
                vec![Value::Register(addr, hex(fields.next()))]
            }
            Some("mem") => {
                let start = hex(fields.next());
                fields
                    .enumerate()
                    .map(|(k, word)| Value::Word(start + 4 * k as u32, hex(Some(word))))
                    .collect()
            }
            Some(other) => panic!("unknown state line kind {other}"),
        };
        values
    })
}

/// The captured `SYSTEM_SYSCLK_CONF_REG` and `SYSTEM_CPU_PER_CONF_REG`, which select the CPU clock.
pub(crate) fn clock_words(state: &[Value]) -> [u32; 2] {
    let register = |at| {
        let word = state.iter().find_map(|value| match *value {
            Value::Register(addr, word) if addr == at => Some(word),
            _ => None,
        });
        word.expect("a captured clock register")
    };
    [register(0x600c_0060), register(0x600c_0010)]
}

/// The special register a core slot of the state names. The break registers have no model,
/// and the state holds them at 0.
fn special(name: &str) -> Option<Sr> {
    Some(match name {
        "ccount" => Sr::Ccount,
        "ps" => Sr::Ps,
        "windowbase" => Sr::WindowBase,
        "windowstart" => Sr::WindowStart,
        "sar" => Sr::Sar,
        "lbeg" => Sr::Lbeg,
        "lend" => Sr::Lend,
        "lcount" => Sr::Lcount,
        "br" => Sr::Br,
        "scompare1" => Sr::Scompare1,
        "acclo" => Sr::Acclo,
        "acchi" => Sr::Acchi,
        "m0" => Sr::M0,
        "m1" => Sr::M1,
        "m2" => Sr::M2,
        "m3" => Sr::M3,
        "atomctl" => Sr::AtomCtl,
        "epc1" => Sr::Epc1,
        "epc2" => Sr::Epc2,
        "epc3" => Sr::Epc3,
        "epc4" => Sr::Epc4,
        "epc5" => Sr::Epc5,
        "epc6" => Sr::Epc6,
        "epc7" => Sr::Epc7,
        "depc" => Sr::Depc,
        "eps2" => Sr::Eps2,
        "eps3" => Sr::Eps3,
        "eps4" => Sr::Eps4,
        "eps5" => Sr::Eps5,
        "eps6" => Sr::Eps6,
        "eps7" => Sr::Eps7,
        "excsave1" => Sr::Excsave1,
        "excsave2" => Sr::Excsave2,
        "excsave3" => Sr::Excsave3,
        "excsave4" => Sr::Excsave4,
        "excsave5" => Sr::Excsave5,
        "excsave6" => Sr::Excsave6,
        "excsave7" => Sr::Excsave7,
        "cpenable" => Sr::CpEnable,
        "interrupt" => Sr::Interrupt,
        "intenable" => Sr::IntEnable,
        "vecbase" => Sr::Vecbase,
        "exccause" => Sr::ExcCause,
        "debugcause" => Sr::DebugCause,
        "icount" => Sr::Icount,
        "icountlevel" => Sr::IcountLevel,
        "excvaddr" => Sr::ExcVaddr,
        "ccompare0" => Sr::Ccompare0,
        "ccompare1" => Sr::Ccompare1,
        "ccompare2" => Sr::Ccompare2,
        "misc0" => Sr::Misc0,
        "misc1" => Sr::Misc1,
        "misc2" => Sr::Misc2,
        "misc3" => Sr::Misc3,
        "threadptr" => Sr::Threadptr,
        _ => return None,
    })
}

/// What the chip boots after.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Start {
    PowerOn,
    /// A deep sleep, with the RTC domain as [`Soc::take_rtc`] left it.
    DeepSleep,
    /// A reset of the digital core, with the same.
    CoreReset,
    /// A reset of both CPUs, which booted them again at this tick.
    Cpus(Tick),
}

/// Applies the state to the core and the SoC. `WindowBase` goes first, so a0 to a15 land in
/// its window, and `INTERRUPT` last, since writing a `CCOMPAREn` clears its pending bit.
///
/// `WindowStart` keeps only the current frame. The frames below it are the bootloader's, whose
/// registers outside the window the state lacks, and the app's entry never returns to them.
///
/// `start` says what the boot follows, and so which registers it finds as the program left them.
pub(crate) fn apply(state: &[Value], core: &mut Core<Esp32s3>, soc: &mut Soc, start: Start) {
    let windowbase = state.iter().find_map(|value| match *value {
        Value::Core("windowbase", word) => Some(word),
        _ => None,
    });
    let windowbase = windowbase.expect("WINDOWBASE in the state");
    core.set_special(Sr::WindowBase, windowbase);
    let rtc_stays = matches!(start, Start::DeepSleep | Start::CoreReset);
    let mut interrupt = 0;
    for value in state {
        match *value {
            Value::Core("interrupt", word) => interrupt = word,
            Value::Core("windowstart", word) => {
                assert_ne!(word & 1 << windowbase, 0, "the current frame is live");
                core.set_special(Sr::WindowStart, 1 << windowbase);
            }
            Value::Core(name, word) => {
                if let Some(n) = name.strip_prefix('a').and_then(|n| n.parse().ok()) {
                    core.set_a(n, word);
                } else if let Some(sr) = special(name) {
                    core.set_special(sr, word);
                } else {
                    assert_eq!(word, 0, "{name} has no model and must be 0");
                }
            }
            Value::Register(addr, _) if start != Start::PowerOn && kept(addr) => {}
            Value::Register(addr, _) if rtc_stays && soc.sleeps_with(addr) => {}
            Value::Register(addr, word) => {
                let (at, word) = match start {
                    Start::PowerOn => (Tick(0), word),
                    Start::DeepSleep | Start::CoreReset => (Tick(0), soc.holding(addr, word)),
                    Start::Cpus(at) if CLOCK_GATES.contains(&addr) => {
                        (at, word | soc.clock_gates(addr))
                    }
                    Start::Cpus(at) => (at, soc.holding(addr, word)),
                };
                soc.restore_at(at, addr, word);
            }
            Value::Word(addr, _) if rtc_stays && RTC_FAST.contains(&addr) => {}
            Value::Word(addr, word) => soc.poke(addr, &word.to_le_bytes()),
        }
    }
    core.set_special(Sr::Interrupt, interrupt);
    if let Some([id, size]) = soc.flash_past_24_bits() {
        soc.poke(ROM_FLASHCHIP, &id.to_le_bytes());
        soc.poke(ROM_FLASHCHIP + 4, &size.to_le_bytes());
    }
}

/// `g_rom_flashchip` in the captured SRAM: the flash's JEDEC ID, then its size in bytes, as the
/// bootloader leaves them. The board's flash is the 16 MB one, so a larger one writes its own.
const ROM_FLASHCHIP: u32 = 0x3fce_f6a4;

/// `SYSTEM_PERIP_CLK_EN0_REG` and `SYSTEM_PERIP_CLK_EN1_REG`. A CPU reset leaves the clocks a
/// program turned on, as IDF's `esp_perip_clk_init` reads them after one, and the boot ROM and
/// the bootloader turn on theirs.
const CLOCK_GATES: [u32; 2] = [0x600c_0018, 0x600c_001c];

/// Whether a CPU reset and the boot after it leave the register at `addr` as the program did: the
/// RTC timer's count, and the words of [`STORES`].
fn kept(addr: u32) -> bool {
    matches!(addr, 0x6000_8010 | 0x6000_8014) || STORES.contains(&addr)
}

/// The `RTC_CNTL_STOREn_REG` words, where IDF keeps its reset reason, the slow clock's calibration,
/// the time and the wake stub. A deep sleep leaves them too.
pub(crate) const STORES: [u32; 8] = [
    0x6000_8050,
    0x6000_8054,
    0x6000_8058,
    0x6000_805c,
    0x6000_80c0,
    0x6000_80c4,
    WAKE_STUB,
    0x6000_80cc,
];
/// `RTC_ENTRY_ADDR_REG`, which `RTC_CNTL_STORE6_REG` is.
const WAKE_STUB: u32 = 0x6000_80c8;

/// Has the core run the wake stub that `esp_rom_set_rtc_wake_addr` left in RTC fast memory, if any,
/// before the app's `entry`, as the ROM calls it after a deep sleep. The stub was called with a
/// `call4`, and returns to `entry`.
pub(crate) fn call_wake_stub(core: &mut Core<Esp32s3>, soc: &Soc, entry: u32) {
    let stub = soc.word_kept(WAKE_STUB);
    if !RTC_FAST.contains(&stub) {
        return;
    }
    const CALL4: u32 = 1 << 30;
    const CALLINC: u32 = 0x3 << 16;
    core.set_a(4, entry & (CALL4 - 1) | CALL4);
    let ps = core.special(Sr::Ps);
    core.set_special(Sr::Ps, ps & !CALLINC | 1 << 16);
    core.set_pc(stub);
}

/// `UartDev.baut_rate` in the captured SRAM. ROM `Uart_Init` reads it for UART0.
const UARTDEV_BAUT_RATE: u32 = 0x3fce_f134;

/// Programs UART0 the way ROM `Uart_Init` did when the capture holds that baud and
/// no UART0 register. A capture that already names a UART0 register is left alone.
pub(crate) fn program_rom_uart(state: &[Value], soc: &mut Soc) {
    let captured = state.iter().any(|value| {
        matches!(value, Value::Register(addr, _) if (0x6000_0000..0x6000_0084).contains(addr))
    });
    if captured {
        return;
    }
    let Some(baud) = state.iter().find_map(|value| match *value {
        Value::Word(UARTDEV_BAUT_RATE, word) => Some(word),
        _ => None,
    }) else {
        return;
    };
    soc.uart.apply_rom_baud(0, baud);
}

/// A segment of the app image: `len` bytes at bus address `addr`, from flash offset `offset`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub addr: u32,
    pub offset: u32,
    pub len: u32,
}

impl Segment {
    /// Whether the cache maps it from flash rather than the bootloader copying it to RAM.
    pub fn mapped(&self) -> bool {
        flash::IROM.contains(&self.addr) || flash::DROM.contains(&self.addr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_names_the_entry_point_and_parses_whole() {
        let values: Vec<Value> = state().collect();
        let core = values
            .iter()
            .filter(|v| matches!(v, Value::Core(..)))
            .count();
        let registers = values
            .iter()
            .filter(|v| matches!(v, Value::Register(..)))
            .count();
        let words = values
            .iter()
            .filter(|v| matches!(v, Value::Word(..)))
            .count();
        assert_eq!((core, registers, words), (77, 612, 7234));
        assert!(values.contains(&Value::Core("a1", 0x3fce_b340)));
        assert!(values.contains(&Value::Register(0x600c_0060, 0x000a_8400)));
        assert!(values.contains(&Value::Word(UARTDEV_BAUT_RATE, 115200)));
        assert!(
            values.iter().all(|value| {
                !matches!(value, Value::Register(addr, _) if (0x6000_0000..0x6000_0084).contains(addr))
            }),
            "the capture names no UART0 register"
        );
    }
}
