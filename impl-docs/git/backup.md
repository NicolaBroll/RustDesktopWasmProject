# Backups: list, recover and clean up

Part of [ARCHITECTURE-git.md](../ARCHITECTURE-git.md): principles (§1), rules for every call to
git (§5), slow commands (§6) and the journal and backups (§7) are there; here are the command
contract, the `CliBackend` and undo and backup of this function (S68). "§n" always refers to the
main document.

Every command that could lose data saves first a ref `refs/project/backup/<kind>-...`. Those refs
only grow: `backup.list` shows them, recovering uses the existing commands, `backup.delete`
removes them.

## Commands

### `backup.list`

Parameters: `{}`.

Read-only; reads the session journal (`needs_session`: not run on a reader, §6). Result:
`{"backups": [{"ref", "id", "kind", "created", "subject", "held_elsewhere", "in_journal",
"in_operation", "stash_like"}]}`, newest first (`created` descending, then `ref`). Symbolic refs under the
namespace are left out (the app never writes one).

- `ref`: the full name; `id`: the object it points to (a commit; for `tag-delete` of an
  annotated tag, the tag object).
- `kind`: from the name, `<kind>-<digits>...` (the digit after the kind tells `push-1` from
  `push-delete-1`); a name of another shape is `other`. The kinds and who writes them:

  | `kind` | written by |
  | --- | --- |
  | `amend` | `commit.create` with `amend` (the rewritten commit) |
  | `undo`, `redo` | `edit.undo` / `edit.redo` (commits no ref would hold), the rollback of `worktree.add` and `remote.rename` (`undo`), the redo of `stash.push` (`redo`, the dropped stash) |
  | `index` | `index.stage` / `index.unstage` (also by lines), `branch.reset` mixed: staged versions found only in the index |
  | `discard` | `worktree.discard` (`git stash create` commit, or a commit with the raw bytes on top of it), `worktree.discard_lines` |
  | `clean`, `ignore` | `worktree.clean`, `worktree.ignore` |
  | `reset` | `branch.reset` hard with local changes (as `discard`) |
  | `stash` | `stash.drop`, `stash.pop` |
  | `pull`, `merge`, `cherry-pick`, `revert`, `rebase` | the branch before `remote.pull`, `merge.start`, `commit.cherry_pick`, `commit.revert`, `rebase.start` |
  | `merge-abort`, `cherry-pick-abort`, `revert-abort`, `rebase-abort` | index and worktree before the abort |
  | `conflict` | `conflict.resolve` (the worktree file) |
  | `detached` | `branch.checkout`, `commit.checkout` leaving commits of a detached HEAD |
  | `delete`, `tag-delete` | `branch.delete`, `tag.delete` |
  | `push`, `push-delete`, `prune`, `remote` | `remote.push` with force, `remote.delete_branch` / `remote.delete_tag`, `remote.fetch` with prune, `remote.remove` |
  | `worktree` | `worktree.remove` (detached HEAD of the removed worktree) |
  | `submodule` | `submodule.update` (in the submodule's own repository, so not in this list) |

- `created`: Unix seconds, from the name (`<kind>-<seconds>-<9 digits>[-<n>]`, the
  `CliBackend` names), otherwise the date of the commit (or tag). The `MemoryBackend` names
  (`<kind>-<n>`) have no time: commit date, 0 for the backups it keeps without a commit.
- `subject`: the subject of the commit (or tag).
- `held_elsewhere`: the commit is reachable from a local branch, a tag or a remote-tracking
  branch, so deleting the backup does not make it unreachable. A stash, another backup, HEAD
  and the parent of an index backup do not count (§7: volatile). A remote-tracking branch is
  volatile too (a fetch moves it) but counts here: it is what the user sees as "already on a
  branch" in the graph. A **tag object** (`tag-delete` of an annotated tag) is held only by a tag
  that points to that same tag object: its message and signature are not in the commit, so the
  backup of an annotated tag whose commit is on a branch is still "only here" and counts among
  those lost in the confirmation.
- `in_journal`: an entry of the session journal (done or undone) names the ref anywhere
  (`backup`, `undo_backups`, the worktree, stash, clean, lines, ignore, remote records, the
  arguments of the description): `edit.undo`/`edit.redo` may still need it. Only **this
  session's** journal: the journal is in memory, per session, so a backup the undo of another
  window of the app (or of another MCP/CLI session) still needs is `in_journal: false` here and
  can be deleted from here; the confirmation says so.
- `in_operation`: an operation in progress in **any worktree** of the repository names it
  (`GitRead::operation_backups`; `refs/project/backup/` is shared by all worktrees, so a
  rebase stopped in a linked worktree protects its backup from a session on the main one and
  vice versa): the `backup` of the
  `RebaseRecord` (`rebase-merge/project-rebase.json`: `rebase.start`, and `remote.pull` with
  rebase) and of the `SquashRecord` (`project-squash.json`: `merge.start` with `squash`) of an
  operation the app started that stopped on a conflict, a hook or a signature. The journal names
  that backup only once `rebase.continue`/`merge.continue` conclude, and
  `engine-rebase-unexpected-result` sends the user to it. These are the only operation records
  with a backup: a stopped cherry-pick, revert, ordinary merge or pull with merge keeps no
  record, and their backup is the branch before, which does not move while they are stopped.
  `CliBackend`: the records are read as files in the common git dir (main worktree) and in every
  `<common>/worktrees/<id>/` (linked ones), not validated against the operation (a stale squash
  record still counts: it only keeps a backup). A record that exists but cannot be read or parsed
  makes `backup.list` and `backup.delete` fail with `NotAllowed` `engine-backup-record-unreadable`
  naming the file: the backups it may name are unknown, so nothing is listed as deletable nor
  deleted until the operation is finished or aborted (or the file removed). `MemoryBackend`: its
  linked worktrees have no operation state, so only the repo's own operation counts.
- `stash_like`: the commit has the shape `git stash create` gives (see `stash.apply {"rev"}`):
  the UI offers "Apply to the working tree…" for it. In practice: `stash`, the `redo` of a stash
  push, `discard` and `reset` without raw bytes. A `discard`/`reset` with raw bytes (files whose
  bytes git would not recreate, e.g. with `core.autocrlf`) is a commit on top of the stash-like
  one: not stash-like; its first parent is.

### `backup.delete`

Parameters: `{"refs": [{"ref": string, "id": full oid}] | "older_than_days": number (>= 1),
"confirm": true}`.

Writes (`writes`); does **not** go into the journal (see "Undo"). Exactly one of `refs` and
`older_than_days` (otherwise `InvalidParams`). It is the one command that removes a backup instead
of saving one:

- **Only backups.** Every name must be a full ref under `refs/project/backup/` that git accepts
  (`valid_ref_name`: no `..`, empty or `.` components, `.lock`, spaces, `@{`...): `refs/heads/x`,
  `refs/project/backup/../heads/x`, a short name → `NotAllowed`, nothing deleted. Checked by the
  command and again by the backend. A name must also be in the list now (not symbolic).
- **The id seen.** Each `refs` entry carries the id read in `backup.list` (`{"ref", "id"}`, the
  same fields as the list, so the UI passes them back as they are). A backup whose id is now
  different → `NotAllowed` "changed since it was listed", missing → "no longer exists", nothing
  deleted. That id is also the old value of the transaction (below), so a ref moved between the
  command's check and git is refused by git under the ref's lock. With `older_than_days` the
  command lists the backups itself and passes the ids it read.
- **Journal and operation.** A backup named by the journal (`in_journal`) or by the operation in
  progress (`in_operation`) is refused with `refs` (`NotAllowed`, `engine-backup-in-journal` /
  `engine-backup-in-operation`, nothing deleted); `older_than_days` skips it and lists it in
  `kept`.
- **Age.** `older_than_days`: the backups with `created` strictly before now − days × 86400.
- **The set seen, by age.** With `older_than_days` the command chooses the backups, so the
  confirmed call could choose others than the confirmation showed (a backup aged past the
  limit, one the journal released, another process). So the `ConfirmRequired` without `confirm`
  carries the chosen set in its `expected` (a JSON list `[{"ref", "id"}]`; the error's text,
  what MCP and the CLI show, ends with `"expected": [...]`, key
  `engine-confirm-required-expected`), and `"confirm": true` with `older_than_days` **requires**
  `"expected"` (missing → `InvalidParams` `engine-backup-expected-required`, as `stash.drop`
  requires its `expected`). If the set chosen now (names and ids, in any order) is not exactly
  `expected` → `NotAllowed` `engine-backup-set-changed`, nothing deleted: ask again. `expected`
  with `refs` → `InvalidParams` (each ref already carries its id). The UI keeps the list from the
  check (`Done::confirm_expected`) and sends it back with the click.
- **`confirm` always.** Without it, `ConfirmRequired` with how many backups would go, their names,
  kinds and subjects, how many hold commits (or tag objects) found on no branch, tag or remote
  branch (those are lost once git's gc runs; a commit held only by other backups being deleted
  counts as lost, since `held_elsewhere` ignores backups), how many are kept for the journal or
  the operation in progress, and that only this session's journal is checked. With
  `older_than_days` and nothing old enough the result comes back at once, empty, with or without
  `confirm`: nothing would be lost and nothing is written.
- **All or nothing.** One transaction for all the refs (see "CliBackend").

Result: `{"deleted": [{"ref", "id"}], "kept": [{"ref", "id"}], "note", "backups": [...] | null,
"backups_error"?}`. `deleted`: every deleted ref with its id; `note`: a message saying that the
commits stay in the repository until git's own gc, so the ids still work for a while (e.g.
`branch.create` at the id), without promising it; `backups`: the list re-read (as
`backup.list`).

