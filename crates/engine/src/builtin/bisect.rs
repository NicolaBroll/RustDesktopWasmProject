//! Bisect (S70, `impl-docs/git/bisect.md`): `bisect.start`, `bisect.mark`, `bisect.reset` and
//! the reading `bisect.status`. Types and checks shared by the backends in `git/bisect.rs`.
//!
//! The three writes move HEAD (`Access::Write`) but record no journal entry: HEAD only goes
//! to commits of the history, detached, and `bisect.reset` puts it back where the bisect
//! started; `edit.undo`/`edit.redo` stay refused while the bisect is in progress, as every
//! other write that refuses an operation in progress. Every checkout is the safe one of
//! `commit.checkout`: a step that would overwrite local changes is
//! [`EngineError::CheckoutConflict`] (as for `branch.checkout`/`commit.checkout`, so the UI
//! can offer "Stash and retry") and nothing changes, the mark included.

use super::{Out, reread, to_json};
use crate::{
    BisectMark, BisectMarkRequest, BisectStart, BisectState, EngineError, GitBackend, HeadState,
    Message, RestoreOutcome, Session, bisect_unreadable, check_bisect_start, check_bisecting,
};
use project_domain::{Head, Oid, Status};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Parameters of `bisect.start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BisectStartParams {
    /// A commit that has the problem; without: HEAD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bad: Option<String>,
    /// Commits that do not have it: at least one.
    pub good: Vec<String>,
}

/// Parameters of `bisect.mark`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BisectMarkParams {
    /// `good`, `bad` or `skip` (with a bisect started from the terminal with other terms,
    /// `good`/`bad` are its old/new words).
    pub mark: BisectMark,
    /// The commit to mark; without: the one to test now (`current` of `bisect.status`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
}

/// Parameters of `bisect.reset` and `bisect.status`: none.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BisectNoParams {}

/// Result of `bisect.start` and `bisect.mark`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BisectStepResult {
    /// The bisect after the command ([`BisectState`], as `bisect.status` gives it); `null` if
    /// it could not be re-read (see `bisect_error`).
    pub bisect: Option<BisectState>,
    /// Why the bisect could not be re-read; absent when it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bisect_error: Option<String>,
    /// `bisect.mark`: the commit marked (the resolved `rev`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marked: Option<Oid>,
    /// Something to know after the step (a `post-checkout` hook that failed, a detached HEAD
    /// saved in `backup`); usually empty.
    #[serde(default)]
    pub warnings: Vec<Message>,
    /// `refs/project/backup/detached-...` if HEAD was detached on commits that nothing
    /// (branch, tag, remote branch, the bisect's commits and start) keeps, saved before the
    /// checkout; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    /// Every backup the step made, `backup` first: also the previous bad commit that nothing
    /// else keeps, saved before a new bad mark replaces `refs/bisect/<bad>`. Usually empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backups: Vec<String>,
    /// The state re-read after the command; `null` if it could not be re-read.
    pub status: Option<Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_error: Option<String>,
}

/// Result of `bisect.reset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BisectResetResult {
    /// Where HEAD is after the reset, re-read: the start of the bisect,
    /// `{"branch": "refs/heads/main"}` or `{"detached": "<id>"}` (HEAD as it is if a
    /// `--no-checkout` bisect never moved it; the start if HEAD cannot be re-read).
    pub head: HeadState,
    /// The first bad commit the bisect had found, `null` if it had not ended.
    pub first_bad: Option<Oid>,
    /// One per backup in `backups`, and anything unexpected after the checkout.
    #[serde(default)]
    pub warnings: Vec<Message>,
    /// `refs/project/backup/detached-...`: a detached HEAD left that nothing keeps (as for
    /// [`BisectStepResult::backup`]) and the commits of the bisect's refs (marked during the
    /// bisect, or given by id) that no branch, tag, remote branch or the start keeps, saved
    /// before `git bisect reset` removes the refs. Usually empty.
    #[serde(default)]
    pub backups: Vec<String>,
    pub status: Option<Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_error: Option<String>,
}

/// The commit `rev` leads to, for the parameter `field` of `id`: empty, unknown or not a
/// commit → [`EngineError::InvalidParams`]. Git then only receives the full id.
fn commit_of(
    repo: &dyn GitBackend,
    id: &'static str,
    field: &str,
    rev: &str,
) -> Result<Oid, EngineError> {
    if rev.is_empty() {
        return Err(EngineError::InvalidParams {
            id,
            reason: msg!("engine-bisect-empty-rev", field = field),
        });
    }
    repo.commit_id(rev)?
        .ok_or_else(|| EngineError::InvalidParams {
            id,
            reason: msg!(
                "engine-range-not-commit",
                rev = rev.escape_debug().to_string()
            ),
        })
}

