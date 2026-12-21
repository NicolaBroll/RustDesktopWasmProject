//! Bisect on the [`MemoryBackend`] (`bisect.*`, S70): the marks on the commit graph, the
//! candidates (reachable from the bad commit and from no good one), the commit to test next and
//! the end, with the refusals of the `CliBackend`.
//!
//! The next commit is a midpoint by git's rule (the candidate whose reachable candidates are
//! closest to half of them, skipped commits left out), but ties are broken by id: on the same
//! graph git can pick the other one of two equally good midpoints. `remaining`/`steps` are
//! computed as git prints them. No paths, `--first-parent` or `--no-checkout`. Every step's
//! checkout is [`MemoryBackend::move_head`], the one of `branch.checkout` without the check on
//! the operation in progress: refused, it leaves the bisect as before the command.

use super::{HEADS, HeadRef, MemoryBackend, REMOTES, TAGS};
use crate::EngineError;
use crate::git::{
    BACKUP_PREFIX, BisectMark, BisectMarkRequest, BisectStart, BisectState, BisectTerms, HeadState,
    RestoreOutcome, bisect_remaining, check_no_operation, estimate_bisect_steps,
};
use project_domain::{Oid, Operation};
use std::collections::BTreeSet;

/// The bisect in progress: what `refs/bisect/*`, `BISECT_TERMS` and `BISECT_START` hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MemoryBisect {
    terms: BisectTerms,
    good: Vec<Oid>,
    bad: Option<Oid>,
    skipped: Vec<Oid>,
    start: HeadRef,
    /// The commit git chose at a step the app did not finish (a leftover `BISECT_HEAD`).
    pending: Option<Oid>,
}

/// Where the marks lead: the candidates and what follows from them.
struct Plan {
    /// Candidates (bad included).
    all: usize,
    /// Commits of the midpoint over all the candidates (git's counts ignore the skips).
    reaches: usize,
    /// The commit to check out next, `None` at the end or before both ends are known.
    next: Option<Oid>,
    first_bad: Option<Oid>,
    first_bad_among: Vec<Oid>,
}

impl MemoryBackend {
    /// A bisect started from the terminal with `git bisect start --term-old=<good>
    /// --term-new=<bad>` and no revisions: no marks yet, started from HEAD as it is now.
    pub fn bisect_from_terminal(&mut self, good: &str, bad: &str) {
        self.set_operation(Some(Operation::Bisect));
        self.bisect_state = Some(MemoryBisect {
            terms: BisectTerms {
                good: good.to_owned(),
                bad: bad.to_owned(),
            },
            good: Vec::new(),
            bad: None,
            skipped: Vec::new(),
            start: self.head.clone(),
            pending: None,
        });
    }

    /// A step interrupted as by a crash of the `CliBackend`: git chose `next` (left in
    /// `BISECT_HEAD`) but HEAD did not move. Needs a bisect in progress.
    pub fn bisect_interrupted(&mut self, next: Oid) {
        if let Some(record) = self.bisect_state.as_mut() {
            record.pending = Some(next);
        }
    }

    /// The record of the bisect in progress (an empty one for a bisect set by
    /// [`MemoryBackend::set_operation`]), `None` without a bisect.
    fn bisect_record(&self) -> Option<MemoryBisect> {
        if self.operation != Some(Operation::Bisect) {
            return None;
        }
        Some(self.bisect_state.clone().unwrap_or_else(|| MemoryBisect {
            terms: BisectTerms::default(),
            good: Vec::new(),
            bad: None,
            skipped: Vec::new(),
            start: self.head.clone(),
            pending: None,
        }))
    }

    pub(super) fn read_bisect(&self) -> Option<BisectState> {
        let record = self.bisect_record()?;
        let plan = self.bisect_plan(&record);
        let start = match &record.start {
            HeadRef::Branch(name) => HeadState::Branch(format!("{HEADS}{name}")),
            HeadRef::Detached(id) => HeadState::Detached(*id),
        };
        let head = self.head_target()?;
        let current = record.pending.unwrap_or(head);
        Some(BisectState {
            interrupted: current != head,
            terms: record.terms,
            good: record.good,
            bad: record.bad,
            skipped: record.skipped,
            current,
            remaining: bisect_remaining(plan.all, plan.reaches),
            steps: estimate_bisect_steps(plan.all),
            first_bad: plan.first_bad,
            first_bad_among: plan.first_bad_among,
            start,
            no_checkout: false,
            first_parent: false,
            paths: Vec::new(),
        })
    }

