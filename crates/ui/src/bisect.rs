//! Bisect (S70): find the commit that introduced a problem. Data only, no egui: tested with
//! unit tests. Command contract in `impl-docs/git/bisect.md`.
//!
//! - **Start**: the commit menu's "Bisect: start here as bad…" / "…as good…" opens a dialog
//!   asking for the other end (a branch, tag or commit id; several good ones separated by
//!   spaces), then `bisect.start {"bad", "good": [...]}`. A refusal of git or of the engine
//!   (unknown rev, a good commit that is not an ancestor of the bad one) stays in the dialog.
//! - **Panel**: while `repo.status` says a bisect is in progress, `bisect.status` is read once
//!   per status (as `repo.operation` for the other operations) and the operation panel shows
//!   it: the revisions left, the commit to test, "Good", "Bad", "Skip", "End bisect", with the
//!   bisect's own terms when it was started from the terminal with other ones. Every step is
//!   `bisect.mark {"mark"}` (the commit to test) and the commit menu marks any other commit
//!   (`"rev"`).
//! - **The end**: the first bad commit is selected and shown; "End bisect" (`bisect.reset`)
//!   puts HEAD back where the bisect started and says which commits were saved in a backup.
//! - **Local changes**: a step (or the start, or the end) refused because the checkout would
//!   overwrite them is a [`Failure`] with "Stash…", which hands the command to the stash dialog
//!   ("Stash and …", U68, [`crate::stash_retry`]).
//!
//! No journal: undo and redo stay off during a bisect (the toolbar says why).

use crate::discard::History;
use crate::fetch::{self, Failure};
use crate::graph::BisectBadge;
use crate::merge::{Outcome, Received, message_texts, reread_warning};
use crate::stash_retry::{Retry, Route};
use crate::{Done, ErrorKind, Request, Tab, status};
use project_domain::{Head, Oid, Operation, Status};
use project_engine::{
    BisectMark, BisectMarkParams, BisectResetResult, BisectStartParams, BisectState,
    BisectStepResult, HeadState,
};
use project_i18n::tr;
use serde_json::{Value, json};

/// The command that reads the bisect in progress.
pub const STATUS: &str = "bisect.status";

/// The actions of this area, dispatched by [`Tab::apply`](crate::Tab::apply).
#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// "Bisect: start here as bad…" / "…as good…" on the commit `id` (shown as `what`).
    Open { side: Side, id: Oid, what: String },
    /// The other end typed in the start dialog.
    Other(String),
    /// "Start bisect" in the dialog (`bisect.start`).
    Submit,
    /// Closes the start dialog.
    CloseDialog,
    /// "Good", "Bad", "Skip": marks `rev` (`None`: the commit to test).
    Mark { mark: BisectMark, rev: Option<Oid> },
    /// "End bisect" (`bisect.reset`).
    Reset,
    /// Closes the dialog of a step refused for local changes.
    DismissRefusal,
}

/// What the commit chosen in the menu is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// It has the problem: the dialog asks for the good ones.
    Bad,
    /// It does not: the dialog asks for the bad one (HEAD by default).
    Good,
}

/// A bisect command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Start,
    Mark(BisectMark),
    Reset,
}

impl Op {
    /// The id of the Registry command.
    pub fn command(self) -> &'static str {
        match self {
            Op::Start => "bisect.start",
            Op::Mark(_) => "bisect.mark",
            Op::Reset => "bisect.reset",
        }
    }
}

/// The dialog of "Bisect: start here as …".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartDialog {
    pub side: Side,
    /// The commit chosen in the menu.
    pub id: Oid,
    /// How it is shown (branch name or short id).
    pub what: String,
    /// The other end as typed: the good revs (separated by spaces) or the bad one.
    pub other: String,
    /// The engine or git refused the start: nothing changed.
    pub error: Option<String>,
    /// `bisect.start` sent.
    pub sending: bool,
}

impl StartDialog {
    /// The revs typed, one per word.
    fn revs(&self) -> Vec<String> {
        self.other.split_whitespace().map(str::to_owned).collect()
    }

