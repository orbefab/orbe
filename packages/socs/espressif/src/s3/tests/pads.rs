//! A pad's input and its interrupt: the edge `GPIO_PINn` names latches into `GPIO_STATUS`, and
//! source 16 rises while an enabled pad's interrupt is pending.

use super::*;

const INTERRUPT_CORE0: u32 = 0x600c_2000;
/// `INTERRUPT_CORE0_INTR_STATUS_0_REG`, sources 0 to 31.
const SOURCES_0: u32 = INTERRUPT_CORE0 + 0x18c;
const GPIO_SOURCE: u32 = 1 << 16;
const PIN4: u32 = GPIO + 0x74 + 4 * 4;
const FALL: u32 = 2 << 7;
const INT_ENA: u32 = 1 << 13;

fn load(chip: &mut Esp32s3, address: u32) -> u32 {
    chip.soc.bus().load(Cycle(0), address, Width::Word).unwrap()
}

#[test]
fn a_falling_pad_input_sets_status_and_raises_source_16() {
    let mut chip = Program::new(&[]).raw(&LOOP).chip_on(&[4]);
    chip.soc
        .gpio
        .write_io_mux(0x4 + 4 * 4, 1 << 12 | 1 << 9)
        .unwrap();
    chip.input(Tick(0), [(4, true)]);
    chip.soc.gpio.write(PIN4 - GPIO, FALL | INT_ENA).unwrap();
    assert_eq!(load(&mut chip, SOURCES_0) & GPIO_SOURCE, 0);
    chip.input(Tick(0), [(4, true)]);
    assert_eq!(load(&mut chip, GPIO + 0x44), 0, "no edge");
    chip.input(Tick(0), [(4, false)]);
    assert_eq!(load(&mut chip, GPIO + 0x44), GPIO4);
    assert_eq!(load(&mut chip, GPIO + 0x5c), GPIO4);
    assert_eq!(load(&mut chip, SOURCES_0) & GPIO_SOURCE, GPIO_SOURCE);
    chip.soc
        .bus()
        .store(Cycle(0), GPIO + 0x4c, Width::Word, GPIO4)
        .unwrap();
    assert_eq!(load(&mut chip, GPIO + 0x44), 0);
    assert_eq!(load(&mut chip, SOURCES_0) & GPIO_SOURCE, 0);
}

const GPIO4: u32 = 1 << 4;

/// A store that sets any bit of `GPIO_PINn`'s `INT_ENA` above bit 0, the NMI enable among them,
/// ends the run with that setting's name and writes nothing.
#[test]
fn an_nmi_enable_is_refused_by_name() {
    for bit in 1..5 {
        let program = store_after_two_loads(PIN4, 1 << (13 + bit), 0);
        let mut chip = program.chip();
        assert_eq!(
            chip.run_until(c(1000)),
            Some(Halt::Fault(
                c(2),
                Fault::Refused(
                    Refused::Register("GPIO", "pin_int_ena"),
                    pro(program.entry() + 6)
                )
            )),
            "INT_ENA bit {bit}"
        );
        assert_eq!(chip.soc.gpio.read(PIN4 - GPIO), Some(0), "writes nothing");
    }
    let mut chip = store_after_two_loads(PIN4, INT_ENA, 0).chip();
    assert_eq!(chip.run_until(c(1000)), None, "INT_ENA bit 0");
}

/// `gpio_wakeup_enable` sets `INT_TYPE` (low/high level) and `WAKEUP_ENABLE` (bit 10) on
/// `GPIO_PINn_REG` (TRM v1.8, Register 6.18, p. 507) and, for RTC GPIOs 0..=21, on
/// `RTC_GPIO_PINn_REG` (TRM v1.8, Register 6.51, p. 520). Neither refuses nor warns as unmodeled.
#[test]
fn gpio_wakeup_enable_configures_digital_and_rtc_pin_registers_without_refusal_or_unmodeled_warning()
 {
    let pin7 = GPIO + 0x74 + 4 * 7;
    let rtc_pin7 = RTC_CNTL + 0x428 + 4 * 7;
    let pin38 = GPIO + 0x74 + 4 * 38;
    let low_wake = 4 << 7 | 1 << 10;
    let high_wake = 5 << 7 | 1 << 10;
    let mut program = Program::new(&[pin7, low_wake, rtc_pin7, low_wake, pin38, high_wake]);
    for &(a, v) in &[(0, 1), (2, 3), (4, 5)] {
        program.l32r(2, a).l32r(3, v).rri8(6, 3, 2, 0);
    }
    program.raw(&LOOP);
    let mut chip = program.chip();
    assert_eq!(chip.run_until(c(200)), None);
    assert_eq!(chip.unmodeled().count(), 0);
    assert_eq!(chip.soc.gpio.read(pin7 - GPIO), Some(low_wake));
    assert_eq!(chip.soc.gpio.read_rtc(rtc_pin7 - RTC_CNTL), Some(low_wake));
    assert_eq!(chip.soc.gpio.read(pin38 - GPIO), Some(high_wake));
}

#[test]
fn a_reserved_interrupt_type_is_refused_by_name() {
    for (value, setting) in [(6 << 7, "pin_int_type"), (7 << 7, "pin_int_type")] {
        let program = store_after_two_loads(PIN4, value, 0);
        let mut chip = program.chip();
        assert_eq!(
            chip.run_until(c(1000)),
            Some(Halt::Fault(
                c(2),
                Fault::Refused(Refused::Register("GPIO", setting), pro(program.entry() + 6))
            )),
            "{value:#x}"
        );
        assert_eq!(chip.soc.gpio.read(PIN4 - GPIO), Some(0), "writes nothing");
    }
    let mut chip = store_after_two_loads(PIN4, 5 << 7 | 1 << 2, 0).chip();
    assert_eq!(chip.run_until(c(1000)), None, "level high, open drain");
}
