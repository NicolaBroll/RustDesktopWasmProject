//! The backups the app saved before an operation that could lose work (S68): File →
//! "Backups…" shows `refs/project/backup/*` in place of the graph (`backup.list`), the selected
//! one on the right as a commit (its details and files, a file's diff in the center), and the
//! ways back: "Create a branch here…" (the branch dialog at the backup's id), "Apply to the
//! working tree…" for the stash-like ones (`stash.apply {"rev"}`, through the stash code), and
//! the cleanup, "Delete…" (`backup.delete {"refs"}`, every selected backup with the id seen)
//! and "Delete those older than 30 days…" (`backup.delete {"older_than_days": 30}`). Data only,
//! no egui: tested with unit tests. Contract in `impl-docs/git/backup.md`.
//!
//! - **Deleting** is in two steps as every destructive command: first without `confirm` (the
//!   engine always answers with `ConfirmRequired` and says how many backups go, which hold
//!   commits found nowhere else and how many are kept for the journal or the operation in
//!   progress), then, only after the click in the red dialog, `"confirm": true`. By age the
//!   engine chooses the backups: its `ConfirmRequired` gives them (`expected`, a JSON list of
//!   `{"ref", "id"}`) and the confirmed call sends that list back, so only the backups the
//!   dialog listed are deleted (a different set now: refused). A refusal (a backup moved or gone
//!   since it was listed, one the journal or the operation in progress names, a set changed) is
//!   shown in the dialog and the list is read again.
//! - **The list** is read when the view opens, with "Refresh", after every write while the view
//!   is open (undo, a branch created, an apply...: `in_journal` and `held_elsewhere` change) and
//!   taken from the result of `backup.delete`.

use crate::stash::Op;
use crate::{Done, ErrorKind, Request, Tab, format};
use project_domain::Signature;
use project_engine::{BackupDeleteParams, BackupDeleteResult, BackupInfo, BackupRef, StashEntry};
use project_i18n::tr;
use serde_json::{Value, json};

/// The id of the command that lists the backups.
pub const LIST: &str = "backup.list";
/// The id of the command that deletes them.
pub const DELETE: &str = "backup.delete";
/// "Delete those older than 30 days…".
pub const OLD_DAYS: u64 = 30;

/// The actions of this area, dispatched by [`Tab::apply`](crate::Tab::apply).
#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// File → "Backups…": the view opens in place of the graph and the list is read.
    Open,
    /// Back to the graph.
    Close,
    /// Reads the list again.
    Refresh,
    /// A click on the backup with this ref name; `add` (Ctrl/Cmd+click): added to the
    /// selection, or taken out of it.
    Select { name: String, add: bool },
    /// "Create a branch here…": the new-branch dialog at the id of the backup shown.
    NewBranch,
    /// "Apply to the working tree…": the dialog that says what happens.
    Apply,
    /// "Apply" in that dialog: `stash.apply {"rev"}`.
    ConfirmApply,
    /// "Delete…" of the selected backups: the engine checks first.
    Delete,
    /// "Delete those older than 30 days…": the engine checks first.
    DeleteOld,
    /// "Delete" in the red dialog: resends with `"confirm": true`.
    ConfirmDelete,
    /// Closes the open dialog without sending anything.
    CloseDialog,
}

/// What a deletion removes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// These backups, each with the id seen in the list.
    Refs(Vec<BackupRef>),
    /// The backups older than [`OLD_DAYS`] days: the engine chooses them; once it has answered
    /// the check, the ones it listed (sent back as `expected` with `confirm`).
    Old(Option<Vec<BackupRef>>),
}

/// Where a deletion stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// Sent without `confirm`: the engine checks.
    Checking,
    /// The red dialog is open with the engine's text (what is lost).
    Confirm(String),
    /// Sent with `"confirm": true`.
    Sending,
    /// Refused or failed: the dialog shows why, with only "Close".
    Refused(String),
}

/// The dialog of the view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    /// "Apply to the working tree…" of this backup.
    Apply(BackupInfo),
    /// A deletion.
    Delete { target: Target, phase: Phase },
}

