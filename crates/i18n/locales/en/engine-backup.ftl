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
    [0] all their commits are also on a branch, a tag or a remote branch
    [one] 1 of them holds commits found on no branch, tag or remote branch: once git's garbage collection removes them they are lost
   *[other] { $lost } of them hold commits found on no branch, tag or remote branch: once git's garbage collection removes them they are lost
}{ $kept ->
    [0] {""}
   *[other] . { $kept } kept because the operation journal names them
}
engine-backup-deleted-note = { $n ->
    [0] no backup deleted
    [one] 1 backup deleted
   *[other] { $n } backups deleted
}. The commits stay in the repository until git's own garbage collection, so for a while their ids still work (for example with `branch.create`), but that is not guaranteed
engine-backup-still-there = git reported the backups deleted, but { $refs } are still there: list the backups again
