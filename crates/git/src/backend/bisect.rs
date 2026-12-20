//! Bisect on the [`CliBackend`] (S70, `impl-docs/git/bisect.md`).
//!
//! **Git keeps the bisect, the app does the checkouts.** The marks go through `git bisect`
//! itself (`start`, `<good term>`, `<bad term>`, `skip`, `reset`), so its state is git's own and
//! the terminal can carry on with a bisect started in the app (and the other way round). But
//! `git bisect` checks out with `git checkout <id>`, which overwrites ignored files without
//! asking: each step runs in git's `--no-checkout` mode instead, by creating `BISECT_HEAD` (at
//! HEAD) just for the command. Git then writes the commit to test into `BISECT_HEAD` and leaves
//! the worktree alone; the app removes `BISECT_HEAD` and moves HEAD there with its own checkout
//! ([`CliBackend::switch_head`], the one of `commit.checkout`: `switch --detach
//! --no-overwrite-ignore`, `--assume-unchanged` files checked, never forced). Between commands
//! there is no `BISECT_HEAD`: for git (and the terminal) the bisect is an ordinary one.
//!
//! **A refused step changes nothing.** Before a mark the app keeps `refs/bisect/*` and
//! `BISECT_LOG`; if git fails or the checkout is refused (local changes in the way:
//! [`EngineError::CheckoutConflict`], as for `commit.checkout`) they are put back, and
//! `BISECT_EXPECTED_REV`/`BISECT_ANCESTORS_OK` removed (git then only checks the merge bases
//! again, as after a mark of a commit it did not propose). A checkout that git reports as failed
//! although HEAD did move (a failing `post-checkout` hook) counts, with git's text in a warning.
//! `bisect.start` runs `git bisect start` with no revisions (nothing checked out), then
//! the bad and the good marks; on any failure `git bisect reset` with `BISECT_HEAD` present
//! (which only removes the state) leaves no bisect. `bisect.reset` checks out the start first
//! (refused: the bisect goes on), then runs `git bisect reset` with `BISECT_HEAD` present.
//!
//! **Reading** (`bisect.status`, also a bisect started from the terminal): `BISECT_START`
//! (branch name or id), `BISECT_TERMS` (bad term, then good term; absent: `bad`/`good`),
//! `refs/bisect/*` (per worktree, like the files in the worktree's git folder),
//! `BISECT_HEAD` (a `--no-checkout` bisect: HEAD never moves, no step checks anything out, as
//! git), `BISECT_NAMES` (paths, shell-quoted by git), `BISECT_FIRST_PARENT`. The counts come
//! from `git rev-list --bisect-vars <bad> ^<good>... [--first-parent] -- <paths>`, git's own
//! computation of the midpoint, the same `git bisect` prints from ("N revisions left to test
//! after this (roughly K steps)": `bisect_good` and `bisect_steps`); one candidate left is the
//! first bad commit. A `git bisect run` running in a terminal is not detected.

use super::atomic::replace_file;
use super::{CliBackend, failure};
use project_domain::{Oid, Operation};
use project_engine::{
    BisectMarkRequest, BisectStart, BisectState, BisectTerms, EngineError, HeadState,
    RestoreOutcome, bisect_hook_warning, bisect_unreadable, check_no_operation,
};
use std::collections::{BTreeMap, BTreeSet};
use std::process::Output;

const BISECT_PREFIX: &str = "refs/bisect/";
/// The exit status of `git bisect` when only skipped commits are left to test.
const ONLY_SKIPPED_LEFT: i32 = 2;

/// What a mark changes in git's state, kept to put it back if the step is refused.
struct Snapshot {
    refs: BTreeMap<String, Oid>,
    log: Option<Vec<u8>>,
}

/// The counts of `rev-list --bisect-vars`.
#[derive(Default)]
struct Vars {
    all: usize,
    good: usize,
    steps: usize,
}

