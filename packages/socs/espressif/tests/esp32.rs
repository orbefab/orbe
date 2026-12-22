//! Stock Arduino sketches on the classic ESP32, from power-on through Espressif's ROM and the
//! bootloader arduino-cli built, on the ROMs of chip revisions 0 and 3.

mod classic;

use orbe_espressif::esp32::{Boot, Esp32, Halt, Tick};

use classic::ROMS;

#[test]
fn both_roms_load_and_run_to_the_first_register_nothing_keeps() {
    for rom in ROMS {
        let mut chip = Esp32::power_on(&Boot {
            rom: &rom.bytes(),
            flash: vec![0xff; 1 << 22].into(),
            nets: &[],
        })
        .unwrap();
        let halt = chip.run_until(Tick(480_000_000));
        let Some(Halt::Fault(_, fault)) = halt else {
            panic!("{halt:?}");
        };
        assert!(
            (0x4000_0000..0x4007_0000).contains(&fault.pc),
            "{fault} is in the ROM"
        );
    }
}
