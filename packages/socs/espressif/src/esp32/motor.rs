//! The two motor PWMs, MCPWM0 and MCPWM1.
//!
//! The classic ESP32's 74 registers of a unit lie where the ESP32-S3's do, with the same fields,
//! so the S3's model runs both. This file gives it the classic's clock, puts its outputs on the
//! classic's GPIO matrix signals and names what it refuses.
//!
//! `CRYPTO_PWM_CLK` is the PLL's 160 MHz here, whatever the CPU runs at. The PLL's changes of
//! rate pass over it, so the model refuses a change of the CPU clock while a timer counts, and a
//! timer started with the CPU on the crystal.
//!
//! ESP32 TRM v5.9, chapter 29, and IDF v5.5.5, `components/soc/esp32/register/soc/mcpwm_reg.h`.

use super::blocks::Refused;
use crate::s3::Tick;
use crate::s3::mcpwm::{INT_ENA, Mcpwm, SIGNALS};

pub(crate) const BASES: [u32; 2] = [0x3ff5_e000, 0x3ff6_c000];
const PARTS: [&str; 2] = ["motor PWM 0 (MCPWM0)", "motor PWM 1 (MCPWM1)"];
/// PWMxA and PWMxB of a unit's three operators.
pub(crate) const OUTPUTS: usize = 6;
/// The ticks of the PLL's 160 MHz clock.
const CLOCK: u64 = 3;

#[derive(Clone, Debug)]
pub(crate) struct Motor {
    block: Mcpwm,
    levels: [[bool; OUTPUTS]; 2],
}

/// What the S3's model calls each thing it does not run, in words.
fn named(slug: &'static str) -> &'static str {
    match slug {
        "capture" => "a capture",
        "carrier" => "the carrier",
        "clock_prescale_while_running" => "a change of the clock while a timer counts",
        "count_mode" => "a timer that counts down, or up and down",
        "dead_time" => "the dead time generator",
        "fault" | "fault_handler" => "the fault handler",
        "operator_timer" => "an operator on a fourth timer",
        "period_change_while_running" => "a period changed at once while its timer counts",
        "period_sync_update" => "a period that changes on a sync",
        "period_zero" => "a period of 0",
        "shadow_update_disabled" => "an update of the settings turned off",
        "software_force" => "an output forced by software",
        "sync" => "a sync of a timer",
        "timer_freeze" | "timer_start" | "timer_start_frozen" => "a timer frozen or stopped at 0",
        "timer_stop" => "a stop of a timer that counts",
        "toggle_action" => "an output that toggles",
        "trigger_event" => "an action on a fault or a sync",
        "update_method" => "an update that waits for a sync, or never comes",
        _ => "a setting of its own",
    }
}

impl Motor {
    pub(crate) fn new() -> Motor {
        Motor {
            block: Mcpwm::new(),
            levels: [[false; OUTPUTS]; 2],
        }
    }

    pub(crate) fn reset(&mut self, unit: usize) {
        self.block.reset(unit);
        self.levels[unit] = [false; OUTPUTS];
    }

    pub(crate) fn counts(&self, unit: usize) -> bool {
        self.block.counts_unit(unit)
    }

    pub(crate) fn settle(&mut self, now: Tick) {
        self.block.settle(now);
        if self.block.has_output() {
            for edge in self.block.take_edges_through(now) {
                let unit = usize::from(edge.signal >= SIGNALS[1]);
                self.levels[unit][usize::from(edge.signal - SIGNALS[unit])] = edge.level;
            }
        }
    }

    pub(crate) fn level(&self, unit: usize, output: usize) -> bool {
        self.levels[unit][output]
    }

    /// The next tick at which an output may change.
    pub(crate) fn next(&self) -> Option<Tick> {
        self.block.next()
    }

    pub(crate) fn read(&mut self, unit: usize, now: Tick, offset: u32) -> Option<u32> {
        self.block.read(unit, now, offset)
    }

    /// A store at `now`, with `pll` when the CPU runs from the PLL.
    pub(crate) fn write(
        &mut self,
        unit: usize,
        now: Tick,
        offset: u32,
        value: u32,
        pll: bool,
    ) -> Option<Result<(), Refused>> {
        let refused = |what| Some(Err(Refused::Setting(PARTS[unit], what)));
        if offset == INT_ENA && value != 0 {
            return refused("an interrupt");
        }
        let counted = self.counts(unit);
        match self.block.write(unit, now, offset, value, CLOCK) {
            Ok(true) if !pll && !counted && self.counts(unit) => {
                refused("a timer with the CPU on the crystal")
            }
            Ok(kept) => kept.then_some(Ok(())),
            Err(slug) => refused(named(slug)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_of_the_s3s_model_has_words() {
        let source = include_str!("../s3/mcpwm.rs");
        let model = source.split("#[cfg(test)]").next().unwrap();
        let slugs = model.split("Err(\"").skip(1);
        let slugs: Vec<_> = slugs.map(|rest| rest.split('"').next().unwrap()).collect();
        assert!(slugs.len() > 20, "{slugs:?}");
        for slug in slugs {
            assert_ne!(named(slug), "a setting of its own", "{slug}");
        }
    }
}