impl CliBackend {
    fn bisect_file(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.git_dir.join(name)).ok()
    }

    fn bisect_refs(&self) -> Result<BTreeMap<String, Oid>, EngineError> {
        let out = self.run(&[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)",
            BISECT_PREFIX,
        ])?;
        let mut refs = BTreeMap::new();
        for line in out.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            let mut fields = line.split(|&b| b == 0);
            if let (Some(name), Some(hex)) = (fields.next(), fields.next()) {
                refs.insert(
                    String::from_utf8_lossy(name).into_owned(),
                    Oid::from_hex(hex)?,
                );
            }
        }
        Ok(refs)
    }

    /// `BISECT_HEAD`: present only in a `--no-checkout` bisect (and during a step).
    fn bisect_head(&self) -> Result<Option<Oid>, EngineError> {
        self.resolve("BISECT_HEAD")
    }

    /// [`GitOperations::bisect_state`](project_engine::GitOperations::bisect_state).
    pub(super) fn read_bisect(&self) -> Result<Option<BisectState>, EngineError> {
        let Some(start) = self.bisect_file("BISECT_START") else {
            return Ok(None);
        };
        let start = String::from_utf8_lossy(&start).trim().to_owned();
        if start.is_empty() {
            return Ok(None);
        }
        let start = self.bisect_start_head(&start)?;
        let terms = self.bisect_terms();
        let refs = self.bisect_refs()?;
        let bad_ref = format!("{BISECT_PREFIX}{}", terms.bad);
        let good_prefix = format!("{BISECT_PREFIX}{}-", terms.good);
        let skip_prefix = format!("{BISECT_PREFIX}skip-");
        let bad = refs.get(&bad_ref).copied();
        let pick = |prefix: &str| -> Vec<Oid> {
            refs.iter()
                .filter(|(name, _)| name.starts_with(prefix))
                .map(|(_, id)| *id)
                .collect()
        };
        let good = pick(&good_prefix);
        let skipped = pick(&skip_prefix);
        let no_checkout = self.bisect_head()?;
        let current = match no_checkout {
            Some(id) => id,
            None => self
                .resolve("HEAD")?
                .ok_or_else(|| EngineError::UnknownRev("HEAD".to_owned()))?,
        };
        let first_parent = self.git_dir.join("BISECT_FIRST_PARENT").exists();
        let paths = self
            .bisect_file("BISECT_NAMES")
            .map(|names| sq_dequote(&String::from_utf8_lossy(&names)))
            .unwrap_or_default();
        // Git keeps the words from the `--` on (`start <revs> -- <paths>`).
        let paths = match paths.split_first() {
            Some((first, rest)) if first == "--" => rest.to_vec(),
            _ => paths,
        };
        let mut state = BisectState {
            terms,
            good,
            bad,
            skipped,
            current,
            remaining: 0,
            steps: 0,
            first_bad: None,
            first_bad_among: Vec::new(),
            start,
            no_checkout: no_checkout.is_some(),
            first_parent,
            paths,
        };
        if let Some(bad) = bad
            && !state.good.is_empty()
        {
            let vars = self.bisect_vars(&state, bad)?;
            // `bisect_good` is `all - reaches - 1` (-1 at the end, read as 0).
            state.remaining = vars.good;
            state.steps = vars.steps;
            if vars.all == 1 {
                state.first_bad = Some(bad);
            } else if !state.skipped.is_empty() && vars.all <= state.skipped.len() + 1 {
                state.first_bad_among = self.only_skipped_left(&state, bad)?;
            }
        }
        Ok(Some(state))
    }

    /// `BISECT_START`: a branch (short name) if `refs/heads/<it>` exists, as `git bisect
    /// reset` checks it out, otherwise a commit id.
    fn bisect_start_head(&self, start: &str) -> Result<HeadState, EngineError> {
        let full = format!("refs/heads/{start}");
        if self.ref_value(&full)?.is_some() {
            return Ok(HeadState::Branch(full));
        }
        match Oid::from_hex(start.as_bytes()) {
            Ok(id) => Ok(HeadState::Detached(id)),
            // A branch deleted during the bisect: `bisect.reset` says so.
            Err(_) if project_engine::valid_ref_name(&full) => Ok(HeadState::Branch(full)),
            Err(_) => Err(bisect_unreadable(format!("BISECT_START: {start:?}"))),
        }
    }

    /// `BISECT_TERMS`: the bad term on the first line, the good one on the second.
    fn bisect_terms(&self) -> BisectTerms {
        let Some(text) = self.bisect_file("BISECT_TERMS") else {
            return BisectTerms::default();
        };
        let text = String::from_utf8_lossy(&text);
        let mut lines = text.lines().map(str::trim);
        match (lines.next(), lines.next()) {
            (Some(bad), Some(good)) if !bad.is_empty() && !good.is_empty() => BisectTerms {
                good: good.to_owned(),
                bad: bad.to_owned(),
            },
            _ => BisectTerms::default(),
        }
    }

    /// `rev-list <options> --end-of-options <bad> ^<good>... [-- <paths>]` with the bisect's
    /// `--first-parent` and paths (as git keeps them, pathspec magic included, like `git
    /// bisect` passes them).
    fn candidates_args(state: &BisectState, bad: Oid, options: &[&str]) -> Vec<String> {
        let mut args: Vec<String> = ["--no-replace-objects", "rev-list"]
            .into_iter()
            .chain(options.iter().copied())
            .map(str::to_owned)
            .collect();
        if state.first_parent {
            args.push("--first-parent".to_owned());
        }
        args.push("--end-of-options".to_owned());
        args.push(bad.to_string());
        args.extend(state.good.iter().map(|id| format!("^{id}")));
        args.push("--".to_owned());
        args.extend(state.paths.iter().cloned());
        args
    }

    fn bisect_vars(&self, state: &BisectState, bad: Oid) -> Result<Vars, EngineError> {
        let args = Self::candidates_args(state, bad, &["--bisect-vars"]);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = self.git.output(Some(&self.workdir), &args)?;
        let mut vars = Vars::default();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let number = value.trim_matches('\'').parse::<i64>().ok();
            match (key, number) {
                ("bisect_all", Some(n)) => vars.all = usize::try_from(n).unwrap_or(0),
                ("bisect_good", Some(n)) => vars.good = usize::try_from(n).unwrap_or(0),
                ("bisect_steps", Some(n)) => vars.steps = usize::try_from(n).unwrap_or(0),
                _ => {}
            }
        }
        // No candidate: git prints nothing and exits with 1.
        if !out.status.success() && vars.all > 0 {
            return Err(failure(&args, &out));
        }
        Ok(vars)
    }

    /// The bad commit and the skipped candidates if nothing else is left to test; empty
    /// otherwise. Only called with few candidates (at most one more than the skipped).
    fn only_skipped_left(&self, state: &BisectState, bad: Oid) -> Result<Vec<Oid>, EngineError> {
        let args = Self::candidates_args(state, bad, &[]);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = self.run(&args)?;
        let mut candidates = BTreeSet::new();
        for hex in out.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            candidates.insert(Oid::from_hex(hex)?);
        }
        let skipped: BTreeSet<Oid> = state.skipped.iter().copied().collect();
        if candidates
            .iter()
            .any(|id| *id != bad && !skipped.contains(id))
        {
            return Ok(Vec::new());
        }
        Ok(std::iter::once(bad)
            .chain(candidates.intersection(&skipped).copied())
            .collect())
    }

    fn bisect_git(&self, args: &[&str]) -> Result<Output, EngineError> {
        let mut full = vec!["bisect"];
        full.extend_from_slice(args);
        self.git.output(Some(&self.workdir), &full)
    }

    /// `git bisect <args>`, an error if it fails.
    fn bisect_run(&self, args: &[&str]) -> Result<(), EngineError> {
        let out = self.bisect_git(args)?;
        if out.status.success() {
            return Ok(());
        }
        Err(bisect_failure(args, &out))
    }

    fn set_bisect_head(&self, id: &Oid) -> Result<(), EngineError> {
        self.run(&["update-ref", "--no-deref", "BISECT_HEAD", &id.to_string()])
            .map(drop)
    }

    fn delete_bisect_head(&self) -> Result<(), EngineError> {
        self.run(&["update-ref", "-d", "--no-deref", "BISECT_HEAD"])
            .map(drop)
    }

    /// Ends a bisect without touching HEAD or the worktree: `git bisect reset` with
    /// `BISECT_HEAD` present only removes the state.
    fn drop_bisect(&self) -> Result<(), EngineError> {
        if self.bisect_head()?.is_none() {
            let head = self
                .resolve("HEAD")?
                .ok_or_else(|| EngineError::UnknownRev("HEAD".to_owned()))?;
            self.set_bisect_head(&head)?;
        }
        self.bisect_run(&["reset"])
    }

    fn bisect_snapshot(&self) -> Result<Snapshot, EngineError> {
        Ok(Snapshot {
            refs: self.bisect_refs()?,
            log: self.bisect_file("BISECT_LOG"),
        })
    }

    /// Puts `refs/bisect/*` and `BISECT_LOG` back as in `before`; removes
    /// `BISECT_EXPECTED_REV` and `BISECT_ANCESTORS_OK`, so git checks the merge bases again.
    fn restore_bisect(&self, before: &Snapshot) -> Result<(), EngineError> {
        let now = self.bisect_refs()?;
        for (name, id) in &now {
            match before.refs.get(name) {
                Some(old) if old == id => {}
                Some(old) => {
                    self.run(&["update-ref", name, &old.to_string(), &id.to_string()])?;
                }
                None => {
                    self.run(&["update-ref", "-d", name, &id.to_string()])?;
                }
            }
        }
        for (name, id) in &before.refs {
            if !now.contains_key(name) {
                self.run(&["update-ref", name, &id.to_string(), ""])?;
            }
        }
        let log = self.git_dir.join("BISECT_LOG");
        match &before.log {
            Some(bytes) if log.exists() => replace_file(&log, bytes),
            Some(bytes) => std::fs::write(&log, bytes),
            None => std::fs::remove_file(&log).or_else(not_found_ok),
        }
        .map_err(|e| EngineError::GitWithReason {
            command: "bisect".to_owned(),
            reason: msg!("engine-bisect-log", error = e.to_string()),
        })?;
        let _ = self.run(&["update-ref", "-d", "--no-deref", "BISECT_EXPECTED_REV"]);
        let _ = std::fs::remove_file(self.git_dir.join("BISECT_ANCESTORS_OK"));
        Ok(())
    }

    /// The step after `git bisect <args>` has written the commit to test into the temporary
    /// `BISECT_HEAD`: removes it and checks that commit out (nothing if HEAD is already there).
    /// `undo` takes the step back if the checkout is refused; a checkout that fails after HEAD
    /// moved (hook) counts, with a warning.
    fn bisect_checkout(
        &mut self,
        head: Oid,
        kept: &[String],
        undo: &dyn Fn(&Self) -> Result<(), EngineError>,
    ) -> Result<RestoreOutcome, EngineError> {
        let next = self.bisect_head();
        let removed = self.delete_bisect_head();
        let next = match (next, removed) {
            (Ok(Some(next)), Ok(())) => next,
            (Ok(None), Ok(())) => head,
            (Err(e), _) | (_, Err(e)) => return Err(self.undo_step(undo, e)),
        };
        if next == head {
            return Ok(RestoreOutcome::default());
        }
        let target = HeadState::Detached(next);
        match self.switch_head(&target, kept) {
            Ok(outcome) => Ok(outcome),
            Err(e) if matches!(self.head_state(), Ok(now) if now == target) => Ok(RestoreOutcome {
                backups: Vec::new(),
                warnings: vec![bisect_hook_warning(&e)],
            }),
            Err(e) => Err(self.undo_step(undo, e)),
        }
    }

    /// `error`, after taking the step back with `undo`; if that fails too, both texts.
    fn undo_step(
        &self,
        undo: &dyn Fn(&Self) -> Result<(), EngineError>,
        error: EngineError,
    ) -> EngineError {
        match undo(self) {
            Ok(()) => error,
            Err(undo_error) => EngineError::GitWithReason {
                command: "bisect".to_owned(),
                reason: msg!(
                    "engine-bisect-undo-failed",
                    error = error.to_string(),
                    undo = undo_error.to_string()
                ),
            },
        }
    }

    /// The revisions that keep a detached HEAD during a bisect: the bisect's refs and its start.
    fn bisect_kept(&self) -> Result<Vec<String>, EngineError> {
        let mut kept = vec![format!("--glob={BISECT_PREFIX}*")];
        let start = self.bisect_file("BISECT_START").unwrap_or_default();
        let start = String::from_utf8_lossy(&start).trim().to_owned();
        if let Ok(HeadState::Detached(id)) = self.bisect_start_head(&start) {
            kept.push(id.to_string());
        }
        Ok(kept)
    }

    /// [`GitOperations::bisect_start`](project_engine::GitOperations::bisect_start).
    pub(super) fn start_bisect(
        &mut self,
        request: &BisectStart,
    ) -> Result<RestoreOutcome, EngineError> {
        check_no_operation("bisect.start", msg!("engine-busy-bisect"), self.operation())?;
        if self.git_dir.join("BISECT_START").exists() {
            return Err(EngineError::NotAllowed(msg!(
                "engine-operation-in-progress",
                operation = "bisect",
                command = "bisect.start",
                what = msg!("engine-busy-bisect")
            )));
        }
        let head = self
            .resolve("HEAD")?
            .ok_or_else(|| EngineError::NotAllowed(msg!("engine-bisect-unborn")))?;
        // Without revisions `git bisect start` only writes the start (and checks nothing out).
        let out = self.bisect_git(&["start"])?;
        if !out.status.success() {
            let error = bisect_failure(&["start"], &out);
            if self.git_dir.join("BISECT_START").exists() {
                return Err(self.undo_step(&Self::drop_bisect, error));
            }
            return Err(error);
        }
        let marks = || -> Result<(), EngineError> {
            self.set_bisect_head(&head)?;
            self.bisect_run(&["bad", &request.bad.to_string()])?;
            let good: Vec<String> = request.good.iter().map(Oid::to_string).collect();
            let mut args = vec!["good"];
            args.extend(good.iter().map(String::as_str));
            self.bisect_run(&args)
        };
        if let Err(e) = marks() {
            return Err(self.undo_step(&Self::drop_bisect, e));
        }
        let mut kept = vec![format!("--glob={BISECT_PREFIX}*")];
        if self.head_ref_name()?.is_none() {
            kept.push(head.to_string());
        }
        self.bisect_checkout(head, &kept, &Self::drop_bisect)
    }

    /// [`GitOperations::bisect_mark`](project_engine::GitOperations::bisect_mark).
    pub(super) fn mark_bisect(
        &mut self,
        request: &BisectMarkRequest,
    ) -> Result<RestoreOutcome, EngineError> {
        if self.operation() != Some(Operation::Bisect) {
            return Err(not_bisecting("bisect.mark"));
        }
        let state = self
            .read_bisect()?
            .ok_or_else(|| bisect_unreadable("BISECT_START"))?;
        state.terms.check()?;
        let word = state.terms.word(request.mark).to_owned();
        let id = request.commit.to_string();
        let head = self
            .resolve("HEAD")?
            .ok_or_else(|| EngineError::UnknownRev("HEAD".to_owned()))?;
        let before = self.bisect_snapshot()?;
        let undo = move |repo: &Self| repo.restore_bisect(&before);
        let args = [word.as_str(), id.as_str()];
        if state.no_checkout {
            // Git's own `--no-checkout` bisect: `BISECT_HEAD` moves, HEAD does not.
            let out = self.bisect_git(&args)?;
            if !mark_succeeded(&out) {
                return Err(self.undo_step(&undo, bisect_failure(&args, &out)));
            }
            return Ok(RestoreOutcome::default());
        }
        self.set_bisect_head(&head)?;
        let out = match self.bisect_git(&args) {
            Ok(out) => out,
            Err(e) => {
                let _ = self.delete_bisect_head();
                return Err(self.undo_step(&undo, e));
            }
        };
        if !mark_succeeded(&out) {
            let _ = self.delete_bisect_head();
            return Err(self.undo_step(&undo, bisect_failure(&args, &out)));
        }
        let kept = self.bisect_kept()?;
        self.bisect_checkout(head, &kept, &undo)
    }

    /// [`GitOperations::bisect_reset`](project_engine::GitOperations::bisect_reset).
    pub(super) fn reset_bisect(&mut self) -> Result<RestoreOutcome, EngineError> {
        if self.operation() != Some(Operation::Bisect) {
            return Err(not_bisecting("bisect.reset"));
        }
        let state = self
            .read_bisect()?
            .ok_or_else(|| bisect_unreadable("BISECT_START"))?;
        let saved = self.save_bisect_commits(&state)?;
        let mut outcome = RestoreOutcome::default();
        // A `--no-checkout` bisect never moved HEAD: git's reset does not check out either.
        if !state.no_checkout && self.head_state()? != state.start {
            let kept = match &state.start {
                HeadState::Branch(full) => {
                    if self.ref_value(full)?.is_none() {
                        self.drop_backups(&saved);
                        return Err(EngineError::NotAllowed(msg!(
                            "engine-bisect-start-gone",
                            name = full.strip_prefix("refs/heads/").unwrap_or(full)
                        )));
                    }
                    Vec::new()
                }
                HeadState::Detached(id) => vec![id.to_string()],
            };
            // The commits just saved keep HEAD too.
            let kept: Vec<String> = kept
                .into_iter()
                .chain(saved.iter().map(|(_, id)| id.to_string()))
                .collect();
            outcome = match self.switch_head(&state.start, &kept) {
                Ok(outcome) => outcome,
                Err(e) if matches!(self.head_state(), Ok(now) if now == state.start) => {
                    RestoreOutcome {
                        backups: Vec::new(),
                        warnings: vec![bisect_hook_warning(&e)],
                    }
                }
                Err(e) => {
                    self.drop_backups(&saved);
                    return Err(e);
                }
            };
        }
        self.drop_bisect()?;
        for (backup, id) in saved {
            outcome.warnings.push(msg!(
                "engine-bisect-saved",
                commit = id.short(),
                backup = backup.as_str()
            ));
            outcome.backups.push(backup);
        }
        Ok(outcome)
    }

    /// The commits of `refs/bisect/*` that no branch, tag, remote branch or the start keeps
    /// (made during the bisect, or given by id): each saved in a new
    /// `refs/project/backup/detached-...` before `git bisect reset` removes the refs. An error
    /// if a backup cannot be made (those made are removed, nothing else changed).
    fn save_bisect_commits(&self, state: &BisectState) -> Result<Vec<(String, Oid)>, EngineError> {
        let tips: BTreeSet<Oid> = self.bisect_refs()?.into_values().collect();
        if tips.is_empty() {
            return Ok(Vec::new());
        }
        let start = match &state.start {
            HeadState::Branch(full) => self.ref_value(full)?,
            HeadState::Detached(id) => Some(*id),
        };
        let tips_hex: Vec<String> = tips.iter().map(Oid::to_string).collect();
        // Only full ids before `--not`: nothing git could read as an option.
        let mut args = vec!["--no-replace-objects", "rev-list"];
        args.extend(tips_hex.iter().map(String::as_str));
        args.extend(["--not", "--branches", "--tags", "--remotes"]);
        let start_hex = start.map(|id| id.to_string());
        args.extend(start_hex.as_deref());
        let out = self.run(&args)?;
        let mut lost = BTreeSet::new();
        for hex in out.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            lost.insert(Oid::from_hex(hex)?);
        }
        let mut saved = Vec::new();
        for id in tips.intersection(&lost) {
            let hex = id.to_string();
            match self.create_backup_ref(
                "detached",
                &hex,
                &format!("project: backup of bisect commit {hex} before bisect.reset"),
            ) {
                Ok(backup) => saved.push((backup, *id)),
                Err(e) => {
                    self.drop_backups(&saved);
                    return Err(e);
                }
            }
        }
        Ok(saved)
    }

    fn drop_backups(&self, saved: &[(String, Oid)]) {
        for (backup, id) in saved {
            let _ = self.run(&["update-ref", "-d", backup, &id.to_string()]);
        }
    }
}

