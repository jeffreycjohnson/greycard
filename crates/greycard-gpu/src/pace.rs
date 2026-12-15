//! Submissions held to a time budget: the sharpen's rule (§412) for the
//! ops whose dispatches grow with the picture.
//!
//! A driver resets a GPU whose one submission runs too long
//! ([`crate::SUBMIT_BUDGET`]). The sharpen sizes each submission from
//! the rate the context last measured: what the budget holds at that
//! rate, never more than twice the work of the submission that measured
//! it, and with no rate yet a probe, timed for the next. [`cap_of`],
//! [`cap_for`], and [`rate_of`] are that rule, and the sharpen's own.
//!
//! [`Paced`] applies it to an op made of dispatches over rows of
//! workgroups (the lens blur's, the effects'). Each dispatch is cut into
//! bands of its workgroup rows, recorded into the open submission while
//! the kernels' rates say it stays under the budget, and the submission
//! is sent and timed when the next band would not fit. A band is whole
//! rows of the dispatch's own grid, each invocation the one it was in
//! the whole dispatch (the kernel adds the band's first row to its
//! invocation's), and no kernel reads within a dispatch what another of
//! its invocations writes, so the bands give the whole dispatch's result
//! to the bit.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use crate::plumbing::Uniforms;
use crate::{Context, Result};

/// The units of work a submission may hold: what `budget` holds at
/// `rate`, at most twice the `last` submission timed; with no rate
/// yet, the `probe`.
pub(crate) fn cap_of(rate: Option<f64>, last: Option<f64>, probe: f64, budget: Duration) -> f64 {
    match rate {
        None => probe,
        Some(r) => {
            let cap = cap_for(r, budget);
            last.map_or(cap, |l| cap.min(2.0 * l))
        }
    }
}

/// The units of work that fit `budget` at `rate` seconds a unit.
pub(crate) fn cap_for(rate: f64, budget: Duration) -> f64 {
    budget.as_secs_f64() / rate.max(f64::MIN_POSITIVE)
}

/// The rate a submission of `queued` units of work that took `took`
/// shows.
pub(crate) fn rate_of(took: Duration, queued: f64) -> f64 {
    took.as_secs_f64() / queued.max(1.0)
}

/// The share of the budget a kernel's first submission is sized to
/// when its rate is seeded ([`Seed`]) rather than measured: it runs
/// past the budget only if the kernel's work costs over this many
/// times the seed's a unit (a heavy pixel, the film's or the dehaze's
/// apply, against a light one's seed), and past a 2 s watchdog only at
/// 128 times.
const SEED_SHARE: f64 = 16.0;

/// The fewest units of a kernel's work whose rate seeds another
/// kernel's: about a row of workgroups across a frame of 6000. A
/// submission of less (a coarse level of a pyramid) says more of the
/// fixed costs of a submission than of its work, and would seed every
/// kernel after it slow.
const SEED_FROM: f64 = 65_536.0;

/// The slowest rate (seconds a unit of work) the context has measured
/// for any paced kernel over at least [`SEED_FROM`] units: a kernel it
/// has not timed yet starts from it instead of a probe of one row. A
/// rate read on a submission with its fixed costs in it is slower than
/// the work's own, so the seed errs long, toward smaller bands.
#[derive(Default)]
pub(crate) struct Seed(Mutex<Option<f64>>);

impl Seed {
    fn get(&self) -> Option<f64> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn saw(&self, rate: f64) {
        let mut slowest = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *slowest = Some(slowest.map_or(rate, |s| s.max(rate)));
    }
}

/// An untimed kernel's rate and last from the context's `seed`: the
/// seed's rate, and a last whose double (its cap) is
/// [`SEED_SHARE`]th of what `budget` holds at it.
fn seeded(seed: f64, budget: Duration) -> (f64, f64) {
    (seed, cap_for(seed, budget) / SEED_SHARE / 2.0)
}

/// A kernel's rate and last after a submission that held `units` of
/// its work and took `took`, `scale` times what the rates said: with
/// none `known` (a probe or a seed, each alone), its own; else scaled,
/// where its share was at least half its cap, its last the most units
/// it has had timed.
fn learned(
    known: Option<(f64, f64)>,
    took: Duration,
    units: f64,
    scale: f64,
    budget: Duration,
) -> (f64, f64) {
    match known {
        None => (rate_of(took, units), units),
        Some((rate, last)) => {
            let cap = cap_of(Some(rate), Some(last), 0.0, budget);
            if 2.0 * units >= cap {
                (rate * scale, units.max(last))
            } else {
                (rate, last)
            }
        }
    }
}

