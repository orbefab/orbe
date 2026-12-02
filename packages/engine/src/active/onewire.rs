#![allow(dead_code, reason = "unwired until DS18B20 lands")]

//! The host's 1-Wire target engine on one open-drain `DQ` pin. It watches `DQ`, detects master
//! reset pulses, drives presence pulses and read-0 time slots, and samples write time slots. The
//! device sees resets and logical bits, through [`Target`].
//!
//! All timing values come from the Maxim Integrated DS18B20 datasheet (Rev 042208, pp. 15-17, 20;
//! identical in ADI/Maxim 19-7487 Rev 6).
//!
//! `input` never mutates `DQ`'s drive; every drive transition lands through `due_at` / `take_due`.

use orbe_model::{Drive, OneWireTarget, Slot, Time};

use super::native::{Hosting, Port};
use crate::world::World;

/// 300 us, reset detection threshold on `DQ`. The datasheet specifies no slave-side threshold,
/// only the master-side bounds `tLOW0 <= 120 us` (longest legal Write-0) and `tRSTL >= 480 us`
/// (minimum master reset, Maxim DS18B20 Rev 042208, p. 15 Fig. 13, p. 20; also `tPDLOW <= 240 us`
/// max presence pulse). Stock `OneWire` 2.3.8 on a 16 MHz ATmega328P drives 479.25 us (479.515 us
/// measured on 4.7 kohm / 100 pF) when no timer0 ISR lands inside `delayMicroseconds(480)`. The
/// midpoint `(120 + 480) / 2 = 300 us` leaves 180 us of margin above `tLOW0` max (and 60 us above
/// `tPDLOW` max) and ~179 us below `OneWire`'s real reset.
pub(crate) const RESET_MIN_PS: u64 = 300_000_000;

/// 30 us, typical write-slot sample point inside the 15-60 us sampling window
/// (Maxim DS18B20 Rev 042208, p. 16 Fig. 14). Write-1 releases within `tLOW1` (1-15 us, p. 20)
/// and Write-0 holds `tLOW0` (60-120 us, p. 20); committing on the rising edge avoids injecting a
/// bogus `0` bit when the master holds `DQ` low for a 480 us reset.
pub(crate) const WRITE_SAMPLE_PS: u64 = 30_000_000;

/// 30 us, presence-detect wait `tPDHIGH` inside the 15-60 us window after the reset rising edge
/// (Maxim DS18B20 Rev 042208, p. 15 Fig. 13, p. 20).
pub(crate) const PRESENCE_DELAY_PS: u64 = 30_000_000;

/// 120 us, presence-detect low pulse `tPDLOW` inside the 60-240 us window
/// (Maxim DS18B20 Rev 042208, p. 15 Fig. 13, p. 20).
pub(crate) const PRESENCE_LOW_PS: u64 = 120_000_000;

/// 100 ns, delay from a read-slot falling edge before pulling `DQ` low for a read-0.
/// Shorter than the master's `tINIT >= 1 us` low time (`OneWire` holds ~3 us) so `DQ` stays low
/// continuously when the master releases, and strictly positive so `input` never changes drives
/// (Maxim DS18B20 Rev 042208, p. 16-17, 20).
pub(crate) const READ_DRIVE_DELAY_PS: u64 = 100_000;

/// 30 us, time from a read-slot falling edge until a read-0 releases `DQ`.
/// Holds well past `tRDV <= 15 us` and releases before `tSLOT >= 60 us`
/// (Maxim DS18B20 Rev 042208, p. 16 Fig. 14, p. 17, 20).
pub(crate) const READ_HOLD_PS: u64 = 30_000_000;

/// The bus a 1-Wire device declares: which of its watches is `DQ`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bus {
    pub(crate) dq: usize,
}

