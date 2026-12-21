# Reads: repo, log and diff

Part of [ARCHITECTURE-git.md](../ARCHITECTURE-git.md): principles (§1), rules for every call to
git (§5), slow commands (§6) and the journal (§7) are there; here are the command contract, the `CliBackend` and
undo and backup of this function. "§n" always refers to the main document.

## Commands

### `repo.open`

Parameters: `{"path"}`.

Uses the injected `RepoOpener`. Result `{"path", "head", "commit_graph": bool}`: `path` is the absolute worktree root
(`GitRead::root`, `git rev-parse --show-toplevel`), so the same repo opened from a subfolder or
a relative path gives the same `path` (the given one on the `MemoryBackend`); `commit_graph` is
`true` when git reads a commit-graph for the repo (`GitMaintenance::commit_graph` →
`CommitGraphState::in_use`, see `repo.optimize` below); a failed check gives `false`, the repo
opens anyway.

### `repo.status`

Parameters: `{}`.

### `repo.refs`.

Parameters: `{}`.

### `repo.log`.

Parameters: `{"skip"?, "limit"?, "rev"?, "all"?, "stashes"?}`.

Paginated (`limit` 200 if missing, result `{"commits", "has_more"}`). `git log --date-order` (children
before parents, then the most recent by committer date; also applies with several starting points,
and the graph lanes §3 handle several tips and several roots). From HEAD, or from `rev` (ref, `HEAD` or
id, after `--end-of-options`); a HEAD without commits gives an empty log. `"all": true`: from all local
branches, remote branches, tags and HEAD (`--branches --remotes --tags` and the HEAD id, so a detached
HEAD appears; a HEAD without commits is skipped): it shows the commits of unmerged branches and those
just downloaded on `origin/*`. `refs/stash`, backups in `refs/project/backup/` and
any other ref outside `refs/heads/`, `refs/remotes/`, `refs/tags/` (e.g. notes) are left out; a tag on a
tree or a blob is ignored. `"stashes": true` (only with `all`, otherwise `InvalidParams`): it also starts
from the stash bases (`StashEntry::base`, the first parent), so the commit the UI
attaches a stash to is always in the graph, even if no branch contains it any more; the stash commits
(and the index and untracked ones that have them as parents) are left out, the list is
`stash.list`. `rev` and `all` together → `InvalidParams`. `skip`/`limit` paginate in the same order,
so the pages are contiguous.

### `repo.search`

Parameters: `{"query", "in"?, "path"?, "all"?, "stashes"?, "skip"?, "limit"?, "regex"?,
"ignore_case"?}` (S48; content S61). A read (`Access::Read`). Result `{"ids": [oid], "total":
number | null, "has_more": bool}`: the page `skip..skip + limit`
(`limit` 200 if missing) of the ids of the matching commits, in the order of `repo.log` with the same
`all`/`stashes` (from HEAD, or from all refs; `stashes` without `all` → `InvalidParams`), so the UI
highlights the matches in the graph instead of filtering it; `total` = all the matches, `has_more` =
others after the page. Pages are contiguous.

- `query`: the text, taken **literally** (never a regex) and case-insensitive for ASCII letters
  (`LC_ALL=C`); empty or with a newline/NUL → `InvalidParams` (git would split it into one pattern per
  line, ORed).
- `in`: any of `"message"` (subject and body), `"author"` (name or email, as written in the commit:
  no mailmap), `"id"` (prefix of the full id, any case; only a hexadecimal text can match); default
  all three, empty → `InvalidParams`. A commit matches if **any** field matches (OR).
- `"content"` in `in` (S61), **alone** (with another field → `InvalidParams`: git cannot OR it with
  `--grep`/`--author`, it would AND them): the commits whose changes contain the text, see "Content"
  below. `regex` and `ignore_case` without it → `InvalidParams`.
- `path` (`RepoPath`): only the commits that change that path, or anything under it if a folder,
  with respect to **at least one** parent (`--full-history`: commits of side branches and merges that
  bring a change in count). **No rename following** (`--follow` is not used: git allows it with one
  path only, applies it badly to several starting points and does not combine it with the history of
  all refs): a rename matches both the old and the new name, the commits before it only the old one.
  `file.log` follows renames.

Slow on long histories (several full walks, §6): cancellable through `Session::job()`
(`Cancelled { command: "repo.search" }`). HEAD without commits (without `all`) → empty.

`CliBackend` (`crates/git/src/backend/search.rs`): git ANDs `--author` with `--grep`, so each field is
a separate `git --literal-pathspecs log --format=tformat:%H --no-show-signature --no-color` run over
the range of `repo.log` (`CliBackend::log_range`) and the ids are merged here, in the order of one
unfiltered `--date-order` run (a filtered `--date-order` run with a path could order the commits
differently, since git sorts only the commits it keeps):

- order: `--date-order`; the id prefix is checked on these ids;
- message: `--fixed-strings --regexp-ignore-case --encoding=UTF-8 --grep=<text>`;
- author: the same with `--no-mailmap --author=<text>`;
- path: `--full-history --no-follow ... -- <path>` (`--no-follow`: independent of `log.follow`).

