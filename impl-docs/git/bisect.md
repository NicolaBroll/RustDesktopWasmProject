# Bisect

Part of [ARCHITECTURE-git.md](../ARCHITECTURE-git.md) (§1, §5, §7). Find the commit that
introduced a problem: mark commits good or bad, the app checks out the next one to test until
one is left.

Types and checks shared by the backends are in `crates/engine/src/git/bisect.rs` (`BisectMark`,
`BisectTerms`, `BisectState`, `BisectStart`, `BisectMarkRequest`, `check_bisect_start`,
`check_bisecting`, `estimate_bisect_steps`, `bisect_remaining`); commands in
`crates/engine/src/builtin/bisect.rs`; `CliBackend` in `crates/git/src/backend/bisect.rs`;
`MemoryBackend` in `crates/engine/src/git/memory/bisect.rs`.

## Commands

### `bisect.status`

Parameters: `{}`. A read (also on a `Session::reader`). Result: `null` without a bisect, otherwise

```
{"terms": {"good": "good", "bad": "bad"}, "good": [id], "bad": id | null, "skipped": [id],
 "current": id, "remaining": n, "steps": n, "first_bad": id | null, "first_bad_among": [id],
 "start": {"branch": "refs/heads/main"} | {"detached": id},
 "no_checkout": bool, "interrupted": bool, "first_parent": bool, "paths": [string]}
```

- `terms`: the bisect's words. `good`/`bad` unless it was started from the terminal with
  `--term-old/--term-new` (`old`/`new`, `fixed`/`broken`...): `bisect.mark` maps `good` and `bad`
  onto them, the UI shows them.
- `current`: the commit to test, HEAD (`BISECT_HEAD` with `no_checkout`); the default `rev` of
  `bisect.mark`.
- `remaining`, `steps`: what git prints after a step, "N revisions left to test after this
  (roughly K steps)". The candidates are the commits reachable from `bad` and from no good
  one (with `paths` and `first_parent`); `remaining` = candidates − those the midpoint reaches −
  1, `steps` git's `estimate_bisect_steps` (≈ log2 of the candidates, one less near the power of
  two below). Both 0 until a good and a bad commit are known, and at the end. With skipped
  commits git keeps printing the numbers of the midpoint (it does not count the skips): so do
  these.
- `first_bad`: once the bad commit is the only candidate ("<id> is the first bad commit").
  `first_bad_among`: when only skipped commits are left to test, the bad one and the skipped
  candidates ("The first bad commit could be any of"); the bisect cannot go on.
- `start`: where `bisect.reset` goes back (`BISECT_START`).
- `no_checkout`, `first_parent`, `paths`: a bisect started from the terminal with those options.
- `interrupted`: a step the app did not finish (crash, below): `current` is the commit git chose,
  but HEAD and the files are still on the one tested before.

### `bisect.start`

Parameters: `{"bad"?: rev (HEAD), "good": [rev, ...]}`. Writes, no journal entry.

- Every rev is resolved to a commit (`rev-parse --verify --end-of-options <rev>^{commit}`):
  empty, unknown, a tree or blob, `-x` → `InvalidParams`; `good` empty or `bad` among the good
  ones → `InvalidParams`. Git only receives full ids.
- Refused (`NotAllowed`, nothing changes): any operation in progress, a bisect included (`git
  bisect start` would restart it), HEAD without commits.
- **Local changes are allowed**, as in git, as long as the first checkout keeps them; otherwise
  `CheckoutConflict` (as `commit.checkout`) and **no bisect is left**.
- Git refusals (a good commit that is not an ancestor of the bad one, a bad merge base): git's
  text, no bisect left.
- Result: `{"bisect": <bisect.status>, "warnings", "backup"?, "status", "status_error"?}`. HEAD is
  detached on `bisect.current` (left as it is if HEAD already is that commit).

### `bisect.mark`

Parameters: `{"mark": "good" | "bad" | "skip", "rev"?: rev (bisect.current)}`. Writes, no journal
entry.

- Without a bisect (or during another operation) → `NotAllowed`. Terms git could read as an
  option (starting with `-`, with spaces) → `NotAllowed` ("continue from the terminal"); so are
  terms one of which starts with the other, or with `skip`, followed by `-` (`old`/`old-x`: the
  ref `refs/bisect/old-x` would match `refs/bisect/<good>-*`; `engine-bisect-terms-prefix`).
- With `interrupted` and no `rev`: only the checkout of `current` (the safe one, refused as
  below with nothing changed), **nothing marked**, `marked` absent and a warning
  (`engine-bisect-resumed`): a commit is never marked before it was checked out. With an explicit
  `rev` the mark goes on as usual (the next commit replaces the one git had chosen).
