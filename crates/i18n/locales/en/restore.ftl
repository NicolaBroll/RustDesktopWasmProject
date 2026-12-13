# Restoring a file as it is in a commit, or before it (restore.rs, view/tree_view.rs).

restore-this = Restore this version…
restore-before = Restore the version before this commit…
restore-this-hint = Writes { $path } in the working tree as it is in commit { $id } (the index does not change); asks first
restore-before-hint = Writes { $path } in the working tree as it was before commit { $id }, in its first parent (the index does not change); asks first
restore-off-deleted = This commit deleted the file: there is no version of it here (restore the version before this commit)
restore-off-added = This commit added the file: there is no version before it
restore-off-copied = This commit created the file as a copy: there is no version before it at this path
restore-off-submodule = A submodule: restore it inside the submodule
restore-label = Restore of { $path }
restore-title = Restore { $path } as it is in commit { $id }?
restore-title-before = Restore { $path } as it was before commit { $id }?
restore-body = The index does not change: stage the file to commit it. The backups are listed by “Backups…” in the File menu.
restore-button = Restore
restore-refused = Nothing written:
restore-close = Close
restore-done = { $path } restored as it is in commit { $id }, in the working tree only (stage it to commit it)
restore-done-before = { $path } restored as it was before commit { $id }, in the working tree only (stage it to commit it)
restore-status-not-reread = File restored, but the status can't be reread: { $reason }
restore-off-root = The first commit: there is no version before it