/// `git bisect <mark>` went through: exit 0, or 2 with "only skipped commits left" (the
/// bisect cannot go on, the mark is kept as git keeps it).
fn mark_succeeded(out: &Output) -> bool {
    out.status.success()
        || (out.status.code() == Some(ONLY_SKIPPED_LEFT)
            && String::from_utf8_lossy(&out.stdout).contains("only 'skip'ped commits left"))
}

/// The error of a failed `git bisect`: git writes some of its refusals on stdout ("The merge
/// base ... is bad"), so with an empty stderr the text comes from stdout.
fn bisect_failure(args: &[&str], out: &Output) -> EngineError {
    let mut full = vec!["bisect"];
    full.extend_from_slice(args);
    if out.stderr.iter().all(u8::is_ascii_whitespace) && !out.stdout.is_empty() {
        return EngineError::Git {
            command: "bisect".to_owned(),
            stderr: String::from_utf8_lossy(&out.stdout).trim().to_owned(),
        };
    }
    failure(&full, out)
}

fn not_bisecting(command: &str) -> EngineError {
    EngineError::NotAllowed(msg!(
        "engine-merge-not-in-progress",
        operation = msg!("engine-op-bisect"),
        command = command
    ))
}

fn not_found_ok(e: std::io::Error) -> std::io::Result<()> {
    if e.kind() == std::io::ErrorKind::NotFound {
        Ok(())
    } else {
        Err(e)
    }
}

/// The words of `BISECT_NAMES`, written by git with `sq_quote_argv`: ` 'a' 'b c'`, a `'` as
/// `'\''` and a `!` as `'\!'`.
fn sq_dequote(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut chars = text.trim_end_matches('\n').chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            chars.next();
        }
        if chars.peek() != Some(&'\'') {
            break;
        }
        chars.next();
        let mut word = String::new();
        loop {
            match chars.next() {
                Some('\'') => {
                    // `'\x'` continues the word with `x`.
                    if chars.peek() == Some(&'\\') {
                        chars.next();
                        if let Some(c) = chars.next() {
                            word.push(c);
                        }
                        if chars.peek() == Some(&'\'') {
                            chars.next();
                            continue;
                        }
                    }
                    break;
                }
                Some(c) => word.push(c),
                None => break,
            }
        }
        words.push(word);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::sq_dequote;

    #[test]
    fn the_paths_of_bisect_names_are_unquoted_as_git_wrote_them() {
        assert!(sq_dequote("\n").is_empty());
        assert_eq!(sq_dequote(" 'src' 'a b'\n"), ["src", "a b"]);
        assert_eq!(sq_dequote(" 'it'\\''s' 'x'\\!'y'\n"), ["it's", "x!y"]);
    }
}
