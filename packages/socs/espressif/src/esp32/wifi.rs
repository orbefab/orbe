//! The Wi-Fi radio of the classic ESP32: which words it keeps, and where its MAC differs from the
//! ESP32-S3's, whose model in [`wifi`] runs both.
//!
//! The two MACs are one design. The same driver runs them, and most of the words it touches have
//! the same meaning, at the same offset or a moved one. [`SHARED`] gives each of those words the
//! address the S3's model knows it by, so what the model does with a frame, the key table and the
//! receive list is written once. [`OWN`] holds the words the driver and the PHY of a stock
//! Arduino-ESP32 3.3.12 station touch in a scan, a join and an idle link that the model gives no
//! meaning. Each reads the word last written, 0 before the first write. No one has read what they
//! hold at power-up on a chip.
//!
//! IDF documents none of them. The moved addresses are esp32-open-mac's: `hardware.c` of its
//! `esp32-open-mac`, `svd/patches/esp32-wifi.yaml` of its `esp-pacs`, and `ll.rs` of its
//! `esp-wifi-hal`. The words at the S3's offset that those do not name behave as the S3's in what
//! the driver does with them, which is a guess.
//!
//! What differs beside the addresses:
//! - The events ([`Layout::event_rx`]). A frame received sets bits 2, 5 and 20, which
//!   `esp-wifi-hal` reads as one, and the driver enables bit 5 of them alone. A frame that is sent
//!   sets bit 7 as on the S3, and a missing ACK is outcome 5 of the queue's status word, as
//!   `esp-wifi-hal` reads it. The driver also enables the events of a channel that is never free
//!   (bit 19) and of a collision (bit 8), which the model never raises.
//! - `rx_ctrl` has 7 words, `wifi_pkt_rx_ctrl_t` of IDF v5.5.5,
//!   `components/esp_wifi/include/local/esp_wifi_types_native.h`, and its RSSI is 96 above the dBm
//!   ([`RSSI_AT_0_DBM`]).
//! - The peak detector's status reads 0 once it is done ([`PEAK_DETECTOR`]).
//! - The MAC has no hardware TXOP and no TBTT interrupt that the driver uses. It counts its own
//!   beacons with a software timer.
//! - The driver never sets bit 27 of a key entry's second word ([`Layout::key_id_flag`]).

use crate::s3::Tick;
use crate::s3::wifi::{Layout, Radio, RxCtrl};

/// `DPORT_CORE_RST_EN_REG`, by its offset in DPORT, and its bit `DPORT_MAC_RST`. IDF v5.5.5,
/// `components/soc/esp32/register/soc/dport_reg.h`.
pub(crate) const CORE_RST_EN: u32 = 0x3ff0_00d0;
pub(crate) const MAC_RST: u32 = 1 << 2;
/// `RTC_CNTL_ANA_CONF_REG`, `RTC_CNTL_DIG_PWC_REG` and `RTC_CNTL_DIG_ISO_REG`, whose bits for the
/// radio are the S3's. IDF v5.5.5, `components/soc/esp32/register/soc/rtc_cntl_reg.h`.
pub(crate) const ANA_CONF: u32 = 0x3ff4_8030;
pub(crate) const DIG_PWC: u32 = super::kept::DIG_PWC;
pub(crate) const DIG_ISO: u32 = 0x3ff4_8088;
/// The bits of `RTC_CNTL_ANA_CONF_REG` the radio's code sets, 27 to 31, and
/// `RTC_CNTL_PLLA_FORCE_PD`, which stands at reset and keeps the audio PLL off.
const ANA_CONF_BITS: u32 = RF_ON | 1 << 29 | 1 << 23;
/// The bits that power the RF.
pub(crate) const RF_ON: u32 = 0b11 << 30 | 0b11 << 27;

/// The part of the chip a refusal names.
pub(crate) const PART: &str = "the Wi-Fi radio";

/// A frame of 0 dBm in `rx_ctrl`'s RSSI. `RSSI_OFFSET` in `borrowed_buffer.rs` of `esp-wifi-hal`,
/// which measured it on an ESP32.
const RSSI_AT_0_DBM: i8 = 96;