/// What came back from `backup.delete`.
#[derive(Debug)]
pub enum Deleted {
    /// The confirmation or the refusal is in the dialog.
    Shown,
    /// Done (maybe nothing old enough): the notice to show.
    Done(Box<BackupDeleteResult>),
    /// Refused or failed: the dialog says why; the list must be read again.
    Refused,
}

/// The backups view: the list, the selection, the dialog.
#[derive(Debug, Default)]
pub struct BackupBox {
    /// The view is shown in place of the graph.
    open: bool,
    /// `None` until the first answer.
    list: Option<Vec<BackupInfo>>,
    list_error: Option<String>,
    /// A `backup.list` was sent and has not answered yet.
    loading: bool,
    /// The selected backups (ref names) in the order they were clicked: the last one is shown
    /// on the right.
    selected: Vec<String>,
    dialog: Option<Dialog>,
}

impl BackupBox {
    /// True if the view is shown.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Shows the view.
    pub fn open(&mut self) {
        self.open = true;
    }

    /// Hides the view (the list stays for the next time, the dialog goes).
    pub fn close(&mut self) {
        self.open = false;
        if !self.busy() {
            self.dialog = None;
        }
    }

    /// The backups, once read.
    pub fn list(&self) -> Option<&[BackupInfo]> {
        self.list.as_deref()
    }

    /// Why the list could not be read.
    pub fn list_error(&self) -> Option<&str> {
        self.list_error.as_deref()
    }

    /// True if a `backup.list` is on its way.
    pub fn loading(&self) -> bool {
        self.loading
    }

    /// Marks `backup.list` as sent.
    pub fn list_sent(&mut self) {
        self.loading = true;
    }

    /// The answer of `backup.list`. A failure keeps the last list (with the error).
    pub fn receive_list(&mut self, result: Result<Value, String>) {
        self.loading = false;
        let decoded =
            result.and_then(|value| crate::decode::<project_engine::BackupListResult>(LIST, value));
        match decoded {
            Ok(result) => self.set_list(result.backups),
            Err(e) => self.list_error = Some(e),
        }
    }

    /// A new list: the selection keeps the backups still there.
    fn set_list(&mut self, list: Vec<BackupInfo>) {
        self.selected
            .retain(|name| list.iter().any(|b| b.name == *name));
        self.list = Some(list);
        self.list_error = None;
    }

    /// The list as read, to change in tests (a backup "moved" since it was listed).
    #[cfg(test)]
    pub fn list_mut(&mut self) -> Option<&mut Vec<BackupInfo>> {
        self.list.as_mut()
    }

    /// A click on backup `name`; `add`: Ctrl/Cmd+click, it is added or taken out.
    pub fn select(&mut self, name: String, add: bool) {
        if add {
            if let Some(i) = self.selected.iter().position(|n| *n == name) {
                self.selected.remove(i);
            } else {
                self.selected.push(name);
            }
        } else {
            self.selected = vec![name];
        }
    }

    /// True if backup `name` is selected.
    pub fn is_selected(&self, name: &str) -> bool {
        self.selected.iter().any(|n| n == name)
    }

