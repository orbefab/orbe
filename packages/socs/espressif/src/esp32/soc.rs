//! What the cores' buses reach: the memories, and the registers by part of the chip.
//!
//! A register that no model keeps ends the run and names its part, so a sketch never runs on
//! past a wrong answer. An address that no memory and no register answers to does the same,
//! outside the four regions IDF closes at boot, where the access raises the exception the chip
//! raises (`esp_cpu_configure_region_protection`, IDF v5.5.5,
//! `components/esp_hw_support/port/esp32/cpu_region_protect.c`).

use orbe_xtensa::{Bus, Cause, Cycle, Exit, Unimplemented, Width};

use super::analog::{self, Analog};
use super::blocks::{self, Refused};
use super::dport::{self, Dport};
use super::flash::{self, Flash};
use super::kept::{self, Kept};
use super::memory::{self, Memory, Place};
use super::rom::Rom;
use super::rtc::{self, ResetCause, Rtc};
use super::sha::{self, Sha};
use super::timers::{self, Group};
use crate::s3::clock::{CpuClock, Source};
use crate::s3::{CoreId, FlashRefusal, Tick};

/// Why a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// It reached for something the model does not do.
    Refused(Refused),
    /// It reached for this address, where the chip has no memory and no register.
    NoAnswer(u32),
    /// It sent the flash a command the model does not run, or read the flash while a program or
    /// an erase was under way.
    Flash(FlashRefusal),
    /// It read this address in flash while its cache was off.
    CacheOff(u32),
    /// It read this address in a flash window, where its map has no page.
    Unmapped(u32),
    /// Its next instruction needs behavior the core does not model.
    Core(Unimplemented),
    /// It hit a data breakpoint at this address.
    Watchpoint(u32),
}

impl From<Refused> for Why {
    fn from(refused: Refused) -> Why {
        Why::Refused(refused)
    }
}

impl From<FlashRefusal> for Why {
    fn from(refusal: FlashRefusal) -> Why {
        Why::Flash(refusal)
    }
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::Refused(refused) => refused.fmt(f),
            Why::NoAnswer(address) => {
                write!(f, "no memory and no register answers at {address:#010x}")
            }
            Why::Flash(refusal) => write!(f, "the flash does not run this: {refusal:?}"),
            Why::CacheOff(address) => {
                write!(
                    f,
                    "flash read at {address:#010x} while the CPU's cache is off"
                )
            }
            Why::Unmapped(address) => {
                write!(f, "flash read at {address:#010x}, where no page is mapped")
            }
            Why::Core(missing) => missing.fmt(f),
            Why::Watchpoint(address) => write!(f, "a data breakpoint hit at {address:#010x}"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Soc {
    pub(crate) memory: Memory,
    pub(crate) clock: CpuClock,
    dport: Dport,
    pub(crate) flash: Flash,
    sha: Sha,
    pub(crate) rtc: Rtc,
    kept: Kept,
    analog: Analog,
    timers: [Group; 2],
    /// The cycle of the clock's last change.
    clock_since: Cycle,
    /// The latest tick a peripheral saw. A later access is never earlier.
    latest: Tick,
    /// The step just run may have changed what a core may do or what the other core sees. The
    /// scheduler takes it.
    pub(crate) steer: bool,
    /// The CPUs that step reset, the PRO CPU's first.
    pub(crate) core_resets: [bool; 2],
    /// The reset of the whole chip that step asked for.
    pub(crate) chip_reset: Option<ResetCause>,
    /// The run wants the cores to return before their next step.
    pub(crate) asks: bool,
    /// Why the step just run ended the run.
    pub(crate) fault: Option<Why>,
}

/// The step a core is in, as its bus sees it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Step {
    pub(crate) core: CoreId,
    /// The start of the step.
    pub(crate) start: Cycle,
    /// Whether the other core is parked, so a store it may see wakes it.
    pub(crate) other_sleeps: bool,
    /// The address of the RAM word the other core spins on while it is parked there.
    pub(crate) watched: Option<u32>,
}

impl Soc {
    /// The chip's parts at power-on.
    pub(crate) fn new(rom: Rom, flash: Flash) -> Soc {
        Soc {
            memory: Memory::new(rom),
            clock: CpuClock::new(RESET_CLOCK),
            dport: Dport::default(),
            flash,
            sha: Sha::default(),
            rtc: Rtc::new(Tick(0)),
            kept: Kept::new(),
            analog: Analog::default(),
            timers: [0, 1].map(|index| Group::new(index, Tick(0), RESET_CLOCK.apb())),
            clock_since: Cycle(0),
            latest: Tick(0),
            steer: false,
            core_resets: [false; 2],
            chip_reset: None,
            asks: false,
            fault: None,
        }
    }