The text reaches git only as the value of `--grep=`/`--author=` (cannot become an option); only `%H`
comes out, so non-UTF-8 messages and names do not affect the parsing. `MemoryBackend`: the same rules
on `repo.log` (`contains_literal`, `SearchQuery::id_matches`, trees compared with each parent).

#### Content (`"in": ["content"]`, S61)

- Literal (default): `git log -S<text>`, the commits that change the **number of occurrences** of the
  text in a file (added or removed; only moved inside the same file: no match). Case-sensitive;
  `"ignore_case": true` adds `--regexp-ignore-case` (git applies it to `-S` too, ASCII only).
- `"regex": true`: `git log -G<text>`, the commits with an added or removed line matching the POSIX
  extended regex (a line moved inside a file matches: it is a removed and an added line); binary
  files never match `-G` (they do match `-S`). Invalid regex → `InvalidParams` with git's text
  (`engine-search-bad-regex`); in an empty repo it is not checked (nothing to search).
- Each commit against its **first parent**, file by file; merges are skipped (as `git log` without
  `-m`); `--no-renames` (a rename is a deletion and an addition: the text "moves" between two paths
  and matches) and `--no-textconv`, so `diff.renames` and textconv drivers do not change the result;
  `path` limits the diff to that path (`--full-history --no-follow`, as above).
- `total` is `null`: counting means diffing every commit of the history. git stops at
  `--max-count=<skip + limit + 1>` (it counts the matches; `--skip` would count the walked commits,
  so the page is cut here) and `has_more` says whether the extra one came. The order is git's
  `--date-order` of that run, i.e. that of `repo.log` (with a path it can differ only with skewed commit
  dates, as git sorts only the commits it keeps).
- **Cost**: one walk that diffs every commit until the page is full: seconds to minutes on big
  histories, longer for a rare text (the whole history is diffed to find few matches). It runs in the
  background like the other slow commands; **cancellation** is the existing one: the UI submits with
  `Executor::submit` (each job has its `CancelToken`) and stops it with `Executor::cancel(ticket)`;
  `Git::run_cancellable` polls the token and kills git's process group, the command ends with
  `Cancelled { command: "repo.search" }`. A new search must cancel the previous ticket first: the
  running one holds the session of the reads (architecture §6), so every read submitted after it
  waits until it ends.
- Text: one argument glued to the option (`-S<text>`/`-G<text>`), so a text starting with `-` stays a
  text; no NUL or newline (`InvalidParams`, as above); non-UTF-8 bytes in the files are matched as bytes
  (`LC_ALL=C`).
- `MemoryBackend`: the same scan in memory (`memory/search.rs`): tree of the commit against the first
  parent, `-S` by counting non-overlapping occurrences, `-G` on the added/removed lines of the memory
  line diff with the `regex` crate without Unicode (close to POSIX ERE for simple patterns).

### `commit.show`

Parameters: `{"id"}`.

Metadata and files changed relative to the first parent.

### `diff.worktree` / `diff.index` / `diff.commit`

Parameters: `{"path"?}` / `{"path"?}` / `{"id", "path"?}`, each plus the diff options
`"whitespace"?` and `"context"?` ("Diff options" below).

worktree relative to the index (without untracked files), index relative to HEAD (empty tree if there are
no commits), commit relative to the first parent (empty tree for a root commit, like
`commit.show`). Result: the `Diff` (`{"files": [...]}`). `path` (string or byte array, like
`RepoPath`) limits to the file with that exact path, old or new: a rename stays a rename (the
backend first looks for the other path with `--diff-filter=R`) and paths go to git after `--` with
`--literal-pathspecs`. No size limit

### Diff options: whitespace and context (S66)

The four `diff.*` commands take two optional parameters, for a reindented file and for when three
lines of context are too few:

- `"whitespace"`: `"show"` (default), `"ignore_change"` (`git diff --ignore-space-change`, `-b`:
  whitespace at the end of a line is ignored and any run of whitespace equals any other run;
  whitespace added where there was none still shows) or `"ignore_all"` (`git diff
  --ignore-all-space`, `-w`: whitespace is ignored altogether). Another string → parameter error.