    /// The selected backups, in the order of the list.
    pub fn selection(&self) -> Vec<&BackupInfo> {
        self.list
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|b| self.is_selected(&b.name))
            .collect()
    }

    /// The backup shown on the right: the last one clicked of the selection.
    pub fn shown(&self) -> Option<&BackupInfo> {
        let list = self.list.as_deref()?;
        self.selected
            .iter()
            .rev()
            .find_map(|name| list.iter().find(|b| b.name == *name))
    }

    /// The backups older than [`OLD_DAYS`] days at `now` (Unix seconds): how many the
    /// engine would delete and how many it would keep for the journal or the operation in
    /// progress.
    pub fn old(&self, now: i64) -> (usize, usize) {
        let cutoff = now.saturating_sub(i64::try_from(OLD_DAYS * 86_400).unwrap_or(i64::MAX));
        let old = self
            .list
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|b| b.created < cutoff);
        old.fold((0, 0), |(gone, kept), b| {
            if b.in_journal || b.in_operation {
                (gone, kept + 1)
            } else {
                (gone + 1, kept)
            }
        })
    }

    /// Why "Delete…" is off for the selection, if it is.
    pub fn delete_blocked(&self) -> Option<String> {
        let selection = self.selection();
        if selection.is_empty() {
            return Some(tr!("backup-delete-none"));
        }
        let running = selection.iter().filter(|b| b.in_operation).count();
        if running > 0 {
            return Some(tr!("backup-delete-in-operation", n = running));
        }
        let named = selection.iter().filter(|b| b.in_journal).count();
        (named > 0).then(|| tr!("backup-delete-in-journal", n = named))
    }

    /// The dialog to draw, if any (not while a command is on its way).
    pub fn dialog(&self) -> Option<&Dialog> {
        self.dialog.as_ref().filter(|d| {
            !matches!(
                d,
                Dialog::Delete {
                    phase: Phase::Checking | Phase::Sending,
                    ..
                }
            )
        })
    }

    /// True if a dialog is open or a deletion is on its way.
    pub fn modal_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// A deletion is on its way.
    fn busy(&self) -> bool {
        matches!(
            self.dialog,
            Some(Dialog::Delete {
                phase: Phase::Checking | Phase::Sending,
                ..
            })
        )
    }

    /// "Apply to the working tree…": the dialog for the backup shown, if it is stash-like.
    pub fn open_apply(&mut self) -> bool {
        if self.dialog.is_some() {
            return false;
        }
        let Some(info) = self.shown().filter(|b| b.stash_like).cloned() else {
            return false;
        };
        self.dialog = Some(Dialog::Apply(info));
        true
    }

    /// "Apply" in its dialog: the backup to apply; the dialog closes.
    pub fn take_apply(&mut self) -> Option<BackupInfo> {
        match self.dialog.take() {
            Some(Dialog::Apply(info)) => Some(info),
            other => {
                self.dialog = other;
                None
            }
        }
    }

    /// "Delete…": the parameters of the check (without `confirm`) for the selection.
    pub fn start_delete(&mut self) -> Option<Value> {
        if self.dialog.is_some() || self.delete_blocked().is_some() {
            return None;
        }
        let refs: Vec<BackupRef> = self
            .selection()
            .into_iter()
            .map(|b| BackupRef {
                name: b.name.clone(),
                id: b.id.to_string(),
            })
            .collect();
        let target = Target::Refs(refs);
        let params = delete_params(&target, false);
        self.dialog = Some(Dialog::Delete {
            target,
            phase: Phase::Checking,
        });
        Some(params)
    }

    /// "Delete those older than 30 days…": the parameters of the check.
    pub fn start_delete_old(&mut self) -> Option<Value> {
        if self.dialog.is_some() {
            return None;
        }
        let target = Target::Old(None);
        let params = delete_params(&target, false);
        self.dialog = Some(Dialog::Delete {
            target,
            phase: Phase::Checking,
        });
        Some(params)
    }

    /// The user confirmed: the parameters with `"confirm": true`.
    pub fn confirm_delete(&mut self) -> Option<Value> {
        let Some(Dialog::Delete { target, phase }) = &mut self.dialog else {
            return None;
        };
        if !matches!(phase, Phase::Confirm(_)) {
            return None;
        }
        *phase = Phase::Sending;
        Some(delete_params(target, true))
    }

    /// Closes the dialog without sending anything; not while a command is on its way.
    pub fn close_dialog(&mut self) {
        if !self.busy() {
            self.dialog = None;
        }
    }

    /// The answer of `backup.delete`, in the phase it was sent in; `expected`: the
    /// `expected` of a `ConfirmRequired` (by age, the backups the engine chose).
    pub fn receive_delete(
        &mut self,
        result: Result<Value, String>,
        kind: Option<ErrorKind>,
        detail: Option<String>,
        expected: Option<String>,
    ) -> Deleted {
        let Some(Dialog::Delete { target, phase }) = self.dialog.take() else {
            return Deleted::Refused;
        };
        let checking = phase == Phase::Checking;
        let error = match result {
            Err(e) if kind == Some(ErrorKind::ConfirmRequired) && checking => {
                let reason = detail.filter(|d| !d.trim().is_empty()).unwrap_or(e);
                // By age: the confirmation is valid only for the backups the engine listed.
                let target = match target {
                    Target::Old(_) => {
                        match expected.and_then(|e| serde_json::from_str::<Vec<BackupRef>>(&e).ok())
                        {
                            Some(list) => Target::Old(Some(list)),
                            None => {
                                self.dialog = Some(Dialog::Delete {
                                    target: Target::Old(None),
                                    phase: Phase::Refused(tr!("backup-delete-no-list")),
                                });
                                return Deleted::Refused;
                            }
                        }
                    }
                    refs => refs,
                };
                self.dialog = Some(Dialog::Delete {
                    target,
                    phase: Phase::Confirm(reason),
                });
                return Deleted::Shown;
            }
            Err(e) => with_detail(e, detail),
            Ok(value) => match crate::decode::<BackupDeleteResult>(DELETE, value) {
                Ok(result) => {
                    match result.backups.clone() {
                        Some(list) => self.set_list(list),
                        None => self.list_error.clone_from(&result.backups_error),
                    }
                    return Deleted::Done(Box::new(result));
                }
                Err(e) => e,
            },
        };
        self.dialog = Some(Dialog::Delete {
            target,
            phase: Phase::Refused(error),
        });
        Deleted::Refused
    }
}

