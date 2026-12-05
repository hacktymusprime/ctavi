//! Resolved root-argument comparisons for the opt-in indirect binding census.
//! Values remain process-local; only aggregate classifications are logged.

use crate::root_args::{Arguments, Changes};
#[cfg(test)]
use crate::root_args::Kind;
use super::{Call, Run, Verdict};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub(crate) fn on() -> bool {
    crate::asked_for!("CTAVI_INDIRECT_RESOLVED_STATS") && !super::on()
}

#[derive(Clone, Copy)]
struct Previous {
    call: Call,
    epoch: u64,
    list: usize,
    root: usize,
    heaps: [usize; 2],
    length: u64,
}

impl Previous {
    fn matches(&self, run: &Run, list: usize) -> bool {
        self.list == list && self.call.calls == run.calls && self.call.kind == run.kind
            && self.call.pipeline == run.pipeline && self.call.rebinds == run.rebinds
            && self.call.buffer == run.buffer && self.call.step == run.step
            && self.call.at + u64::from(self.call.step) == run.next() && self.epoch == run.epoch
    }
}

#[derive(Default)]
pub(crate) struct Track {
    pub(crate) capturing: bool,
    pub(crate) heaps: [usize; 2],
    pub(crate) arguments: Arguments,
    previous_arguments: Arguments,
    previous: Option<Previous>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Totals {
    pairs: u64,
    state: u64,
    epoch: u64,
    layout: u64,
    tables: u64,
    constants: u64,
    descriptors: u64,
    candidates: u64,
    identical: u64,
    adjacent: u64,
    run_starts: u64,
    max_run: u64,
}

impl Totals {
    fn add(&mut self, other: Self) {
        self.pairs += other.pairs;
        self.state += other.state;
        self.epoch += other.epoch;
        self.layout += other.layout;
        self.tables += other.tables;
        self.constants += other.constants;
        self.descriptors += other.descriptors;
        self.candidates += other.candidates;
        self.identical += other.identical;
        self.adjacent += other.adjacent;
        self.run_starts += other.run_starts;
        self.max_run = self.max_run.max(other.max_run);
    }
}

#[derive(Default)]
struct Census {
    all: Totals,
    pipelines: HashMap<String, Totals>,
    overflow: Totals,
}

fn census() -> &'static Mutex<Census> {
    static CENSUS: OnceLock<Mutex<Census>> = OnceLock::new();
    CENSUS.get_or_init(Mutex::default)
}

fn compare(before: &Previous, current: &Previous, run: &Run, changes: Changes) -> Totals {
    let state = before.root != current.root || before.heaps != current.heaps;
    let epoch = !run.settled || current.call.epoch != run.epoch || current.epoch != current.call.epoch;
    let candidate = !(state || epoch || changes.layout || changes.tables);
    let adjacent = current.call.buffer == run.buffer && current.call.step == run.step && current.call.at == run.next();
    Totals {
        pairs: 1,
        state: u64::from(state),
        epoch: u64::from(epoch),
        layout: u64::from(changes.layout),
        tables: u64::from(changes.tables),
        constants: u64::from(changes.constants),
        descriptors: u64::from(changes.descriptors),
        candidates: u64::from(candidate),
        identical: u64::from(candidate && !changes.constants && !changes.descriptors),
        adjacent: u64::from(candidate && adjacent),
        run_starts: u64::from(candidate && before.length == 1),
        max_run: if candidate { before.length + 1 } else { 0 },
    }
}

impl Track {
    pub(crate) fn begin(&mut self) {
        self.arguments.clear();
        self.capturing = true;
    }

    pub(crate) fn cancel(&mut self) {
        self.capturing = false;
        self.previous = None;
    }

    pub(crate) fn finish(&mut self, call: Call, run: Option<Run>, verdict: Verdict,
        context: (usize, usize, u64), pipeline: &str)
    {
        self.capturing = false;
        let (list, root, epoch) = context;
        let mut current = Previous { call, epoch, list, root, heaps: self.heaps, length: 1 };
        if matches!(verdict, Verdict::Joins | Verdict::Rebound | Verdict::Constants | Verdict::Unsettled | Verdict::Apart)
            && let (Some(before), Some(run)) = (self.previous.as_ref(), run.as_ref())
            && before.matches(run, list)
        {
            let totals = compare(before, &current, run, self.arguments.changes(&self.previous_arguments));
            if totals.candidates != 0 {
                current.length = totals.max_run;
            }
            let mut census = census().lock().unwrap_or_else(|error| error.into_inner());
            census.all.add(totals);
            if let Some(held) = census.pipelines.get_mut(pipeline) {
                held.add(totals);
            } else if census.pipelines.len() < 128 {
                census.pipelines.insert(pipeline.to_owned(), totals);
            } else {
                census.overflow.add(totals);
            }
        }
        self.previous = Some(current);
        std::mem::swap(&mut self.arguments, &mut self.previous_arguments);
    }
}

fn report(scope: &str, totals: Totals, frames: f64) {
    if totals.pairs == 0 {
        return;
    }
    tracing::info!(
        "indirect resolved bindings per frame: scope={scope} pairs={:.1} state={:.1} epoch={:.1} \
         layout={:.1} tables={:.1} constants={:.1} descriptors={:.1} candidates={:.1} identical={:.1} \
         adjacent={:.1} run-starts={:.1} max-run={} (overlapping categories; diagnostic only)",
        totals.pairs as f64 / frames, totals.state as f64 / frames, totals.epoch as f64 / frames,
        totals.layout as f64 / frames, totals.tables as f64 / frames, totals.constants as f64 / frames,
        totals.descriptors as f64 / frames, totals.candidates as f64 / frames, totals.identical as f64 / frames,
        totals.adjacent as f64 / frames, totals.run_starts as f64 / frames, totals.max_run
    );
}

