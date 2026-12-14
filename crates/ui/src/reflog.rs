//! The reflog (S71): View → "Reflog…" (HEAD's) or "Show reflog" in a branch's menu shows
//! `repo.reflog` in place of the graph, as the backups view (S68) does: the entries newest
//! first, a page at a time ("Load more"), the selected one on the right as a commit (its details
//! and files, a file's diff in the center), and the ways back, all existing commands: "Create a
//! branch here…" (the branch dialog at the entry's id, `branch.create {"name", "start"}`),
//! "Check out this commit" (`commit.checkout {"rev"}`, with the detached-HEAD confirmation and
//! its refusals) and "Reset «branch» to here…" (the reset dialog: `branch.reset_preview`, then
//! `branch.reset {"target", "mode", "expected", "confirm"?}`), which moves only the current
//! branch: on another branch's reflog it is off with the reason. Data only, no egui: tested with
//! unit tests. Contract in `impl-docs/git/reading.md` ("Reflog").
//!
//! - **The list** is read when the view opens, with "Refresh" and after every write while the
//!   view is open (a write adds entries at the top): a refresh reads again from the newest as
//!   many entries as were loaded, so the list keeps its length, and the selection follows its
//!   entry (same id, time and message) even though its selector changed.
//! - **Paging**: "Load more" asks for the next page (`skip` = the entries loaded); an answer
//!   older than the last request is dropped.

use crate::{Done, Tab, format};
use project_domain::{Head, Oid, Signature};
use project_engine::{ReflogAction, ReflogEntry, ReflogPage, RepoReflogParams};
use project_i18n::tr;
use serde_json::Value;

/// The id of the command that reads the reflog.
pub const COMMAND: &str = "repo.reflog";
/// The entries asked for in one page.
pub const PAGE: usize = 200;

/// The actions of this area, dispatched by [`Tab::apply`](crate::Tab::apply).
#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// View → "Reflog…" (`None`: HEAD's) or "Show reflog" of a branch (its full name): the view
    /// opens in place of the graph and the first page is read.
    Open(Option<String>),
    /// Back to the graph.
    Close,
    /// Reads the list again from the newest.
    Refresh,
    /// "Load more": the next page.
    More,
    /// A click on the entry at this position of the list.
    Select(usize),
    /// "Create a branch here…": the new-branch dialog at the id of the entry shown.
    NewBranch,
}

/// A request on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    seq: u64,
    skip: usize,
}

/// The entry shown on the right, found again after a refresh by what does not change.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    id: Oid,
    date: i64,
    message: String,
}

impl Key {
    fn of(entry: &ReflogEntry) -> Self {
        Self {
            id: entry.id,
            date: entry.date,
            message: entry.message.clone(),
        }
    }

    fn matches(&self, entry: &ReflogEntry) -> bool {
        entry.id == self.id && entry.date == self.date && entry.message == self.message
    }
}

/// The reflog view: which reflog, the entries loaded, the selection.
#[derive(Debug, Default)]
pub struct ReflogBox {
    /// The view is shown in place of the graph.
    open: bool,
    /// The reflog asked for: `None` HEAD's, otherwise a ref's full name.
    target: Option<String>,
    /// `None` until the first answer.
    page: Option<ReflogPage>,
    error: Option<String>,
    /// The request on its way, if any.
    asked: Option<Asked>,
    seq: u64,
    selected: Option<Key>,
}

impl ReflogBox {
    /// True if the view is shown.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Shows the reflog of `target` (`None`: HEAD): what was there for another ref goes.
    pub fn open(&mut self, target: Option<String>) {
        if self.target != target {
            self.page = None;
            self.error = None;
            self.selected = None;
            self.asked = None;
            self.target = target;
        }
        self.open = true;
    }

    /// Hides the view (the list stays for the next time).
    pub fn close(&mut self) {
        self.open = false;
    }

    /// The reflog asked for: `None` for HEAD, otherwise a ref's full name.
    pub fn target(&self) -> Option<&str> {
        self.target.as_deref()
    }

    /// The name shown in the title: `HEAD` or the ref's short name.
    pub fn title_name(&self) -> String {
        match &self.target {
            None => "HEAD".to_owned(),
            Some(name) => short_ref(name).to_owned(),
        }
    }

    /// The entries, once read.
    pub fn entries(&self) -> Option<&[ReflogEntry]> {
        self.page.as_ref().map(|p| p.entries.as_slice())
    }

    /// There are older entries than the ones loaded.
    pub fn has_more(&self) -> bool {
        self.page.as_ref().is_some_and(|p| p.has_more)
    }

    /// Why the reflog could not be read.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// True if a read is on its way.
    pub fn loading(&self) -> bool {
        self.asked.is_some()
    }

    /// True if "Load more" is on its way.
    pub fn loading_more(&self) -> bool {
        self.asked.is_some_and(|a| a.skip > 0)
    }