/// The peak detector's word. The PHY starts a run in it and polls until bits 24 to 31 read 0,
/// where the S3's reads them 1. When they do on a chip is not measured, so a run is done at once.
const PEAK_DETECTOR: u32 = 0x3ff4_e050;
const PEAK_DETECTOR_STATUS: u32 = 0xff << 24;
/// An FE word whose bit 1 the PHY sets, and then polls until bit 31 reads 1. A run is done at
/// once, a guess.
const FE_RUN: u32 = 0x3ff4_607c;
const FE_RUN_START: u32 = 1 << 1;
const FE_RUN_DONE: u32 = 1 << 31;

/// The words with no meaning in the model, sorted.
const OWN: [u32; 209] = [
    // `DPORT_WIFI_BB_CFG_REG`
    0x3ff0_0024,
    // FE2
    0x3ff4_5034,
    0x3ff4_5038,
    0x3ff4_503c,
    0x3ff4_5040,
    0x3ff4_5044,
    0x3ff4_5048,
    0x3ff4_504c,
    0x3ff4_5050,
    0x3ff4_5054,
    0x3ff4_5058,
    0x3ff4_505c,
    0x3ff4_5060,
    0x3ff4_5064,
    0x3ff4_5068,
    0x3ff4_506c,
    0x3ff4_5070,
    0x3ff4_5074,
    0x3ff4_5078,
    0x3ff4_50a8,
    0x3ff4_50c4,
    0x3ff4_50c8,
    0x3ff4_50d0,
    0x3ff4_50d8,
    0x3ff4_50dc,
    0x3ff4_5114,
    // FE
    0x3ff4_6000,
    0x3ff4_6004,
    0x3ff4_6008,
    0x3ff4_600c,
    0x3ff4_6010,
    0x3ff4_6030,
    0x3ff4_6034,
    0x3ff4_6038,
    0x3ff4_603c,
    0x3ff4_6040,
    0x3ff4_6044,
    0x3ff4_604c,
    0x3ff4_6060,
    0x3ff4_607c,
    0x3ff4_6080,
    0x3ff4_6084,
    0x3ff4_6088,
    0x3ff4_608c,
    0x3ff4_6094,
    0x3ff4_609c,
    0x3ff4_60a0,
    0x3ff4_60a8,
    0x3ff4_60ac,
    0x3ff4_60b8,
    0x3ff4_60bc,
    0x3ff4_60c0,
    0x3ff4_60dc,
    0x3ff4_60e0,
    0x3ff4_60e4,
    0x3ff4_60f8,
    // the temperature sensor, `SENS_SAR_SLAVE_ADDR3_REG` and `SENS_SAR_TSENS_CTRL_REG`
    0x3ff4_8844,
    0x3ff4_884c,
    // the analog I2C master, past the words `analog` keeps
    0x3ff4_e050,
    0x3ff4_e05c,
    0x3ff4_e060,
    0x3ff4_e080,
    0x3ff4_e084,
    0x3ff4_e088,
    0x3ff4_e08c,
    0x3ff4_e090,
    0x3ff4_e094,
    0x3ff4_e098,
    0x3ff4_e09c,
    0x3ff4_e0c0,
    0x3ff4_e0c8,
    0x3ff4_e0d0,
    0x3ff4_e0d4,
    0x3ff4_e0d8,
    0x3ff4_e0dc,
    0x3ff4_e0e0,
    0x3ff4_e0e4,
    0x3ff4_e0e8,
    0x3ff4_e0ec,
    0x3ff4_e100,
    0x3ff4_e104,
    0x3ff4_e118,
    0x3ff4_e11c,
    0x3ff4_e120,
    0x3ff4_e128,
    0x3ff4_e12c,
    0x3ff4_e130,
    0x3ff4_e134,
    0x3ff4_e138,
    0x3ff4_e148,
    0x3ff4_e164,
    0x3ff4_e168,
    // BT
    0x3ff5_103c,
    // the range below NRX that IDF names no block for, and NRX
    0x3ff5_c004,
    0x3ff5_c018,
    0x3ff5_c01c,
    0x3ff5_c024,
    0x3ff5_c028,
    0x3ff5_c02c,
    0x3ff5_c030,
    0x3ff5_c038,
    0x3ff5_c044,
    0x3ff5_c050,
    0x3ff5_c07c,
    0x3ff5_c080,
    0x3ff5_c088,
    0x3ff5_c094,
    0x3ff5_c0a0,
    0x3ff5_c0a4,
    0x3ff5_c0b8,
    0x3ff5_c0c4,
    0x3ff5_c0d0,
    0x3ff5_c0f0,
    0x3ff5_c0f8,
    0x3ff5_c104,
    0x3ff5_c11c,
    0x3ff5_c120,
    0x3ff5_c124,
    0x3ff5_c400,
    0x3ff5_c450,
    0x3ff5_c804,
    0x3ff5_c85c,
    0x3ff5_c860,
    0x3ff5_c87c,
    0x3ff5_cc04,
    0x3ff5_cc08,
    0x3ff5_cc0c,
    0x3ff5_cc48,
    0x3ff5_ccb8,
    0x3ff5_ccd8,
    0x3ff5_ccdc,
    0x3ff5_cce4,
    0x3ff5_cd04,
    0x3ff5_cd08,
    // BB
    0x3ff5_d000,
    0x3ff5_d008,
    0x3ff5_d014,
    0x3ff5_d018,
    0x3ff5_d01c,
    0x3ff5_d020,
    0x3ff5_d030,
    0x3ff5_d03c,
    0x3ff5_d040,
    0x3ff5_d044,
    0x3ff5_d050,
    // the range below the MAC that IDF names no block for
    0x3ff7_10d0,
    0x3ff7_1300,
    // the MAC
    0x3ff7_3034,
    0x3ff7_3074,
    0x3ff7_3080,
    0x3ff7_3098,
    0x3ff7_309c,
    0x3ff7_30d8,
    0x3ff7_30dc,
    0x3ff7_30e0,
    0x3ff7_30e4,
    0x3ff7_30f8,
    0x3ff7_30fc,
    0x3ff7_3100,
    0x3ff7_3104,
    0x3ff7_310c,
    0x3ff7_3114,
    0x3ff7_3118,
    0x3ff7_311c,
    0x3ff7_3120,
    0x3ff7_3124,
    0x3ff7_3148,
    0x3ff7_314c,
    0x3ff7_3158,
    0x3ff7_3164,
    0x3ff7_3284,
    0x3ff7_3288,
    0x3ff7_32f4,
    0x3ff7_32fc,
    0x3ff7_3400,
    0x3ff7_3404,
    0x3ff7_3408,
    0x3ff7_340c,
    0x3ff7_3410,
    0x3ff7_3414,
    0x3ff7_3418,
    0x3ff7_341c,
    0x3ff7_3c00,
    0x3ff7_3c1c,
    0x3ff7_3c20,
    0x3ff7_3c24,
    0x3ff7_3c54,
    0x3ff7_3c5c,
    0x3ff7_3c6c,
    0x3ff7_3c74,
    0x3ff7_3c78,
    0x3ff7_3c88,
    0x3ff7_3cac,
    0x3ff7_3cb8,
    0x3ff7_3d1c,
    0x3ff7_3d30,
    0x3ff7_3d38,
    0x3ff7_3d40,
    0x3ff7_3d78,
    0x3ff7_40b8,
    0x3ff7_40f4,
    0x3ff7_4130,
    0x3ff7_416c,
    0x3ff7_41a8,
    0x3ff7_41e4,
    0x3ff7_4220,
    0x3ff7_425c,
    0x3ff7_4268,
    0x3ff7_5020,
];

