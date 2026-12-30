use std::sync::Arc;

use crate::Time;

const SECOND_PS: u64 = 1_000_000_000_000;

/// The bits of a frame: a low start bit, eight data bits with the lowest first, a high stop bit.
const FRAME: usize = 10;

/// `halves` half bits at `baud` after `from`.
fn half_bits(from: Time, halves: usize, baud: u32) -> Time {
    Time::from_ps(from.as_ps() + halves as u64 * SECOND_PS / (2 * u64::from(baud)))
}

/// The bytes a device sends on one of its pins, 8N1. The device stops at each [`due`](Self::due),
/// calls [`step`](Self::step), and drives the pin at [`level`](Self::level).
#[derive(Clone, Debug)]
pub struct SerialOut {
    baud: u32,
    /// Shared with every copy, so a checkpoint copies a pointer.
    bytes: Arc<[u8]>,
    start: Time,
    /// How many bits have begun.
    begun: usize,
}

impl SerialOut {
    pub fn new(baud: u32) -> SerialOut {
        SerialOut {
            baud,
            bytes: Arc::from([]),
            start: Time::ZERO,
            begun: 0,
        }
    }

    /// Sends `bytes` from `at` on, or right after the ones still on their way.
    pub fn send(&mut self, at: Time, bytes: &[u8]) {
        if self.end() > at {
            self.bytes = [&self.bytes, bytes].concat().into();
        } else {
            self.bytes = bytes.into();
            self.start = at;
            self.begun = 0;
        }
    }

    /// When the last stop bit ends.
    fn end(&self) -> Time {
        half_bits(self.start, 2 * FRAME * self.bytes.len(), self.baud)
    }

    fn bit(&self, bit: usize) -> bool {
        match (self.bytes.get(bit / FRAME), bit % FRAME) {
            (Some(_), 0) => false,
            (Some(byte), k @ 1..=8) => byte >> (k - 1) & 1 == 1,
            _ => true,
        }
    }

    /// The pin's level now. The line rests high.
    pub fn level(&self) -> bool {
        self.begun == 0 || self.bit(self.begun - 1)
    }

    fn next(&self) -> Option<usize> {
        (self.begun..FRAME * self.bytes.len()).find(|&bit| self.bit(bit) != self.level())
    }

    /// When the level changes next.
    pub fn due(&self) -> Option<Time> {
        self.next()
            .map(|bit| half_bits(self.start, 2 * bit, self.baud))
    }

    /// Goes on to the change that was due.
    pub fn step(&mut self) {
        if let Some(bit) = self.next() {
            self.begun = bit + 1;
        }
    }
}

/// The bytes a device reads on one of its pins, 8N1. Each bit is read in its middle, so a byte
/// whose sender is off by a few percent still comes through, and one at another speed is
/// garbage, as on a real receiver.
#[derive(Clone, Copy, Debug)]
pub struct SerialIn {
    baud: u32,
    level: bool,
    /// When the frame being read began, how many of its bits were read, and its byte so far.
    frame: Option<(Time, usize, u8)>,
}

impl SerialIn {
    pub fn new(baud: u32, level: bool) -> SerialIn {
        SerialIn {
            baud,
            level,
            frame: None,
        }
    }

    /// The line held its level up to `by`. The byte whose stop bit was read on the way, and when.
    pub fn read(&mut self, by: Time) -> Option<(Time, u8)> {
        while let Some((start, bits, byte)) = self.frame {
            let middle = half_bits(start, 2 * bits + 1, self.baud);
            if middle > by {
                break;
            }
            self.frame = match bits {
                0 if self.level => None,
                0 => Some((start, 1, 0)),
                1..=8 => Some((start, bits + 1, byte >> 1 | u8::from(self.level) << 7)),
                _ => {
                    self.frame = None;
                    return self.level.then_some((middle, byte));
                }
            };
        }
        None
    }

    /// The line goes to `level` at `at`, after everything [`read`](Self::read) up to then.
    pub fn line(&mut self, at: Time, level: bool) {
        if self.level && !level && self.frame.is_none() {
            self.frame = Some((at, 0, 0));
        }
        self.level = level;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each byte `reader` hears of what `sender` sends, up to `end`.
    fn heard(sender: &mut SerialOut, reader: &mut SerialIn, end: Time) -> Vec<u8> {
        let mut heard = Vec::new();
        while let Some(at) = sender.due() {
            heard.extend(reader.read(at));
            sender.step();
            reader.line(at, sender.level());
        }
        heard.extend(reader.read(end));
        heard.into_iter().map(|(_, byte)| byte).collect()
    }

    #[test]
    fn a_frame_is_a_low_start_bit_the_low_bit_first_and_a_high_stop_bit() {
        let mut out = SerialOut::new(1_000_000);
        assert!(out.level());
        out.send(Time::from_ps(5_000_000), &[0b0000_0110]);
        let mut edges = Vec::new();
        while let Some(at) = out.due() {
            out.step();
            edges.push((at.as_ps() / 1_000_000, out.level()));
        }
        assert_eq!(edges, [(5, false), (7, true), (9, false), (14, true)]);
    }

    #[test]
    fn every_byte_comes_back_at_the_same_speed_and_none_whole_at_half_of_it() {
        let all: Vec<u8> = (0..=255).collect();
        let end = Time::from_ps(SECOND_PS);
        for (baud, whole) in [(9600, true), (9400, true), (4800, false)] {
            let mut out = SerialOut::new(9600);
            out.send(Time::ZERO, &all[..100]);
            // Bytes sent before the last ones are out follow them.
            out.send(Time::from_ps(1), &all[100..]);
            let mut reader = SerialIn::new(baud, true);
            assert_eq!(heard(&mut out, &mut reader, end) == all, whole, "at {baud}");
        }
    }
}