/// How a paced op's last runs were split, for the tests: its
/// submissions, those it waited for, and the longest of them.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PacedRun {
    pub submits: u32,
    pub waits: u32,
    pub longest: Duration,
}

/// What a context has learned of one paced op's kernels' speed, and
/// the tests' hold on how it splits.
#[derive(Default)]
pub(crate) struct Learned {
    /// Per kernel: seconds a unit, and the units of the submission
    /// that said so.
    rates: Mutex<Vec<Option<(f64, f64)>>>,
    /// Workgroup rows a band where not zero, each band a submission of
    /// its own: for the tests.
    forced: AtomicU32,
    /// The runs' splits since the tests last took them.
    run: Mutex<PacedRun>,
}

impl Learned {
    /// Every band `rows` workgroup rows, alone in its submission (none:
    /// as the budget holds).
    pub(crate) fn force_rows(&self, rows: Option<u32>) {
        self.forced.store(rows.unwrap_or(0), Ordering::Relaxed);
    }

    /// The splits since the last take.
    pub(crate) fn take_run(&self) -> PacedRun {
        std::mem::take(&mut *self.run.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// One paced run's open submission: its encoder and uniform slots, and
/// the units of each kernel recorded into it.
pub(crate) struct Paced<'a> {
    ctx: &'a Context,
    label: &'static str,
    learned: &'a Learned,
    budget: Duration,
    rates: Vec<Option<(f64, f64)>>,
    forced: u32,
    uniforms: Uniforms,
    encoder: wgpu::CommandEncoder,
    queued: Vec<f64>,
    /// The kernels whose rate is the [`Seed`]'s, until timed.
    seeded: Vec<bool>,
    run: PacedRun,
}

impl<'a> Paced<'a> {
    /// A run of `kernels` kernels, with `slots` uniform slots a
    /// submission (one is sent early when they run out).
    pub(crate) fn new(
        ctx: &'a Context,
        label: &'static str,
        learned: &'a Learned,
        kernels: usize,
        slots: u64,
    ) -> Self {
        let mut rates = learned
            .rates
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        rates.resize(kernels, None);
        Self {
            ctx,
            label,
            learned,
            budget: crate::SUBMIT_BUDGET,
            rates,
            forced: learned.forced.load(Ordering::Relaxed),
            uniforms: Uniforms::new(&ctx.device, label, slots.max(1)),
            encoder: ctx.encoder(label),
            queued: vec![0.0; kernels],
            seeded: vec![false; kernels],
            run: PacedRun::default(),
        }
    }

    /// The open submission's encoder, for a copy or a clear.
    pub(crate) fn encoder(&mut self) -> &mut wgpu::CommandEncoder {
        &mut self.encoder
    }

    /// The uniform slots' binding, for a bind group whose binding 0
    /// [`Paced::dispatch`] gives a slot of at a dynamic offset.
    pub(crate) fn binding(&self) -> wgpu::BindingResource<'_> {
        self.uniforms.binding()
    }

    /// A dispatch of `x` by `y` workgroups of `kernel`, `per_group`
    /// units each, through `pipeline` and `group` (binding 0 the
    /// [`Paced::binding`]), banded by workgroup rows: `params(first)` is
    /// the uniform of the band from workgroup row `first`.
    pub(crate) fn dispatch<T: bytemuck::Pod>(
        &mut self,
        kernel: usize,
        (pipeline, group): (&wgpu::ComputePipeline, &wgpu::BindGroup),
        (x, y): (u32, u32),
        per_group: f64,
        params: &dyn Fn(u32) -> T,
    ) -> Result<()> {
        if x == 0 || y == 0 {
            return Ok(());
        }
        let ctx: &Context = self.ctx;
        let queue = &ctx.queue;
        self.rows(
            kernel,
            y,
            f64::from(x) * per_group,
            &mut |encoder, uniforms, first, count| {
                let offset = uniforms.push(queue, &params(first));
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, group, &[offset]);
                pass.dispatch_workgroups(x, count, 1);
            },
        )
    }

    /// The seconds the open submission is expected to take.
    fn predicted(&self) -> f64 {
        self.queued
            .iter()
            .zip(&self.rates)
            .map(|(&u, r)| r.map_or(0.0, |(rate, _)| u * rate))
            .sum()
    }

    fn is_empty(&self) -> bool {
        self.queued.iter().all(|&u| u == 0.0)
    }

