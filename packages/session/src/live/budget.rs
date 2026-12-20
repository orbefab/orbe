//! Wall-time budget for `step`, shared by live sessions and `orbe test`.
//!
//! A `step` stops once its elapsed wall time reaches the budget, reporting the simulated time
//! reached, the duration asked for, the speed relative to real time, and a hint matching where
//! it ran.

use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use crate::command::{Command, Step};
use crate::duration::Duration as SimDuration;
use crate::live::{Live, Progress};
use crate::reply::{Code, Data, Reply};

/// Wall-time budget for one `step` in a live session, well under the 2-minute command limit
/// agent harnesses commonly use, so a slow scene stops paused and reports cleanly instead of
/// hanging the caller.
pub const STEP_BUDGET: Duration = Duration::from_secs(30);

/// Default wall-time budget for one `step` line in `orbe test`. A test `step` fails on timeout
/// instead of pausing to continue, so it gets more headroom than [`STEP_BUDGET`].
pub const TEST_STEP_BUDGET: Duration = Duration::from_secs(120);

/// Where a `step` runs, which decides the hint `step_timeout` gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepTimeoutHint {
    /// A live session that stays paused at the reached time.
    Session,
    /// An `orbe test` run, whose session ends with the failed test.
    Test,
}

impl Live {
    /// Runs `command` with a wall-time `budget` on `step`. `during` runs after each slice of a
    /// `step` with the slice's progress and elapsed wall time; returning `Break` stops the step
    /// as `cancelled` before checking `budget`. When `elapsed >= budget` while the step is still
    /// running, the step stops with `step_timeout`, reporting the reached time, the asked time,
    /// the speed relative to real time, and a hint matching `hint`.
    pub fn run_with_budget(
        &mut self,
        command: &Command,
        budget: Duration,
        hint: StepTimeoutHint,
        during: &mut dyn FnMut(&Progress, Duration) -> ControlFlow<()>,
    ) -> Reply {
        let started = matches!(command, Command::Step(_)).then(wall);
        let mut timed_out: Option<(u64, u64, Duration)> = None;
        let mut reply = self.run_with(command, &mut |progress| {
            let elapsed = started.map_or(Duration::ZERO, |at| wall().duration_since(at));
            if during(progress, elapsed).is_break() {
                return ControlFlow::Break(());
            }
            if started.is_some() && elapsed >= budget {
                timed_out = Some((progress.from_ps, progress.end_ps, elapsed));
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        if let (Command::Step(step), Some((from_ps, end_ps, elapsed))) = (command, timed_out) {
            say_step_timeout(&mut reply, step, from_ps, end_ps, budget, elapsed, hint);
        }
        if hint == StepTimeoutHint::Test {
            drop_snapshot_hint(&mut reply);
        }
        reply
    }
}

/// A test prints no `snapshot`, so an unmet `--until` in a test file says to check the circuit
/// and not to run one.
fn drop_snapshot_hint(reply: &mut Reply) {
    if let Some(error) = &mut reply.error
        && error.code == Code::UntilTimeout
    {
        error.hint = error
            .hint
            .replace(" with `snapshot`", "")
            .replace(" with snapshot.", ".");
    }
}

/// Parses a debug-only `ORBE_TEST_STEP_BUDGET` override, falling back to `default`.
/// A release build ignores it.
pub fn test_step_budget(text: Option<&str>, default: Duration) -> Duration {
    #[cfg(not(debug_assertions))]
    {
        let _ = text;
        default
    }
    #[cfg(debug_assertions)]
    {
        text.and_then(|value| SimDuration::parse(value).ok())
            .map(|duration| Duration::from_nanos(duration.as_ps() / 1000))
            .filter(|duration| !duration.is_zero())
            .unwrap_or(default)
    }
}

/// Turns a `cancelled` step reply into `step_timeout` with the reached time, asked time, speed
/// relative to real time, and a hint for the caller's context.
fn say_step_timeout(
    reply: &mut Reply,
    step: &Step,
    from_ps: u64,
    end_ps: u64,
    budget: Duration,
    elapsed: Duration,
    hint: StepTimeoutHint,
) {
    let Some(error) = &mut reply.error else {
        return;
    };
    if error.code != Code::Cancelled {
        return;
    }
    let reached_ps = reply.t_ps;
    let advanced_ps = reached_ps.saturating_sub(from_ps);
    let remaining_ps = end_ps.saturating_sub(reached_ps);
    let reached = crate::duration::ms_text(reached_ps);
    let remaining = crate::duration::ms_text(remaining_ps);
    let budget_ps = u64::try_from(budget.as_nanos())
        .unwrap_or(u64::MAX)
        .saturating_mul(1000);
    let budget_shown = SimDuration::from_ps(budget_ps);
    let pace = format_pace(elapsed, advanced_ps);
    let pace_note = if pace.is_empty() {
        String::new()
    } else {
        format!(" ({pace})")
    };
    error.code = Code::StepTimeout;
    match step {
        Step::For(asked) => {
            let asked_part = if from_ps == 0 {
                format!("asked for {asked}")
            } else {
                format!(
                    "{} of the {asked} asked",
                    crate::duration::ms_text(advanced_ps)
                )
            };
            error.message = format!(
                "step stopped at t={reached} ({asked_part}) after the {budget_shown} wall-time limit{pace_note}"
            );
            error.hint = match hint {
                StepTimeoutHint::Session => format!(
                    "the session is paused at t={reached}; run `orbe step {remaining}` to step the rest"
                ),
                StepTimeoutHint::Test => {
                    "run `orbe test --step-timeout <duration>` for a longer limit, or shorten the step"
                        .into()
                }
            };
        }
        Step::Until { condition, timeout } => {
            let asked_part = if from_ps == 0 {
                format!("timeout {timeout}")
            } else {
                format!(
                    "{} of the {timeout} timeout",
                    crate::duration::ms_text(advanced_ps)
                )
            };
            let cond = shell_condition(&condition.to_string());
            error.message = format!(
                "step --until stopped at t={reached} ({asked_part}) after the {budget_shown} wall-time limit{pace_note}"
            );
            error.hint = match hint {
                StepTimeoutHint::Session => format!(
                    "the condition was not met yet and the session is paused at t={reached}; run `orbe step --until {cond} --timeout {remaining}` to keep waiting"
                ),
                StepTimeoutHint::Test => {
                    "the condition was not met yet; run `orbe test --step-timeout <duration>` for a longer limit, or check the circuit"
                        .into()
                }
            };
        }
    }
}

/// How fast the scene simulated over one step relative to real time.
fn format_pace(elapsed: Duration, sim_ps: u64) -> String {
    let wall_secs = elapsed.as_secs_f64();
    let sim_secs = sim_ps as f64 / 1e12;
    if sim_secs <= 0.0 || wall_secs <= 0.0 {
        return String::new();
    }
    if wall_secs >= sim_secs {
        format!(
            "{}x slower than real time",
            format_factor(wall_secs / sim_secs)
        )
    } else {
        let faster = sim_secs / wall_secs;
        if (faster * 10.0).round() <= 10.0 {
            "at 1x real time".into()
        } else {
            format!("{}x faster than real time", format_factor(faster))
        }
    }
}

/// The least wall time a run takes before it shows its speed. A shorter run keeps no one
/// waiting, and its speed is mostly the time each command takes to start.
pub const SPEED_SHOWN_AFTER: Duration = Duration::from_secs(1);

/// Simulated time over wall time for a run of `sim_ps` that took `wall`, when it took at least
/// [`SPEED_SHOWN_AFTER`] and ran below real time, the comfort bar. A speed that shows as 1.00x
/// is real time.
pub fn below_real_time(sim_ps: u64, wall: Duration) -> Option<f64> {
    if wall < SPEED_SHOWN_AFTER || sim_ps == 0 {
        return None;
    }
    let speed = sim_ps as f64 / 1e12 / wall.as_secs_f64();
    (speed < 0.995).then_some(speed)
}

/// A speed below real time as `0.054x real time`, to two significant digits.
pub fn real_time_text(speed: f64) -> String {
    let mut places = 2;
    let mut scale = 0.1;
    while speed < scale && places < 6 {
        places += 1;
        scale /= 10.0;
    }
    format!("{speed:.places$}x real time")
}

/// The line a CLI prints on stderr for a reply whose run was below real time, such as
/// `ran at 0.054x real time`, or `played at` for what `play` ran up to a `pause`.
pub fn speed_note(reply: &Reply) -> Option<String> {
    let speed = reply.pace?;
    let verb = match reply.data {
        Data::Paced { .. } => "played",
        _ => "ran",
    };
    Some(format!("{verb} at {}", real_time_text(speed)))
}

/// Rounds a speed ratio to a whole number (at 10x and up, or exact whole numbers) or one decimal.
fn format_factor(ratio: f64) -> String {
    let tenths = (ratio * 10.0).round() as u64;
    if tenths >= 100 {
        format!("{}", ratio.round() as u64)
    } else if tenths.is_multiple_of(10) {
        format!("{}", tenths / 10)
    } else {
        format!("{}.{}", tenths / 10, tenths % 10)
    }
}

/// Quotes a condition for a shell when it holds characters a shell interprets, such as `>`, `(`
/// or `"`. Plain conditions such as `@led1 lit` stay unquoted.
fn shell_condition(text: &str) -> String {
    let needs_quotes = text.bytes().any(|b| {
        matches!(
            b,
            b'"' | b'\''
                | b'<'
                | b'>'
                | b'('
                | b')'
                | b';'
                | b'&'
                | b'|'
                | b'$'
                | b'`'
                | b'\\'
                | b'*'
                | b'?'
                | b'['
                | b']'
                | b'#'
                | b'~'
                | b'!'
        )
    });
    if !needs_quotes {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "wall-time step budget stops a slow step instead of hanging"
)]
fn wall() -> Instant {
    Instant::now()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reply::{Data, Error, State};

    #[test]
    fn pace_rounds_to_whole_or_one_decimal() {
        assert_eq!(
            format_pace(Duration::from_secs(30), 937_500_000_000),
            "32x slower than real time"
        );
        assert_eq!(
            format_pace(Duration::from_secs(30), 1_157_000_000_000),
            "26x slower than real time"
        );
        assert_eq!(
            format_pace(Duration::from_secs(30), 20_000_000_000_000),
            "1.5x slower than real time"
        );
        assert_eq!(
            format_pace(Duration::from_secs(30), 15_000_000_000_000),
            "2x slower than real time"
        );
        assert_eq!(
            format_pace(Duration::from_secs(30), 3_010_000_000_000),
            "10x slower than real time"
        );
        assert_eq!(
            format_pace(Duration::from_secs(30), 60_000_000_000_000),
            "2x faster than real time"
        );
    }

    #[test]
    fn shell_condition_quotes_only_when_needed() {
        assert_eq!(shell_condition("@led1 lit"), "@led1 lit");
        assert_eq!(shell_condition("no diagnostics"), "no diagnostics");
        assert_eq!(shell_condition("@led1.i > 5mA"), "'@led1.i > 5mA'");
        assert_eq!(
            shell_condition("serial contains \"ready\""),
            "'serial contains \"ready\"'"
        );
    }

    #[test]
    fn a_run_shows_its_speed_only_below_real_time_and_past_a_second() {
        let second = 1_000_000_000_000;
        assert_eq!(
            below_real_time(second / 2, Duration::from_secs(1)),
            Some(0.5)
        );
        assert_eq!(below_real_time(second, Duration::from_secs(1)), None);
        assert_eq!(below_real_time(second * 2, Duration::from_secs(1)), None);
        assert_eq!(
            below_real_time(second / 100, Duration::from_millis(999)),
            None
        );
        assert_eq!(below_real_time(0, Duration::from_secs(5)), None);
        assert_eq!(
            below_real_time(second * 99, Duration::from_secs(100)),
            Some(0.99)
        );
        assert_eq!(
            below_real_time(second * 996, Duration::from_secs(1000)),
            None
        );
    }

    #[test]
    fn speed_reads_to_two_significant_digits() {
        assert_eq!(real_time_text(0.84), "0.84x real time");
        assert_eq!(real_time_text(0.4), "0.40x real time");
        assert_eq!(real_time_text(0.0539), "0.054x real time");
        assert_eq!(real_time_text(0.139), "0.14x real time");
        assert_eq!(real_time_text(0.00123), "0.0012x real time");
        // An exact tie rounds to the even digit. The site's card writes the same.
        assert_eq!(real_time_text(0.125), "0.12x real time");
        assert_eq!(real_time_text(0.625), "0.62x real time");
    }

    #[test]
    fn a_step_ran_and_play_played() {
        let mut reply = Reply {
            session: "a".into(),
            t_ps: 0,
            state: State::Paused,
            data: Data::None,
            error: None,
            previous_crash: None,
            pace: None,
        };
        assert_eq!(speed_note(&reply), None);
        reply.pace = Some(0.054);
        assert_eq!(speed_note(&reply).unwrap(), "ran at 0.054x real time");
        reply.data = Data::Paced {
            playing: false,
            played: None,
        };
        assert_eq!(speed_note(&reply).unwrap(), "played at 0.054x real time");
    }

    #[test]
    fn default_budgets_are_30s_for_sessions_and_120s_for_tests() {
        assert_eq!(STEP_BUDGET, Duration::from_secs(30));
        assert_eq!(TEST_STEP_BUDGET, Duration::from_secs(120));
    }

    #[test]
    fn test_timeout_hint_names_step_timeout_flag() {
        let mut reply = Reply {
            session: "tests/slow.test".into(),
            t_ps: 25_000_000_000,
            state: State::Paused,
            data: Data::None,
            error: Some(Error::new(Code::Cancelled, "cancelled", "")),
            previous_crash: None,
            pace: None,
        };
        let step = Step::For(SimDuration::from_ms(3_000));
        say_step_timeout(
            &mut reply,
            &step,
            0,
            3_000_000_000_000,
            TEST_STEP_BUDGET,
            TEST_STEP_BUDGET,
            StepTimeoutHint::Test,
        );
        let error = reply.error.unwrap();
        assert_eq!(error.code, Code::StepTimeout);
        assert_eq!(
            error.message,
            "step stopped at t=25ms (asked for 3s) after the 120s wall-time limit (4800x slower than real time)"
        );
        assert!(error.hint.contains("--step-timeout"), "{}", error.hint);
    }

    #[test]
    fn an_unmet_until_in_a_test_names_no_snapshot() {
        let until = |hint: &str| Reply {
            session: "tests/slow.test".into(),
            t_ps: 5_000_000_000,
            state: State::Paused,
            data: Data::None,
            error: Some(Error::new(Code::UntilTimeout, "not met", hint)),
            previous_crash: None,
            pace: None,
        };
        for (hint, left) in [
            (
                "step longer with `--timeout`, or check the circuit with `snapshot`; a note",
                "step longer with `--timeout`, or check the circuit; a note",
            ),
            (
                "`@led1` carries 1mA. It needs 2mA. Check the circuit with snapshot.",
                "`@led1` carries 1mA. It needs 2mA. Check the circuit.",
            ),
        ] {
            let mut reply = until(hint);
            drop_snapshot_hint(&mut reply);
            assert_eq!(reply.error.unwrap().hint, left);
        }
        let mut other = until("check the circuit with `snapshot`");
        other.error.as_mut().unwrap().code = Code::ExpectFailed;
        drop_snapshot_hint(&mut other);
        assert_eq!(
            other.error.unwrap().hint,
            "check the circuit with `snapshot`"
        );
    }
}