    fn bisect_plan(&self, record: &MemoryBisect) -> Plan {
        let mut plan = Plan {
            all: 0,
            reaches: 0,
            next: None,
            first_bad: None,
            first_bad_among: Vec::new(),
        };
        let Some(bad) = record.bad else {
            return plan;
        };
        if record.good.is_empty() {
            return plan;
        }
        let excluded = self.reachable_from(record.good.iter().copied());
        let candidates: BTreeSet<Oid> =
            self.reachable(bad).difference(&excluded).copied().collect();
        let all = candidates.len();
        let reaches = |id: Oid| self.reachable(id).intersection(&candidates).count();
        // The candidate whose reachable candidates are closest to half of them; of two, the
        // one that reaches fewer (git's pick on a linear history), then the smaller id.
        let midpoint = |among: &mut dyn Iterator<Item = Oid>| {
            among
                .map(|id| {
                    let r = reaches(id);
                    (r.min(all - r), id, r)
                })
                .max_by(|a, b| a.0.cmp(&b.0).then(b.2.cmp(&a.2)).then(b.1.cmp(&a.1)))
        };
        plan.all = all;
        plan.reaches = midpoint(&mut candidates.iter().copied()).map_or(0, |(_, _, r)| r);
        if all == 1 {
            plan.first_bad = Some(bad);
            return plan;
        }
        let skipped: BTreeSet<Oid> = record.skipped.iter().copied().collect();
        let mut testable = candidates
            .iter()
            .copied()
            .filter(|id| *id != bad && !skipped.contains(id));
        match midpoint(&mut testable) {
            Some((_, id, _)) => plan.next = Some(id),
            None => {
                plan.first_bad_among = std::iter::once(bad)
                    .chain(candidates.intersection(&skipped).copied())
                    .collect();
            }
        }
        plan
    }

    /// Checks out the commit to test after a change of the marks (nothing if HEAD is there,
    /// or at the end). The good and skipped commits and the start keep a detached HEAD: no
    /// backup for leaving one of them. Not the bad one: the next bad mark replaces it.
    fn bisect_step(&mut self) -> Result<RestoreOutcome, EngineError> {
        let Some(record) = self.bisect_record() else {
            return Ok(RestoreOutcome::default());
        };
        let Some(next) = self.bisect_plan(&record).next else {
            return Ok(RestoreOutcome::default());
        };
        if self.head_target() == Some(next) {
            return Ok(RestoreOutcome::default());
        }
        let mut kept: Vec<Oid> = record.good.clone();
        kept.extend(record.skipped.iter().copied());
        kept.extend(self.start_target(&record.start));
        let target = HeadState::Detached(next);
        self.logged(
            |repo, before| repo.checkout_message(before),
            |repo| repo.move_head(&target, &kept),
        )
    }

    fn start_target(&self, start: &HeadRef) -> Option<Oid> {
        match start {
            HeadRef::Branch(name) => self.refs.get(&format!("{HEADS}{name}")).map(|r| r.target),
            HeadRef::Detached(id) => Some(*id),
        }
    }

    pub(super) fn start_bisect(
        &mut self,
        request: &BisectStart,
    ) -> Result<RestoreOutcome, EngineError> {
        check_no_operation("bisect.start", msg!("engine-busy-bisect"), self.operation)?;
        if self.head_target().is_none() {
            return Err(EngineError::NotAllowed(msg!("engine-bisect-unborn")));
        }
        for id in request.good.iter().chain([&request.bad]) {
            if !self.commits.contains_key(id) {
                return Err(EngineError::UnknownRev(id.to_string()));
            }
        }
        self.operation = Some(Operation::Bisect);
        self.bisect_state = Some(MemoryBisect {
            terms: BisectTerms::default(),
            good: request.good.clone(),
            bad: Some(request.bad),
            skipped: Vec::new(),
            start: self.head.clone(),
            pending: None,
        });
        self.bisect_step().inspect_err(|_| {
            self.operation = None;
            self.bisect_state = None;
        })
    }

    pub(super) fn mark_bisect(
        &mut self,
        request: &BisectMarkRequest,
    ) -> Result<RestoreOutcome, EngineError> {
        let Some(mut record) = self.bisect_record() else {
            return Err(not_bisecting("bisect.mark"));
        };
        record.terms.check()?;
        if !self.commits.contains_key(&request.commit) {
            return Err(EngineError::UnknownRev(request.commit.to_string()));
        }
        let id = request.commit;
        // A mark replaces the commit git had chosen at an interrupted step.
        record.pending = None;
        let replaced = record
            .bad
            .filter(|old| request.mark == BisectMark::Bad && *old != id);
        match request.mark {
            BisectMark::Bad => record.bad = Some(id),
            BisectMark::Good if !record.good.contains(&id) => record.good.push(id),
            BisectMark::Skip if !record.skipped.contains(&id) => record.skipped.push(id),
            BisectMark::Good | BisectMark::Skip => {}
        }
        let kept: Vec<Oid> = record
            .good
            .iter()
            .chain(record.skipped.iter())
            .copied()
            .chain(self.start_target(&record.start))
            .chain(self.head_target())
            .collect();
        // The bad commit the mark replaces, if nothing else keeps it (a commit given by id):
        // saved, as the `CliBackend` does before git replaces `refs/bisect/<bad>`.
        let save = replaced.filter(|old| !self.held_with(&kept).contains(old));
        let before = self.bisect_state.replace(record);
        let mut outcome = self
            .bisect_step()
            .inspect_err(|_| self.bisect_state = before)?;
        if let Some(old) = save {
            let backup = self.next_detached_backup();
            self.commit_backups.push((backup.clone(), old));
            outcome.warnings.insert(
                0,
                msg!(
                    "engine-bisect-bad-saved",
                    commit = old.short(),
                    backup = backup.as_str()
                ),
            );
            outcome.backups.insert(0, backup);
        }
        Ok(outcome)
    }

