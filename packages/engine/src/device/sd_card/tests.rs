//! The card on its own, a byte at a time, as a host clocks it.

use std::sync::Arc;

use orbe_model::{Cs, Cx, Device, Lanes, Levels, Miso, Spi, SpiTarget, Time};

use super::model::{BLOCK, CAPACITY_STEP, Disk, SdCard, crc7, crc16};

const MS: u64 = 1_000_000_000;

struct Host {
    card: SdCard,
    now: u64,
}

impl Host {
    fn new() -> Host {
        let mut image = vec![0; BLOCK];
        image[..5].copy_from_slice(b"first");
        let disk = Disk::new(Arc::from(image), CAPACITY_STEP);
        let mut card = SdCard::with_disk(disk);
        card.input(
            &mut Cx::default(),
            Time::from_ps(1),
            Levels::from_slice(&[false; 3]),
        );
        Host { card, now: 1 }
    }

    /// One full-duplex transaction of `data`, and what came back.
    fn swap(&mut self, data: &[u8]) -> Vec<u8> {
        self.now += 1_000_000;
        let at = Time::from_ps(self.now);
        while (self.card.run_until(&mut Cx::default(), at)).is_some() {}
        let cx = &mut Cx::default();
        let read = (0..data.len())
            .map(|k| self.card.answer(cx, at, &[], &data[..k], k).unwrap())
            .collect();
        let spi = Spi {
            phases: Vec::new(),
            lanes: Lanes::One,
            data: Arc::from(data),
            clock_hz: 8_000_000,
            cs: Cs::Held,
            miso: Miso::Duplex,
        };
        self.card.transaction(cx, at, &spi);
        read
    }

    fn command(&mut self, index: u8, argument: u32) -> Vec<u8> {
        let mut bytes = vec![0x40 | index];
        bytes.extend(argument.to_be_bytes());
        bytes.push(crc7(&bytes));
        self.swap(&bytes);
        self.swap(&[0xFF; 6])
    }

    fn start(&mut self) {
        assert_eq!(self.command(0, 0)[1], 1);
        assert_eq!(self.command(8, 0x1AA)[1..], [1, 0, 0, 1, 0xAA]);
        self.command(55, 0);
        assert_eq!(self.command(41, 1 << 30)[1], 1, "still starting");
        self.now += 20 * MS;
        self.command(55, 0);
        assert_eq!(self.command(41, 1 << 30)[1], 0);
        assert_eq!(self.command(58, 0)[2], 0xC0);
    }

    fn write(&mut self, block: u32, data: &[u8; BLOCK]) -> u8 {
        assert_eq!(self.command(24, block)[1], 0);
        let mut bytes = vec![0xFE];
        bytes.extend(data);
        bytes.extend(crc16(data));
        self.swap(&bytes);
        self.swap(&[0xFF])[0]
    }
}

/// SD 4.5 gives these: CMD0 ends in 0x95 and CMD8 with 0x1AA in 0x87, and a block of 0xFF has
/// the CRC 0x7FA1.
#[test]
fn the_crcs_are_the_sheets() {
    assert_eq!(crc7(&[0x40, 0, 0, 0, 0]), 0x95);
    assert_eq!(crc7(&[0x48, 0, 0, 1, 0xAA]), 0x87);
    assert_eq!(crc16(&[0xFF; BLOCK]), [0x7F, 0xA1]);
}

#[test]
fn a_block_written_reads_back_after_the_busy_time() {
    let mut host = Host::new();
    host.start();
    assert_eq!(host.write(7, &[0x5A; BLOCK]), 0xE5);
    assert_eq!(host.swap(&[0xFF; 4]), [0; 4], "busy");
    host.now += 4 * MS;
    assert_eq!(host.swap(&[0xFF; 2]), [0xFF; 2]);
    host.command(17, 7);
    host.now += MS;
    let read = host.swap(&[0xFF; 1 + BLOCK + 2]);
    assert_eq!(read[0], 0xFE);
    assert_eq!(read[1..=BLOCK], [0x5A; BLOCK]);
    assert_eq!(read[1 + BLOCK..], crc16(&[0x5A; BLOCK]));
    assert_eq!(host.card.disk().bytes().len(), 8 * BLOCK);
}

#[test]
fn a_card_that_loses_its_supply_while_it_writes_keeps_the_old_block() {
    let mut host = Host::new();
    host.start();
    host.write(0, &[0x5A; BLOCK]);
    host.card.supply_released();
    assert_eq!(host.card.disk().read(0)[..5], *b"first");
    host.start();
    host.write(0, &[0x5A; BLOCK]);
    host.now += 5 * MS;
    host.swap(&[0xFF]);
    host.card.supply_released();
    assert_eq!(host.card.disk().read(0)[..], [0x5A; BLOCK]);
}

/// Out of the card's blocks, R1 has the parameter error.
#[test]
fn a_block_past_the_end_is_refused() {
    let mut host = Host::new();
    host.start();
    assert_eq!(host.command(24, CAPACITY_STEP)[1], 0x40);
}
