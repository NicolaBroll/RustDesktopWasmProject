//! Bisect (`bisect.start`, `bisect.mark`, `bisect.reset`, `bisect.status`, S70,
//! `impl-docs/git/bisect.md`): the types shared by the backends and the checks of the commands.
//!
//! The commands resolve the revisions and check the state; the backend runs the bisect
//! ([`GitOperations::bisect_start`](super::GitOperations::bisect_start), ...). Every checkout
//! a bisect step does is the app's own safe checkout (never forced, untracked and ignored files
//! kept): a step that would overwrite local changes is [`EngineError::CheckoutConflict`] and
//! leaves the bisect as it was. No journal entry: HEAD only moves to commits of the history and
//! `bisect.reset` puts it back where the bisect started.

use super::{HeadState, check_in_progress, check_no_operation};
use crate::{EngineError, Message};
use project_domain::{Head, Oid, Operation, Status};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What `bisect.mark` says of a commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BisectMark {
    /// The commit does not have the problem (git's `good`, or the bisect's own word for it).
    Good,
    /// The commit has the problem (git's `bad`, or the bisect's own word for it).
    Bad,
    /// The commit cannot be tested (`git bisect skip`).
    Skip,
}

impl BisectMark {
    /// `good`, `bad` or `skip`, for messages.
    pub fn name(self) -> &'static str {
        match self {
            BisectMark::Good => "good",
            BisectMark::Bad => "bad",
            BisectMark::Skip => "skip",
        }
    }
}

/// The words of the bisect for "good" and "bad": `good`/`bad`, or those given to `git bisect
/// start --term-old/--term-new` from the terminal (`old`/`new`, `fixed`/`broken`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BisectTerms {
    pub good: String,
    pub bad: String,
}

impl Default for BisectTerms {
    fn default() -> Self {
        Self {
            good: "good".to_owned(),
            bad: "bad".to_owned(),
        }
    }
}

impl BisectTerms {
    /// The git subcommand of `mark` (`git bisect <word>`).
    pub fn word(&self, mark: BisectMark) -> &str {
        match mark {
            BisectMark::Good => &self.good,
            BisectMark::Bad => &self.bad,
            BisectMark::Skip => "skip",
        }
    }

    /// Terms the app can pass to git as a subcommand: not empty, without `-` at the start (git
    /// would read an option) and without whitespace or control characters. Git itself refuses
    /// most other names at `git bisect start`; anything else: [`EngineError::NotAllowed`],
    /// to be finished from the terminal. Also refused: a term that starts with the other one
    /// and `-`, or with `skip-` (`refs/bisect/old-x` would be both the bad ref and a good one
    /// for the globs `refs/bisect/<good>-*`, `refs/bisect/skip-*` the backend reads).
    pub fn check(&self) -> Result<(), EngineError> {
        let prefixed = |a: &str, b: &str| a.starts_with(&format!("{b}-"));
        if prefixed(&self.good, &self.bad)
            || prefixed(&self.bad, &self.good)
            || prefixed(&self.good, "skip")
            || prefixed(&self.bad, "skip")
        {
            return Err(EngineError::NotAllowed(msg!(
                "engine-bisect-terms-prefix",
                good = self.good.escape_debug().to_string(),
                bad = self.bad.escape_debug().to_string()
            )));
        }
        let usable = |t: &str| {
            !t.is_empty()
                && !t.starts_with('-')
                && !t.chars().any(|c| c.is_whitespace() || c.is_control())
        };
        if usable(&self.good) && usable(&self.bad) && self.good != self.bad {
            return Ok(());
        }
        Err(EngineError::NotAllowed(msg!(
            "engine-bisect-terms",
            good = self.good.escape_debug().to_string(),
            bad = self.bad.escape_debug().to_string()
        )))
    }
}

/// The bisect in progress (`bisect.status`), read from what git keeps in the worktree's git
/// folder: `refs/bisect/*`, `BISECT_START`, `BISECT_TERMS`, `BISECT_NAMES`,
/// `BISECT_FIRST_PARENT`, `BISECT_HEAD`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BisectState {
    /// The words of this bisect (`good`/`bad` unless started from the terminal with other
    /// terms): `bisect.mark` maps `good`/`bad` onto them.
    pub terms: BisectTerms,
    /// The commits marked good (`refs/bisect/<good>-<id>`).
    pub good: Vec<Oid>,
    /// The commit marked bad (`refs/bisect/<bad>`); `null` until one is marked.
    pub bad: Option<Oid>,
    /// The commits skipped (`refs/bisect/skip-<id>`).
    pub skipped: Vec<Oid>,
    /// The commit to test now: HEAD (`BISECT_HEAD` in a bisect started from the terminal with
    /// `--no-checkout`, or after an interrupted step). The default `rev` of `bisect.mark`.
    pub current: Oid,
    /// A step was interrupted (the app died between git's mark and the checkout, leaving
    /// `BISECT_HEAD`): git chose `current`, but HEAD and the files are still on the commit
    /// tested before. `bisect.mark` without `rev` then only checks `current` out (marks
    /// nothing): a commit is never marked before it was checked out.
    #[serde(default)]
    pub interrupted: bool,
    /// As git prints it after a step ("N revisions left to test after this"): the candidates
    /// (commits reachable from the bad one and from no good one, with the bisect's paths and
    /// `--first-parent`) minus those the midpoint reaches, minus one. 0 until both a good and a
    /// bad commit are known, and at the end.
    pub remaining: usize,
    /// Git's "roughly K steps" for the candidates (`estimate_bisect_steps`).
    pub steps: usize,
    /// The first bad commit, once it is the only candidate left ("is the first bad commit").
    pub first_bad: Option<Oid>,
    /// When only skipped commits are left to test: the bad commit and the skipped candidates,
    /// one of which is the first bad one ("The first bad commit could be any of"). Empty
    /// otherwise.
    #[serde(default)]
    pub first_bad_among: Vec<Oid>,
    /// Where the bisect started and where `bisect.reset` goes back: `{"branch":
    /// "refs/heads/main"}` or `{"detached": "<id>"}` (`BISECT_START`).
    pub start: HeadState,
    /// Started from the terminal with `--no-checkout`: HEAD does not move, `current` is
    /// `BISECT_HEAD`, and no step checks anything out (as git does).
    #[serde(default)]
    pub no_checkout: bool,
    /// Started from the terminal with `--first-parent`.
    #[serde(default)]
    pub first_parent: bool,
    /// The paths the bisect is limited to (`git bisect start ... -- <paths>` from the
    /// terminal), as git keeps them (`BISECT_NAMES`); empty: the whole tree.
    #[serde(default)]
    pub paths: Vec<String>,
}