/// The words whose meaning is one of the S3's, each with the S3's address. Both columns are sorted.
const SHARED: [(u32, u32); 52] = [
    // FE: the power detector and the IQ estimate
    (0x3ff4_6048, 0x6000_6048),
    (0x3ff4_6144, 0x6000_6144),
    (0x3ff4_6174, 0x6000_6174),
    // the analog I2C master: the TX DC comparator and the RF PLL
    (0x3ff4_e04c, 0x6000_e04c),
    (0x3ff4_e054, 0x6000_e054),
    (0x3ff4_e0c4, 0x6000_e0c4),
    // the MAC: the address filters
    (0x3ff7_3000, 0x6003_3000),
    (0x3ff7_3004, 0x6003_3004),
    (0x3ff7_3008, 0x6003_3008),
    (0x3ff7_300c, 0x6003_300c),
    (0x3ff7_3020, 0x6003_3020),
    (0x3ff7_3024, 0x6003_3024),
    (0x3ff7_3028, 0x6003_3028),
    (0x3ff7_302c, 0x6003_302c),
    (0x3ff7_3040, 0x6003_3040),
    (0x3ff7_3044, 0x6003_3044),
    (0x3ff7_3048, 0x6003_3048),
    (0x3ff7_304c, 0x6003_304c),
    (0x3ff7_3060, 0x6003_3060),
    (0x3ff7_3064, 0x6003_3064),
    (0x3ff7_3068, 0x6003_3068),
    (0x3ff7_306c, 0x6003_306c),
    // the receive list
    (0x3ff7_3084, 0x6003_3084),
    (0x3ff7_3088, 0x6003_3088),
    (0x3ff7_308c, 0x6003_308c),
    (0x3ff7_3090, 0x6003_3090),
    // the crypto control words
    (0x3ff7_3800, 0x6003_3800),
    (0x3ff7_3804, 0x6003_3804),
    (0x3ff7_3808, 0x6003_3808),
    (0x3ff7_380c, 0x6003_380c),
    (0x3ff7_3810, 0x6003_3810),
    (0x3ff7_3814, 0x6003_3814),
    (0x3ff7_3840, 0x6003_3840),
    // the events, and the queues that are done
    (0x3ff7_3c40, 0x6003_3c34),
    (0x3ff7_3c48, 0x6003_3c3c),
    (0x3ff7_3c4c, 0x6003_3c40),
    (0x3ff7_3cc4, 0x6003_3cac),
    (0x3ff7_3cc8, 0x6003_3cb0),
    // the queues' PLCP0 words, and `HAL_INIT`
    (0x3ff7_3d08, 0x6003_3cf0),
    (0x3ff7_3d10, 0x6003_3cf8),
    (0x3ff7_3d18, 0x6003_3d00),
    (0x3ff7_3d20, 0x6003_3d08),
    (0x3ff7_3d24, 0x6003_3d14),
    // the queues' PLCP1 and status words
    (0x3ff7_41a4, 0x6003_4214),
    (0x3ff7_41bc, 0x6003_423c),
    (0x3ff7_41e0, 0x6003_4260),
    (0x3ff7_41f8, 0x6003_4288),
    (0x3ff7_421c, 0x6003_42ac),
    (0x3ff7_4234, 0x6003_42d4),
    (0x3ff7_4258, 0x6003_42f8),
    (0x3ff7_4270, 0x6003_4320),
    // the MAC's clock
    (0x3ff7_5000, 0x6003_5000),
];