### Recovering

No command of its own:

- `branch.create {"name", "start": id}` at the backup's id; `commit.checkout {"rev": id}`;
  `diff.range` / `diff.commit` / `commit.show` to look at it.
- `stash.apply {"rev": id}` for the `stash_like` ones (see [stash.md](stash.md)): the same checks as
  a stash of the list (never over local changes, untracked or ignored files in the way; conflicts
  left in the files), the backup stays. `rev` is the full id, only for `stash.apply` (not
  `stash.pop`, which would drop from the list), not with `index` (other than 0) or `expected`
  (`InvalidParams`). The backend refuses (`NotAllowed`, nothing changes) anything not shaped like
  a stash: not a commit (a tag object, a missing id), parents other than HEAD + index commit
  (+ untracked files), or subjects other than git's `index on ...` / `untracked files on ...`
  (a no-ff merge of a one-commit branch has the parents of a stash, not the subjects). The
  result's `stash` describes the backup commit: `index` 0, `name` the short id, `base` its first
  parent.

## CliBackend

**List**: `git for-each-ref --format=%(refname)%00%(objectname)%00%(objecttype)%00%(symref)%00%(*objectname)%00%(*objecttype)%00%(creatordate:unix)%00%(parent)%00%(subject)
refs/project/backup/` (one call; symbolic refs skipped). Held elsewhere: `git
--no-replace-objects rev-list --not --branches --tags --remotes --not --end-of-options <ids>`
prints the commits **not** reachable from them, so an id missing from the output is held (tag
objects are checked apart, below; ids in groups of 400 so the command line stays
short on Windows). Stash shape: for the commits with two or three parents, `rev-list --no-walk
--format=%H%x00%P%x00%s --end-of-options <second and third parents>` (the `commit <id>` header
lines are skipped: `--no-commit-header` is git 2.33). `--no-replace-objects`: the real history,
the one gc sees. Tag objects: `for-each-ref --format=%(objectname) refs/tags/` (only if a
backup is a tag object): held if a tag points to it. A ref name that is not valid UTF-8 (git
accepts any byte >= 0x80) is left out of the list: it could not be named back to
`backup.delete` (names are JSON strings) and, read lossily, would make every `older_than_days`
fail; it stays for the terminal. No lock is taken.