    /// Something typed and nothing sent yet.
    pub fn can_submit(&self) -> bool {
        !self.sending && !self.revs().is_empty()
    }

    fn params(&self) -> Value {
        let id = self.id.to_string();
        let params = match self.side {
            Side::Bad => BisectStartParams {
                bad: Some(id),
                good: self.revs(),
            },
            Side::Good => BisectStartParams {
                bad: Some(self.other.trim().to_owned()),
                good: vec![id],
            },
        };
        crate::params(params)
    }
}

/// A command sent and not yet answered: what a refusal for local changes sends again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sending {
    /// The description for the status bar (`Marking abc1234 as good`).
    label: String,
    /// The parameters as they were sent.
    params: Value,
}

/// The state of the bisect area.
#[derive(Debug, Default)]
pub struct BisectBox {
    /// The last read of `bisect.status` (or the one in a command's answer); `None` without a
    /// bisect.
    state: Option<BisectState>,
    /// The error of the last read.
    error: Option<String>,
    /// The status number for which `bisect.status` was last requested.
    asked_for: Option<u64>,
    reading: bool,
    dialog: Option<StartDialog>,
    sending: Option<Sending>,
    /// A command refused for local changes: the failure dialog with "Stash…".
    refusal: Option<Failure>,
}

impl BisectBox {
    /// A new repo status (number `seq`) with `operation`: without a bisect what was read goes;
    /// with one, `true` if `bisect.status` must be requested for it (one at a time).
    pub fn want_state(&mut self, operation: Option<Operation>, seq: u64) -> bool {
        if operation != Some(Operation::Bisect) {
            self.state = None;
            self.error = None;
            self.asked_for = Some(seq);
            return false;
        }
        if self.reading || self.asked_for == Some(seq) {
            return false;
        }
        self.asked_for = Some(seq);
        self.reading = true;
        true
    }

