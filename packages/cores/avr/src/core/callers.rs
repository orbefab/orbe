//! The calls the core may be inside of, read off its stack.

use super::Core;

/// The most stack words [`Core::callers`] gives, more than the calls any sketch nests.
const DEEPEST: usize = 24;

impl Core {
    /// Each word on the stack up to `end` that follows a call in flash, innermost first, with
    /// the byte address it returns to and the one it called, `None` for a call through `Z`. The
    /// stack keeps no frame pointers, so a stale word may be among them.
    pub fn callers(&self, end: u16, peek: impl Fn(u16) -> u8) -> Vec<(u32, Option<u32>)> {
        let mut found = Vec::new();
        let mut at = self.sp().saturating_add(1);
        while at < end && found.len() < DEEPEST {
            // A call pushes its low byte first, so the high byte is at the lower address.
            let returns = u16::from_be_bytes([peek(at), peek(at + 1)]);
            match self.call_before(returns) {
                Some(called) => {
                    found.push((
                        u32::from(returns) * 2,
                        called.map(|word| u32::from(word) * 2),
                    ));
                    at += 2;
                }
                None => at += 1,
            }
        }
        found
    }

    /// The word a call that returns to `returns` calls, if one ends there.
    fn call_before(&self, returns: u16) -> Option<Option<u16>> {
        if returns < 2 || returns > self.pc_mask {
            return None;
        }
        let (first, last) = (self.flash_word(returns - 2), self.flash_word(returns - 1));
        if first & 0xFE0E == 0x940E {
            return Some(Some(last)); // CALL
        }
        if last & 0xF000 == 0xD000 {
            let offset = ((last << 4) as i16 >> 4) as u16; // RCALL
            return Some(Some(returns.wrapping_add(offset) & self.pc_mask));
        }
        (last == 0x9509).then_some(None) // ICALL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_call_ends_at_its_return_address() {
        let mut core = Core::new(0x08F0, 0x3FFF);
        // CALL 0x0100, RCALL .-2 (itself), ICALL, NOP.
        core.load_words(&[0x940E, 0x0100, 0xDFFF, 0x9509, 0x0000]);
        // On the stack: the word after each call, high byte first, and one after no call.
        let stack = [0, 4, 0, 5, 0, 3, 0, 2];
        let peek = |at: u16| stack[usize::from(at - 0x08F1)];
        assert_eq!(
            core.callers(0x08F1 + 7, peek),
            [(8, None), (6, Some(4)), (4, Some(0x0200))]
        );
    }
}
