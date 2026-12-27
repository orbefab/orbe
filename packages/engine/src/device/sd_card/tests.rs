//! The card on its own, a byte at a time, as a host clocks it.

use std::sync::Arc;

use orbe_model::{Cs, Cx, Device, Inputs, Lanes, Levels, Miso, Spi, SpiTarget, Time};

use super::model::{BLOCK, CAPACITY_STEP, Disk, SdCard, WRITE_PS, crc7, crc16};

const MS: u64 = 1_000_000_000;

struct Host {
    card: SdCard,
    now: u64,
    inserted: bool,
}

impl Host {
    /// A card with `first` in its first block, `CS` low.
    fn new() -> Host {
        let mut image = vec![0; BLOCK];
        image[..5].copy_from_slice(b"first");
        let disk = Disk::new(Arc::from(image), CAPACITY_STEP);
        Host {
            card: SdCard::holding(disk, WRITE_PS),
            now: 1,
            inserted: true,
        }
    }

    fn started() -> Host {
        let mut host = Host::new();
        host.start();
        host
    }

    fn at(&self) -> Time {
        Time::from_ps(self.now)
    }

    fn wait(&mut self, ps: u64) {
        self.now += ps;
        let inputs = Inputs::NONE.with(0, f64::from(self.inserted));
        let cx = &mut Cx::default().with_inputs(inputs);
        while (self.card.run_until(cx, self.at())).is_some() {}
    }