    /// Resets what `cause` resets, from cycle `at` on. SRAM and the RTC domain keep what they
    /// hold through every reset but the RTC watchdog's last stage and power-on.
    pub(crate) fn reset(&mut self, cause: ResetCause, at: Cycle) {
        let now = self.stamp(at);
        self.clock.switch(at.max(self.clock_since), RESET_CLOCK);
        self.clock_since = at.max(self.clock_since);
        self.dport = Dport::default();
        self.flash.reset();
        self.sha = Sha::default();
        self.analog = Analog::default();
        self.timers = [0, 1].map(|index| Group::new(index, now, RESET_CLOCK.apb()));
        let rtc = cause == ResetCause::RtcWatchdogRtc;
        self.kept.reset(rtc);
        self.rtc.reset_core();
        if rtc {
            self.rtc = Rtc::new(now);
            self.memory.clear_rtc();
        }
        for id in [CoreId::Pro, CoreId::App] {
            self.rtc.note_reset(id, cause);
        }
    }

    /// The clock the registers select for the CPUs.
    fn source(&self) -> Result<Source, Refused> {
        let refused = |what| Err(Refused::Setting("the CPU clock", what));
        match (
            self.rtc.cpu_clock(),
            self.dport.cpu_period(),
            self.analog.pll(),
        ) {
            (0, ..) => {
                let divider = self.kept.read(kept::SYSCLK_CONF).expect("a kept register") & 0x3ff;
                Ok(Source::Xtal(divider + 1))
            }
            (1, ..) if !self.rtc.pll_powered() => refused("the PLL with its power off"),
            (1, 0, Some(320)) => Ok(Source::Pll(80)),
            (1, 1, Some(320)) => Ok(Source::Pll(160)),
            (1, 2, Some(480)) => Ok(Source::Pll(240)),
            (1, ..) => refused("a rate the PLL's setting does not give"),
            (2, ..) => refused("the 8 MHz oscillator"),
            _ => refused("the audio PLL"),
        }
    }

    /// Follows a store that may have changed the CPU clock, from the store's cycle on.
    fn reclock(&mut self, cycle: Cycle, now: Tick) -> Result<(), Why> {
        let source = self.source()?;
        if source == self.clock.source {
            return Ok(());
        }
        let since = cycle.max(self.clock_since);
        if source.apb() != self.clock.source.apb() {
            for group in &mut self.timers {
                group.reclock(now, source.apb());
            }
        }
        self.clock.switch(since, source);
        self.clock_since = since;
        self.steer = true;
        self.asks = true;
        Ok(())
    }

    /// The first tick at which a watchdog resets the chip, if nothing feeds it.
    pub(crate) fn resets_at(&self) -> Option<(Tick, ResetCause)> {
        let timers = self.timers.iter().filter_map(Group::resets_at);
        timers.chain(self.rtc.resets_at()).min_by_key(|&(at, _)| at)
    }

    /// Whether something holds `id`.
    pub(crate) fn held(&self, id: CoreId) -> bool {
        self.rtc.stalled(id) || (id == CoreId::App && !self.dport.app.runs())
    }