/// The parameters of `backup.delete`.
fn delete_params(target: &Target, confirm: bool) -> Value {
    let (refs, older_than_days, expected) = match target {
        Target::Refs(refs) => (Some(refs.clone()), None, None),
        // The check (without `confirm`) never sends a list: the engine chooses it.
        Target::Old(list) => (None, Some(OLD_DAYS), list.clone().filter(|_| confirm)),
    };
    crate::params(BackupDeleteParams {
        refs,
        older_than_days,
        expected,
        confirm,
    })
}

/// `error` followed by git's text, if it adds something.
fn with_detail(error: String, detail: Option<String>) -> String {
    match detail {
        Some(d) if !d.trim().is_empty() && !error.contains(d.trim()) => {
            format!("{error}: {}", d.trim())
        }
        _ => error,
    }
}

/// The name of a kind of backup, e.g. "Amend" or "Discarded changes".
pub fn kind_label(info: &BackupInfo) -> String {
    tr!("backup-kind", kind = info.kind.as_str())
}

/// What saved a backup of that kind, e.g. "Saved by Discard before the changes were dropped".
pub fn kind_hint(info: &BackupInfo) -> String {
    tr!("backup-kind-hint", kind = info.kind.as_str())
}

/// When the backup was saved: the date and time (UTC), or "unknown" without a time.
pub fn date(info: &BackupInfo) -> String {
    if info.created <= 0 {
        return tr!("backup-date-unknown");
    }
    tr!(
        "backup-date-utc",
        date = format::date_time(&Signature {
            name: String::new(),
            email: String::new(),
            time: info.created,
            offset_min: 0,
        })
    )
}

/// The date as the commit list shows it: relative with `now`, otherwise [`date`].
pub fn list_date(info: &BackupInfo, now: Option<i64>) -> String {
    match now {
        Some(now) if info.created > 0 => format::ago(now.saturating_sub(info.created)),
        _ => date(info),
    }
}

/// The tooltip of a row: the ref, what saved it, the date, and the two states.
pub fn tooltip(info: &BackupInfo) -> String {
    let mut lines = vec![info.name.clone(), kind_hint(info), date(info)];
    lines.push(if info.held_elsewhere {
        tr!("backup-held-elsewhere-hint")
    } else {
        tr!("backup-only-here-hint")
    });
    if info.in_journal {
        lines.push(tr!("backup-in-journal-hint"));
    }
    if info.in_operation {
        lines.push(tr!("backup-in-operation-hint"));
    }
    if info.stash_like {
        lines.push(tr!("backup-stash-like-hint"));
    }
    lines.join("\n")
}

/// The backup as a stash for the stash code (`stash.apply {"rev"}`): its messages name it
/// "backup `<id>`".
fn as_stash(info: &BackupInfo) -> StashEntry {
    StashEntry {
        index: 0,
        name: tr!("backup-apply-name", id = info.id.short()),
        id: info.id,
        base: info.id,
        message: info.subject.clone(),
        branch: None,
        time: info.created,
        untracked: false,
    }
}