    /// The parameters to read from the newest (as many entries as are loaded, at least a
    /// page), with the number of the request.
    pub fn start_refresh(&mut self) -> (Value, u64) {
        let loaded = self.entries().map_or(0, <[ReflogEntry]>::len);
        self.ask(0, loaded.max(PAGE))
    }

    /// The parameters of the next page, unless there is none or a read is on its way.
    pub fn start_more(&mut self) -> Option<(Value, u64)> {
        if self.loading() || !self.has_more() {
            return None;
        }
        let skip = self.entries().map_or(0, <[ReflogEntry]>::len);
        Some(self.ask(skip, PAGE))
    }

    fn ask(&mut self, skip: usize, limit: usize) -> (Value, u64) {
        self.seq += 1;
        self.asked = Some(Asked {
            seq: self.seq,
            skip,
        });
        let params = crate::params(RepoReflogParams {
            name: self.target.clone(),
            skip,
            limit: Some(limit),
        });
        (params, self.seq)
    }

    /// The answer of request `seq`: an older one is dropped. A failure keeps what was loaded
    /// (with the error).
    pub fn receive(&mut self, seq: u64, result: Result<Value, String>) {
        let Some(asked) = self.asked.filter(|a| a.seq == seq) else {
            return;
        };
        self.asked = None;
        match result.and_then(|value| crate::decode::<ReflogPage>(COMMAND, value)) {
            Ok(page) => {
                self.error = None;
                match &mut self.page {
                    Some(old) if asked.skip > 0 => {
                        old.entries.extend(page.entries);
                        old.has_more = page.has_more;
                    }
                    _ => self.page = Some(page),
                }
                // The entry shown may be gone (expired, another ref): nothing is shown then.
                let entries = self.entries().unwrap_or_default();
                if let Some(key) = &self.selected
                    && !entries.iter().any(|e| key.matches(e))
                {
                    self.selected = None;
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// A click on the entry at `index`.
    pub fn select(&mut self, index: usize) {
        self.selected = self.entries().and_then(|e| e.get(index)).map(Key::of);
    }

    /// True if the entry at `index` is the one shown.
    pub fn is_selected(&self, entry: &ReflogEntry) -> bool {
        self.selected.as_ref().is_some_and(|k| k.matches(entry))
    }

    /// The entry shown on the right.
    pub fn shown(&self) -> Option<&ReflogEntry> {
        let key = self.selected.as_ref()?;
        self.entries()?.iter().find(|e| key.matches(e))
    }
}

/// `refs/heads/main` → `main`, `refs/remotes/origin/main` → `origin/main`.
pub fn short_ref(name: &str) -> &str {
    name.strip_prefix("refs/heads/")
        .or_else(|| name.strip_prefix("refs/remotes/"))
        .or_else(|| name.strip_prefix("refs/tags/"))
        .unwrap_or(name)
}

/// The kebab-case name of an action, as the engine writes it (and as the `.ftl` selects it).
fn action_name(action: ReflogAction) -> &'static str {
    match action {
        ReflogAction::Commit => "commit",
        ReflogAction::Amend => "amend",
        ReflogAction::Merge => "merge",
        ReflogAction::Checkout => "checkout",
        ReflogAction::Reset => "reset",
        ReflogAction::Rebase => "rebase",
        ReflogAction::Pull => "pull",
        ReflogAction::CherryPick => "cherry-pick",
        ReflogAction::Revert => "revert",
        ReflogAction::Branch => "branch",
        ReflogAction::Clone => "clone",
        ReflogAction::Fetch => "fetch",
        ReflogAction::Push => "push",
        ReflogAction::Stash => "stash",
        ReflogAction::Undo => "undo",
        ReflogAction::Redo => "redo",
        ReflogAction::Other => "other",
    }
}

/// The name of an action on its badge, e.g. "Commit" or "Reset".
pub fn action_label(action: ReflogAction) -> String {
    tr!("reflog-action", action = action_name(action))
}

/// The group of an action, for the badge's colour: what added commits, what moved a ref
/// elsewhere (the moves that can leave commits behind), what came from or went to a remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// Commit, amend, merge, cherry-pick, revert.
    Wrote,
    /// Reset, rebase, undo, redo: the ref jumped, commits may be left behind.
    Moved,
    /// Checkout, branch, clone, fetch, pull, push.
    Switched,
    /// Stash and anything else.
    Other,
}

/// The group of `action`.
pub fn group(action: ReflogAction) -> Group {
    use ReflogAction as R;
    match action {
        R::Commit | R::Amend | R::Merge | R::CherryPick | R::Revert => Group::Wrote,
        R::Reset | R::Rebase | R::Undo | R::Redo => Group::Moved,
        R::Checkout | R::Branch | R::Clone | R::Fetch | R::Pull | R::Push => Group::Switched,
        R::Stash | R::Other => Group::Other,
    }
}

/// When the ref moved: the date and time (UTC), or "unknown" without a time.
pub fn date(entry: &ReflogEntry) -> String {
    if entry.date <= 0 {
        return tr!("reflog-date-unknown");
    }
    tr!(
        "reflog-date-utc",
        date = format::date_time(&Signature {
            name: String::new(),
            email: String::new(),
            time: entry.date,
            offset_min: 0,
        })
    )
}

/// The date as the commit list shows it: relative with `now`, otherwise [`date`].
pub fn list_date(entry: &ReflogEntry, now: Option<i64>) -> String {
    match now {
        Some(now) if entry.date > 0 => format::ago(now.saturating_sub(entry.date)),
        _ => date(entry),
    }
}

/// The tooltip of a row: the selector, the message, the date, whether a ref holds the commit.
pub fn tooltip(entry: &ReflogEntry) -> String {
    let mut lines = vec![entry.selector.clone(), entry.message.clone(), date(entry)];
    if !entry.on_a_ref {
        lines.push(tr!("reflog-off-ref-hint"));
    }
    lines.join("\n")
}

/// What "Reset … to here…" says and whether it is off, for the reflog of `target` (`None`:
/// HEAD's) with HEAD at `head`: `branch.reset` moves only the current branch (or a detached
/// HEAD), so on another branch's reflog it is off with the reason.
pub fn reset_gate(
    target: Option<&str>,
    head: &Head,
    in_operation: bool,
) -> (String, Option<String>) {
    let (label, blocked) = match head {
        Head::Branch { name, target: tip } => (
            tr!("reset-menu-item", branch = name),
            tip.is_none()
                .then(|| tr!("reset-menu-unborn", branch = name)),
        ),
        Head::Detached(_) => (tr!("reset-menu-item-detached"), None),
    };
    let current = match head {
        Head::Branch { name, .. } => Some(format!("refs/heads/{name}")),
        Head::Detached(_) => None,
    };
    if let Some(target) = target
        && current.as_deref() != Some(target)
    {
        let shown = short_ref(target);
        return (
            tr!("reflog-reset-other", branch = shown),
            Some(tr!("reflog-reset-not-current", branch = shown)),
        );
    }
    let blocked = blocked.or_else(|| in_operation.then(|| tr!("reset-menu-operation")));
    (label, blocked)
}

impl Tab {
    /// The actions of this function, dispatched by [`Tab::apply`].
    pub(crate) fn apply_reflog(&mut self, action: Action) {
        let generation = self.generation;
        let Some(repo) = &mut self.repo else {
            return;
        };
        match action {
            Action::Open(target) => {
                // In place of the graph: what was in front of it goes.
                repo.conflict.close();
                repo.file.close();
                repo.diff.close();
                repo.compare.close();
                repo.backups.close();
                repo.stash.select(None);
                repo.worktree_selected = false;
                repo.reflog.open(target);
                self.request_reflog(generation);
            }
            Action::Close => {
                repo.reflog.close();
                repo.diff.close();
            }
            Action::Refresh => self.request_reflog(generation),
            Action::More => {
                if let Some((params, seq)) = repo.reflog.start_more() {
                    self.submit(COMMAND, params, crate::Request::Reflog(generation, seq));
                }
            }
            Action::Select(index) => repo.reflog.select(index),
            Action::NewBranch => {
                let Some(entry) = repo.reflog.shown() else {
                    return;
                };
                let start = crate::branch::Start {
                    target: entry.id,
                    label: tr!("branch-start-commit", id = entry.id.short()),
                    remote: None,
                    detail: Some(if entry.subject.is_empty() {
                        entry.message.clone()
                    } else {
                        entry.subject.clone()
                    }),
                };
                let name = format!("recovered-{}", entry.id.short());
                self.apply_branch(crate::branch::Action::NewBranch(start, name));
            }
        }
    }

    /// Reads the reflog again from the newest while the view is open: a read on its way is
    /// replaced (its answer dropped), since it may have been sent before a write ended.
    pub(crate) fn request_reflog(&mut self, generation: u64) {
        if let Some(repo) = self.current(generation)
            && repo.reflog.is_open()
        {
            let (params, seq) = repo.reflog.start_refresh();
            self.submit(COMMAND, params, crate::Request::Reflog(generation, seq));
        }
    }

    /// Response of `repo.reflog`.
    pub(crate) fn receive_reflog(&mut self, generation: u64, seq: u64, done: Done) {
        crate::log_failure(&done);
        if let Some(repo) = self.current(generation) {
            repo.reflog.receive(seq, done.result);
        }
    }
}

#[cfg(test)]
#[path = "reflog_tests.rs"]
mod tests;