/// The key table, by its first word here and on the S3, and its size in bytes.
const KEYS: (u32, u32) = (0x3ff7_4400, 0x6003_4400);
const KEYS_SIZE: u32 = 1000;

/// Every word the radio keeps, by the address its model knows it by, sorted.
const WORDS: [u32; OWN.len() + SHARED.len()] = {
    let mut words = [0; OWN.len() + SHARED.len()];
    let mut k = 0;
    while k < words.len() {
        words[k] = if k < OWN.len() {
            OWN[k]
        } else {
            SHARED[k - OWN.len()].1
        };
        k += 1;
    }
    words
};

/// The classic ESP32's radio.
static ESP32: Layout = Layout {
    name: "ESP32",
    words: &WORDS,
    power_up: &[],
    sram: 0x3ff0_0000,
    event_rx: 1 << 2 | 1 << 5 | 1 << 20,
    events_other: 0x01e8_3940,
    ana_conf: [ANA_CONF_BITS, 0],
    key_id_flag: false,
    rx_ctrl,
};

/// The radio as the chip powers up, with the registers of the RTC controller that feed it.
pub(crate) fn radio(now: Tick, rtc: impl Fn(u32) -> u32) -> Radio {
    let mut radio = Radio::new(&ESP32);
    radio.power(now, rtc(ANA_CONF));
    radio.set_domain(now, rtc(DIG_PWC), rtc(DIG_ISO));
    radio
}