    /// The answer of `bisect.status`.
    pub fn receive_state(&mut self, result: Result<Value, String>) {
        self.reading = false;
        match result.and_then(|v| crate::decode::<Option<BisectState>>(STATUS, v)) {
            Ok(state) => {
                self.state = state;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// The bisect in progress, once read.
    pub fn state(&self) -> Option<&BisectState> {
        self.state.as_ref()
    }

    /// Why the bisect could not be read.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn dialog(&self) -> Option<&StartDialog> {
        self.dialog.as_ref()
    }

    pub fn modal_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// A bisect command is on its way.
    pub fn busy(&self) -> bool {
        self.sending.is_some()
    }

    /// The failure dialog of a command refused for local changes.
    pub fn refusal(&self) -> Option<&Failure> {
        self.refusal.as_ref()
    }

    pub(crate) fn refusal_mut(&mut self) -> Option<&mut Failure> {
        self.refusal.as_mut()
    }

    pub fn dismiss(&mut self) {
        self.refusal = None;
    }

    /// Opens the start dialog for the commit `id`.
    pub fn open(&mut self, side: Side, id: Oid, what: String) {
        let other = match side {
            Side::Bad => String::new(),
            Side::Good => "HEAD".to_owned(),
        };
        self.dialog = Some(StartDialog {
            side,
            id,
            what,
            other,
            error: None,
            sending: false,
        });
    }

    pub fn set_other(&mut self, other: String) {
        if let Some(dialog) = &mut self.dialog
            && !dialog.sending
        {
            dialog.other = other;
            dialog.error = None;
        }
    }

    /// Closes the start dialog, unless the start is on its way.
    pub fn close(&mut self) {
        if self.dialog.as_ref().is_some_and(|d| !d.sending) {
            self.dialog = None;
        }
    }

    /// "Start bisect": the parameters and the label, if the dialog can send.
    pub fn submit_start(&mut self) -> Option<(Op, Value, String)> {
        let dialog = self.dialog.as_mut().filter(|d| d.can_submit())?;
        dialog.sending = true;
        dialog.error = None;
        let params = dialog.params();
        Some(self.send(Op::Start, params, tr!("bisect-start-label")))
    }

    /// "Good", "Bad", "Skip" on `rev` (`None`: the commit to test), during a bisect.
    pub fn mark(&mut self, mark: BisectMark, rev: Option<Oid>) -> Option<(Op, Value, String)> {
        let state = self.state.as_ref()?;
        if self.sending.is_some() {
            return None;
        }
        let shown = rev.unwrap_or(state.current);
        let label = tr!(
            "bisect-mark-label",
            id = shown.short(),
            mark = mark_name(state, mark)
        );
        let params = crate::params(BisectMarkParams {
            mark,
            rev: rev.map(|id| id.to_string()),
        });
        Some(self.send(Op::Mark(mark), params, label))
    }

    /// "End bisect".
    pub fn reset(&mut self) -> Option<(Op, Value, String)> {
        if self.sending.is_some() {
            return None;
        }
        Some(self.send(Op::Reset, json!({}), tr!("bisect-reset-label")))
    }

    fn send(&mut self, op: Op, params: Value, label: String) -> (Op, Value, String) {
        self.refusal = None;
        self.sending = Some(Sending {
            label: label.clone(),
            params: params.clone(),
        });
        (op, params, label)
    }

    /// The command refused for local changes is sent again after a stash ("Stash and …"):
    /// its answer is waited for as when it was first sent.
    pub(crate) fn restart(&mut self, sending: Sending) {
        self.refusal = None;
        self.sending = Some(sending);
    }

    /// The answer of `op`: what to show, and the commit to select (the first bad one at the
    /// end, otherwise the one to test).
    pub fn receive(
        &mut self,
        op: Op,
        result: Result<Value, String>,
        kind: Option<ErrorKind>,
        detail: Option<String>,
        history: History,
    ) -> (Received, Option<Oid>) {
        let Some(sending) = self.sending.take() else {
            return (unexpected(op), None);
        };
        self.refusal = None;
        let starting = op == Op::Start;
        match result {
            Err(_) if kind == Some(ErrorKind::CheckoutConflict) => {
                if starting {
                    self.dialog = None;
                }
                (self.refused(op, sending, detail), None)
            }
            Err(e) if starting && self.dialog.is_some() => {
                // Refused before starting (or git refused the marks: no bisect is left).
                if let Some(dialog) = &mut self.dialog {
                    dialog.sending = false;
                    dialog.error = Some(match detail.filter(|_| kind == Some(ErrorKind::Git)) {
                        Some(git) if !git.trim().is_empty() && !e.contains(git.trim()) => {
                            format!("{e}\n{}", git.trim())
                        }
                        _ => e,
                    });
                }
                (Received::Inline, None)
            }
            Err(e) => {
                let refused =
                    matches!(kind, Some(ErrorKind::NotAllowed | ErrorKind::InvalidParams));
                let message = tr!("common-failed", label = &sending.label, error = &e);
                (
                    Received::Failed {
                        message,
                        reload: !refused,
                    },
                    None,
                )
            }
            Ok(value) => match op {
                Op::Start | Op::Mark(_) => {
                    match crate::decode::<BisectStepResult>(op.command(), value) {
                        Ok(r) => {
                            self.dialog = None;
                            self.state = r.bisect.clone();
                            if r.bisect.is_some() {
                                self.error = None;
                            }
                            let select =
                                r.bisect.as_ref().map(|s| s.first_bad.unwrap_or(s.current));
                            (step_outcome(op, r, history), select)
                        }
                        Err(e) => (failed(e), None),
                    }
                }
                Op::Reset => match crate::decode::<BisectResetResult>(op.command(), value) {
                    Ok(r) => {
                        self.state = None;
                        (reset_outcome(r, history), None)
                    }
                    Err(e) => (failed(e), None),
                },
            },
        }
    }

    /// `op` refused because its checkout would overwrite local changes: the failure dialog
    /// with "Stash…", which can send it again.
    fn refused(&mut self, op: Op, sending: Sending, detail: Option<String>) -> Received {
        let files: Vec<String> = detail
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        let shown = files
            .iter()
            .take(crate::branch::REFUSED_FILES_SHOWN)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let text = match files.len() {
            0 => None,
            n if n > crate::branch::REFUSED_FILES_SHOWN => Some(tr!(
                "common-files-and-more",
                files = shown,
                n = n - crate::branch::REFUSED_FILES_SHOWN
            )),
            _ => Some(shown),
        };
        let mut failure =
            fetch::local_changes_failure(tr!("bisect-refused-title"), text.as_deref());
        let button = match op {
            Op::Start => tr!("stash-retry-bisect-start"),
            Op::Mark(_) => tr!("stash-retry-bisect-mark"),
            Op::Reset => tr!("stash-retry-bisect-reset"),
        };
        let message = tr!(
            "bisect-refused",
            what = &sending.label,
            error = &failure.explanation
        );
        failure.retry = Some(Box::new(Retry::new(
            sending.params.clone(),
            sending.label.clone(),
            button,
            Route::Bisect(op, sending),
        )));
        self.refusal = Some(failure);
        Received::Failed {
            message,
            reload: false,
        }
    }
}

fn unexpected(op: Op) -> Received {
    Received::Failed {
        message: tr!("common-unexpected-response", command = op.command()),
        reload: true,
    }
}

fn failed(message: String) -> Received {
    Received::Failed {
        message,
        reload: true,
    }
}

/// The word for `mark` in this bisect: "good"/"bad" translated, or the bisect's own terms.
pub fn mark_name(state: &BisectState, mark: BisectMark) -> String {
    match mark {
        BisectMark::Good if custom_terms(state) => state.terms.good.clone(),
        BisectMark::Bad if custom_terms(state) => state.terms.bad.clone(),
        BisectMark::Good => tr!("bisect-word-good"),
        BisectMark::Bad => tr!("bisect-word-bad"),
        BisectMark::Skip => tr!("bisect-word-skip"),
    }
}

/// The bisect was started from the terminal with other terms than `good`/`bad`.
pub fn custom_terms(state: &BisectState) -> bool {
    state.terms.good != "good" || state.terms.bad != "bad"
}

/// The text of a mark button: "Good", or "“old” (good)" with the bisect's own terms.
pub fn button_text(state: &BisectState, mark: BisectMark) -> String {
    match mark {
        BisectMark::Good if custom_terms(state) => {
            tr!("bisect-good-term", term = &state.terms.good)
        }
        BisectMark::Bad if custom_terms(state) => tr!("bisect-bad-term", term = &state.terms.bad),
        BisectMark::Good => tr!("bisect-good"),
        BisectMark::Bad => tr!("bisect-bad"),
        BisectMark::Skip => tr!("bisect-skip"),
    }
}

/// Where the bisect stands, for the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// No bad commit marked yet.
    NeedBad,
    /// No good commit marked yet.
    NeedGood,
    /// Testing `current`: `remaining` revisions left after it, about `steps` steps.
    Testing { remaining: usize, steps: usize },
    /// The first bad commit was found.
    Found(Oid),
    /// Only skipped commits are left: the first bad one is one of these.
    OnlySkipped(Vec<Oid>),
}

/// Where `state` stands.
pub fn stage(state: &BisectState) -> Stage {
    if let Some(id) = state.first_bad {
        Stage::Found(id)
    } else if !state.first_bad_among.is_empty() {
        Stage::OnlySkipped(state.first_bad_among.clone())
    } else if state.bad.is_none() {
        Stage::NeedBad
    } else if state.good.is_empty() {
        Stage::NeedGood
    } else {
        Stage::Testing {
            remaining: state.remaining,
            steps: state.steps,
        }
    }
}

/// The line under the panel's title: what is left to do.
pub fn progress_text(state: &BisectState) -> String {
    match stage(state) {
        Stage::NeedBad => tr!("bisect-need-bad", term = mark_name(state, BisectMark::Bad)),
        Stage::NeedGood => tr!(
            "bisect-need-good",
            term = mark_name(state, BisectMark::Good)
        ),
        Stage::Testing { remaining, steps } => {
            tr!("bisect-remaining", n = remaining, steps = steps)
        }
        Stage::Found(id) => tr!(
            "bisect-found",
            id = id.short(),
            term = mark_name(state, BisectMark::Bad)
        ),
        Stage::OnlySkipped(ids) => tr!("bisect-only-skipped", n = ids.len()),
    }
}

/// What the bisect was started with from the terminal: other terms, `--no-checkout`,
/// `--first-parent`, paths. Empty for a bisect started here.
pub fn options_text(state: &BisectState) -> Vec<String> {
    let mut lines = Vec::new();
    if custom_terms(state) {
        lines.push(tr!(
            "bisect-terms",
            good = &state.terms.good,
            bad = &state.terms.bad
        ));
    }
    if state.no_checkout {
        lines.push(tr!("bisect-no-checkout"));
    }
    if state.first_parent {
        lines.push(tr!("bisect-first-parent"));
    }
    if !state.paths.is_empty() {
        lines.push(tr!("bisect-paths", paths = state.paths.join(", ")));
    }
    lines
}

/// The marks of `state` for the graph: good, bad, skipped, the commit to test (until the
/// end) and the first bad commit, with their texts.
pub fn badges(state: &BisectState) -> Vec<(Oid, BisectBadge, String)> {
    let mut out = Vec::new();
    if let Some(id) = state.first_bad {
        out.push((
            id,
            BisectBadge::FirstBad,
            tr!(
                "bisect-label-first-bad",
                term = mark_name(state, BisectMark::Bad)
            ),
        ));
    } else if state.first_bad_among.is_empty() {
        out.push((
            state.current,
            BisectBadge::Current,
            tr!("bisect-label-current"),
        ));
    }
    if let Some(id) = state.bad
        && state.first_bad != Some(id)
    {
        out.push((id, BisectBadge::Bad, mark_name(state, BisectMark::Bad)));
    }
    for id in &state.good {
        out.push((*id, BisectBadge::Good, mark_name(state, BisectMark::Good)));
    }
    for id in &state.skipped {
        out.push((*id, BisectBadge::Skip, mark_name(state, BisectMark::Skip)));
    }
    out
}

/// Where "End bisect" goes back: the branch's short name or the commit.
pub fn start_name(state: &BisectState) -> String {
    match &state.start {
        HeadState::Branch(full) => project_domain::branch_short(full).to_owned(),
        HeadState::Detached(id) => tr!("bisect-start-commit", id = id.short()),
    }
}

/// Why the commit menu's "Bisect: start here…" is off, if it is: an operation in progress
/// (a bisect included) or no commit on HEAD.
pub fn start_blocked(head: &Head, status: Option<&Status>) -> Option<String> {
    if status.is_some_and(|s| s.operation.is_some()) {
        Some(tr!("bisect-menu-operation"))
    } else if head.target().is_none() {
        Some(tr!("bisect-menu-unborn"))
    } else {
        None
    }
}

/// The status bar after `bisect.start` or `bisect.mark`.
fn step_outcome(op: Op, r: BisectStepResult, history: History) -> Received {
    let notice = match (&r.bisect, op) {
        (Some(state), _) => {
            let progress = progress_text(state);
            match (op, r.marked) {
                (Op::Mark(mark), Some(id)) => tr!(
                    "bisect-marked",
                    id = id.short(),
                    mark = mark_name(state, mark),
                    progress = progress
                ),
                // An interrupted step finished: the commit to test checked out, nothing marked.
                (Op::Mark(_), None) => tr!("bisect-step-done"),
                _ => tr!("bisect-started", progress = progress),
            }
        }
        (None, _) => tr!("bisect-step-done"),
    };
    let what = notice.clone();
    let notice = status::with_backups(notice, &r.backups);
    let warning = reread_warning(
        &what,
        &message_texts(&r.warnings),
        r.status_error,
        r.bisect_error
            .map(|e| tr!("bisect-not-reloaded", error = e)),
    );
    Received::Done(Box::new(Outcome {
        notice,
        status: r.status,
        refs: None,
        history,
        warning,
        moved: false,
        show_changes: false,
    }))
}

/// The status bar after `bisect.reset`: where HEAD went back, the first bad commit if one was
/// found, the backups of the bisect's commits that nothing else keeps.
fn reset_outcome(r: BisectResetResult, history: History) -> Received {
    let back = match &r.head {
        HeadState::Branch(full) => project_domain::branch_short(full).to_owned(),
        HeadState::Detached(id) => tr!("bisect-start-commit", id = id.short()),
    };
    let notice = match r.first_bad {
        Some(id) => tr!("bisect-reset-found", back = &back, id = id.short()),
        None => tr!("bisect-reset-done", back = &back),
    };
    let what = notice.clone();
    let notice = status::with_backups(notice, &r.backups);
    let warning = reread_warning(&what, &message_texts(&r.warnings), r.status_error, None);
    Received::Done(Box::new(Outcome {
        notice,
        status: r.status,
        refs: None,
        history,
        warning,
        moved: true,
        show_changes: false,
    }))
}

impl Tab {
    /// The actions of this area, dispatched by [`Tab::apply`].
    pub(crate) fn apply_bisect(&mut self, action: Action) {
        let generation = self.generation;
        let writing = self.executor.writing().is_some();
        let Some(repo) = &mut self.repo else {
            return;
        };
        let send = match action {
            Action::Open { side, id, what } => {
                if !writing
                    && !repo.modal_open()
                    && start_blocked(&repo.head, repo.status.as_ref()).is_none()
                {
                    repo.bisect.open(side, id, what);
                }
                None
            }
            Action::Other(other) => {
                repo.bisect.set_other(other);
                None
            }
            Action::Submit if !writing => repo.bisect.submit_start(),
            Action::CloseDialog => {
                repo.bisect.close();
                None
            }
            Action::Mark { mark, rev } if !writing && !repo.modal_open() => {
                repo.bisect.mark(mark, rev)
            }
            Action::Reset if !writing && !repo.modal_open() => repo.bisect.reset(),
            Action::DismissRefusal => {
                repo.bisect.dismiss();
                None
            }
            Action::Submit | Action::Mark { .. } | Action::Reset => None,
        };
        if let Some((op, params, label)) = send {
            repo.write_error = None;
            repo.write_label = Some(label);
            self.submit(op.command(), params, Request::Bisect(generation, op));
        }
    }