/// What the engine calls for resets and bit slots: a device's [`OneWireTarget`], or a test's
/// recorder.
pub(crate) trait Target {
    /// A reset pulse (`>= 300 us` low) ended at `at`. Returns whether to drive a presence pulse.
    fn reset(&mut self, at: Time) -> bool;
    /// What the target expects on the next time slot.
    fn next_slot(&mut self) -> Slot;
    /// A write time slot delivered `bit` at `at`.
    fn write_bit(&mut self, at: Time, bit: bool);
    /// The read time slot ended at `at`.
    fn read_done(&mut self, at: Time);
}

/// A device's calls in one landing, in the world they read.
struct Calls<'a, D> {
    dev: &'a mut Hosting<D>,
    world: &'a World,
}

impl<D: OneWireTarget> Target for Calls<'_, D> {
    fn reset(&mut self, at: Time) -> bool {
        self.dev
            .call(self.world, at, |device, cx| device.reset(cx, at))
    }

    fn next_slot(&mut self) -> Slot {
        self.dev
            .call(self.world, Time::ZERO, |device, _cx| device.next_slot())
    }

    fn write_bit(&mut self, at: Time, bit: bool) {
        self.dev
            .call(self.world, at, |device, cx| device.write_bit(cx, at, bit));
    }

    fn read_done(&mut self, at: Time) {
        self.dev
            .call(self.world, at, |device, cx| device.read_done(cx, at));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Resting between pulses, or waiting for the first falling edge after power-on or release.
    Idle,
    /// Waiting `tPDHIGH` after a reset rising edge before pulling `DQ` low for a presence pulse.
    /// `since` records an earlier fall if another device or the master pulls `DQ` low first.
    PresenceWait { since: Option<Time> },
    /// Pulling `DQ` low for the presence pulse (`tPDLOW`).
    PresenceDrive { since: Option<Time> },
    /// Released `DQ` after the presence pulse; waiting for `DQ` to return high. If the master
    /// keeps `DQ` low past `RESET_MIN_PS`, the rising edge starts a new reset.
    PresenceRelease { since: Time },
    /// Master pulled `DQ` low at `since` for a write slot.
    Write { since: Time },
    /// Master pulled `DQ` low at `since` for a read-0 slot; waiting `READ_DRIVE_DELAY_PS` before
    /// pulling `DQ` low.
    ReadWaitDrive { since: Time },
    /// Pulling `DQ` low for a read-0 slot that started at `since`.
    ReadDrive { since: Time },
    /// In a read slot that started at `since` (either read-1, or read-0 after releasing `DQ` at
    /// `READ_HOLD_PS`); waiting for `DQ` to rise. A low reaching `RESET_MIN_PS` fires a reset
    /// instead of `read_done`.
    ReadWaitRise { since: Time },
    /// Master pulled `DQ` low at `since` while the target returned [`Slot::Ignore`]. Only a reset
    /// pulse (`>= RESET_MIN_PS`) acts on the rising edge.
    Ignore { since: Time },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Due {
    /// Pull `DQ` low at `at`, then schedule [`Due::Release`] at `release_at`.
    DriveLow { at: Time, release_at: Time },
    /// Release `DQ` (`Drive::Off`) at `at`.
    Release { at: Time },
}

impl Due {
    fn at(self) -> Time {
        match self {
            Due::DriveLow { at, .. } | Due::Release { at } => at,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Engine {
    bus: Bus,
    phase: Phase,
    seen: bool,
    dq: bool,
    /// Whether `DQ` is driven low now.
    dq_low: bool,
    /// The next scheduled drive transition on `DQ`.
    due: Option<Due>,
}

impl Engine {
    pub(crate) const fn new(bus: Bus) -> Engine {
        Engine {
            bus,
            phase: Phase::Idle,
            seen: false,
            dq: true,
            dq_low: false,
            due: None,
        }
    }

    pub(crate) fn due_at(self) -> Option<Time> {
        self.due.map(Due::at)
    }

    /// Applies the drive due at `at` and reports whether `DQ` is driven low afterwards.
    pub(crate) fn take_due(&mut self, at: Time) -> Option<bool> {
        let due = self.due?;
        if due.at() != at {
            return None;
        }
        match due {
            Due::DriveLow { release_at, .. } => {
                self.dq_low = true;
                self.due = Some(Due::Release { at: release_at });
                self.phase = match self.phase {
                    Phase::PresenceWait { since } => Phase::PresenceDrive { since },
                    Phase::ReadWaitDrive { since } => Phase::ReadDrive { since },
                    other => other,
                };
                Some(true)
            }
            Due::Release { .. } => {
                self.dq_low = false;
                self.due = None;
                self.phase = match self.phase {
                    Phase::PresenceDrive { since } => {
                        if !self.dq {
                            Phase::PresenceRelease {
                                since: since.unwrap_or(at),
                            }
                        } else {
                            Phase::Idle
                        }
                    }
                    Phase::ReadDrive { since } => {
                        if !self.dq {
                            Phase::ReadWaitRise { since }
                        } else {
                            Phase::Idle
                        }
                    }
                    other => other,
                };
                Some(false)
            }
        }
    }

    /// Resets the port when its device's supply gate releases, releasing `DQ` immediately and
    /// dropping any in-flight pulse or timer.
    pub(crate) fn supply_released(&mut self) {
        self.phase = Phase::Idle;
        self.seen = false;
        self.dq = true;
        self.dq_low = false;
        self.due = None;
    }

    pub(crate) fn edge(&mut self, at: Time, dq: bool, dev: &mut impl Target) {
        if !self.seen {
            self.seen = true;
            self.dq = dq;
            return;
        }
        if dq == self.dq {
            return;
        }
        self.dq = dq;
        if !dq {
            self.on_fall(at, dev);
        } else {
            self.on_rise(at, dev);
        }
    }

    fn on_fall(&mut self, at: Time, dev: &mut impl Target) {
        match self.phase {
            Phase::Idle => match dev.next_slot() {
                Slot::Write => {
                    self.phase = Phase::Write { since: at };
                }
                Slot::Read(false) => {
                    if let (Some(drive_at), Some(release_at)) = (
                        at.as_ps().checked_add(READ_DRIVE_DELAY_PS),
                        at.as_ps().checked_add(READ_HOLD_PS),
                    ) {
                        self.phase = Phase::ReadWaitDrive { since: at };
                        self.due = Some(Due::DriveLow {
                            at: Time::from_ps(drive_at),
                            release_at: Time::from_ps(release_at),
                        });
                    } else {
                        self.phase = Phase::ReadWaitRise { since: at };
                    }
                }
                Slot::Read(true) => {
                    self.phase = Phase::ReadWaitRise { since: at };
                }
                Slot::Ignore => {
                    self.phase = Phase::Ignore { since: at };
                }
            },
            Phase::PresenceWait { since } => {
                if since.is_none() {
                    self.phase = Phase::PresenceWait { since: Some(at) };
                }
            }
            Phase::PresenceDrive { since } => {
                if since.is_none() {
                    self.phase = Phase::PresenceDrive { since: Some(at) };
                }
            }
            Phase::PresenceRelease { .. }
            | Phase::Write { .. }
            | Phase::ReadWaitDrive { .. }
            | Phase::ReadDrive { .. }
            | Phase::ReadWaitRise { .. }
            | Phase::Ignore { .. } => {}
        }
    }

    fn on_rise(&mut self, at: Time, dev: &mut impl Target) {
        match self.phase {
            Phase::Idle => {}
            Phase::PresenceWait { .. } => {
                // Short dip before our presence pulse started; stay armed for tPDHIGH.
                self.phase = Phase::PresenceWait { since: None };
            }
            Phase::PresenceDrive { .. } => {
                // External strong pull-up overpowered our open drain; release 1 ps later.
                self.phase = Phase::Idle;
                self.schedule_release(at);
            }
            Phase::PresenceRelease { since } => {
                if at.as_ps().saturating_sub(since.as_ps()) >= RESET_MIN_PS {
                    self.finish_reset(at, dev);
                } else {
                    self.phase = Phase::Idle;
                }
            }
            Phase::Write { since } => {
                let width = at.as_ps().saturating_sub(since.as_ps());
                if width >= RESET_MIN_PS {
                    self.finish_reset(at, dev);
                } else {
                    self.phase = Phase::Idle;
                    dev.write_bit(at, width < WRITE_SAMPLE_PS);
                }
            }
            Phase::ReadWaitDrive { .. } => {
                // DQ rose before READ_DRIVE_DELAY_PS elapsed; cancel pending drive without
                // changing dq_low (still false).
                self.due = None;
                self.phase = Phase::Idle;
                dev.read_done(at);
            }
            Phase::ReadDrive { .. } => {
                // External strong pull-up overpowered our read-0 pull-down; release 1 ps later.
                self.phase = Phase::Idle;
                self.schedule_release(at);
                dev.read_done(at);
            }
            Phase::ReadWaitRise { since } => {
                let width = at.as_ps().saturating_sub(since.as_ps());
                if width >= RESET_MIN_PS {
                    self.finish_reset(at, dev);
                } else {
                    self.phase = Phase::Idle;
                    dev.read_done(at);
                }
            }
            Phase::Ignore { since } => {
                if at.as_ps().saturating_sub(since.as_ps()) >= RESET_MIN_PS {
                    self.finish_reset(at, dev);
                } else {
                    self.phase = Phase::Idle;
                }
            }
        }
    }

    fn finish_reset(&mut self, at: Time, dev: &mut impl Target) {
        if dev.reset(at)
            && let (Some(drive_at), Some(release_at)) = (
                at.as_ps().checked_add(PRESENCE_DELAY_PS),
                at.as_ps()
                    .checked_add(PRESENCE_DELAY_PS)
                    .and_then(|t| t.checked_add(PRESENCE_LOW_PS)),
            )
        {
            self.phase = Phase::PresenceWait { since: None };
            self.due = Some(Due::DriveLow {
                at: Time::from_ps(drive_at),
                release_at: Time::from_ps(release_at),
            });
            return;
        }
        self.phase = Phase::Idle;
    }

    fn schedule_release(&mut self, at: Time) {
        if self.dq_low {
            self.due = at.as_ps().checked_add(1).map(|t| Due::Release {
                at: Time::from_ps(t),
            });
        } else {
            self.due = None;
        }
    }
}

/// `DQ`, the one open-drain pin the engine drives.
impl<D: OneWireTarget> Port<D> for Engine {
    const PINS: usize = 1;

    fn drive(&self, image: &mut [Drive]) {
        image[0] = if self.dq_low { Drive::Low } else { Drive::Off };
    }

    fn due_at(&self) -> Option<Time> {
        Engine::due_at(*self)
    }

    fn take_due(&mut self, _dev: &mut Hosting<D>, _world: &World, at: Time) -> bool {
        Engine::take_due(self, at);
        false
    }

    fn input(&mut self, dev: &mut Hosting<D>, world: &World, at: Time, levels: &[bool]) {
        self.edge(at, levels[self.bus.dq], &mut Calls { dev, world });
    }

    fn supply_released(&mut self, _dev: &mut Hosting<D>) {
        Engine::supply_released(self);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    const US: u64 = 1_000_000;
    const NS: u64 = 1_000;

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Ev {
        Reset(u64),
        Write(bool),
        ReadDone,
    }

    struct Dev {
        answer_reset: bool,
        slots: VecDeque<Slot>,
        events: Vec<Ev>,
    }

    impl Dev {
        fn new(answer_reset: bool) -> Dev {
            Dev {
                answer_reset,
                slots: VecDeque::new(),
                events: Vec::new(),
            }
        }
    }

    impl Target for Dev {
        fn reset(&mut self, at: Time) -> bool {
            self.events.push(Ev::Reset(at.as_ps()));
            self.answer_reset
        }

        fn next_slot(&mut self) -> Slot {
            self.slots.front().copied().unwrap_or(Slot::Ignore)
        }

        fn write_bit(&mut self, _at: Time, bit: bool) {
            self.events.push(Ev::Write(bit));
            self.slots.pop_front();
        }

        fn read_done(&mut self, _at: Time) {
            self.events.push(Ev::ReadDone);
            self.slots.pop_front();
        }
    }

    struct Wire {
        engine: Engine,
        t: u64,
        master_low: bool,
        slave_low: bool,
    }

    impl Wire {
        fn power(dev: &mut Dev, initial_dq_high: bool) -> Wire {
            let mut wire = Wire {
                engine: Engine::new(Bus { dq: 0 }),
                t: 0,
                master_low: !initial_dq_high,
                slave_low: false,
            };
            wire.engine.edge(Time::ZERO, wire.level(), dev);
            wire
        }

        fn level(&self) -> bool {
            !self.master_low && !self.slave_low
        }

        /// Advances time to `until`, running any due drive edges in order.
        fn advance(&mut self, dev: &mut Dev, until: u64) {
            assert!(until >= self.t);
            while let Some(due) = self.engine.due_at() {
                if due.as_ps() > until {
                    break;
                }
                self.t = due.as_ps();
                if let Some(low) = self.engine.take_due(due) {
                    self.slave_low = low;
                    self.engine.edge(due, self.level(), dev);
                }
            }
            self.t = until;
        }

        fn set_master(&mut self, dev: &mut Dev, low: bool) {
            self.master_low = low;
            self.engine.edge(Time::from_ps(self.t), self.level(), dev);
        }
    }

    #[test]
    fn initial_low_rising_does_not_trigger_reset() {
        let mut dev = Dev::new(true);
        let mut wire = Wire::power(&mut dev, false);
        wire.advance(&mut dev, 600 * US);
        wire.set_master(&mut dev, false);
        assert!(dev.events.is_empty());
        assert_eq!(wire.engine.due_at(), None);
    }

    #[test]
    fn reset_pulse_threshold_and_presence_window() {
        let mut dev = Dev::new(true);
        let mut wire = Wire::power(&mut dev, true);

        // Lows at tLOW0 max (120 us), just over it (125 us), and just under RESET_MIN_PS (300 us)
        // must not trigger a reset or presence pulse.
        let mut t = 10 * US;
        for width in [120 * US, 125 * US, 299 * US, RESET_MIN_PS - 1] {
            wire.advance(&mut dev, t);
            wire.set_master(&mut dev, true);
            wire.advance(&mut dev, t + width);
            wire.set_master(&mut dev, false);
            assert!(dev.events.is_empty(), "width {width} ps must not reset");
            assert_eq!(wire.engine.due_at(), None);
            t += width + 50 * US;
        }

        // Exactly at RESET_MIN_PS (300 us): reset fires and presence pulse is 30..150 us after.
        let fall = t;
        let rise = fall + RESET_MIN_PS;
        wire.advance(&mut dev, fall);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, rise);
        wire.set_master(&mut dev, false);
        assert_eq!(dev.events, vec![Ev::Reset(rise)]);
        assert_eq!(
            wire.engine.due_at(),
            Some(Time::from_ps(rise + PRESENCE_DELAY_PS))
        );

        wire.advance(&mut dev, rise + PRESENCE_DELAY_PS - 1);
        assert!(!wire.slave_low, "still in tPDHIGH wait");
        wire.advance(&mut dev, rise + PRESENCE_DELAY_PS);
        assert!(wire.slave_low, "presence pulse started at tPDHIGH (30 us)");
        wire.advance(&mut dev, rise + PRESENCE_DELAY_PS + PRESENCE_LOW_PS - 1);
        assert!(
            wire.slave_low,
            "presence pulse still low before tPDLOW ends"
        );
        wire.advance(&mut dev, rise + PRESENCE_DELAY_PS + PRESENCE_LOW_PS);
        assert!(
            !wire.slave_low,
            "presence pulse released after tPDLOW (120 us)"
        );
        assert_eq!(wire.engine.due_at(), None);

        // Just over threshold (RESET_MIN_PS + 1), OneWire 2.3.8's 479.25 us driven low, and the
        // 479.515 us wire low on 4.7 kohm / 100 pF all fire a reset and schedule presence.
        let mut expected = vec![Ev::Reset(rise)];
        t = rise + PRESENCE_DELAY_PS + PRESENCE_LOW_PS + 50 * US;
        for width in [RESET_MIN_PS + 1, 479_250 * NS, 479_515 * NS] {
            let fall = t;
            let rise = fall + width;
            wire.advance(&mut dev, fall);
            wire.set_master(&mut dev, true);
            wire.advance(&mut dev, rise);
            wire.set_master(&mut dev, false);
            expected.push(Ev::Reset(rise));
            assert_eq!(dev.events, expected, "width {width} ps must reset");
            assert_eq!(
                wire.engine.due_at(),
                Some(Time::from_ps(rise + PRESENCE_DELAY_PS))
            );
            wire.advance(&mut dev, rise + PRESENCE_DELAY_PS + PRESENCE_LOW_PS);
            assert!(!wire.slave_low);
            t = rise + PRESENCE_DELAY_PS + PRESENCE_LOW_PS + 50 * US;
        }
    }

    #[test]
    fn write_slot_boundaries_and_reset_during_write() {
        let mut dev = Dev::new(true);
        dev.slots.extend([
            Slot::Write,
            Slot::Write,
            Slot::Write,
            Slot::Write,
            Slot::Write,
            Slot::Write,
        ]);
        let mut wire = Wire::power(&mut dev, true);

        // 29 us < 30 us -> Write-1 (DS18B20 p. 16 Fig. 14).
        wire.advance(&mut dev, 10 * US);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, 39 * US);
        wire.set_master(&mut dev, false);

        // 30 us -> Write-0 (DS18B20 p. 16 Fig. 14).
        wire.advance(&mut dev, 100 * US);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, 130 * US);
        wire.set_master(&mut dev, false);

        // 120 us (longest legal tLOW0, p. 20) -> Write-0, not reset.
        wire.advance(&mut dev, 200 * US);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, 320 * US);
        wire.set_master(&mut dev, false);

        // 125 us (just over tLOW0 max) -> still Write-0, not reset.
        wire.advance(&mut dev, 400 * US);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, 525 * US);
        wire.set_master(&mut dev, false);

        // Just under RESET_MIN_PS (299.999999 us) -> still Write-0, not reset.
        wire.advance(&mut dev, 600 * US);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, 600 * US + RESET_MIN_PS - 1);
        wire.set_master(&mut dev, false);

        // 480 us while expecting Write -> Reset without injecting a bogus 0 bit.
        wire.advance(&mut dev, 1_000 * US);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, 1_480 * US);
        wire.set_master(&mut dev, false);

        assert_eq!(
            dev.events,
            vec![
                Ev::Write(true),
                Ev::Write(false),
                Ev::Write(false),
                Ev::Write(false),
                Ev::Write(false),
                Ev::Reset(1_480 * US),
            ]
        );
    }

    #[test]
    fn read_zero_drives_before_master_release_and_handles_short_glitch() {
        let mut dev = Dev::new(true);
        dev.slots.extend([Slot::Read(false), Slot::Read(false)]);
        let mut wire = Wire::power(&mut dev, true);

        // Normal read-0: master holds 2 us (tINIT >= 1 us, p. 16-17, 20).
        let t0 = 10 * US;
        wire.advance(&mut dev, t0);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, t0 + READ_DRIVE_DELAY_PS);
        assert!(
            wire.slave_low,
            "slave drives low at 100 ns, before master releases"
        );
        wire.advance(&mut dev, t0 + 2 * US);
        wire.set_master(&mut dev, false);
        assert!(!wire.level(), "DQ stays low when master releases at 2 us");
        wire.advance(&mut dev, t0 + 15 * US);
        assert!(
            !wire.level(),
            "DQ still low at 15 us tRDV sample point (p. 17, 20)"
        );
        wire.advance(&mut dev, t0 + READ_HOLD_PS);
        assert!(!wire.slave_low);
        assert!(wire.level());
        assert_eq!(dev.events, vec![Ev::ReadDone]);

        // Sub-100 ns glitch on read-0: cancels scheduled drive without pulling DQ low.
        let t1 = 100 * US;
        wire.advance(&mut dev, t1);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, t1 + 50 * NS);
        wire.set_master(&mut dev, false);
        assert_eq!(wire.engine.due_at(), None);
        assert!(!wire.slave_low);
        assert_eq!(dev.events, vec![Ev::ReadDone, Ev::ReadDone]);
    }

    #[test]
    fn reset_during_read_zero_fires_reset_not_read_done() {
        let mut dev = Dev::new(true);
        dev.slots.push_back(Slot::Read(false));
        let mut wire = Wire::power(&mut dev, true);

        let t0 = 10 * US;
        wire.advance(&mut dev, t0);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, t0 + READ_DRIVE_DELAY_PS);
        assert!(wire.slave_low);
        wire.advance(&mut dev, t0 + READ_HOLD_PS);
        assert!(!wire.slave_low, "slave released its read-0 hold at 30 us");
        assert!(!wire.level(), "master still holds DQ low for reset");
        wire.advance(&mut dev, t0 + RESET_MIN_PS);
        wire.set_master(&mut dev, false);
        assert_eq!(dev.events, vec![Ev::Reset(t0 + RESET_MIN_PS)]);
        assert_eq!(
            wire.engine.due_at(),
            Some(Time::from_ps(t0 + RESET_MIN_PS + PRESENCE_DELAY_PS))
        );
    }

    #[test]
    fn supply_released_aborts_in_flight_drive_and_resyncs() {
        let mut dev = Dev::new(true);
        dev.slots.push_back(Slot::Read(false));
        let mut wire = Wire::power(&mut dev, true);

        let t0 = 10 * US;
        wire.advance(&mut dev, t0);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, t0 + 2 * US);
        wire.set_master(&mut dev, false);
        assert!(wire.slave_low);

        // Supply drops mid-read-0 at 10 us: port releases DQ and cancels release timer.
        wire.advance(&mut dev, t0 + 10 * US);
        wire.engine.supply_released();
        wire.slave_low = false;
        assert_eq!(wire.engine.due_at(), None);
        // Immediate input after release (as Actives::input delivers) re-syncs without read_done.
        wire.engine
            .edge(Time::from_ps(wire.t), wire.level(), &mut dev);
        assert!(dev.events.is_empty());
    }

    #[test]
    fn reset_held_across_presence_pulse_fires_another_reset() {
        let mut dev = Dev::new(true);
        let mut wire = Wire::power(&mut dev, true);

        let fall = 10 * US;
        let rise = fall + RESET_MIN_PS;
        wire.advance(&mut dev, fall);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, rise);
        wire.set_master(&mut dev, false);
        assert_eq!(dev.events, vec![Ev::Reset(rise)]);

        // Presence pulse begins at rise + 30 us; master pulls DQ low during presence and holds
        // past RESET_MIN_PS from the presence fall.
        let pd_start = rise + PRESENCE_DELAY_PS;
        wire.advance(&mut dev, pd_start);
        assert!(wire.slave_low);
        wire.advance(&mut dev, pd_start + 50 * US);
        wire.set_master(&mut dev, true);
        wire.advance(&mut dev, pd_start + PRESENCE_LOW_PS);
        assert!(!wire.slave_low, "slave released presence pulse at tPDLOW");
        assert!(!wire.level(), "master continues holding DQ low");

        let rise2 = pd_start + RESET_MIN_PS;
        wire.advance(&mut dev, rise2);
        wire.set_master(&mut dev, false);
        assert_eq!(dev.events, vec![Ev::Reset(rise), Ev::Reset(rise2)]);
        assert_eq!(
            wire.engine.due_at(),
            Some(Time::from_ps(rise2 + PRESENCE_DELAY_PS))
        );
    }
}