**Delete**: one `git update-ref -z --stdin` with `start`, then per backup `option no-deref` and
`delete <ref> <expected id>`, then `commit` (`start`/`commit` since git 2.28; CI runs 2.30). Git
checks every old value under the ref's lock: a ref moved or deleted since the list makes the whole
transaction fail and nothing is deleted. `no-deref`: on a symbolic ref `delete` would otherwise
remove its target. If the transaction fails, each ref is re-read: one that changed →
`NotAllowed` "changed since it was listed" / "no longer exists"; otherwise git's error as it is
(a `reference-transaction` hook that refuses, a lock). After a successful transaction the list is
re-read: a ref still there is an error naming it. Deleting a ref also deletes its reflog, as
`git update-ref -d` does; the objects stay until gc. Names come from the list and go only on
stdin, so a name starting with `-` is never read as an option. With a detached HEAD it is
allowed (it touches neither HEAD nor the worktree). With an operation in progress it is allowed
**except for the backups that operation names** (`in_operation`, above): those are refused by
name and kept by age, because the operation's continue records them for the undo and its
unexpected results point to them (the backups an abort writes are made at the abort).

**Apply by id** (`stash.apply {"rev"}`): `rev-parse --verify --quiet <id>^{commit}` must give the
id itself (a tag object or another object is refused), parents and subjects as above, then the
same checks and `git stash apply [--index] --end-of-options <id>` as for a stash of the list
([stash.md](stash.md)).

## MemoryBackend

The backups are in several collections (index, commit, worktree, clean, line backups and the
counter of the ignore backups): the list gathers them by name. Index, line and ignore backups have
no commit there: their id is a fake one derived from the name, stable between calls; their date
is 0. A deleted backup is only marked: the collections keep it, so the counters that number new
names never give a name twice, while the list and rev resolution no longer see it. Stash-like:
dropped stashes and the worktree backups of discard and hard reset saved with a HEAD (`base`);
`stash.apply {"rev"}` applies them with the stash code.

## Undo and backup

`backup.delete` saves no backup (it is the cleanup of backups) and does **not** record a
`JournalEntry`: it moves no branch, tag nor HEAD and touches neither index nor worktree; a new
entry would clear the redo of the operations before it (whose backups it would then no longer
protect); and its undo could not be promised, because after git's gc the objects are gone.
Recovery is the `id` in `deleted` (`branch.create` at it) while the objects last. The
protection is the confirmation, the refusal of journal-named backups and the transaction with
the ids seen.

`stash.apply {"rev"}` does not go into the journal, like `stash.apply` ([stash.md](stash.md)); the
backup stays, so the apply can be repeated after undoing the local changes by hand.

## Known limits

- **gc.** Deleting a backup leaves its objects unreachable; git prunes unreachable objects at an
  automatic gc once they are older than `gc.pruneExpire` (default 2 weeks), and that age is the
  **mtime of the object file**, not the time of the delete. The objects of an old backup are
  usually old already, so they may go at the very next auto gc: the ids in `deleted` are a
  courtesy, not a promise (`note` says so).
- **Other sessions' journals.** `in_journal` knows only this session's journal (see
  `backup.list`); the confirmation says so.
- **M2, M3 of the S68 safety review** (judged cosmetic / harmless) are left as they are.
