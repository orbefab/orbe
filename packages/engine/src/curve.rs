//! What a value averaged over an accepted step, read from its values at the points the run has.
//!
//! The solver steps on the polynomial through its last points, so a step may be long while a value
//! bends well inside it. The straight line between its two ends then misses the average by a share
//! of the bend. So an average takes the polynomial through the step's ends and up to two points
//! before them. A restart solve may move any value, so no point before one counts, and the step
//! after one is a straight line. It reads the points alone, so it moves no step.

use orbe_model::Time;

/// How many points before a step's start are kept. More than a step reads, for one a breakpoint or
/// a chip cut short puts a point close by, which says little of a much longer step.
pub(crate) const KEPT: usize = 3;

/// When the points before the last one were, since the last restart.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Curve {
    /// ps, the newest first.
    times: [u64; KEPT],
    known: usize,
}

/// How far a value's average over one step is from the middle of its two ends.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Bend {
    /// Which of the kept points it reads.
    points: [usize; 2],
    /// Its weight on how much the value moved in the step, from the first point to the step's
    /// start, and from the second point to the first.
    weights: [f64; 3],
}

impl Curve {
    /// A step from `at` was taken, so `at` is before the last point.
    pub(crate) fn passed(&mut self, at: Time) {
        self.times.rotate_right(1);
        self.times[0] = at.as_ps();
        self.known = (self.known + 1).min(KEPT);
    }

    /// The last point restarted.
    pub(crate) fn restarted(&mut self) {
        self.known = 0;
    }

    /// The bend of a step from the last point, at `from`, to `to`. A point counts when it is at
    /// least half the step before `from`, and the next when it is half as far again before that.
    pub(crate) fn bend(&self, from: Time, to: Time) -> Bend {
        let step = to.as_ps() - from.as_ps();
        let behind = |k: usize| from.as_ps() - self.times[k];
        let first = (0..self.known).find(|&k| 2 * behind(k) >= step);
        let Some(first) = first.filter(|_| step > 0) else {
            return Bend::default();
        };
        let second = (first + 1..self.known).find(|&k| 2 * behind(k) >= 3 * behind(first));
        // In Newton's form through the end `h`, 0, `-p` and `-q`, the second difference stands on
        // `t (t - h)`, whose average is `-h^2 / 6`, and the third on `t (t - h) (t + p)`, whose
        // average is `-h^2 (h / 12 + p / 6)`.
        let (h, p) = (step as f64, behind(first) as f64);
        let over = h * h / 6.0;
        let (third, gap, q) = match second {
            Some(k) => {
                let q = behind(k) as f64;
                (h * h * (h / 12.0 + p / 6.0) / (h + q), q - p, q)
            }
            None => (0.0, 1.0, 1.0),
        };
        let (newer, older) = ((over + third) / (h + p), third / q);
        Bend {
            points: [first, second.unwrap_or(first)],
            weights: [-newer / h, (newer + older) / p, -older / gap],
        }
    }
}

impl Bend {
    /// For a value that ran from `from` to `to`, with `before` its values at the kept points, the
    /// newest first. 0 for a value that stood still.
    #[inline]
    pub(crate) fn of(&self, before: &[f64; KEPT], from: f64, to: f64) -> f64 {
        match self.straight() {
            true => 0.0,
            false => self.through(self.points.map(|k| before[k]), from, to),
        }
    }

    /// Whether each point it reads is one of the newest `known`.
    pub(crate) fn within(&self, known: usize) -> bool {
        self.straight() || self.points.iter().all(|&k| k < known)
    }

    /// It reads no point, so the step is a straight line.
    fn straight(&self) -> bool {
        self.weights[0] == 0.0
    }

    /// [`Self::of`] a value that was `first` and `second` at the two points it reads.
    #[inline]
    fn through(&self, [first, second]: [f64; 2], from: f64, to: f64) -> f64 {
        self.weights[0] * (to - from)
            + self.weights[1] * (from - first)
            + self.weights[2] * (first - second)
    }
}

/// The rows of values at the last points, and when they were.
#[derive(Clone, Debug)]
pub(crate) struct Averaged<T> {
    curve: Curve,
    /// The newest first.
    rows: [Vec<T>; KEPT],
}

impl<T> Default for Averaged<T> {
    fn default() -> Averaged<T> {
        Averaged {
            curve: Curve::default(),
            rows: [Vec::new(), Vec::new(), Vec::new()],
        }
    }
}

impl<T: Copy + Into<f64>> Averaged<T> {
    /// The last point restarted.
    pub(crate) fn restarted(&mut self) {
        self.curve.restarted();
    }