    /// One full-duplex transaction of `data`, and what came back.
    fn swap(&mut self, data: &[u8]) -> Vec<u8> {
        self.wait(1_000_000);
        let (cx, at) = (&mut Cx::default(), self.at());
        let read = (0..data.len())
            .map(|k| self.card.answer(cx, at, &[], &data[..k], k).unwrap_or(0xFF))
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

    /// `CS` high, then low again.
    fn release(&mut self) {
        for high in [true, false] {
            let levels = [high, false, false];
            (self.card).input(&mut Cx::default(), self.at(), Levels::from_slice(&levels));
        }
    }

    /// Sends a command, and gives its R1 and the bytes after it.
    fn command(&mut self, index: u8, argument: u32) -> [u8; 5] {
        let mut bytes = vec![0x40 | index];
        bytes.extend(argument.to_be_bytes());
        bytes.push(crc7(&bytes));
        self.swap(&bytes);
        self.swap(&[0xFF; 6])[1..].try_into().unwrap()
    }

    fn start(&mut self) {
        assert_eq!(self.command(0, 0)[0], 1);
        assert_eq!(self.command(8, 0x1AA), [1, 0, 0, 1, 0xAA]);
        self.command(55, 0);
        assert_eq!(self.command(41, 1 << 30)[0], 1, "still starting");
        self.wait(20 * MS);
        self.command(55, 0);
        assert_eq!(self.command(41, 1 << 30)[0], 0);
        assert_eq!(self.command(58, 0)[1], 0xC0);
    }

    /// The data response to a block after `token`.
    fn block(&mut self, token: u8, fill: u8) -> u8 {
        let mut bytes = vec![token];
        bytes.extend([fill; BLOCK]);
        bytes.extend(crc16(&[fill; BLOCK]));
        self.swap(&bytes);
        self.swap(&[0xFF])[0]
    }

    /// Writes `fill` to a block, and leaves the card busy.
    fn write(&mut self, block: u32, fill: u8) {
        assert_eq!(self.command(24, block)[0], 0);
        assert_eq!(self.block(0xFE, fill), 0xE5);
        assert_eq!(self.swap(&[0xFF]), [0], "busy");
    }

    fn holds(&self, block: u32) -> u8 {
        self.card.disk().read(block)[0]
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

/// The card powers up in SD mode, and leaves it on a good `CMD0` alone (SD 7.2.1).
#[test]
fn it_answers_nothing_before_cmd0() {
    let mut host = Host::new();
    assert_eq!(host.command(8, 0x1AA), [0xFF; 5]);
    host.swap(&[0x40, 0, 0, 0, 0, 0x01]);
    assert_eq!(host.swap(&[0xFF; 3]), [0xFF; 3], "a bad CRC");
    assert_eq!(host.command(0, 0)[0], 1);
}

#[test]
fn a_block_written_reads_back_after_the_busy_time() {
    let mut host = Host::started();
    host.write(7, 0x5A);
    host.wait(WRITE_PS - 10_000_000);
    assert_eq!(host.swap(&[0xFF; 4]), [0; 4], "busy");
    host.wait(10_000_000);
    assert_eq!(host.swap(&[0xFF; 2]), [0xFF; 2]);
    assert_eq!(host.command(17, 7)[0], 0);
    host.wait(MS);
    let read = host.swap(&[0xFF; 1 + BLOCK + 2]);
    assert_eq!(read[0], 0xFE);
    assert_eq!(read[1..=BLOCK], [0x5A; BLOCK]);
    assert_eq!(read[1 + BLOCK..], crc16(&[0x5A; BLOCK]));
    let changes = host.card.disk().changes();
    assert_eq!(
        (changes.len(), &changes[..5]),
        (4 + BLOCK, &[7, 0, 0, 0, 0x5A][..])
    );
}

#[test]
fn the_write_time_is_the_parts() {
    let mut host = Host::started();
    host.card = SdCard::holding(host.card.disk().clone(), 50 * MS);
    host.start();
    host.write(7, 0x5A);
    host.wait(49 * MS);
    assert_eq!(host.swap(&[0xFF]), [0]);
    host.wait(MS);
    assert_eq!(host.swap(&[0xFF]), [0xFF]);
}

/// A write of many goes on over `CS`, and ends at its stop token (SD 7.2.4).
#[test]
fn a_write_of_many_takes_blocks_up_to_the_stop_token() {
    let mut host = Host::started();
    assert_eq!(host.command(25, 4)[0], 0);
    for fill in [1, 2] {
        assert_eq!(host.block(0xFC, fill), 0xE5);
        host.release();
        host.wait(WRITE_PS);
    }
    host.swap(&[0xFD]);
    assert_eq!(host.swap(&[0xFF; 2]), [0xFF, 0]);
    host.wait(WRITE_PS);
    assert_eq!(host.block(0xFC, 3), 0xFF, "no block after the stop");
    assert_eq!([4, 5, 6].map(|block| host.holds(block)), [1, 2, 0]);
}

/// `CS` high part way into a block drops it, and the card takes the next command.
#[test]
fn a_block_cut_off_by_cs_is_dropped() {
    let mut host = Host::started();
    host.command(24, 0);
    host.swap(&[0xFE, 1, 2, 3]);
    host.release();
    assert_eq!(host.command(13, 0)[..2], [0, 0]);
    assert_eq!(host.holds(0), b'f');
}

/// The sequence each library sends: `CMD32`, `CMD33`, `CMD38`. The card is busy, and then the
/// blocks read 0 (SD 4.3.5).
#[test]
fn an_erase_clears_the_blocks_it_names() {
    let mut host = Host::started();
    for block in [8, 9] {
        host.write(block, 0x5A);
        host.wait(WRITE_PS);
    }
    for (index, argument) in [(32, 0), (33, 8), (38, 0)] {
        assert_eq!(host.command(index, argument)[0], 0);
    }
    assert_eq!(host.swap(&[0xFF]), [0], "busy");
    assert_eq!(host.holds(0), b'f');
    host.wait(WRITE_PS);
    assert_eq!([0, 8, 9].map(|block| host.holds(block)), [0, 0, 0x5A]);
}

/// SD 7.2.1: a high capacity card stays idle for a host that sends no `CMD8`, or whose first
/// `ACMD41` does not set HCS, until the next `CMD0`.
#[test]
fn a_host_that_does_not_know_high_capacity_cards_never_starts_one() {
    for (sends_cmd8, first) in [(false, 1 << 30), (true, 0)] {
        let mut host = Host::new();
        host.command(0, 0);
        if sends_cmd8 {
            host.command(8, 0x1AA);
        }
        for argument in [first, 1 << 30, 1 << 30] {
            host.command(55, 0);
            assert_eq!(host.command(41, argument)[0], 1, "CMD8 {sends_cmd8}");
            host.wait(1000 * MS);
        }
        host.start();
    }
}

/// SD 4.3.5: an address past the end resets the sequence, so nothing is erased.
#[test]
fn an_erase_with_an_address_past_the_end_is_dropped() {
    for index in [32, 33] {
        let mut host = Host::started();
        host.command(32, 0);
        host.command(33, 1);
        assert_eq!(host.command(index, CAPACITY_STEP)[0], 0x40);
        assert_eq!(host.command(38, 0)[0], 0x10, "CMD{index}");
        host.wait(WRITE_PS);
        assert_eq!(host.holds(0), b'f');
    }
}

/// SD 4.3.5: another command in between resets the sequence and says so, and `CMD13` does not.
#[test]
fn an_erase_out_of_sequence_is_refused() {
    let mut host = Host::started();
    assert_eq!(host.command(38, 0)[0], 0x10);
    assert_eq!(host.command(33, 1)[0], 0x10);
    host.command(32, 0);
    assert_eq!(host.command(17, 0)[0], 0x02);
    assert_eq!(host.command(33, 1)[0], 0x10);
    host.command(32, 0);
    host.command(13, 0);
    assert_eq!(host.command(33, 1)[0], 0);
}

#[test]
fn a_card_that_loses_its_supply_while_busy_keeps_what_it_held() {
    let mut host = Host::started();
    host.write(0, 0x5A);
    host.card.supply_released();
    host.wait(WRITE_PS);
    assert_eq!(host.holds(0), b'f');
    host.start();
    for (index, argument) in [(32, 0), (33, 0), (38, 0)] {
        host.command(index, argument);
    }
    host.card.supply_released();
    host.wait(WRITE_PS);
    assert_eq!(host.holds(0), b'f');
    host.start();
    host.write(0, 0x5A);
    host.wait(WRITE_PS);
    host.card.supply_released();
    assert_eq!(host.holds(0), 0x5A);
}

/// Out of its socket it answers and draws nothing. Back in, it is in SD mode again with the
/// blocks it had.
#[test]
fn a_card_pulled_while_busy_starts_again_when_it_is_back() {
    let mut host = Host::started();
    host.write(0, 0x5A);
    host.inserted = false;
    assert_eq!(host.swap(&[0xFF]), [0xFF]);
    assert_eq!(host.card.draw().amps, 0.0);
    host.wait(WRITE_PS);
    host.inserted = true;
    assert_eq!(host.command(13, 0), [0xFF; 5]);
    host.start();
    assert_eq!(host.holds(0), b'f');
}

/// A card pulled as its write ends stops after that end, not before it.
#[test]
fn a_card_pulled_as_a_write_ends_stops_later_than_the_write() {
    let mut host = Host::started();
    host.write(0, 0x5A);
    host.now += WRITE_PS;
    let limit = host.at();
    let mut stop = |inserted| {
        let cx = &mut Cx::default().with_inputs(Inputs::NONE.with(0, inserted));
        host.card.run_until(cx, limit).map(|stop| stop.at)
    };
    let ended = stop(1.0).unwrap();
    assert!(stop(0.0).unwrap() > ended);
}

/// SD 7.3.2.1 and 7.3.3: a first address past the end is the parameter error, and a transfer that
/// runs past it ends in an error token, or a refused block and the bit in the status.
#[test]
fn a_block_past_the_end_is_refused() {
    let mut host = Host::started();
    let last = CAPACITY_STEP - 1;
    for index in [17, 18, 24, 25, 32] {
        assert_eq!(host.command(index, last + 1)[0], 0x40, "CMD{index}");
    }
    host.command(18, last);
    host.wait(MS);
    let read = host.swap(&[0xFF; 1 + BLOCK + 2 + 2]);
    assert_eq!((read[0], read[1 + BLOCK + 2 + 1]), (0xFE, 0x08));
    host.command(12, 0);
    host.command(25, last);
    assert_eq!(host.block(0xFC, 1), 0xE5);
    host.wait(WRITE_PS);
    assert_eq!(host.block(0xFC, 2), 0xED);
    assert_eq!(host.command(13, 0)[..2], [0, 0x80]);
    assert_eq!(host.command(13, 0)[..2], [0, 0], "read once");
}

/// A command with a wrong CRC, once `CMD59` has it check, and a block with one.
#[test]
fn a_wrong_crc_is_refused_once_the_host_asks() {
    let mut host = Host::started();
    host.swap(&[0x40 | 13, 0, 0, 0, 0, 1]);
    assert_eq!(host.swap(&[0xFF; 2])[1], 0);
    host.command(59, 1);
    host.swap(&[0x40 | 13, 0, 0, 0, 0, 1]);
    assert_eq!(host.swap(&[0xFF; 2])[1], 0x08);
    host.command(24, 0);
    host.swap(&[&[0xFE][..], &[1; BLOCK], &[0, 0]].concat());
    assert_eq!(host.swap(&[0xFF]), [0xEB]);
    assert_eq!(host.holds(0), b'f');
}

/// SD 7.3.1.3 has `CMD6` for SPI mode too, so the run says the model leaves it out. `CMD2` is not
/// in SPI mode, so its refusal is the card's own.
#[test]
fn a_command_the_model_leaves_out_says_so() {
    let mut host = Host::started();
    for (index, left_out) in [(6, true), (2, false)] {
        let cx = &mut Cx::default();
        let spi = Spi {
            phases: Vec::new(),
            lanes: Lanes::One,
            data: Arc::from([0x40 | index, 0, 0, 0, 0, 1]),
            clock_hz: 8_000_000,
            cs: Cs::Held,
            miso: Miso::None,
        };
        host.card.transaction(cx, host.at(), &spi);
        let named = cx.first_unmodeled().map(|(name, _)| name);
        assert_eq!(named, left_out.then_some("sd_command"), "CMD{index}");
        assert_eq!(host.swap(&[0xFF; 2])[1], 0x04);
    }
}

/// Its draw is typical of an industrial card: 0.3 mA idle, 65 mA as it reads, 76 mA as it writes.
#[test]
fn it_draws_what_it_does() {
    let mut host = Host::started();
    assert_eq!(host.card.draw().amps, 0.3e-3);
    host.command(17, 0);
    assert_eq!(host.card.draw().amps, 65e-3);
    host.release();
    host.write(0, 1);
    assert_eq!(host.card.draw().amps, 76e-3);
}