    /// The tick of core cycle `cycle`. A core may stand a few cycles before the other's store
    /// that changed the clock, which is the change's tick.
    pub(crate) fn time(&self, cycle: Cycle) -> Tick {
        self.clock.tick(cycle.max(self.clock_since))
    }

    /// [`Soc::time`] for a peripheral, never before the latest one given.
    fn tick(&self, cycle: Cycle) -> Tick {
        self.time(cycle).max(self.latest)
    }

    /// [`Soc::tick`] for an access that later ones may not come before.
    fn stamp(&mut self, cycle: Cycle) -> Tick {
        self.latest = self.tick(cycle);
        self.latest
    }

    /// Brings what counts by itself to core cycle `cycle`.
    fn settle(&mut self, cycle: Cycle) {
        let now = self.tick(cycle);
        for group in &mut self.timers {
            group.settle(now);
        }
        self.rtc.settle(now);
    }

    /// The first core cycle at which an interrupt line may move by itself.
    fn next_event(&self) -> Option<Cycle> {
        let timers = self.timers.iter().filter_map(Group::next_event);
        let first = timers.chain(self.rtc.next_event()).min()?;
        Some(self.clock.cycle_after(first))
    }

    fn stop(&mut self, why: impl Into<Why>) -> Exit {
        self.fault = Some(why.into());
        Exit::Stop
    }

    /// An access where nothing answers.
    fn absent(&mut self, addr: u32, cause: Cause) -> Exit {
        match addr >> 29 {
            _ if flash::PSRAM.contains(&addr) => self.stop(flash::NO_PSRAM),
            1..=3 => self.stop(Why::NoAnswer(addr)),
            _ => Exit::Fault(cause),
        }
    }

    /// The place in memory `addr` names for `core`. Only the PRO CPU is on the bus of RTC fast
    /// memory.
    fn place(&mut self, core: CoreId, addr: u32) -> Result<Option<Place>, Exit> {
        let place = memory::place(addr);
        if core == CoreId::App && matches!(place, Some(Place::RtcFast(_))) {
            let what = "a use of RTC fast memory";
            return Err(self.stop(Refused::Setting("the APP CPU", what)));
        }
        Ok(place)
    }

    /// The word at `addr` in a flash window, as `core` reads it.
    fn flash_word(&mut self, core: CoreId, cycle: Cycle, addr: u32) -> Result<u32, Exit> {
        if !self.dport.reads_flash(core, addr) {
            return Err(self.stop(Why::CacheOff(addr)));
        }
        if self.flash.is_busy(self.tick(cycle)) {
            return Err(self.stop(FlashRefusal::Busy(None)));
        }
        match self.flash.word(core, addr) {
            Some(word) => Ok(word),
            None => Err(self.stop(Why::Unmapped(addr))),
        }
    }

    fn fetch(&mut self, core: CoreId, cycle: Cycle, addr: u32) -> Result<u32, Exit> {
        if let Some(place) = self.place(core, addr)?
            && let Some(word) = self.memory.fetch(place)
        {
            return Ok(word);
        }
        if memory::ROM.contains(&addr) {
            return Ok(self.memory.rom(addr, Width::Word).expect("a ROM word"));
        }
        if flash::CODE.contains(&addr) {
            return self.flash_word(core, cycle, addr);
        }
        Err(self.absent(addr, Cause::InstFetchProhibited))
    }

    fn load(&mut self, core: CoreId, cycle: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
        if let Some(place) = self.place(core, addr)? {
            return Ok(self.memory.read(place, width));
        }
        if let Some(value) = self.memory.rom(addr, width) {
            return Ok(value);
        }
        if flash::DATA.contains(&addr) || flash::CODE.contains(&addr) {
            let word = self.flash_word(core, cycle, addr & !3)?;
            return Ok(part(word, addr, width));
        }
        let Some(register) = blocks::register(addr) else {
            return Err(self.absent(addr, Cause::LoadProhibited));
        };
        let now = self.stamp(cycle);
        match self.read_register(now, register & !3) {
            Ok(word) => Ok(part(word, register, width)),
            Err(refused) => Err(self.stop(refused)),
        }
    }

