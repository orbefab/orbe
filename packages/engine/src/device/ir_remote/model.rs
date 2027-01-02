//! NEC infrared remote transmitter (Holtek HT6221/HT6222, March 2, 2000; uPD6121/uPD6122
//! compatible). Carries only the on/off envelope (no 38 kHz subcarrier):
//! - `T = 562.5 us`: 9 ms mark, 4.5 ms space, 32 LSB-first bits `[addr, !addr, cmd, !cmd]`,
//!   562.5 us stop mark inside a 108 ms word; repeat 9 ms mark + 2.25 ms space + 562.5 us stop.
//! - Short presses finish their full 108 ms word (HT6221 p. 1, p. 10).
//! - Simultaneous two-key presses inhibit transmission (HT6221 p. 6, p. 9), caught by a 1 us
//!   settle window.

use orbe_model::{Cx, Device, Drives, Error, Event, Params, State, Stop, Time};

pub const UNIT_PS: u64 = 562_500_000;
pub const HDR_MARK_PS: u64 = 16 * UNIT_PS;
pub const HDR_SPACE_PS: u64 = 8 * UNIT_PS;
pub const RPT_SPACE_PS: u64 = 4 * UNIT_PS;
pub const FRAME_PERIOD_PS: u64 = 192 * UNIT_PS;
pub const SETTLE_PS: u64 = 1_000_000;

