//! The host's PWM input pin. It gives [`DutyTarget::duty`] each `Duty` record routed to the
//! pin.

use orbe_model::{Drive, DutyTarget, Time};

use super::native::{Env, Hosting, Port};
use crate::link::{Answers, LinkRow, RecordKind};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pin;

impl<D: DutyTarget> Port<D> for Pin {
    const PINS: usize = 0;

    fn drive(&self, _image: &mut [Drive]) {}

    fn due_at(&self) -> Option<Time> {
        None
    }

    fn take_due(&mut self, _dev: &mut Hosting<D>, _env: Env<'_>, _at: Time) -> bool {
        unreachable!("a PWM pin has nothing due")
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
            if let RecordKind::Duty { duty, .. } = &row.record.kind {
                dev.call(env, at, |device, cx| device.duty(cx, at, *duty));
            }
        }
    }
}