/// The address the model knows the word at `addr` by.
pub(crate) fn known(addr: u32) -> u32 {
    let key = addr.wrapping_sub(KEYS.0);
    if key < KEYS_SIZE {
        return KEYS.1 + key;
    }
    match SHARED.binary_search_by_key(&addr, |&(here, _)| here) {
        Ok(at) => SHARED[at].1,
        Err(_) => addr,
    }
}

/// The word at `addr` at `now`, when the radio keeps it.
pub(crate) fn read(radio: &mut Radio, now: Tick, addr: u32) -> Option<u32> {
    let word = radio.read(now, known(addr))?;
    Some(match addr {
        PEAK_DETECTOR => word & !PEAK_DETECTOR_STATUS,
        FE_RUN if word & FE_RUN_START != 0 => word | FE_RUN_DONE,
        _ => word,
    })
}

/// The header before each frame: 28 bytes. The two filter slots' match bits, the rate and the RSSI
/// are in word 0 as on the S3, the MCS in word 1, `noise_floor` in bits 0 to 7 of word 2,
/// `timestamp` in word 3, and `sig_len` and `rx_state` in word 6.
fn rx_ctrl(frame: RxCtrl) -> Vec<u32> {
    let raised = RxCtrl {
        rssi_dbm: frame.rssi_dbm.saturating_add(RSSI_AT_0_DBM),
        ..frame
    };
    vec![
        raised.first(),
        frame.code.mcs,
        u32::from(frame.noise_dbm as u8),
        frame.timestamp,
        0,
        0,
        frame.last(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_word_has_one_place() {
        assert!(WORDS.is_sorted_by(|a, b| a < b));
        assert!(SHARED.is_sorted_by(|a, b| a.0 < b.0));
        assert!(
            SHARED
                .iter()
                .all(|(here, _)| OWN.binary_search(here).is_err())
        );
        assert_eq!(known(0x3ff7_4400 + 996), 0x6003_4400 + 996);
        assert_eq!(known(0x3ff7_4400 + 1000), 0x3ff7_4400 + 1000);
        assert_eq!(known(0x3ff7_3d08), 0x6003_3cf0, "queue 3");
    }

    #[test]
    fn the_radio_is_off_until_its_power_and_its_domain_are_on() {
        let filter = 0x3ff7_3040;
        let store =
            |radio: &mut Radio, addr, value| radio.write(Tick(0), known(addr), value, |_| None);
        let mut off = radio(Tick(0), |addr| if addr == DIG_PWC { 1 << 17 } else { 0 });
        store(&mut off, filter, 7);
        assert_eq!(read(&mut off, Tick(0), filter), Some(0));
        off.set_domain(Tick(0), 0, 0);
        store(&mut off, filter, 7);
        assert_eq!(read(&mut off, Tick(0), filter), Some(7));
        off.reset_mac(Tick(0));
        assert_eq!(read(&mut off, Tick(0), filter), Some(0));
        assert_eq!(read(&mut off, Tick(0), 0x3ff7_3044 + 0x1000), None);
        assert_eq!(off.power(Tick(0), 1 << 24), Some("ana_conf"));
    }

    #[test]
    fn a_header_holds_the_raw_rssi_and_the_length() {
        let code = crate::s3::wifi::RxRate {
            rate: 0xb,
            sig_mode: 0,
            mcs: 0,
        };
        let header = rx_ctrl(RxCtrl {
            rssi_dbm: -50,
            noise_dbm: -95,
            code,
            slots: 1,
            timestamp: 9,
            psdu: 100,
            rx_state: 0,
        });
        assert_eq!(header.len(), 7);
        assert_eq!(header[0] & 0xff, 46);
        assert_eq!(header[2] as u8 as i8, -95);
        assert_eq!([header[3], header[6] & 0xfff], [9, 100]);
    }
}