    fn store(
        &mut self,
        step: &Step,
        cycle: Cycle,
        addr: u32,
        width: Width,
        value: u32,
    ) -> Result<(), Exit> {
        if let Some(place) = self.place(step.core, addr)? {
            self.memory.write(place, width, value);
            return Ok(());
        }
        let Some(register) = blocks::register(addr) else {
            return Err(self.absent(addr, Cause::StoreProhibited));
        };
        if width != Width::Word {
            let refused = Refused::Setting("a register", "a store of less than a word");
            return Err(self.stop(refused));
        }
        let now = self.stamp(cycle);
        let guards = has_watchdog(register);
        let before = guards.then(|| self.resets_at()).flatten();
        let mut stored = self.write_register(step, now, register, value);
        if CLOCKS.contains(&register) {
            stored = stored.and_then(|()| self.reclock(cycle, now));
        }
        if let Err(why) = stored {
            return Err(self.stop(why));
        }
        // The run goes to the next watchdog reset, so it returns to look for an earlier one.
        if guards && let Some((at, _)) = self.resets_at() {
            self.asks |= before.is_none_or(|(was, _)| at < was);
        }
        self.steer |= step.other_sleeps && !quiet(register);
        Ok(())
    }

    /// The register at `addr`, a multiple of 4.
    fn read_register(&mut self, now: Tick, addr: u32) -> Result<u32, Refused> {
        let offset = addr & 0xfff;
        match addr & !0xfff {
            _ if flash::TABLES.contains(&addr) => Some(self.flash.read_map(addr)),
            dport::BASE => self.dport.read(offset),
            sha::BASE if self.dport.sha_runs() => self.sha.read(offset),
            sha::BASE => return Err(SHA_OFF),
            flash::SPI1 => self.flash.read_spi1(offset),
            flash::SPI0 => self.flash.read_spi0(offset),
            rtc::BASE if offset < 0x400 => self.rtc.read(now, offset),
            analog::BASE => self.analog.read(offset),
            block if timers::BASES.contains(&block) => {
                let group = self.group(block)?;
                self.timers[group].read(now, offset)
            }
            _ => None,
        }
        .or_else(|| self.kept.read(addr))
        .ok_or_else(|| blocks::unkept(addr))
    }

    /// A store to the register at `addr`, a multiple of 4.
    fn write_register(
        &mut self,
        _step: &Step,
        now: Tick,
        addr: u32,
        value: u32,
    ) -> Result<(), Why> {
        let offset = addr & 0xfff;
        let refused = |refused| Err(Why::Refused(refused));
        match addr & !0xfff {
            _ if flash::TABLES.contains(&addr) => {
                self.flash.write_map(addr, value);
                self.memory.code.moved();
                Some(Ok(()))
            }
            dport::BASE => self.write_dport(now, offset, value),
            sha::BASE if self.dport.sha_runs() => self.sha.write(offset, value).map(Ok),
            sha::BASE => return refused(SHA_OFF),
            flash::SPI1 => self.write_spi1(now, offset, value),
            flash::SPI0 => self
                .flash
                .write_spi0(offset, value)
                .map(|ran| ran.map_err(Why::Flash)),
            rtc::BASE if offset < 0x400 => self.write_rtc(now, offset, value),
            analog::BASE => told(self.analog.write(offset, value)),
            block if timers::BASES.contains(&block) => {
                let group = self.group(block)?;
                told(self.timers[group].write(now, offset, value))
            }
            _ => None,
        }
        .or_else(|| told(self.kept.write(addr, value)))
        .unwrap_or_else(|| refused(blocks::unkept(addr)))
    }