    /// Asks for `bisect.status` when the status says a bisect is in progress and it was not
    /// asked for that status yet.
    pub(crate) fn request_bisect(&mut self) {
        let generation = self.generation;
        let Some(repo) = &mut self.repo else {
            return;
        };
        let Some(operation) = repo.status.as_ref().map(|s| s.operation) else {
            return;
        };
        if repo.bisect.want_state(operation, repo.status_seq) {
            self.submit(STATUS, json!({}), Request::BisectStatus(generation));
        }
    }

    /// The answer of `bisect.status`: the panel and the marks of the graph.
    pub(crate) fn receive_bisect_status(&mut self, generation: u64, done: Done) {
        crate::log_failure(&done);
        if let Some(repo) = self.current(generation) {
            repo.bisect.receive_state(done.result);
            repo.update_labels();
        }
    }

    /// The answer of a bisect command: status from the answer, the panel and the marks from
    /// the bisect it gives back, then the commit to test (or the first bad one) selected.
    pub(crate) fn receive_bisect(&mut self, generation: u64, op: Op, done: Done) {
        let Some(repo) = self.current(generation) else {
            return;
        };
        repo.write_label = None;
        let history = repo.history.clone();
        let (received, select) =
            repo.bisect
                .receive(op, done.result, done.error_kind, done.error_detail, history);
        repo.update_labels();
        let inline = matches!(received, Received::Inline);
        self.apply_received(generation, &done.command, received);
        if inline {
            // A refused start may still have run git: what it left is read again.
            self.submit("repo.status", json!({}), Request::Status(generation));
        }
        if let Some(id) = select
            && let Some(repo) = self.current(generation)
        {
            repo.stash.select(None);
            repo.reflog.close();
            repo.backups.close();
            self.seek(id);
        }
    }
}

#[cfg(test)]
#[path = "bisect_tests.rs"]
pub(crate) mod tests;