/// The notice after `backup.delete`.
pub fn deleted_notice(result: &BackupDeleteResult) -> String {
    let mut text = if result.deleted.is_empty() {
        tr!("backup-deleted-none", days = OLD_DAYS)
    } else {
        result.note.text()
    };
    if !result.kept.is_empty() {
        text.push_str(&tr!("backup-deleted-kept", n = result.kept.len()));
    }
    text
}

impl Tab {
    /// The actions of this function, dispatched by [`Tab::apply`].
    pub(crate) fn apply_backup(&mut self, action: Action) {
        let generation = self.generation;
        let writing = self.executor.writing().is_some();
        let Some(repo) = &mut self.repo else {
            return;
        };
        match action {
            Action::Open => {
                // In place of the graph: what was in front of it goes.
                repo.conflict.close();
                repo.file.close();
                repo.diff.close();
                repo.compare.close();
                repo.stash.select(None);
                repo.worktree_selected = false;
                repo.reflog.close();
                repo.backups.open();
                self.request_backups(generation);
            }
            Action::Close => {
                repo.backups.close();
                repo.diff.close();
            }
            Action::Refresh => self.request_backups(generation),
            Action::Select { name, add } => repo.backups.select(name, add),
            Action::NewBranch => {
                let Some(info) = repo.backups.shown() else {
                    return;
                };
                let start = crate::branch::Start {
                    target: info.id,
                    label: tr!("branch-start-commit", id = info.id.short()),
                    remote: None,
                    detail: Some(if info.subject.is_empty() {
                        kind_label(info)
                    } else {
                        info.subject.clone()
                    }),
                };
                let name = format!("recovered-{}", info.id.short());
                self.apply_branch(crate::branch::Action::NewBranch(start, name));
            }
            Action::Apply => {
                if !writing && !repo.modal_open() {
                    repo.backups.open_apply();
                }
            }
            Action::ConfirmApply => {
                if writing {
                    return;
                }
                let Some(info) = repo.backups.take_apply() else {
                    return;
                };
                if let Some((params, label)) = repo.stash.start_apply_rev(as_stash(&info)) {
                    repo.write_error = None;
                    repo.write_label = Some(label);
                    let op = Op::Apply;
                    self.submit(op.command(), params, Request::Stash(generation, op));
                }
            }
            Action::Delete | Action::DeleteOld => {
                if writing || repo.modal_open() {
                    return;
                }
                let params = if matches!(action, Action::Delete) {
                    repo.backups.start_delete()
                } else {
                    repo.backups.start_delete_old()
                };
                if let Some(params) = params {
                    repo.write_error = None;
                    repo.write_label = Some(tr!("backup-delete-check-label"));
                    self.submit(DELETE, params, Request::Backup(generation));
                }
            }
            Action::ConfirmDelete => {
                if writing {
                    return;
                }
                if let Some(params) = repo.backups.confirm_delete() {
                    repo.write_label = Some(tr!("backup-delete-label"));
                    self.submit(DELETE, params, Request::Backup(generation));
                }
            }
            Action::CloseDialog => repo.backups.close_dialog(),
        }
    }

    /// Asks for `backup.list` while the view is open, unless one is on its way.
    pub(crate) fn request_backups(&mut self, generation: u64) {
        if let Some(repo) = self.current(generation)
            && repo.backups.is_open()
            && !repo.backups.loading()
        {
            repo.backups.list_sent();
            self.submit(LIST, json!({}), Request::Backups(generation));
        }
    }

    /// Response of `backup.delete`.
    pub(crate) fn receive_backup(&mut self, generation: u64, done: Done) {
        let Some(repo) = self.current(generation) else {
            return;
        };
        repo.write_label = None;
        match repo.backups.receive_delete(
            done.result,
            done.error_kind,
            done.error_detail,
            done.confirm_expected,
        ) {
            Deleted::Shown => {
                self.error.clear();
                self.notice.clear();
            }
            Deleted::Done(result) => {
                log::info!("{DELETE}: {} deleted", result.deleted.len());
                self.notice.set(deleted_notice(&result));
                self.error = result.backups_error.clone().unwrap_or_default();
            }
            Deleted::Refused => {
                log::warn!("{DELETE}: refused");
                self.request_backups(generation);
            }
        }
    }
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