- Marks `rev` with the bisect's own word (`git bisect <term> <id>`, `git bisect skip <id>`), then
  checks out the next commit to test; none once the first bad commit is found or only skipped
  commits are left (git exits with 2 there: not an error).
- **A step that would overwrite local changes** (or an ignored or untracked file the next commit
  brings, or an `--assume-unchanged` file) is refused with git's text as for `commit.checkout`
  (`CheckoutConflict` with the files: the UI offers "Stash and retry"), and **the mark is taken
  back**: refs, log, HEAD, files as before. `stash.push` is allowed during a bisect for this (the
  bisect does not depend on the worktree; `stash.apply`/`pop` wait for the end); the same command
  sent again then goes on.
- Git refusals (the good commit marked bad...): git's text, the mark taken back.
- A bad mark replaces `refs/bisect/<bad>`: the bad commit it replaces, if nothing else keeps it
  (no other ref, not HEAD, not the start: a commit given by id), is saved first in
  `refs/project/backup/detached-...` with a warning (`engine-bisect-bad-saved`); a refused mark
  removes that backup again once the refs are back.
- Result: `{"bisect", "marked": id, "warnings", "backup"?, "backups"?: [ref], "status",
  "status_error"?}`. `backup` is the first backup of the step, `backups` all of them (absent when
  none; a step can save the detached HEAD it leaves and the replaced bad commit).

### `bisect.reset`

Parameters: `{}`. Writes, no journal entry.

- Without a bisect → `NotAllowed`. A start branch whose name is not UTF-8 → `NotAllowed`
  (`engine-bisect-start-not-utf8`), nothing changed: the app's branch names are text and a lossy
  name could be another branch (`topic-\xff` read as `topic-\u{fffd}`); end it from the
  terminal. HEAD goes back to `start` with the safe checkout; refused if
  it cannot (`CheckoutConflict`: changes in the way; `NotAllowed`: the starting branch was
  deleted, end it with `git bisect reset <commit>`): **the bisect goes on**, nothing changed. Never
  `--hard`, never forced.
- Then the bisect state is removed (`git bisect reset`).
- Result: `{"head": HEAD re-read after the reset (the start; HEAD as it is after a
  `--no-checkout` bisect), "first_bad": id | null (of the bisect that ended), "warnings",
  "backups": [ref], "status", "status_error"?}`.

### The other commands during a bisect

Every write that refuses an operation in progress refuses a bisect too (checkouts, merge,
rebase, reset, pull, `stash.apply`/`pop`...); `edit.undo`/`edit.redo` as well. `commit.create`
works (as in git); `stash.push` works (above).

## CliBackend

**Git keeps the bisect, the app does the checkouts.** The marks go through `git bisect` itself
(`start`, `<term>`, `skip`, `reset`): the state is git's own, so the terminal can carry on with a
bisect started in the app and the other way round. But `git bisect` checks out with `git checkout
<id>`, which overwrites ignored files and runs no check of ours; so every step runs in git's
`--no-checkout` mode, entered by creating `BISECT_HEAD` (at HEAD, `update-ref --no-deref`) just
for the command: git writes the commit to test into `BISECT_HEAD` and leaves the worktree alone,
the app removes `BISECT_HEAD` and checks that commit out with the checkout of `commit.checkout`
(`switch --detach --no-overwrite-ignore`, `--assume-unchanged` files checked, conflicted files
refused, the detached HEAD left saved if nothing keeps it). Between commands there is no
`BISECT_HEAD`: for git, and the terminal, the bisect is an ordinary one, and its log has no
`--no-checkout` (`git bisect replay` works).

- `bisect.start`: `git bisect start` without revisions (it only writes `BISECT_START`), then
  `git bisect bad <id>` and `git bisect good <id>...` with `BISECT_HEAD` present. On any failure,
  and on a refused checkout, `git bisect reset` with `BISECT_HEAD` present (which then only
  removes the state) leaves no bisect.
- `bisect.mark`: before, `refs/bisect/*`, `BISECT_HEAD` and `BISECT_LOG` are kept; if git fails
  (other than "only skipped commits left", exit 2) or the checkout is refused, they are put back
  in one `update-ref -z --stdin` transaction with the expected old values (all or none) and `BISECT_EXPECTED_REV`/`BISECT_ANCESTORS_OK` removed (git then
  only checks the merge bases again, as after a mark of a commit it did not propose). If that
  fails too, the error has both texts and says to check `git bisect log`.
- `bisect.reset`: the checkout of `start` first (refused: nothing changed), then `git bisect
  reset` with `BISECT_HEAD` present.