fn step_result(repo: &dyn GitBackend, outcome: RestoreOutcome, marked: Option<Oid>) -> Out {
    let (bisect, bisect_error) = reread(repo.bisect_state());
    let (status, status_error) = reread(repo.status());
    Ok(to_json(BisectStepResult {
        bisect: bisect.flatten(),
        bisect_error,
        marked,
        warnings: outcome.warnings,
        backup: outcome.backups.first().cloned(),
        backups: outcome.backups,
        status,
        status_error,
    }))
}

/// `bisect.status`: the bisect in progress ([`BisectState`]), `null` without one.
pub(super) fn bisect_status(s: &mut Session, _: BisectNoParams) -> Out {
    Ok(to_json(s.repo()?.bisect_state()?))
}

/// `bisect.start`: starts a bisect between `bad` (HEAD) and `good` and checks out the first
/// commit to test ([`GitOperations::bisect_start`](crate::GitOperations::bisect_start)).
/// Refused during any operation in progress (a bisect included) and with HEAD without commits;
/// local changes are allowed as long as the checkout keeps them (as git), otherwise
/// [`EngineError::CheckoutConflict`] and no bisect is left. Result: [`BisectStepResult`].
pub(super) fn bisect_start(
    s: &mut Session,
    BisectStartParams { bad, good }: BisectStartParams,
) -> Out {
    const ID: &str = "bisect.start";
    if good.is_empty() {
        return Err(EngineError::InvalidParams {
            id: ID,
            reason: msg!("engine-bisect-no-good"),
        });
    }
    let repo = s.repo_mut()?;
    let status = repo.status()?;
    let bad = commit_of(repo, ID, "bad", bad.as_deref().unwrap_or("HEAD"))?;
    let mut goods = Vec::new();
    for rev in &good {
        let id = commit_of(repo, ID, "good", rev)?;
        if !goods.contains(&id) {
            goods.push(id);
        }
    }
    let request = BisectStart { bad, good: goods };
    check_bisect_start(&status, &request)?;
    let outcome = repo.bisect_start(&request)?;
    step_result(repo, outcome, None)
}

/// `bisect.mark`: marks `rev` (the commit to test now) good, bad or skipped and checks out the
/// next one ([`GitOperations::bisect_mark`](crate::GitOperations::bisect_mark)). Without a
/// bisect → [`EngineError::NotAllowed`]. A refused checkout takes the mark back
/// ([`EngineError::CheckoutConflict`], nothing changed). Result: [`BisectStepResult`], with
/// `bisect.first_bad` once found.
pub(super) fn bisect_mark(
    s: &mut Session,
    BisectMarkParams { mark, rev }: BisectMarkParams,
) -> Out {
    const ID: &str = "bisect.mark";
    let repo = s.repo_mut()?;
    let status = repo.status()?;
    check_bisecting(ID, &status)?;
    let state = repo
        .bisect_state()?
        .ok_or_else(|| bisect_unreadable("BISECT_START"))?;
    state.terms.check()?;
    // An interrupted step: the commit to test is not checked out yet, so it is not marked.
    if state.interrupted && rev.is_none() {
        let mut outcome = repo.bisect_resume()?;
        outcome.warnings.insert(
            0,
            msg!("engine-bisect-resumed", commit = state.current.short()),
        );
        return step_result(repo, outcome, None);
    }
    let commit = match rev {
        Some(rev) => commit_of(repo, ID, "rev", &rev)?,
        None => state.current,
    };
    let outcome = repo.bisect_mark(&BisectMarkRequest { mark, commit })?;
    step_result(repo, outcome, Some(commit))
}

/// `bisect.reset`: back to where the bisect started (branch or detached commit) with the safe
/// checkout, then the bisect ends
/// ([`GitOperations::bisect_reset`](crate::GitOperations::bisect_reset)). Refused, with the
/// bisect still in progress, if the checkout is refused (local changes in the way) or the
/// starting branch is gone. Result: [`BisectResetResult`].
pub(super) fn bisect_reset(s: &mut Session, _: BisectNoParams) -> Out {
    const ID: &str = "bisect.reset";
    let repo = s.repo_mut()?;
    let status = repo.status()?;
    check_bisecting(ID, &status)?;
    let state = repo
        .bisect_state()?
        .ok_or_else(|| bisect_unreadable("BISECT_START"))?;
    let outcome = repo.bisect_reset()?;
    let head = match repo.head() {
        Ok(Head::Branch { name, .. }) => HeadState::Branch(format!("refs/heads/{name}")),
        Ok(Head::Detached(id)) => HeadState::Detached(id),
        Err(_) => state.start,
    };
    let (status, status_error) = reread(repo.status());
    Ok(to_json(BisectResetResult {
        head,
        first_bad: state.first_bad,
        warnings: outcome.warnings,
        backups: outcome.backups,
        status,
        status_error,
    }))
}

#[cfg(test)]
#[path = "bisect_tests.rs"]
mod tests;