    /// Takes the step from the last point, just after which the values were `left`, to `right`.
    /// `add` gets each sum with its value's two ends and how far its average is from their middle.
    #[inline]
    pub(crate) fn add<S>(
        &self,
        sums: &mut [S],
        (from, left): (Time, &[T]),
        (to, right): (Time, &[T]),
        add: impl Fn(&mut S, f64, f64, f64),
    ) {
        debug_assert_eq!(sums.len(), left.len());
        debug_assert_eq!(sums.len(), right.len());
        let bend = self.curve.bend(from, to);
        let ends = sums.iter_mut().zip(left).zip(right);
        if bend.straight() {
            for ((sum, &a), &b) in ends {
                add(sum, a.into(), b.into(), 0.0);
            }
            return;
        }
        let [first, second] = bend.points.map(|k| &self.rows[k]);
        for ((((sum, &a), &b), &first), &second) in ends.zip(first).zip(second) {
            let (a, b) = (a.into(), b.into());
            add(sum, a, b, bend.through([first.into(), second.into()], a, b));
        }
    }

    /// A step from `at` was taken, with `left` the values just after it.
    pub(crate) fn passed(&mut self, at: Time, left: Vec<T>) {
        self.curve.passed(at);
        self.rows.rotate_right(1);
        self.rows[0] = left;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cubic(t: f64) -> f64 {
        2.0 + 3.0 * t - 0.5 * t * t + 0.25 * t * t * t
    }

    /// The average of [`cubic`] from `a` to `b`.
    fn average(a: f64, b: f64) -> f64 {
        let sum = |t: f64| 2.0 * t + 1.5 * t * t - t * t * t / 6.0 + t * t * t * t / 16.0;
        (sum(b) - sum(a)) / (b - a)
    }

    /// The average over each step of a run on `times`, ps, that restarts at `restarts`.
    fn averages(times: &[u64], restarts: &[u64], of: impl Fn(f64) -> f64) -> Vec<f64> {
        let mut rows = Averaged::default();
        let mut found = Vec::new();
        for pair in times.windows(2) {
            let [from, to] = [pair[0], pair[1]].map(Time::from_ps);
            let [left, right] = [pair[0], pair[1]].map(|t| vec![of(t as f64)]);
            if restarts.contains(&pair[0]) {
                rows.restarted();
            }
            let mut mean = [0.0];
            rows.add(
                &mut mean,
                (from, &left),
                (to, &right),
                |mean, a, b, bend| {
                    *mean = 0.5 * (a + b) + bend;
                },
            );
            found.push(mean[0]);
            rows.passed(from, left);
        }
        found
    }

    #[test]
    fn a_cubic_s_average_is_exact_from_the_third_step_on() {
        let times = [0, 3, 5, 9, 12, 14, 20];
        let got = averages(&times, &[], cubic);
        for (k, pair) in times.windows(2).enumerate().skip(2) {
            let want = average(pair[0] as f64, pair[1] as f64);
            assert!((got[k] - want).abs() <= 1e-12 * want.abs(), "step {k}");
        }
        // The first step is a line, and the second a parabola.
        assert_eq!(got[0], (cubic(0.0) + cubic(3.0)) / 2.0);
        let square = averages(&times, &[], |t| t * t);
        assert!((square[1] - (125.0 - 27.0) / 6.0).abs() < 1e-12);
    }

    #[test]
    fn a_value_that_stands_still_averages_itself() {
        for value in [0.0, 0.1, -3.7e-9] {
            for mean in averages(&[0, 3, 5, 9, 12], &[], |_| value) {
                assert_eq!(mean.to_bits(), value.to_bits());
            }
        }
    }

    #[test]
    fn no_step_reads_a_point_before_a_restart() {
        let times = [0, 3, 5, 9, 12, 14];
        let jump = |t: f64| if t < 5.0 { 1e6 } else { 1.0 + t };
        let got = averages(&times, &[5], jump);
        for (k, want) in [(2, 8.0), (3, 11.5), (4, 14.0)] {
            assert!((got[k] - want).abs() < 1e-12, "step {k}: {}", got[k]);
        }
    }

    /// A point 1 ps before a step of 1000 ps says nothing of how the value bends over the step.
    #[test]
    fn a_step_reads_past_a_point_too_close_to_it() {
        let times = [0, 700, 1_400, 1_401, 2_401];
        let got = averages(&times, &[], cubic);
        let want = average(1_401.0, 2_401.0);
        assert!((got[3] - want).abs() <= 1e-12 * want, "{} {want}", got[3]);
        let close = averages(&[0, 1, 1_001], &[], cubic);
        assert_eq!(close[1], (cubic(1.0) + cubic(1_001.0)) / 2.0);
    }
}