pub(crate) fn line(frames: f64) {
    if !on() {
        return;
    }
    let snapshot = {
        let mut census = census().lock().unwrap_or_else(|error| error.into_inner());
        std::mem::take(&mut *census)
    };
    report("all", snapshot.all, frames);
    let mut pipelines: Vec<_> = snapshot.pipelines.into_iter().collect();
    pipelines.sort_by_key(|(_, totals)| std::cmp::Reverse(totals.pairs));
    for (pipeline, totals) in pipelines.into_iter().take(8) {
        report(&pipeline, totals, frames);
    }
    report("pipeline-cap-overflow", snapshot.overflow, frames);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn previous() -> Previous {
        Previous {
            call: Call { calls: 3, rebinds: [0; 2], bindings: Default::default(), kind: 10,
                pipeline: 7, single: true, alone: false, clamped: false, epoch: 9,
                buffer: 4, at: 0, step: 32 },
            epoch: 9, list: 1, root: 2, heaps: [3, 4], length: 1,
        }
    }

    #[test]
    fn resolved_pairs_require_stable_state_and_both_preparations_settled() {
        let before = previous();
        let run = Run::of(&before.call, before.epoch);
        let mut current = before;
        current.call.at = 32;
        let changes = Changes { constants: true, descriptors: true, ..Changes::default() };
        let result = compare(&before, &current, &run, changes);
        assert_eq!((result.candidates, result.adjacent, result.run_starts, result.max_run), (1, 1, 1, 2));
        for blocked in [Previous { root: 99, ..current }, Previous { heaps: [99, 4], ..current },
            Previous { epoch: 10, ..current }, Previous { call: Call { epoch: 10, ..current.call }, ..current }]
        {
            assert_eq!(compare(&before, &blocked, &run, changes).candidates, 0);
        }
        assert_eq!(compare(&before, &current, &Run { settled: false, ..run }, changes).candidates, 0);
        assert_eq!(compare(&before, &current, &run, Changes { tables: true, ..changes }).candidates, 0);
        assert_eq!(compare(&before, &current, &run, Changes { layout: true, ..changes }).candidates, 0);
        current.call.at = 256;
        let result = compare(&before, &current, &run, changes);
        assert_eq!((result.candidates, result.adjacent), (1, 0));
    }

    #[test]
    fn resolved_snapshot_must_match_the_last_execution_on_this_list() {
        let before = previous();
        let run = Run::of(&before.call, before.epoch);
        assert!(before.matches(&run, 1));
        assert!(!before.matches(&run, 2));
        for other in [Run { calls: 4, ..run }, Run { pipeline: 8, ..run }, Run { epoch: 10, ..run },
            Run { records: 2, ..run }, Run { rebinds: [1, 0], ..run }, Run { kind: 2, ..run }]
        {
            assert!(!before.matches(&other, 1));
        }
        let mut last = before;
        last.call.at = 32;
        assert!(last.matches(&Run { records: 2, ..run }, 1));
    }

    #[test]
    fn resolved_sequences_break_at_intervening_work_and_failed_preparation() {
        let first = previous();
        let mut track = Track::default();
        for index in 0..4u64 {
            let call = Call { at: index * 32, ..first.call };
            let run = index.checked_sub(1).map(|prior| Run::of(&Call { at: prior * 32, ..first.call }, 9));
            track.begin();
            track.arguments.constants(0, &[index as u32]);
            let verdict = if index == 0 { Verdict::First } else { Verdict::Constants };
            track.finish(call, run, verdict, (1, 2, 9), "synthetic-sequence");
            assert!(!track.capturing);
            assert_eq!(track.previous.as_ref().unwrap().length, index + 1);
        }
        let prior = Call { at: 96, ..first.call };
        let current = Call { at: 128, calls: 4, ..first.call };
        track.begin();
        track.finish(current, Some(Run::of(&prior, 9)), Verdict::Between, (1, 2, 9), "synthetic-sequence");
        assert_eq!(track.previous.as_ref().unwrap().length, 1);
        track.begin();
        track.cancel();
        assert!(!track.capturing);
        assert!(track.previous.is_none());
        track.begin();
        track.finish(Call { at: 160, ..current }, Some(Run::of(&current, 9)),
            Verdict::Constants, (1, 2, 9), "synthetic-sequence");
        assert_eq!(track.previous.as_ref().unwrap().length, 1);
    }

    fn arguments() -> Arguments {
        let mut args = Arguments::default();
        args.constants(0, &[1, 2]);
        args.view(1, Kind::Cbv, 256);
        args.view(2, Kind::Table, 512);
        args
    }

    #[test]
    fn resolved_arguments_compare_final_values_by_parameter() {
        let before = arguments();
        let mut after = Arguments::default();
        after.view(2, Kind::Table, 512);
        after.view(1, Kind::Cbv, 256);
        after.constants(0, &[7, 8]);
        after.constants(0, &[1, 2]);
        assert_eq!(after.changes(&before), Changes::default());
        after.constants(0, &[1, 3]);
        after.view(1, Kind::Cbv, 768);
        assert_eq!(after.changes(&before), Changes { constants: true, descriptors: true, ..Changes::default() });
        after.view(2, Kind::Table, 1024);
        assert!(after.changes(&before).tables);
    }

    #[test]
    fn resolved_arguments_reject_missing_or_retyped_parameters() {
        let before = arguments();
        let mut after = before.clone();
        after.view(1, Kind::Srv, 256);
        assert!(after.changes(&before).layout);
        after = before.clone();
        after.constants(0, &[1]);
        assert!(after.changes(&before).layout);
        after.clear();
        assert!(after.changes(&before).layout);
        assert!(before.changes(&after).layout);
    }
}