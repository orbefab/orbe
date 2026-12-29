//! The interrupt lines and the next event of each peripheral a poll asks, kept from one poll to
//! the next.
//!
//! A peripheral's next event moves at that event, at an access to its registers, or when a pad
//! it samples changes. Inside a slice that runs the cores a pad changes only at an access, since
//! the run drives the UART's edges and takes the host's input between slices. So the chip forgets
//! every event when such a slice starts, an access from either core forgets the events it can
//! move, and a poll asks again only the peripherals whose event it forgot or has reached. Each
//! answer equals the one asking every peripheral gives, which a build with debug assertions
//! checks at each poll. The chip forgets every event again when a slice ends, since what a slice
//! kept depends on where its run split, and a chip's state must not.
//!
//! The lines a peripheral holds are kept and forgotten the same way, beside the first tick at
//! which settling the peripheral changes anything in it. That can come before its next event,
//! which counts only what can raise a line. Until that tick a settle does nothing, so a poll
//! leaves it out and the peripheral stands where it would have stood.

use super::clock::Tick;
use super::sar;
use super::soc::{
    AES, LEDC, PCNT, RMT, RSA, RTC_CNTL, SHA, SPI0, SPI1, SPI2, SPI3, SYSTIMER, TIMG0, TIMG1,
    USB_SERIAL_JTAG,
};
use super::uart::Uarts;
use super::usb;

/// The peripherals a poll asks, each a slot of [`Events`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Peripheral {
    Systimer,
    /// The general timers of both timer groups.
    Timers,
    /// SPI2 and SPI3.
    Spi,
    Usb,
    Rmt,
    Uart,
    Ledc,
    Pcnt,
    Aes,
    Sha,
    Rsa,
    /// The Wi-Fi MAC, on a chip built with its radio.
    Radio,
}

impl Peripheral {
    pub(crate) const ALL: [Peripheral; 12] = [
        Peripheral::Systimer,
        Peripheral::Timers,
        Peripheral::Spi,
        Peripheral::Usb,
        Peripheral::Rmt,
        Peripheral::Uart,
        Peripheral::Ledc,
        Peripheral::Pcnt,
        Peripheral::Aes,
        Peripheral::Sha,
        Peripheral::Rsa,
        Peripheral::Radio,
    ];

    const fn bit(self) -> u16 {
        1 << self as u16
    }
}

const EVERY: u16 = (1 << Peripheral::ALL.len()) - 1;

/// The first and last 4 KB blocks of the Wi-Fi MAC's registers, `0x6003_3000` to `0x6003_5fff`.
const WIFI_MAC: u32 = 0x6003_3000;
const WIFI_MAC_END: u32 = 0x6003_5000;

#[derive(Clone, Debug, Default)]
pub(crate) struct Events {
    at: [Option<Tick>; Peripheral::ALL.len()],
    /// Bit `n` is set while slot `n` holds the answer.
    held: u16,
    /// The earliest of `at`, while every slot holds the answer.
    next: Option<Tick>,
    /// Each peripheral's interrupt sources as its last settle left them.
    lines: [u128; Peripheral::ALL.len()],
    /// The first tick at which a settle of the peripheral can change it.
    due: [Option<Tick>; Peripheral::ALL.len()],
    /// Bit `n` is set while slot `n` holds the lines and the tick they are due.
    settled: u16,
    /// Every slot's lines, and the earliest of `due`, while every slot holds them.
    all_lines: u128,
    all_due: Option<Tick>,
}

impl Events {
    /// The event `peripheral` gave at the last poll that asked it, unless an access forgot it or
    /// `now` has reached it.
    #[inline]
    pub(crate) fn kept(&self, peripheral: Peripheral, now: Tick) -> Option<Option<Tick>> {
        let at = self.at[peripheral as usize];
        (self.held & peripheral.bit() != 0 && at.is_none_or(|at| at > now)).then_some(at)
    }

    pub(crate) fn keep(&mut self, peripheral: Peripheral, at: Option<Tick>) {
        self.at[peripheral as usize] = at;
        self.held |= peripheral.bit();
    }

    /// The earliest event, while every slot keeps its own at `now`.
    #[inline]
    pub(crate) fn next(&self, now: Tick) -> Option<Option<Tick>> {
        let kept = self.held == EVERY && self.next.is_none_or(|at| at > now);
        kept.then_some(self.next)
    }

    /// The earliest event, once every slot keeps its own.
    pub(crate) fn keep_next(&mut self) -> Option<Tick> {
        self.next = self.at.iter().flatten().min().copied();
        self.next
    }

