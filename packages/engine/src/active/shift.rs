//! Prototype (`ORBE_SHIFT_RECORDS=1`). The host's port for a shift register that takes `Spi`
//! records, as a MAX7219 or a 74HC595 does. It takes every record on its `SCLK` line whatever
//! its `CS` reads, since the part shifts on every clock edge, and hands the device the bits in
//! the order they shifted in. A part chained behind another takes the same record and works
//! out the bits that reached its own `D0` from its place in the chain.

use orbe_model::{Cx, Drive, Time};

use super::native::{Env, Hosting, Port};
use crate::link::{Answers, LinkRow, RecordKind};
use crate::netlist::NetId;

/// A device that shifts the bits of a record in.
pub(crate) trait ShiftTarget {
    /// Shifts `data` in, most significant bit of each byte first, at `at`. `chain` is how many
    /// shift registers sit before this one.
    fn take_bits(&mut self, cx: &mut Cx, at: Time, data: &[u8], chain: u8);
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Shift {
    /// The net of the part's own `D0`.
    pub(crate) data: NetId,
    pub(crate) chain: u8,
}

impl<D: ShiftTarget + orbe_model::Device> Port<D> for Shift {
    const PINS: usize = 0;

    fn drive(&self, _image: &mut [Drive]) {}

    fn due_at(&self) -> Option<Time> {
        None
    }

    fn take_due(&mut self, _dev: &mut Hosting<D>, _env: Env<'_>, _at: Time) -> bool {
        false
    }

    fn input(&mut self, _dev: &mut Hosting<D>, _env: Env<'_>, _at: Time, _levels: &[bool]) {}

    fn take_records(
        &mut self,
        dev: &mut Hosting<D>,
        env: Env<'_>,
        at: Time,
        records: &[LinkRow],
        _answers: &mut Answers,
    ) {
        for row in records {
            let RecordKind::Spi { spi, nets, .. } = &row.record.kind else {
                continue;
            };
            if self.chain == 0 && nets.data[0] != Some(self.data) {
                continue;
            }
            let chain = self.chain;
            dev.call(env, at, |device, cx| {
                device.take_bits(cx, at, &spi.data, chain);
            });
        }
    }
}