    fn write_spi1(&mut self, now: Tick, offset: u32, value: u32) -> Option<Result<(), Why>> {
        Some(match self.flash.write_spi1(now, offset, value)? {
            Ok(changed) => {
                if changed {
                    self.memory.code.moved();
                }
                Ok(())
            }
            Err(refusal) => Err(refusal.into()),
        })
    }

    /// The timer group at `base`, while it has its clock and is out of reset.
    fn group(&self, base: u32) -> Result<usize, Refused> {
        let group = usize::from(base == timers::BASES[1]);
        if self.dport.runs(TIMER_GROUPS[group]) {
            Ok(group)
        } else {
            Err(Refused::Setting(blocks::part(base), OFF))
        }
    }

    /// Resets the peripherals whose reset bit is set, and refuses to stop a timer that counts.
    fn follow_resets(&mut self, now: Tick) -> Result<(), Refused> {
        for (index, bit) in TIMER_GROUPS.into_iter().enumerate() {
            if self.dport.in_reset() & 1 << bit != 0 {
                self.timers[index] = Group::new(index, now, self.clock.source.apb());
                self.timers[index].hold(now);
            } else if !self.dport.runs(bit) && self.timers[index].counts() {
                let what = "a timer that counts with the group's clock off";
                return Err(Refused::Setting(blocks::part(timers::BASES[index]), what));
            }
        }
        Ok(())
    }

    fn write_dport(&mut self, now: Tick, offset: u32, value: u32) -> Option<Result<(), Why>> {
        let steer = self.dport.write(offset, value)?;
        if let Err(refused) = self.follow_resets(now) {
            return Some(Err(refused.into()));
        }
        if self.dport.sha_reset() {
            self.sha = Sha::default();
        }
        Some(steer.map_err(Why::Refused).map(|steer| {
            self.steer |= steer.hold || steer.reset;
            if steer.reset {
                self.core_resets[CoreId::App as usize] = true;
                self.rtc.note_reset(CoreId::App, ResetCause::AppCpu);
            }
        }))
    }

    fn write_rtc(&mut self, now: Tick, offset: u32, value: u32) -> Option<Result<(), Why>> {
        let steer = self.rtc.write(now, offset, value)?;
        if matches!(steer, Ok(steer) if steer.sleep) {
            let deep = self.kept.read(kept::DIG_PWC).expect("a kept register") >> 31 != 0;
            let what = if deep {
                "a deep sleep"
            } else {
                "a light sleep"
            };
            return Some(Err(Refused::Setting("the RTC controller", what).into()));
        }
        Some(steer.map_err(Why::Refused).map(|steer| {
            self.steer |= steer.hold;
            for id in [CoreId::Pro, CoreId::App] {
                if steer.cpu[id as usize] {
                    self.steer = true;
                    self.core_resets[id as usize] = true;
                    self.rtc.note_reset(id, ResetCause::SoftwareCpu);
                }
            }
            if steer.system {
                self.chip_reset = Some(ResetCause::Software);
                self.asks = true;
            }
        }))
    }
}

/// The clock at every reset, the crystal's.
const RESET_CLOCK: Source = Source::Xtal(1);

/// The registers a CPU clock depends on: `DPORT_CPU_PER_CONF_REG`, `RTC_CNTL_OPTIONS0_REG`,
/// `RTC_CNTL_CLK_CONF_REG`, the analog bus's command and `SYSCON_SYSCLK_CONF_REG`.
const CLOCKS: [u32; 5] = [
    dport::BASE + 0x3c,
    rtc::BASE,
    rtc::BASE + 0x70,
    analog::BASE + 0x10,
    kept::SYSCLK_CONF,
];

/// Each timer group's bit in `DPORT_PERIP_CLK_EN_REG`.
const TIMER_GROUPS: [u32; 2] = [13, 15];

const OFF: &str = "a use with its clock off or in reset";
const SHA_OFF: Refused = Refused::Setting("the SHA accelerator", OFF);

fn told(kept: Option<Result<(), Refused>>) -> Option<Result<(), Why>> {
    kept.map(|kept| kept.map_err(Why::Refused))
}

/// The bytes of `word` that a load of `width` at `addr` reads.
fn part(word: u32, addr: u32, width: Width) -> u32 {
    let value = word >> (8 * (addr & 3));
    match width {
        Width::Byte => value & 0xff,
        Width::Half => value & 0xffff,
        Width::Word => value,
    }
}

/// Whether a store to this register moves no interrupt line, starts nothing and changes nothing
/// the other core reads, so it wakes no parked core.
fn quiet(register: u32) -> bool {
    match register & !0xfff {
        sha::BASE => true,
        block if timers::BASES.contains(&block) => timers::quiet(register & 0xfff),
        _ => false,
    }
}

/// Whether a store to this register may bring a watchdog's reset nearer.
fn has_watchdog(register: u32) -> bool {
    let block = register & !0xfff;
    matches!(block, rtc::BASE | dport::BASE) || timers::BASES.contains(&block)
}

/// What one core sees of the chip.
pub(crate) struct CoreBus<'a> {
    soc: &'a mut Soc,
    step: Step,
}