    /// Every peripheral's lines, while no settle at `now` would change one.
    #[inline]
    pub(crate) fn lines(&self, now: Tick) -> Option<u128> {
        let kept = self.settled == EVERY && self.all_due.is_none_or(|at| at > now);
        kept.then_some(self.all_lines)
    }

    /// The lines of `peripheral` and the tick they are due, unless an access forgot them or `now`
    /// has reached it. Until then a settle changes nothing.
    pub(crate) fn settled(
        &self,
        peripheral: Peripheral,
        now: Tick,
    ) -> Option<(u128, Option<Tick>)> {
        let due = self.due[peripheral as usize];
        (self.settled & peripheral.bit() != 0 && due.is_none_or(|at| at > now))
            .then_some((self.lines[peripheral as usize], due))
    }

    /// The tick `peripheral` was due at its last settle.
    pub(crate) fn due(&self, peripheral: Peripheral) -> Option<Tick> {
        self.due[peripheral as usize]
    }

    pub(crate) fn keep_lines(&mut self, peripheral: Peripheral, lines: u128, due: Option<Tick>) {
        self.lines[peripheral as usize] = lines;
        self.due[peripheral as usize] = due;
        self.settled |= peripheral.bit();
    }

    /// The first tick at which a settle changes anything, while every slot holds its lines.
    pub(crate) fn all_due(&self) -> Option<Tick> {
        self.all_due
    }

    /// Every peripheral's lines, once every slot keeps its own.
    pub(crate) fn keep_all_lines(&mut self) -> u128 {
        self.all_lines = self.lines.iter().fold(0, |all, lines| all | lines);
        self.all_due = self.due.iter().flatten().min().copied();
        self.all_lines
    }

    /// Forgets every answer, and the ticks and lines that no mask lets a poll read any more, since
    /// the last poll of a slice wrote them and the chip's state must not say where that was.
    pub(crate) fn forget(&mut self) {
        *self = Self::default();
    }