    /// The workgroup rows of `kernel`, `per_row` units each, that the
    /// open submission takes next, `left` of them to go: as many as the
    /// budget leaves room for at the kernel's rate and its cap
    /// ([`cap_of`]) allows, at least one; `None` where none fit beside
    /// what the submission holds.
    fn fit(&self, kernel: usize, (rate, last): (f64, f64), per_row: f64, left: u32) -> Option<u32> {
        let budget = self.budget.as_secs_f64();
        let cap = cap_of(Some(rate), Some(last), 0.0, self.budget) - self.queued[kernel];
        let room = (budget - self.predicted()) / rate.max(f64::MIN_POSITIVE);
        let rows = (cap.min(room) / per_row).floor();
        if rows >= 1.0 {
            Some(rows.min(f64::from(left)) as u32)
        } else if self.is_empty() {
            Some(1)
        } else {
            None
        }
    }

    /// A dispatch of `rows` rows of workgroups, each row `per_row`
    /// units of `kernel`'s work, recorded band by band:
    /// `record(encoder, uniforms, first, count)` records rows `first..
    /// first + count`. The open submission is sent and waited for
    /// before a band that would not fit it, and around a kernel's first
    /// band on the context, alone and timed for the rest: as much as
    /// [`SEED_SHARE`]th of the budget holds at the [`Seed`]'s rate, or
    /// with no seed yet one row.
    pub(crate) fn rows(
        &mut self,
        kernel: usize,
        rows: u32,
        per_row: f64,
        record: &mut dyn FnMut(&mut wgpu::CommandEncoder, &Uniforms, u32, u32),
    ) -> Result<()> {
        let per_row = per_row.max(1.0);
        let mut first = 0;
        while first < rows {
            let left = rows - first;
            if self.uniforms.is_full() {
                self.flush()?;
            }
            if self.forced == 0
                && self.rates[kernel].is_none()
                && let Some(seed) = self.ctx.pace_seed.get()
            {
                self.rates[kernel] = Some(seeded(seed, self.budget));
                self.seeded[kernel] = true;
            }
            let (count, alone) = if self.forced > 0 {
                (self.forced.min(left), true)
            } else if self.seeded[kernel] {
                if !self.is_empty() {
                    self.flush()?;
                }
                let rate = self.rates[kernel].expect("seeded");
                (self.fit(kernel, rate, per_row, left).unwrap_or(1), true)
            } else if let Some(rate) = self.rates[kernel] {
                match self.fit(kernel, rate, per_row, left) {
                    Some(n) => (n, false),
                    None => {
                        self.flush()?;
                        (self.fit(kernel, rate, per_row, left).unwrap_or(1), false)
                    }
                }
            } else {
                if !self.is_empty() {
                    self.flush()?;
                }
                (1, true)
            };
            record(&mut self.encoder, &self.uniforms, first, count);
            self.queued[kernel] += f64::from(count) * per_row;
            first += count;
            if alone {
                self.flush()?;
            }
        }
        Ok(())
    }

    /// Send the open submission, wait for it, and learn from its time:
    /// a probe's or a seeded kernel's (each alone) its rate, and the
    /// others' rates scaled by how far the submission ran from what
    /// they said. A kernel's share under half what its cap allowed says
    /// more of the fixed costs than of its units and moves no rate (as
    /// the defringe's). A kernel's last is the most units it has had
    /// timed. A kernel's rate over [`SEED_FROM`] units or more is told
    /// to the context's [`Seed`].
    pub(crate) fn flush(&mut self) -> Result<()> {
        if self.run.submits == 0 {
            // What was sent before the run (an earlier run's last
            // submission, an upload) finishes first, or its time would
            // be counted as this one's.
            self.ctx.wait()?;
        }
        let started = Instant::now();
        let encoder = std::mem::replace(&mut self.encoder, self.ctx.encoder(self.label));
        self.ctx.queue.submit(Some(encoder.finish()));
        self.ctx.wait()?;
        let took = started.elapsed();
        self.uniforms.rewind();
        self.run.submits += 1;
        self.run.waits += 1;
        self.run.longest = self.run.longest.max(took);
        if self.forced == 0 {
            let predicted = self.predicted();
            let scale = if predicted > 0.0 {
                took.as_secs_f64() / predicted
            } else {
                1.0
            };
            for (k, &units) in self.queued.iter().enumerate() {
                if units == 0.0 {
                    continue;
                }
                let seeded = std::mem::take(&mut self.seeded[k]);
                let known = self.rates[k].filter(|_| !seeded);
                self.rates[k] = Some(learned(known, took, units, scale, self.budget));
                if units >= SEED_FROM
                    && let Some((rate, _)) = self.rates[k]
                {
                    self.ctx.pace_seed.saw(rate);
                }
            }
        }
        self.queued.fill(0.0);
        Ok(())
    }