- **Reading**: `BISECT_START` (a branch short name if `refs/heads/<it>` exists, as `git bisect
  reset` reads it, otherwise an id), `BISECT_TERMS` (bad term, then good; absent: `bad`/`good`),
  `refs/bisect/<bad>`, `refs/bisect/<good>-*`, `refs/bisect/skip-*` (`for-each-ref`),
  `BISECT_HEAD` (`--no-checkout` only if the `git bisect start` line of `BISECT_LOG` has
  `'--no-checkout'` before `'--'`; without a log, git's own reading), `BISECT_NAMES` (shell-quoted by git, from the `--`), `BISECT_FIRST_PARENT`; the
  counts from `git rev-list --bisect-vars [--first-parent] --end-of-options <bad> ^<good>... --
  <paths>` (git's own midpoint, the one `git bisect` prints from: `bisect_good`, `bisect_steps`,
  `bisect_all`), the candidates listed only when few are left (only skipped ones). All of it lives
  in the worktree's git folder (`refs/bisect` is per worktree): a bisect in a linked worktree is
  not seen from the main one.
- **Terminal bisects**: read as above, continued with their terms. `--no-checkout`: HEAD never
  moves and no step checks anything out (git's own `BISECT_HEAD` moves), the reset does not check
  out either, as git. `git bisect run` running in a terminal at the same time is not detected
  (finish it there first).
- **Crash during a step**: the app can die between git's mark (which wrote the next commit into
  the temporary `BISECT_HEAD`) and its checkout. The `BISECT_HEAD` left is not taken for
  `--no-checkout` (the log says how the bisect started): `current` is the commit git chose and
  `interrupted` is set (when it differs from HEAD); a mark without `rev` first only checks it out
  (above), a mark with `rev` replaces `BISECT_HEAD` and checks its next commit out, `bisect.reset` checks out the
  start and removes the state. A refused step puts the leftover back as it was. Git itself (a
  terminal `git bisect good`) would read that leftover as `--no-checkout` until a mark or reset
  of the app.
- **Concurrency with a terminal `git bisect`**: during a step of the app (`BISECT_HEAD` present,
  a second or so) a terminal mark runs in no-checkout mode (it moves `BISECT_HEAD`, not HEAD),
  and the app then checks out what that `BISECT_HEAD` holds; a terminal `git bisect reset` in
  that window only removes the state (the app then checks out nothing, or the commit it had
  already read, detached, with the usual backup of a detached HEAD nothing keeps; `bisect.status`
  reads no bisect). Marks are not mixed up outside that window: git
  checks its own state at every mark and the app passes the commit explicitly; the undo of a
  refused mark expects the values it saw, so a terminal change meanwhile makes it fail with both
  texts instead of overwriting it. Finish a bisect in one place.
- **Non-UTF-8 start branch**: `BISECT_START` is read as bytes; a name that is not UTF-8 is shown
  lossy in `start` (display only, never looked up) and `bisect.reset` is refused.
- Every subcommand and option used exists in git 2.30 (`bisect start` without revisions, `bisect
  <term> <id>`, `bisect skip <id>`, `bisect reset`, `rev-list --bisect-vars`, `--end-of-options`,
  `update-ref --no-deref`, `update-ref -z --stdin` with `option no-deref`, `rev-list --exclude`).
- `post-checkout` runs as for every checkout of the app; a step whose checkout git reports as
  failed although HEAD moved (a failing hook) counts, with git's text in `warnings`.

## Undo and backup

- **No journal entries**: HEAD only goes to existing commits of the history, detached, and
  `bisect.reset` puts it back where the bisect started; undo/redo stay refused while the bisect
  is in progress, so they never see the moved HEAD. After the reset the entries recorded before
  the bisect can be undone again (HEAD and refs are as they left them).
- **No `confirm`**: nothing can be lost. The checkouts are the safe one (never forced: local
  changes are kept or the step is refused); the marks are refs git keeps.
- **Backups**: leaving a detached HEAD that nothing keeps saves it (`refs/project/backup/detached-...`;
  the good and skipped marks and the start count as keeping it, **not `refs/bisect/<bad>`**: git
  replaces it at the next bad mark, from the app or the terminal, so a commit made during the
  bisect and marked bad would be lost with it); a bad mark saves the bad commit it replaces if
  nothing else keeps it (above); `bisect.reset` also saves the commits of `refs/bisect/*` that no
  branch, tag, remote branch, backup or the start keeps (a commit made during the
  bisect and marked, a commit given by id), before `git bisect reset` removes the refs, with a
  warning each; a failed backup changes nothing.
- `MemoryBackend`: the same marks, candidates and refusals on the commit graph; the next commit is
  a midpoint by git's rule (ties broken by the commit that reaches fewer, then by id, so on some
  graphs git picks the other of two equally good midpoints); no paths, `--first-parent` or
  `--no-checkout`. `MemoryBackend::bisect_interrupted(next)` stands for a leftover `BISECT_HEAD`,
  `MemoryBackend::bisect_from_terminal(good, bad)` for a bisect started
  from the terminal with its own terms.