    /// Forgets the events an access to the register at `addr` can move. The UART's receivers
    /// sample their pads, so an access that can drive a pad forgets the UART's event too. SPI0
    /// and SPI1 and the ADCs' SENS have no event and move none, and the Wi-Fi MAC's blocks move
    /// only the radio's.
    /// An access to a block not named here, such as the GPIO matrix, the clocks or the gates,
    /// forgets every event.
    #[inline]
    pub(crate) fn touch(&mut self, addr: u32) {
        let moved = match addr & !0xfff {
            SYSTIMER => Peripheral::Systimer.bit(),
            TIMG0 | TIMG1 => Peripheral::Timers.bit(),
            USB_SERIAL_JTAG if addr & !3 == USB_SERIAL_JTAG + usb::CONF0 => {
                Peripheral::Usb.bit() | Peripheral::Uart.bit() | Peripheral::Pcnt.bit()
            }
            USB_SERIAL_JTAG => Peripheral::Usb.bit(),
            RMT => Peripheral::Rmt.bit() | Peripheral::Uart.bit() | Peripheral::Pcnt.bit(),
            SPI2 | SPI3 => Peripheral::Spi.bit() | Peripheral::Uart.bit() | Peripheral::Pcnt.bit(),
            LEDC => Peripheral::Ledc.bit(),
            PCNT => Peripheral::Pcnt.bit(),
            AES => Peripheral::Aes.bit(),
            SHA => Peripheral::Sha.bit(),
            RSA => Peripheral::Rsa.bit(),
            base if Uarts::index(base).is_some() => Peripheral::Uart.bit() | Peripheral::Pcnt.bit(),
            SPI0 | SPI1 => 0,
            RTC_CNTL if addr >= RTC_CNTL + sar::SENS => 0,
            WIFI_MAC..=WIFI_MAC_END => Peripheral::Radio.bit(),
            _ => EVERY,
        };
        self.held &= !moved;
        self.settled &= !moved;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::s3::soc::GPIO;

    #[test]
    fn an_access_forgets_the_events_it_can_move() {
        let mut events = Events::default();
        let keep_all = |events: &mut Events| {
            for peripheral in Peripheral::ALL {
                events.keep(peripheral, None);
                events.keep_lines(peripheral, 1 << peripheral as u32, None);
            }
        };
        let left = |events: &Events| {
            Peripheral::ALL.map(|peripheral| {
                let kept = events.kept(peripheral, Tick(0)).is_some();
                let settled = events.settled(peripheral, Tick(0)).is_some();
                assert_eq!(kept, settled, "{peripheral:?}");
                kept
            })
        };
        keep_all(&mut events);
        events.touch(SYSTIMER + 0x64);
        assert_eq!(
            left(&events),
            [
                false, true, true, true, true, true, true, true, true, true, true, true
            ]
        );
        keep_all(&mut events);
        events.touch(TIMG1 + 0x10);
        assert_eq!(
            left(&events),
            [
                true, false, true, true, true, true, true, true, true, true, true, true
            ]
        );
        keep_all(&mut events);
        events.touch(USB_SERIAL_JTAG);
        assert_eq!(
            left(&events),
            [
                true, true, true, false, true, true, true, true, true, true, true, true
            ]
        );
        keep_all(&mut events);
        events.touch(RMT + 0x20);
        assert_eq!(
            left(&events),
            [
                true, true, true, true, false, false, true, false, true, true, true, true
            ]
        );
        keep_all(&mut events);
        events.touch(SPI2);
        assert_eq!(
            left(&events),
            [
                true, true, false, true, true, false, true, false, true, true, true, true
            ]
        );
        keep_all(&mut events);
        events.touch(SPI3);
        assert_eq!(
            left(&events),
            [
                true, true, false, true, true, false, true, false, true, true, true, true
            ]
        );
        keep_all(&mut events);
        events.touch(crate::s3::uart::BASES[2] + 0x1c);
        assert_eq!(
            left(&events),
            [
                true, true, true, true, true, false, true, false, true, true, true, true
            ]
        );
        keep_all(&mut events);
        events.touch(LEDC + 0xcc);
        assert_eq!(
            left(&events),
            [
                true, true, true, true, true, true, false, true, true, true, true, true
            ]
        );
        keep_all(&mut events);
        events.touch(PCNT + 0x30);
        assert_eq!(
            left(&events),
            [
                true, true, true, true, true, true, true, false, true, true, true, true
            ]
        );
        keep_all(&mut events);
        events.touch(AES + 0x48);
        assert_eq!(
            left(&events),
            [
                true, true, true, true, true, true, true, true, false, true, true, true
            ]
        );
        keep_all(&mut events);
        events.touch(SHA + 0x1c);
        assert_eq!(
            left(&events),
            [
                true, true, true, true, true, true, true, true, true, false, true, true
            ]
        );
        keep_all(&mut events);
        events.touch(RSA + 0x80c);
        assert_eq!(
            left(&events),
            [
                true, true, true, true, true, true, true, true, true, true, false, true
            ]
        );
        for addr in [0x6003_3d08, 0x6003_42f8, 0x6003_5018] {
            keep_all(&mut events);
            events.touch(addr);
            assert_eq!(
                left(&events),
                [
                    true, true, true, true, true, true, true, true, true, true, true, false
                ],
                "{addr:#x}"
            );
        }
        for addr in [SPI0 + 0x18, SPI1, SPI1 + 0xc0, RTC_CNTL + sar::SENS + 0x0c] {
            keep_all(&mut events);
            events.touch(addr);
            assert_eq!(left(&events), [true; 12], "{addr:#x}");
        }
        for addr in [GPIO + 4, RTC_CNTL, RTC_CNTL + sar::SENS - 4] {
            keep_all(&mut events);
            events.touch(addr);
            assert_eq!(left(&events), [false; 12], "{addr:#x}");
        }
        keep_all(&mut events);
        events.forget();
        assert_eq!(left(&events), [false; 12]);
    }

    #[test]
    fn a_forget_leaves_nothing_of_the_last_poll() {
        let mut events = Events::default();
        for peripheral in Peripheral::ALL {
            events.keep(peripheral, Some(Tick(7)));
            events.keep_lines(peripheral, 1 << peripheral as u32, Some(Tick(9)));
        }
        events.keep_next();
        events.keep_all_lines();
        events.forget();
        assert_eq!(format!("{events:?}"), format!("{:?}", Events::default()));
    }

    #[test]
    fn the_lines_of_every_peripheral_hold_until_the_first_is_due() {
        let mut events = Events::default();
        for peripheral in Peripheral::ALL {
            assert_eq!(events.lines(Tick(0)), None);
            let due = (peripheral == Peripheral::Sha).then_some(Tick(9));
            events.keep_lines(peripheral, 1 << peripheral as u32, due);
        }
        assert_eq!(events.keep_all_lines(), u128::from(EVERY));
        assert_eq!(events.lines(Tick(8)), Some(u128::from(EVERY)));
        assert_eq!(events.lines(Tick(9)), None);
        assert_eq!(events.settled(Peripheral::Sha, Tick(9)), None);
        assert!(events.settled(Peripheral::Rsa, Tick(9)).is_some());
        events.touch(SYSTIMER);
        assert_eq!(events.lines(Tick(8)), None);
    }
}
