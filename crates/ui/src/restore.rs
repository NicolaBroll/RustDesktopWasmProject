//! "Restore this version…" and "Restore the version before this commit…" (S69): one file
//! written in the working tree as it is in a commit, or as it was before it (`<id>^`), with
//! `file.restore`. Offered in the changed files of a commit, in the history of a file (S34) and
//! in the read-only view of a file of the commit's tree. Data only, no egui: tested with unit
//! tests. Contract in `impl-docs/git/discard.md`, "Restoring a file from a revision".
//!
//! As every destructive command, two steps: first `file.restore` without `confirm`, which
//! changes nothing and answers with `ConfirmRequired` (the engine's text says what will be
//! written and whether the local changes are first saved in a backup) or refuses at once with
//! `NotAllowed`/`InvalidParams`; then, only after the click in the dialog, the same command with
//! `"confirm": true`. A refusal is shown in the same dialog, with the engine's reason.

use crate::{Done, ErrorKind, Request, Tab};
use project_domain::{Change, ChangedFile, FileLogEntry, Oid, RepoPath};
use project_engine::{FileRestoreParams, FileRestoreResult};
use project_i18n::tr;
use serde_json::{Value, json};

/// The id of the Registry command.
pub const COMMAND: &str = "file.restore";

/// The actions of this area, dispatched by [`Tab::apply`](crate::Tab::apply).
#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// Restores a file: first the engine checks and asks for confirmation, in a dialog.
    Start(Target),
    /// "Restore" in the dialog: resends with `"confirm": true`.
    Confirm,
    /// Closes the dialog without writing anything.
    Cancel,
}

/// What to restore: `path` as it is in `commit`, or (`before`) as it was in its first parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub path: RepoPath,
    /// The commit the user picked, named in the texts.
    pub commit: Oid,
    pub before: bool,
    /// The commit whose version is written: `commit`, or its first parent (the id, not
    /// `<commit>^`: the parent the list showed the changes against).
    pub rev: Oid,
}

impl Target {
    /// `path` as it is in `commit`.
    pub fn at(path: RepoPath, commit: Oid) -> Self {
        Self {
            path,
            commit,
            before: false,
            rev: commit,
        }
    }

    fn params(&self, confirm: bool) -> Value {
        crate::params(FileRestoreParams {
            path: self.path.clone(),
            rev: self.rev.to_string(),
            confirm,
        })
    }

    /// "Restore of a.txt", for the bar while it runs.
    pub fn label(&self) -> String {
        tr!(
            "restore-label",
            path = self.path.to_string_lossy().into_owned()
        )
    }

    /// The title of the dialog.
    pub fn title(&self) -> String {
        let path = self.path.to_string_lossy().into_owned();
        let id = self.commit.short();
        if self.before {
            tr!("restore-title-before", path = path, id = id)
        } else {
            tr!("restore-title", path = path, id = id)
        }
    }
}

/// The mode is a submodule's.
fn submodule(mode: u32) -> bool {
    mode & 0o170000 == 0o160000
}

/// The target of "Restore this version…" for a file changed by `commit` with `change`, or why
/// it is off. `submodule`: the entry is a submodule in the commit.
pub fn this_version(
    commit: Oid,
    path: &RepoPath,
    change: Change,
    submodule: bool,
) -> Result<Target, String> {
    if change == Change::Deleted {
        return Err(tr!("restore-off-deleted"));
    }
    if submodule {
        return Err(tr!("restore-off-submodule"));
    }
    Ok(Target::at(path.clone(), commit))
}

/// The target of "Restore the version before this commit…" (`parent`: the first parent of
/// `commit`), or why it is off: a file added (or copied) by the commit has no earlier version at
/// that path; a renamed one is restored at its old path, where it was.
pub fn before_version(
    commit: Oid,
    parent: Option<Oid>,
    path: &RepoPath,
    original: Option<&RepoPath>,
    change: Change,
    submodule: bool,
) -> Result<Target, String> {
    match change {
        Change::Added => return Err(tr!("restore-off-added")),
        Change::Copied => return Err(tr!("restore-off-copied")),
        _ => {}
    }
    if submodule {
        return Err(tr!("restore-off-submodule"));
    }
    let Some(rev) = parent else {
        return Err(tr!("restore-off-root"));
    };
    let path = match (change, original) {
        (Change::Renamed, Some(original)) => original.clone(),
        _ => path.clone(),
    };
    Ok(Target {
        path,
        commit,
        before: true,
        rev,
    })
}

/// The two targets of a file in the changed files of `commit`, compared to `parent`.
pub fn of_changed(
    commit: Oid,
    parent: Option<Oid>,
    file: &ChangedFile,
) -> [Result<Target, String>; 2] {
    [
        this_version(commit, &file.path, file.change, submodule(file.new_mode)),
        before_version(
            commit,
            parent,
            &file.path,
            file.original.as_ref(),
            file.change,
            submodule(file.old_mode),
        ),
    ]
}

/// The two targets of an entry of the history of a file (S34): the file as that commit left it,
/// or as it was before it.
pub fn of_history(entry: &FileLogEntry) -> [Result<Target, String>; 2] {
    let id = entry.commit.id;
    [
        this_version(id, &entry.path, entry.status, false),
        before_version(
            id,
            entry.commit.parents.first().copied(),
            &entry.path,
            entry.old_path.as_ref(),
            entry.status,
            false,
        ),
    ]
}

/// Where a restore stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// Sent without `confirm`: the engine checks.
    Checking,
    /// The dialog is open with the engine's text.
    Confirm { reason: String },
    /// Sent with `"confirm": true`.
    Sending,
    /// The engine refused (or the write failed): the dialog shows why.
    Refused { message: String },
}