const DATA_SEGS: u8 = 67;
const REPEAT_SEGS: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Settle {
        until: Time,
        code: u8,
        held: bool,
    },
    Word {
        start: Time,
        code: u8,
        repeat: bool,
        seg: u8,
        next: Time,
        held: bool,
        queued: Option<u8>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IrRemote {
    address: u8,
    pressed: [u8; 8],
    pressed_len: u8,
    locked: bool,
    carrier: bool,
    phase: Phase,
    reached: Time,
}

impl State for IrRemote {}

impl IrRemote {
    fn later(at: Time, ps: u64) -> Time {
        Time::from_ps(at.as_ps().saturating_add(ps))
    }

    fn seg_ps(&self, code: u8, repeat: bool, seg: u8) -> u64 {
        if repeat {
            return match seg {
                0 => HDR_MARK_PS,
                1 => RPT_SPACE_PS,
                _ => UNIT_PS,
            };
        }
        match seg {
            0 => HDR_MARK_PS,
            1 => HDR_SPACE_PS,
            66 => UNIT_PS,
            s if s.is_multiple_of(2) => UNIT_PS,
            s => {
                let word = u32::from(self.address)
                    | (u32::from(!self.address) << 8)
                    | (u32::from(code) << 16)
                    | (u32::from(!code) << 24);
                if (word >> ((s - 3) / 2)) & 1 != 0 {
                    3 * UNIT_PS
                } else {
                    UNIT_PS
                }
            }
        }
    }

    fn start_word(&mut self, at: Time, code: u8, repeat: bool, held: bool) {
        self.carrier = true;
        self.phase = Phase::Word {
            start: at,
            code,
            repeat,
            seg: 0,
            next: Self::later(at, HDR_MARK_PS),
            held,
            queued: None,
        };
    }

    fn press_key(&mut self, at: Time, code: u8) {
        let len = usize::from(self.pressed_len);
        if self.pressed[..len].contains(&code) {
            return;
        }
        if len < self.pressed.len() {
            self.pressed[len] = code;
            self.pressed_len += 1;
        }
        if self.pressed_len >= 2 {
            self.locked = true;
            match &mut self.phase {
                Phase::Settle { .. } => self.phase = Phase::Idle,
                Phase::Word { held, queued, .. } => {
                    *held = false;
                    *queued = None;
                }
                Phase::Idle => {}
            }
            return;
        }
        if self.locked {
            return;
        }
        match &mut self.phase {
            Phase::Idle => {
                self.phase = Phase::Settle {
                    until: Self::later(at, SETTLE_PS),
                    code,
                    held: true,
                }
            }
            Phase::Settle { .. } => {
                self.locked = true;
                self.phase = Phase::Idle;
            }
            Phase::Word { held, queued, .. } if !*held => *queued = Some(code),
            Phase::Word { .. } => {}
        }
    }

    fn release_key(&mut self, code: u8) {
        let len = usize::from(self.pressed_len);
        if let Some(pos) = self.pressed[..len].iter().position(|&c| c == code) {
            self.pressed[pos] = self.pressed[len - 1];
            self.pressed_len -= 1;
        }
        if self.pressed_len == 0 {
            self.locked = false;
        }
        match &mut self.phase {
            Phase::Settle { code: c, held, .. } | Phase::Word { code: c, held, .. }
                if *c == code =>
            {
                *held = false
            }
            _ => {}
        }
    }
}

impl Device for IrRemote {
    const IR_EMITTER: bool = true;

    fn new(params: &Params<'_>) -> Result<IrRemote, Error> {
        let address = match params.int("address") {
            None => 0,
            Some(v) => u8::try_from(v).map_err(|_| Error("ir_remote address out of range"))?,
        };
        Ok(IrRemote {
            address,
            pressed: [0; 8],
            pressed_len: 0,
            locked: false,
            carrier: false,
            phase: Phase::Idle,
            reached: Time::ZERO,
        })
    }

    fn run_until(&mut self, _cx: &mut Cx, limit: Time) -> Option<Stop> {
        while let Some(due) = match self.phase {
            Phase::Idle => None,
            Phase::Settle { until, .. } => Some(until),
            Phase::Word { next, .. } => Some(next),
        } {
            if due > limit {
                break;
            }
            let was = self.carrier;
            match self.phase {
                Phase::Idle => unreachable!(),
                Phase::Settle { code, held, .. } => {
                    if self.locked || self.pressed_len >= 2 {
                        self.phase = Phase::Idle;
                    } else {
                        self.start_word(due, code, false, held);
                    }
                }
                Phase::Word {
                    start,
                    code,
                    repeat,
                    seg,
                    held,
                    queued,
                    ..
                } => {
                    let total = if repeat { REPEAT_SEGS } else { DATA_SEGS };
                    if seg + 1 < total {
                        let next_seg = seg + 1;
                        self.carrier = next_seg.is_multiple_of(2);
                        let next = Self::later(due, self.seg_ps(code, repeat, next_seg));
                        self.phase = Phase::Word {
                            start,
                            code,
                            repeat,
                            seg: next_seg,
                            next,
                            held,
                            queued,
                        };
                    } else if seg < total {
                        self.carrier = false;
                        let next = Self::later(start, FRAME_PERIOD_PS);
                        self.phase = Phase::Word {
                            start,
                            code,
                            repeat,
                            seg: total,
                            next,
                            held,
                            queued,
                        };
                    } else if self.locked || self.pressed_len >= 2 {
                        self.carrier = false;
                        self.phase = Phase::Idle;
                    } else if held && self.pressed_len == 1 && self.pressed[0] == code {
                        self.start_word(due, code, true, true);
                    } else if let Some(q) = queued {
                        self.start_word(
                            due,
                            q,
                            false,
                            self.pressed_len == 1 && self.pressed[0] == q,
                        );
                    } else if self.pressed_len == 1 {
                        self.start_word(due, self.pressed[0], false, true);
                    } else {
                        self.carrier = false;
                        self.phase = Phase::Idle;
                    }
                }
            }
            self.reached = due;
            if self.carrier != was {
                return Some(Stop {
                    at: due,
                    sample: false,
                    record: false,
                });
            }
        }
        self.reached = limit;
        None
    }

    fn drive(&self) -> Drives {
        Drives::OFF
    }

    fn event(&mut self, _cx: &mut Cx, at: Time, event: Event<'_>) {
        if let Event::Declared {
            name: "key",
            fields,
        } = event
            && let (Some(code), Some(down)) = (fields.int("code"), fields.bool("down"))
            && let Ok(code) = u8::try_from(code)
        {
            if down {
                self.press_key(at, code);
            } else {
                self.release_key(code);
            }
        }
    }

    fn ir_on(&self) -> bool {
        self.carrier
    }
}
