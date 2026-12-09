# Backups: the view in place of the graph, the panel on the right, the dialogs (backup.rs,
# view/backup_view.rs). $kind: the kind as the engine names it (amend, push-delete, ...).

backup-kind = { $kind ->
    [amend] Amend
    [undo] Undo
    [redo] Redo
    [index] Staged versions
    [discard] Discarded changes
    [clean] Deleted untracked files
    [ignore] Ignore file
    [reset] Reset
    [stash] Dropped stash
    [pull] Pull
    [push] Force push
    [push-delete] Remote ref deleted
    [prune] Pruned remote branches
    [merge] Merge
    [merge-abort] Merge aborted
    [cherry-pick] Cherry-pick
    [cherry-pick-abort] Cherry-pick aborted
    [revert] Revert
    [revert-abort] Revert aborted
    [rebase] Rebase
    [rebase-abort] Rebase aborted
    [conflict] Conflict resolved
    [detached] Detached HEAD left
    [delete] Branch deleted
    [tag-delete] Tag deleted
    [remote] Remote removed
    [worktree] Worktree removed
    [submodule] Submodule
   *[other] Other
}
backup-kind-hint = { $kind ->
    [amend] The commit replaced by an amend
    [undo] Commits that an undo left without a branch
    [redo] Commits that a redo left without a branch (or the stash a redo dropped)
    [index] Staged versions found only in the index, saved before staging or unstaging over them
    [discard] The changes dropped by “Discard”
    [clean] The untracked files deleted by “Delete”
    [ignore] The ignore file before it was changed
    [reset] The local changes dropped by a hard reset
    [stash] A stash dropped or popped
    [pull] The branch before a pull
    [push] The remote branch before a force push
    [push-delete] A branch or tag deleted on the remote
    [prune] Remote branches removed by a fetch with prune
    [merge] The branch before a merge
    [merge-abort] Index and working tree before a merge was aborted
    [cherry-pick] The branch before a cherry-pick
    [cherry-pick-abort] Index and working tree before a cherry-pick was aborted
    [revert] The branch before a revert
    [revert-abort] Index and working tree before a revert was aborted
    [rebase] The branch before a rebase
    [rebase-abort] Index and working tree before a rebase was aborted
    [conflict] A file before its conflict was resolved
    [detached] Commits of a detached HEAD left by a checkout
    [delete] A deleted branch
    [tag-delete] A deleted tag
    [remote] The remote branches of a removed remote
    [worktree] The detached HEAD of a removed worktree
    [submodule] The HEAD of a submodule before an update
   *[other] A ref under refs/project/backup/ that the app did not write
}
backup-date-unknown = Date unknown
backup-date-utc = { $date } (UTC)
backup-held-elsewhere = Its commit is also on a branch, a tag or a remote branch.
backup-held-elsewhere-hint = Deleting the backup loses nothing: the commit stays on that branch, tag or remote branch
backup-only-here = Only this backup keeps its commit.
backup-only-here-hint = No branch, tag or remote branch has this commit: once the backup is deleted, git's garbage collection removes it for good
backup-in-journal = Undo or Redo may still need it: it cannot be deleted for now.
backup-in-journal-hint = An operation of the journal names this backup: “Undo” or “Redo” would use it. It can be deleted once that operation is no longer in the journal (for example after the app is restarted)
backup-stash-like-hint = Shaped like a stash: it can be applied to the working tree
backup-apply-name = Backup { $id }
backup-deleted-none = No backup is older than { $days } days
backup-deleted-kept = { $n ->
    [one] ; 1 kept because Undo, Redo or the operation in progress may need it
   *[other] ; { $n } kept because Undo, Redo or the operation in progress may need them
}
backup-delete-check-label = Checking before deleting backups
backup-delete-label = Deleting backups
backup-delete-none = Select the backups to delete
backup-delete-in-journal = { $n ->
    [one] 1 of the selected backups is still named by the journal (Undo or Redo may need it): it cannot be deleted for now
   *[other] { $n } of the selected backups are still named by the journal (Undo or Redo may need them): they cannot be deleted for now
}
backup-intro = Copies the app saved before an operation that could lose work. Select one to see what it holds; Ctrl+click selects more.
backup-list-error = The backups could not be read: { $error }
backup-loading = Reading the backups…
backup-none = No backups: the app has not needed to save any in this repository.
backup-close = Close
backup-close-hint = Back to the graph (Esc)
backup-title = Backups
backup-count = { $n ->
    [one] 1 backup
   *[other] { $n } backups
}
backup-delete-old = Delete those older than { $days } days… ({ $n })
backup-delete-old-hint = Deletes every backup saved more than { $days } days ago, after a confirmation that says what is lost
backup-delete-old-hint-kept = Deletes every backup saved more than { $days } days ago, after a confirmation that says what is lost; { $kept } kept because Undo, Redo or the operation in progress may need them
backup-delete-old-none = No backup is older than { $days } days
backup-refresh = Refresh
backup-refresh-hint = Read the backups again
backup-no-subject = (no subject)
backup-badge-held = on a branch
backup-badge-journal = Undo may need it
backup-badge-stash-like = can be applied
backup-pick = Select a backup to see what it holds
backup-field-ref = Ref
backup-field-id = Commit
backup-field-saved = Saved
backup-commit-loading = Reading the commit…
backup-commit-error = The commit of the backup could not be read: { $error }
backup-retry = Retry
backup-new-branch = Create a branch here…
backup-new-branch-hint = A new branch at { $id }: what the backup holds is kept by a branch
backup-apply = Apply to the working tree…
backup-apply-hint = Puts the changes saved in this backup back in the files, as applying a stash; the backup stays
backup-delete = Delete…
backup-delete-selected = Delete { $n } backups…
backup-delete-hint = Deletes the selected backups, after a confirmation that says what is lost
backup-apply-title = Apply this backup to the working tree?
backup-apply-body = The changes saved in the backup “{ $kind }” of { $date } ({ $id }) are put back in the files, as when a stash is applied. The backup stays in the list.
backup-apply-note = git refuses if local changes or untracked files are in the way; conflicts are left in the files to resolve. “Undo” does not revert it.
backup-apply-restore-index = Also restore the staged changes
backup-apply-restore-index-hint = What was staged when the backup was saved is staged again (git stash apply --index)
backup-apply-button = Apply
backup-delete-title = { $n ->
    [one] Delete this backup for good?
   *[other] Delete { $n } backups for good?
}
backup-delete-old-title = Delete the backups older than { $days } days?
backup-delete-what-happens = What happens:
backup-delete-forever = “Undo” does not bring a deleted backup back. Its commits stay in the repository only until git's own garbage collection: copy an id first if you may need it.
backup-delete-confirm = Delete
backup-delete-refused-title = Nothing deleted
backup-delete-refused-note = The list is read again.
backup-dialog-close = Close
backup-in-operation = The operation in progress (a rebase or a squash merge stopped on a conflict) still needs it: it cannot be deleted for now.
backup-in-operation-hint = The rebase or squash merge in progress names this backup: its “Continue” records it for “Undo”, and if the result is not as expected it is the way back. It can be deleted once the operation is finished or aborted
backup-badge-operation = in progress
backup-delete-in-operation = { $n ->
    [one] 1 of the selected backups belongs to the operation in progress (rebase or squash merge): it cannot be deleted until that is finished or aborted
   *[other] { $n } of the selected backups belong to the operation in progress (rebase or squash merge): they cannot be deleted until that is finished or aborted
}
backup-delete-no-list = The check did not say which backups it would delete: nothing deleted. Try again
