//! The guard of the full journal against a loop — **stage E125, task T-125-3** (решение 208.265,
//! ТЗ Э125 п. 7).
//!
//! A failure in a loop — an operation refused a thousand times a second — would fill the file
//! with one line repeated. Three layers stand between the ring and the disk, in this order, and
//! the limit of the files ([`super::disk::PART_BYTES`], two parts) stands behind all of them and
//! does not depend on any:
//!
//! 1. **The fold.** Consecutive entries with the same pair (operation, code) are one line:
//!    «×N, first–last».
//! 2. **The rate.** Every operation may write [`BURST`] lines at once, then not more often than
//!    one in [`RATE_GAP_MS`]; the lines it holds back are counted and the next line it writes says
//!    how many.
//! 3. **The storm.** More than [`STORM_LINES`] lines in [`STORM_WINDOW_MS`] — and the disk stops
//!    taking lines until [`QUIET_MS`] pass without one; then one line says «storm, operation X,
//!    suppressed N». The ring in memory goes on as before: the letter to the author still has the
//!    last of it.
//!
//! All of it runs on the UI thread, inside the flush of the full journal, over entries already in
//! the ring — nothing here touches the input thread. Time is the clock of the ring
//! ([`super::Event::at_ms`]), so a test can feed a storm of a day in a second.

use std::collections::{HashMap, VecDeque};

use super::{Event, Operation};

/// Lines an operation may write at once — «на операцию 20 записей сразу».
pub const BURST: u32 = 20;

/// After the burst, one line of an operation in this many milliseconds — «дальше не чаще 1 в
/// секунду».
pub const RATE_GAP_MS: u32 = 1000;

/// More lines than this in [`STORM_WINDOW_MS`] are a storm — «больше 200 строк в минуту».
pub const STORM_LINES: usize = 200;

/// The window of [`STORM_LINES`].
pub const STORM_WINDOW_MS: u32 = 60_000;

/// The silence that ends a storm — «запись на диск стоит до 60 с тишины».
pub const QUIET_MS: u32 = 60_000;

/// What the guard lets through to the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    /// One line of an entry — or of a run of equal entries.
    Line {
        /// The first entry of the run.
        first: Event,
        /// How many entries the run holds — one when nothing was folded.
        count: u32,
        /// The moment of the last entry of the run, on the clock of the ring.
        last_at: u32,
        /// Lines of this operation the rate held back before this one.
        held_back: u32,
    },
    /// A storm is over: one line for all it swallowed.
    Storm {
        /// The operation that came most often during it.
        operation: Operation,
        /// Entries it swallowed.
        suppressed: u64,
        /// Its first and last moment, on the clock of the ring.
        first_at: u32,
        /// See `first_at`.
        last_at: u32,
    },
}

/// A run of equal pairs not yet written.
#[derive(Clone, Copy, Debug)]
struct Run {
    first: Event,
    count: u32,
    last_at: u32,
}

/// A storm under way.
#[derive(Debug)]
struct Storm {
    suppressed: u64,
    first_at: u32,
    last_at: u32,
    by_operation: HashMap<u16, u64>,
}

/// The three layers. One per session of the full journal, on the UI thread.
#[derive(Debug, Default)]
pub struct Limiter {
    run: Option<Run>,
    /// The rate: per operation, the theoretical moment of its next line (the virtual scheduling of
    /// the generic cell rate algorithm) and the lines held back since its last one.
    rate: HashMap<u16, (u32, u32)>,
    /// The moments of the lines written within the last [`STORM_WINDOW_MS`], oldest first.
    window: VecDeque<u32>,
    storm: Option<Storm>,
}

impl Limiter {
    /// A guard with nothing seen.
    pub fn new() -> Self {
        Self::default()
    }

    /// One entry of the ring, in the order of the ring.
    pub fn push(&mut self, event: Event, out: &mut Vec<Out>) {
        if let Some(run) = &mut self.run
            && run.first.operation == event.operation
            && run.first.code == event.code
        {
            run.count = run.count.saturating_add(1);
            run.last_at = event.at_ms;
            return;
        }
        if let Some(run) = self.run.take() {
            self.emit(run, out);
        }
        self.run = Some(Run {
            first: event,
            count: 1,
            last_at: event.at_ms,
        });
    }

    /// The look of the timer: the run under way is written (a loop of one pair is one line per
    /// look, not one per entry), and a storm that has been quiet for [`QUIET_MS`] by `now_ms` ends
    /// with its line.
    pub fn flush(&mut self, now_ms: u32, out: &mut Vec<Out>) {
        if let Some(run) = self.run.take() {
            self.emit(run, out);
        }
        if let Some(storm) = &self.storm
            && now_ms.saturating_sub(storm.last_at) >= QUIET_MS
        {
            self.end_storm(out);
        }
    }

    /// The last flush before a sleep, the end of the session or a crash: everything held is
    /// written, a storm under way included.
    pub fn finish(&mut self, out: &mut Vec<Out>) {
        if let Some(run) = self.run.take() {
            self.emit(run, out);
        }
        if self.storm.is_some() {
            self.end_storm(out);
        }
    }

    fn end_storm(&mut self, out: &mut Vec<Out>) {
        let Some(storm) = self.storm.take() else {
            return;
        };
        let operation = storm
            .by_operation
            .iter()
            .max_by_key(|&(index, count)| (*count, core::cmp::Reverse(*index)))
            .map_or(Operation::JOURNAL_WRITE_REFUSED, |(index, _)| {
                Operation::from_index(u32::from(*index))
            });
        out.push(Out::Storm {
            operation,
            suppressed: storm.suppressed,
            first_at: storm.first_at,
            last_at: storm.last_at,
        });
        self.window.clear();
    }

    fn emit(&mut self, run: Run, out: &mut Vec<Out>) {
        let at = run.first.at_ms;
        let index = run.first.operation.index();

        // The third layer, first: a storm under way swallows everything until the silence.
        if let Some(storm) = &mut self.storm {
            if at.saturating_sub(storm.last_at) < QUIET_MS {
                storm.suppressed += u64::from(run.count);
                storm.last_at = storm.last_at.max(run.last_at);
                *storm.by_operation.entry(index).or_default() += u64::from(run.count);
                return;
            }
            self.end_storm(out);
        }

        // The second layer: [`BURST`] at once, then one in [`RATE_GAP_MS`].
        let (next, held) = self.rate.entry(index).or_insert((at, 0));
        let scheduled = (*next).max(at);
        if scheduled - at > (BURST - 1) * RATE_GAP_MS {
            *held = held.saturating_add(run.count);
            return;
        }
        *next = scheduled.saturating_add(RATE_GAP_MS);
        let held_back = core::mem::take(held);

        // The third layer: more than [`STORM_LINES`] in the window.
        while self
            .window
            .front()
            .is_some_and(|&front| at.saturating_sub(front) >= STORM_WINDOW_MS)
        {
            self.window.pop_front();
        }
        if self.window.len() >= STORM_LINES {
            let mut by_operation = HashMap::new();
            by_operation.insert(index, u64::from(run.count));
            self.storm = Some(Storm {
                suppressed: u64::from(run.count),
                first_at: at,
                last_at: run.last_at,
                by_operation,
            });
            return;
        }
        self.window.push_back(at);

        out.push(Out::Line {
            first: run.first,
            count: run.count,
            last_at: run.last_at,
            held_back,
        });
    }
}