    /// Send what is left without waiting, and keep what was learned.
    pub(crate) fn submit(mut self) -> wgpu::SubmissionIndex {
        if !self.is_empty() {
            self.run.submits += 1;
        }
        let encoder = std::mem::replace(&mut self.encoder, self.ctx.encoder(self.label));
        let done = self.ctx.queue.submit(Some(encoder.finish()));
        if self.forced == 0 {
            *self.learned.rates.lock().unwrap_or_else(|e| e.into_inner()) =
                std::mem::take(&mut self.rates);
        }
        let mut run = self.learned.run.lock().unwrap_or_else(|e| e.into_inner());
        run.submits += self.run.submits;
        run.waits += self.run.waits;
        run.longest = run.longest.max(self.run.longest);
        log::debug!(
            "{} in {} submissions, the longest waited for {:.0} ms",
            self.label,
            self.run.submits,
            self.run.longest.as_secs_f64() * 1e3
        );
        done
    }
}

#[cfg(test)]
mod tests {
    use super::{SEED_SHARE, cap_for, cap_of, learned, rate_of, seeded};
    use std::time::Duration;

    /// An untimed kernel with no seed is a probe (its cap the probe's);
    /// with a seed its first cap is the seed's share of the budget.
    #[test]
    fn an_untimed_kernel_starts_from_the_probe_or_the_seed() {
        let b = Duration::from_millis(250);
        assert_eq!(cap_of(None, None, 7.0, b), 7.0);
        let seed = 1e-9;
        let (rate, last) = seeded(seed, b);
        let cap = cap_of(Some(rate), Some(last), 0.0, b);
        assert!((cap - cap_for(seed, b) / SEED_SHARE).abs() < 1.0, "{cap}");
        // At the seed's rate that is the share of the budget.
        assert!((cap * seed - 0.25 / SEED_SHARE).abs() < 1e-9);
    }

    /// A small submission after a large one does not shrink the cap:
    /// the last is the most units timed, and a share under half the
    /// cap moves nothing.
    #[test]
    fn a_small_run_after_a_large_one_keeps_the_cap() {
        let b = Duration::from_millis(250);
        // A slow rate holds a quarter second to 2.5e7 units, under
        // twice the last large run.
        let (rate, big) = (1e-8, 1e8);
        let before = cap_of(Some(rate), Some(big), 0.0, b);
        // Under half the cap: nothing moves.
        let after = learned(Some((rate, big)), Duration::from_millis(1), 1e3, 1.0, b);
        assert_eq!(after, (rate, big));
        // Over half the cap but under the last: the rate is learned,
        // the last stays the largest.
        let after = learned(Some((rate, big)), Duration::from_millis(200), 2e7, 1.0, b);
        assert_eq!(after.1, big);
        assert_eq!(cap_of(Some(after.0), Some(after.1), 0.0, b), before);
        // And a faster rate learned later is not held to the small run.
        let faster = learned(Some((rate, big)), Duration::from_millis(50), 2e7, 0.25, b);
        assert_eq!(faster.1, big);
        assert!(cap_of(Some(faster.0), Some(faster.1), 0.0, b) > 2.0 * 2e7);
        // A probe's own rate and units.
        let probe = learned(None, Duration::from_millis(2), 1e6, 1.0, b);
        assert!(
            (probe.0 - 2e-9).abs() < 1e-18 && probe.1 == 1e6,
            "{probe:?}"
        );
    }

    /// The rate of a submission is its time over its units, and the
    /// cap is the budget at that rate, no more than twice the last.
    #[test]
    fn the_cap_is_the_budget_at_the_rate_and_twice_the_last_at_most() {
        let b = Duration::from_millis(250);
        let rate = rate_of(Duration::from_millis(100), 1000.0);
        assert!((cap_for(rate, b) - 2500.0).abs() < 1e-6);
        assert!((cap_of(Some(rate), Some(1000.0), 0.0, b) - 2000.0).abs() < 1e-6);
        assert_eq!(cap_of(None, Some(1000.0), 3.0, b), 3.0);
    }
}