impl<'a> CoreBus<'a> {
    pub(crate) fn new(soc: &'a mut Soc, step: Step) -> Self {
        CoreBus { soc, step }
    }

    /// The start of the slice's last step.
    pub(crate) fn start(&self) -> Cycle {
        self.step.start
    }

    fn watches(&self, addr: u32) -> bool {
        let watched = self.step.watched.and_then(memory::place);
        watched.is_some() && memory::place(addr & !3) == watched
    }
}

impl Bus for CoreBus<'_> {
    fn instruction_bus(&self, addr: u32) -> bool {
        memory::on_instruction_bus(addr)
    }

    fn fetch(&mut self, now: Cycle, addr: u32) -> Result<u32, Exit> {
        self.soc.fetch(self.step.core, now, addr)
    }

    fn load(&mut self, now: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
        self.soc.load(self.step.core, now, addr, width)
    }

    /// A store to the word the other core spins on, or one that moves the code version, wakes
    /// that core, which would read the word or fetch its next op after this step.
    fn store(&mut self, now: Cycle, addr: u32, width: Width, value: u32) -> Result<(), Exit> {
        if self.step.watched.is_none() {
            return self.soc.store(&self.step, now, addr, width, value);
        }
        let version = self.soc.memory.code.version();
        let stored = self.soc.store(&self.step, now, addr, width, value);
        if self.watches(addr) || self.soc.memory.code.version() != version {
            self.soc.steer = true;
        }
        stored
    }

    fn interrupts(&mut self, now: Cycle) -> u32 {
        self.step.start = now;
        self.soc.settle(now);
        0
    }

    fn begin_step(&mut self, now: Cycle) {
        self.step.start = now;
    }

    fn access_moves_lines(&self, addr: u32) -> bool {
        blocks::register(addr).is_some_and(|register| !quiet(register)) || self.watches(addr)
    }

    fn load_moves_lines(&self, _addr: u32) -> bool {
        false
    }

    fn next_event(&mut self, _now: Cycle) -> Option<Cycle> {
        self.soc.next_event()
    }

    fn yields(&self) -> bool {
        self.soc.steer || self.soc.asks
    }

    fn code_version(&self) -> Option<u64> {
        Some(self.soc.memory.code.version())
    }

    fn ram_word(&self, addr: u32) -> Option<u32> {
        match memory::place(addr) {
            Some(place @ Place::Sram(_)) => Some(self.soc.memory.read(place, Width::Word)),
            _ => None,
        }
    }
}