    /// The commits that branches, tags, remote branches, backups and `kept` keep.
    fn held_with(&self, kept: &[Oid]) -> BTreeSet<Oid> {
        self.reachable_from(
            self.refs
                .iter()
                .filter(|(name, _)| [HEADS, TAGS, REMOTES].iter().any(|p| name.starts_with(p)))
                .map(|(_, entry)| entry.target)
                .chain(self.commit_backups.iter().map(|(_, id)| *id))
                .chain(kept.iter().copied()),
        )
    }

    /// A new `refs/project/backup/detached-<n>`.
    fn next_detached_backup(&self) -> String {
        let prefix = format!("{BACKUP_PREFIX}detached-");
        let n = self
            .commit_backups
            .iter()
            .filter(|(b, _)| b.starts_with(&prefix))
            .count()
            + 1;
        format!("{prefix}{n}")
    }

    pub(super) fn resume_bisect(&mut self) -> Result<RestoreOutcome, EngineError> {
        let Some(mut record) = self.bisect_record() else {
            return Err(not_bisecting("bisect.mark"));
        };
        let Some(next) = record.pending.take() else {
            return Ok(RestoreOutcome::default());
        };
        let mut kept: Vec<Oid> = record.good.clone();
        kept.extend(record.skipped.iter().copied());
        kept.extend(self.start_target(&record.start));
        let target = HeadState::Detached(next);
        let outcome = if self.head_target() == Some(next) {
            RestoreOutcome::default()
        } else {
            self.logged(
                |repo, before| repo.checkout_message(before),
                |repo| repo.move_head(&target, &kept),
            )?
        };
        self.bisect_state = Some(record);
        Ok(outcome)
    }

    pub(super) fn reset_bisect(&mut self) -> Result<RestoreOutcome, EngineError> {
        let Some(record) = self.bisect_record() else {
            return Err(not_bisecting("bisect.reset"));
        };
        let (target, kept) = match &record.start {
            HeadRef::Branch(name) => {
                let full = format!("{HEADS}{name}");
                if !self.refs.contains_key(&full) {
                    return Err(EngineError::NotAllowed(msg!(
                        "engine-bisect-start-gone",
                        name = name.as_str()
                    )));
                }
                (HeadState::Branch(full), Vec::new())
            }
            HeadRef::Detached(id) => (HeadState::Detached(*id), vec![*id]),
        };
        // The bisect's commits that nothing else keeps: saved before the marks go.
        let tips: BTreeSet<Oid> = record
            .good
            .iter()
            .chain(record.bad.iter())
            .chain(record.skipped.iter())
            .copied()
            .collect();
        // A backup made during the bisect keeps its commits already: no second one.
        let held = self.held_with(
            &self
                .start_target(&record.start)
                .into_iter()
                .collect::<Vec<_>>(),
        );
        let lost: Vec<Oid> = tips.into_iter().filter(|id| !held.contains(id)).collect();
        let mut kept = kept;
        kept.extend(lost.iter().copied());
        let mut outcome = RestoreOutcome::default();
        if self.head != record.start {
            outcome = self.logged(
                |repo, before| repo.checkout_message(before),
                |repo| repo.move_head(&target, &kept),
            )?;
        }
        for id in lost {
            let backup = self.next_detached_backup();
            self.commit_backups.push((backup.clone(), id));
            outcome.warnings.push(msg!(
                "engine-bisect-saved",
                commit = id.short(),
                backup = backup.as_str()
            ));
            outcome.backups.push(backup);
        }
        self.operation = None;
        self.bisect_state = None;
        Ok(outcome)
    }
}

/// The refusal of [`check_bisecting`](crate::git::check_bisecting) without a bisect.
fn not_bisecting(command: &str) -> EngineError {
    EngineError::NotAllowed(msg!(
        "engine-merge-not-in-progress",
        operation = super::super::merge::operation_name(Operation::Bisect),
        command = command
    ))
}