- `"context"`: the context lines around each change, default 3, `0..=100000` (the maximum is in
  practice the whole file: the UI's "whole file"); a larger number → `InvalidParams`
  (`engine-diff-context-range`), a negative or fractional one is refused by the parameter type.

Every result says which options made it: `"options": {"whitespace", "context"}` (always there,
defaults included). The rest of the JSON is unchanged with the defaults.

**Whitespace ignored is a way of reading, not the change.** With `whitespace != "show"`:

- a file whose changes are all hidden is **not** in `files` (as in `git diff -w`), unless
  something else changed (mode, rename): then it is there without hunks; context lines carry the
  text of the **new** side (an old line that differs only in whitespace is not shown);
- the result has `"partial": false` and, in `diff.worktree`/`diff.index`, **no `digest`** in any
  file: the lines of such a diff cannot be staged, unstaged or discarded (a patch built from it
  would not describe the real change), see [stage.md](stage.md) "Diff options". `partial` is
  absent when whitespace is shown.

With another context the `digest` of `diff.worktree`/`diff.index` is that of the diff **with that
context** (`file_digest_at`): pass the same `"context"` to the line commands.

`GitRead::diff_with(spec, DiffOptions)` (`GitRead::diff` = the defaults, used by every other
caller: journal, stash, conflicts, line patches). `CliBackend`: after `DIFF_ARGS` the whitespace
option, if any, and `--unified=<n>` (the last `--unified` wins over the `--unified=3` of
`DIFF_ARGS`; `diff.context` stays neutralized); nothing newer than git 2.30. `MemoryBackend`: the
same in its line diff (`line_diff::hunks_with`: lines compared without whitespace, or with runs
collapsed and trailing whitespace dropped; hunks merged when at most `2 × context` equal lines
apart). Tests: `crates/git/tests/diff_options.rs`, `crates/engine/src/git/memory/diff_options_tests.rs`,
`crates/engine/src/builtin/diff_options_tests.rs`.

**In the UI.** The options are two settings of the app (`diff_whitespace`, `diff_context` in
`crates/ui/src/settings.rs`: per app, not per repo or tab; an unknown saved value is the
default), chosen in the "⋯" menu of the diff bar (`options_menu` in `diff_view.rs`): two
checkboxes for whitespace (ticking one unticks the other), and 3 / 10 / 25 lines or "Whole file"
(`DiffOptions::MAX_CONTEXT`). `App` gives them to every tab (`Tab::set_diff_options`); a tab whose
options change reads its open diff again (`DiffState::reload`: the diff on screen stays until
the answer, and no line is written from it meanwhile). `DiffTarget::request(options)` always
sends both parameters, for the diffs of the worktree, the index, a commit (also from the file
history and a stash) and a range; the file **list** of a comparison (`diff.range` without `path`)
is asked with the defaults, so a file that changed only in whitespace stays in the list. The
document keeps what the answer says (`DiffDoc::options`, `DiffDoc::partial` = no `"partial":
false` and whitespace shown): with whitespace ignored the bar shows "Whitespace ignored" (on a
line of its own when the bar is too narrow) and the options button stays highlighted, the hunk
and line buttons are drawn disabled with the reason as their hint and in the line under the bar
(`lines::Partial::WhitespaceIgnored`, `LineButtons::blocked`), rows cannot be selected, and an
empty diff says that whitespace-only changes are hidden. With another context `lines::plan`
computes the digest with `file_digest_at(file, context)` (the UI shows only the files that arrive
at the path, so it does not reuse the engine's `digest` field) and the line commands carry
`"context"` and `"whitespace": "show"`. Tests: `crates/ui/src/diff_options_tests.rs` (menu,
disabled buttons, persistence, lines staged from a diff with 10 lines and with the whole file),
`lines.rs`, `diff.rs`, `settings.rs`.

### `diff.range` (S53)

Parameters: `{"from", "to", "merge_base"?: bool, "path"?, "whitespace"?, "context"?}` (the last
two: "Diff options" above). Read-only.

`to` relative to `from` (`git diff <from> <to>`), or with `merge_base: true` what `to` brings since it
diverged from `from` (`git diff from...to`: against `git merge-base from to`). Result: the `Diff` of
`diff.commit` (same `DiffSpec` path in the backend, `DiffSpec::Range { from, to, path }` with the
two resolved ids: same parser, renames, `path` handling with `--literal-pathspecs`, binary files
`binary: true` without hunks, no size limit, `"options"`) plus `"from"`, `"to"` (full commit ids) and, only with
`merge_base`, `"base"` (the merge base the diff is against). Without `path` every changed file with
its hunks, as `diff.commit`.

The engine resolves both revs first with `GitRead::commit_id` (`rev-parse --verify
--end-of-options <rev>^{commit}`; annotated tags are peeled): unknown, ambiguous, a tree, a blob, an
option such as `--all` → `InvalidParams` (`engine-range-not-commit`), never `UnknownRev`, so git
never sees a user string except after `--end-of-options`. Then `GitRead::common_base` (`git
merge-base --end-of-options <a> <b>`, exit 1 without output = none): unrelated histories →
`InvalidParams` (`engine-range-no-base`). The `git diff` call gets only the two full ids.
`MemoryBackend`: diff of the two trees, renames only exact ones (same blob), except when `from` is
the first parent of `to` (then the commit's own files, as `diff.commit`).

## Git LFS (S63)

The app never runs `git lfs` commands and never bypasses filters or hooks: with git-lfs installed
(`filter.lfs.*` from `git lfs install`, the hooks git-lfs puts in the repo) `repo.clone`,
`index.stage`, `commit.create`, `remote.push`, `remote.pull`, `branch.checkout`,
`worktree.discard` (and its undo), `stash.push`/`stash.pop` work as in a terminal
(`crates/git/tests/lfs.rs`, server-less: a local bare remote, whose `lfs/objects` git-lfs 3.x
fills through its standalone file transfer agent). What git sees of an LFS file is its
**pointer** (the clean content): `diff.worktree`/`diff.index`/`diff.commit` show the pointer text
(`version` as context, the `oid` and `size` lines changed), not binary. A pointer with only some
of its lines changed is not a pointer any more and git-lfs would store or write that text as is,
so `index.stage_lines`, `index.unstage_lines` and `worktree.discard_lines` refuse an LFS file
(`NotAllowed`, `engine-lines-lfs`, `CliBackend` only; the `MemoryBackend` has no filters).

### `repo.lfs_paths`

Parameters: `{"paths": [RepoPath]}` (may be empty; each path checked like the other commands:
relative, no `.`/`..`/empty components, `InvalidParams`). Read. Result `{"paths"}`: the requested
paths whose `filter` attribute is `lfs`, in the order given, each once. `GitRead::lfs_paths`;
`CliBackend`: one `git check-attr -z --stdin filter` with the paths on stdin (NUL-separated, no
pathspecs, so no `--literal-pathspecs`), the values matched to the paths by position; no git run
for an empty list. Attributes only: a path that does not exist is answered too, and the answer
does not depend on git-lfs being installed. Cheap: the UI asks it once per diff or status refresh
with the paths shown, to put the "LFS" badge, show "Stored in Git LFS" instead of the pointer and
hide the line operations. `MemoryBackend`: the paths of `MemoryBackend::set_lfs`.

### `repo.lfs_status`

Parameters: `{}`. Read. Result `{"used": bool, "installed": bool}` (`LfsState`,
`missing_git_lfs()` = `used && !installed`, the once-per-repo notice "this repository uses Git
LFS: install git-lfs"). `used`: at least one index entry has `filter=lfs` (`git ls-files -z --
':(attr:filter=lfs)'`); `installed`: `git lfs version` succeeds and prints `git-lfs/...` (an alias
named `lfs` does not count). A repo cloned without git-lfs has the pointers in the worktree: they
are reported as LFS all the same. `MemoryBackend`: `used` when `set_lfs` gave at least one path,
`installed` as given there (default `true`).

## Huge repos: the commit-graph (S36)

### Measurements

Linux kernel (1.5M commits), git 2.56, release `project-cli`; `target/bench/linux` = worktree
clone without checkout whose objects are in `target/bench/linux.git` (`--filter=tree:0` bare clone,
via `objects/info/alternates`), `GIT_NO_LAZY_FETCH=1`:

| `repo.log` | without commit-graph | with commit-graph |
| --- | --- | --- |
| `{"limit":500}` (first page) | ≈ 15.8 s (14.3 s) | 42 ms (43-46 ms) |
| `{"all":true,"stashes":true,"limit":500}` | ≈ 15.8 s (14.2 s) | 1.36 s (1.33-1.38 s) |
| `{"skip":1000000,"limit":500}` | ≈ 15.8 s (14.7 s) | 0.96 s (0.86-0.91 s) |
| writing the graph, once | | ≈ 18.8 s (`repo.optimize`: 19.5 s) |

First figures: `git` before S36; in brackets: re-measured with `repo.optimize` (graph removed from
`linux.git`, written by the command into `linux/.git/objects/info`; same `repo.log` output before and
after).

The cost is all `git log --date-order` (plain `git log` = 22 ms): without generation numbers git
must parse every reachable commit before printing the first one (children before parents). The same
would hold for any other reader (`gix` was considered and dropped: the order needs the whole walk
anyway); the fix is the commit-graph, which git itself writes in `git gc`/`git maintenance`.

### `repo.optimize`

Parameters: `{}`. A write (`Access::Write`): `git commit-graph write --reachable --progress` (no
`--changed-paths`, no `--split`) through `GitMaintenance::write_commit_graph`. Result `{"commit_graph":
bool}`, the state afterwards (as in `repo.open`; `false` for a repo without commits, where git writes
nothing).

**Why no `confirm`, backup or journal**: it adds or replaces only `objects/info/commit-graph` in the
repo's own object directory, a cache that git derives from the objects (and that `git gc` rewrites
on its own); no ref, index or worktree file changes, so it cannot lose data and there is nothing for
`edit.undo` to restore (no `JournalEntry`).

Refused with `core.commitGraph=false` (`NotAllowed`, `engine-commit-graph-disabled`): git would
neither read nor (it turns out) write the graph. Slow (~19 s on the kernel): progress through
`Session::job()` (phases `Expanding reachable commits in commit graph: <n>` and `Writing out commit
graph in <k> passes: <p>% (<n>/<total>)`), cancellable (`Cancelled { command: "repo.optimize" }`).
Git writes `commit-graph.lock` and renames it at the end; on SIGTERM (our cancel) it removes the
lock and the previous graph stays. Only a SIGKILL (after `TERM_GRACE`, or from outside) leaves a
stale `commit-graph.lock`: the next `repo.optimize` fails with git's text (`Unable to create
'.../commit-graph.lock': File exists`) and the repo keeps working with the previous graph or none.
The lock is never removed by us (it may belong to a running git).

`CliBackend` state (`crates/git/src/backend/maintenance.rs`): `git rev-parse --git-path objects`
(handles linked worktrees; `GIT_OBJECT_DIRECTORY` is cleared from git's environment), then `info/commit-graph` or
`info/commit-graphs/commit-graph-chain` there or in the alternates (`info/alternates`, relative
entries from the listing directory, up to 5 levels like git; quoted entries and
`GIT_ALTERNATE_OBJECT_DIRECTORIES` are not followed); git uses the first graph it finds, so a graph
in an alternate counts (the bench clone above reads the one in `linux.git`), while `repo.optimize`
always writes into the repo's own object directory, which git reads first. Then `git config
--type=bool --get core.commitGraph` (unset = enabled) and `git rev-parse --is-shallow-repository`:
in a shallow repo git ignores the graph and `commit-graph write` exits 0 writing nothing, so
`repo.optimize` refuses (`NotAllowed`, `engine-commit-graph-shallow`). Replace refs
(`refs/replace/`, unless `core.useReplaceRefs=false` or `GIT_NO_REPLACE_OBJECTS`) and a grafts file
(`info/grafts`) also make git ignore the graph and write nothing: `replaced` in the state,
`repo.optimize` refuses (`NotAllowed`, `engine-commit-graph-replaced`). A write over a split chain
left by `git maintenance` replaces it with a single `commit-graph` file (still only a cache). `MemoryBackend`: a flag set by the write,
`core.commitGraph` from `set_config`.

"Big repo": nothing is exposed (an object or commit count is either expensive or a poor proxy:
the slowness depends on the reachable commits without a graph). The UI offers `repo.optimize` when
`commit_graph` is `false` and the first `repo.log` page took noticeably long (e.g. > 1 s).
The notice is described in [ARCHITECTURE-git.md](../ARCHITECTURE-git.md) §8 ("Commit-graph notice").

## Blame and file history (S34)

Pure parsers in `crates/domain/src/git/blame.rs` and `crates/domain/src/git/file_log.rs`; commands in
`crates/engine/src/builtin/file.rs`. Both are reads (`Access::Read`) and slow on large histories
(§6: run in the background by the UI with `Registry::run_with`; the job's `CancelToken` stops git).

### `file.blame`

Parameters: `{"path", "rev"?}`. `path` as `RepoPath` (string or bytes). Without `rev` the file in the
working tree (uncommitted lines have `commit: null`); with `rev` the file at that commit (`UnknownRev`
if not found). Errors → `InvalidParams` naming the path: not a file at `rev` (missing, folder,
submodule; `engine-blame-missing-rev`), not a tracked file of the worktree (missing, deleted from the
worktree, folder, untracked: git wants it in HEAD or in the index; `engine-blame-missing-worktree`),
worktree on a branch without commits (`engine-blame-no-commits`); binary file (NUL in the first 8000
bytes) → `NotAllowed` (`engine-blame-binary`). Cancellable through `Session::job()` (§6):
`Cancelled { command: "file.blame" }`.

`CliBackend`: `git --no-optional-locks -c core.fsmonitor=false -c blame.markIgnoredLines=false -c
blame.markUnblamableLines=false blame --porcelain --no-textconv --no-root --ignore-revs-file= [<oid>]
-- <path>`. `git blame` does **not** accept `--end-of-options` (it reads it as a revision): only the
resolved id reaches it, hexadecimal, so it cannot look like an option. The path after `--` is taken
literally (blame does not use pathspecs). `-w`, `-M`, `-C` are not used (the result matches plain `git
blame`). `--ignore-revs-file=` (empty) clears the files of `blame.ignoreRevsFile`, so no commit is
skipped (`-c blame.ignoreRevsFile=` does **not** work: git sorts the list and the empty value comes
first); a configured file that does not exist still makes git fail, as with plain `git blame`
(`Git` error with its text). `--no-root`: the root commit stays a boundary whatever
`blame.showRoot`; `--no-textconv`: the file's bytes, no configured converter run. The errors
"not a file" are recognized from git's text (`no such path ...`, `Cannot lstat ...`, with
`LC_ALL=C`). The run is cancellable like the fetch (§6: the token is checked every 50 ms, SIGTERM to
the process group).

Domain (`parse_blame`, on the bytes of `--porcelain`):

```rust
pub struct Blame { pub lines: Vec<BlameLine>, pub commits: Vec<BlameCommit> }
pub struct BlameLine { pub text: ByteText, pub commit: Option<usize>, pub orig_line: u32 }
// commit: index in `commits`, None for "Not Committed Yet" (the all-zero id)
pub struct BlameCommit { pub id: Oid, pub author: Signature, pub committer: Signature,
    pub summary: String, pub path: RepoPath /* `filename` */, pub previous: Option<(Oid, RepoPath)>,
    pub boundary: bool }
```

Line numbers are the index in `lines` + 1. Each commit appears once in `commits` (porcelain prints its
headers only the first time), unless git blamed lines from it under more than one name (porcelain
then repeats `filename`): one entry per name. `filename`/`previous` are C-quoted by git and decoded
to bytes. Porcelain always ends the last line with `\n`, so whether the file has a final newline is
not known from the blame. Result of the command: the `Blame` plus `{"path", "rev": oid | null}`.

### `file.log`

Parameters: `{"path", "rev"?, "skip"?, "limit"?, "follow"?}` (`limit` 200 if missing, `follow`
`true` if missing). The commits that change the file, newest first, from HEAD or `rev`; with
`follow` across renames (`--follow`: git allows it with a single path only). Result `{"commits":
[{"commit": Commit, "path", "old_path": path | null, "status": Change}],
"has_more"}` (`FileLogEntry`; `status` is `Added`, `Modified`, `Deleted`, `Renamed`, `Copied` or
`TypeChanged`, merges compared with the first parent): `path` is the name of the file in that commit, `old_path` the previous one for a rename
or copy, so the UI can show the diff of that commit for the right path (`diff.commit` with `path`).

`CliBackend`: `git --literal-pathspecs -c log.diffMerges=separate log <FILE_LOG_ARGS> (--follow --find-renames | --no-follow
--no-renames) [--skip=<n>] --max-count=<n> --end-of-options <oid> -- <path>` (`LOG_ARGS` plus
`--name-status -m --root --no-relative`: without `-m` a merge has no entry; with `-m` it has one
record per parent, first parent first, and `parse_file_log` keeps the first (`--diff-merges=first-parent`
exists only from git 2.31, `log.diffMerges=separate` pins `-m` from git 2.33 on); without `--root` and with `log.showRoot=false` the root commit is hidden); the explicit
follow/renames options make the result independent of `log.follow` and `diff.renames=copies`.
Merges are kept (git shows a merge only if it changed the file with respect to every parent, like
`git log -- <path>`). **With `--follow` git applies `--skip` before seeing the renames** (the commits
before a rename vanish from the later pages): the backend asks for `skip + limit` commits and drops
the first `skip` itself; without follow `--skip` goes to git. A `rev` that does not resolve →
`UnknownRev`; HEAD without commits or a path never present → empty. Cancellable like `file.blame`.
Domain: `parse_file_log` on that output (records of `LOG_FORMAT` followed by the `--name-status -z`
entries).

`MemoryBackend` (`crates/engine/src/git/memory/file.rs`): blame by walking the **first-parent**
history version by version (longest common subsequence of lines; renames from the changes of each
commit): unlike git, a line brought in by a merge is blamed on the merge. File log by comparing the
file with the first parent (the recorded changes), renames followed when `follow`; a merge only if
the file differs from every parent. Both check the cancellation token only at the start.

### UI

State in `crates/ui/src/file.rs` (`FileBox`, tested on the `MemoryBackend` in `file_tests.rs`),
drawing in `crates/ui/src/view/file_view.rs`. "Blame" and "File history" are in the context menu of
a file of the commit details (blame at that commit, history from it; blame disabled for a deleted
file or a submodule) and of the stage area (blame of the worktree, history from HEAD; disabled for
untracked and deleted files). The view replaces the graph (like the conflict editor) with the tabs
Blame and History; Esc or "Close" goes back. Only the tab in view is read, once; every request has a
number, a replaced one (other file, "Follow renames" toggled, view closed) is cancelled with
`Executor::cancel` and its answer discarded. Blame: rows of the same height in
`ScrollArea::show_rows`, a fixed gutter with the commit (short id, date, author, summary) on the first
line of each run of consecutive lines from the same commit (and on the first visible line),
alternating background per run, "Not committed yet" for `commit: null`; hover gives the full commit,
click selects it in the commit list (`Action::SelectCommit`). History: two-line rows with the status
letter, the path when it differs from the file shown and "renamed from X"/"copied from X"; "Load
more" asks for the next page with `skip`; a click opens `diff.commit` with the entry's `id` and
`path` in the diff view beside the list. Errors of the engine (`InvalidParams`, `NotAllowed` for a
binary file) are shown in the view with "Retry".

## Files at a revision (S69)

Types and checks shared by the backends in `crates/engine/src/git/tree.rs`; commands in
`crates/engine/src/builtin/tree.rs`; `CliBackend` in `crates/git/src/backend/tree.rs`;
`MemoryBackend` in `crates/engine/src/git/memory/tree.rs`. `repo.tree` and `file.show` are reads
(`Access::Read`, run on a `Session::reader` beside a write: no lock, nothing written).
`file.restore`, the write that goes with them, is in [discard.md](discard.md) ("Restoring a file
from a revision").

### `repo.tree`

Parameters: `{"rev", "path"?}`. `rev` is any rev that leads to a commit (`UnknownRev` otherwise,
also for a tree or a blob); `path` a folder at `rev` (`RepoPath`, string or bytes), the root
without it. One level per call (the UI opens folders lazily). Result:

```json
{"rev": oid, "path": path | null,
 "entries": [{"name", "path", "kind": "file" | "dir" | "symlink" | "submodule",
              "mode", "oid", "size"?}]}
```

Folders first, then the rest, each group by name byte by byte (`sort_tree`). `name` is the last
component, `path` from the root; both are bytes (a string if UTF-8, otherwise a byte array: never
lossy, so they can be passed back to `repo.tree`, `file.show`, `file.restore`). `mode` is the
number (`0o100644` = 33188, `0o100755`, `0o120000` link, `0o040000` folder, `0o160000`
submodule); `size` (bytes of the blob; for a link the length of its target) only for files and
links. Errors (`InvalidParams`): `path` missing at `rev` (`engine-file-missing-at`), not a folder
there, a submodule included (`engine-file-not-a-folder`), an invalid path (`engine-path-*`).

`CliBackend`: the entry of `path` with `git --literal-pathspecs ls-tree -z --long --full-tree
--end-of-options <oid> -- <path>` (not recursive: a folder is one `tree` entry), then the folder's
entries with the same command and `<path>/`; the root without `--` and path (with
`--literal-pathspecs`, `ls-tree <oid> --` followed by nothing lists nothing). `--literal-pathspecs`:
a `*` or `?` in a name is literal. `MemoryBackend`: its trees are flat, a folder is any prefix
`<path>/` of a file (fake folder ids).

### `file.show`

Parameters: `{"rev", "path", "max_bytes"?}`. A file or a link at `rev` (a folder or a submodule →
`InvalidParams` `engine-file-not-a-file`, missing → `engine-file-missing-at`). `max_bytes` defaults to
1 MiB (`DEFAULT_SHOW_BYTES`) and is at most 16 MiB (`MAX_SHOW_BYTES`, more → `InvalidParams`
`engine-file-show-too-large`; 0 is allowed: an empty `text`, `truncated` if the file is not
empty). Result (`FileContent`):

```json
{"path", "rev": oid, "mode", "oid", "size", "binary": bool, "truncated": bool,
 "text"?: string, "lossy"?: true, "lfs_pointer"?: true}
```

- **As stored.** The blob's bytes (`git cat-file blob <oid>`): no smudge filter, no `textconv`, no
  line-ending conversion, no Git LFS download (an LFS file shows its pointer). A link's `text` is
  its target.
- **`size`** is the whole blob; **`truncated`** when it is larger than `max_bytes`: only the first
  `max_bytes` bytes are read from git (`Git::run_head`: git is stopped there, the rest is never in
  memory).
- **Binary**: a NUL byte in the first 8000 bytes, git's own `buffer_is_binary` (the check `git diff`
  and `file.blame` use; `.gitattributes` `binary`/`-diff` are not read, they are attributes of the
  worktree, not of the commit). A binary file has no `text`.
- **Not UTF-8**: `text` is the lossy conversion (invalid bytes become U+FFFD) and `lossy: true`;
  absent when the text is exact. A truncated file that ends in the middle of a UTF-8 character
  drops those last bytes instead (not `lossy`).
- **`lfs_pointer: true`** when the (whole, at most 1024 bytes) content is a Git LFS pointer
  (`version https://git-lfs.github.com/spec/v1`, `oid sha256:`, `size` lines).

### In the UI

State in `crates/ui/src/tree.rs` (`TreeBox`), drawing in `crates/ui/src/view/tree_view.rs`. The
commit menu's "Browse the files of this commit", or "All files" above the files of the details
panel, shows the tree of the commit in place of the changed files ("Changed files" goes back; it
closes when another commit is shown). The rows are virtualized; the root is asked for when the
tree opens and a folder the first time it is opened (`repo.tree` with its `path`), what was read
stays while the tree is on that commit; an answer for a closed tree or another commit is
discarded and its request cancelled. A file or a link opens read-only in the center with
`file.show` (default `max_bytes`): line numbers, the code colours of S67 (a background job), and
a notice for `binary`, `truncated`, `lfs_pointer`, a link (`mode` 120000) and `lossy`; "Blame"
and "File history" open S34 at that commit, Esc closes the file. "Restore this version…" there and
in the menus of the changed files and of the history is `file.restore` ([discard.md](discard.md)).

## Reflog (S71)

Types, the action, the name check and the page assembly shared by the backends in
`crates/engine/src/git/reflog.rs`; command in `crates/engine/src/builtin/reflog.rs`;
`CliBackend` in `crates/git/src/backend/reflog.rs`; `MemoryBackend` in
`crates/engine/src/git/memory/reflog.rs`. A read (`Access::Read`, runs on a `Session::reader`).
It finds commits lost **outside** the app's journal: a `git reset --hard` from the terminal, a
branch deleted by another tool. There is no write: recovery uses the existing commands with the
entry's `id`: `branch.create {"name", "start": <id>}`, `commit.checkout {"rev": <id>}`,
`branch.reset {"target": <id>, "mode": "soft" | "mixed" | "hard", "confirm"?, "expected"?}`.

### `repo.reflog`

Parameters: `{"ref"?, "skip"?, "limit"?}`. `ref` is `HEAD` (the default), a full name
(`refs/heads/main`) or a short one, looked up as `refs/heads/<n>`, `refs/remotes/<n>`,
`refs/tags/<n>`, `refs/<n>` (`stash`) in that order: **a branch wins over a tag** with the same
name (git's own order puts tags first; the UI asks by branch name). Not a revision: `HEAD~1`,
`main@{2}`, `a..b`, anything starting with `-` → `InvalidParams` (`engine-reflog-name`); a name no
ref has → `UnknownRev` (also a deleted branch: git deletes its reflog with it). `skip` counts the
entries listed before the page, `limit` defaults to 200 (`DEFAULT_REFLOG_LIMIT`). Result
(`ReflogPage`) — an object rather than the bare array of the roadmap sketch, like `stash.list`
and `backup.list`, to carry the paging:

```json
{"ref": "HEAD" | full name,
 "entries": [{"selector": "HEAD@{3}", "index": 3, "id": oid, "previous": oid | null,
              "date": unix seconds, "action": string, "message": string, "subject": string,
              "on_a_ref": bool}],
 "has_more": bool}
```

- **Newest first.** `selector` is `<full name>@{<index>}` (`HEAD@{3}`, `refs/heads/main@{0}`), a
  rev git accepts as it is; `index` the number in it.
- **Empty, not an error**, for a ref without a reflog (a tag, with git's default
  `core.logAllRefUpdates`; any ref whose reflog was deleted), for an unborn HEAD (also on an
  orphan branch whose HEAD reflog still has entries: `git log -g HEAD` refuses it) and past the
  last entry.
- **`date`** is when the ref moved (the entry's time, git's committer date of the command), not
  the commit's date: Unix seconds, like the other dates of the results.
- **`message`** is the reflog message as git keeps it (one line: git writes only the first line
  of a commit message and turns newlines into spaces); **`subject`** the subject of commit `id`.
- **`previous`** is the value before the entry. `git log -g` does not print the old value, so it
  is the `id` of the next older entry when that is `index + 1`; `null` for the oldest entry (the
  ref was created, or older entries expired) and when git leaves the entry before out (its value
  is not a commit: an annotated tag object in a tag's reflog, an object pruned). After `git reflog
  expire` removed entries in the middle (`gc`, entries older than 30 days on no ref), `previous`
  is the next **kept** entry's value. The page reads one entry past its end for this (and for
  `has_more`).
- **`action`** (`ReflogAction`, a stable set; JSON kebab-case) from the start of the message: the
  word up to the first `:`, space or `(`, without case, after dropping the app's own `project: `
  prefix (`GIT_REFLOG_ACTION=project: <id>` and `update-ref -m`):
  `commit` (`commit:`, `commit (initial):`), `amend` (`commit (amend):`), `merge` (`merge <x>:`,
  `commit (merge):`, `merge.start`), `checkout` (`checkout:`, also `git switch`), `reset`
  (`reset:`, `project: reset (<mode>) to`), `rebase` (`rebase (start|pick|finish|abort)`, `rebase
  -i`, `rebase.start`), `pull` (`pull:`, `pull --rebase (...)`, `initial pull`, `remote.pull`),
  `cherry-pick`, `revert` (also `commit.cherry_pick`, `commit.revert`), `branch` (`branch:
  Created from`, `Branch: renamed`, `project: branch.create`), `clone`, `fetch`, `push` (`update by
  push`), `stash` (every entry of `refs/stash`), `undo` / `redo` (`project: undo|redo ...`,
  `edit.undo`/`edit.redo`), `other` (anything else: `update-ref -m` by hand, other tools).
- **`on_a_ref`**: commit `id` is reachable from a local branch, a tag or a remote branch (`git
  rev-list --not --branches --tags --remotes --not <ids>`, batched, the rule of `held_elsewhere`
  in `backup.list`). HEAD, `refs/stash` and the backups do **not** count: a commit held only by a
  detached HEAD, a stash or a backup is lost as soon as those go (the stash is dropped, the backup
  deleted or HEAD moved), and finding it is what the reflog is for. The UI marks the entries with
  `on_a_ref: false`.

`CliBackend`: the ref is `HEAD` or the first candidate `git for-each-ref` lists (exact names: a
pattern also matches the refs below it). `git reflog exists -- <ref>` first (also on git 2.30):
without a reflog `git log -g` is not empty (for HEAD it shows the current branch's reflog under
HEAD's name). Then `git --no-replace-objects --no-optional-locks log --walk-reflogs
--format=%gD%x00%H%x00%gs%x00%s --skip=<skip> --max-count=<limit + 1> --end-of-options <ref> --`
**twice**: with git's default date mode `%gD` is `<ref>@{<index>}`, with `--date=unix`
`<ref>@{<seconds>}` (the only placeholder with the entry's time); the runs must list the same
`%H` and `%gs`, otherwise the ref moved in between and both are read again (3 attempts, then
`engine-reflog-moving`). The index comes from git, not from the position, so an entry git leaves
out keeps the numbers of the others. `--skip`/`--max-count` count the listed entries: pages have
no gaps nor duplicates. `log.date` in the user's configuration does not change `%gD` (only an
explicit `--date` does); `%gs` and `%s` hold no newline, so one entry per line.

`MemoryBackend`: HEAD, the local and the remote branches have a reflog (tags not, as with git's
default); `refs/stash`'s is the stash list. Every write that can move refs goes through
`MemoryBackend::logged`, which compares the refs before and after and adds one entry (one time
for all of them) to each ref that moved or was created, with the message git or the app would
write (`commit (amend): <subject>`, `checkout: moving from <a> to <b>`, the `RefRestore` /
`ResetRequest` reflog of `edit.undo`, `branch.reset`, `project: branch.create <name> at <id>`,
`project: merge.start: Fast-forward`, `project: rebase.start (finish): returning to <ref>`,
`fetch <remote>`, `update by push`...); HEAD gets one when its commit or its branch changed. A
deleted ref loses its reflog, a renamed branch or remote keeps it (`Branch: renamed ...`). The
methods that build a repo in code write none: a sample starts with empty reflogs, and
`move_branch_outside` stands for a command run from the terminal.