/// A restore in progress, to confirm or refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restore {
    pub target: Target,
    pub phase: Phase,
}

/// One restore at a time.
#[derive(Debug, Default)]
pub struct RestoreBox {
    current: Option<Restore>,
}

/// What came back from `file.restore`.
#[derive(Debug)]
pub enum Received {
    /// Confirmation needed: the dialog opens.
    Confirm,
    /// The file is written.
    Done(Box<FileRestoreResult>, Target),
    /// Refused or failed: the dialog shows why; `reload` if the result could not be read (the
    /// write may have happened).
    Failed { reload: bool },
}

impl RestoreBox {
    /// The restore whose dialog is open (confirmation or refusal).
    pub fn dialog(&self) -> Option<&Restore> {
        self.current
            .as_ref()
            .filter(|r| matches!(r.phase, Phase::Confirm { .. } | Phase::Refused { .. }))
    }

    /// True while the dialog is open.
    pub fn modal_open(&self) -> bool {
        self.dialog().is_some()
    }

    /// Starts a restore: the parameters of the check. `None` if one is already there.
    pub fn start(&mut self, target: Target) -> Option<Value> {
        if self.current.is_some() {
            return None;
        }
        let params = target.params(false);
        self.current = Some(Restore {
            target,
            phase: Phase::Checking,
        });
        Some(params)
    }

    /// The user confirmed: the parameters with `"confirm": true`.
    pub fn confirmed(&mut self) -> Option<Value> {
        let restore = self.current.as_mut()?;
        if !matches!(restore.phase, Phase::Confirm { .. }) {
            return None;
        }
        restore.phase = Phase::Sending;
        Some(restore.target.params(true))
    }

    /// Closes the dialog.
    pub fn cancel(&mut self) {
        if self.dialog().is_some() {
            self.current = None;
        }
    }

    /// The response of `file.restore`, in the phase it was in.
    pub fn receive(
        &mut self,
        result: Result<Value, String>,
        kind: Option<ErrorKind>,
        detail: Option<String>,
    ) -> Received {
        let Some(restore) = self.current.take() else {
            return Received::Failed { reload: true };
        };
        let refused = |this: &mut Self, message: String, reload| {
            this.current = Some(Restore {
                target: restore.target.clone(),
                phase: Phase::Refused { message },
            });
            Received::Failed { reload }
        };
        match result {
            Err(e)
                if kind == Some(ErrorKind::ConfirmRequired) && restore.phase == Phase::Checking =>
            {
                self.current = Some(Restore {
                    phase: Phase::Confirm {
                        reason: detail.unwrap_or(e),
                    },
                    target: restore.target,
                });
                Received::Confirm
            }
            Err(e) => refused(self, e, false),
            Ok(value) => match serde_json::from_value::<FileRestoreResult>(value) {
                Ok(result) => Received::Done(Box::new(result), restore.target),
                Err(e) => refused(self, crate::unexpected_result(COMMAND, e), true),
            },
        }
    }
}

/// The message for the status bar after the restore, with the warnings and the backup.
pub fn notice(result: &FileRestoreResult, target: &Target) -> String {
    let path = result.path.to_string_lossy().into_owned();
    let id = target.commit.short();
    let mut text = if target.before {
        tr!("restore-done-before", path = path, id = id)
    } else {
        tr!("restore-done", path = path, id = id)
    };
    text.push_str(&crate::messages_text(&result.warnings));
    crate::status::with_backup(text, result.backup.as_deref())
}

impl Tab {
    /// The actions of this function, dispatched by [`Tab::apply`].
    pub(crate) fn apply_restore(&mut self, action: Action) {
        let generation = self.generation;
        let writing = self.executor.writing().is_some();
        let Some(repo) = &mut self.repo else {
            return;
        };
        match action {
            Action::Start(target) => {
                if writing || repo.modal_open() {
                    return;
                }
                let label = target.label();
                if let Some(params) = repo.restore.start(target) {
                    repo.write_error = None;
                    repo.write_label = Some(label);
                    self.submit(COMMAND, params, Request::Restore(generation));
                }
            }
            Action::Confirm => {
                if writing {
                    return;
                }
                let label = repo.restore.dialog().map(|r| r.target.label());
                if let Some(params) = repo.restore.confirmed() {
                    repo.write_label = label;
                    self.submit(COMMAND, params, Request::Restore(generation));
                }
            }
            Action::Cancel => repo.restore.cancel(),
        }
    }

    /// Response of `file.restore`: the check opens the dialog, the restore brings the new
    /// status and a notice with the backup; a refusal stays in the dialog.
    pub(crate) fn receive_restore(&mut self, generation: u64, done: Done) {
        let Some(repo) = self.current(generation) else {
            return;
        };
        repo.write_label = None;
        match repo
            .restore
            .receive(done.result, done.error_kind, done.error_detail)
        {
            Received::Confirm => {}
            Received::Done(result, target) => {
                let notice = notice(&result, &target);
                let FileRestoreResult {
                    status,
                    status_error,
                    ..
                } = *result;
                match status {
                    Some(status) => {
                        repo.set_status(status);
                        self.error.clear();
                        self.follow_diff();
                    }
                    None => {
                        let reason = status_error.unwrap_or_default();
                        self.error = tr!("restore-status-not-reread", reason = reason);
                        self.submit("repo.status", json!({}), Request::Status(generation));
                    }
                }
                self.notice.set(notice);
            }
            Received::Failed { reload } => {
                if let Some(Phase::Refused { message }) =
                    repo.restore.dialog().map(|r| r.phase.clone())
                {
                    log::warn!("{}: {message}", done.command);
                }
                if reload {
                    self.load();
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
