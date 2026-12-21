engine-backup-not-a-backup = `{ $name }` is not a backup: only refs under `refs/project/backup/` with a valid name can be deleted, nothing deleted
engine-backup-refs-empty = `refs` is empty: name at least one backup
engine-backup-refs-duplicate = `{ $name }` appears twice in `refs`
engine-backup-id-hex = the id of a backup is its full id ({ $len } hexadecimal digits, as `backup.list` gives it), not `{ $value }`
engine-backup-days = `older_than_days` must be at least 1, not { $value }
engine-backup-selector = give exactly one of `refs` (the backups to delete) and `older_than_days`
engine-backup-in-journal = { $refs }: the operation journal still names them (`edit.undo`/`edit.redo` may need them), nothing deleted
engine-backup-moved = `{ $name }` changed since it was listed (it was { $expected }, now { $now }): nothing deleted. List the backups again
engine-backup-gone = `{ $name }` (was { $expected }) no longer exists: nothing deleted. List the backups again
engine-backup-delete-confirm = deletes { $n ->
    [one] 1 backup
   *[other] { $n } backups
} for good ({ $refs }); { $lost ->
    [0] all their commits (and tags) are also on a branch, a tag or a remote branch
    [one] 1 of them holds commits (or an annotated tag's message and signature) found on no branch, tag or remote branch: once git's garbage collection removes them they are lost
   *[other] { $lost } of them hold commits (or an annotated tag's message and signature) found on no branch, tag or remote branch: once git's garbage collection removes them they are lost
}{ $kept ->
    [0] {""}
   *[other] . { $kept } kept because the operation journal or the operation in progress names them
}. Only this session's journal is checked: the undo of another window or program on this repository may still need them
engine-backup-deleted-note = { $n ->
    [0] no backup deleted
    [one] 1 backup deleted
   *[other] { $n } backups deleted
}. The commits stay in the repository until git's own garbage collection, so for a while their ids still work (for example with `branch.create`), but that is not guaranteed
engine-backup-still-there = git reported the backups deleted, but { $refs } are still there: list the backups again
engine-backup-in-operation = { $refs }: the operation in progress (a rebase or a squash merge stopped on a conflict) names them, its continue records them for the undo: nothing deleted. Finish or abort it first
engine-backup-expected-with-refs = `expected` goes only with `older_than_days`: with `refs` each backup already carries its id
engine-backup-expected-required = with `older_than_days` and `"confirm": true` also give `expected`: the backups the confirmation listed (`{"{"}"ref", "id"{"}"}`, as the error without `confirm` gives them)
engine-backup-set-changed = the backups old enough are no longer the ones listed in the confirmation (now { $n }): nothing deleted. Ask again without `confirm`
engine-backup-record-unreadable = the record of an operation in progress `{ $path }` cannot be read ({ $error }): the backups it may name are unknown, so the backups are neither listed nor deleted. Finish or abort that operation (in its worktree), or remove the file if no operation is in progress there