/// What `bisect.start` asks of the backend: the revisions already resolved to commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BisectStart {
    pub bad: Oid,
    /// At least one, none equal to `bad`.
    pub good: Vec<Oid>,
}

/// What `bisect.mark` asks of the backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BisectMarkRequest {
    pub mark: BisectMark,
    /// The commit to mark (the resolved `rev`).
    pub commit: Oid,
}

/// Git's estimate of the steps left for `all` candidates (`estimate_bisect_steps` in
/// `bisect.c`): about `log2(all)`, one less when `all` is closer to the power of two below.
pub fn estimate_bisect_steps(all: usize) -> usize {
    if all < 3 {
        return 0;
    }
    let n = usize::try_from(all.ilog2()).unwrap_or(0);
    let e = 1usize << n;
    let x = all - e;
    if e < 3 * x { n } else { n - 1 }
}

/// Git's "revisions left to test after this" for `all` candidates of which the midpoint
/// reaches `reaches` (itself included): `all - reaches - 1`, never below 0.
pub fn bisect_remaining(all: usize, reaches: usize) -> usize {
    all.saturating_sub(reaches).saturating_sub(1)
}

/// The checks of `bisect.start` on the state read now: no operation in progress (a bisect
/// included), HEAD with commits, `bad` not among the good ones.
pub fn check_bisect_start(status: &Status, start: &BisectStart) -> Result<(), EngineError> {
    check_no_operation("bisect.start", msg!("engine-busy-bisect"), status.operation)?;
    if matches!(status.head, Head::Branch { target: None, .. }) {
        return Err(EngineError::NotAllowed(msg!("engine-bisect-unborn")));
    }
    if start.good.contains(&start.bad) {
        return Err(EngineError::InvalidParams {
            id: "bisect.start",
            reason: msg!("engine-bisect-both", id = start.bad.short()),
        });
    }
    Ok(())
}

/// A bisect must be in progress (`bisect.mark`, `bisect.reset`), otherwise
/// [`EngineError::NotAllowed`].
pub fn check_bisecting(command: &str, status: &Status) -> Result<(), EngineError> {
    check_in_progress(command, Operation::Bisect, status)
}

/// The error of a bisect whose state git keeps but the app cannot read (`BISECT_START`
/// missing or not a branch or id): to be finished from the terminal.
pub fn bisect_unreadable(reason: impl Into<String>) -> EngineError {
    EngineError::NotAllowed(msg!("engine-bisect-unreadable", reason = reason.into()))
}

/// The warning of a step whose checkout git reported as failed although HEAD did move (a
/// `post-checkout` hook that failed): the step counts, git's text is kept.
pub fn bisect_hook_warning(error: &EngineError) -> Message {
    msg!("engine-bisect-hook", error = error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_are_estimated_as_git_does() {
        // Values of git's `estimate_bisect_steps`.
        let expected = [
            (0, 0),
            (1, 0),
            (2, 0),
            (3, 1),
            (4, 1),
            (5, 1),
            (6, 2),
            (7, 2),
            (8, 2),
            (11, 3),
            (12, 3),
            (16, 3),
            (100, 6),
            (1024, 9),
            (1500, 10),
        ];
        for (all, steps) in expected {
            assert_eq!(estimate_bisect_steps(all), steps, "{all}");
        }
        assert_eq!(bisect_remaining(7, 4), 2);
        assert_eq!(bisect_remaining(1, 1), 0);
        assert_eq!(bisect_remaining(0, 0), 0);
    }

    #[test]
    fn the_terms_git_could_read_as_options_are_refused() {
        assert!(BisectTerms::default().check().is_ok());
        let terms = |good: &str, bad: &str| BisectTerms {
            good: good.into(),
            bad: bad.into(),
        };
        assert!(terms("old", "new").check().is_ok());
        assert_eq!(terms("old", "new").word(BisectMark::Bad), "new");
        assert_eq!(terms("old", "new").word(BisectMark::Skip), "skip");
        for (good, bad) in [("-x", "new"), ("old", ""), ("a b", "new"), ("x", "x")] {
            let err = terms(good, bad).check().unwrap_err();
            assert!(
                matches!(&err, EngineError::NotAllowed(m) if m.key() == "engine-bisect-terms"),
                "{good} {bad}: {err}"
            );
        }
    }
}
