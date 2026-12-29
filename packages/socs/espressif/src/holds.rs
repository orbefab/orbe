//! The pads a hold keeps, the same on both chips. A held pad does what it did as the hold began,
//! whatever a register or a reset then says, until the hold ends.

use crate::s3::PadDrive;

/// What a pad does while a hold keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Frozen {
    pub(crate) drive: PadDrive,
    /// How many times its strength is halved from the strongest.
    pub(crate) weaker: u8,
    /// Whether GPIO has the pad with its input on, and whether the RTC has.
    pub(crate) inputs: [bool; 2],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Held<const PADS: usize> {
    pads: u64,
    frozen: [Frozen; PADS],
}

impl<const PADS: usize> Held<PADS> {
    pub(crate) fn none() -> Self {
        let off = Frozen {
            drive: PadDrive::Off,
            weaker: 0,
            inputs: [false; 2],
        };
        Held {
            pads: 0,
            frozen: [off; PADS],
        }
    }

    /// The held pads, one bit each.
    pub(crate) fn pads(&self) -> u64 {
        self.pads
    }

    /// What `pad` does, while a hold keeps it.
    #[inline]
    pub(crate) fn get(&self, pad: usize) -> Option<&Frozen> {
        (self.pads >> pad & 1 != 0).then(|| &self.frozen[pad])
    }

    /// Holds `pads` and no other from now on, each new one at what `now` gives, and returns those
    /// that changed.
    pub(crate) fn hold(&mut self, pads: u64, now: impl Fn(usize) -> Frozen) -> u64 {
        for pad in (0..PADS).filter(|pad| pads & !self.pads & 1 << pad != 0) {
            self.frozen[pad] = now(pad);
        }
        let changed = pads ^ self.pads;
        self.pads = pads;
        changed
    }
}
