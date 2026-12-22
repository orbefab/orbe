//! Stock Arduino sketches on the classic ESP32, from power-on through Espressif's ROM and the
//! bootloader arduino-cli built, on the ROMs of chip revisions 0 and 3.

mod classic;

use orbe_espressif::esp32::{Boot, Esp32, TICK_HZ, Tick};

use classic::ROMS;

#[test]
fn an_empty_flash_loops_as_a_real_board_does() {
    // The ROMs say this for a flash of `0xff`, and leave the restart to the two watchdogs that
    // guard the boot. Revision 3 says it again and again until then.
    for (rom, says) in ROMS.iter().zip([
        "flash read err, 1000\r\nets_main.c 371 \r\n",
        "invalid header: 0xffffffff\r\ninvalid header: 0xffffffff\r\n",
    ]) {
        let mut chip = Esp32::power_on(&Boot {
            revision: rom.revision,
            rom: &rom.bytes(),
            flash: vec![0xff; 1 << 22].into(),
            nets: &[],
        })
        .unwrap();
        assert_eq!(chip.run_until(Tick(TICK_HZ)), None, "{}", rom.name);
        let sent = chip.take_sent(0).into_iter().map(|(_, byte)| byte);
        let text = String::from_utf8(sent.collect()).unwrap();
        let starts: Vec<&str> = text.split("\r\nrst:").skip(1).collect();
        let causes = [
            "0x1 (POWERON_RESET)",
            "0x7 (TG0WDT_SYS_RESET)",
            "0x10 (RTCWDT_RTC_RESET)",
        ];
        assert_eq!(starts.len(), causes.len(), "{text}");
        for (start, cause) in starts.iter().zip(causes) {
            let boot = format!("{cause},boot:0x13 (SPI_FAST_FLASH_BOOT)\r\n{says}");
            assert!(start.starts_with(&boot), "{start}");
        }
    }
}
